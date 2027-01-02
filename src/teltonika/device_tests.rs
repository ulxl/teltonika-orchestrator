//! Runs the engine against a fake device (HTTP and SSH on localhost).
use super::backup::restore_backup;
use super::*;
use axum::extract::State as AxState;
use axum::http::Uri;
use axum::Json;
use russh::server::{Auth, ChannelOpenHandle, Msg, Session as ServerSession};
use russh::{Channel, ChannelId};
use sha2::Digest;
use std::sync::Mutex as StdMutex;

struct Device {
    password: String,
    serial: &'static str,
    rest_password_change: bool,
    ignore_passwd: bool,
    refusal: &'static str,
    ubus_code: i64,
    wireless: String,
    interfaces: Value,
    put_success: bool,
    /// Part of the address of a restore step that the device refuses.
    refused_step: &'static str,
    image_test_exit: u32,
    corrupt_upload: bool,
    reboots_after_flash: bool,
    version: String,
    uptime: f64,
    file: Vec<u8>,
    log: Vec<String>,
    host_key: russh::keys::PrivateKey,
    login_status: Option<u16>,
}

type Shared = Arc<StdMutex<Device>>;

fn device() -> Device {
    Device {
        password: "old".into(),
        serial: "1111",
        rest_password_change: true,
        ignore_passwd: false,
        refusal: "nope",
        ubus_code: 0,
        wireless: String::new(),
        interfaces: json!([]),
        put_success: true,
        refused_step: "-",
        image_test_exit: 0,
        corrupt_upload: false,
        reboots_after_flash: true,
        version: "FW_OLD".into(),
        uptime: 99999.0,
        file: Vec::new(),
        log: Vec::new(),
        host_key: test_key(),
        login_status: None,
    }
}

async fn http(AxState(dev): AxState<Shared>, method: axum::http::Method, uri: Uri, body: axum::body::Bytes) -> (axum::http::StatusCode, Json<Value>) {
    let mut d = dev.lock().unwrap();
    let body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let path = uri.path();
    if let (Some(code), Some("/api/login" | "/login" | "/ubus")) = (d.login_status, Some(uri.path())) {
        d.log.push(format!("login {}", path));
        return (axum::http::StatusCode::from_u16(code).unwrap(), Json(json!({})));
    }
    let reply = |code: u16, val: Value| (axum::http::StatusCode::from_u16(code).unwrap(), Json(val));
    if path == "/ubus" {
        let cmd = body["params"][3]["command"].as_str().unwrap_or("").to_string();
        let args: Vec<String> = body["params"][3]["params"].as_array().unwrap().iter().map(|a| a.as_str().unwrap().to_string()).collect();
        let stdout = match cmd.as_str() {
            "cat" => d.wireless.clone(),
            "mnf_info" => d.serial.to_string(),
            _ => String::new(),
        };
        let line = format!("{} {}", cmd, args.join(" "));
        let code = if line.starts_with("uci add_list") || !line.starts_with("uci") { d.ubus_code } else { 0 };
        d.log.push(line);
        return reply(200, json!({"result": [0, {"code": code, "stdout": stdout}]}));
    }
    if method != axum::http::Method::GET && path != "/api/login" {
        d.log.push(format!("{} {} {}", method, path, body));
    }
    match path {
        "/api/login" if body["password"] == d.password.as_str() => reply(200, json!({"data": {"token": "t"}})),
        "/api/login" => reply(401, json!({})),
        "/api/system/device/status" => reply(200, json!({"data": {"mnfinfo": {"serial": d.serial, "mac": "00:11:22:33:44:55"}}})),
        "/api/users/config" => reply(200, json!({"data": [{"id": "7", "username": "admin"}]})),
        "/api/users/config/7" if d.rest_password_change => {
            if !d.ignore_passwd {
                d.password = body["data"]["password"].as_str().unwrap().into();
            }
            reply(200, json!({"success": true}))
        }
        "/api/users/config/7" => reply(422, json!({"success": false, "errors": [{"error": d.refusal}]})),
        "/api/backup/actions/upload" | "/api/backup/actions/apply" if !path.ends_with(d.refused_step) => reply(200, json!({"success": true})),
        "/api/wireless/interfaces/config" => reply(200, json!({"data": d.interfaces})),
        p if p.starts_with("/api/wireless/interfaces/config/") => reply(200, json!({"success": d.put_success})),
        _ => reply(404, json!({})),
    }
}

