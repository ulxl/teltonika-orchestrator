//! Changes the admin password and proves it by logging in.
use super::*;

pub(super) fn shell_escape_single_quoted(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

pub(super) fn passwd_command(user: &str, new_password: &str) -> String {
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
        if let Ok(res) = session.client.get(&users_url).bearer_auth(session.token).send().await
            && let Ok(val) = res.json::<Value>().await {
                let users = val.get("data").and_then(|v| v.as_array()).cloned().unwrap_or_default();
                let found = users.iter().find(|u| u.get("username").and_then(|v| v.as_str()) == Some(username));
                if let Some(id) = found.and_then(|u| u.get("id")).and_then(|v| v.as_str()) {
                    user_id = id.to_string();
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
        if try_login(session.client, session.base_url, username, target, tx, label).await.is_ok() {
            return Ok(());
        }
    }
    let cause = outcome.err().map(|e| format!(" ({})", e)).unwrap_or_default();
    Err(format!("Not confirmed: login with the new password failed{}. The device may use either password", cause))
}
