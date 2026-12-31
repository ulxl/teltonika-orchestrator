use reqwest::Client;
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{broadcast, Mutex};
use base64::Engine;

use crate::ssh::{self, SshHandle};

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct JobParams {
    pub mode: String,
    pub device_type: String,
    pub ips: Vec<String>,
    pub all_input_ips: Vec<String>,
    pub passwords: Vec<String>,
    pub standard_passwords: Vec<String>,
    pub mac_addresses: Vec<String>,
    /// Also turn the whitelist on for SSIDs whose MAC filter is off.
    pub enable_mac_filter: bool,
    pub username: String,
    pub port: String,
    pub ssh_port: u16,
    pub workers: usize,
    pub firmware_path: Option<String>,
    pub backup_file_path: Option<String>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct DeviceRecord {
    pub ip: String,
    pub status: String,
    pub details: Vec<String>,
}

/// What a login proved about a device. The RMS export uses only this.
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct DeviceInfo {
    pub serial: Option<String>,
    pub mac: Option<String>,
    pub password: String,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct DeviceResult {
    #[serde(flatten)]
    pub record: DeviceRecord,
    pub device: Option<DeviceInfo>,
}

/// Read-only actions can be dropped at any moment. Others must finish their current device.
fn can_abort_immediately(mode: &str) -> bool {
    matches!(mode, "verify" | "extract_data" | "extract_data_ap" | "check_wifi" | "bundle_check" | "fetch_mac")
}

async fn wait_for_cancel(is_running: &AtomicBool) {
    while is_running.load(Ordering::Relaxed) {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

fn is_valid_gzip(bytes: &[u8]) -> bool {
    bytes.len() >= 18 && bytes.starts_with(&[0x1f, 0x8b])
}

fn shell_escape_single_quoted(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

fn mask_password(pwd: &str) -> &'static str {
    if pwd.is_empty() {
        "(empty)"
    } else {
        "********"
    }
}

pub fn create_http_client() -> Client {
    Client::builder()
        .danger_accept_invalid_certs(true)
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(10))
        .pool_idle_timeout(Duration::from_secs(15))
        .pool_max_idle_per_host(4)
        .build()
        .unwrap_or_else(|_| Client::new())
}

pub async fn is_port_open(host: &str, port: u16, timeout_ms: u64) -> bool {
    let addr = format!("{}:{}", host, port);
    match tokio::time::timeout(Duration::from_millis(timeout_ms), tokio::net::TcpStream::connect(&addr)).await {
        Ok(Ok(_)) => true,
        _ => false,
    }
}

#[derive(Debug)]
pub enum UbusError {
    /// No usable answer. The command may or may not have run.
    NoReply(String),
    /// The device answered and reported a failure.
    Failed(String),
}

impl std::fmt::Display for UbusError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            UbusError::NoReply(e) => write!(f, "no reply from device ({})", e),
            UbusError::Failed(e) => write!(f, "{}", e),
        }
    }
}

const UBUS_READ_LIMIT: Duration = Duration::from_millis(4500);
const UBUS_ACTION_LIMIT: Duration = Duration::from_secs(20);

pub async fn ubus_exec(client: &Client, base_url: &str, session_id: &str, cmd: &str, args: &[&str], limit: Duration) -> Result<String, UbusError> {
    let payload = json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "call",
        "params": [session_id, "file", "exec", {
            "command": cmd,
            "params": args
        }]
    });
    let res = client
        .post(format!("{}/ubus", base_url))
        .timeout(limit)
        .json(&payload)
        .send()
        .await
        .map_err(|e| UbusError::NoReply(e.without_url().to_string()))?;
    if !res.status().is_success() {
        return Err(UbusError::Failed(format!("UBUS HTTP {}", res.status().as_u16())));
    }
    let val = res.json::<Value>().await.map_err(|e| UbusError::NoReply(e.without_url().to_string()))?;

    match val.pointer("/result/0").and_then(|v| v.as_i64()) {
        Some(0) => {}
        Some(6) => return Err(UbusError::Failed("UBUS permission denied".to_string())),
        Some(code) => return Err(UbusError::Failed(format!("UBUS error {}", code))),
        None => return Err(UbusError::Failed("UBUS call rejected".to_string())),
    }
    let text = |key: &str| val.pointer(&format!("/result/1/{}", key)).and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    match val.pointer("/result/1/code").and_then(|v| v.as_i64()) {
        Some(0) => Ok(text("stdout")),
        Some(code) => Err(UbusError::Failed(format!("{} exit code {} {}", cmd, code, text("stderr")).trim().to_string())),
        None => Err(UbusError::Failed(format!("{} returned no exit code", cmd))),
    }
}

/// For display values only: failures and empty output both become "N/A".
pub async fn ubus_read(client: &Client, base_url: &str, session_id: &str, cmd: &str, args: &[&str]) -> String {
    match ubus_exec(client, base_url, session_id, cmd, args, UBUS_READ_LIMIT).await {
        Ok(out) if !out.is_empty() => out,
        _ => "N/A".to_string(),
    }
}

/// RutOS can answer HTTP 200 with `"success": false`, so the body is checked too.
async fn rest_result(sent: Result<reqwest::Response, reqwest::Error>) -> Result<(), UbusError> {
    let res = sent.map_err(|e| UbusError::NoReply(e.without_url().to_string()))?;
    let status = res.status();
    let body = res.json::<Value>().await.unwrap_or(Value::Null);
    if status.is_success() && body.get("success").and_then(|v| v.as_bool()) != Some(false) {
        return Ok(());
    }
    let reason = body.pointer("/errors/0/error").and_then(|v| v.as_str()).unwrap_or("");
    Err(UbusError::Failed(format!("REST HTTP {} {}", status.as_u16(), reason).trim().to_string()))
}

/// Splits `host` or `host:port`. A bad port is an error, never a silent default.
pub fn parse_target(item: &str) -> Result<(String, Option<u16>), String> {
    let clean = item.trim().trim_start_matches("https://").trim_start_matches("http://").trim_end_matches('/');
    let (host, port) = match clean.split_once(':') {
        Some((host, port)) => match port.parse::<u16>() {
            Ok(p) if p > 0 => (host, Some(p)),
            _ => return Err(format!("Invalid port '{}'", port)),
        },
        None => (clean, None),
    };
    if host.is_empty() || !host.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-')) {
        return Err(format!("Invalid address '{}'", item));
    }
    Ok((host.to_string(), port))
}

/// Behind port forwarding, another port on the same IP is another device. Only read-only
/// actions on a bare address may look for the device on a different port.
fn allows_port_fallback(mode: &str, has_explicit_port: bool, is_ap: bool) -> bool {
    !has_explicit_port && !is_ap && matches!(mode, "verify" | "extract_data")
}

/// An authenticated management session with one device.
pub struct Session<'a> {
    pub client: &'a Client,
    pub host: &'a str,
    pub base_url: &'a str,
    pub api_url: &'a str,
    pub token: &'a str,
    pub is_ubus: bool,
}