struct SshMock {
    dev: Shared,
    receiving: bool,
}

impl russh::server::Handler for SshMock {
    type Error = russh::Error;

    async fn auth_password(&mut self, _: &str, password: &str) -> Result<Auth, Self::Error> {
        let ok = self.dev.lock().unwrap().password == password;
        Ok(if ok { Auth::Accept } else { Auth::reject() })
    }

    async fn channel_open_session(&mut self, _: Channel<Msg>, reply: ChannelOpenHandle, _: &mut ServerSession) -> Result<(), Self::Error> {
        reply.accept().await;
        Ok(())
    }

    async fn data(&mut self, _: ChannelId, data: &[u8], _: &mut ServerSession) -> Result<(), Self::Error> {
        self.dev.lock().unwrap().file.extend_from_slice(data);
        Ok(())
    }

    async fn channel_eof(&mut self, id: ChannelId, session: &mut ServerSession) -> Result<(), Self::Error> {
        if std::mem::take(&mut self.receiving) {
            session.exit_status_request(id, 0)?;
            session.close(id)?;
        }
        Ok(())
    }

    async fn exec_request(&mut self, id: ChannelId, data: &[u8], session: &mut ServerSession) -> Result<(), Self::Error> {
        let cmd = String::from_utf8_lossy(data).to_string();
        session.channel_success(id)?;
        let mut d = self.dev.lock().unwrap();
        d.log.push(format!("ssh {}", cmd));
        if cmd.starts_with("cat > ") {
            d.file.clear();
            self.receiving = true;
            return Ok(());
        }
        let (code, out) = if cmd.starts_with("wc -c") {
            (0, d.file.len().to_string())
        } else if cmd.starts_with("sha256sum") {
            let mut bytes = d.file.clone();
            if d.corrupt_upload {
                bytes[0] ^= 1;
            }
            (0, sha2::Sha256::digest(&bytes).iter().map(|b| format!("{:02x}", b)).collect::<String>() + "  /tmp/firmware.bin")
        } else if cmd == "cat /etc/version" {
            (0, d.version.clone())
        } else if cmd == "cat /proc/uptime" {
            (0, format!("{} 1.0", d.uptime))
        } else if cmd.starts_with("sysupgrade -T") {
            (d.image_test_exit, "Invalid image type".to_string())
        } else if cmd.starts_with("sysupgrade /tmp") {
            if d.reboots_after_flash {
                d.version = "FW_NEW".into();
                d.uptime = 0.0;
            }
            (0, String::new())
        } else if cmd.contains("| passwd") {
            if !d.ignore_passwd {
                d.password = "new".into();
            }
            (0, String::new())
        } else {
            (0, String::new())
        };
        session.data(id, out.into_bytes())?;
        session.exit_status_request(id, code)?;
        session.close(id)?;
        Ok(())
    }
}

fn test_key() -> russh::keys::PrivateKey {
    russh::keys::ssh_key::private::Ed25519Keypair::from_seed(&rand::random()).into()
}

fn test_client() -> Client {
    create_http_client(&Gate::https("test.invalid", 1)).unwrap()
}

