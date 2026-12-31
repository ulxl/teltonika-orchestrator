//! Talks to a device after login: REST, UBUS and a matching SSH connection.
use super::*;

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

pub(super) const UBUS_READ_LIMIT: Duration = Duration::from_millis(4500);

pub(super) const UBUS_ACTION_LIMIT: Duration = Duration::from_secs(20);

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
pub(super) async fn rest_result(sent: Result<reqwest::Response, reqwest::Error>) -> Result<(), UbusError> {
    let res = sent.map_err(|e| UbusError::NoReply(e.without_url().to_string()))?;
    let status = res.status();
    let body = res.json::<Value>().await.unwrap_or(Value::Null);
    if status.is_success() && body.get("success").and_then(|v| v.as_bool()) != Some(false) {
        return Ok(());
    }
    let reason = body.pointer("/errors/0/error").and_then(|v| v.as_str()).unwrap_or("");
    Err(UbusError::Failed(format!("REST HTTP {} {}", status.as_u16(), reason).trim().to_string()))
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
    pub(super) async fn ubus(&self, cmd: &str, args: &[&str]) -> Result<String, UbusError> {
        ubus_exec(self.client, self.base_url, self.token, cmd, args, UBUS_ACTION_LIMIT).await
    }

    /// Serial number and MAC address, `None` where unavailable.
    pub(super) async fn identity(&self) -> (Option<String>, Option<String>) {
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
    pub(super) async fn matching_ssh(&self, ssh_port: u16, users: &[&str], password: &str) -> Result<SshHandle, String> {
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

pub(super) fn known(value: &str) -> Option<String> {
    let clean = value.trim();
    (!clean.is_empty() && clean != "N/A").then(|| clean.to_string())
}

pub(super) fn same_device(web: &(Option<String>, Option<String>), ssh: &(Option<String>, Option<String>)) -> bool {
    if let (Some(a), Some(b)) = (&web.0, &ssh.0) {
        return a.eq_ignore_ascii_case(b);
    }
    let hex = |m: &str| m.chars().filter(|c| c.is_ascii_hexdigit()).collect::<String>().to_uppercase();
    match (&web.1, &ssh.1) {
        (Some(a), Some(b)) => hex(a).len() == 12 && hex(a) == hex(b),
        _ => false,
    }
}