impl Session<'_> {
    async fn ubus(&self, cmd: &str, args: &[&str]) -> Result<String, UbusError> {
        ubus_exec(self.client, self.base_url, self.token, cmd, args, UBUS_ACTION_LIMIT).await
    }

    /// Serial number and MAC address, `None` where unavailable.
    async fn identity(&self) -> (Option<String>, Option<String>) {
        if self.is_ubus {
            let serial = ubus_read(self.client, self.base_url, self.token, "mnf_info", &["-s"]).await;
            let mac = ubus_read(self.client, self.base_url, self.token, "mnf_info", &["-m"]).await;
            return (known(&serial), known(&mac));
        }
        let url = format!("{}/system/device/status", self.api_url);
        let val = match self.client.get(&url).bearer_auth(self.token).send().await {
            Ok(res) => res.json::<Value>().await.unwrap_or(Value::Null),
            Err(_) => Value::Null,
        };
        let field = |key: &str| val.pointer(&format!("/data/mnfinfo/{}", key)).and_then(|v| v.as_str()).and_then(known);
        (field("serial"), field("mac"))
    }

    /// Opens SSH and proves it reaches the same device as this web session.
    async fn matching_ssh(&self, ssh_port: u16, users: &[&str], password: &str) -> Result<SshHandle, String> {
        let handle = ssh::connect(self.host, ssh_port, users, password).await?;
        let expected = self.identity().await;
        let mut found = [None, None];
        for (slot, flag) in found.iter_mut().zip(["-s", "-m"]) {
            let out = ssh::exec(&handle, &format!("mnf_info {}", flag), Duration::from_secs(10)).await;
            *slot = out.ok().and_then(|o| o.into_success().ok()).and_then(|s| known(&s));
        }
        let [serial, mac] = found;
        if same_device(&expected, &(serial, mac)) {
            Ok(handle)
        } else {
            Err(format!("SSH port {} could not be confirmed as the same device, nothing was changed", ssh_port))
        }
    }
}

fn known(value: &str) -> Option<String> {
    let clean = value.trim();
    (!clean.is_empty() && clean != "N/A").then(|| clean.to_string())
}

fn same_device(web: &(Option<String>, Option<String>), ssh: &(Option<String>, Option<String>)) -> bool {
    if let (Some(a), Some(b)) = (&web.0, &ssh.0) {
        return a.eq_ignore_ascii_case(b);
    }
    let hex = |m: &str| m.chars().filter(|c| c.is_ascii_hexdigit()).collect::<String>().to_uppercase();
    match (&web.1, &ssh.1) {
        (Some(a), Some(b)) => hex(a).len() == 12 && hex(a) == hex(b),
        _ => false,
    }
}

