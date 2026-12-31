//! Short actions that need only a logged-in session.
use super::*;

/// What every action gets after a successful login.
pub(super) struct Action<'a> {
    pub(super) session: &'a Session<'a>,
    pub(super) params: &'a JobParams,
    pub(super) tx: &'a broadcast::Sender<String>,
    /// The password that the device accepted.
    pub(super) password: &'a str,
    pub(super) ssh_port: u16,
    pub(super) port: u16,
}

pub async fn check_rms_connection_status(client: &Client, base_url: &str, api_url: &str, token: &str, is_ubus: bool) -> String {
    if !is_ubus && !api_url.is_empty() {
        let status_url = format!("{}/rms/status", api_url);
        if let Ok(res) = client.get(&status_url).bearer_auth(token).send().await
            && let Ok(val) = res.json::<Value>().await {
                if let Some(st) = val.pointer("/data/status").and_then(|v| v.as_str()) {
                    return st.to_string();
                }
                if let Some(conn) = val.pointer("/data/connected").and_then(|v| v.as_bool()) {
                    return if conn { "connected".to_string() } else { "disconnected".to_string() };
                }
            }
    }

    let ubus_status = ubus_read(client, base_url, token, "cat", &["/tmp/rms_status"]).await;
    if ubus_status != "N/A" && !ubus_status.is_empty() {
        return ubus_status;
    }

    let service_status = ubus_read(client, base_url, token, "/etc/init.d/rms_mqtt", &["status"]).await;
    if service_status.to_lowercase().contains("running") {
        return "service running".to_string();
    }

    "unknown (reconnect accepted)".to_string()
}

pub(super) async fn verify(action: &Action<'_>, target_item: String) -> DeviceRecord {
    let tx = action.tx;
    let active_pwd = action.password.to_string();
    let _ = tx.send(format!("[SUCCESS] {} Password verified ({}).", target_item, mask_password(&active_pwd)));
    DeviceRecord {
        ip: target_item,
        status: "Success".to_string(),
        details: vec![active_pwd],
    }
}

pub(super) async fn standardize(action: &Action<'_>, target_item: String) -> DeviceRecord {
    let session = action.session;
    let params = action.params;
    let tx = action.tx;
    let ssh_port = action.ssh_port;
    let active_pwd = action.password.to_string();
    let Some(target_standard_pwd) = params.standard_passwords.first().cloned() else {
        return failed(target_item, vec![active_pwd, "-".to_string(), "No target password is set".to_string()]);
    };

    if params.standard_passwords.contains(&active_pwd) {
        let _ = tx.send(format!("[SUCCESS] {} Password is already standard.", target_item));
        return DeviceRecord {
            ip: target_item,
            status: "Success".to_string(),
            details: vec![active_pwd.clone(), active_pwd, "Already standard".to_string()],
        };
    }

    let _ = tx.send(format!("[INFO] {} Standardizing password...", target_item));
    return match standardize_password(session, &params.username, &active_pwd, &target_standard_pwd, ssh_port, tx, &target_item).await {
        Ok(()) => {
            let _ = tx.send(format!("[SUCCESS] {} New password verified by login.", target_item));
            succeeded(target_item, vec![active_pwd, target_standard_pwd, "Standardized and verified".to_string()])
        }
        Err(e) => {
            let _ = tx.send(format!("[ERROR] {} Failed to standardize password: {}", target_item, e));
            failed(target_item, vec![active_pwd, target_standard_pwd, e])
        }
    };
}

pub(super) async fn bundle_check(action: &Action<'_>, target_item: String) -> DeviceRecord {
    let client = action.session.client;
    let base_url = action.session.base_url;
    let api_url = action.session.api_url;
    let token = action.session.token;
    let is_ubus = action.session.is_ubus;
    let tx = action.tx;
    let active_pwd = action.password.to_string();
    let _ = tx.send(format!("[INFO] {} Extracting bundle info (Serial & MAC)...", target_item));
    let mut sn = "N/A".to_string();
    let mut mac = "N/A".to_string();
    if is_ubus {
        sn = ubus_read(client, base_url, token, "mnf_info", &["-s"]).await;
        mac = ubus_read(client, base_url, token, "mnf_info", &["-m"]).await;
    } else {
        let status_url = format!("{}/system/device/status", api_url);
        if let Ok(res) = client.get(&status_url).bearer_auth(token).send().await
            && let Ok(val) = res.json::<Value>().await {
                sn = val.pointer("/data/mnfinfo/serial").and_then(|v| v.as_str()).unwrap_or("N/A").to_string();
                mac = val.pointer("/data/mnfinfo/mac").and_then(|v| v.as_str()).unwrap_or("N/A").to_string();
            }
    }
    if [&sn, &mac].iter().all(|v| known(v).is_none()) {
        let _ = tx.send(format!("[ERROR] {} Logged in, but device information could not be read.", target_item));
        return failed(target_item, vec!["Device information could not be read".to_string()]);
    }
    let _ = tx.send(format!("[SUCCESS] {} SN: {}, MAC: {}, Password: {}.", target_item, sn, mac, mask_password(&active_pwd)));
    DeviceRecord {
        ip: target_item,
        status: "Success".to_string(),
        details: vec![sn, mac, active_pwd],
    }
}

