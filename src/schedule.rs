//! Runs saved read-only actions at fixed times while the app is open.
use chrono::{Datelike, Duration, Local, NaiveDateTime, NaiveTime};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

use crate::config::{try_load_config, AppConfig};
use crate::job::JobGuard;
use crate::server::AppState;
use crate::targets::{expand_targets, parse_port};
use crate::teltonika::{run_automation_sequence, JobParams};

/// Nobody watches a scheduled run, so only actions that change nothing on a device are allowed.
const ACTIONS: [&str; 6] = ["backup_config", "verify", "extract_data", "extract_data_ap", "check_wifi", "bundle_check"];
/// A run that starts later than this counts as missed.
const GRACE_MINUTES: i64 = 15;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Schedule {
    /// Empty for a new schedule.
    #[serde(default)]
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub action: String,
    /// One device per line.
    pub targets: String,
    /// Name of the password template. The passwords themselves are not copied.
    pub template: String,
    pub username: String,
    pub port: String,
    /// 0 is Monday.
    pub days: Vec<u8>,
    /// Local time as HH:MM.
    pub time: String,
    /// Run a missed time as soon as the app is open again.
    pub catch_up: bool,
    /// Every planned time up to here is done.
    #[serde(default)]
    handled_until: Option<NaiveDateTime>,
    #[serde(default)]
    last_run: String,
    #[serde(default)]
    last_result: String,
    #[serde(default)]
    last_file: String,
}

#[derive(Debug, PartialEq)]
enum Due {
    No,
    Run,
    Missed,
}

impl Schedule {
    fn check(&self) -> Result<NaiveTime, String> {
        if self.name.trim().is_empty() {
            return Err("Enter a name for the schedule.".to_string());
        }
        if !ACTIONS.contains(&self.action.as_str()) {
            return Err("This action cannot be scheduled, because it changes devices.".to_string());
        }
        if self.days.is_empty() || self.days.iter().any(|d| *d > 6) {
            return Err("Choose at least one day.".to_string());
        }
        parse_port(&self.port)?;
        if expand_targets(&self.targets, &self.port, None)?.is_empty() {
            return Err("Enter at least one IP address.".to_string());
        }
        NaiveTime::parse_from_str(&self.time, "%H:%M").map_err(|_| "Enter a valid time.".to_string())
    }

    /// The latest planned time that is not in the future.
    fn latest_slot(&self, now: NaiveDateTime) -> Option<NaiveDateTime> {
        let time = NaiveTime::parse_from_str(&self.time, "%H:%M").ok()?;
        (0..=7)
            .map(|back| (now.date() - Duration::days(back)).and_time(time))
            .find(|slot| *slot <= now && self.days.contains(&(slot.weekday().num_days_from_monday() as u8)))
    }

    fn due(&self, now: NaiveDateTime) -> Due {
        let Some(slot) = self.latest_slot(now).filter(|_| self.enabled) else { return Due::No };
        if self.handled_until.is_some_and(|done| slot <= done) {
            Due::No
        } else if self.catch_up || now - slot <= Duration::minutes(GRACE_MINUTES) {
            Due::Run
        } else {
            Due::Missed
        }
    }
}

static FILE_LOCK: Mutex<()> = Mutex::new(());

fn lock() -> MutexGuard<'static, ()> {
    FILE_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(not(test))]
fn store_path() -> Option<PathBuf> {
    crate::config::get_workspace_dir().map(|ws| ws.join("config").join("schedules.json"))
}

#[cfg(test)]
fn store_path() -> Option<PathBuf> {
    Some(std::env::temp_dir().join(format!("teltonika_test_schedules_{}.json", std::process::id())))
}

fn load() -> Result<Vec<Schedule>, String> {
    let Some(path) = store_path() else { return Ok(Vec::new()) };
    match std::fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| format!("The schedule file is damaged ({}): {}", path.display(), e)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(format!("Cannot read the schedule file {}: {}", path.display(), e)),
    }
}

/// Reads, changes and writes the list in one step. An error in `change` writes nothing.
fn update<T>(change: impl FnOnce(&mut Vec<Schedule>) -> Result<T, String>) -> Result<T, String> {
    let _guard = lock();
    let path = store_path().ok_or("Choose a workspace folder first.")?;
    let mut list = load()?;
    let result = change(&mut list)?;
    let write = || -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        crate::config::write_atomic(&path, &serde_json::to_vec_pretty(&list)?)
    };
    write().map_err(|e| format!("Cannot save the schedules: {}", e))?;
    Ok(result)
}

pub fn list() -> Result<Vec<Schedule>, String> {
    let _guard = lock();
    load()
}

/// Adds or replaces a schedule. Times before now never count as missed.
pub fn save(mut new: Schedule) -> Result<(), String> {
    new.check()?;
    new.handled_until = Some(Local::now().naive_local());
    update(|list| {
        if new.id.is_empty() {
            new.id = crate::server::generate_session_token();
            list.push(new);
            return Ok(());
        }
        let old = list.iter_mut().find(|s| s.id == new.id).ok_or("This schedule no longer exists.")?;
        (new.last_run, new.last_result, new.last_file) = (old.last_run.clone(), old.last_result.clone(), old.last_file.clone());
        *old = new;
        Ok(())
    })
}

