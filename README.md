# Teltonika Orchestrator

[![Release](https://img.shields.io/github/v/release/ulxl/teltonika-orchestrator?color=blue&label=version)](https://github.com/ulxl/teltonika-orchestrator/releases/latest)
[![Platform](https://img.shields.io/badge/platform-Windows-blue.svg)](https://github.com/ulxl/teltonika-orchestrator)
[![License: MIT](https://img.shields.io/badge/License-MIT-green.svg)](LICENSE)
[![Built with Rust](https://img.shields.io/badge/built%20with-Rust-orange.svg)](https://www.rust-lang.org/)

A Windows desktop app that manages many Teltonika routers and access points (RUT, TRB and TAP series) at once. Enter a list of addresses, choose an action and run it on all of them.

**Bahasa Indonesia:** Aplikasi Windows untuk mengelola banyak router dan access point Teltonika sekaligus: cek password, backup, update firmware, dan ambil data dari satu tempat. Tampilannya dapat diganti ke bahasa Indonesia melalui **Settings > Language**.

![Teltonika Orchestrator with sample data](docs/screenshot.png)

> Personal project, developed with AI-assisted coding. Not an official Teltonika product.

## Download

1. Download `teltonika-orchestrator.exe` from the [latest release](https://github.com/ulxl/teltonika-orchestrator/releases/latest).
2. Run it. There is nothing to install. It needs Microsoft Edge WebView2, which Windows 11 and most Windows 10 computers already have.
3. Choose a workspace folder and add your device passwords under **Password Template > Manage**.

Windows may warn about an unknown publisher, because the app has no paid code signing certificate. Try actions that change devices on one device first.

Later versions are installed from **Settings > Check for Updates**.

## Features

- **Passwords**: check admin passwords, or set one standard password and confirm it with a new login.
- **Backup and restore**: save and restore device configurations (`.tar.gz`).
- **Firmware updates**: upload over SSH, verify the file before flashing and confirm the new version after the reboot.
- **Device data**: firmware, serial, MAC, IMEI, ICCID, IMSI, operator and signal values.
- **Access points**: read SSIDs, Wi-Fi keys and MAC whitelists, and add MAC addresses to active whitelists.
- **RMS**: reconnect devices and export a CSV for bulk import.
- **Bundles**: check several forwarded ports behind one address in a single run.
- **Schedules**: run backups and checks at fixed times while the app is open.
- **Reports and history**: every run is saved as an Excel file and can be opened again from **History**. A live log shows the progress.
- **English and Indonesian**, with a dark and a light theme.

## Security

- The app remembers the certificate and SSH key of each device. If they change, no password is sent until you trust the new identity.
- Updates are installed only with a valid signature for that exact version.
- Firmware updates, restores and password changes ask for confirmation first.
- No passwords are built in. Your passwords and device lists stay on your computer and are sent only to your devices.
- Saved passwords are encrypted for your Windows account. Excel results can contain passwords as readable text, so keep the workspace folder private.

## What's New in v1.9

- **No SSH for everyday actions** (v1.9.2): password changes, backups and restores use only the web interface. Only firmware updates still need the SSH port.
- **No unencrypted fallback** (v1.9.2): passwords are never sent over port 80 unless you choose that port and confirm it.
- **Password check** (v1.9.2): the app warns about passwords that devices are likely to refuse, and explains a refusal.
- **Improved Indonesian** (v1.9.1): clearer wording in every menu, message and log. It is correct without being stiff, and technical terms that are better known in English stay in English.
- **History**: open past results from the new History button, including Excel files of older versions, without leaving the app.
- **Confirmation where it matters**: firmware updates, restores and password changes show the devices and file first. Checks and backups still start at once.
- **Encrypted passwords**: saved passwords are encrypted for your Windows account. Existing ones are converted at the first start, and templates are edited as before.
- **Reliable status**: if the live log is interrupted or the page is reloaded, the app reconnects and shows the real progress and results.
- **Automatic clean-up**: choose how many Excel results to keep in Settings. The default keeps all of them, and device backups are never deleted.

See the [changelog](CHANGELOG.md) for all versions.

## For Developers

Built with Rust, Tokio, Axum and Wry (WebView2). A local web server shows the page inside the app window and streams live results to it. Devices are reached through the RutOS REST API, or UBUS JSON-RPC on older firmware. Firmware updates use SSH.

```powershell
git clone https://github.com/ulxl/teltonika-orchestrator.git
cd teltonika-orchestrator
cargo build --release
```

The app is written to `target/release/teltonika-orchestrator.exe`. Run the checks with `cargo test` and `node tests/translations.mjs`.

<details>
<summary>Settings files and project structure</summary>

### Settings files

The default workspace is `%USERPROFILE%/Documents/teltonika-orchestrator`.

- `config/templates.json`: settings and password templates, with encrypted passwords
- `config/known_devices.json`: remembered certificates and SSH keys
- `config/schedules.json`: schedules
- `results/`: Excel reports and backups

Default ports are 443 for routers and access points, 22 for SSH, and 6443, 8443 and 9443 for bundles. All can be changed in Settings.

### Project structure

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
│   ├── history.rs         # Lists, shows and cleans up past Excel results
│   ├── identity.rs        # Known certificates and SSH keys of devices
│   ├── job.rs             # Single-job control and temporary upload files
│   ├── lib.rs             # Module definitions
│   ├── main.rs            # Application entrypoint & Wry WebView2 window
│   ├── schedule.rs        # Scheduled operations
│   ├── secret.rs          # Encrypts saved passwords with Windows DPAPI
│   ├── server.rs          # Axum HTTP routes, SSE streaming & API handlers
│   ├── ssh.rs             # SSH commands and uploads with exit status checks
│   ├── targets.rs         # Address, port and duplicate checks of the device list
│   ├── teltonika/         # Automation engine, one file per part of a job
│   └── updater.rs         # Version check, signature check & in-place update
├── tests/
│   └── translations.mjs   # Checks that every text is translated
├── ui/
│   ├── fonts/             # Embedded fonts (SIL Open Font License)
│   ├── index.html         # Page structure
│   ├── styles.css         # Design system
│   └── *.js               # One script per area: jobs, results, settings, ...
├── Cargo.toml             # Rust package manifest & dependencies
├── CHANGELOG.md           # Version history
└── LICENSE                # MIT License
```

</details>

## License

Made by [Hilmy](https://github.com/ulxl) and released under the [MIT License](LICENSE). The embedded fonts use the SIL Open Font License, see `ui/fonts`.
