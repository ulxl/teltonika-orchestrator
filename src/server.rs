use axum::{
    extract::{DefaultBodyLimit, Multipart, Path, Query, Request, State},
    http::header,
    middleware::{self, Next},
    response::{
        sse::{Event, KeepAlive, Sse},
        Response,
    },
    routing::{get, post},
    Json, Router,
};
use futures::stream::Stream;
use serde_json::json;
use std::collections::HashMap;
use std::convert::Infallible;
use std::sync::Arc;
use tokio::sync::{broadcast, Mutex};
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::StreamExt;

use crate::config::{results_dir, save_config, try_load_config, AppConfig};
use crate::job::{JobControl, JobFile};
use crate::targets::{expand_targets, parse_target};
use crate::teltonika::{run_automation_sequence, DeviceResult, JobParams};

/// The latest manual operation, for a page that lost the live log.
#[derive(Default)]
pub struct LastRun {
    pub mode: String,
    pub port: String,
    /// Name of the report. `None` until the operation has ended.
    pub file: Option<String>,
}

#[derive(Clone)]
pub struct AppState {
    pub job: Arc<JobControl>,
    pub tx_stream: broadcast::Sender<String>,
    pub results_store: Arc<Mutex<HashMap<String, DeviceResult>>>,
    pub all_input_ips: Arc<Mutex<Vec<String>>>,
    pub last_run: Arc<Mutex<LastRun>>,
    pub session_token: Arc<str>,
    pub update: Arc<crate::updater::UpdateControl>,
    /// Id of the schedule that is running now.
    pub running_schedule: Arc<std::sync::Mutex<Option<String>>>,
}

impl AppState {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self {
            job: Default::default(),
            tx_stream: broadcast::channel(4096).0,
            results_store: Default::default(),
            all_input_ips: Default::default(),
            last_run: Default::default(),
            session_token: Arc::from(generate_session_token()),
            update: Default::default(),
            running_schedule: Default::default(),
        }
    }
}

pub fn generate_session_token() -> String {
    use rand::RngCore;
    let mut bytes = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    bytes.iter().map(|b| format!("{:02x}", b)).collect()
}

#[derive(Clone)]
struct ApiGuard {
    token: Arc<str>,
    port: u16,
}

/// EventSource cannot send headers, so only the stream route accepts the token in the query string.
fn request_token(req: &Request) -> Option<&str> {
    if let Some(value) = req.headers().get("x-session-token") {
        return value.to_str().ok();
    }
    if req.uri().path() == "/api/stream" {
        return req.uri().query()?.split('&').find_map(|pair| pair.strip_prefix("token="));
    }
    None
}

async fn guard_requests(State(guard): State<ApiGuard>, req: Request, next: Next) -> Response {
    let deny = |status: u16, message: &'static str| Response::builder().status(status).body(message.into()).unwrap();
    let hosts = [format!("127.0.0.1:{}", guard.port), format!("localhost:{}", guard.port)];

    let host = req.headers().get(header::HOST).and_then(|v| v.to_str().ok());
    if !host.is_some_and(|h| hosts.iter().any(|allowed| allowed == h)) {
        return deny(403, "Host not allowed");
    }
    if let Some(origin) = req.headers().get(header::ORIGIN) {
        let origin_host = origin.to_str().ok().and_then(|o| o.strip_prefix("http://"));
        if !origin_host.is_some_and(|o| hosts.iter().any(|allowed| allowed == o)) {
            return deny(403, "Origin not allowed");
        }
    }
    if req.uri().path().starts_with("/api/") && request_token(&req) != Some(&*guard.token) {
        return deny(401, "Missing or invalid session token");
    }
    next.run(req).await
}