pub fn delete(id: &str) -> Result<(), String> {
    update(|list| {
        list.retain(|s| s.id != id);
        Ok(())
    })
}

/// `started` marks every planned time up to now as done. The end of a run must not do that,
/// or a time that passed during a long run would be skipped.
fn record(id: &str, started: bool, result: &str, file: &str) {
    let now = Local::now().naive_local();
    // Fails only when the file is unusable, which the schedule window shows on its own.
    let _ = update(|list| {
        if let Some(s) = list.iter_mut().find(|s| s.id == id) {
            if started {
                s.handled_until = Some(now);
                s.last_run = now.format("%Y-%m-%d %H:%M").to_string();
            }
            s.last_result = result.to_string();
            s.last_file = file.to_string();
        }
        Ok(())
    });
}

fn build_params(schedule: &Schedule, cfg: &AppConfig) -> Result<JobParams, String> {
    schedule.check()?;
    let template = cfg.templates.iter().find(|t| t.name == schedule.template);
    let passwords = template.ok_or_else(|| format!("Password template '{}' no longer exists", schedule.template))?.passwords.clone();
    if passwords.is_empty() {
        return Err(format!("Password template '{}' has no passwords", schedule.template));
    }
    let bundle_ports: Vec<u16> = cfg.bundle_ports.iter().map(|b| b.port).collect();
    let ips = expand_targets(&schedule.targets, &schedule.port, (schedule.action == "bundle_check").then_some(&bundle_ports[..]))?;
    Ok(JobParams {
        mode: schedule.action.clone(),
        device_type: if matches!(schedule.action.as_str(), "check_wifi" | "extract_data_ap") { "ap" } else { "router" }.to_string(),
        all_input_ips: ips.clone(),
        ips,
        passwords,
        standard_passwords: Vec::new(),
        mac_addresses: Vec::new(),
        enable_mac_filter: false,
        username: if schedule.username.trim().is_empty() { "admin".to_string() } else { schedule.username.trim().to_string() },
        port: schedule.port.clone(),
        ssh_port: if cfg.default_ssh_port == 0 { 22 } else { cfg.default_ssh_port },
        workers: cfg.default_workers.clamp(1, 50),
        firmware_path: None,
        backup_file_path: None,
    })
}

/// Uses its own results and log channel, so the table of a manual run is left alone.
async fn run(state: &AppState, schedule: Schedule, job: JobGuard) {
    struct Running<'a>(&'a AppState);
    impl Drop for Running<'_> {
        fn drop(&mut self) {
            *self.0.running_schedule.lock().unwrap_or_else(|e| e.into_inner()) = None;
        }
    }
    *state.running_schedule.lock().unwrap_or_else(|e| e.into_inner()) = Some(schedule.id.clone());
    let _running = Running(state);
    // Written first: a crash must not repeat the same run again and again.
    record(&schedule.id, true, "Started, not finished", "");

    let params = match try_load_config().and_then(|cfg| build_params(&schedule, &cfg)) {
        Ok(params) => Arc::new(params),
        Err(e) => return record(&schedule.id, false, &format!("Not started: {}", e), ""),
    };
    let total = params.ips.len();
    let results = Arc::new(tokio::sync::Mutex::new(HashMap::new()));
    let log = tokio::sync::broadcast::channel(16).0;
    let report = run_automation_sequence(params, job.keep_running.clone(), results.clone(), log).await;
    let succeeded = results.lock().await.values().filter(|r| r.record.status == "Success").count();
    let stopped = if job.keep_running.load(std::sync::atomic::Ordering::SeqCst) { "" } else { "Stopped, " };
    let summary = format!("{}{} of {} succeeded", stopped, succeeded, total);
    match report {
        Ok(file) => record(&schedule.id, false, &summary, &file),
        Err(e) => record(&schedule.id, false, &format!("{}. The report could not be saved: {}", summary, e), ""),
    }
}

/// `Err` when another operation or an update is active.
fn reserve(state: &AppState) -> Result<JobGuard, String> {
    let job = state.job.try_start().ok_or("Another operation is still running.")?;
    if state.update.is_active() {
        return Err("An app update is in progress.".to_string());
    }
    Ok(job)
}

pub fn run_now(state: &AppState, id: &str) -> Result<(), String> {
    let schedule = list()?.into_iter().find(|s| s.id == id).ok_or("This schedule no longer exists.")?;
    let job = reserve(state)?;
    let state = state.clone();
    tokio::spawn(async move { run(&state, schedule, job).await });
    Ok(())
}

/// Starts what is due. Schedules for the same time run one after another.
async fn tick(state: &AppState, now: NaiveDateTime) {
    let Ok(schedules) = list() else { return };
    for schedule in schedules {
        match schedule.due(now) {
            Due::No => {}
            Due::Missed => record(&schedule.id, true, "Missed, the app was closed or busy", ""),
            // While something else runs, it stays due and is tried again.
            Due::Run => {
                if let Ok(job) = reserve(state) {
                    run(state, schedule, job).await;
                    // The list may have changed during the run.
                    return;
                }
            }
        }
    }
}