/// Starts the fake device and returns its web address and SSH port.
async fn start(dev: Device) -> (Shared, String, u16) {
    let dev = Arc::new(StdMutex::new(dev));
    let web = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", web.local_addr().unwrap());
    let app = axum::Router::new().fallback(http).with_state(dev.clone());
    tokio::spawn(async move { axum::serve(web, app).await.unwrap() });

    let ssh = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ssh_port = ssh.local_addr().unwrap().port();
    let shared = dev.clone();
    tokio::spawn(async move {
        while let Ok((stream, _)) = ssh.accept().await {
            let handler = SshMock { dev: shared.clone(), receiving: false };
            let key = shared.lock().unwrap().host_key.clone();
            let mut config = russh::server::Config::default();
            config.keys = vec![key];
            config.auth_rejection_time = Duration::ZERO;
            let config = Arc::new(config);
            tokio::spawn(async move {
                if let Ok(running) = russh::server::run_stream(config, stream, handler).await {
                    let _ = running.await;
                }
            });
        }
    });
    (dev, base, ssh_port)
}

macro_rules! session {
    ($client:ident, $base:expr, $ubus:expr) => {
        Session { client: &$client, host: "127.0.0.1", base_url: $base, api_url: &format!("{}/api", $base), token: "t", is_ubus: $ubus }
    };
}

fn logged(dev: &Shared, needle: &str) -> bool {
    dev.lock().unwrap().log.iter().any(|l| l.contains(needle))
}

fn job(mode: &str, port: String) -> JobParams {
    JobParams {
        mode: mode.into(),
        device_type: "router".into(),
        ips: vec![],
        all_input_ips: vec![],
        passwords: vec!["old".into()],
        standard_passwords: vec!["new".into()],
        mac_addresses: vec![],
        enable_mac_filter: false,
        username: "admin".into(),
        port,
        workers: 1,
        firmware_path: None,
        backup_file_path: None,
    }
}

#[test]
fn only_reads_on_bare_addresses_may_change_port() {
    assert!(allows_port_fallback("verify", false, false));
    assert!(!allows_port_fallback("verify", true, false));
    assert!(!allows_port_fallback("extract_data", false, true));
    for mode in ["standardize", "restore_config", "backup_config", "reboot", "clear_arp", "reconnect_rms", "add_mac"] {
        assert!(!allows_port_fallback(mode, false, false), "{}", mode);
    }
}

#[tokio::test]
async fn closed_port_never_reaches_another_device() {
    let closed = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap().port();
    for mode in ["restore_config", "standardize", "reboot"] {
        let rec = execute_device_task(format!("127.0.0.1:{}", closed), Arc::new(job(mode, "443".into())), Arc::new(AtomicBool::new(true)), broadcast::channel(64).0).await;
        let rec = rec.record;
        assert_eq!((rec.status.as_str(), rec.details[0].as_str()), ("Failed", "Unreachable / Port Closed"));
    }
    let err = reboot_device_direct(format!("127.0.0.1:{}", closed), "admin", &["old".into()], "443", broadcast::channel(64).0).await;
    assert!(err.unwrap_err().contains("unreachable"));
}

fn iface(filter: &str, list: &[&str]) -> WifiIface {
    WifiIface { mode: "ap".into(), macfilter: filter.into(), maclist: list.iter().map(|s| s.to_string()).collect(), ..Default::default() }
}

#[test]
fn mac_plan_protects_clients() {
    let mac = vec!["AA:BB:CC:DD:EE:FF".to_string()];
    assert_eq!(plan_mac_update(&iface("allow", &[]), &mac, false), MacPlan::Add(mac.clone()));
    assert_eq!(plan_mac_update(&iface("allow", &["AA:BB:CC:DD:EE:FF"]), &mac, false), MacPlan::AlreadyPresent);
    assert!(matches!(plan_mac_update(&iface("deny", &[]), &mac, true), MacPlan::Skip(_)));
    for off in ["", "disable", "disabled", "none"] {
        assert!(matches!(plan_mac_update(&iface(off, &[]), &mac, false), MacPlan::Skip(_)));
        assert_eq!(plan_mac_update(&iface(off, &[]), &mac, true), MacPlan::Add(mac.clone()));
    }
    let client = WifiIface { mode: "sta".into(), ..iface("allow", &[]) };
    assert!(matches!(plan_mac_update(&client, &mac, true), MacPlan::Skip(_)));
    assert_eq!(normalize_mac(" aa-bb-cc-dd-ee-ff "), Some(mac[0].clone()));
    assert_eq!(normalize_mac("AA:BB:CC:DD:EE"), None);
}

