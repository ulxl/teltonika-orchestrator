//! Uploads, checks and flashes firmware over SSH.
use super::*;

/// True when the device booted after the moment that lies `elapsed` seconds in the past.
pub(super) fn booted_since(proc_uptime: &str, elapsed: Duration) -> bool {
    proc_uptime
        .split_whitespace()
        .next()
        .and_then(|v| v.parse::<f64>().ok())
        .is_some_and(|uptime| uptime < elapsed.as_secs_f64())
}

pub(super) struct FirmwareTimings {
    pub(super) settle: Duration,
    pub(super) back_online: Duration,
}

pub(super) async fn execute_update_firmware(
    target_item: String,
    host: String,
    port: u16,
    params: Arc<JobParams>,
    is_running: Arc<AtomicBool>,
    tx: broadcast::Sender<String>,
    timings: FirmwareTimings,
) -> DeviceRecord {
    let fw_bytes = match &params.firmware_path {
        Some(path) => match tokio::fs::read(path).await {
            Ok(b) if !b.is_empty() => b,
            Ok(_) => return failed(target_item, vec!["Empty firmware file".to_string()]),
            Err(e) => return failed(target_item, vec![format!("Read error: {}", e)]),
        },
        None => return failed(target_item, vec!["No firmware file".to_string()]),
    };

    let mut found = None;
    let mut last_error = LoginError::Rejected;
    for pwd in &params.passwords {
        if !is_running.load(Ordering::Relaxed) {
            return failed(target_item, vec!["Cancelled".to_string()]);
        }
        let _ = tx.send(format!("[DEBUG] {} Testing SSH candidate password ({}) on port {}...", target_item, mask_password(pwd), port));
        match ssh::connect(&host, port, &[&params.username], pwd).await {
            Ok(handle) => {
                found = Some((pwd.clone(), handle));
                break;
            }
            Err(e) => last_error = e,
        }
        if last_error != LoginError::Rejected {
            break;
        }
    }
    let Some((active_pwd, session)) = found else {
        let _ = tx.send(format!("[ERROR] {} SSH login failed: {}", target_item, last_error));
        return failed(target_item, vec![format!("SSH login failed: {}", last_error)]);
    };
    let _ = tx.send(format!("[SUCCESS] {} SSH authentication successful.", target_item));

    match flash_firmware(&target_item, &host, port, &session, &active_pwd, &fw_bytes, &params.username, &is_running, &tx, timings).await {
        Ok(msg) => {
            let _ = tx.send(format!("[SUCCESS] {} {}", target_item, msg));
            succeeded(target_item, vec![active_pwd, msg])
        }
        Err(msg) => {
            let _ = tx.send(format!("[ERROR] {} {}", target_item, msg));
            failed(target_item, vec![active_pwd, msg])
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn flash_firmware(
    label: &str,
    host: &str,
    port: u16,
    session: &SshHandle,
    password: &str,
    firmware: &[u8],
    username: &str,
    is_running: &AtomicBool,
    tx: &broadcast::Sender<String>,
    timings: FirmwareTimings,
) -> Result<String, String> {
    use sha2::Digest;
    const IMAGE: &str = "/tmp/firmware.bin";
    let short = Duration::from_secs(30);

    let version_before = ssh::exec(session, "cat /etc/version", short).await?.into_success().map(|v| v.trim().to_string()).unwrap_or_default();
    let _ = tx.send(format!("[INFO] {} Starting firmware upload ({} bytes)...", label, firmware.len()));

    let mut last_percent = usize::MAX;
    ssh::upload(session, IMAGE, firmware, |sent| {
        let percent = sent * 100 / firmware.len();
        if percent != last_percent && percent.is_multiple_of(5) {
            last_percent = percent;
            let filled = percent / 5;
            let bar = format!("{}{}", "=".repeat(filled), "-".repeat(20 - filled));
            let _ = tx.send(format!("SCP_PROG:{}|[INFO] {} Uploading: [{}] {}%", label, label, bar, percent));
        }
        is_running.load(Ordering::Relaxed)
    })
    .await?;

    let expected: String = sha2::Sha256::digest(firmware).iter().map(|b| format!("{:02x}", b)).collect();
    let checksum = ssh::exec(session, &format!("sha256sum {}", IMAGE), Duration::from_secs(60)).await?.into_success().map_err(|e| format!("Cannot verify the upload: {}", e))?;
    if checksum.split_whitespace().next() != Some(expected.as_str()) {
        return Err("Uploaded firmware is corrupted (checksum mismatch). Not flashed".to_string());
    }
    ssh::exec(session, &format!("sysupgrade -T {}", IMAGE), Duration::from_secs(90))
        .await?
        .into_success()
        .map_err(|e| format!("Device rejected this firmware file. Not flashed: {}", e))?;
    if !is_running.load(Ordering::Relaxed) {
        return Err("Cancelled before flashing. Device unchanged".to_string());
    }

    let _ = tx.send(format!("[INFO] {} Upload verified. Flashing now, do not power off the device...", label));
    let flash_start = tokio::time::Instant::now();
    match ssh::exec(session, &format!("sysupgrade {}", IMAGE), Duration::from_secs(90)).await {
        Ok(out) if matches!(out.exit_code, Some(code) if code != 0) => {
            return Err(format!("sysupgrade failed: {}", out.into_success().unwrap_err()));
        }
        // A dropped connection or a timeout is normal here. The reboot check below decides.
        _ => {}
    }

    let _ = tx.send(format!("[INFO] {} Waiting for the device to reboot...", label));
    tokio::time::sleep(timings.settle).await;
    let mut seen = "device did not come back online";
    while flash_start.elapsed() < timings.back_online {
        if !is_running.load(Ordering::Relaxed) {
            return Err("Cancelled while flashing. Result unknown, check the device".to_string());
        }
        if is_port_open(host, port, 1500).await {
            seen = "device is online, but SSH login failed";
            let login = ssh::connect(host, port, &[username], password).await;
            if login.as_ref().err() == Some(&LoginError::IdentityChanged) {
                return Err("Device identity changed after flashing (new SSH key), so the new version could not be checked. Trust the new identity, then verify it".to_string());
            }
            if let Ok(handle) = login {
                seen = "device did not reboot";
                let uptime = ssh::exec(&handle, "cat /proc/uptime", short).await.and_then(|o| o.into_success()).unwrap_or_default();
                if booted_since(&uptime, flash_start.elapsed()) {
                    let after = ssh::exec(&handle, "cat /etc/version", short).await.and_then(|o| o.into_success()).unwrap_or_default().trim().to_string();
                    return match (version_before.as_str(), after.as_str()) {
                        (_, "") => Err("Device rebooted, but its firmware version could not be read".to_string()),
                        (before, now) if before == now => Ok(format!("Device rebooted. Version unchanged ({}), correct only if the file is the same version", now)),
                        (before, now) => Ok(format!("Firmware updated: {} -> {}", if before.is_empty() { "unknown" } else { before }, now)),
                    };
                }
            }
        }
        let _ = tx.send(format!("[INFO] {} Waiting for reboot ({}s elapsed)...", label, flash_start.elapsed().as_secs()));
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
    Err(format!("Flash not confirmed after {}s: {}. Check it before retrying", timings.back_online.as_secs(), seen))
}
