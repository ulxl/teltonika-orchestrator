//! The automation engine. Each file covers one part of a job.
use reqwest::Client;
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{broadcast, Mutex};
use base64::Engine;

use crate::identity::{self, Gate, LoginError};
use crate::targets::parse_target;

mod actions;
mod backup;
mod firmware;
mod login;
mod password;
mod reboot;
mod report;
mod sequence;
mod session;
mod task;
mod wifi;
mod wifi_actions;
#[cfg(test)]
mod device_tests;

use firmware::*;
use login::*;
use password::*;
use session::*;
use task::*;
use wifi::*;
use actions::Action;
use report::save_report;
pub use reboot::*;
pub use sequence::run_automation_sequence;

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct JobParams {
    pub mode: String,
    pub device_type: String,
    pub ips: Vec<String>,
    pub all_input_ips: Vec<String>,
    pub passwords: Vec<String>,
    pub standard_passwords: Vec<String>,
    pub mac_addresses: Vec<String>,
    /// Also turn the whitelist on for SSIDs whose MAC filter is off.
    pub enable_mac_filter: bool,
    pub username: String,
    pub port: String,
    pub workers: usize,
    pub firmware_path: Option<String>,
    /// The name of the firmware file as the user selected it.
    pub firmware_name: Option<String>,
    pub backup_file_path: Option<String>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct DeviceRecord {
    pub ip: String,
    pub status: String,
    pub details: Vec<String>,
}

/// What a login proved about a device. The RMS export uses only this.
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct DeviceInfo {
    pub serial: Option<String>,
    pub mac: Option<String>,
    pub password: String,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct DeviceResult {
    #[serde(flatten)]
    pub record: DeviceRecord,
    pub device: Option<DeviceInfo>,
}

pub async fn is_port_open(host: &str, port: u16, timeout_ms: u64) -> bool {
    let addr = format!("{}:{}", host, port);
    matches!(tokio::time::timeout(Duration::from_millis(timeout_ms), tokio::net::TcpStream::connect(&addr)).await, Ok(Ok(_)))
}

fn failed(ip: String, details: Vec<String>) -> DeviceRecord {
    DeviceRecord { ip, status: "Failed".to_string(), details }
}

fn succeeded(ip: String, details: Vec<String>) -> DeviceRecord {
    DeviceRecord { ip, status: "Success".to_string(), details }
}

#[cfg(test)]
mod tests {
    use super::backup::is_valid_gzip;
    use super::*;

    #[test]
    fn test_deduplicate_macs() {
        let raw = vec![
            "00:24:06:F4:0E:4B".to_string(),
            "48:79:4D:7B:7D:11".to_string(),
            "00:24:06:F4:0E:4B".to_string(),
            "48:79:4D:7B:7D:11".to_string(),
        ];
        let res = deduplicate_macs(&raw);
        assert_eq!(res, "00:24:06:F4:0E:4B\n48:79:4D:7B:7D:11");
    }

    #[test]
    fn test_deduplicate_macs_empty() {
        let raw: Vec<String> = Vec::new();
        let res = deduplicate_macs(&raw);
        assert_eq!(res, "None");
    }

    #[test]
    fn test_is_valid_gzip() {
        assert!(!is_valid_gzip(b"<html><body>Error 500</body></html>"));
        assert!(!is_valid_gzip(&[0x1f, 0x8b, 0x08]));
        let mut fake_gz = vec![0x1f, 0x8b, 0x08, 0x00];
        fake_gz.extend_from_slice(&[0u8; 20]);
        assert!(is_valid_gzip(&fake_gz));
    }

    #[test]
    fn test_shell_escape_single_quoted() {
        assert_eq!(shell_escape_single_quoted("simple123"), "'simple123'");
        assert_eq!(shell_escape_single_quoted("p@ss'word!"), "'p@ss'\\''word!'");
    }

    #[test]
    fn test_device_record_json_with_pipe() {
        let rec = DeviceRecord {
            ip: "10.0.0.1:1001".to_string(),
            status: "Success".to_string(),
            details: vec!["None".to_string(), "SSID|With|Pipe".to_string(), "Pass|123".to_string()],
        };
        let encoded = serde_json::to_string(&rec).unwrap();
        let parsed: Value = serde_json::from_str(&encoded).unwrap();
        assert_eq!(parsed["details"][1], "SSID|With|Pipe");
        assert_eq!(parsed["details"][2], "Pass|123");
    }
}