const WIRELESS: &str = "config wifi-device 'radio0'\n\toption mode 'x'\n\nconfig wifi-iface 'a'\n\toption mode 'ap'\n\toption ssid 'Open Net'\n\toption key 'k1'\n\nconfig wifi-iface\n\toption mode 'ap'\n\toption ssid 'Staff'\n\toption macfilter 'allow'\n\tlist maclist '00:00:00:00:00:01'\n\nconfig wifi-iface\n\toption mode 'ap'\n\toption ssid 'Block'\n\toption macfilter 'deny'\n";

#[tokio::test]
async fn add_mac_over_ubus_touches_only_active_whitelists() {
    let client = test_client();
    let macs = vec!["AA:BB:CC:DD:EE:FF".to_string()];
    let (dev, base, _) = start(Device { wireless: WIRELESS.into(), ..device() }).await;
    let msg = add_macs(&session!(client, &base, true), &macs, false).await.unwrap();
    assert!(msg.starts_with("Updated 1 SSIDs, 2 skipped"), "{}", msg);
    assert!(logged(&dev, "add_list wireless.@wifi-iface[1].maclist=AA:BB:CC:DD:EE:FF"));
    assert!(logged(&dev, "uci commit"));
    assert!(!logged(&dev, "macfilter") && !logged(&dev, "iface[0]") && !logged(&dev, "iface[2]"));

    let (dev, base, _) = start(Device { wireless: WIRELESS.into(), ubus_code: 0, ..device() }).await;
    add_macs(&session!(client, &base, true), &macs, true).await.unwrap();
    assert!(logged(&dev, "set wireless.@wifi-iface[0].macfilter=allow") && !logged(&dev, "iface[2]"));

    let (_, base, _) = start(Device { wireless: WIRELESS.into(), ubus_code: 1, ..device() }).await;
    assert!(add_macs(&session!(client, &base, true), &macs, false).await.is_err());
}

#[tokio::test]
async fn add_mac_over_rest_reports_partial_and_refused_updates() {
    let client = test_client();
    let macs = vec!["AA:BB:CC:DD:EE:FF".to_string()];
    let interfaces = json!([
        {"id": "1", "ssid": "Staff", "mode": "ap", "macfilter": "allow", "maclist": ["00:00:00:00:00:01"]},
        {"id": "2", "ssid": "Guest", "mode": "ap", "macfilter": "deny", "maclist": []}
    ]);
    let (dev, base, _) = start(Device { interfaces: interfaces.clone(), ..device() }).await;
    add_macs(&session!(client, &base, false), &macs, false).await.unwrap();
    assert!(logged(&dev, "00:00:00:00:00:01") && logged(&dev, "AA:BB:CC:DD:EE:FF") && !logged(&dev, "config/2"));

    let (_, base, _) = start(Device { interfaces, put_success: false, ..device() }).await;
    assert!(add_macs(&session!(client, &base, false), &macs, false).await.is_err());

    let (_, base, _) = start(device()).await;
    assert!(add_macs(&session!(client, &base, false), &macs, false).await.unwrap_err().contains("No SSID"));
}

#[tokio::test]
async fn ubus_failures_are_errors() {
    let client = test_client();
    let (_, base, _) = start(Device { ubus_code: 1, ..device() }).await;
    let s = session!(client, &base, true);
    assert!(matches!(s.ubus("reboot", &[]).await, Err(UbusError::Failed(_))));
    assert!(send_reboot(&s, 1).await.is_err());
    assert!(extract_ubus_wifi(&client, &base, "t").await.is_err());
    let dead = session!(client, "http://127.0.0.1:1", true);
    assert!(matches!(dead.ubus("true", &[]).await, Err(UbusError::NoReply(_))));
}

