//! Saves and restores device configurations.
use super::*;

pub(super) fn is_valid_gzip(bytes: &[u8]) -> bool {
    bytes.len() >= 18 && bytes.starts_with(&[0x1f, 0x8b])
}

pub async fn restore_backup(session: &Session<'_>, backup: &[u8], password: &str, ssh_port: u16, tx: &broadcast::Sender<String>, label: &str) -> Result<String, String> {
    if !is_valid_gzip(backup) {
        return Err("The selected file is not a valid .tar.gz backup".to_string());
    }
    let mut web_error = "REST API not available".to_string();
    if !session.is_ubus {
        let part = reqwest::multipart::Part::bytes(backup.to_vec())
            .file_name("backup.tar.gz")
            .mime_str("application/x-targz")
            .map_err(|e| e.to_string())?;
        let form = reqwest::multipart::Form::new().part("file", part);
        let upload = session
            .client
            .post(format!("{}/backup/actions/upload", session.api_url))
            .timeout(Duration::from_secs(120))
            .bearer_auth(session.token)
            .multipart(form)
            .send()
            .await;
        match rest_result(upload).await {
            Ok(()) => {
                let apply = session
                    .client
                    .post(format!("{}/backup/actions/apply", session.api_url))
                    .timeout(Duration::from_secs(60))
                    .bearer_auth(session.token)
                    .json(&json!({}))
                    .send()
                    .await;
                match rest_result(apply).await {
                    Ok(()) => return Ok("Restore accepted, device is applying the config".to_string()),
                    Err(UbusError::Failed(e)) => web_error = format!("apply refused: {}", e),
                    Err(e) => return Err(format!("Backup uploaded, but applying it was not confirmed: {}", e)),
                }
            }
            Err(e) => web_error = format!("upload failed: {}", e),
        }
    }

    let _ = tx.send(format!("[INFO] {} Web restore not possible ({}). Trying SSH...", label, web_error));
    let with_cause = |e: String| format!("{}; {}", web_error, e);
    let handle = session.matching_ssh(ssh_port, &["root"], password).await.map_err(with_cause)?;
    ssh::upload(&handle, "/tmp/restore_backup.tar.gz", backup, |_| true).await.map_err(with_cause)?;
    ssh::exec(&handle, "sysupgrade -r /tmp/restore_backup.tar.gz && sync", Duration::from_secs(60))
        .await
        .and_then(|out| out.into_success())
        .map_err(|e| with_cause(format!("restore command failed: {}", e)))?;
    // `sysupgrade -r` only writes the files. A reboot is needed to use them.
    match ssh::exec(&handle, "reboot", Duration::from_secs(20)).await {
        Ok(out) if matches!(out.exit_code, Some(code) if code != 0) => Err("Config restored, but the reboot failed. Reboot the device manually".to_string()),
        _ => Ok("Config restored, reboot sent".to_string()),
    }
}