pub fn create_router(state: AppState, port: u16) -> Router {
    let guard = ApiGuard { token: state.session_token.clone(), port };
    Router::new()
        .route("/", get(serve_index))
        .route("/{name}", get(serve_asset))
        .route("/fonts/{name}", get(serve_font))
        .route("/api/templates", get(get_templates).post(update_templates))
        .route("/api/setup", post(complete_setup))
        .route("/api/browse-folder", post(browse_folder))
        .route("/api/open-workspace-dir", post(open_workspace_dir))
        .route("/api/open-templates-dir", post(open_templates_dir))
        .route("/api/open-url", post(open_external_url))
        .route("/api/check-update", get(check_update_endpoint))
        .route("/api/apply-update", post(apply_update_endpoint))
        .route("/api/cancel-update", post(cancel_update_endpoint))
        .route("/api/start", post(start_job))
        .route("/api/status", get(get_status))
        .route("/api/history", get(get_history))
        .route("/api/history/{file}", get(get_past_result))
        .route("/api/stop", post(stop_job))
        .route("/api/reboot", post(reboot_single_endpoint))
        .route("/api/trust-devices", post(trust_devices))
        .route("/api/schedules", get(get_schedules).post(save_schedule))
        .route("/api/schedules/delete", post(delete_schedule))
        .route("/api/schedules/run", post(run_schedule))
        .route("/api/stream", get(stream_logs))
        .route("/api/open/{filename}", get(open_file))
        .route("/api/open-results-dir", post(open_results_dir))
        .layer(DefaultBodyLimit::max(256 * 1024 * 1024))
        .layer(middleware::from_fn_with_state(guard, guard_requests))
        .with_state(state)
}

const CONTENT_SECURITY_POLICY: &str = "default-src 'none'; script-src 'self'; connect-src 'self'; \
img-src 'self' data:; style-src 'self' 'unsafe-inline'; font-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";

async fn serve_index() -> Response {
    Response::builder()
        .header("content-type", "text/html; charset=utf-8")
        .header("content-security-policy", CONTENT_SECURITY_POLICY)
        .header("referrer-policy", "no-referrer")
        .header("x-content-type-options", "nosniff")
        .header("cache-control", "no-cache, no-store, must-revalidate")
        .header("pragma", "no-cache")
        .header("expires", "0")
        .body(include_str!("../ui/index.html").into())
        .unwrap()
}

/// Style sheet and scripts of the page.
const ASSETS: [(&str, &str); 13] = [
    ("styles.css", include_str!("../ui/styles.css")),
    ("lang-id.js", include_str!("../ui/lang-id.js")),
    ("i18n.js", include_str!("../ui/i18n.js")),
    ("core.js", include_str!("../ui/core.js")),
    ("settings.js", include_str!("../ui/settings.js")),
    ("templates.js", include_str!("../ui/templates.js")),
    ("update.js", include_str!("../ui/update.js")),
    ("targets.js", include_str!("../ui/targets.js")),
    ("jobs.js", include_str!("../ui/jobs.js")),
    ("results.js", include_str!("../ui/results.js")),
    ("logs.js", include_str!("../ui/logs.js")),
    ("schedules.js", include_str!("../ui/schedules.js")),
    ("history.js", include_str!("../ui/history.js")),
];

async fn serve_asset(Path(name): Path<String>) -> Response {
    let Some((_, content)) = ASSETS.iter().find(|(asset, _)| *asset == name) else {
        return error(404, "Unknown file");
    };
    let content_type = if name.ends_with(".css") { "text/css; charset=utf-8" } else { "application/javascript; charset=utf-8" };
    Response::builder()
        .header("content-type", content_type)
        .header("x-content-type-options", "nosniff")
        .header("cache-control", "no-cache, no-store, must-revalidate")
        .body((*content).into())
        .unwrap()
}

/// The fonts are part of the app, so it looks the same without internet.
const FONTS: [(&str, &[u8]); 5] = [
    ("geist.woff2", include_bytes!("../ui/fonts/geist.woff2")),
    ("geist-mono.woff2", include_bytes!("../ui/fonts/geist-mono.woff2")),
    ("inter.woff2", include_bytes!("../ui/fonts/inter.woff2")),
    ("plus-jakarta-sans.woff2", include_bytes!("../ui/fonts/plus-jakarta-sans.woff2")),
    ("plus-jakarta-sans-italic.woff2", include_bytes!("../ui/fonts/plus-jakarta-sans-italic.woff2")),
];

