use serde::Serialize;
use std::future::Future;
use std::path::Path;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;
use tokio::sync::broadcast::Sender;

#[derive(Debug, Clone, Serialize)]
pub struct CheckUpdateResult {
    pub update_available: bool,
    pub current_version: String,
    pub latest_version: String,
    pub release_name: String,
    pub release_notes: String,
    pub published_at: String,
    pub download_url: String,
    pub asset_size: u64,
}

pub fn parse_version(v: &str) -> (u32, u32, u32) {
    let clean = v.trim().trim_start_matches('v').trim_start_matches('V');
    let parts: Vec<&str> = clean.split('.').collect();
    let major = parts.get(0).and_then(|p| p.parse::<u32>().ok()).unwrap_or(0);
    let minor = parts.get(1).and_then(|p| p.parse::<u32>().ok()).unwrap_or(0);
    let patch = parts.get(2).and_then(|p| {
        let numeric: String = p.chars().take_while(|c| c.is_ascii_digit()).collect();
        numeric.parse::<u32>().ok()
    }).unwrap_or(0);
    (major, minor, patch)
}

pub fn is_newer_version(current: &str, remote: &str) -> bool {
    let c = parse_version(current);
    let r = parse_version(remote);
    r > c
}

pub fn cleanup_old_executable() {
    if let Ok(exe) = std::env::current_exe() {
        let old = exe.with_extension("old");
        if old.exists() {
            let _ = std::fs::remove_file(old);
        }
        let new_tmp = exe.with_extension("new");
        if new_tmp.exists() {
            let _ = std::fs::remove_file(new_tmp);
        }
    }
}

/// Explains a refused update check. GitHub allows 60 anonymous requests per hour for each IP address.
fn describe_refusal(status: u16, remaining: Option<&str>, reset_epoch: Option<&str>) -> String {
    if status == 429 || (status == 403 && remaining == Some("0")) {
        let reset = reset_epoch
            .and_then(|v| v.parse::<i64>().ok())
            .and_then(|secs| chrono::DateTime::from_timestamp(secs, 0))
            // One minute later, because the display drops the seconds.
            .map(|t| (t + chrono::Duration::minutes(1)).with_timezone(&chrono::Local).format("%H:%M").to_string());
        return match reset {
            Some(time) => format!("GitHub's hourly limit for update checks is reached. Try again after {}.", time),
            None => "GitHub's hourly limit for update checks is reached. Try again in an hour.".to_string(),
        };
    }
    match status {
        404 => "No published release was found.".to_string(),
        500..=599 => format!("GitHub is having problems (HTTP {}). Try again later.", status),
        _ => format!("GitHub refused the update check (HTTP {}).", status),
    }
}

pub async fn check_for_updates() -> Result<CheckUpdateResult, String> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .build()
        .map_err(|e| e.to_string())?;

    let url = "https://api.github.com/repos/ulxl/teltonika-orchestrator/releases/latest";
    let res = client
        .get(url)
        .header("User-Agent", "teltonika-orchestrator-updater")
        .header("Accept", "application/vnd.github.v3+json")
        .send()
        .await
        .map_err(|_| "Cannot reach GitHub. Check the internet connection.".to_string())?;

    if !res.status().is_success() {
        let header = |name: &str| res.headers().get(name).and_then(|v| v.to_str().ok());
        return Err(describe_refusal(res.status().as_u16(), header("x-ratelimit-remaining"), header("x-ratelimit-reset")));
    }

    let val: serde_json::Value = res.json().await.map_err(|e| format!("Failed to parse release JSON: {}", e))?;
    let tag_name = val.get("tag_name").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let release_name = val.get("name").and_then(|v| v.as_str()).unwrap_or(&tag_name).to_string();
    let release_notes = val.get("body").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let published_at = val.get("published_at").and_then(|v| v.as_str()).unwrap_or("").to_string();

    let mut download_url = String::new();
    let mut asset_size = 0u64;

    if let Some(assets) = val.get("assets").and_then(|v| v.as_array()) {
        for asset in assets {
            let name = asset.get("name").and_then(|v| v.as_str()).unwrap_or("");
            if name == "teltonika-orchestrator.exe" {
                download_url = asset.get("browser_download_url").and_then(|v| v.as_str()).unwrap_or("").to_string();
                asset_size = asset.get("size").and_then(|v| v.as_u64()).unwrap_or(0);
                break;
            } else if name == "rust-app.exe" && download_url.is_empty() {
                download_url = asset.get("browser_download_url").and_then(|v| v.as_str()).unwrap_or("").to_string();
                asset_size = asset.get("size").and_then(|v| v.as_u64()).unwrap_or(0);
            }
        }
    }

    let current_version = env!("CARGO_PKG_VERSION").to_string();
    let update_available = is_newer_version(&current_version, &tag_name) && !download_url.is_empty();

    Ok(CheckUpdateResult {
        update_available,
        current_version,
        latest_version: tag_name,
        release_name,
        release_notes,
        published_at,
        download_url,
        asset_size,
    })
}

