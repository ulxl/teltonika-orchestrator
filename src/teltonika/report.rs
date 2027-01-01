//! Builds the Excel report.
use super::*;

/// Writes one row per requested device to a new Excel file and returns its name.
pub(super) fn save_report(params: &JobParams, records: &HashMap<String, DeviceResult>, cancelled: bool) -> Result<String, Box<dyn std::error::Error + Send + Sync>> {
    let records: HashMap<&String, &DeviceRecord> = records.iter().map(|(target, result)| (target, &result.record)).collect();
    let mut excel_rows = Vec::new();

    let is_ssid_extract = params.mode == "check_wifi";
    let is_ap_extract = params.mode == "extract_data_ap";

    let (headers, ssid_max_pairs) = if is_ssid_extract {
        let mut max_pairs = 2;
        for original_ip in &params.all_input_ips {
            if let Some(record) = records.get(original_ip)
                && record.status == "Success" && record.details.len() > 1 {
                    let pairs = (record.details.len() - 1) / 2;
                    if pairs > max_pairs {
                        max_pairs = pairs;
                    }
                }
        }
        let mut h = vec![
            "IP".to_string(),
            "Status".to_string(),
            "Mac Address (perline)".to_string(),
            "SSID1".to_string(),
            "PASS1".to_string(),
            "SSID2".to_string(),
            "PASS2".to_string(),
        ];
        for i in 3..=max_pairs {
            h.push(format!("SSID{}", i));
            h.push(format!("PASS{}", i));
        }
        (h, max_pairs)
    } else if is_ap_extract {
        let mut max_pairs = 2;
        for original_ip in &params.all_input_ips {
            if let Some(record) = records.get(original_ip)
                && record.status == "Success" && record.details.len() > 3 {
                    let pairs = (record.details.len() - 3) / 2;
                    if pairs > max_pairs {
                        max_pairs = pairs;
                    }
                }
        }
        let mut h = vec![
            "IP".to_string(),
            "Status".to_string(),
            "Firmware".to_string(),
            "Serial Number".to_string(),
            "MAC Address".to_string(),
            "SSID1".to_string(),
            "PASS1".to_string(),
            "SSID2".to_string(),
            "PASS2".to_string(),
        ];
        for i in 3..=max_pairs {
            h.push(format!("SSID{}", i));
            h.push(format!("PASS{}", i));
        }
        (h, max_pairs)
    } else {
        let h = match params.mode.as_str() {
            "extract_data" => vec![
                "IP Address".to_string(), "Status".to_string(), "Firmware".to_string(),
                "Serial Number".to_string(), "MAC Address".to_string(), "IMEI".to_string(),
                "ICCID".to_string(), "IMSI".to_string(), "Operator".to_string(),
                "RSSI".to_string(), "RSRP".to_string(), "RSRQ".to_string(), "SINR".to_string(),
            ],
            "fetch_mac" => vec![
                "IP".to_string(), "Status".to_string(), "Mac Address (perline)".to_string(),
            ],
            "add_mac" => vec![
                "IP".to_string(), "Status".to_string(), "Mac Address (perline)".to_string(), "Details".to_string(),
            ],
            "bundle_check" => vec![
                "IP:Port".to_string(), "Status".to_string(), "Serial Number".to_string(),
                "MAC Address".to_string(), "Password".to_string(),
            ],
            "reconnect_rms_bundle" => vec![
                "IP:Port".to_string(), "Status".to_string(), "RMS State".to_string(),
            ],
            "standardize" => vec![
                "IP Address".to_string(), "Status".to_string(), "Old Password".to_string(),
                "New Password".to_string(), "Details".to_string(),
            ],
            "backup_config" => vec![
                "IP Address".to_string(), "Status".to_string(), "Backup File".to_string(), "Relative Path".to_string(), "Size".to_string(),
            ],
            "restore_config" => vec![
                "IP Address".to_string(), "Status".to_string(), "Details".to_string(),
            ],
            "update_firmware" => vec![
                "IP Address".to_string(), "Status".to_string(), "Password".to_string(), "Details".to_string(),
            ],
            "verify" => vec![
                "IP Address".to_string(), "Status".to_string(), "Password".to_string(),
            ],
            _ => vec!["IP Address".to_string(), "Status".to_string(), "Details".to_string()],
        };
        (h, 0)
    };

    for original_ip in &params.all_input_ips {
        if let Some(record) = records.get(original_ip) {
            let mut row = vec![record.ip.clone(), record.status.clone()];
            if is_ssid_extract {
                if record.status == "Success" {
                    let mac_val = record.details.first().cloned().unwrap_or_else(|| "-".to_string());
                    row.push(mac_val);
                    for pair_idx in 0..ssid_max_pairs {
                        let ssid = record.details.get(1 + pair_idx * 2).cloned().unwrap_or_else(|| "-".to_string());
                        let pass = record.details.get(2 + pair_idx * 2).cloned().unwrap_or_else(|| "-".to_string());
                        row.push(ssid);
                        row.push(pass);
                    }
                } else {
                    let err = record.details.first().cloned().unwrap_or_else(|| "-".to_string());
                    row.push(err);
                    for _ in 0..(ssid_max_pairs * 2) {
                        row.push("-".to_string());
                    }
                }
            } else if is_ap_extract {
                if record.status == "Success" && record.details.len() >= 3 {
                    row.push(record.details[0].clone());
                    row.push(record.details[1].clone());
                    row.push(record.details[2].clone());
                    for pair_idx in 0..ssid_max_pairs {
                        let ssid = record.details.get(3 + pair_idx * 2).cloned().unwrap_or_else(|| "-".to_string());
                        let pass = record.details.get(4 + pair_idx * 2).cloned().unwrap_or_else(|| "-".to_string());
                        row.push(ssid);
                        row.push(pass);
                    }
                } else {
                    let err = record.details.first().cloned().unwrap_or_else(|| "-".to_string());
                    row.push(err);
                    while row.len() < headers.len() {
                        row.push("-".to_string());
                    }
                }
            } else {
                row.extend(record.details.clone());
                while row.len() < headers.len() {
                    row.push("-".to_string());
                }
            }
            excel_rows.push(row);
        } else {
            let status_str = if cancelled { "Cancelled" } else { "Pending" };
            let mut pending_row = vec![original_ip.clone(), status_str.to_string()];
            while pending_row.len() < headers.len() {
                pending_row.push("-".to_string());
            }
            excel_rows.push(pending_row);
        }
    }

    let export_data = crate::excel::ExcelExportData {
        action: params.mode.clone(),
        headers,
        rows: excel_rows,
    };

    let dir = crate::config::results_dir();
    let file = crate::excel::save_excel(&export_data, &dir.to_string_lossy())?;
    crate::history::prune(&dir, crate::config::keep_results(), &file);
    Ok(file)
}
