use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::secret;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PasswordTemplate {
    pub name: String,
    pub passwords: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BundlePort {
    pub port: u16,
    /// Used in the device name of the RMS export.
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub active_template: String,
    pub templates: Vec<PasswordTemplate>,
    #[serde(default)]
    pub standard_passwords: Vec<String>,
    #[serde(default = "default_results_dir")]
    pub results_dir: String,
    #[serde(default)]
    pub workspace_dir: String,
    #[serde(default = "default_theme")]
    pub theme: String,
    /// Display language of the page: "en" or "id".
    #[serde(default = "default_language")]
    pub language: String,
    #[serde(default = "default_font_size")]
    pub font_size: String,
    #[serde(default = "default_font_family")]
    pub font_family: String,
    #[serde(default = "default_workers")]
    pub default_workers: usize,
    #[serde(default)]
    pub is_first_run: bool,
    #[serde(default)]
    pub suggested_workspace_dir: String,
    #[serde(default = "default_port_443")]
    pub default_router_port: u16,
    #[serde(default = "default_port_443")]
    pub default_ap_port: u16,
    #[serde(default = "default_port_22")]
    pub default_ssh_port: u16,
    /// Forwarded ports of the devices behind one address, used by the bundle actions.
    #[serde(default = "default_bundle_ports")]
    pub bundle_ports: Vec<BundlePort>,
    /// Number of Excel results to keep. Zero keeps all of them.
    #[serde(default)]
    pub keep_results: usize,
    /// Message about a repaired settings file. Shown once, never saved.
    #[serde(default)]
    pub notice: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkspacePointer {
    pub workspace_dir: String,
}

fn default_results_dir() -> String {
    "results".to_string()
}

fn default_theme() -> String {
    "system".to_string()
}

fn default_language() -> String {
    "en".to_string()
}

fn default_font_size() -> String {
    "normal".to_string()
}

fn default_font_family() -> String {
    "geist".to_string()
}

fn default_workers() -> usize {
    5
}

fn default_port_443() -> u16 {
    443
}

fn default_port_22() -> u16 {
    22
}

fn default_bundle_ports() -> Vec<BundlePort> {
    [(6443, "AP"), (8443, "Modem"), (9443, "Backup")].map(|(port, name)| BundlePort { port, name: name.to_string() }).to_vec()
}

impl AppConfig {
    fn saved_passwords(&mut self) -> impl Iterator<Item = &mut String> {
        self.templates.iter_mut().flat_map(|t| &mut t.passwords).chain(&mut self.standard_passwords)
    }

    /// The form that is written to disk.
    fn sealed(mut self) -> std::io::Result<Self> {
        for password in self.saved_passwords() {
            *password = secret::seal(password)?;
        }
        Ok(self)
    }

    /// The form that the app works with, and whether passwords of another Windows account were left out.
    fn opened(mut self) -> (Self, bool) {
        let mut locked = false;
        let lists = self.templates.iter_mut().map(|t| &mut t.passwords).chain([&mut self.standard_passwords]);
        for list in lists {
            let readable: Vec<String> = list.iter().filter_map(|p| secret::open(p)).collect();
            locked |= readable.len() != list.len();
            *list = readable;
        }
        (self, locked)
    }

    /// Refuses values that no action could use.
    pub fn check(&self) -> Result<(), String> {
        let mut ports = std::collections::HashSet::new();
        for entry in &self.bundle_ports {
            if entry.port == 0 || !ports.insert(entry.port) {
                return Err(format!("Bundle port {} is invalid or listed twice", entry.port));
            }
            if entry.name.trim().is_empty() {
                return Err(format!("Bundle port {} needs a name", entry.port));
            }
        }
        if ports.is_empty() { Err("At least one bundle port is needed".to_string()) } else { Ok(()) }
    }
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            active_template: "Default".to_string(),
            templates: vec![
                PasswordTemplate {
                    name: "Default".to_string(),
                    passwords: Vec::new(),
                },
            ],
            standard_passwords: Vec::new(),
            results_dir: "results".to_string(),
            workspace_dir: String::new(),
            theme: "system".to_string(),
            language: default_language(),
            font_size: "normal".to_string(),
            font_family: "geist".to_string(),
            default_workers: 5,
            is_first_run: false,
            suggested_workspace_dir: String::new(),
            default_router_port: 443,
            default_ap_port: 443,
            default_ssh_port: 22,
            bundle_ports: default_bundle_ports(),
            keep_results: 0,
            notice: String::new(),
        }
    }
}

