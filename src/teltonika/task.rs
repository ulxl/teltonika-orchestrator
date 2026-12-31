//! Prepares one device for the requested action: address, port and login.
use super::*;

/// Behind port forwarding, another port on the same IP is another device. Only read-only
/// actions on a bare address may look for the device on a different port.
pub(super) fn allows_port_fallback(mode: &str, has_explicit_port: bool, is_ap: bool) -> bool {
    !has_explicit_port && !is_ap && matches!(mode, "verify" | "extract_data")
}

pub async fn execute_device_task(
    target_item: String,
    params: Arc<JobParams>,
    is_running: Arc<AtomicBool>,
    tx: broadcast::Sender<String>,
) -> DeviceResult {
    let mode = params.mode.clone();
    let mut device = None;
    let record = run_device_task(target_item, params, is_running, tx, &mut device).await;
    let device = device.filter(|_| record.status == "Success").and_then(|info| complete_device_info(info, &mode, &record.details));
    DeviceResult { record, device }
}

/// Adds the serial and MAC that the action itself read. `None` when the device cannot be identified.
pub(super) fn complete_device_info(mut info: DeviceInfo, mode: &str, details: &[String]) -> Option<DeviceInfo> {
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

pub(super) async fn run_device_task(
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

    let actual_port = base_url.rsplit(':').next().and_then(|p| p.parse().ok()).unwrap_or(port_num);
    let gate = Gate::https(&host, actual_port);
    let client = match create_http_client(&gate) {
        Ok(client) => client,
        Err(e) => return failed(target_item, vec![e]),
    };
    let client = &client;
    let _ = tx.send(format!("[INFO] {} Connecting to {}...", target_item, base_url));
    let login = login(client, &gate, &base_url, &params.username, &params.passwords, &is_running, &tx, &target_item).await;
    if !is_running.load(Ordering::Relaxed) {
        return failed(target_item, vec!["Cancelled before any change".to_string()]);
    }
    let Login { password: active_pwd, api_url, token, is_ubus } = match login {
        Ok(login) => login,
        Err(e) => return failed(target_item, vec![e.to_string()]),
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

    let action = Action { session: &session, params: &params, tx: &tx, password: &active_pwd, ssh_port, port: port_num };
    match mode {
        "verify" => actions::verify(&action, target_item).await,
        "standardize" => actions::standardize(&action, target_item).await,
        "backup_config" => backup::backup_config(&action, target_item).await,
        "restore_config" => backup::restore_config(&action, target_item).await,
        "bundle_check" => actions::bundle_check(&action, target_item).await,
        "check_wifi" => wifi_actions::check_wifi(&action, target_item).await,
        "fetch_mac" => wifi_actions::fetch_mac(&action, target_item).await,
        "add_mac" => wifi_actions::add_mac(&action, target_item).await,
        "reboot" => actions::reboot(&action, target_item).await,
        "clear_arp" => actions::clear_arp(&action, target_item).await,
        "reconnect_rms" | "reconnect_rms_bundle" => actions::reconnect_rms(&action, target_item).await,
        "extract_data" => actions::extract_data(&action, target_item).await,
        "extract_data_ap" => wifi_actions::extract_data_ap(&action, target_item).await,
        _ => failed(target_item, vec![format!("Unsupported or incomplete action: {}", mode)]),
    }
}
