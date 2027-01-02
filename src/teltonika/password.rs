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

/// The rule in the answer of a device that finds the new password too simple.
fn password_rule(refusal: &str) -> Option<&str> {
    let text = refusal.to_lowercase();
    let is_rule = text.contains("password") && ["minimum", "at least", "uppercase", "characters"].iter().any(|word| text.contains(word));
    let reason = refusal.strip_prefix("REST HTTP ").and_then(|rest| rest.split_once(' ')).map_or(refusal, |(_, reason)| reason);
    is_rule.then_some(reason)
}

/// Changes the password, then logs in with the new one. Only that login counts as success.
pub async fn standardize_password(
    session: &Session<'_>,
    username: &str,
    current: &str,
    target: &str,
    tx: &broadcast::Sender<String>,
    label: &str,
) -> Result<(), String> {
    // `Ok` means accepted, `NoReply` means it might have been applied.
    let outcome = if session.is_ubus {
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

    if let Err(UbusError::Failed(refusal)) = &outcome {
        return Err(match password_rule(refusal) {
            Some(rule) => format!("The device refused the new password, so nothing was changed. {}", rule),
            None => format!("The device refused the password change: {}", refusal),
        });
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