async fn serve_font(Path(name): Path<String>) -> Response {
    match FONTS.iter().find(|(font, _)| *font == name) {
        Some((_, bytes)) => Response::builder()
            .header("content-type", "font/woff2")
            .header("cache-control", "max-age=86400")
            .body((*bytes).into())
            .unwrap(),
        None => error(404, "Unknown font"),
    }
}

fn error(status: u16, message: &str) -> Response {
    Response::builder()
        .status(status)
        .header("content-type", "application/json")
        .body(json!({ "status": "error", "message": message }).to_string().into())
        .unwrap()
}

async fn get_templates() -> Result<Json<AppConfig>, Response> {
    try_load_config().map(Json).map_err(|e| error(500, &e))
}

async fn update_templates(Json(payload): Json<AppConfig>) -> Result<Json<serde_json::Value>, Response> {
    payload.check().map_err(|e| error(400, &e))?;
    save_config(&payload).map_err(|e| error(500, &e))?;
    Ok(Json(json!({ "status": "ok" })))
}

/// Keeps an uploaded file for one job. A failed upload stops the job instead of using an older file.
async fn store_upload(field: axum::extract::multipart::Field<'_>, name: &str) -> Result<Option<JobFile>, Response> {
    let bytes = field.bytes().await.map_err(|e| error(400, &format!("Upload failed: {}", e.body_text())))?;
    if bytes.is_empty() {
        return Ok(None);
    }
    JobFile::create(name, &bytes).map(Some).map_err(|e| error(500, &format!("Cannot store the uploaded file: {}", e)))
}

const NO_PASSWORD: &str = "No password is set. Add your device passwords under Password Template > Manage.";