pub(super) async fn reboot(action: &Action<'_>, target_item: String) -> DeviceRecord {
    let session = action.session;
    let tx = action.tx;
    let port_num = action.port;
    let _ = tx.send(format!("[INFO] {} Sending reboot command to device...", target_item));
    return match send_reboot(session, port_num).await {
        Ok(()) => {
            let _ = tx.send(format!("[SUCCESS] {} Reboot signal accepted. Device is restarting.", target_item));
            succeeded(target_item, vec!["Rebooting...".to_string()])
        }
        Err(e) => {
            let _ = tx.send(format!("[ERROR] {} Reboot failed: {}", target_item, e));
            failed(target_item, vec![format!("Reboot failed: {}", e)])
        }
    };
}

pub(super) async fn clear_arp(action: &Action<'_>, target_item: String) -> DeviceRecord {
    let session = action.session;
    let is_ubus = action.session.is_ubus;
    let tx = action.tx;
    let _ = tx.send(format!("[INFO] {} Clearing DHCP leases and ARP cache via UBUS...", target_item));
    let cmd = "rm -f /tmp/dhcp.leases && /etc/init.d/dnsmasq restart && ip -s -s neigh flush all";
    if is_ubus {
        if let Err(e) = session.ubus("ash", &["-c", cmd]).await {
            let _ = tx.send(format!("[ERROR] {} Clear ARP failed: {}", target_item, e));
            return failed(target_item, vec![format!("Clear ARP failed: {}", e)]);
        }
        let _ = tx.send(format!("[SUCCESS] {} ARP cache and DHCP leases flushed.", target_item));
        DeviceRecord {
            ip: target_item,
            status: "Success".to_string(),
            details: vec!["ARP & DHCP Cleared".to_string()],
        }
    } else {
        let _ = tx.send(format!("[ERROR] {} Clear ARP requires UBUS (not supported via REST API).", target_item));
        DeviceRecord {
            ip: target_item,
            status: "Failed".to_string(),
            details: vec!["UBUS required (REST unsupported)".to_string()],
        }
    }
}

pub(super) async fn reconnect_rms(action: &Action<'_>, target_item: String) -> DeviceRecord {
    let session = action.session;
    let client = action.session.client;
    let base_url = action.session.base_url;
    let api_url = action.session.api_url;
    let token = action.session.token;
    let is_ubus = action.session.is_ubus;
    let tx = action.tx;
    let _ = tx.send(format!("[INFO] {} Initiating RMS reconnect signal...", target_item));
    let signal = if is_ubus {
        session.ubus("/etc/init.d/rms_mqtt", &["restart"]).await.map(|_| ())
    } else {
        rest_result(client.post(format!("{}/rms/actions/connect", api_url)).bearer_auth(token).send().await).await
    };
    if let Err(e) = signal {
        let _ = tx.send(format!("[ERROR] {} RMS reconnect failed: {}", target_item, e));
        return failed(target_item, vec![format!("RMS reconnect failed: {}", e)]);
    }

    let _ = tx.send(format!("[INFO] {} Reconnect signal transmitted. Waiting 2s to verify RMS state...", target_item));
    tokio::time::sleep(Duration::from_millis(2000)).await;

    let status = check_rms_connection_status(client, base_url, api_url, token, is_ubus).await;
    let _ = tx.send(format!("[SUCCESS] {} RMS status: '{}'.", target_item, status));

    DeviceRecord {
        ip: target_item,
        status: "Success".to_string(),
        details: vec![format!("RMS: {}", status)],
    }
}