pub async fn try_login(
    client: &Client,
    base_url: &str,
    username: &str,
    password: &str,
    tx: &broadcast::Sender<String>,
    display_name: &str,
) -> Option<(String, String, bool)> {
    let rest_login_url = format!("{}/api/login", base_url);
    let payload = json!({ "username": username, "password": password });

    let _ = tx.send(format!("[DEBUG] {} Testing REST API login with candidate password ({})...", display_name, mask_password(password)));

    if let Ok(res) = client.post(&rest_login_url).json(&payload).send().await {
        let code = res.status().as_u16();
        if code == 200 {
            if let Ok(val) = res.json::<Value>().await {
                let token = val.pointer("/data/token")
                    .or_else(|| val.get("token"))
                    .and_then(|t| t.as_str());
                if let Some(tok) = token {
                    let _ = tx.send(format!("[SUCCESS] {} Authenticated via REST API (/api/login).", display_name));
                    return Some((format!("{}/api", base_url), tok.to_string(), false));
                }
            }
        } else if code == 401 || code == 403 {
            let _ = tx.send(format!("[INFO] {} Password rejected (HTTP {}).", display_name, code));
            return None;
        }
    }

    let alt_login_url = format!("{}/login", base_url);
    if let Ok(res) = client.post(&alt_login_url).json(&payload).send().await {
        if res.status().as_u16() == 200 {
            if let Ok(val) = res.json::<Value>().await {
                let token = val.pointer("/data/token")
                    .or_else(|| val.get("token"))
                    .and_then(|t| t.as_str());
                if let Some(tok) = token {
                    let _ = tx.send(format!("[SUCCESS] {} Authenticated via REST API (/login).", display_name));
                    return Some((base_url.to_string(), tok.to_string(), false));
                }
            }
        }
    }

    let _ = tx.send(format!("[DEBUG] {} Trying UBUS JSON-RPC login with candidate password ({})...", display_name, mask_password(password)));
    let ubus_url = format!("{}/ubus", base_url);
    let ubus_payload = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "call",
        "params": ["00000000000000000000000000000000", "session", "login", {
            "username": username,
            "password": password
        }]
    });

    if let Ok(res) = client.post(&ubus_url).json(&ubus_payload).send().await {
        if res.status().as_u16() == 200 {
            if let Ok(val) = res.json::<Value>().await {
                if let Some(token) = val.pointer("/result/1/ubus_rpc_session").and_then(|t| t.as_str()) {
                    let _ = tx.send(format!("[SUCCESS] {} Authenticated via UBUS JSON-RPC.", display_name));
                    return Some((base_url.to_string(), token.to_string(), true));
                }
            }
        }
    }

    None
}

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
                    for item in s.split(|c| c == ' ' || c == ',' || c == '\n' || c == ';') {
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

pub async fn check_rms_connection_status(client: &Client, base_url: &str, api_url: &str, token: &str, is_ubus: bool) -> String {
    if !is_ubus && !api_url.is_empty() {
        let status_url = format!("{}/rms/status", api_url);
        if let Ok(res) = client.get(&status_url).bearer_auth(token).send().await {
            if let Ok(val) = res.json::<Value>().await {
                if let Some(st) = val.pointer("/data/status").and_then(|v| v.as_str()) {
                    return st.to_string();
                }
                if let Some(conn) = val.pointer("/data/connected").and_then(|v| v.as_bool()) {
                    return if conn { "connected".to_string() } else { "disconnected".to_string() };
                }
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

fn failed(ip: String, details: Vec<String>) -> DeviceRecord {
    DeviceRecord { ip, status: "Failed".to_string(), details }
}

fn succeeded(ip: String, details: Vec<String>) -> DeviceRecord {
    DeviceRecord { ip, status: "Success".to_string(), details }
}

fn passwd_command(user: &str, new_password: &str) -> String {
    format!(
        "(printf '%s\\n' {0}; sleep 1; printf '%s\\n' {0}) | passwd {1}",
        shell_escape_single_quoted(new_password),
        shell_escape_single_quoted(user)
    )
}

/// Changes the password, then logs in with the new one. Only that login counts as success.
pub async fn standardize_password(
    session: &Session<'_>,
    username: &str,
    current: &str,
    target: &str,
    ssh_port: u16,
    tx: &broadcast::Sender<String>,
    label: &str,
) -> Result<(), String> {
    // `Ok` means accepted, `NoReply` means it might have been applied.
    let mut outcome = if session.is_ubus {
        session.ubus("ash", &["-c", &passwd_command(username, target)]).await.map(|_| ())
    } else {
        let mut user_id = username.to_string();
        let users_url = format!("{}/users/config", session.api_url);
        if let Ok(res) = session.client.get(&users_url).bearer_auth(session.token).send().await {
            if let Ok(val) = res.json::<Value>().await {
                let users = val.get("data").and_then(|v| v.as_array()).cloned().unwrap_or_default();
                let found = users.iter().find(|u| u.get("username").and_then(|v| v.as_str()) == Some(username));
                if let Some(id) = found.and_then(|u| u.get("id")).and_then(|v| v.as_str()) {
                    user_id = id.to_string();
                }
            }
        }
        let payload = json!({
            "data": {
                "current_password": current,
                "password": target,
                "password_confirm": target
            }
        });
        rest_result(session.client.put(format!("{}/{}", users_url, user_id)).bearer_auth(session.token).json(&payload).send().await).await
    };

    let refused = match &outcome {
        Err(UbusError::Failed(e)) => Some(e.clone()),
        _ => None,
    };
    if let Some(first_error) = refused {
        let _ = tx.send(format!("[INFO] {} Web method refused ({}). Trying SSH...", label, first_error));
        let handle = session
            .matching_ssh(ssh_port, &["root"], current)
            .await
            .map_err(|e| format!("{}; {}", first_error, e))?;
        outcome = match ssh::exec(&handle, &passwd_command(username, target), Duration::from_secs(20)).await {
            Ok(out) if out.exit_code.is_none() => Err(UbusError::NoReply("SSH closed early".to_string())),
            Ok(out) => out.into_success().map(|_| ()).map_err(UbusError::Failed),
            Err(e) => Err(UbusError::NoReply(e)),
        };
        if let Err(UbusError::Failed(e)) = &outcome {
            return Err(format!("{}; SSH: {}", first_error, e));
        }
    }

    for _ in 0..3 {
        tokio::time::sleep(Duration::from_millis(1000)).await;
        if try_login(session.client, session.base_url, username, target, tx, label).await.is_some() {
            return Ok(());
        }
    }
    let cause = outcome.err().map(|e| format!(" ({})", e)).unwrap_or_default();
    Err(format!("Not confirmed: login with the new password failed{}. The device may use either password", cause))
}

pub async fn send_reboot(session: &Session<'_>, port: u16) -> Result<(), String> {
    let mut result = if session.is_ubus {
        session.ubus("reboot", &[]).await.map(|_| ())
    } else {
        rest_result(session.client.post(format!("{}/system/actions/reboot", session.api_url)).bearer_auth(session.token).send().await).await
    };
    if !session.is_ubus && matches!(result, Err(UbusError::Failed(_))) {
        result = rest_result(session.client.post(format!("{}/actions/reboot", session.api_url)).bearer_auth(session.token).send().await).await;
    }
    match result {
        Ok(()) => Ok(()),
        Err(UbusError::Failed(e)) => Err(e),
        // The device may restart before it can answer. It counts only if it really goes offline.
        Err(UbusError::NoReply(e)) => {
            for _ in 0..8 {
                if !is_port_open(session.host, port, 1000).await {
                    return Ok(());
                }
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
            Err(format!("No reply and the device is still online ({})", e))
        }
    }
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

/// True when the device booted after the moment that lies `elapsed` seconds in the past.
fn booted_since(proc_uptime: &str, elapsed: Duration) -> bool {
    proc_uptime
        .split_whitespace()
        .next()
        .and_then(|v| v.parse::<f64>().ok())
        .is_some_and(|uptime| uptime < elapsed.as_secs_f64())
}

struct FirmwareTimings {
    settle: Duration,
    back_online: Duration,
}

async fn execute_update_firmware(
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
    let mut last_error = "No password given".to_string();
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
async fn flash_firmware(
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
            if let Ok(handle) = ssh::connect(host, port, &[username], password).await {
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

pub async fn execute_device_task(
    client: &Client,
    target_item: String,
    params: Arc<JobParams>,
    is_running: Arc<AtomicBool>,
    tx: broadcast::Sender<String>,
) -> DeviceResult {
    let mode = params.mode.clone();
    let mut device = None;
    let record = run_device_task(client, target_item, params, is_running, tx, &mut device).await;
    let device = device.filter(|_| record.status == "Success").and_then(|info| complete_device_info(info, &mode, &record.details));
    DeviceResult { record, device }
}

/// Adds the serial and MAC that the action itself read. `None` when the device cannot be identified.
fn complete_device_info(mut info: DeviceInfo, mode: &str, details: &[String]) -> Option<DeviceInfo> {
    let first = match mode {
        "extract_data" | "extract_data_ap" => Some(1),
        "bundle_check" => Some(0),
        _ => None,
    };
    if let Some(i) = first {
        info.serial = details.get(i).and_then(|v| known(v));
        info.mac = details.get(i + 1).and_then(|v| known(v));
    }
    (info.serial.is_some() || info.mac.is_some()).then_some(info)
}

async fn run_device_task(
    client: &Client,
    target_item: String,
    params: Arc<JobParams>,
    is_running: Arc<AtomicBool>,
    tx: broadcast::Sender<String>,
    device: &mut Option<DeviceInfo>,
) -> DeviceRecord {
    if !is_running.load(Ordering::Relaxed) {
        return DeviceRecord {
            ip: target_item,
            status: "Failed".to_string(),
            details: vec!["Cancelled".to_string()],
        };
    }

    let (host, explicit_port) = match parse_target(&target_item) {
        Ok(parsed) => parsed,
        Err(e) => {
            let _ = tx.send(format!("[ERROR] {} {}. Skipping.", target_item, e));
            return failed(target_item, vec![e]);
        }
    };

    let is_ap = params.device_type == "ap"
        || matches!(params.mode.as_str(), "check_wifi" | "add_mac" | "extract_data_ap");

    let configured_port = params.port.trim();
    let port_num = match explicit_port {
        Some(p) => p,
        None if is_ap && configured_port.is_empty() => 6443,
        None => match configured_port.parse::<u16>() {
            Ok(p) if p > 0 => p,
            _ => {
                let _ = tx.send(format!("[ERROR] {} Invalid port '{}'. Skipping.", target_item, configured_port));
                return failed(target_item, vec![format!("Invalid port '{}'", configured_port)]);
            }
        },
    };
    let mut base_url = if port_num == 80 {
        format!("http://{}:80", host)
    } else {
        format!("https://{}:{}", host, port_num)
    };

    if params.mode == "update_firmware" {
        if !is_port_open(&host, port_num, 3000).await {
            let _ = tx.send(format!("[ERROR] {} SSH port {} unreachable. Skipping.", target_item, port_num));
            return failed(target_item, vec!["SSH Unreachable".to_string()]);
        }
        let timings = FirmwareTimings { settle: Duration::from_secs(20), back_online: Duration::from_secs(420) };
        return execute_update_firmware(target_item, host, port_num, params, is_running, tx, timings).await;
    }

    let mut port_active = is_port_open(&host, port_num, 1000).await;
    if !port_active && allows_port_fallback(&params.mode, explicit_port.is_some(), is_ap) {
        for (scheme, port) in [("https", 443), ("https", 8443), ("http", 80)] {
            if is_port_open(&host, port, 500).await {
                let _ = tx.send(format!("[INFO] {} Port {} is closed. Reading from port {} instead.", target_item, port_num, port));
                base_url = format!("{}://{}:{}", scheme, host, port);
                port_active = true;
                break;
            }
        }
    }

    if !port_active {
        let _ = tx.send(format!("[ERROR] {} Target port {} unreachable. Skipping.", target_item, port_num));
        return DeviceRecord {
            ip: target_item,
            status: "Failed".to_string(),
            details: vec!["Unreachable / Port Closed".to_string()],
        };
    }
    let _ = tx.send(format!("[SUCCESS] {} Target is alive.", target_item));

    let mut found_password = None;
    let mut api_url = String::new();
    let mut token = String::new();
    let mut is_ubus = false;

    let _ = tx.send(format!("[INFO] {} Connecting to {}...", target_item, base_url));
    for pwd in &params.passwords {
        if !is_running.load(Ordering::Relaxed) {
            break;
        }
        if let Some((url, tok, ubus_flag)) = try_login(client, &base_url, &params.username, pwd, &tx, &target_item).await {
            found_password = Some(pwd.clone());
            api_url = url;
            token = tok;
            is_ubus = ubus_flag;
            break;
        }
    }

    if !is_running.load(Ordering::Relaxed) {
        return failed(target_item, vec!["Cancelled before any change".to_string()]);
    }
    let active_pwd = match found_password {
        Some(p) => p,
        None => {
            let _ = tx.send(format!("[ERROR] {} All candidate passwords failed.", target_item));
            return DeviceRecord {
                ip: target_item,
                status: "Failed".to_string(),
                details: vec!["Wrong Password".to_string()],
            };
        }
    };

    let mode = params.mode.as_str();
    let session = Session {
        client,
        host: &host,
        base_url: &base_url,
        api_url: &api_url,
        token: &token,
        is_ubus,
    };
    let ssh_port = if params.ssh_port == 0 { 22 } else { params.ssh_port };
    let mut info = DeviceInfo { password: active_pwd.clone(), ..Default::default() };
    if matches!(mode, "check_wifi" | "add_mac") {
        // Read now: adding a MAC restarts Wi-Fi.
        (info.serial, info.mac) = session.identity().await;
    }
    *device = Some(info);

    if mode == "verify" {
        let _ = tx.send(format!("[SUCCESS] {} Password verified ({}).", target_item, mask_password(&active_pwd)));
        return DeviceRecord {
            ip: target_item,
            status: "Success".to_string(),
            details: vec![active_pwd],
        };
    }

    if mode == "standardize" {
        let target_standard_pwd = if !params.standard_passwords.is_empty() {
            params.standard_passwords[0].clone()
        } else {
            "qwerty123".to_string()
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
        return match standardize_password(&session, &params.username, &active_pwd, &target_standard_pwd, ssh_port, &tx, &target_item).await {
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

    if mode == "backup_config" {
        let _ = tx.send(format!("[INFO] {} Generating system configuration backup...", target_item));
        let mut backup_bytes = Vec::new();

        if !is_ubus && !api_url.is_empty() {
            let gen_url = format!("{}/backup/actions/generate", api_url);
            let _ = client.post(&gen_url).bearer_auth(&token).json(&json!({"data": {}})).send().await;
            tokio::time::sleep(Duration::from_millis(1500)).await;

            let dl_endpoints = [
                format!("{}/backup/actions/download", api_url),
                format!("{}/backup/download", api_url),
                format!("{}/backup", api_url),
                format!("{}/system/backup/download", api_url),
            ];

            for dl_url in &dl_endpoints {
                if backup_bytes.is_empty() {
                    if let Ok(res) = client.get(dl_url).bearer_auth(&token).send().await {
                        if res.status().is_success() {
                            if let Ok(bytes) = res.bytes().await {
                                if is_valid_gzip(&bytes) {
                                    backup_bytes = bytes.to_vec();
                                    break;
                                }
                            }
                        }
                    }
                }
                if backup_bytes.is_empty() {
                    if let Ok(res) = client.post(dl_url).bearer_auth(&token).json(&json!({})).send().await {
                        if res.status().is_success() {
                            if let Ok(bytes) = res.bytes().await {
                                if is_valid_gzip(&bytes) {
                                    backup_bytes = bytes.to_vec();
                                    break;
                                }
                            }
                        }
                    }
                }
            }
        }

        if backup_bytes.is_empty() && is_ubus {
            let _ = ubus_read(client, &base_url, &token, "sysupgrade", &["-b", "/tmp/backup.tar.gz"]).await;
            tokio::time::sleep(Duration::from_millis(1500)).await;

            let read_payload = json!({
                "jsonrpc": "2.0",
                "id": 10,
                "method": "call",
                "params": [&token, "file", "read", {
                    "path": "/tmp/backup.tar.gz"
                }]
            });
            if let Ok(res) = client.post(&format!("{}/ubus", base_url)).json(&read_payload).send().await {
                if let Ok(val) = res.json::<Value>().await {
                    if let Some(b64) = val.pointer("/result/1/data").and_then(|v| v.as_str()) {
                        let clean: String = b64.chars().filter(|c| !c.is_whitespace()).collect();
                        if let Ok(decoded) = base64::engine::general_purpose::STANDARD.decode(&clean) {
                            if is_valid_gzip(&decoded) {
                                backup_bytes = decoded;
                            }
                        }
                    }
                }
            }

            if backup_bytes.is_empty() {
                let b64_res = ubus_read(client, &base_url, &token, "base64", &["/tmp/backup.tar.gz"]).await;
                if !b64_res.is_empty() && b64_res != "N/A" {
                    let clean: String = b64_res.chars().filter(|c| !c.is_whitespace()).collect();
                    if let Ok(decoded) = base64::engine::general_purpose::STANDARD.decode(&clean) {
                        if is_valid_gzip(&decoded) {
                            backup_bytes = decoded;
                        }
                    }
                }
            }

            if backup_bytes.is_empty() {
                let b64_res2 = ubus_read(client, &base_url, &token, "sh", &["-c", "base64 /tmp/backup.tar.gz || openssl enc -base64 -in /tmp/backup.tar.gz"]).await;
                if !b64_res2.is_empty() && b64_res2 != "N/A" {
                    let clean: String = b64_res2.chars().filter(|c| !c.is_whitespace()).collect();
                    if let Ok(decoded) = base64::engine::general_purpose::STANDARD.decode(&clean) {
                        if is_valid_gzip(&decoded) {
                            backup_bytes = decoded;
                        }
                    }
                }
            }

            if backup_bytes.is_empty() {
                let luci_url = format!("{}/cgi-bin/luci/;stok={}/admin/system/backup", base_url, token);
                if let Ok(res) = client.get(&luci_url).header("Cookie", format!("sysauth={}", token)).send().await {
                    if res.status().is_success() {
                        if let Ok(bytes) = res.bytes().await {
                            if is_valid_gzip(&bytes) {
                                backup_bytes = bytes.to_vec();
                            }
                        }
                    }
                }
            }

            let _ = ubus_read(client, &base_url, &token, "rm", &["-f", "/tmp/backup.tar.gz"]).await;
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
                    if let Ok(decoded) = base64::engine::general_purpose::STANDARD.decode(&clean) {
                        if is_valid_gzip(&decoded) {
                            backup_bytes = decoded;
                        }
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
        return DeviceRecord {
            ip: target_item,
            status: "Failed".to_string(),
            details: vec!["-".to_string(), "-".to_string(), "Backup download failed".to_string()],
        };
    }

    if mode == "restore_config" {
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
        return match restore_backup(&session, &backup_bytes, &active_pwd, ssh_port, &tx, &target_item).await {
            Ok(msg) => {
                let _ = tx.send(format!("[SUCCESS] {} {}.", target_item, msg));
                succeeded(target_item, vec![msg])
            }
            Err(e) => {
                let _ = tx.send(format!("[ERROR] {} Restore failed: {}", target_item, e));
                failed(target_item, vec![e])
            }
        };
    }

    if mode == "bundle_check" {
        let _ = tx.send(format!("[INFO] {} Extracting bundle info (Serial & MAC)...", target_item));
        let mut sn = "N/A".to_string();
        let mut mac = "N/A".to_string();
        if is_ubus {
            sn = ubus_read(client, &base_url, &token, "mnf_info", &["-s"]).await;
            mac = ubus_read(client, &base_url, &token, "mnf_info", &["-m"]).await;
        } else {
            let status_url = format!("{}/system/device/status", api_url);
            if let Ok(res) = client.get(&status_url).bearer_auth(&token).send().await {
                if let Ok(val) = res.json::<Value>().await {
                    sn = val.pointer("/data/mnfinfo/serial").and_then(|v| v.as_str()).unwrap_or("N/A").to_string();
                    mac = val.pointer("/data/mnfinfo/mac").and_then(|v| v.as_str()).unwrap_or("N/A").to_string();
                }
            }
        }
        if [&sn, &mac].iter().all(|v| known(v).is_none()) {
            let _ = tx.send(format!("[ERROR] {} Logged in, but device information could not be read.", target_item));
            return failed(target_item, vec!["Device information could not be read".to_string()]);
        }
        let _ = tx.send(format!("[SUCCESS] {} SN: {}, MAC: {}, Password: {}.", target_item, sn, mac, mask_password(&active_pwd)));
        return DeviceRecord {
            ip: target_item,
            status: "Success".to_string(),
            details: vec![sn, mac, active_pwd],
        };
    }

    if mode == "check_wifi" {
        let _ = tx.send(format!("[INFO] {} Pulling Wi-Fi interfaces and MAC filters...", target_item));
        if is_ubus {
            let (ssids, mac_str) = match extract_ubus_wifi(client, &base_url, &token).await {
                Ok(wifi) => wifi,
                Err(e) => {
                    let _ = tx.send(format!("[ERROR] {} {}", target_item, e));
                    return failed(target_item, vec![e]);
                }
            };
            let _ = tx.send(format!("[SUCCESS] {} Extracted {} SSIDs via UBUS.", target_item, ssids.len() / 2));
            let mut det = vec![mac_str];
            det.extend(ssids);
            return DeviceRecord {
                ip: target_item,
                status: "Success".to_string(),
                details: det,
            };
        } else {
            match extract_rest_wifi(client, &api_url, &token).await {
                Ok((ssids, mac_str)) => {
                    let _ = tx.send(format!("[SUCCESS] {} Extracted {} SSIDs via REST API.", target_item, ssids.len() / 2));
                    let mut det = vec![mac_str];
                    det.extend(ssids);
                    return DeviceRecord {
                        ip: target_item,
                        status: "Success".to_string(),
                        details: det,
                    };
                }
                Err(err) => {
                    let _ = tx.send(format!("[ERROR] {} Failed to extract Wi-Fi config: {}", target_item, err));
                    return DeviceRecord {
                        ip: target_item,
                        status: "Failed".to_string(),
                        details: vec![err],
                    };
                }
            }
        }
    }
    if mode == "fetch_mac" {
        let _ = tx.send(format!("[INFO] {} Extracting MAC addresses from Access Point...", target_item));
        let mut all_macs = Vec::new();
        if is_ubus {
            let dev_mac = ubus_read(client, &base_url, &token, "mnf_info", &["-m"]).await;
            if dev_mac != "N/A" && !dev_mac.is_empty() {
                all_macs.push(dev_mac);
            }
            let wifi_macs_str = extract_ubus_wifi(client, &base_url, &token).await.map(|w| w.1).unwrap_or_default();
            for m in wifi_macs_str.lines() {
                let clean = m.trim().to_uppercase();
                if !clean.is_empty() && clean != "NONE" && !all_macs.contains(&clean) {
                    all_macs.push(clean);
                }
            }
        } else {
            let sys_url = format!("{}/system/device/status", api_url);
            if let Ok(res) = client.get(&sys_url).bearer_auth(&token).send().await {
                if let Ok(val) = res.json::<Value>().await {
                    if let Some(m) = val.pointer("/data/mnfinfo/mac").and_then(|v| v.as_str()) {
                        all_macs.push(m.to_string());
                    }
                }
            }
            let wifi_url = format!("{}/wireless/interfaces/config", api_url);
            if let Ok(res) = client.get(&wifi_url).bearer_auth(&token).send().await {
                if let Ok(val) = res.json::<Value>().await {
                    if let Some(interfaces) = val.get("data").and_then(|v| v.as_array()) {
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
            }
        }
        let mac_str = if all_macs.is_empty() { "None".to_string() } else { all_macs.join("\n") };
        let _ = tx.send(format!("[SUCCESS] {} Fetched {} MAC addresses.", target_item, all_macs.len()));
        return DeviceRecord {
            ip: target_item,
            status: "Success".to_string(),
            details: vec![mac_str],
        };
    }

    if mode == "add_mac" {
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
        return match add_macs(&session, &macs, params.enable_mac_filter).await {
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

    if mode == "reboot" {
        let _ = tx.send(format!("[INFO] {} Sending reboot command to device...", target_item));
        return match send_reboot(&session, port_num).await {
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

    if mode == "clear_arp" {
        let _ = tx.send(format!("[INFO] {} Clearing DHCP leases and ARP cache via UBUS...", target_item));
        let cmd = "rm -f /tmp/dhcp.leases && /etc/init.d/dnsmasq restart && ip -s -s neigh flush all";
        if is_ubus {
            if let Err(e) = session.ubus("ash", &["-c", cmd]).await {
                let _ = tx.send(format!("[ERROR] {} Clear ARP failed: {}", target_item, e));
                return failed(target_item, vec![format!("Clear ARP failed: {}", e)]);
            }
            let _ = tx.send(format!("[SUCCESS] {} ARP cache and DHCP leases flushed.", target_item));
            return DeviceRecord {
                ip: target_item,
                status: "Success".to_string(),
                details: vec!["ARP & DHCP Cleared".to_string()],
            };
        } else {
            let _ = tx.send(format!("[ERROR] {} Clear ARP requires UBUS (not supported via REST API).", target_item));
            return DeviceRecord {
                ip: target_item,
                status: "Failed".to_string(),
                details: vec!["UBUS required (REST unsupported)".to_string()],
            };
        }
    }

    if mode == "reconnect_rms" || mode == "reconnect_rms_bundle" {
        let _ = tx.send(format!("[INFO] {} Initiating RMS reconnect signal...", target_item));
        let signal = if is_ubus {
            session.ubus("/etc/init.d/rms_mqtt", &["restart"]).await.map(|_| ())
        } else {
            rest_result(client.post(format!("{}/rms/actions/connect", api_url)).bearer_auth(&token).send().await).await
        };
        if let Err(e) = signal {
            let _ = tx.send(format!("[ERROR] {} RMS reconnect failed: {}", target_item, e));
            return failed(target_item, vec![format!("RMS reconnect failed: {}", e)]);
        }

        let _ = tx.send(format!("[INFO] {} Reconnect signal transmitted. Waiting 2s to verify RMS state...", target_item));
        tokio::time::sleep(Duration::from_millis(2000)).await;

        let status = check_rms_connection_status(client, &base_url, &api_url, &token, is_ubus).await;
        let _ = tx.send(format!("[SUCCESS] {} RMS status: '{}'.", target_item, status));

        return DeviceRecord {
            ip: target_item,
            status: "Success".to_string(),
            details: vec![format!("RMS: {}", status)],
        };
    }

    if mode == "extract_data" {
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
            fw = ubus_read(client, &base_url, &token, "cat", &["/etc/version"]).await;
            sn = ubus_read(client, &base_url, &token, "mnf_info", &["-s"]).await;
            mac = ubus_read(client, &base_url, &token, "mnf_info", &["-m"]).await;
            imei = ubus_read(client, &base_url, &token, "gsmctl", &["-i"]).await;
            iccid = ubus_read(client, &base_url, &token, "gsmctl", &["-A", "AT+CCID"]).await.replace("+CCID:", "").trim().to_string();
            imsi = ubus_read(client, &base_url, &token, "gsmctl", &["-x"]).await;
            operator = ubus_read(client, &base_url, &token, "gsmctl", &["-o"]).await;
            let signal_raw = ubus_read(client, &base_url, &token, "gsmctl", &["-q"]).await;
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
            if let Ok(res) = client.get(&sys_url).bearer_auth(&token).send().await {
                if let Ok(val) = res.json::<Value>().await {
                    fw = val.pointer("/data/static/fw_version").and_then(|v| v.as_str()).unwrap_or("N/A").to_string();
                    sn = val.pointer("/data/mnfinfo/serial").and_then(|v| v.as_str()).unwrap_or("N/A").to_string();
                    mac = val.pointer("/data/mnfinfo/mac").and_then(|v| v.as_str()).unwrap_or("N/A").to_string();
                }
            }

            let modem_url = format!("{}/modems/status", api_url);
            if let Ok(res) = client.get(&modem_url).bearer_auth(&token).send().await {
                if let Ok(val) = res.json::<Value>().await {
                    if let Some(m) = val.pointer("/data/0") {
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
            }
        }
        if [&fw, &sn, &mac, &imei].iter().all(|v| known(v).is_none()) {
            let _ = tx.send(format!("[ERROR] {} Logged in, but device information could not be read.", target_item));
            return failed(target_item, vec!["Device information could not be read".to_string()]);
        }

        let _ = tx.send(format!("[SUCCESS] {} FW: {}, SN: {}, MAC: {}, IMEI: {}, Operator: {}, RSRP: {}, SINR: {}.", target_item, fw, sn, mac, imei, operator, rsrp, sinr));
        return DeviceRecord {
            ip: target_item,
            status: "Success".to_string(),
            details: vec![fw, sn, mac, imei, iccid, imsi, operator, rssi, rsrp, rsrq, sinr],
        };
    }

    if mode == "extract_data_ap" {
        let _ = tx.send(format!("[INFO] {} Extracting Access Point configuration & status...", target_item));
        let mut fw = "N/A".to_string();
        let mut sn = "N/A".to_string();
        let mut mac = "N/A".to_string();

        if is_ubus {
            fw = ubus_read(client, &base_url, &token, "cat", &["/etc/version"]).await;
            sn = ubus_read(client, &base_url, &token, "mnf_info", &["-s"]).await;
            mac = ubus_read(client, &base_url, &token, "mnf_info", &["-m"]).await;
        } else {
            let sys_url = format!("{}/system/device/status", api_url);
            if let Ok(res) = client.get(&sys_url).bearer_auth(&token).send().await {
                if let Ok(val) = res.json::<Value>().await {
                    fw = val.pointer("/data/static/fw_version").and_then(|v| v.as_str()).unwrap_or("N/A").to_string();
                    sn = val.pointer("/data/mnfinfo/serial").and_then(|v| v.as_str()).unwrap_or("N/A").to_string();
                    mac = val.pointer("/data/mnfinfo/mac").and_then(|v| v.as_str()).unwrap_or("N/A").to_string();
                }
            }
        }

        if [&fw, &sn, &mac].iter().all(|v| known(v).is_none()) {
            let _ = tx.send(format!("[ERROR] {} Logged in, but device information could not be read.", target_item));
            return failed(target_item, vec!["Device information could not be read".to_string()]);
        }

        let ssids = if is_ubus {
            let (s, _) = match extract_ubus_wifi(client, &base_url, &token).await {
                Ok(wifi) => wifi,
                Err(e) => {
                    let _ = tx.send(format!("[ERROR] {} {}", target_item, e));
                    return failed(target_item, vec![e]);
                }
            };
            s
        } else {
            match extract_rest_wifi(client, &api_url, &token).await {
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
        return DeviceRecord {
            ip: target_item,
            status: "Success".to_string(),
            details: det,
        };
    }

    DeviceRecord {
        ip: target_item,
        status: "Failed".to_string(),
        details: vec![format!("Unsupported or incomplete action: {}", mode)],
    }
}

pub async fn run_automation_sequence(
    params: Arc<JobParams>,
    is_running: Arc<AtomicBool>,
    results_store: Arc<Mutex<HashMap<String, DeviceRecord>>>,
    tx_stream: broadcast::Sender<String>,
) -> Result<String, Box<dyn std::error::Error + Send + Sync>> {
    let client = create_http_client();
    let total = params.ips.len();
    let completed_counter = Arc::new(AtomicUsize::new(0));

    let _ = tx_stream.send(format!("LIVE:Starting sequence on {} device targets (workers: {})...", total, params.workers));
    let _ = tx_stream.send(format!("PROGRESS:0/{}", total));

    let queue = Arc::new(Mutex::new(VecDeque::from(params.ips.clone())));
    let num_workers = params.workers.clamp(1, 50);
    let mut worker_handles = Vec::with_capacity(num_workers);

    let password_count = params.passwords.len().max(1) as u64;
    let task_timeout = match params.mode.as_str() {
        // Longer than every inner limit together, so a device is never abandoned while flashing.
        "update_firmware" => Duration::from_secs(3600),
        "restore_config" => Duration::from_secs(420),
        "backup_config" => Duration::from_secs(120.max(password_count * 20)),
        "standardize" | "add_mac" => Duration::from_secs(120.max(password_count * 15)),
        _ => Duration::from_secs(45.max(password_count * 15)),
    };

    for _ in 0..num_workers {
        let queue = queue.clone();
        let client = client.clone();
        let params = params.clone();
        let is_running = is_running.clone();
        let results_store = results_store.clone();
        let tx = tx_stream.clone();
        let completed_counter = completed_counter.clone();

        let handle = tokio::spawn(async move {
            loop {
                if !is_running.load(Ordering::Relaxed) {
                    break;
                }
                let item = {
                    let mut q = queue.lock().await;
                    q.pop_front()
                };
                let item = match item {
                    Some(i) => i,
                    None => break,
                };

                let _ = tx.send(format!("LIVE:Working on {}...", item));

                let task_fut = execute_device_task(
                    &client,
                    item.clone(),
                    params.clone(),
                    is_running.clone(),
                    tx.clone(),
                );

                let outcome = tokio::select! {
                    done = tokio::time::timeout(task_timeout, task_fut) => done,
                    // No result is stored, so the device is listed as cancelled.
                    _ = wait_for_cancel(&is_running), if can_abort_immediately(&params.mode) => break,
                };
                let result = match outcome {
                    Ok(done) => done,
                    Err(_) => {
                        let _ = tx.send(format!("[ERROR] {} Task timed out ({}s limit exceeded).", item, task_timeout.as_secs()));
                        let details = vec![format!("Timeout ({}s)", task_timeout.as_secs())];
                        DeviceResult { record: failed(item.clone(), details), device: None }
                    }
                };

                {
                    let mut lock = results_store.lock().await;
                    lock.insert(item.clone(), result.record.clone());
                }

                let payload = serde_json::to_string(&result).unwrap_or_default();
                let _ = tx.send(format!("RESULT:{}", payload));

                let current = completed_counter.fetch_add(1, Ordering::Relaxed) + 1;
                let _ = tx.send(format!("PROGRESS:{}/{}", current, total));
            }
        });
        worker_handles.push(handle);
    }

    for handle in worker_handles {
        let _ = handle.await;
    }

    let records_map = results_store.lock().await;
    let mut excel_rows = Vec::new();

    let is_ssid_extract = params.mode == "check_wifi";
    let is_ap_extract = params.mode == "extract_data_ap";

    let (headers, ssid_max_pairs) = if is_ssid_extract {
        let mut max_pairs = 2;
        for original_ip in &params.all_input_ips {
            if let Some(record) = records_map.get(original_ip) {
                if record.status == "Success" && record.details.len() > 1 {
                    let pairs = (record.details.len() - 1) / 2;
                    if pairs > max_pairs {
                        max_pairs = pairs;
                    }
                }
            }
        }
        let mut h = vec![
            "IP".to_string(),
            "Status".to_string(),
            "Mac Address (perline)".to_string(),
            "SSID1".to_string(),
            "PASS1".to_string(),
            "SSID2".to_string(),
            "PASS2".to_string(),
        ];
        for i in 3..=max_pairs {
            h.push(format!("SSID{}", i));
            h.push(format!("PASS{}", i));
        }
        (h, max_pairs)
    } else if is_ap_extract {
        let mut max_pairs = 2;
        for original_ip in &params.all_input_ips {
            if let Some(record) = records_map.get(original_ip) {
                if record.status == "Success" && record.details.len() > 3 {
                    let pairs = (record.details.len() - 3) / 2;
                    if pairs > max_pairs {
                        max_pairs = pairs;
                    }
                }
            }
        }
        let mut h = vec![
            "IP".to_string(),
            "Status".to_string(),
            "Firmware".to_string(),
            "Serial Number".to_string(),
            "MAC Address".to_string(),
            "SSID1".to_string(),
            "PASS1".to_string(),
            "SSID2".to_string(),
            "PASS2".to_string(),
        ];
        for i in 3..=max_pairs {
            h.push(format!("SSID{}", i));
            h.push(format!("PASS{}", i));
        }
        (h, max_pairs)
    } else {
        let h = match params.mode.as_str() {
            "extract_data" => vec![
                "IP Address".to_string(), "Status".to_string(), "Firmware".to_string(),
                "Serial Number".to_string(), "MAC Address".to_string(), "IMEI".to_string(),
                "ICCID".to_string(), "IMSI".to_string(), "Operator".to_string(),
                "RSSI".to_string(), "RSRP".to_string(), "RSRQ".to_string(), "SINR".to_string(),
            ],
            "fetch_mac" => vec![
                "IP".to_string(), "Status".to_string(), "Mac Address (perline)".to_string(),
            ],
            "add_mac" => vec![
                "IP".to_string(), "Status".to_string(), "Mac Address (perline)".to_string(), "Details".to_string(),
            ],
            "bundle_check" => vec![
                "IP:Port".to_string(), "Status".to_string(), "Serial Number".to_string(),
                "MAC Address".to_string(), "Password".to_string(),
            ],
            "reconnect_rms_bundle" => vec![
                "IP:Port".to_string(), "Status".to_string(), "RMS State".to_string(),
            ],
            "standardize" => vec![
                "IP Address".to_string(), "Status".to_string(), "Old Password".to_string(),
                "New Password".to_string(), "Details".to_string(),
            ],
            "backup_config" => vec![
                "IP Address".to_string(), "Status".to_string(), "Backup File".to_string(), "Relative Path".to_string(), "Size".to_string(),
            ],
            "restore_config" => vec![
                "IP Address".to_string(), "Status".to_string(), "Details".to_string(),
            ],
            "update_firmware" => vec![
                "IP Address".to_string(), "Status".to_string(), "Password".to_string(), "Details".to_string(),
            ],
            "verify" => vec![
                "IP Address".to_string(), "Status".to_string(), "Password".to_string(),
            ],
            _ => vec!["IP Address".to_string(), "Status".to_string(), "Details".to_string()],
        };
        (h, 0)
    };

    for original_ip in &params.all_input_ips {
        if let Some(record) = records_map.get(original_ip) {
            let mut row = vec![record.ip.clone(), record.status.clone()];
            if is_ssid_extract {
                if record.status == "Success" {
                    let mac_val = record.details.get(0).cloned().unwrap_or_else(|| "-".to_string());
                    row.push(mac_val);
                    for pair_idx in 0..ssid_max_pairs {
                        let ssid = record.details.get(1 + pair_idx * 2).cloned().unwrap_or_else(|| "-".to_string());
                        let pass = record.details.get(2 + pair_idx * 2).cloned().unwrap_or_else(|| "-".to_string());
                        row.push(ssid);
                        row.push(pass);
                    }
                } else {
                    let err = record.details.get(0).cloned().unwrap_or_else(|| "-".to_string());
                    row.push(err);
                    for _ in 0..(ssid_max_pairs * 2) {
                        row.push("-".to_string());
                    }
                }
            } else if is_ap_extract {
                if record.status == "Success" && record.details.len() >= 3 {
                    row.push(record.details[0].clone());
                    row.push(record.details[1].clone());
                    row.push(record.details[2].clone());
                    for pair_idx in 0..ssid_max_pairs {
                        let ssid = record.details.get(3 + pair_idx * 2).cloned().unwrap_or_else(|| "-".to_string());
                        let pass = record.details.get(4 + pair_idx * 2).cloned().unwrap_or_else(|| "-".to_string());
                        row.push(ssid);
                        row.push(pass);
                    }
                } else {
                    let err = record.details.get(0).cloned().unwrap_or_else(|| "-".to_string());
                    row.push(err);
                    while row.len() < headers.len() {
                        row.push("-".to_string());
                    }
                }
            } else {
                row.extend(record.details.clone());
                while row.len() < headers.len() {
                    row.push("-".to_string());
                }
            }
            excel_rows.push(row);
        } else {
            let status_str = if is_running.load(Ordering::Relaxed) { "Pending" } else { "Cancelled" };
            let mut pending_row = vec![original_ip.clone(), status_str.to_string()];
            while pending_row.len() < headers.len() {
                pending_row.push("-".to_string());
            }
            excel_rows.push(pending_row);
        }
    }

    let export_data = crate::excel::ExcelExportData {
        headers,
        rows: excel_rows,
    };

    crate::excel::save_excel(&export_data, &crate::config::results_dir().to_string_lossy())
}

pub async fn reboot_device_direct(
    client: &Client,
    target_item: String,
    username: &str,
    passwords: &[String],
    default_port: &str,
    tx: broadcast::Sender<String>,
) -> Result<String, String> {
    let (host, explicit_port) = parse_target(&target_item)?;
    let port_num = match explicit_port {
        Some(p) => p,
        None => default_port.trim().parse::<u16>().ok().filter(|p| *p > 0).ok_or_else(|| format!("Invalid port '{}'", default_port))?,
    };
    let base_url = if port_num == 80 {
        format!("http://{}:80", host)
    } else {
        format!("https://{}:{}", host, port_num)
    };

    // No other port is tried: it could belong to a different device behind the same IP.
    if !is_port_open(&host, port_num, 2500).await {
        let _ = tx.send(format!("[ERROR] {} Target port {} unreachable for reboot.", target_item, port_num));
        return Err(format!("Port {} unreachable on {}", port_num, host));
    }

    let mut found_password = None;
    let mut api_url = String::new();
    let mut token = String::new();
    let mut is_ubus = false;

    let _ = tx.send(format!("[INFO] {} Authenticating for reboot...", target_item));
    for pwd in passwords {
        if let Some((url, tok, ubus_flag)) = try_login(client, &base_url, username, pwd, &tx, &target_item).await {
            found_password = Some(pwd.clone());
            api_url = url;
            token = tok;
            is_ubus = ubus_flag;
            break;
        }
    }

    if found_password.is_none() {
        let _ = tx.send(format!("[ERROR] {} Authentication failed during reboot request.", target_item));
        return Err("Authentication failed".to_string());
    }

    let _ = tx.send(format!("[INFO] {} Dispatching reboot signal...", target_item));
    let session = Session {
        client,
        host: &host,
        base_url: &base_url,
        api_url: &api_url,
        token: &token,
        is_ubus,
    };
    match send_reboot(&session, port_num).await {
        Ok(()) => {
            let _ = tx.send(format!("[SUCCESS] {} Reboot command accepted. Device is restarting.", target_item));
            Ok("Reboot signal dispatched successfully".to_string())
        }
        Err(e) => {
            let _ = tx.send(format!("[ERROR] {} Failed to send reboot signal: {}", target_item, e));
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_deduplicate_macs() {
        let raw = vec![
            "00:24:06:F4:0E:4B".to_string(),
            "48:79:4D:7B:7D:11".to_string(),
            "00:24:06:F4:0E:4B".to_string(),
            "48:79:4D:7B:7D:11".to_string(),
        ];
        let res = deduplicate_macs(&raw);
        assert_eq!(res, "00:24:06:F4:0E:4B\n48:79:4D:7B:7D:11");
    }

    #[test]
    fn test_deduplicate_macs_empty() {
        let raw: Vec<String> = Vec::new();
        let res = deduplicate_macs(&raw);
        assert_eq!(res, "None");
    }

    #[test]
    fn test_is_valid_gzip() {
        assert!(!is_valid_gzip(b"<html><body>Error 500</body></html>"));
        assert!(!is_valid_gzip(&[0x1f, 0x8b, 0x08]));
        let mut fake_gz = vec![0x1f, 0x8b, 0x08, 0x00];
        fake_gz.extend_from_slice(&[0u8; 20]);
        assert!(is_valid_gzip(&fake_gz));
    }

    #[test]
    fn test_shell_escape_single_quoted() {
        assert_eq!(shell_escape_single_quoted("simple123"), "'simple123'");
        assert_eq!(shell_escape_single_quoted("p@ss'word!"), "'p@ss'\\''word!'");
    }

    #[test]
    fn test_device_record_json_with_pipe() {
        let rec = DeviceRecord {
            ip: "10.0.0.1:6443".to_string(),
            status: "Success".to_string(),
            details: vec!["None".to_string(), "SSID|With|Pipe".to_string(), "Pass|123".to_string()],
        };
        let encoded = serde_json::to_string(&rec).unwrap();
        let parsed: Value = serde_json::from_str(&encoded).unwrap();
        assert_eq!(parsed["details"][1], "SSID|With|Pipe");
        assert_eq!(parsed["details"][2], "Pass|123");
    }
}

#[cfg(test)]
#[path = "teltonika_tests.rs"]
mod device_tests;
