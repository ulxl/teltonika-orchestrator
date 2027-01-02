//! Uploads, checks and flashes firmware through the web interface (REST API).
use super::*;
use axum::body::Bytes;
use sha2::Digest;

/// True when the device booted after the moment that lies `elapsed` seconds in the past.
pub(super) fn booted_since(uptime: &str, elapsed: Duration) -> bool {
    uptime
        .split_whitespace()
        .next()
        .and_then(|v| v.parse::<f64>().ok())
        .is_some_and(|uptime| uptime < elapsed.as_secs_f64())
}

/// The device family in a firmware version or file name, like `RUT2M` in `RUT2M_R_00.07.22.1`.
fn firmware_family(name: &str) -> Option<String> {
    let (family, rest) = name.split_once('_')?;
    let is_family = !family.is_empty() && family.chars().all(|c| c.is_ascii_alphanumeric());
    (is_family && rest.contains("_00.")).then(|| family.to_uppercase())
}

fn same_family(current: &str, new: &str) -> Result<(), String> {
    match (firmware_family(current), firmware_family(new)) {
        (Some(device), Some(file)) if device != file => Err(format!("This file is for {}, but the device runs {}. Not flashed", file, device)),
        _ => Ok(()),
    }
}

/// True when the name of the original file says that it holds the version the device already runs.
fn already_runs(current: &str, file_name: &str) -> bool {
    firmware_family(current).is_some()
        && file_name.strip_prefix(current).is_some_and(|rest| {
            let next = rest.strip_prefix('.').unwrap_or(rest);
            !next.starts_with(|c: char| c.is_ascii_digit())
        })
}

/// RutOS writes flags as "1", 1 or true, depending on the version.
fn flag(data: &Value, key: &str) -> Option<bool> {
    match data.get(key)? {
        Value::Bool(b) => Some(*b),
        Value::Number(n) => Some(n.as_i64() == Some(1)),
        Value::String(s) if !s.is_empty() => Some(s == "1" || s == "true"),
        _ => None,
    }
}

/// Decides from the answer of the device whether its uploaded file may be flashed.
fn check_image(data: &Value, expected_sha256: &str, version_before: &str) -> Result<(), String> {
    let text = |key: &str| data.get(key).and_then(|v| v.as_str()).unwrap_or("");
    if !text("sha256").is_empty() && !text("sha256").eq_ignore_ascii_case(expected_sha256) {
        return Err("Uploaded firmware is corrupted (checksum mismatch). Not flashed".to_string());
    }
    if flag(data, "hw_support") == Some(false) {
        return Err("This firmware file is for another device model. Not flashed".to_string());
    }
    if flag(data, "valid") != Some(true) || flag(data, "authorized") == Some(false) {
        let code = data.get("message_code").map(|v| v.to_string().replace('"', "")).filter(|c| !c.is_empty() && c != "null");
        return Err(format!("Device rejected this firmware file. Not flashed: {}", code.map_or("no reason given".to_string(), |c| format!("code {}", c))));
    }
    same_family(version_before, text("fw_version"))?;
    // Without its settings a remote device would not come back online.
    if flag(data, "allow_backup") != Some(true) {
        return Err("The device cannot keep its settings with this firmware file. Not flashed".to_string());
    }
    Ok(())
}

pub(super) struct FirmwareTimings {
    pub(super) settle: Duration,
    pub(super) back_online: Duration,
    pub(super) poll: Duration,
}

impl Default for FirmwareTimings {
    fn default() -> Self {
        Self { settle: Duration::from_secs(20), back_online: Duration::from_secs(420), poll: Duration::from_secs(5) }
    }
}

pub(super) async fn update_firmware(action: &Action<'_>, target_item: String, is_running: &AtomicBool, timings: FirmwareTimings) -> DeviceRecord {
    let password = action.password.to_string();
    let image = match &action.params.firmware_path {
        Some(path) => match tokio::fs::read(path).await {
            Ok(b) if !b.is_empty() => Bytes::from(b),
            Ok(_) => return failed(target_item, vec![password, "Empty firmware file".to_string()]),
            Err(e) => return failed(target_item, vec![password, format!("Read error: {}", e)]),
        },
        None => return failed(target_item, vec![password, "No firmware file".to_string()]),
    };
    match flash_firmware(action, &target_item, image, is_running, timings).await {
        Ok(msg) => {
            let _ = action.tx.send(format!("[SUCCESS] {} {}", target_item, msg));
            succeeded(target_item, vec![password, msg])
        }
        Err(msg) => {
            let _ = action.tx.send(format!("[ERROR] {} {}", target_item, msg));
            failed(target_item, vec![password, msg])
        }
    }
}

