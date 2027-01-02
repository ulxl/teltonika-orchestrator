//! Finds the password a device accepts and tells apart why a login failed.
use super::*;

/// One client per device, because each one checks the identity of its own device.
pub fn create_http_client(gate: &Arc<Gate>) -> Result<Client, String> {
    Client::builder()
        .use_preconfigured_tls(identity::tls_config(gate.clone())?)
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(10))
        .pool_idle_timeout(Duration::from_secs(15))
        .pool_max_idle_per_host(4)
        .build()
        .map_err(|e| format!("Cannot create the HTTPS client: {}", e))
}

pub(super) fn mask_password(pwd: &str) -> &'static str {
    if pwd.is_empty() {
        "(empty)"
    } else {
        "********"
    }
}

pub struct Login {
    pub password: String,
    pub api_url: String,
    pub token: String,
    pub is_ubus: bool,
}

pub(super) fn no_answer(e: reqwest::Error) -> LoginError {
    if identity::is_refusal(&e) {
        return LoginError::IdentityChanged;
    }
    let cause = if e.is_timeout() {
        "timed out"
    } else if e.is_connect() {
        "connection failed"
    } else {
        "connection lost"
    };
    LoginError::NoAnswer(cause.to_string())
}

/// Tries one password on every login method the device may support.
pub async fn try_login(
    client: &Client,
    base_url: &str,
    username: &str,
    password: &str,
    tx: &broadcast::Sender<String>,
    display_name: &str,
) -> Result<Login, LoginError> {
    let success = |api_url: String, token: &str, is_ubus: bool| Login { password: password.to_string(), api_url, token: token.to_string(), is_ubus };
    let payload = json!({ "username": username, "password": password });
    let mut rejected = false;
    let mut last_status = 0;

    let _ = tx.send(format!("[DEBUG] {} Testing REST API login with candidate password ({})...", display_name, mask_password(password)));
    for (path, api_url) in [("/api/login", format!("{}/api", base_url)), ("/login", base_url.to_string())] {
        let res = client.post(format!("{}{}", base_url, path)).json(&payload).send().await.map_err(no_answer)?;
        let code = res.status().as_u16();
        if path == "/api/login" && matches!(code, 401 | 403) {
            let _ = tx.send(format!("[INFO] {} Password rejected (HTTP {}).", display_name, code));
            return Err(LoginError::Rejected);
        }
        last_status = code;
        if code == 200 {
            let val = match res.json::<Value>().await {
                Ok(val) => val,
                Err(e) if e.is_decode() => continue,
                Err(e) => return Err(no_answer(e)),
            };
            if let Some(token) = val.pointer("/data/token").or_else(|| val.get("token")).and_then(|t| t.as_str()) {
                let _ = tx.send(format!("[SUCCESS] {} Authenticated via REST API ({}).", display_name, path));
                return Ok(success(api_url, token, false));
            }
            rejected |= val.get("success").and_then(|v| v.as_bool()) == Some(false);
        }
    }

    let _ = tx.send(format!("[DEBUG] {} Trying UBUS JSON-RPC login with candidate password ({})...", display_name, mask_password(password)));
    let ubus_payload = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "call",
        "params": ["00000000000000000000000000000000", "session", "login", {
            "username": username,
            "password": password
        }]
    });
    let res = client.post(format!("{}/ubus", base_url)).json(&ubus_payload).send().await.map_err(no_answer)?;
    if res.status().as_u16() == 200 {
        last_status = 200;
        let val = match res.json::<Value>().await {
            Ok(val) => val,
            Err(e) if e.is_decode() => Value::Null,
            Err(e) => return Err(no_answer(e)),
        };
        if let Some(token) = val.pointer("/result/1/ubus_rpc_session").and_then(|t| t.as_str()) {
            let _ = tx.send(format!("[SUCCESS] {} Authenticated via UBUS JSON-RPC.", display_name));
            return Ok(success(base_url.to_string(), token, true));
        }
        // Any other result code of a login call means that it was refused.
        rejected |= val.pointer("/result/0").and_then(|v| v.as_i64()).is_some_and(|code| code != 0);
    }

    if rejected { Err(LoginError::Rejected) } else { Err(LoginError::Unsupported(format!("HTTP {}", last_status))) }
}

/// Tries all passwords, but goes on only while the device clearly refuses them.
#[allow(clippy::too_many_arguments)]
pub(super) async fn login(
    client: &Client,
    gate: &Gate,
    base_url: &str,
    username: &str,
    passwords: &[String],
    is_running: &AtomicBool,
    tx: &broadcast::Sender<String>,
    label: &str,
) -> Result<Login, LoginError> {
    let mut result = Err(LoginError::Rejected);
    for password in passwords {
        for attempt in 0..2 {
            if !is_running.load(Ordering::Relaxed) {
                return result;
            }
            result = try_login(client, base_url, username, password, tx, label).await;
            match &result {
                Err(LoginError::NoAnswer(e)) if attempt == 0 => {
                    let _ = tx.send(format!("[INFO] {} No answer during login ({}). Trying once more...", label, e));
                }
                _ => break,
            }
        }
        match &result {
            Err(LoginError::Rejected) => {}
            Err(_) => break,
            Ok(_) => {
                gate.remember().map_err(LoginError::Unsupported)?;
                break;
            }
        }
    }
    if let Err(e) = &result {
        let _ = tx.send(match e {
            LoginError::Rejected => format!("[ERROR] {} All candidate passwords failed.", label),
            LoginError::IdentityChanged => format!("[ERROR] {} The device shows another certificate than before, so no password was sent. If you replaced, reset or updated it, click \"Trust New Identity\" below the results.", label),
            e => format!("[ERROR] {} {}.", label, e),
        });
    }
    result
}