async fn start_job(
    State(state): State<AppState>,
    mut multipart: Multipart,
) -> Result<Json<serde_json::Value>, Response> {
    // Reserved before the upload is read. Every early return below frees it again.
    let Some(job) = state.job.try_start() else {
        return Err(conflict("The previous operation is still running or stopping. Wait until it has finished."));
    };

    if state.update.is_active() {
        return Err(conflict("An app update is in progress. Wait for it or cancel it first."));
    }

    let mut mode = "verify".to_string();
    let mut device_type = "router".to_string();
    let mut ips_raw = String::new();
    let mut passwords_raw = String::new();
    let mut mac_raw = String::new();
    let mut username = "admin".to_string();
    let mut port = "443".to_string();
    let mut workers = 5usize;
    let mut is_retry = false;
    let mut enable_mac_filter = false;
    let mut firmware_file: Option<JobFile> = None;
    let mut backup_file: Option<JobFile> = None;
    let mut standard_password_override: Option<String> = None;

    while let Some(field) = multipart.next_field().await.map_err(|e| error(400, &format!("Upload failed: {}", e.body_text())))? {
        let name = field.name().unwrap_or("").to_string();
        if name == "mode" {
            mode = field.text().await.unwrap_or_default();
        } else if name == "deviceType" {
            device_type = field.text().await.unwrap_or_default();
        } else if name == "ips" {
            ips_raw = field.text().await.unwrap_or_default();
        } else if name == "passwords" {
            passwords_raw = field.text().await.unwrap_or_default();
        } else if name == "mac_addresses" {
            mac_raw = field.text().await.unwrap_or_default();
        } else if name == "username" {
            username = field.text().await.unwrap_or_default();
        } else if name == "port" {
            port = field.text().await.unwrap_or_default();
        } else if name == "workers" {
            if let Ok(w) = field.text().await.unwrap_or_default().parse::<usize>() {
                workers = w.clamp(1, 50);
            }
        } else if name == "is_retry" {
            is_retry = field.text().await.unwrap_or_default() == "true";
        } else if name == "enable_mac_filter" {
            enable_mac_filter = field.text().await.unwrap_or_default() == "true";
        } else if name == "firmware_file" {
            firmware_file = store_upload(field, "firmware.bin").await?;
        } else if name == "backup_file" {
            backup_file = store_upload(field, "backup.tar.gz").await?;
        } else if name == "standard_password" {
            let p = field.text().await.unwrap_or_default().trim().to_string();
            if !p.is_empty() {
                standard_password_override = Some(p);
            }
        }
    }

    if mode == "update_firmware" {
        if username.trim().is_empty() || username == "admin" {
            username = "root".to_string();
        }
        if port.trim().is_empty() || port == "443" || port == "8443" {
            port = "22".to_string();
        }
        if firmware_file.is_none() {
            return Err(error(400, "Select a firmware file first."));
        }
    } else if mode == "restore_config" && backup_file.is_none() {
        return Err(error(400, "Select a backup file first."));
    }

    let cfg = try_load_config().map_err(|e| error(500, &e))?;
    let is_bundle_mode = mode == "bundle_check" || mode == "reconnect_rms_bundle";
    let bundle_ports: Vec<u16> = cfg.bundle_ports.iter().map(|b| b.port).collect();
    // A retry already lists every port as its own target.
    let expand = (is_bundle_mode && !is_retry).then_some(&bundle_ports[..]);
    let target_items = expand_targets(&ips_raw, &port, expand).map_err(|e| error(400, &e))?;
    if target_items.is_empty() {
        return Err(error(400, "No IP addresses provided"));
    }

    let mut passwords: Vec<String> = passwords_raw
        .split(',')
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
        .collect();

    let mut standard_passwords = cfg.standard_passwords.clone();
    if let Some(target_pwds_raw) = standard_password_override {
        let parsed: Vec<String> = target_pwds_raw
            .split(',')
            .map(|p| p.trim().to_string())
            .filter(|p| !p.is_empty())
            .collect();
        if !parsed.is_empty() {
            standard_passwords = parsed;
        }
    }
    if passwords.is_empty() {
        passwords = standard_passwords.clone();
    }
    if passwords.is_empty() {
        return Err(error(400, NO_PASSWORD));
    }
    if mode == "standardize" && standard_passwords.is_empty() {
        return Err(error(400, "Enter the new standard password first."));
    }

    let mac_addresses: Vec<String> = mac_raw
        .lines()
        .map(|m| m.trim().to_uppercase())
        .filter(|m| !m.is_empty())
        .collect();

    *state.last_run.lock().await = LastRun { mode: mode.clone(), port: port.clone(), file: None };
    if is_retry {
        // Until it is checked again, a device must not show its old result.
        let mut results = state.results_store.lock().await;
        target_items.iter().for_each(|target| { results.remove(target); });
    } else {
        let mut all_ips_lock = state.all_input_ips.lock().await;
        *all_ips_lock = target_items.clone();
        state.results_store.lock().await.clear();
    }

    let all_saved_ips = state.all_input_ips.lock().await.clone();

    let job_params = Arc::new(JobParams {
        mode,
        device_type,
        ips: target_items,
        all_input_ips: all_saved_ips,
        passwords,
        standard_passwords,
        mac_addresses,
        enable_mac_filter,
        username,
        port,
        ssh_port: if cfg.default_ssh_port == 0 { 22 } else { cfg.default_ssh_port },
        workers,
        firmware_path: firmware_file.as_ref().map(|f| f.path().to_string_lossy().to_string()),
        backup_file_path: backup_file.as_ref().map(|f| f.path().to_string_lossy().to_string()),
    });

    tokio::spawn(async move {
        let tx = state.tx_stream.clone();
        let result = run_automation_sequence(job_params, job.keep_running.clone(), state.results_store.clone(), tx.clone()).await;
        let done = result.unwrap_or_else(|e| {
            let _ = tx.send(format!("[ERROR] Sequence failed: {}", e));
            String::new()
        });
        drop((firmware_file, backup_file));
        // Free the job first: the page may start the next one as soon as it reads DONE.
        state.last_run.lock().await.file = Some(done.clone());
        drop(job);
        let _ = tx.send(format!("DONE:{}", done));
    });

    Ok(Json(json!({ "message": "Sequence started" })))
}

