//! Reads and changes the MAC filter of Wi-Fi interfaces.
use super::*;

pub fn deduplicate_macs(macs: &[String]) -> String {
    let mut unique_macs = Vec::new();
    for m in macs {
        let clean = m.trim().to_uppercase();
        if !clean.is_empty() && !unique_macs.contains(&clean) {
            unique_macs.push(clean);
        }
    }
    if unique_macs.is_empty() {
        "None".to_string()
    } else {
        unique_macs.join("\n")
    }
}

pub async fn extract_rest_wifi(client: &Client, api_url: &str, token: &str) -> Result<(Vec<String>, String), String> {
    let wifi_url = format!("{}/wireless/interfaces/config", api_url);
    let res = client
        .get(&wifi_url)
        .bearer_auth(token)
        .send()
        .await
        .map_err(|e| format!("REST Wi-Fi request failed: {}", e))?;

    if !res.status().is_success() {
        return Err(format!("REST Wi-Fi HTTP {}", res.status().as_u16()));
    }

    let val = res
        .json::<Value>()
        .await
        .map_err(|e| format!("Invalid REST Wi-Fi JSON: {}", e))?;

    let mut ssids = Vec::new();
    let mut macs = Vec::new();
    if let Some(interfaces) = val.get("data").and_then(|v| v.as_array()) {
        for iface in interfaces {
            let s = iface.get("ssid").and_then(|v| v.as_str()).unwrap_or("N/A");
            let k = iface.get("key").and_then(|v| v.as_str()).unwrap_or("N/A");
            ssids.push(s.to_string());
            ssids.push(k.to_string());
            if let Some(maclist_val) = iface.get("maclist") {
                if let Some(mac_arr) = maclist_val.as_array() {
                    for m in mac_arr {
                        if let Some(m_str) = m.as_str() {
                            macs.push(m_str.to_string());
                        }
                    }
                } else if let Some(s) = maclist_val.as_str() {
                    for item in s.split([' ', ',', '\n', ';']) {
                        if !item.trim().is_empty() {
                            macs.push(item.trim().to_string());
                        }
                    }
                }
            }
        }
    }
    Ok((ssids, deduplicate_macs(&macs)))
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct WifiIface {
    pub mode: String,
    pub ssid: Option<String>,
    pub key: Option<String>,
    pub macfilter: String,
    pub maclist: Vec<String>,
}

/// Parses the `wifi-iface` sections of /etc/config/wireless in file order (the uci index order).
pub fn parse_wifi_ifaces(config: &str) -> Vec<WifiIface> {
    let mut ifaces: Vec<WifiIface> = Vec::new();
    let mut in_iface = false;
    for line in config.lines() {
        let trimmed = line.trim();
        let mut words = trimmed.split_whitespace();
        let (kind, name) = (words.next().unwrap_or(""), words.next().unwrap_or(""));
        if kind == "config" {
            in_iface = name == "wifi-iface";
            if in_iface {
                ifaces.push(WifiIface::default());
            }
            continue;
        }
        let Some(iface) = ifaces.last_mut().filter(|_| in_iface) else { continue };
        let value = match trimmed.split('\'').nth(1) {
            Some(quoted) => quoted.to_string(),
            None => words.next().unwrap_or("").trim_matches('"').to_string(),
        };
        match (kind, name) {
            ("option", "mode") => iface.mode = value,
            ("option", "ssid") => iface.ssid = Some(value),
            ("option", "key") => iface.key = Some(value),
            ("option", "macfilter") => iface.macfilter = value,
            ("list" | "option", "maclist") => iface.maclist.extend(value.split_whitespace().map(|m| m.to_uppercase())),
            _ => {}
        }
    }
    ifaces
}

pub async fn extract_ubus_wifi(client: &Client, base_url: &str, token: &str) -> Result<(Vec<String>, String), String> {
    let wireless = ubus_exec(client, base_url, token, "cat", &["/etc/config/wireless"], UBUS_READ_LIMIT)
        .await
        .map_err(|e| format!("Cannot read Wi-Fi config: {}", e))?;
    let mut ssids = Vec::new();
    let mut macs = Vec::new();
    for iface in parse_wifi_ifaces(&wireless) {
        ssids.push(iface.ssid.unwrap_or_else(|| "N/A".to_string()));
        ssids.push(iface.key.unwrap_or_else(|| "N/A".to_string()));
        macs.extend(iface.maclist);
    }
    Ok((ssids, deduplicate_macs(&macs)))
}

pub fn normalize_mac(raw: &str) -> Option<String> {
    let clean = raw.trim().to_uppercase().replace('-', ":");
    let parts: Vec<&str> = clean.split(':').collect();
    let valid = parts.len() == 6 && parts.iter().all(|p| p.len() == 2 && p.chars().all(|c| c.is_ascii_hexdigit()));
    valid.then_some(clean)
}

#[derive(Debug, PartialEq)]
pub enum MacPlan {
    /// MACs to add on top of the existing list.
    Add(Vec<String>),
    AlreadyPresent,
    Skip(&'static str),
}

/// Adding to a block list would block the device, and enabling an unused filter would cut off
/// every client that is not listed. Only an active whitelist is extended by default.
pub fn plan_mac_update(iface: &WifiIface, wanted: &[String], enable_filter: bool) -> MacPlan {
    if matches!(iface.mode.to_lowercase().as_str(), "sta" | "client" | "mesh" | "adhoc" | "monitor") {
        return MacPlan::Skip("not an access point interface");
    }
    let missing: Vec<String> = wanted.iter().filter(|m| !iface.maclist.contains(m)).cloned().collect();
    match iface.macfilter.to_lowercase().as_str() {
        "allow" if missing.is_empty() => MacPlan::AlreadyPresent,
        "allow" => MacPlan::Add(missing),
        "deny" => MacPlan::Skip("MAC filter is a block list"),
        "" | "0" | "none" | "disable" | "disabled" if enable_filter => MacPlan::Add(missing),
        "" | "0" | "none" | "disable" | "disabled" => MacPlan::Skip("MAC filter is off"),
        _ => MacPlan::Skip("unknown MAC filter mode"),
    }
}

/// Adds MACs to the whitelists. `Ok` only when every eligible SSID was handled.
pub async fn add_macs(session: &Session<'_>, macs: &[String], enable_filter: bool) -> Result<String, String> {
    let (mut updated, mut present) = (0, 0);
    let mut skipped: Vec<String> = Vec::new();
    let mut errors: Vec<String> = Vec::new();

    if session.is_ubus {
        let config = session.ubus("cat", &["/etc/config/wireless"]).await.map_err(|e| format!("Cannot read Wi-Fi config: {}", e))?;
        for (i, iface) in parse_wifi_ifaces(&config).iter().enumerate() {
            let label = iface.ssid.clone().unwrap_or_else(|| format!("#{}", i + 1));
            let missing = match plan_mac_update(iface, macs, enable_filter) {
                MacPlan::Skip(why) => {
                    skipped.push(format!("{}: {}", label, why));
                    continue;
                }
                MacPlan::AlreadyPresent => {
                    present += 1;
                    continue;
                }
                MacPlan::Add(missing) => missing,
            };
            let section = format!("wireless.@wifi-iface[{}]", i);
            // The list is filled before the filter is switched on.
            let mut commands: Vec<(&str, String)> = missing.iter().map(|m| ("add_list", format!("{}.maclist={}", section, m))).collect();
            if !iface.macfilter.eq_ignore_ascii_case("allow") {
                commands.push(("set", format!("{}.macfilter=allow", section)));
            }
            for (verb, arg) in &commands {
                if let Err(e) = session.ubus("uci", &[verb, arg]).await {
                    let _ = session.ubus("uci", &["revert", "wireless"]).await;
                    return Err(format!("{}: {} (no changes were saved)", label, e));
                }
            }
            updated += 1;
        }
        if updated > 0 {
            if let Err(e) = session.ubus("uci", &["commit", "wireless"]).await {
                let _ = session.ubus("uci", &["revert", "wireless"]).await;
                return Err(format!("Saving Wi-Fi config failed: {}", e));
            }
            if let Err(e) = session.ubus("ash", &["-c", "/sbin/wifi reload >/dev/null 2>&1 &"]).await {
                errors.push(format!("saved, but Wi-Fi reload was not confirmed: {}", e));
            }
        }
    } else {
        let list_url = format!("{}/wireless/interfaces/config", session.api_url);
        let res = session.client.get(&list_url).bearer_auth(session.token).send().await.map_err(|e| format!("Cannot read Wi-Fi config: {}", e.without_url()))?;
        if !res.status().is_success() {
            return Err(format!("Cannot read Wi-Fi config: REST HTTP {}", res.status().as_u16()));
        }
        let val = res.json::<Value>().await.map_err(|_| "Cannot read Wi-Fi config: invalid JSON".to_string())?;
        let entries = val.get("data").and_then(|v| v.as_array()).ok_or("Cannot read Wi-Fi config: no interface list")?;
        for entry in entries {
            let text = |key: &str| entry.get(key).and_then(|v| v.as_str()).unwrap_or("").to_string();
            let id = text("id");
            let iface = WifiIface {
                mode: text("mode"),
                ssid: Some(text("ssid")),
                key: None,
                macfilter: text("macfilter"),
                maclist: match entry.get("maclist") {
                    Some(Value::Array(list)) => list.iter().filter_map(|m| m.as_str()).map(|m| m.trim().to_uppercase()).collect(),
                    Some(Value::String(s)) => s.split([' ', ',', '\n', ';']).filter(|m| !m.is_empty()).map(|m| m.to_uppercase()).collect(),
                    _ => Vec::new(),
                },
            };
            let label = if text("ssid").is_empty() { format!("#{}", id) } else { text("ssid") };
            if id.is_empty() {
                errors.push(format!("{}: interface has no id", label));
                continue;
            }
            match plan_mac_update(&iface, macs, enable_filter) {
                MacPlan::Skip(why) => skipped.push(format!("{}: {}", label, why)),
                MacPlan::AlreadyPresent => present += 1,
                MacPlan::Add(missing) => {
                    let mut maclist = iface.maclist.clone();
                    maclist.extend(missing);
                    let payload = json!({ "data": { "macfilter": "allow", "maclist": maclist } });
                    let sent = session.client.put(format!("{}/{}", list_url, id)).bearer_auth(session.token).json(&payload).send().await;
                    match rest_result(sent).await {
                        Ok(()) => updated += 1,
                        Err(e) => errors.push(format!("{}: {}", label, e)),
                    }
                }
            }
        }
    }

    let mut summary = format!("Updated {} SSIDs", updated);
    if present > 0 {
        summary.push_str(&format!(", {} already complete", present));
    }
    if !skipped.is_empty() {
        summary.push_str(&format!(", {} skipped ({})", skipped.len(), skipped.join("; ")));
    }
    if !errors.is_empty() {
        return Err(format!("{}. Errors: {}", summary, errors.join("; ")));
    }
    if updated + present == 0 {
        return Err(format!("No SSID with an active whitelist. {}", summary));
    }
    Ok(summary)
}
