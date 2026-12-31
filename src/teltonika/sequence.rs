//! Runs an action on many devices at once.
use super::*;

/// Read-only actions can be dropped at any moment. Others must finish their current device.
pub(super) fn can_abort_immediately(mode: &str) -> bool {
    matches!(mode, "verify" | "extract_data" | "extract_data_ap" | "check_wifi" | "bundle_check" | "fetch_mac")
}

pub(super) async fn wait_for_cancel(is_running: &AtomicBool) {
    while is_running.load(Ordering::Relaxed) {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

pub async fn run_automation_sequence(
    params: Arc<JobParams>,
    is_running: Arc<AtomicBool>,
    results_store: Arc<Mutex<HashMap<String, DeviceRecord>>>,
    tx_stream: broadcast::Sender<String>,
) -> Result<String, Box<dyn std::error::Error + Send + Sync>> {
    let total = params.ips.len();
    let completed_counter = Arc::new(AtomicUsize::new(0));

    let _ = tx_stream.send(format!("LIVE:Starting sequence on {} device targets (workers: {})...", total, params.workers));
    let _ = tx_stream.send(format!("PROGRESS:0/{}", total));

    let queue = Arc::new(Mutex::new(VecDeque::from(params.ips.clone())));
    let num_workers = params.workers.clamp(1, 50);
    let mut worker_handles = Vec::with_capacity(num_workers);

    let password_count = params.passwords.len().max(1) as u64;
    let task_timeout = match params.mode.as_str() {
        // Longer than every inner limit together, so a device is never abandoned while flashing.
        "update_firmware" => Duration::from_secs(3600),
        "restore_config" => Duration::from_secs(420),
        "backup_config" => Duration::from_secs(120.max(password_count * 20)),
        "standardize" | "add_mac" => Duration::from_secs(120.max(password_count * 15)),
        _ => Duration::from_secs(45.max(password_count * 15)),
    };

    for _ in 0..num_workers {
        let queue = queue.clone();
        let params = params.clone();
        let is_running = is_running.clone();
        let results_store = results_store.clone();
        let tx = tx_stream.clone();
        let completed_counter = completed_counter.clone();

        let handle = tokio::spawn(async move {
            loop {
                if !is_running.load(Ordering::Relaxed) {
                    break;
                }
                let item = {
                    let mut q = queue.lock().await;
                    q.pop_front()
                };
                let item = match item {
                    Some(i) => i,
                    None => break,
                };

                let _ = tx.send(format!("LIVE:Working on {}...", item));

                let task_fut = execute_device_task(
                    item.clone(),
                    params.clone(),
                    is_running.clone(),
                    tx.clone(),
                );

                let outcome = tokio::select! {
                    done = tokio::time::timeout(task_timeout, task_fut) => done,
                    // No result is stored, so the device is listed as cancelled.
                    _ = wait_for_cancel(&is_running), if can_abort_immediately(&params.mode) => break,
                };
                let result = match outcome {
                    Ok(done) => done,
                    Err(_) => {
                        let _ = tx.send(format!("[ERROR] {} Task timed out ({}s limit exceeded).", item, task_timeout.as_secs()));
                        let details = vec![format!("Timeout ({}s)", task_timeout.as_secs())];
                        DeviceResult { record: failed(item.clone(), details), device: None }
                    }
                };

                {
                    let mut lock = results_store.lock().await;
                    lock.insert(item.clone(), result.record.clone());
                }

                let payload = serde_json::to_string(&result).unwrap_or_default();
                let _ = tx.send(format!("RESULT:{}", payload));

                let current = completed_counter.fetch_add(1, Ordering::Relaxed) + 1;
                let _ = tx.send(format!("PROGRESS:{}/{}", current, total));
            }
        });
        worker_handles.push(handle);
    }

    for handle in worker_handles {
        let _ = handle.await;
    }

    let records = results_store.lock().await;
    save_report(&params, &records, !is_running.load(Ordering::Relaxed))
}