/// Everything a page needs to show the latest manual operation without the live log.
async fn get_status(State(state): State<AppState>) -> Json<serde_json::Value> {
    let run = state.last_run.lock().await;
    let results: Vec<DeviceResult> = state.results_store.lock().await.values().cloned().collect();
    let targets = state.all_input_ips.lock().await.clone();
    let active = !run.mode.is_empty() && run.file.is_none() && state.job.is_busy();
    Json(json!({ "active": active, "mode": run.mode, "port": run.port, "file": run.file, "targets": targets, "results": results }))
}

#[derive(serde::Deserialize)]
struct HistoryQuery {
    #[serde(default)]
    skip: usize,
}

async fn get_history(Query(query): Query<HistoryQuery>) -> Result<Json<crate::history::HistoryPage>, Response> {
    let page = tokio::task::spawn_blocking(move || crate::history::list(&results_dir(), query.skip)).await;
    page.map(Json).map_err(|_| error(500, "The history cannot be read."))
}

async fn get_past_result(Path(file): Path<String>) -> Result<Json<crate::history::Report>, Response> {
    if crate::history::result_time(&file).is_none() {
        return Err(error(400, "This is not a result file."));
    }
    let path = results_dir().join(&file);
    if !path.exists() {
        return Err(error(404, "This result file no longer exists."));
    }
    let report = tokio::task::spawn_blocking(move || crate::history::read_report(&path)).await;
    report.map_err(|_| error(500, "The history cannot be read."))?.map(Json).map_err(|e| error(500, &e))
}

#[derive(serde::Deserialize)]
struct TrustPayload {
    targets: Vec<String>,
}

/// Accepts the certificates and SSH keys that these devices showed in this session.
async fn trust_devices(Json(payload): Json<TrustPayload>) -> Result<Json<serde_json::Value>, Response> {
    let targets = payload.targets.iter().map(|t| parse_target(t)).collect::<Result<Vec<_>, _>>().map_err(|e| error(400, &e))?;
    let trusted = crate::identity::trust_changed(&targets).map_err(|e| error(500, &e))?;
    Ok(Json(json!({ "trusted": trusted })))
}

async fn get_schedules(State(state): State<AppState>) -> Result<Json<serde_json::Value>, Response> {
    let schedules = crate::schedule::list().map_err(|e| error(500, &e))?;
    let running = state.running_schedule.lock().unwrap_or_else(|e| e.into_inner()).clone();
    Ok(Json(json!({ "schedules": schedules, "running": running })))
}

async fn save_schedule(Json(payload): Json<crate::schedule::Schedule>) -> Result<Json<serde_json::Value>, Response> {
    crate::schedule::save(payload).map_err(|e| error(400, &e))?;
    Ok(Json(json!({ "status": "ok" })))
}

#[derive(serde::Deserialize)]
struct ScheduleId {
    id: String,
}

async fn delete_schedule(Json(payload): Json<ScheduleId>) -> Result<Json<serde_json::Value>, Response> {
    crate::schedule::delete(&payload.id).map_err(|e| error(500, &e))?;
    Ok(Json(json!({ "status": "ok" })))
}

async fn run_schedule(State(state): State<AppState>, Json(payload): Json<ScheduleId>) -> Result<Json<serde_json::Value>, Response> {
    crate::schedule::run_now(&state, &payload.id).map_err(|e| conflict(&e))?;
    Ok(Json(json!({ "status": "ok" })))
}