/// Each test thread uses its own folder, so tests never touch the settings of the installed app or of each other.
#[cfg(test)]
pub fn get_appdata_dir() -> PathBuf {
    let thread = format!("{:?}", std::thread::current().id()).replace(|c: char| !c.is_ascii_digit(), "");
    std::env::temp_dir().join(format!("teltonika_test_appdata_{}_{}", std::process::id(), thread))
}

#[cfg(not(test))]
pub fn get_appdata_dir() -> PathBuf {
    if let Ok(appdata) = std::env::var("APPDATA") {
        PathBuf::from(appdata).join("TeltonikaOrchestrator")
    } else if let Ok(userprofile) = std::env::var("USERPROFILE") {
        PathBuf::from(userprofile).join("AppData").join("Roaming").join("TeltonikaOrchestrator")
    } else {
        PathBuf::from("TeltonikaOrchestrator")
    }
}

pub fn get_workspace_dir() -> Option<PathBuf> {
    let pointer_file = get_appdata_dir().join("workspace.json");
    if pointer_file.exists()
        && let Ok(content) = fs::read_to_string(&pointer_file)
            && let Ok(ptr) = serde_json::from_str::<WorkspacePointer>(&content) {
                let p = PathBuf::from(&ptr.workspace_dir);
                if p.exists() {
                    return Some(p);
                }
            }
    None
}

/// Config files are read, repaired and replaced by one thread at a time.
static CONFIG_LOCK: Mutex<()> = Mutex::new(());

fn lock_config() -> std::sync::MutexGuard<'static, ()> {
    CONFIG_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

fn config_path(ws: &Path) -> PathBuf {
    ws.join("config").join("templates.json")
}

fn backup_path(ws: &Path) -> PathBuf {
    ws.join("config").join("templates.backup.json")
}

enum ConfigFile {
    Valid(Box<AppConfig>),
    Damaged,
    Missing,
}

/// `Err` means the file exists but cannot be read right now, so it must not be replaced.
fn read_config_file(path: &Path) -> Result<ConfigFile, String> {
    match fs::read(path) {
        // Windows editors may add a byte order mark, which is not valid JSON.
        Ok(bytes) => Ok(match serde_json::from_slice(bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes)) {
            Ok(cfg) => ConfigFile::Valid(cfg),
            Err(_) => ConfigFile::Damaged,
        }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(ConfigFile::Missing),
        Err(e) => Err(format!("Cannot read the settings file {}: {}", path.display(), e)),
    }
}

/// Copies a file aside under a new name, so nothing is ever lost by replacing it.
fn keep_copy(path: &Path, reason: &str) -> std::io::Result<PathBuf> {
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S-%3f");
    let copy = path.with_file_name(format!("templates.{}-{}.json", reason, stamp));
    fs::copy(path, &copy)?;
    Ok(copy)
}

/// Writes to a second file first. A crash leaves either the old or the new content.
pub fn write_atomic(path: &Path, content: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let tmp = path.with_extension("tmp");
    let mut file = fs::File::create(&tmp)?;
    file.write_all(content)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&tmp, path)
}

