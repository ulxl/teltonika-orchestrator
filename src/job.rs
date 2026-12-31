use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Allows one job at a time. A cancelled job stays busy until its last device is finished.
#[derive(Default)]
pub struct JobControl {
    busy: AtomicBool,
    keep_running: Mutex<Option<Arc<AtomicBool>>>,
}

impl JobControl {
    pub fn try_start(self: &Arc<Self>) -> Option<JobGuard> {
        self.busy.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).ok()?;
        // Every job has its own flag, so a new job can never revive a cancelled one.
        let keep_running = Arc::new(AtomicBool::new(true));
        *self.keep_running.lock().unwrap() = Some(keep_running.clone());
        Some(JobGuard { control: self.clone(), keep_running })
    }

    pub fn cancel(&self) -> bool {
        match &*self.keep_running.lock().unwrap() {
            Some(flag) => {
                flag.store(false, Ordering::SeqCst);
                true
            }
            None => false,
        }
    }

    pub fn is_busy(&self) -> bool {
        self.busy.load(Ordering::SeqCst)
    }
}

/// Marks the job as finished when dropped, also after an error or a panic.
pub struct JobGuard {
    control: Arc<JobControl>,
    pub keep_running: Arc<AtomicBool>,
}

impl Drop for JobGuard {
    fn drop(&mut self) {
        *self.control.keep_running.lock().unwrap() = None;
        self.control.busy.store(false, Ordering::SeqCst);
    }
}

fn job_file_dir() -> PathBuf {
    std::env::temp_dir().join("teltonika-orchestrator")
}

/// An uploaded file that belongs to one job and is deleted with it.
#[derive(Debug)]
pub struct JobFile(PathBuf);

impl JobFile {
    pub fn create(name: &str, bytes: &[u8]) -> std::io::Result<Self> {
        let dir = job_file_dir();
        std::fs::create_dir_all(&dir)?;
        let file = Self(dir.join(format!("{}-{}", crate::server::generate_session_token(), name)));
        std::fs::write(&file.0, bytes)?;
        Ok(file)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for JobFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Removes files left behind when the app was closed during a job.
pub fn remove_old_job_files() {
    let Ok(entries) = std::fs::read_dir(job_file_dir()) else { return };
    for entry in entries.flatten() {
        let age = entry.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
        if age.is_some_and(|a| a > Duration::from_secs(24 * 3600)) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancelled_job_blocks_the_next_until_it_ends() {
        let control = Arc::new(JobControl::default());
        assert!(!control.cancel());
        let first = control.try_start().unwrap();
        assert!(control.cancel());
        assert!(control.is_busy() && control.try_start().is_none());
        let old_flag = first.keep_running.clone();
        drop(first);
        let second = control.try_start().unwrap();
        assert!(second.keep_running.load(Ordering::SeqCst) && !old_flag.load(Ordering::SeqCst));
    }

    #[test]
    fn job_files_are_separate_and_temporary() {
        let a = JobFile::create("firmware.bin", b"a").unwrap();
        let b = JobFile::create("firmware.bin", b"b").unwrap();
        assert_eq!((std::fs::read(a.path()).unwrap(), std::fs::read(b.path()).unwrap()), (b"a".to_vec(), b"b".to_vec()));
        let path = a.path().to_path_buf();
        drop(a);
        assert!(!path.exists() && b.path().exists());
    }
}