async fn stop_job(State(state): State<AppState>) -> Json<serde_json::Value> {
    let stopping = state.job.cancel();
    if stopping {
        let _ = state.tx_stream.send("CANCEL_REQUESTED".to_string());
        let _ = state.tx_stream.send("LIVE:Cancel requested by user.".to_string());
    }
    Json(json!({ "stopping": stopping }))
}

async fn stream_logs(
    State(state): State<AppState>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let rx = state.tx_stream.subscribe();
    let stream = BroadcastStream::new(rx).map(|msg| {
        // Too many lines at once: the page asks for the results it missed.
        Ok(Event::default().data(msg.unwrap_or_else(|_| "RESYNC".to_string())))
    });

    Sse::new(stream).keep_alive(KeepAlive::default())
}

async fn open_file(Path(filename): Path<String>) -> Result<Json<serde_json::Value>, Response> {
    if !filename.ends_with(".xlsx") || filename.contains('/') || filename.contains('\\') {
        return Err(Response::builder().status(400).body("Invalid filename".into()).unwrap());
    }
    let filepath = results_dir().join(&filename);
    if !filepath.exists() {
        return Err(error(404, "This result file no longer exists."));
    }
    match open::that(&filepath) {
        Ok(_) => Ok(Json(json!({ "message": "File opened" }))),
        Err(e) => Err(Response::builder().status(500).body(format!("Failed to open file: {}", e).into()).unwrap()),
    }
}

async fn open_results_dir() -> Result<Json<serde_json::Value>, Response> {
    let path = results_dir();
    let path = path.as_path();
    if !path.exists() {
        let _ = std::fs::create_dir_all(path);
    }
    match open::that(path) {
        Ok(_) => Ok(Json(json!({ "message": "Folder opened" }))),
        Err(e) => Err(Response::builder().status(500).body(format!("Failed to open folder: {}", e).into()).unwrap()),
    }
}

async fn open_workspace_dir() -> Result<Json<serde_json::Value>, Response> {
    let results = results_dir();
    let path = results.parent().unwrap_or(&results);
    if !path.exists() {
        let _ = std::fs::create_dir_all(path);
    }
    match open::that(path) {
        Ok(_) => Ok(Json(json!({ "message": "Folder opened" }))),
        Err(e) => Err(Response::builder().status(500).body(format!("Failed to open folder: {}", e).into()).unwrap()),
    }
}

#[derive(Debug, serde::Deserialize)]
struct SetupPayload {
    workspace_dir: String,
}

async fn complete_setup(Json(payload): Json<SetupPayload>) -> Result<Json<serde_json::Value>, Response> {
    let ws_dir = payload.workspace_dir.trim().to_string();
    if ws_dir.is_empty() {
        return Err(Response::builder().status(400).body("Workspace directory cannot be empty".into()).unwrap());
    }

    crate::config::setup_workspace(&ws_dir).map_err(|e| error(500, &e))?;
    Ok(Json(json!({ "status": "ok" })))
}

async fn browse_folder() -> Json<serde_json::Value> {
    let selected = tokio::task::spawn_blocking(|| {
        rfd::FileDialog::new()
            .set_title(if crate::config::is_indonesian() { "Pilih Folder Workspace" } else { "Select Workspace Folder" })
            .pick_folder()
            .map(|p| p.to_string_lossy().to_string())
    })
    .await
    .unwrap_or(None);

    Json(json!({ "path": selected }))
}

async fn open_templates_dir() -> Result<Json<serde_json::Value>, Response> {
    let path = results_dir().with_file_name("config");
    let path = path.as_path();
    if !path.exists() {
        let _ = std::fs::create_dir_all(path);
    }
    match open::that(path) {
        Ok(_) => Ok(Json(json!({ "message": "Folder opened" }))),
        Err(e) => Err(Response::builder().status(500).body(format!("Failed to open folder: {}", e).into()).unwrap()),
    }
}

#[derive(Debug, serde::Deserialize)]
struct OpenUrlPayload {
    url: String,
}