/// Encrypts passwords that were saved by an older version or typed into the file by hand.
fn seal_file(path: &Path) -> std::io::Result<()> {
    let Ok(ConfigFile::Valid(mut cfg)) = read_config_file(path) else { return Ok(()) };
    if cfg.saved_passwords().all(|p| secret::is_sealed(p)) {
        return Ok(());
    }
    write_atomic(path, &serde_json::to_vec_pretty(&cfg.sealed()?)?)
}

const LOCKED_NOTICE: &str = "Some saved passwords were encrypted by another Windows account or computer, so they cannot be used here. Enter them again under Password Template > Manage.";

fn open_with_notice(cfg: AppConfig, notice: String) -> (Option<AppConfig>, String) {
    let (cfg, locked) = cfg.opened();
    let notices = [notice.as_str(), if locked { LOCKED_NOTICE } else { "" }];
    (Some(cfg), notices.into_iter().filter(|n| !n.is_empty()).collect::<Vec<_>>().join("\n\n"))
}

/// Reads the config of a workspace. A damaged file is kept aside and replaced by the last good backup.
fn read_or_repair(ws: &Path) -> Result<(Option<AppConfig>, String), String> {
    let path = config_path(ws);
    // A folder that cannot be written still has usable settings.
    for file in [&path, &backup_path(ws)] {
        let _ = seal_file(file);
    }
    let problem = match read_config_file(&path)? {
        ConfigFile::Valid(cfg) => return Ok(open_with_notice(*cfg, String::new())),
        ConfigFile::Damaged => {
            let copy = keep_copy(&path, "damaged")
                .and_then(|copy| fs::remove_file(&path).map(|_| copy))
                .map_err(|e| format!("The settings file is damaged and could not be moved aside: {}", e))?;
            format!("The settings file was damaged. A copy was kept as {}.", copy.display())
        }
        ConfigFile::Missing => String::new(),
    };
    if let ConfigFile::Valid(cfg) = read_config_file(&backup_path(ws))? {
        let content = fs::read(backup_path(ws)).map_err(|e| e.to_string())?;
        write_atomic(&path, &content).map_err(|e| format!("Cannot restore the settings backup: {}", e))?;
        let problem = if problem.is_empty() { "The settings file was missing." } else { &problem };
        return Ok(open_with_notice(*cfg, format!("{} Your last backup was restored. Please check your templates.", problem)));
    }
    if !problem.is_empty() {
        return Ok((None, format!("{} No backup was found, so default settings are shown.", problem)));
    }
    Ok((None, String::new()))
}

/// For the native dialogs. Only looks, so a damaged file is still repaired and reported by the page.
pub fn is_indonesian() -> bool {
    let _guard = lock_config();
    let file = get_workspace_dir().map(|ws| read_config_file(&config_path(&ws)));
    matches!(file, Some(Ok(ConfigFile::Valid(cfg))) if cfg.language == "id")
}

/// Zero, which keeps everything, also when the settings cannot be read.
pub fn keep_results() -> usize {
    let _guard = lock_config();
    let file = get_workspace_dir().map(|ws| read_config_file(&config_path(&ws)));
    if let Some(Ok(ConfigFile::Valid(cfg))) = file { cfg.keep_results } else { 0 }
}

pub fn try_load_config() -> Result<AppConfig, String> {
    let _guard = lock_config();
    let workspace = get_workspace_dir();
    let mut notice = String::new();
    if let Some(ws) = &workspace {
        let (found, message) = read_or_repair(ws)?;
        notice = message;
        if let Some(mut cfg) = found {
            cfg.is_first_run = false;
            cfg.workspace_dir = ws.to_string_lossy().to_string();
            cfg.results_dir = ws.join("results").to_string_lossy().to_string();
            cfg.notice = notice;
            return Ok(cfg);
        }
    }

    let suggested = workspace.unwrap_or_else(default_workspace_dir);
    let mut cfg = AppConfig::default();
    if let Ok(ConfigFile::Valid(local)) = read_config_file(Path::new("config/templates.json")) {
        let local = local.opened().0;
        cfg.templates = local.templates;
        cfg.active_template = local.active_template;
    }
    cfg.is_first_run = true;
    cfg.workspace_dir = suggested.to_string_lossy().to_string();
    cfg.results_dir = suggested.join("results").to_string_lossy().to_string();
    cfg.suggested_workspace_dir = cfg.workspace_dir.clone();
    cfg.notice = notice;
    Ok(cfg)
}

