//! Lists, shows and cleans up the Excel results of past operations.
use calamine::{Data, Reader, Xlsx};
use chrono::NaiveDateTime;
use serde::Serialize;
use std::path::Path;

const PAGE_SIZE: usize = 50;

#[derive(Debug, Serialize)]
pub struct Entry {
    pub file: String,
    pub time: String,
    /// Empty when an older file does not tell which action it came from.
    pub action: String,
    pub total: usize,
    pub success: usize,
    pub failed: usize,
    pub readable: bool,
}

#[derive(Debug, Serialize)]
pub struct HistoryPage {
    pub entries: Vec<Entry>,
    pub total: usize,
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub action: String,
    pub headers: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

/// Time in the name of a result file. `None` for every other file, which is never listed or deleted.
pub fn result_time(name: &str) -> Option<NaiveDateTime> {
    let stamp = name.strip_prefix("results_")?.strip_suffix(".xlsx")?;
    let complete = stamp.len() == 15 && stamp.bytes().enumerate().all(|(i, b)| if i == 8 { b == b'_' } else { b.is_ascii_digit() });
    complete.then(|| NaiveDateTime::parse_from_str(stamp, "%Y%m%d_%H%M%S").ok())?
}

/// Newest first.
fn result_files(dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut names: Vec<String> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|name| result_time(name).is_some())
        .collect();
    names.sort_by(|a, b| b.cmp(a));
    names
}

/// Reports before version 1.9.0 do not name their action, but most have their own columns.
fn action_of(headers: &[String]) -> &'static str {
    let has = |name: &str| headers.iter().any(|h| h == name);
    let first = headers.first().map(String::as_str).unwrap_or_default();
    match headers.len() {
        _ if has("IMEI") => "extract_data",
        _ if has("SSID1") && has("Firmware") => "extract_data_ap",
        _ if has("SSID1") => "check_wifi",
        _ if has("New Password") => "standardize",
        _ if has("Backup File") => "backup_config",
        _ if has("RMS State") => "reconnect_rms_bundle",
        _ if first == "IP:Port" => "bundle_check",
        _ if has("Mac Address (perline)") && has("Details") => "add_mac",
        4 if has("Password") && has("Details") => "update_firmware",
        3 if has("Password") => "verify",
        _ => "",
    }
}

pub fn read_report(path: &Path) -> Result<Report, String> {
    let unreadable = |e: calamine::XlsxError| format!("This result file cannot be read: {}", e);
    let mut book: Xlsx<_> = calamine::open_workbook(path).map_err(unreadable)?;
    let sheet = book.worksheet_range("Results").map_err(unreadable)?;
    // The first column only counts the rows.
    let mut lines = sheet.rows().map(|row| row.iter().skip(1).map(Data::to_string).collect::<Vec<_>>());
    let headers = lines.next().unwrap_or_default();
    let rows = lines.collect();
    let named = book.worksheet_range("Info").ok().and_then(|info| info.get((0, 0)).map(Data::to_string));
    Ok(Report { action: named.unwrap_or_else(|| action_of(&headers).to_string()), headers, rows })
}

/// One page of the list, because every listed file is opened to count its devices.
pub fn list(dir: &Path, skip: usize) -> HistoryPage {
    let names = result_files(dir);
    let total = names.len();
    let entries = names.into_iter().skip(skip).take(PAGE_SIZE).map(|file| {
        let time = result_time(&file).map(|t| t.format("%Y-%m-%d %H:%M:%S").to_string()).unwrap_or_default();
        let report = read_report(&dir.join(&file));
        let readable = report.is_ok();
        let report = report.unwrap_or(Report { action: String::new(), headers: Vec::new(), rows: Vec::new() });
        let count = |status: &str| report.rows.iter().filter(|row| row.get(1).is_some_and(|s| s.starts_with(status))).count();
        Entry { file, time, total: report.rows.len(), success: count("Success"), failed: count("Failed"), readable, action: report.action }
    });
    HistoryPage { entries: entries.collect(), total }
}

/// Deletes the oldest results, so that `keep` remain. Zero keeps all of them. `newest` is never deleted,
/// also when the clock was wrong before. Files that are open in Excel stay until the next time.
pub fn prune(dir: &Path, keep: usize, newest: &str) {
    if keep == 0 {
        return;
    }
    for name in result_files(dir).iter().filter(|name| *name != newest).skip(keep - 1) {
        let _ = std::fs::remove_file(dir.join(name));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::excel::{save_excel, ExcelExportData};

    fn folder(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("teltonika_test_{}_{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn saved_reports_can_be_listed_and_shown() {
        let dir = folder("history");
        let text = |cells: &[&str]| cells.iter().map(|c| c.to_string()).collect::<Vec<_>>();
        let data = ExcelExportData {
            action: "restore_config".into(),
            headers: text(&["IP Address", "Status", "Details"]),
            rows: vec![text(&["10.0.0.1", "Success", "001"]), text(&["10.0.0.2", "Failed", "a\nb"]), text(&["10.0.0.3", "Cancelled", "-"])],
        };
        let file = save_excel(&data, &dir.to_string_lossy()).unwrap();
        let report = read_report(&dir.join(&file)).unwrap();
        assert_eq!((report.action, report.headers, report.rows), (data.action, data.headers, data.rows));

        std::fs::write(dir.join("results_20200101_000000.xlsx"), b"broken").unwrap();
        let page = list(&dir, 0);
        assert_eq!((page.total, page.entries[0].total, page.entries[0].success, page.entries[0].failed), (2, 3, 1, 1));
        assert!(page.entries[0].readable && !page.entries[1].readable);
        assert!(list(&dir, 2).entries.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_old_results_are_deleted() {
        let dir = folder("prune");
        std::fs::create_dir(dir.join("backups")).unwrap();
        let results = ["results_20260101_000000.xlsx", "results_20260102_000000.xlsx", "results_20260103_000000.xlsx"];
        let others = ["backups/results_20200101_000000.xlsx", "results_final.xlsx", "results_20260101_000000 - copy.xlsx", "notes.txt"];
        for name in results.iter().chain(&others) {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        prune(&dir, 0, results[2]);
        assert_eq!(result_files(&dir).len(), 3);
        prune(&dir, 2, results[0]);
        assert_eq!(result_files(&dir), [results[2], results[0]], "the file just written stays, whatever its date");
        prune(&dir, 1, results[2]);
        assert_eq!(result_files(&dir), [results[2]]);
        assert!(others.iter().all(|name| dir.join(name).exists()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn older_reports_are_recognised_by_their_columns() {
        let action = |cells: &[&str]| action_of(&cells.iter().map(|c| c.to_string()).collect::<Vec<_>>());
        assert_eq!(action(&["IP Address", "Status", "Password"]), "verify");
        assert_eq!(action(&["IP Address", "Status", "Password", "Details"]), "update_firmware");
        assert_eq!(action(&["IP:Port", "Status", "Serial Number", "MAC Address", "Password"]), "bundle_check");
        assert_eq!(action(&["IP Address", "Status", "Details"]), "");
    }
}