async fn open_external_url(Json(payload): Json<OpenUrlPayload>) -> Result<Json<serde_json::Value>, Response> {
    let url = payload.url.trim().to_string();
    if url.starts_with("http://") || url.starts_with("https://") {
        match open::that(&url) {
            Ok(_) => Ok(Json(json!({ "status": "ok" }))),
            Err(e) => Err(Response::builder()
                .status(500)
                .header("content-type", "application/json")
                .body(json!({ "status": "error", "message": format!("Failed to open URL: {}", e) }).to_string().into())
                .unwrap()),
        }
    } else {
        Err(Response::builder()
            .status(400)
            .header("content-type", "application/json")
            .body(json!({ "status": "error", "message": "Invalid URL" }).to_string().into())
            .unwrap())
    }
}

async fn check_update_endpoint() -> Result<Json<crate::updater::CheckUpdateResult>, Response> {
    match crate::updater::check_for_updates().await {
        Ok(res) => Ok(Json(res)),
        Err(e) => Err(Response::builder()
            .status(500)
            .header("content-type", "application/json")
            .body(json!({ "status": "error", "message": e }).to_string().into())
            .unwrap()),
    }
}

fn conflict(message: &str) -> Response {
    error(409, message)
}

async fn apply_update_endpoint(State(state): State<AppState>) -> Result<Json<serde_json::Value>, Response> {
    // Updating restarts the app, which would cut off a running job (for example a firmware upload).
    // Each side reserves itself before checking the other, so both can never run together.
    if !state.update.begin() {
        return Err(conflict("An update is already in progress."));
    }
    if state.job.is_busy() {
        state.update.release();
        return Err(conflict("An operation is still running. Update after it finishes."));
    }
    tokio::spawn(async move { crate::updater::run_update(&state.update, state.tx_stream.clone()).await });
    Ok(Json(json!({ "status": "started" })))
}

async fn cancel_update_endpoint(State(state): State<AppState>) -> Result<Json<serde_json::Value>, Response> {
    if state.update.cancel() {
        Ok(Json(json!({ "status": "cancelling" })))
    } else {
        Err(conflict("The update can no longer be cancelled."))
    }
}

#[derive(Debug, serde::Deserialize)]
struct RebootPayload {
    ip: String,
    username: Option<String>,
    port: Option<String>,
    passwords: Option<Vec<String>>,
}