/// Tests write reports here instead of into the user's Documents folder.
#[cfg(test)]
fn default_workspace_dir() -> PathBuf {
    std::env::temp_dir().join(format!("teltonika_test_workspace_{}", std::process::id()))
}

#[cfg(not(test))]
fn default_workspace_dir() -> PathBuf {
    let user_profile = std::env::var("USERPROFILE").unwrap_or_else(|_| "C:\\teltonika-orchestrator".to_string());
    Path::new(&user_profile).join("Documents").join("teltonika-orchestrator")
}

/// Folder for reports and backups. Available even when the settings file cannot be read.
pub fn results_dir() -> PathBuf {
    get_workspace_dir().unwrap_or_else(default_workspace_dir).join("results")
}

fn write_pointer(ws: &Path) -> std::io::Result<()> {
    let appdata = get_appdata_dir();
    fs::create_dir_all(&appdata)?;
    let pointer = WorkspacePointer { workspace_dir: ws.to_string_lossy().to_string() };
    write_atomic(&appdata.join("workspace.json"), &serde_json::to_vec_pretty(&pointer)?)
}

pub fn save_config(cfg: &AppConfig) -> Result<(), String> {
    let _guard = lock_config();
    let current = get_workspace_dir();
    let ws = if cfg.workspace_dir.trim().is_empty() {
        current.clone().unwrap_or_else(default_workspace_dir)
    } else {
        PathBuf::from(cfg.workspace_dir.trim())
    };
    write_config(&ws, cfg, current.as_deref() == Some(&*ws)).map_err(|e| format!("Cannot save settings: {}", e))?;
    write_pointer(&ws).map_err(|e| format!("Cannot save the workspace location: {}", e))
}

fn write_config(ws: &Path, cfg: &AppConfig, same_workspace: bool) -> std::io::Result<()> {
    let path = config_path(ws);
    fs::create_dir_all(ws.join("config"))?;
    fs::create_dir_all(ws.join("results"))?;

    let mut to_save = cfg.clone();
    to_save.workspace_dir = ws.to_string_lossy().to_string();
    to_save.results_dir = ws.join("results").to_string_lossy().to_string();
    to_save.notice = String::new();
    let wanted = serde_json::to_value(&to_save)?;
    let content = serde_json::to_vec_pretty(&to_save.sealed()?)?;
    seal_file(&path)?;

    match read_config_file(&path).map_err(std::io::Error::other)? {
        ConfigFile::Valid(saved) => {
            let old = fs::read(&path)?;
            // Encrypting the same password twice gives different text, so the readable forms are compared.
            let (saved, locked) = saved.opened();
            if !locked && serde_json::to_value(&saved)? == wanted {
                return Ok(());
            }
            if locked {
                keep_copy(&path, "locked")?;
            }
            if !same_workspace {
                keep_copy(&path, "replaced")?;
            }
            write_atomic(&backup_path(ws), &old)?;
        }
        ConfigFile::Damaged => {
            keep_copy(&path, "damaged")?;
        }
        ConfigFile::Missing => {}
    }
    write_atomic(&path, &content)
}