const IDLE: u8 = 0;
const DOWNLOADING: u8 = 1;
const CANCELLING: u8 = 2;
const INSTALLING: u8 = 3;

/// Tracks the one update that may run at a time.
#[derive(Default)]
pub struct UpdateControl(AtomicU8);

impl UpdateControl {
    fn advance(&self, from: u8, to: u8) -> bool {
        self.0.compare_exchange(from, to, Ordering::SeqCst, Ordering::SeqCst).is_ok()
    }

    pub fn begin(&self) -> bool {
        self.advance(IDLE, DOWNLOADING)
    }

    /// Undoes `begin` when the update cannot start after all.
    pub fn release(&self) {
        self.0.store(IDLE, Ordering::SeqCst);
    }

    /// Works only while downloading. Once files are being replaced it is too late.
    pub fn cancel(&self) -> bool {
        self.advance(DOWNLOADING, CANCELLING)
    }

    pub fn is_active(&self) -> bool {
        self.0.load(Ordering::SeqCst) != IDLE
    }

    async fn cancelled(&self) {
        while self.0.load(Ordering::SeqCst) != CANCELLING {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
}

async fn download(url: &str, expected_size: u64, dest: &Path, tx: &Sender<String>) -> Result<(), String> {
    use tokio::io::AsyncWriteExt;
    use tokio_stream::StreamExt;

    // Limits silence, not the total time, so slow connections can still finish.
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(20))
        .read_timeout(Duration::from_secs(60))
        .build()
        .map_err(|e| e.to_string())?;
    let _ = tx.send("[UPDATE_PROGRESS] 0%".to_string());
    let res = client
        .get(url)
        .header("User-Agent", "teltonika-orchestrator-updater")
        .send()
        .await
        .map_err(|_| "Cannot reach the download server. Check the internet connection.".to_string())?;
    if !res.status().is_success() {
        return Err(format!("Download failed with HTTP {}", res.status()));
    }

    let mut file = tokio::fs::File::create(dest).await.map_err(|e| format!("Failed to create temporary file: {}", e))?;
    let mut stream = res.bytes_stream();
    let mut downloaded = 0u64;
    let mut last_percent = 0;
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| "The connection was lost while downloading.".to_string())?;
        file.write_all(&chunk).await.map_err(|e| format!("Failed to write update file: {}", e))?;
        downloaded += chunk.len() as u64;
        let percent = (downloaded * 100).checked_div(expected_size).unwrap_or(0).min(100);
        if percent != last_percent {
            last_percent = percent;
            let _ = tx.send(format!("[UPDATE_PROGRESS] {}%", percent));
        }
    }
    file.flush().await.map_err(|e| format!("Failed to write update file: {}", e))?;
    if downloaded != expected_size {
        return Err(format!("Download incomplete: {} of {} bytes.", downloaded, expected_size));
    }
    Ok(())
}

