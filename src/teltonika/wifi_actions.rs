//! Actions of the Access Point tab.
use super::*;

pub(super) async fn check_wifi(action: &Action<'_>, target_item: String) -> DeviceRecord {
    let client = action.session.client;
    let base_url = action.session.base_url;
    let api_url = action.session.api_url;
    let token = action.session.token;
    let is_ubus = action.session.is_ubus;
    let tx = action.tx;
    let _ = tx.send(format!("[INFO] {} Pulling Wi-Fi interfaces and MAC filters...", target_item));
    if is_ubus {
        let (ssids, mac_str) = match extract_ubus_wifi(client, base_url, token).await {
            Ok(wifi) => wifi,
            Err(e) => {
                let _ = tx.send(format!("[ERROR] {} {}", target_item, e));
                return failed(target_item, vec![e]);
            }
        };
        let _ = tx.send(format!("[SUCCESS] {} Extracted {} SSIDs via UBUS.", target_item, ssids.len() / 2));
        let mut det = vec![mac_str];
        det.extend(ssids);
        DeviceRecord {
            ip: target_item,
            status: "Success".to_string(),
            details: det,
        }
    } else {
        match extract_rest_wifi(client, api_url, token).await {
            Ok((ssids, mac_str)) => {
                let _ = tx.send(format!("[SUCCESS] {} Extracted {} SSIDs via REST API.", target_item, ssids.len() / 2));
                let mut det = vec![mac_str];
                det.extend(ssids);
                DeviceRecord {
                    ip: target_item,
                    status: "Success".to_string(),
                    details: det,
                }
            }
            Err(err) => {
                let _ = tx.send(format!("[ERROR] {} Failed to extract Wi-Fi config: {}", target_item, err));
                DeviceRecord {
                    ip: target_item,
                    status: "Failed".to_string(),
                    details: vec![err],
                }
            }
        }
    }
}

pub(super) async fn fetch_mac(action: &Action<'_>, target_item: String) -> DeviceRecord {
    let client = action.session.client;
    let base_url = action.session.base_url;
    let api_url = action.session.api_url;
    let token = action.session.token;
    let is_ubus = action.session.is_ubus;
    let tx = action.tx;
    let _ = tx.send(format!("[INFO] {} Extracting MAC addresses from Access Point...", target_item));
    let mut all_macs = Vec::new();
    if is_ubus {
        let dev_mac = ubus_read(client, base_url, token, "mnf_info", &["-m"]).await;
        if dev_mac != "N/A" && !dev_mac.is_empty() {
            all_macs.push(dev_mac);
        }
        let wifi_macs_str = extract_ubus_wifi(client, base_url, token).await.map(|w| w.1).unwrap_or_default();
        for m in wifi_macs_str.lines() {
            let clean = m.trim().to_uppercase();
            if !clean.is_empty() && clean != "NONE" && !all_macs.contains(&clean) {
                all_macs.push(clean);
            }
        }
    } else {
        let sys_url = format!("{}/system/device/status", api_url);
        if let Ok(res) = client.get(&sys_url).bearer_auth(token).send().await
            && let Ok(val) = res.json::<Value>().await
                && let Some(m) = val.pointer("/data/mnfinfo/mac").and_then(|v| v.as_str()) {
                    all_macs.push(m.to_string());
                }
        let wifi_url = format!("{}/wireless/interfaces/config", api_url);
        if let Ok(res) = client.get(&wifi_url).bearer_auth(token).send().await
            && let Ok(val) = res.json::<Value>().await
                && let Some(interfaces) = val.get("data").and_then(|v| v.as_array()) {
                    for iface in interfaces {
                        if let Some(mac_arr) = iface.get("maclist").and_then(|v| v.as_array()) {
                            for m in mac_arr {
                                if let Some(m_str) = m.as_str() {
                                    let clean = m_str.trim().to_uppercase();
                                    if !clean.is_empty() && !all_macs.contains(&clean) {
                                        all_macs.push(clean);
                                    }
                                }
                            }
                        }
                    }
                }
    }
    let mac_str = if all_macs.is_empty() { "None".to_string() } else { all_macs.join("\n") };
    let _ = tx.send(format!("[SUCCESS] {} Fetched {} MAC addresses.", target_item, all_macs.len()));
    DeviceRecord {
        ip: target_item,
        status: "Success".to_string(),
        details: vec![mac_str],
    }
}