async fn flash_firmware(action: &Action<'_>, label: &str, image: Bytes, is_running: &AtomicBool, timings: FirmwareTimings) -> Result<String, String> {
    let (session, tx) = (action.session, action.tx);
    if session.is_ubus {
        return Err("This device is too old to be updated through the web interface. Update it once by hand".to_string());
    }
    let version_before = match session.read("/firmware/device/status").await {
        Ok(data) => data.get("version").and_then(|v| v.as_str()).unwrap_or("").trim().to_string(),
        Err(UbusError::Failed(e)) => return Err(format!("This device does not support firmware updates through the web interface: {}", e)),
        Err(e) => return Err(format!("The firmware version could not be read: {}", e)),
    };
    let file_name = action.params.firmware_name.as_deref().unwrap_or("");
    same_family(&version_before, file_name)?;
    if already_runs(&version_before, file_name) {
        return Ok(format!("Already runs {}. Nothing was changed", version_before));
    }
    let serial = session.identity().await.0;

    let _ = tx.send(format!("[INFO] {} Starting firmware upload ({} bytes)...", label, image.len()));
    let expected: String = sha2::Sha256::digest(&image).iter().map(|b| format!("{:02x}", b)).collect();
    let fresh = match prepare_image(action, label, image, &expected, &version_before, is_running).await {
        Ok(login) => login,
        Err(e) => {
            // The file would only fill the memory of the device.
            let _ = session.client.post(format!("{}/firmware/actions/delete_device_firmware", session.api_url)).bearer_auth(session.token).send().await;
            return Err(e);
        }
    };

    let _ = tx.send(format!("[INFO] {} Upload verified. Flashing now, do not power off the device...", label));
    let flash_start = tokio::time::Instant::now();
    let upgrade = session
        .client
        .post(format!("{}/firmware/actions/upgrade", session.api_url))
        .timeout(Duration::from_secs(90))
        .bearer_auth(&fresh.token)
        .json(&json!({"data": {"keep_settings": "1"}}))
        .send()
        .await;
    // No reply is normal here. The reboot check below decides.
    if let Err(UbusError::Failed(e)) = rest_result(upgrade).await {
        return Err(format!("The device refused to start the update: {}", e));
    }
    wait_for_new_version(action, label, &version_before, serial, flash_start, is_running, timings).await
}

/// Uploads the image and returns a fresh login once the device has approved the file.
async fn prepare_image(action: &Action<'_>, label: &str, image: Bytes, expected: &str, version_before: &str, is_running: &AtomicBool) -> Result<Login, String> {
    let session = action.session;
    let mut answer = upload(action, label, image, is_running).await?;
    // A slow upload can outlive the first login.
    let fresh = try_login(session.client, session.base_url, &action.params.username, action.password, action.tx, label)
        .await
        .map_err(|e| format!("Login after the upload failed. Not flashed: {}", e))?;
    if flag(&answer, "valid").is_none() {
        let url = format!("{}/firmware/actions/verify", session.api_url);
        let sent = session.client.post(url).timeout(Duration::from_secs(90)).bearer_auth(&fresh.token).send().await;
        answer = rest_data(sent).await.map_err(|e| format!("Cannot verify the upload: {}", e))?;
    }
    check_image(&answer, expected, version_before)?;
    if flag(&answer, "passwd_warning") == Some(true) {
        let _ = action.tx.send(format!("[INFO] {} The device warns that its password may have to be changed after this update.", label));
    }
    if !is_running.load(Ordering::Relaxed) {
        return Err("Cancelled before flashing. Device unchanged".to_string());
    }
    Ok(fresh)
}