/// First-run setup. Settings that already exist in the chosen folder are used, never overwritten.
pub fn setup_workspace(dir: &str) -> Result<(), String> {
    let ws = PathBuf::from(dir);
    let existing = {
        let _guard = lock_config();
        read_or_repair(&ws)?.0
    };
    if existing.is_some() {
        fs::create_dir_all(ws.join("results")).map_err(|e| format!("Cannot create the results folder: {}", e))?;
        return write_pointer(&ws).map_err(|e| format!("Cannot save the workspace location: {}", e));
    }
    let mut cfg = try_load_config()?;
    cfg.is_first_run = false;
    cfg.suggested_workspace_dir = String::new();
    cfg.workspace_dir = dir.to_string();
    save_config(&cfg)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_template(name: &str) -> AppConfig {
        AppConfig { templates: vec![PasswordTemplate { name: name.into(), passwords: vec!["p".into()] }], ..Default::default() }
    }

    fn copies(ws: &Path, reason: &str) -> usize {
        let prefix = format!("templates.{}-", reason);
        fs::read_dir(ws.join("config")).unwrap().flatten().filter(|f| f.file_name().to_string_lossy().starts_with(&prefix)).count()
    }

    /// One test, because all steps share the workspace pointer.
    #[test]
    fn workspace_lifecycle_never_loses_settings() {
        let root = get_appdata_dir();
        assert!(root.starts_with(std::env::temp_dir()), "tests must not touch real settings");
        let _ = fs::remove_dir_all(&root);
        let (a, b) = (root.join("a"), root.join("b"));
        let dir = |p: &Path| p.to_string_lossy().to_string();

        let first = try_load_config().unwrap();
        assert!(first.is_first_run && !first.suggested_workspace_dir.is_empty());
        setup_workspace(&dir(&a)).unwrap();
        assert!(!try_load_config().unwrap().is_first_run);

        for name in ["one", "two"] {
            save_config(&AppConfig { workspace_dir: dir(&a), ..with_template(name) }).unwrap();
        }
        assert_eq!(try_load_config().unwrap().templates[0].name, "two");

        // A damaged file is kept, and the previous version comes back once with a notice.
        fs::write(config_path(&a), b"{ \"templates\": [").unwrap();
        let repaired = try_load_config().unwrap();
        assert_eq!(repaired.templates[0].name, "one");
        assert!(repaired.notice.contains("backup was restored") && !repaired.is_first_run);
        assert_eq!(copies(&a, "damaged"), 1);
        assert_eq!(try_load_config().unwrap().notice, "");

        // Without a backup the damaged file still survives the new setup.
        fs::write(config_path(&a), b"broken").unwrap();
        fs::remove_file(backup_path(&a)).unwrap();
        let lost = try_load_config().unwrap();
        assert!(lost.is_first_run && lost.notice.contains("damaged") && lost.workspace_dir == dir(&a));
        save_config(&AppConfig { workspace_dir: dir(&a), ..with_template("new") }).unwrap();
        assert!(copies(&a, "damaged") >= 2);

        // A byte order mark is not damage.
        let mut bom = b"\xEF\xBB\xBF".to_vec();
        bom.extend(fs::read(config_path(&a)).unwrap());
        fs::write(config_path(&a), bom).unwrap();
        assert_eq!(try_load_config().unwrap().templates[0].name, "new");

        // Moving into a folder with other settings keeps a copy of them.
        fs::create_dir_all(b.join("config")).unwrap();
        fs::write(config_path(&b), serde_json::to_vec(&with_template("other")).unwrap()).unwrap();
        save_config(&AppConfig { workspace_dir: dir(&b), ..with_template("moved") }).unwrap();
        assert_eq!(copies(&b, "replaced"), 1);

        // Setup in a folder that already has settings uses them.
        fs::remove_file(root.join("workspace.json")).unwrap();
        setup_workspace(&dir(&a)).unwrap();
        assert_eq!(try_load_config().unwrap().templates[0].name, "new");

        // An unreadable file is an error, not a first run.
        fs::remove_file(config_path(&a)).unwrap();
        fs::create_dir(config_path(&a)).unwrap();
        assert!(try_load_config().is_err());
        assert!(save_config(&AppConfig { workspace_dir: dir(&a), ..with_template("x") }).is_err());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn passwords_are_encrypted_on_disk() {
        let ws = get_appdata_dir().join("sealed");
        let _ = fs::remove_dir_all(&ws);
        fs::create_dir_all(ws.join("config")).unwrap();
        let read = |path: &Path| fs::read_to_string(path).unwrap();
        let mut cfg = with_template("Lab");
        cfg.templates[0].passwords = vec!["rahasia-1".into(), "rahasia-2".into()];
        cfg.standard_passwords = vec!["rahasia-3".into()];

        // Files of older versions are encrypted when they are read, including the backup.
        for path in [config_path(&ws), backup_path(&ws)] {
            fs::write(path, serde_json::to_vec(&cfg).unwrap()).unwrap();
        }
        let (loaded, notice) = read_or_repair(&ws).unwrap();
        let loaded = loaded.unwrap();
        assert_eq!((&loaded.templates[0].passwords, &loaded.standard_passwords, &*notice), (&cfg.templates[0].passwords, &cfg.standard_passwords, ""));
        for path in [config_path(&ws), backup_path(&ws)] {
            assert!(!read(&path).contains("rahasia"), "{}", path.display());
        }

        // Saving without a change must not replace the backup, saving a change must.
        write_config(&ws, &cfg, true).unwrap();
        let (file, backup) = (read(&config_path(&ws)), read(&backup_path(&ws)));
        write_config(&ws, &cfg, true).unwrap();
        assert_eq!((read(&config_path(&ws)), read(&backup_path(&ws))), (file.clone(), backup));
        cfg.templates[0].passwords.push("rahasia-4".into());
        write_config(&ws, &cfg, true).unwrap();
        assert_eq!(read(&backup_path(&ws)), file);
        assert_eq!(read_or_repair(&ws).unwrap().0.unwrap().templates[0].passwords, cfg.templates[0].passwords);

        // Passwords of another account are left out with a notice, and the file is kept before it is replaced.
        let mut foreign = cfg.clone().sealed().unwrap();
        foreign.templates[0].passwords[0] = "encrypted:v1:AAAA".into();
        fs::write(config_path(&ws), serde_json::to_vec(&foreign).unwrap()).unwrap();
        let (loaded, notice) = read_or_repair(&ws).unwrap();
        assert_eq!((loaded.as_ref().unwrap().templates[0].passwords.len(), &*notice), (2, LOCKED_NOTICE));
        write_config(&ws, &loaded.unwrap(), true).unwrap();
        assert_eq!(copies(&ws, "locked"), 1);
        assert_eq!(read_or_repair(&ws).unwrap().1, "");
        let _ = fs::remove_dir_all(&ws);
    }

    #[test]
    fn older_settings_files_still_load() {
        let cfg: AppConfig = serde_json::from_str(r#"{"active_template":"Default","templates":[]}"#).unwrap();
        assert!(cfg.standard_passwords.is_empty(), "no password may be built in");
        assert_eq!(cfg.bundle_ports.iter().map(|b| b.port).collect::<Vec<_>>(), [6443, 8443, 9443]);
        assert_eq!(cfg.language, "en", "the app stays English until the user changes it");
        assert_eq!(cfg.keep_results, 0, "nothing is deleted until the user asks for it");
        cfg.check().unwrap();
    }

    #[test]
    fn unusable_bundle_ports_are_refused() {
        let with = |ports: &[(u16, &str)]| AppConfig {
            bundle_ports: ports.iter().map(|(port, name)| BundlePort { port: *port, name: name.to_string() }).collect(),
            ..Default::default()
        };
        assert!(with(&[(1, "A"), (2, "B")]).check().is_ok());
        for bad in [&[][..], &[(0, "A")], &[(1, "A"), (1, "B")], &[(1, " ")]] {
            assert!(with(bad).check().is_err(), "{:?}", bad);
        }
    }
}