#[tokio::test]
async fn password_change_needs_a_working_login() {
    let client = test_client();
    let tx = broadcast::channel(64).0;
    for (rest_works, ignored, expected) in [
        (true, false, Ok(())),
        (false, false, Err("refused the password change: REST HTTP 422 nope")),
        (true, true, Err("Not confirmed")), // accepted but not applied
    ] {
        let (dev, base, _) = start(Device { rest_password_change: rest_works, ignore_passwd: ignored, ..device() }).await;
        let res = standardize_password(&session!(client, &base, false), "admin", "old", "new", &tx, "x").await;
        match expected {
            Ok(()) => assert!(res.is_ok() && dev.lock().unwrap().password == "new", "{:?}", res),
            Err(text) => assert!(res.as_ref().unwrap_err().contains(text) && dev.lock().unwrap().password == "old", "{:?}", res),
        }
    }
}

#[tokio::test]
async fn too_simple_passwords_are_explained() {
    let client = test_client();
    let tx = broadcast::channel(64).0;
    let rule = "A password of minimum 8 characters and maximum 4094 characters, at least one uppercase letter, one lowercase letter, one number, one special character is accepted.";
    let (dev, base, _) = start(Device { rest_password_change: false, refusal: rule, ..device() }).await;
    let error = standardize_password(&session!(client, &base, false), "admin", "old", "new", &tx, "x").await.unwrap_err();
    assert_eq!(error, format!("The device refused the new password, so nothing was changed. {}", rule));
    assert_eq!(dev.lock().unwrap().password, "old");
}

#[tokio::test]
async fn restore_checks_file_and_every_step() {
    let client = test_client();
    let mut gz = vec![0x1f, 0x8b];
    gz.extend(vec![7u8; 200_000]);
    for (file, refused_step, is_ubus, expected, applied) in [
        (&gz[..], "-", false, Ok("Restore accepted"), true),
        (&gz[..], "upload", false, Err("upload failed: REST HTTP 404"), false),
        (&gz[..], "apply", false, Err("apply refused: REST HTTP 404"), true),
        (&gz[..], "-", true, Err("needs a newer firmware"), false),
        (b"PK zip file, not a backup", "-", false, Err("not a valid"), false),
    ] {
        let (dev, base, _) = start(Device { refused_step, ..device() }).await;
        let res = restore_backup(&session!(client, &base, is_ubus), file).await;
        match expected {
            Ok(text) => assert!(res.as_ref().unwrap().contains(text), "{:?}", res),
            Err(text) => assert!(res.as_ref().unwrap_err().contains(text), "{:?}", res),
        }
        assert_eq!(logged(&dev, "/api/backup/actions/apply"), applied);
    }
}

#[tokio::test]
async fn firmware_success_requires_a_confirmed_reboot() {
    let image: Vec<u8> = (0..3_000_000u32).map(|i| i as u8).collect();
    let path = std::env::temp_dir().join(format!("teltonika_fw_test_{}.bin", std::process::id()));
    std::fs::write(&path, &image).unwrap();
    let ok = || device();
    let cases = [
        (ok(), "Success", "FW_OLD -> FW_NEW", true),
        (Device { image_test_exit: 1, ..ok() }, "Failed", "rejected this firmware", false),
        (Device { corrupt_upload: true, ..ok() }, "Failed", "checksum mismatch", false),
        (Device { reboots_after_flash: false, ..ok() }, "Failed", "did not reboot", true),
    ];
    let runs = cases.map(|(dev, status, text, flashed)| {
        let path = path.to_string_lossy().to_string();
        async move {
            let (dev, _, port) = start(dev).await;
            let params = JobParams { firmware_path: Some(path), username: "root".into(), ..job("update_firmware", port.to_string()) };
            let timings = FirmwareTimings { settle: Duration::ZERO, back_online: Duration::from_secs(4) };
            let rec = execute_update_firmware("x".into(), "127.0.0.1".into(), port, Arc::new(params), Arc::new(AtomicBool::new(true)), broadcast::channel(256).0, timings).await;
            assert_eq!(rec.status, status, "{:?}", rec.details);
            assert!(rec.details[1].contains(text), "{:?}", rec.details);
            assert_eq!(logged(&dev, "ssh sysupgrade /tmp"), flashed);
        }
    });
    futures::future::join_all(runs).await;
    let _ = std::fs::remove_file(&path);
}