async fn upload(action: &Action<'_>, label: &str, image: Bytes, is_running: &AtomicBool) -> Result<Value, String> {
    const CHUNK: usize = 64 * 1024;
    const STALL_LIMIT: Duration = Duration::from_secs(180);
    let total = image.len();
    let sent = Arc::new(AtomicUsize::new(0));
    let counter = sent.clone();
    let chunks = futures::stream::unfold(image, move |mut rest| {
        let counter = counter.clone();
        async move {
            if rest.is_empty() {
                return None;
            }
            let chunk = rest.split_to(rest.len().min(CHUNK));
            counter.fetch_add(chunk.len(), Ordering::Relaxed);
            Some((Ok::<_, std::io::Error>(chunk), rest))
        }
    });
    let part = reqwest::multipart::Part::stream_with_length(reqwest::Body::wrap_stream(chunks), total as u64)
        .file_name("firmware.bin")
        .mime_str("application/octet-stream")
        .map_err(|e| e.to_string())?;
    let session = action.session;
    let request = session
        .client
        .post(format!("{}/firmware/actions/upload_device_firmware", session.api_url))
        .timeout(Duration::from_secs(1800))
        .bearer_auth(session.token)
        .multipart(reqwest::multipart::Form::new().part("file", part));
    let answer = async { rest_data(request.send().await).await.map_err(|e| format!("Upload failed: {}", e)) };
    tokio::pin!(answer);

    let mut last_percent = 0;
    let mut last_sent = 0;
    let mut last_change = tokio::time::Instant::now();
    loop {
        let done = tokio::select! {
            result = &mut answer => Some(result),
            _ = tokio::time::sleep(Duration::from_millis(250)) => None,
        };
        let now = sent.load(Ordering::Relaxed);
        let percent = now * 100 / total / 5 * 5;
        if percent != last_percent {
            last_percent = percent;
            let filled = percent / 5;
            let bar = format!("{}{}", "=".repeat(filled), "-".repeat(20 - filled));
            let _ = action.tx.send(format!("SCP_PROG:{}|[INFO] {} Uploading: [{}] {}%", label, label, bar, percent));
        }
        if let Some(result) = done {
            return result;
        }
        if now != last_sent {
            (last_sent, last_change) = (now, tokio::time::Instant::now());
        }
        if !is_running.load(Ordering::Relaxed) {
            return Err("Cancelled before flashing. Device unchanged".to_string());
        }
        if last_change.elapsed() > STALL_LIMIT {
            return Err(format!("Upload stalled for {}s", STALL_LIMIT.as_secs()));
        }
    }
}