async fn reboot_single_endpoint(
    State(state): State<AppState>,
    Json(payload): Json<RebootPayload>,
) -> Result<Json<serde_json::Value>, Response> {
    let ip = payload.ip.trim().to_string();
    if ip.is_empty() {
        return Err(Response::builder()
            .status(400)
            .header("content-type", "application/json")
            .body(json!({ "status": "error", "message": "IP address cannot be empty" }).to_string().into())
            .unwrap());
    }

    let username = payload.username.unwrap_or_else(|| "admin".to_string());
    let port = payload.port.unwrap_or_else(|| "443".to_string());

    let cfg = try_load_config().map_err(|e| error(500, &e))?;
    let mut candidate_passwords = Vec::new();

    if let Some(pwds) = payload.passwords {
        for p in pwds {
            let trimmed = p.trim().to_string();
            if !trimmed.is_empty() && !candidate_passwords.contains(&trimmed) {
                candidate_passwords.push(trimmed);
            }
        }
    }

    if let Some(tmpl) = cfg.templates.iter().find(|t| t.name == cfg.active_template) {
        for p in &tmpl.passwords {
            if !candidate_passwords.contains(p) {
                candidate_passwords.push(p.clone());
            }
        }
    }

    for p in &cfg.standard_passwords {
        if !candidate_passwords.contains(p) {
            candidate_passwords.push(p.clone());
        }
    }

    if candidate_passwords.is_empty() {
        return Err(error(400, NO_PASSWORD));
    }
    let tx = state.tx_stream.clone();

    match crate::teltonika::reboot_device_direct(ip, &username, &candidate_passwords, &port, tx).await {
        Ok(msg) => Ok(Json(json!({ "status": "ok", "message": msg }))),
        Err(err) => Err(Response::builder()
            .status(500)
            .header("content-type", "application/json")
            .body(json!({ "status": "error", "message": format!("Reboot failed: {}", err) }).to_string().into())
            .unwrap()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use tower::ServiceExt;

    async fn status(method: &str, uri: &str, headers: &[(&str, &str)]) -> u16 {
        let state = AppState {
            session_token: Arc::from("secret"),
            ..AppState::new()
        };
        let mut req = Request::builder().method(method).uri(uri);
        for (k, v) in headers {
            req = req.header(*k, *v);
        }
        let res = create_router(state, 5000).oneshot(req.body(Body::empty()).unwrap()).await.unwrap();
        res.status().as_u16()
    }

    const HOST: (&str, &str) = ("host", "127.0.0.1:5000");
    const TOKEN: (&str, &str) = ("x-session-token", "secret");

    #[tokio::test]
    async fn api_requires_token() {
        assert_eq!(status("GET", "/", &[HOST]).await, 200);
        assert_eq!(status("GET", "/fonts/geist.woff2", &[HOST]).await, 200);
        for tag in include_str!("../ui/index.html").split("<script src=\"").skip(1) {
            let script = tag.split('"').next().unwrap();
            assert_eq!(status("GET", script, &[HOST]).await, 200, "{}", script);
        }
        assert_eq!(status("GET", "/styles.css", &[HOST]).await, 200);
        assert_eq!(status("GET", "/other.js", &[HOST]).await, 404);
        assert_eq!(status("GET", "/fonts/other.woff2", &[HOST]).await, 404);
        assert_eq!(status("POST", "/api/trust-devices", &[HOST]).await, 401);
        assert_eq!(status("GET", "/api/schedules", &[HOST]).await, 401);
        assert_eq!(status("GET", "/api/templates", &[HOST]).await, 401);
        assert_eq!(status("GET", "/api/status", &[HOST]).await, 401);
        assert_eq!(status("GET", "/api/history", &[HOST]).await, 401);
        assert_eq!(status("GET", "/api/history/..%5Cconfig%5Ctemplates.json", &[HOST, TOKEN]).await, 400);
        assert_eq!(status("GET", "/api/templates", &[HOST, ("x-session-token", "wrong")]).await, 401);
        assert_eq!(status("GET", "/api/templates?token=secret", &[HOST]).await, 401);
        assert_eq!(status("GET", "/api/stream", &[HOST]).await, 401);
        assert_eq!(status("GET", "/api/stream?token=secret", &[HOST]).await, 200);
        assert_eq!(status("POST", "/api/stop", &[HOST]).await, 401);
        assert_eq!(status("POST", "/api/stop", &[HOST, TOKEN]).await, 200);
    }

    #[tokio::test]
    async fn foreign_host_and_origin_are_rejected() {
        assert_eq!(status("GET", "/", &[("host", "evil.example:5000")]).await, 403);
        assert_eq!(status("POST", "/api/stop", &[HOST, TOKEN, ("origin", "https://evil.example")]).await, 403);
        assert_eq!(status("POST", "/api/stop", &[HOST, TOKEN, ("origin", "null")]).await, 403);
        assert_eq!(status("POST", "/api/stop", &[HOST, TOKEN, ("origin", "http://127.0.0.1:5000")]).await, 200);
    }

    #[tokio::test]
    async fn update_waits_for_running_jobs() {
        let state = AppState::new();
        let _job = state.job.try_start().unwrap();
        assert_eq!(apply_update_endpoint(State(state.clone())).await.unwrap_err().status(), 409);
        assert!(!state.update.is_active());
        assert_eq!(cancel_update_endpoint(State(state)).await.unwrap_err().status(), 409);
    }

    #[test]
    fn session_tokens_are_random() {
        let token = generate_session_token();
        assert_eq!(token.len(), 64);
        assert_ne!(token, generate_session_token());
    }
}
