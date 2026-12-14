# Teltonika Orchestrator

[![Release](https://img.shields.io/github/v/release/ulxl/teltonika-orchestrator?color=blue&label=version)](https://github.com/ulxl/teltonika-orchestrator/releases/latest)
[![Platform](https://img.shields.io/badge/platform-Windows-blue.svg)](https://github.com/ulxl/teltonika-orchestrator)
[![License: MIT](https://img.shields.io/badge/License-MIT-green.svg)](LICENSE)
[![Built with Rust](https://img.shields.io/badge/built%20with-Rust-orange.svg)](https://www.rust-lang.org/)

High-Performance Native Desktop Automation & Fleet Management Engine for Teltonika Networks devices (RUT, TRB, and TAP series), built with **Rust**, **Tokio**, **Axum**, and **Wry (WebView2)**.

> **Personal Project Notice:** Developed as an independent personal automation project with AI-assisted coding. It is not an official Teltonika product and is provided as-is under the MIT License.

---

## Preview

![Teltonika Orchestrator v1.3.1](docs/screenshot.png)

---

## Architecture Overview

Teltonika Orchestrator combines the raw performance, concurrency, and memory safety of native Rust with a modern, responsive web-based UI embedded via WebView2:

- **Asynchronous Concurrency Engine**: Powered by `tokio` multi-threading to orchestrate batch actions across dozens of devices simultaneously with customizable worker concurrency (1–50 threads).
- **Embedded Web Server**: Local `axum` micro-server hosting the single-page application interface, REST API endpoints, and real-time Server-Sent Events (SSE) telemetry.
- **Dual Communication Protocol**: Seamlessly supports both RutOS UBUS JSON-RPC commands and the modern RutOS REST API, automatically detecting endpoint capabilities.
- **Native File Reports**: Generates professional Excel spreadsheets directly with `rust_xlsxwriter`.
- **Zero-Dependency Portable Binary**: Compiles to a single standalone `teltonika-orchestrator.exe` executable with embedded assets and in-place GitHub Releases auto-updating.

---

## Key Features

### 1. General Fleet Automation
- **Data Extraction**: Pulls hardware identifiers, firmware versions, serial numbers, MAC addresses, and cellular parameters (IMEI, ICCID, IMSI, Operator, RSSI, RSRP, RSRQ, SINR).
- **Password Standardization**: Validates and updates device administrative passwords across fleets with safe shell escaping and configured SSH port fallbacks. Supports multiple comma-separated standard passwords with dot-masking and visibility eye toggles.
- **Backup & Restore**: Automatically downloads validated gzip configuration archives (`.tar.gz`) or batch-deploys backup configuration packages.
- **Firmware Upgrades**: Transfers firmware files over SSH and executes upgrade sequences with automated reboot tracking and structured Excel reporting.
- **Single-Click Reboot**: Instantly dispatches reboot signals to individual devices with confirmation safeguard and strict AP port protection.

### 2. Access Point (AP) Operations
- **Strict Port Isolation**: AP operations and port `6443` targets stay strictly on `6443` without falling back to router port `8443`.
- **Dual-Protocol Wi-Fi Audit**: Pulls SSIDs, firmware/serial/MAC info, and pre-shared keys over both RutOS REST API and UBUS JSON-RPC.
- **MAC Whitelist Extraction**: Displays active whitelist filtering rules per radio with deduplication.
- **Safe Non-Destructive MAC Insertion**: Safely appends new MAC addresses to access point whitelists without overwriting existing permitted clients.

### 3. Multi-Port Bundle Diagnostics & RMS Export
- **Batch Port Scanning**: Validates device responsiveness across multiple port mappings (`6443`, `8443`, `9443`).
- **RMS Reconnection Trigger**: Forces device re-registration with the Remote Management System (RMS).
- **RMS Bulk Import CSV Export**: Exports results directly in Teltonika RMS CSV format (`mac,serial,name,password_confirmation`) with colon-formatted MAC addresses (`AA:BB:CC:DD:EE:FF`) and port-based naming (`xxx-Modem`, `xxx-Backup`, `xxx-AP`).

### 4. User Experience & Desktop Features
- **In-App Auto-Updates**: One-click update check and in-place executable replacement directly from GitHub Releases with auto-dismissing status banners.
- **Credential & Template Manager**: Store and edit password templates with masked credentials, visibility toggles, delete confirmation prompts, and unified button layouts.
- **Clean Workspace Architecture**: Default setup wizard storing configuration, results, logs, and backups inside `Documents/teltonika-orchestrator`.
- **Streamlined Dialog Modals**: Uniform dialog footers with consolidated actions and no redundant close buttons.
- **Dark & Light Mode**: Automatic system preference detection with manual toggle.
- **Real-Time Terminal Console**: Live JSON-backed SSE streaming event logs with automatic password masking, tag filtering (All, Info, Success, Error), and full-text search.
- **Interactive Data Table**: Drag-to-resize columns, status pill badges, and one-click clipboard copying.

---

## What's New in v1.3.1

- **Strict AP Port `6443`**: Prevented AP checks and port `6443` reboot requests from falling back to `443` / `8443` / `80` when an AP is slow or unreachable.
- **REST API Support for AP Extraction**: Fixed `extract_data_ap` so SSIDs and keys are properly fetched on REST-authenticated APs (not just UBUS).
- **Accurate Failure Reporting**: Eliminated false-positive `Success` statuses in `check_wifi`, `add_mac`, `clear_arp`, and `reboot`.
- **Backup Integrity Validation**: Enforced gzip magic-byte validation (`0x1f 0x8b`) across all backup download paths so error pages are never saved as `.tar.gz`.
- **JSON SSE Result Transport**: Replaced `|`-delimited `RESULT:` events with JSON serialization so special characters in SSIDs/passwords never corrupt table columns.
- **Teltonika RMS Bulk Import CSV**: Updated **Export for RMS** to match `mac,serial,name,password_confirmation` with `AA:BB:CC:DD:EE:FF` MAC formatting and `xxx-Modem` / `xxx-Backup` / `xxx-AP` naming.
- **SSH Port & Quoting Fixes**: Respected configured SSH port in `standardize` / `backup_config` / `restore_config` fallbacks, added POSIX single-quote escaping for passwords, fixed `update_firmware` Excel headers, and masked passwords in console logs.

---

## Quick Start

### Option A: Download Pre-Built Executable (Recommended)
1. Head to the [Latest Releases](https://github.com/ulxl/teltonika-orchestrator/releases/latest) page.
2. Download `teltonika-orchestrator.exe`.
3. Run `teltonika-orchestrator.exe` (requires Microsoft Edge WebView2 runtime, pre-installed on Windows 10/11).

### Option B: Build from Source
Ensure you have the Rust toolchain installed:

```powershell
git clone https://github.com/ulxl/teltonika-orchestrator.git
cd teltonika-orchestrator
cargo build --release
```

The optimized executable will be located at:
```
target/release/teltonika-orchestrator.exe
```

---

## In-App Auto-Updates

The application includes an in-place updater powered by GitHub Releases:
1. Open **Settings** (gear icon in the top header).
2. Click **Check for Updates**.
3. If a newer release is published on GitHub, release notes and an **Update Now** button will appear.
4. Clicking update downloads the new binary, swaps executables atomically, and relaunches the updated application automatically.

---

## Configuration & Credentials

All configuration and custom templates are stored locally in the workspace directory (by default `%USERPROFILE%/Documents/teltonika-orchestrator/config/templates.json`):
- **Default Authentication Candidates**: `qwerty123`, `qwerty123!`.
- **Default Ports**: `443` (Router & AP HTTPS), `22` (SSH / SCP). Fully customizable in the Settings modal.
- Passwords and device IP inputs are stored locally on your machine and never transmitted to external services.

---

## Project Structure

```
├── .github/workflows/
│   └── release.yml        # Automated Windows build & GitHub Release pipeline
├── config/
│   └── templates.json     # Default password templates and app preferences
├── src/
│   ├── config.rs          # Workspace and configuration lifecycle management
│   ├── excel.rs           # Multi-sheet Excel report generator
│   ├── lib.rs             # Module definitions
│   ├── main.rs            # Application entrypoint & Wry WebView2 window
│   ├── server.rs          # Axum HTTP routes, SSE streaming & API handlers
│   ├── teltonika.rs       # Teltonika RutOS UBUS/REST automation engine
│   └── updater.rs         # GitHub Releases version checking & in-place update engine
├── ui/
│   ├── app.js             # Frontend reactive logic & streaming handlers
│   └── index.html         # Single-page interface & design system
├── Cargo.toml             # Rust package manifest & dependencies
└── LICENSE                # MIT License
```

---

## Author & License

- **Developer**: [Hilmy](https://github.com/ulxl)
- **License**: Released under the [MIT License](LICENSE).