async fn wait_for_new_version(
    action: &Action<'_>,
    label: &str,
    version_before: &str,
    serial: Option<String>,
    flash_start: tokio::time::Instant,
    is_running: &AtomicBool,
    timings: FirmwareTimings,
) -> Result<String, String> {
    let (session, tx) = (action.session, action.tx);
    let _ = tx.send(format!("[INFO] {} Waiting for the device to reboot...", label));
    tokio::time::sleep(timings.settle).await;
    let mut seen = "device did not come back online";
    let mut refusals = 0;
    let mut went_offline = false;
    // Used when the update gave the device a new certificate, until its serial number is confirmed.
    let mut renewed: Option<(Arc<Gate>, Client)> = None;
    let mut is_confirmed = false;
    while flash_start.elapsed() < timings.back_online {
        if !is_running.load(Ordering::Relaxed) {
            return Err("Cancelled while flashing. Result unknown, check the device".to_string());
        }
        let is_online = is_port_open(session.host, action.port, 1500).await;
        went_offline |= !is_online;
        if is_online {
            seen = "device is online, but login failed";
            let client = renewed.as_ref().map_or(session.client, |(_, client)| client);
            match try_login(client, session.base_url, &action.params.username, action.password, tx, label).await {
                Ok(login) => {
                    refusals = 0;
                    let now = Session { client, token: &login.token, api_url: &login.api_url, is_ubus: login.is_ubus, ..*session };
                    if let Some((gate, _)) = &renewed && !is_confirmed {
                        match now.identity().await.0 {
                            Some(found) if Some(&found) == serial.as_ref() => {
                                gate.replace_known()?;
                                is_confirmed = true;
                                let _ = tx.send(format!("[INFO] {} The update gave the device a new certificate. Its serial number is the same, so it was trusted.", label));
                            }
                            Some(_) => return Err("Another device answers at this address after the update (different serial number). Check it before retrying".to_string()),
                            None => {
                                seen = "its serial number could not be read";
                                tokio::time::sleep(timings.poll).await;
                                continue;
                            }
                        }
                    }
                    seen = "device did not reboot";
                    let after = now.read("/firmware/device/status").await.ok();
                    let after = after.as_ref().and_then(|d| d.get("version")).and_then(|v| v.as_str()).unwrap_or("").trim();
                    let usage = now.read("/system/device/usage/status").await.unwrap_or(Value::Null);
                    let uptime = usage.get("uptime").map(|v| v.to_string().replace('"', "")).unwrap_or_default();
                    if !after.is_empty() && !version_before.is_empty() && after != version_before {
                        return Ok(format!("Firmware updated: {} -> {}", version_before, after));
                    }
                    if booted_since(&uptime, flash_start.elapsed()) {
                        return match after {
                            "" => Err("Device rebooted, but its firmware version could not be read".to_string()),
                            now if version_before.is_empty() => Ok(format!("Firmware updated: unknown -> {}", now)),
                            now => Ok(format!("Device rebooted. Version unchanged ({}), correct only if the file is the same version", now)),
                        };
                    }
                }
                Err(LoginError::IdentityChanged) => {
                    if renewed.is_none() && went_offline && serial.is_some()
                        && let Some(gate) = Gate::after_update(session.host, action.port) {
                            let client = create_http_client(&gate)?;
                            renewed = Some((gate, client));
                            continue;
                        }
                    return Err("Device identity changed after flashing (new certificate), so the new version could not be checked. Click \"Trust New Identity\" below the results, then read the device data".to_string());
                }
                // More attempts could lock the login of the device.
                Err(LoginError::Rejected) => {
                    refusals += 1;
                    if refusals == 3 {
                        return Err("The device is back online, but it refuses the password. Check it before retrying".to_string());
                    }
                }
                Err(_) => {}
            }
        }
        let _ = tx.send(format!("[INFO] {} Waiting for reboot ({}s elapsed)...", label, flash_start.elapsed().as_secs()));
        tokio::time::sleep(timings.poll).await;
    }
    Err(format!("Flash not confirmed after {}s: {}. Check it before retrying", timings.back_online.as_secs(), seen))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_clearly_approved_files_are_flashed() {
        let good = json!({"valid": "1", "hw_support": "1", "authorized": "1", "allow_backup": "1", "sha256": "AB", "fw_version": "RUT2M_R_00.07.22.1"});
        let check = |key: &str, value: Value| {
            let mut data = good.clone();
            data[key] = value;
            check_image(&data, "ab", "RUT2M_R_00.07.05.4")
        };
        assert_eq!(check("valid", json!(true)), Ok(()));
        assert_eq!(check("valid", json!(1)), Ok(()));
        assert_eq!(check("fw_version", Value::Null), Ok(()));
        for (key, value, text) in [
            ("valid", json!("0"), "rejected"),
            ("valid", Value::Null, "rejected"),
            ("authorized", json!(false), "rejected"),
            ("hw_support", json!("0"), "another device model"),
            ("allow_backup", json!("0"), "keep its settings"),
            ("allow_backup", Value::Null, "keep its settings"),
            ("sha256", json!("cd"), "checksum"),
            ("fw_version", json!("RUT2_R_00.07.06.21"), "is for RUT2, but the device runs RUT2M"),
        ] {
            assert!(check(key, value.clone()).unwrap_err().contains(text), "{} {}", key, value);
        }
    }

    #[test]
    fn devices_on_the_same_version_are_skipped() {
        let current = "RUT2M_R_00.07.24.6";
        for name in ["RUT2M_R_00.07.24.6_WEBUI.bin", "RUT2M_R_00.07.24.6.bin", "RUT2M_R_00.07.24.6 (1).bin"] {
            assert!(already_runs(current, name), "{}", name);
        }
        for name in ["RUT2M_R_00.07.24.61_WEBUI.bin", "RUT2M_R_00.07.24.6.1_WEBUI.bin", "RUT2M_R_00.07.25_WEBUI.bin", "firmware.bin", ""] {
            assert!(!already_runs(current, name), "{}", name);
        }
        assert!(!already_runs("", "firmware.bin"));
    }

    #[test]
    fn families_come_only_from_real_firmware_names() {
        assert_eq!(firmware_family("RUT2M_R_00.07.22.1_WEBUI.bin").as_deref(), Some("RUT2M"));
        for name in ["", "firmware.bin", "my_new_firmware.bin", "N/A"] {
            assert_eq!(firmware_family(name), None, "{}", name);
        }
        assert!(same_family("RUT2M_R_00.07.05.4", "backup.bin").is_ok());
    }
}