#[test]
fn rms_data_comes_from_the_device() {
    let info = || DeviceInfo { password: "real".into(), ..Default::default() };
    let details = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let got = complete_device_info(info(), "extract_data", &details(&["FW", "111", "AA", "imei"])).unwrap();
    assert_eq!((got.serial.as_deref(), got.mac.as_deref(), got.password.as_str()), (Some("111"), Some("AA"), "real"));
    let got = complete_device_info(info(), "bundle_check", &details(&["222", "N/A", "real"])).unwrap();
    assert_eq!((got.serial.as_deref(), got.mac), (Some("222"), None));
    // Whitelisted client MACs must never be taken for the device.
    assert!(complete_device_info(info(), "check_wifi", &details(&["CC:CC:CC:CC:CC:CC", "ssid", "key"])).is_none());
}

#[tokio::test]
async fn cancel_stops_reads_quickly_and_lists_them_as_cancelled() {
    // Accepts connections but never answers.
    let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let target = format!("127.0.0.1:{}", silent.local_addr().unwrap().port());
    let params = JobParams { ips: vec![target.clone()], all_input_ips: vec![target], ..job("verify", "443".into()) };
    let keep_running = Arc::new(AtomicBool::new(true));
    let (tx, store) = (broadcast::channel(64).0, Arc::new(Mutex::new(HashMap::new())));
    let run = tokio::spawn(run_automation_sequence(Arc::new(params), keep_running.clone(), store.clone(), tx));
    tokio::time::sleep(Duration::from_millis(500)).await;
    keep_running.store(false, Ordering::Relaxed);
    tokio::time::timeout(Duration::from_secs(2), run).await.expect("cancel took too long").unwrap().unwrap();
    assert!(store.lock().await.is_empty());
}

#[tokio::test]
async fn login_failures_name_the_real_cause() {
    let tx = broadcast::channel(256).0;
    let run = |target: String, passwords: &[&str]| {
        let passwords = passwords.iter().map(|p| p.to_string()).collect();
        let params = JobParams { passwords, ..job("verify", "443".into()) };
        execute_device_task(target, Arc::new(params), Arc::new(AtomicBool::new(true)), tx.clone())
    };
    // Accepts connections and hangs up at once.
    let broken = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let target = broken.local_addr().unwrap().to_string();
    let accepted = Arc::new(AtomicUsize::new(0));
    let counter = accepted.clone();
    tokio::spawn(async move {
        while broken.accept().await.is_ok() {
            counter.fetch_add(1, Ordering::SeqCst);
        }
    });
    let detail = run(target, &["a", "b", "c", "d"]).await.record.details[0].clone();
    assert!(detail.starts_with("No answer during login"), "{}", detail);
    // One port check and two login attempts, not one per password.
    assert!(accepted.load(Ordering::SeqCst) <= 3);

    let client = test_client();
    let (_, base, _) = start(device()).await;
    assert_eq!(try_login(&client, &base, "admin", "bad", &tx, "x").await.err(), Some(LoginError::Rejected));
    let (dev, base, _) = start(Device { login_status: Some(404), ..device() }).await;
    let gate = Gate::https("test.invalid", 2);
    let res = login(&client, &gate, &base, "admin", &["a".into(), "b".into()], &AtomicBool::new(true), &tx, "x").await;
    assert_eq!(res.err(), Some(LoginError::Unsupported("HTTP 404".into())));
    assert_eq!(dev.lock().unwrap().log.len(), 3, "the second password must not be sent");
}

