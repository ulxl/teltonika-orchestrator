# Teltonika Orchestrator

[![Release](https://img.shields.io/github/v/release/ulxl/teltonika-orchestrator?color=blue&label=version)](https://github.com/ulxl/teltonika-orchestrator/releases/latest)
[![Platform](https://img.shields.io/badge/platform-Windows-blue.svg)](https://github.com/ulxl/teltonika-orchestrator)
[![License: MIT](https://img.shields.io/badge/License-MIT-green.svg)](LICENSE)
[![Built with Rust](https://img.shields.io/badge/built%20with-Rust-orange.svg)](https://www.rust-lang.org/)

High-Performance Native Desktop Automation & Fleet Management Engine for Teltonika Networks devices (RUT, TRB, and TAP series), built with **Rust**, **Tokio**, **Axum**, and **Wry (WebView2)**.

> **Personal Project Notice:** Developed as an independent personal automation project with AI-assisted coding. It is not an official Teltonika product and is provided as-is under the MIT License.

---

## Preview

![Teltonika Orchestrator](docs/screenshot.png)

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
- **Password Standardization**: Validates and updates device administrative passwords across fleets with safe shell escaping, and confirms each change by logging in with the new password. Supports multiple comma-separated standard passwords with dot-masking and visibility eye toggles.
- **Backup & Restore**: Automatically downloads validated gzip configuration archives (`.tar.gz`) or batch-deploys backup configuration packages.
- **Firmware Upgrades**: Transfers firmware files over SSH and verifies the image before flashing, and confirms the reboot and new version, with structured Excel reporting.
- **Single-Click Reboot**: Instantly dispatches reboot signals to individual devices with confirmation safeguard and strict AP port protection.

### 2. Access Point (AP) Operations
- **Strict Port Isolation**: AP operations stay strictly on the configured AP port without falling back to router ports.
- **Dual-Protocol Wi-Fi Audit**: Pulls SSIDs, firmware/serial/MAC info, and pre-shared keys over both RutOS REST API and UBUS JSON-RPC.
- **MAC Whitelist Extraction**: Displays active whitelist filtering rules per radio with deduplication.
- **Safe Non-Destructive MAC Insertion**: Appends new MAC addresses only to whitelists that are already active. SSIDs with a block list are skipped, and SSIDs with the filter off are changed only when you opt in.

### 3. Multi-Port Bundle Diagnostics & RMS Export
- **Batch Port Scanning**: Validates device responsiveness across multiple mapped ports in a single run.
- **RMS Reconnection Trigger**: Forces device re-registration with the Remote Management System (RMS).
- **RMS Bulk Import CSV Export**: Exports results directly in Teltonika RMS CSV format (`mac,serial,name,password_confirmation`) with colon-formatted MAC addresses (`AA:BB:CC:DD:EE:FF`) and role-based device naming.

### 4. User Experience & Desktop Features
- **In-App Auto-Updates**: One-click update check and in-place executable replacement directly from GitHub Releases with auto-dismissing status banners.
- **Credential & Template Manager**: Store and edit password templates with masked credentials, visibility toggles, delete confirmation prompts, and unified button layouts.
- **Clean Workspace Architecture**: Default setup wizard storing configuration, results, logs, and backups inside `Documents/teltonika-orchestrator`.
- **Streamlined Dialog Modals**: Uniform dialog footers with consolidated actions and no redundant close buttons.
- **English & Indonesian**: Choose the display language in Settings.
- **Dark & Light Mode**: Automatic system preference detection with manual toggle.
- **Real-Time Terminal Console**: Live JSON-backed SSE streaming event logs with automatic password masking, tag filtering (All, Info, Success, Error), and full-text search.
- **Interactive Data Table**: Drag-to-resize columns, status pill badges, and one-click clipboard copying.

---

## What's New in v1.8.0

- **Bahasa Indonesia**: the whole app is now available in everyday Indonesian, including messages, logs and failure reasons. English stays the default.
- **Switch any time**: choose the language under Settings > Language. Finished results change too, and the choice is kept after a restart.
- **Same files**: Excel reports and the RMS export stay in English, so existing files and imports keep working.

---

## What's New in v1.7.0

- **Schedules**: run backups and checks at fixed days and times from the new Schedules button. Each schedule keeps its own device list, last result and Excel report.
- **Safe by design**: only actions that do not change devices can be scheduled. A schedule uses the current passwords of its template and waits while another operation is running.
- **Missed times**: a time missed while the app was closed or the computer was asleep runs once when the app is open again. This can be turned off for each schedule.

Schedules run only while the app is open and the computer is awake. They are stored in `config/schedules.json`.

---

## What's New in v1.6.0

- **Device identity check**: the app remembers the HTTPS certificate and SSH key of each device after the first login. If they change, no password is sent and you decide with "Trust New Identity".
- **Signed updates**: from this version on, the app installs an update only if it carries a valid signature for exactly that version.
- **No built-in password**: new installations start without default passwords. Existing settings are kept. Standardizing to the old public default asks for confirmation.
- **Clearer failures**: network problems, wrong passwords and unsupported logins are reported separately, and a device that does not answer no longer uses up every password.
- **Checked device list**: invalid addresses stop the start and are named, and repeated devices run once.
- **Custom bundle ports**: set the ports and names of the bundle actions in Settings, for example 8443=Modem.
- **Works offline**: fonts are part of the app, so nothing is loaded from the internet to show the window.
- **Updated SSH and Excel libraries**: replaces versions with known vulnerabilities.

The first login after this update stores the current identity of each device, so run it from a network you trust.

---

## What's New in v1.5.0

- **Correct RMS export**: the CSV uses the serial number and MAC read from each device and the password that actually worked. Whitelisted client MACs are never exported as devices.
- **Protected settings**: settings are written safely with an automatic backup. A damaged file is kept and the backup is restored, and setup uses existing settings in the chosen folder instead of replacing them.
- **Reliable cancel**: a new operation cannot start until the cancelled one has really stopped. Reads stop at once, and a device that is being changed finishes first.
- **Close confirmation**: closing the window during an operation or update asks first.
- **Fresh files only**: each operation uses its own firmware or backup file, which is deleted afterwards. A failed upload stops the operation.

---

## What's New in v1.4.3

- **Visible, cancellable updates**: the download now shows its progress bar and can be cancelled. Slow connections no longer hit a five-minute limit.
- **Safer updates**: an update cannot start while an operation is running, and incomplete downloads are never installed.

---

## What's New in v1.4.2

- **Clear update errors**: a failed update check now explains the cause, such as GitHub's hourly limit (with the time to try again) or a missing connection, instead of "HTTP 500".

---

## What's New in v1.4.1

- **Readable update notes**: the update panel shows release notes with headings, lists and bold text instead of raw Markdown.

---

## What's New in v1.4.0

This release makes batch actions safer and their results trustworthy.

### Changed behavior
- **No port guessing**: actions that change a device never fall back to another port. A closed or invalid port now fails. Only Verify and Extract Device Data may read from another port, and only for addresses without a port.
- **Safer Add MAC**: only whitelists that are already active are extended. Block lists are skipped. Turning on a filter that is off needs an explicit opt-in.

### Reliability
- **Password changes** count as successful only after a login with the new password.
- **Firmware upgrades** check the SHA-256 checksum, let the device validate the image, and confirm the reboot and firmware version.
- **Restore, reboot, ARP and RMS actions** report the errors returned by the device.
- **SSH fallback** for passwords, backup and restore is used only when the serial number or MAC matches the same device.
- Devices that fail immediately are no longer missing from the results table.

### Security
- The local API requires a random token for each session and rejects requests from other sites.
- Device data is always shown as plain text, protected by a Content Security Policy.

The new checks were tested against a simulated device. Try firmware upgrade and restore on one device before running them on a fleet.

---

## What's New in v1.3.1

- **Strict AP Port Targeting**: Prevented AP checks and AP reboot requests from falling back to router/default HTTP(S) ports when an AP is slow or unreachable.
- **REST API Support for AP Extraction**: Fixed `extract_data_ap` so SSIDs and keys are properly fetched on REST-authenticated APs (not just UBUS).
- **Accurate Failure Reporting**: Eliminated false-positive `Success` statuses in `check_wifi`, `add_mac`, `clear_arp`, and `reboot`.
- **Backup Integrity Validation**: Enforced gzip magic-byte validation (`0x1f 0x8b`) across all backup download paths so error pages are never saved as `.tar.gz`.
- **JSON SSE Result Transport**: Replaced `|`-delimited `RESULT:` events with JSON serialization so special characters in SSIDs/passwords never corrupt table columns.
- **Teltonika RMS Bulk Import CSV**: Updated **Export for RMS** to match `mac,serial,name,password_confirmation` with `AA:BB:CC:DD:EE:FF` MAC formatting and role-based naming.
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
4. Clicking update downloads the new binary, checks its signature, swaps executables atomically, and relaunches the updated application automatically.

---

## Configuration & Credentials

All configuration and custom templates are stored locally in the workspace directory (by default `%USERPROFILE%/Documents/teltonika-orchestrator/config/templates.json`):
- **Passwords**: none are built in. Add your own under **Password Template > Manage**.
- **Default Ports**: `443` (Router & AP HTTPS), `22` (SSH / SCP), and `6443=AP, 8443=Modem, 9443=Backup` for bundles. All can be changed in Settings.
- **Known devices**: certificate and SSH key fingerprints are stored in `config/known_devices.json`. A restore clears the entries of that device.
- Passwords and device IP inputs are stored locally on your machine and never transmitted to external services.

---

## Project Structure

```
├── .github/workflows/
│   ├── ci.yml             # Tests, lint and vulnerability check on every push
│   └── release.yml        # Tested, signed Windows build & GitHub Release
├── config/
│   └── templates.example.json  # Sample config (the real templates.json is never committed)
├── examples/
│   └── sign_release.rs    # Creates the release key and signs releases
├── src/
│   ├── config.rs          # Workspace and configuration lifecycle management
│   ├── excel.rs           # Excel file writer
│   ├── identity.rs        # Known certificates and SSH keys of devices
│   ├── job.rs             # Single-job control and temporary upload files
│   ├── lib.rs             # Module definitions
│   ├── main.rs            # Application entrypoint & Wry WebView2 window
│   ├── schedule.rs        # Scheduled operations
│   ├── server.rs          # Axum HTTP routes, SSE streaming & API handlers
│   ├── ssh.rs             # SSH commands and uploads with exit status checks
│   ├── targets.rs         # Address, port and duplicate checks of the device list
│   ├── teltonika/         # Automation engine, one file per part of a job
│   └── updater.rs         # Version check, signature check & in-place update
├── ui/
│   ├── fonts/             # Embedded fonts (SIL Open Font License)
│   ├── index.html         # Page structure
│   ├── styles.css         # Design system
│   └── *.js               # One script per area: jobs, results, settings, ...
├── Cargo.toml             # Rust package manifest & dependencies
└── LICENSE                # MIT License
```

---

## Author & License

- **Developer**: [Hilmy](https://github.com/ulxl)
- **License**: Released under the [MIT License](LICENSE). The embedded fonts Geist, Geist Mono, Inter and Plus Jakarta Sans use the SIL Open Font License, see `ui/fonts`.