pub(super) async fn backup_config(action: &Action<'_>, target_item: String) -> DeviceRecord {
    let session = action.session;
    let client = action.session.client;
    let base_url = action.session.base_url;
    let api_url = action.session.api_url;
    let token = action.session.token;
    let is_ubus = action.session.is_ubus;
    let params = action.params;
    let tx = action.tx;
    let ssh_port = action.ssh_port;
    let active_pwd = action.password.to_string();
    let _ = tx.send(format!("[INFO] {} Generating system configuration backup...", target_item));
    let mut backup_bytes = Vec::new();

    if !is_ubus && !api_url.is_empty() {
        let gen_url = format!("{}/backup/actions/generate", api_url);
        let _ = client.post(&gen_url).bearer_auth(token).json(&json!({"data": {}})).send().await;
        tokio::time::sleep(Duration::from_millis(1500)).await;

        let dl_endpoints = [
            format!("{}/backup/actions/download", api_url),
            format!("{}/backup/download", api_url),
            format!("{}/backup", api_url),
            format!("{}/system/backup/download", api_url),
        ];

        for dl_url in &dl_endpoints {
            if backup_bytes.is_empty()
                && let Ok(res) = client.get(dl_url).bearer_auth(token).send().await
                    && res.status().is_success()
                        && let Ok(bytes) = res.bytes().await
                            && is_valid_gzip(&bytes) {
                                backup_bytes = bytes.to_vec();
                                break;
                            }
            if backup_bytes.is_empty()
                && let Ok(res) = client.post(dl_url).bearer_auth(token).json(&json!({})).send().await
                    && res.status().is_success()
                        && let Ok(bytes) = res.bytes().await
                            && is_valid_gzip(&bytes) {
                                backup_bytes = bytes.to_vec();
                                break;
                            }
        }
    }

    if backup_bytes.is_empty() && is_ubus {
        let _ = ubus_read(client, base_url, token, "sysupgrade", &["-b", "/tmp/backup.tar.gz"]).await;
        tokio::time::sleep(Duration::from_millis(1500)).await;

        let read_payload = json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "call",
            "params": [&token, "file", "read", {
                "path": "/tmp/backup.tar.gz"
            }]
        });
        if let Ok(res) = client.post(format!("{}/ubus", base_url)).json(&read_payload).send().await
            && let Ok(val) = res.json::<Value>().await
                && let Some(b64) = val.pointer("/result/1/data").and_then(|v| v.as_str()) {
                    let clean: String = b64.chars().filter(|c| !c.is_whitespace()).collect();
                    if let Ok(decoded) = base64::engine::general_purpose::STANDARD.decode(&clean)
                        && is_valid_gzip(&decoded) {
                            backup_bytes = decoded;
                        }
                }

        if backup_bytes.is_empty() {
            let b64_res = ubus_read(client, base_url, token, "base64", &["/tmp/backup.tar.gz"]).await;
            if !b64_res.is_empty() && b64_res != "N/A" {
                let clean: String = b64_res.chars().filter(|c| !c.is_whitespace()).collect();
                if let Ok(decoded) = base64::engine::general_purpose::STANDARD.decode(&clean)
                    && is_valid_gzip(&decoded) {
                        backup_bytes = decoded;
                    }
            }
        }

        if backup_bytes.is_empty() {
            let b64_res2 = ubus_read(client, base_url, token, "sh", &["-c", "base64 /tmp/backup.tar.gz || openssl enc -base64 -in /tmp/backup.tar.gz"]).await;
            if !b64_res2.is_empty() && b64_res2 != "N/A" {
                let clean: String = b64_res2.chars().filter(|c| !c.is_whitespace()).collect();
                if let Ok(decoded) = base64::engine::general_purpose::STANDARD.decode(&clean)
                    && is_valid_gzip(&decoded) {
                        backup_bytes = decoded;
                    }
            }
        }

        if backup_bytes.is_empty() {
            let luci_url = format!("{}/cgi-bin/luci/;stok={}/admin/system/backup", base_url, token);
            if let Ok(res) = client.get(&luci_url).header("Cookie", format!("sysauth={}", token)).send().await
                && res.status().is_success()
                    && let Ok(bytes) = res.bytes().await
                        && is_valid_gzip(&bytes) {
                            backup_bytes = bytes.to_vec();
                        }
        }

        let _ = ubus_read(client, base_url, token, "rm", &["-f", "/tmp/backup.tar.gz"]).await;
    }

    if backup_bytes.is_empty() {
        let users: &[&str] = if params.username.is_empty() || matches!(params.username.as_str(), "admin" | "root") {
            &["root", "admin"]
        } else {
            &[params.username.as_str(), "root", "admin"]
        };
        let command = "sysupgrade -b /tmp/backup_ssh.tar.gz && base64 /tmp/backup_ssh.tar.gz && rm -f /tmp/backup_ssh.tar.gz";
        let result = match session.matching_ssh(ssh_port, users, &active_pwd).await {
            Ok(handle) => ssh::exec(&handle, command, Duration::from_secs(45)).await.and_then(|o| o.into_success()),
            Err(e) => Err(e),
        };
        match result {
            Ok(encoded) => {
                let clean: String = encoded.chars().filter(|c| !c.is_whitespace()).collect();
                if let Ok(decoded) = base64::engine::general_purpose::STANDARD.decode(&clean)
                    && is_valid_gzip(&decoded) {
                        backup_bytes = decoded;
                    }
            }
            Err(e) => {
                let _ = tx.send(format!("[INFO] {} SSH backup not possible: {}", target_item, e));
            }
        }
    }

    if !backup_bytes.is_empty() {
        let clean_ip = target_item.replace(':', "_port_");
        let timestamp = chrono::Local::now().format("%Y-%m-%d_%H%M%S").to_string();
        let filename = format!("{}_{}.tar.gz", clean_ip, timestamp);
        let device_backup_dir = crate::config::results_dir().join("backups").join(&clean_ip);
        let _ = std::fs::create_dir_all(&device_backup_dir);
        let file_path = device_backup_dir.join(&filename);
        let rel_path = format!("backups/{}/{}", clean_ip, filename);
        if std::fs::write(&file_path, &backup_bytes).is_ok() {
            let _ = tx.send(format!("[SUCCESS] {} Backup saved: {}", target_item, rel_path));
            return DeviceRecord {
                ip: target_item,
                status: "Success".to_string(),
                details: vec![filename, rel_path, format!("{} bytes", backup_bytes.len())],
            };
        }
    }

    let _ = tx.send(format!("[ERROR] {} Failed to download backup archive.", target_item));
    DeviceRecord {
        ip: target_item,
        status: "Failed".to_string(),
        details: vec!["-".to_string(), "-".to_string(), "Backup download failed".to_string()],
    }
}

pub(super) async fn restore_config(action: &Action<'_>, target_item: String) -> DeviceRecord {
    let session = action.session;
    let host = action.session.host;
    let params = action.params;
    let tx = action.tx;
    let ssh_port = action.ssh_port;
    let port_num = action.port;
    let active_pwd = action.password.to_string();
    let backup_path = match &params.backup_file_path {
        Some(p) if std::path::Path::new(p).exists() => p.clone(),
        _ => {
            let _ = tx.send(format!("[ERROR] {} No backup file specified.", target_item));
            return DeviceRecord {
                ip: target_item,
                status: "Failed".to_string(),
                details: vec!["No backup file selected".to_string()],
            };
        }
    };

    let backup_bytes = match tokio::fs::read(&backup_path).await {
        Ok(b) if !b.is_empty() => b,
        _ => {
            let _ = tx.send(format!("[ERROR] {} Backup file is empty or missing.", target_item));
            return DeviceRecord {
                ip: target_item,
                status: "Failed".to_string(),
                details: vec!["Empty backup file".to_string()],
            };
        }
    };

    let _ = tx.send(format!("[INFO] {} Uploading configuration backup ({} bytes)...", target_item, backup_bytes.len()));
    return match restore_backup(session, &backup_bytes, &active_pwd, ssh_port, tx, &target_item).await {
        Ok(msg) => {
            // A backup may contain another certificate and SSH key.
            if let Err(e) = identity::forget(host, Some(port_num)) {
                let _ = tx.send(format!("[INFO] {} {}.", target_item, e));
            }
            let _ = tx.send(format!("[SUCCESS] {} {}.", target_item, msg));
            succeeded(target_item, vec![msg])
        }
        Err(e) => {
            let _ = tx.send(format!("[ERROR] {} Restore failed: {}", target_item, e));
            failed(target_item, vec![e])
        }
    };
}