#[tokio::test]
async fn changed_ssh_key_stops_before_the_password() {
    let (dev, _, port) = start(device()).await;
    let connect = |password: &'static str| ssh::connect("127.0.0.1", port, &["root"], password);
    assert_eq!(connect("bad").await.err(), Some(LoginError::Rejected));
    assert!(connect("old").await.is_ok());
    dev.lock().unwrap().host_key = test_key();
    assert_eq!(connect("old").await.err(), Some(LoginError::IdentityChanged));
    assert_eq!(identity::trust_changed(&[("127.0.0.1".into(), Some(1))]), Ok(1));
    assert!(connect("old").await.is_ok());
}

#[derive(Debug)]
struct SwapCert(StdMutex<Arc<rustls::sign::CertifiedKey>>);

impl rustls::server::ResolvesServerCert for SwapCert {
    fn resolve(&self, _: rustls::server::ClientHello) -> Option<Arc<rustls::sign::CertifiedKey>> {
        Some(self.0.lock().unwrap().clone())
    }
}

/// Runs the whole action over real HTTPS and counts the requests that got through.
#[tokio::test]
async fn changed_certificate_stops_before_the_password() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let make = || {
        let cert = rcgen::generate_simple_self_signed(vec!["device".to_string()]).unwrap();
        let key = rustls::pki_types::PrivateKeyDer::try_from(cert.key_pair.serialize_der()).unwrap();
        (cert.cert.der().clone(), rustls::crypto::ring::sign::any_supported_type(&key).unwrap())
    };
    let (first, second) = (make(), make());
    let certified = |cert: &rustls::pki_types::CertificateDer<'static>, key: &Arc<dyn rustls::sign::SigningKey>| Arc::new(rustls::sign::CertifiedKey::new(vec![cert.clone()], key.clone()));
    let shown = Arc::new(SwapCert(StdMutex::new(certified(&first.0, &first.1))));
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(identity::crypto_provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_cert_resolver(shown.clone());
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let requests = Arc::new(AtomicUsize::new(0));
    let counter = requests.clone();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let Ok(mut tls) = acceptor.accept(stream).await else { continue };
            let mut buffer = [0u8; 4096];
            if tls.read(&mut buffer).await.unwrap_or(0) > 0 {
                counter.fetch_add(1, Ordering::SeqCst);
                let body = r#"{"data":{"token":"t"}}"#;
                let _ = tls.write_all(format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}", body.len(), body).as_bytes()).await;
                let _ = tls.shutdown().await;
            }
        }
    });
    let verify = || async {
        let before = requests.load(Ordering::SeqCst);
        let record = execute_device_task(format!("127.0.0.1:{}", port), Arc::new(job("verify", "443".into())), Arc::new(AtomicBool::new(true)), broadcast::channel(64).0).await.record;
        (record.status, record.details[0].clone(), requests.load(Ordering::SeqCst) > before)
    };
    let refused = ("Failed".to_string(), LoginError::IdentityChanged.to_string(), false);
    assert_eq!(verify().await, ("Success".into(), "old".into(), true));
    *shown.0.lock().unwrap() = certified(&second.0, &second.1);
    assert_eq!(verify().await, refused);
    // The known certificate, shown by someone who does not have its key.
    *shown.0.lock().unwrap() = certified(&first.0, &second.1);
    assert_eq!(verify().await, refused);
    *shown.0.lock().unwrap() = certified(&second.0, &second.1);
    assert_eq!(verify().await, refused);
    assert_eq!(identity::trust_changed(&[("127.0.0.1".into(), Some(port))]), Ok(1));
    assert_eq!(verify().await.0, "Success");
}