pub(super) async fn add_mac(action: &Action<'_>, target_item: String) -> DeviceRecord {
    let session = action.session;
    let params = action.params;
    let tx = action.tx;
    if params.mac_addresses.is_empty() {
        let _ = tx.send(format!("[ERROR] {} No MAC addresses specified to add.", target_item));
        return DeviceRecord {
            ip: target_item,
            status: "Failed".to_string(),
            details: vec!["No MAC addresses provided".to_string()],
        };
    }

    let mut macs = Vec::new();
    for raw in &params.mac_addresses {
        match normalize_mac(raw) {
            Some(mac) if !macs.contains(&mac) => macs.push(mac),
            Some(_) => {}
            None => {
                let _ = tx.send(format!("[ERROR] {} Invalid MAC address '{}'. Nothing was changed.", target_item, raw));
                return failed(target_item, vec![format!("Invalid MAC address '{}'", raw)]);
            }
        }
    }

    let _ = tx.send(format!("[INFO] {} Adding {} MAC addresses to active whitelists...", target_item, macs.len()));
    return match add_macs(session, &macs, params.enable_mac_filter).await {
        Ok(summary) => {
            let _ = tx.send(format!("[SUCCESS] {} {}", target_item, summary));
            succeeded(target_item, vec![macs.join("\n"), summary])
        }
        Err(e) => {
            let _ = tx.send(format!("[ERROR] {} {}", target_item, e));
            failed(target_item, vec![e])
        }
    };
}

pub(super) async fn extract_data_ap(action: &Action<'_>, target_item: String) -> DeviceRecord {
    let client = action.session.client;
    let base_url = action.session.base_url;
    let api_url = action.session.api_url;
    let token = action.session.token;
    let is_ubus = action.session.is_ubus;
    let tx = action.tx;
    let _ = tx.send(format!("[INFO] {} Extracting Access Point configuration & status...", target_item));
    let mut fw = "N/A".to_string();
    let mut sn = "N/A".to_string();
    let mut mac = "N/A".to_string();

    if is_ubus {
        fw = ubus_read(client, base_url, token, "cat", &["/etc/version"]).await;
        sn = ubus_read(client, base_url, token, "mnf_info", &["-s"]).await;
        mac = ubus_read(client, base_url, token, "mnf_info", &["-m"]).await;
    } else {
        let sys_url = format!("{}/system/device/status", api_url);
        if let Ok(res) = client.get(&sys_url).bearer_auth(token).send().await
            && let Ok(val) = res.json::<Value>().await {
                fw = val.pointer("/data/static/fw_version").and_then(|v| v.as_str()).unwrap_or("N/A").to_string();
                sn = val.pointer("/data/mnfinfo/serial").and_then(|v| v.as_str()).unwrap_or("N/A").to_string();
                mac = val.pointer("/data/mnfinfo/mac").and_then(|v| v.as_str()).unwrap_or("N/A").to_string();
            }
    }

    if [&fw, &sn, &mac].iter().all(|v| known(v).is_none()) {
        let _ = tx.send(format!("[ERROR] {} Logged in, but device information could not be read.", target_item));
        return failed(target_item, vec!["Device information could not be read".to_string()]);
    }

    let ssids = if is_ubus {
        let (s, _) = match extract_ubus_wifi(client, base_url, token).await {
            Ok(wifi) => wifi,
            Err(e) => {
                let _ = tx.send(format!("[ERROR] {} {}", target_item, e));
                return failed(target_item, vec![e]);
            }
        };
        s
    } else {
        match extract_rest_wifi(client, api_url, token).await {
            Ok((s, _)) => s,
            Err(err) => {
                let _ = tx.send(format!("[INFO] {} REST Wi-Fi fetch warning: {}", target_item, err));
                Vec::new()
            }
        }
    };
    let mut det = vec![fw.clone(), sn.clone(), mac.clone()];
    det.extend(ssids.clone());

    let _ = tx.send(format!("[SUCCESS] {} FW: {}, SN: {}, MAC: {}, Extracted {} SSIDs.", target_item, fw, sn, mac, ssids.len() / 2));
    DeviceRecord {
        ip: target_item,
        status: "Success".to_string(),
        details: det,
    }
}
