//! Restarts a device.
use super::*;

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

pub async fn reboot_device_direct(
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

    let gate = Gate::https(&host, port_num);
    let client = create_http_client(&gate)?;
    let _ = tx.send(format!("[INFO] {} Authenticating for reboot...", target_item));
    let Login { api_url, token, is_ubus, .. } =
        login(&client, &gate, &base_url, username, passwords, &AtomicBool::new(true), &tx, &target_item).await?;

    let _ = tx.send(format!("[INFO] {} Dispatching reboot signal...", target_item));
    let session = Session {
        client: &client,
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