pub(super) async fn extract_data(action: &Action<'_>, target_item: String) -> DeviceRecord {
    let client = action.session.client;
    let base_url = action.session.base_url;
    let api_url = action.session.api_url;
    let token = action.session.token;
    let is_ubus = action.session.is_ubus;
    let tx = action.tx;
    let _ = tx.send(format!("[INFO] {} Extracting system hardware & cellular modem telemetry...", target_item));
    let mut fw = "N/A".to_string();
    let mut sn = "N/A".to_string();
    let mut mac = "N/A".to_string();
    let mut imei = "N/A".to_string();
    let mut iccid = "N/A".to_string();
    let mut imsi = "N/A".to_string();
    let mut operator = "N/A".to_string();
    let mut rsrp = "N/A".to_string();
    let mut rssi = "N/A".to_string();
    let mut rsrq = "N/A".to_string();
    let mut sinr = "N/A".to_string();

    if is_ubus {
        fw = ubus_read(client, base_url, token, "cat", &["/etc/version"]).await;
        sn = ubus_read(client, base_url, token, "mnf_info", &["-s"]).await;
        mac = ubus_read(client, base_url, token, "mnf_info", &["-m"]).await;
        imei = ubus_read(client, base_url, token, "gsmctl", &["-i"]).await;
        iccid = ubus_read(client, base_url, token, "gsmctl", &["-A", "AT+CCID"]).await.replace("+CCID:", "").trim().to_string();
        imsi = ubus_read(client, base_url, token, "gsmctl", &["-x"]).await;
        operator = ubus_read(client, base_url, token, "gsmctl", &["-o"]).await;
        let signal_raw = ubus_read(client, base_url, token, "gsmctl", &["-q"]).await;
        for line in signal_raw.lines() {
            if line.contains("RSRP:") { rsrp = line.replace("RSRP:", "").trim().to_string(); }
            else if line.contains("RSRQ:") { rsrq = line.replace("RSRQ:", "").trim().to_string(); }
            else if line.contains("SINR:") { sinr = line.replace("SINR:", "").trim().to_string(); }
            else if line.contains("RSSI:") { rssi = line.replace("RSSI:", "").trim().to_string(); }
        }
        if rssi == "N/A" && signal_raw.trim().trim_start_matches('-').parse::<i32>().is_ok() {
            rssi = signal_raw.trim().to_string();
        }
    } else {
        let sys_url = format!("{}/system/device/status", api_url);
        if let Ok(res) = client.get(&sys_url).bearer_auth(token).send().await
            && let Ok(val) = res.json::<Value>().await {
                fw = val.pointer("/data/static/fw_version").and_then(|v| v.as_str()).unwrap_or("N/A").to_string();
                sn = val.pointer("/data/mnfinfo/serial").and_then(|v| v.as_str()).unwrap_or("N/A").to_string();
                mac = val.pointer("/data/mnfinfo/mac").and_then(|v| v.as_str()).unwrap_or("N/A").to_string();
            }

        let modem_url = format!("{}/modems/status", api_url);
        if let Ok(res) = client.get(&modem_url).bearer_auth(token).send().await
            && let Ok(val) = res.json::<Value>().await
                && let Some(m) = val.pointer("/data/0") {
                    imei = m.get("imei").and_then(|v| v.as_str()).unwrap_or("N/A").to_string();
                    iccid = m.get("iccid").and_then(|v| v.as_str()).unwrap_or("N/A").to_string();
                    imsi = m.get("imsi").and_then(|v| v.as_str()).unwrap_or("N/A").to_string();
                    operator = m.get("operator").or_else(|| m.get("provider")).and_then(|v| v.as_str()).unwrap_or("N/A").to_string();
                    rsrp = m.get("rsrp").map(|v| v.to_string()).unwrap_or_else(|| "N/A".to_string());
                    rssi = m.get("signal").or_else(|| m.get("rssi")).map(|v| v.to_string()).unwrap_or_else(|| "N/A".to_string());
                    rsrq = m.get("rsrq").map(|v| v.to_string()).unwrap_or_else(|| "N/A".to_string());
                    sinr = m.get("sinr").map(|v| v.to_string()).unwrap_or_else(|| "N/A".to_string());
                }
    }
    if [&fw, &sn, &mac, &imei].iter().all(|v| known(v).is_none()) {
        let _ = tx.send(format!("[ERROR] {} Logged in, but device information could not be read.", target_item));
        return failed(target_item, vec!["Device information could not be read".to_string()]);
    }

    let _ = tx.send(format!("[SUCCESS] {} FW: {}, SN: {}, MAC: {}, IMEI: {}, Operator: {}, RSRP: {}, SINR: {}.", target_item, fw, sn, mac, imei, operator, rsrp, sinr));
    DeviceRecord {
        ip: target_item,
        status: "Success".to_string(),
        details: vec![fw, sn, mac, imei, iccid, imsi, operator, rssi, rsrp, rsrq, sinr],
    }
}