/// Returns false when the user cancelled. A failed or cancelled download leaves no file behind.
async fn download_unless_cancelled(control: &UpdateControl, work: impl Future<Output = Result<(), String>>, dest: &Path) -> Result<bool, String> {
    let result = tokio::select! {
        done = work => done.map(|_| control.advance(DOWNLOADING, INSTALLING)),
        _ = control.cancelled() => Ok(false),
    };
    if !matches!(result, Ok(true)) {
        // Windows may need a moment to release the file.
        for _ in 0..20 {
            if !dest.exists() || std::fs::remove_file(dest).is_ok() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
    result
}

/// Runs an update started with `UpdateControl::begin`. Exits the app when it succeeds.
pub async fn run_update(control: &UpdateControl, tx: Sender<String>) {
    match apply_update(control, &tx).await {
        Ok(()) => {
            let _ = tx.send("[UPDATE_CANCELLED]".to_string());
        }
        Err(e) => {
            let _ = tx.send(format!("[UPDATE_ERROR] {}", e));
        }
    }
    control.release();
}

async fn apply_update(control: &UpdateControl, tx: &Sender<String>) -> Result<(), String> {
    let current_exe = std::env::current_exe().map_err(|e| format!("Cannot find current exe: {}", e))?;
    let new_exe = current_exe.with_extension("new");
    let work = async {
        let info = check_for_updates().await?;
        if info.download_url.is_empty() {
            return Err("No executable asset found in latest release".to_string());
        }
        download(&info.download_url, info.asset_size, &new_exe, tx).await
    };
    if !download_unless_cancelled(control, work, &new_exe).await? {
        return Ok(());
    }

    let _ = tx.send("[UPDATE_STATUS] Installing...".to_string());
    let old_exe = current_exe.with_extension("old");
    if old_exe.exists() {
        let _ = std::fs::remove_file(&old_exe);
    }

    std::fs::rename(&current_exe, &old_exe).map_err(|e| format!("Failed to backup current executable: {}", e))?;
    std::fs::rename(&new_exe, &current_exe).map_err(|e| {
        let _ = std::fs::rename(&old_exe, &current_exe);
        format!("Failed to activate new executable: {}", e)
    })?;

    let _ = tx.send("[UPDATE_SUCCESS] Relaunching Teltonika Orchestrator...".to_string());

    tokio::time::sleep(tokio::time::Duration::from_millis(600)).await;

    std::process::Command::new(&current_exe)
        .spawn()
        .map_err(|e| format!("Failed to launch updated application: {}", e))?;

    tokio::time::sleep(tokio::time::Duration::from_millis(300)).await;
    std::process::exit(0);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Serves 1000 bytes, then keeps the connection open when `stall` is set.
    async fn serve(stall: bool) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let app = axum::Router::new().fallback(move || async move {
            let first = futures::stream::iter([Ok::<_, std::io::Error>(vec![7u8; 1000])]);
            let rest = futures::stream::once(async move {
                if stall {
                    std::future::pending::<()>().await;
                }
                Ok(Vec::new())
            });
            axum::body::Body::from_stream(futures::StreamExt::chain(first, rest))
        });
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        url
    }

    #[tokio::test]
    async fn download_completes_fails_or_cancels_cleanly() {
        let dest = |name: &str| std::env::temp_dir().join(format!("teltonika_update_{}_{}", name, std::process::id()));
        let tx = tokio::sync::broadcast::channel(256).0;

        let (path, control) = (dest("ok"), UpdateControl::default());
        assert!(control.begin() && !control.begin());
        let url = serve(false).await;
        assert_eq!(download_unless_cancelled(&control, download(&url, 1000, &path, &tx), &path).await, Ok(true));
        assert_eq!(std::fs::read(&path).unwrap().len(), 1000);
        assert!(!control.cancel(), "too late to cancel while installing");
        std::fs::remove_file(&path).unwrap();

        let (path, control) = (dest("short"), UpdateControl::default());
        control.begin();
        assert!(download_unless_cancelled(&control, download(&url, 2000, &path, &tx), &path).await.unwrap_err().contains("incomplete"));
        assert!(!path.exists());

        let (path, control) = (dest("cancel"), UpdateControl::default());
        control.begin();
        let url = serve(true).await;
        let mut rx = tx.subscribe();
        let cancel = async {
            while rx.recv().await.unwrap() != "[UPDATE_PROGRESS] 50%" {}
            assert!(path.exists() && control.cancel());
        };
        let (result, _) = tokio::join!(download_unless_cancelled(&control, download(&url, 2000, &path, &tx), &path), cancel);
        assert_eq!(result, Ok(false));
        assert!(!path.exists());
    }

    #[test]
    fn refused_checks_are_explained() {
        let limited = describe_refusal(403, Some("0"), Some("1798724384"));
        let expected = chrono::DateTime::from_timestamp(1798724384 + 60, 0).unwrap().with_timezone(&chrono::Local).format("%H:%M").to_string();
        assert!(limited.contains("hourly limit") && limited.contains(&expected), "{}", limited);
        assert!(describe_refusal(403, Some("0"), Some("junk")).contains("in an hour"));
        assert!(describe_refusal(429, None, None).contains("hourly limit"));
        assert!(!describe_refusal(403, Some("12"), None).contains("limit is reached"));
        assert!(describe_refusal(404, Some("5"), None).contains("No published release"));
        assert!(describe_refusal(503, None, None).contains("503"));
    }

    #[test]
    fn test_version_parsing_and_comparison() {
        assert!(is_newer_version("1.1.0", "v1.2.0"));
        assert!(is_newer_version("1.2.0", "v1.3.0"));
        assert!(is_newer_version("1.1.0", "1.1.1"));
        assert!(is_newer_version("1.1.0", "2.0.0"));
        assert!(!is_newer_version("1.1.0", "1.1.0"));
        assert!(!is_newer_version("1.1.0", "v1.1.0"));
        assert!(!is_newer_version("1.2.0", "v1.1.9"));
        assert!(!is_newer_version("1.3.0", "v1.2.9"));
    }
}