pub async fn run_scheduler(state: AppState) {
    loop {
        tokio::time::sleep(std::time::Duration::from_secs(10)).await;
        tick(&state, Local::now().naive_local()).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M").unwrap()
    }

    /// Monday and Thursday at 02:00. 2026-12-28 is a Monday.
    fn weekly() -> Schedule {
        Schedule {
            name: "Weekly".into(),
            enabled: true,
            action: "verify".into(),
            targets: "127.0.0.1:1".into(),
            template: "Lab".into(),
            port: "443".into(),
            days: vec![0, 3],
            time: "02:00".into(),
            catch_up: true,
            handled_until: Some(at("2026-12-27 12:00")),
            ..Default::default()
        }
    }

    #[test]
    fn runs_once_per_planned_time() {
        let mut s = weekly();
        assert_eq!(s.due(at("2026-12-28 01:59")), Due::No);
        assert_eq!(s.due(at("2026-12-28 02:00")), Due::Run);
        // Days later it still runs once, not once per missed day.
        assert_eq!(s.due(at("2027-01-02 09:00")), Due::Run);
        s.handled_until = Some(at("2027-01-02 09:00"));
        assert_eq!(s.due(at("2027-01-03 23:00")), Due::No);
        assert_eq!(s.due(at("2027-01-04 02:01")), Due::Run);

        let strict = Schedule { catch_up: false, ..weekly() };
        assert_eq!(strict.due(at("2026-12-28 02:15")), Due::Run);
        assert_eq!(strict.due(at("2026-12-28 02:16")), Due::Missed);
        assert_eq!(Schedule { enabled: false, ..weekly() }.due(at("2026-12-28 02:00")), Due::No);
    }

    #[test]
    fn only_safe_and_complete_schedules_are_accepted() {
        assert!(weekly().check().is_ok());
        for action in ["update_firmware", "restore_config", "standardize", "add_mac", "reboot", "clear_arp", "reconnect_rms", ""] {
            assert!(Schedule { action: action.into(), ..weekly() }.check().is_err(), "{}", action);
        }
        for bad in [
            Schedule { days: vec![], ..weekly() },
            Schedule { days: vec![7], ..weekly() },
            Schedule { time: "25:00".into(), ..weekly() },
            Schedule { targets: " \n".into(), ..weekly() },
            Schedule { targets: "10.0.0.300".into(), ..weekly() },
            Schedule { port: "0".into(), ..weekly() },
            Schedule { name: " ".into(), ..weekly() },
        ] {
            assert!(bad.check().is_err(), "{:?}", bad);
        }
    }

    #[test]
    fn passwords_come_from_the_current_template() {
        let mut cfg = AppConfig::default();
        assert!(build_params(&weekly(), &cfg).unwrap_err().contains("no longer exists"));
        cfg.templates[0].name = "Lab".into();
        assert!(build_params(&weekly(), &cfg).unwrap_err().contains("no passwords"));
        cfg.templates[0].passwords = vec!["p".into()];
        assert_eq!(build_params(&weekly(), &cfg).unwrap().ips, ["127.0.0.1:1"]);
        let bundle = Schedule { action: "bundle_check".into(), ..weekly() };
        assert_eq!(build_params(&bundle, &cfg).unwrap().ips.len(), 3);
    }

    /// One test, because all steps share the schedule file.
    #[tokio::test]
    async fn due_schedules_wait_for_other_operations_and_run_once() {
        let state = AppState::new();
        save(weekly()).unwrap();
        let id = list().unwrap()[0].id.clone();
        let handled = |value| update(|l| { l[0].handled_until = Some(value); Ok(()) }).unwrap();
        let now = Local::now().naive_local();

        tick(&state, now).await;
        assert_eq!(list().unwrap()[0].last_run, "", "a new schedule must not run for a past time");

        handled(now - Duration::days(30));
        let busy = state.job.try_start().unwrap();
        tick(&state, now).await;
        assert_eq!(list().unwrap()[0].last_run, "");
        assert!(run_now(&state, &id).is_err());
        drop(busy);

        // The template does not exist here, so the run ends with that reason.
        tick(&state, now).await;
        let done = list().unwrap()[0].clone();
        assert!(done.last_result.contains("no longer exists"), "{}", done.last_result);
        assert_eq!(done.due(now), Due::No);
        assert!(!state.job.is_busy() && state.running_schedule.lock().unwrap().is_none());

        // Editing keeps the last result, and an unknown id is refused.
        save(Schedule { id: id.clone(), name: "Renamed".into(), ..weekly() }).unwrap();
        let edited = list().unwrap()[0].clone();
        assert!(edited.name == "Renamed" && !edited.last_result.is_empty());
        assert!(save(Schedule { id: "x".into(), ..weekly() }).is_err());
        delete(&id).unwrap();
        assert!(list().unwrap().is_empty());
        let _ = std::fs::remove_file(store_path().unwrap());
    }
}
