# Changelog

## v1.11.1

- **Easier password setup**: a new workspace opens a form that is ready for your device passwords, every field says what it is for, and missing entries are explained. "Manage" is now called "Edit".
- **Selected template is remembered**: a template that was just added stays selected after a restart. Adding one under an existing name no longer replaces its passwords.
- **Example port reminder**: the bundle actions tell you while the ports are still the examples, with a button to change them.
- **Buttons in the table**: Copy MAC and Copy SSID are no longer cut off, and the lines between rows are straight.
- **One eye icon**: password fields no longer show a second one.

## v1.11.0

- **Calmer look**: labels and headings are no longer all bold capitals, text sizes and corners follow one scale, and the bright whites are softer in both themes.
- **More room for results**: the four summary boxes are now one compact row. Click Success or Failed to filter as before.
- **Labels for schedules**: every field of the schedule form now says what it is for.
- **Simpler wording**: Execute Sequence is now Run, and Execution Status is now Results.
- **Small fixes**: the marker for resizing table columns is visible again, and row numbers are no longer cut off with the large font size.

## v1.10.2

- **Update notice**: when a new version is available, a button appears at the top after the app starts. It opens the release notes, and nothing is installed before you click the update button.
- **Example bundle ports**: new workspaces start with the example ports 1001, 1002 and 1003. Enter the forwarded ports of your own devices in Settings. Ports that are already saved stay as they are.

## v1.10.1

- **Easier to close**: Settings, Password Templates, Schedules, History and the reboot question now also close with Esc or a click outside the box. The Close button stays. If a template or schedule is not saved yet, the app asks first.
- **Bundle check first**: Check Info (Bundle) is now the preselected action in the General tab.

## v1.10.0

- **Firmware updates without SSH**: firmware is now uploaded, checked and installed through the web interface of the device. The app no longer uses SSH at all, so only the HTTPS port is needed.
- **Safer updates**: the device must approve the file and confirm that it can keep its settings. Otherwise nothing is installed. Files for another device family are refused before the upload.
- **No needless uploads**: devices that already run the version of the file are skipped, so "Retry Failed" never installs it twice. This needs the original file name.
- **New certificate after an update**: some devices create a new certificate when they are updated. The app trusts it only if the device went offline for its own update and returns with the same serial number.
- **Clearer next step**: when a device shows an unexpected certificate, the message names the button to click.

Firmware updates need a device with REST API. Very old firmware has to be updated once by hand.

## v1.9.2

- **No SSH for everyday actions**: password changes, backups and restores use only the web interface of the device, so its SSH port no longer matters for them. Only firmware updates still use SSH.
- **No unencrypted fallback**: checks and data reads no longer try port 80 when the HTTPS ports are closed. If you enter port 80 yourself, the app asks first.
- **Password check**: before a password change, the app warns when the new password misses a rule that many devices enforce.
- **Clear refusals**: when a device refuses a new password, the app shows the reason and its rule.

Restoring a device needs a firmware with REST API. Older devices without it can still be backed up and get a new password.

## v1.9.1

- **Improved Indonesian**: clearer wording in every menu, message and log. It is correct without being stiff, and technical terms that are better known in English stay in English.

## v1.9.0

- **History**: open past results from the new History button, including Excel files of older versions, without leaving the app.
- **Confirmation where it matters**: firmware updates, restores and password changes show the devices and file first. Checks and backups still start at once.
- **Encrypted passwords**: saved passwords are encrypted for your Windows account. Existing ones are converted at the first start, and templates are edited as before.
- **Reliable status**: if the live log is interrupted or the page is reloaded, the app reconnects and shows the real progress and results.
- **Automatic clean-up**: choose how many Excel results to keep in Settings. The default keeps all of them, and device backups are never deleted.

Encrypted passwords cannot be read by older versions, by another Windows account or on another computer. Enter them again there.

## v1.8.0

- **Bahasa Indonesia**: the whole app is now available in everyday Indonesian, including messages, logs and failure reasons. English stays the default.
- **Switch any time**: choose the language under Settings > Language. Finished results change too, and the choice is kept after a restart.
- **Same files**: Excel reports and the RMS export stay in English, so existing files and imports keep working.

## v1.7.0

- **Schedules**: run backups and checks at fixed days and times from the new Schedules button. Each schedule keeps its own device list, last result and Excel report.
- **Safe by design**: only actions that do not change devices can be scheduled. A schedule uses the current passwords of its template and waits while another operation is running.
- **Missed times**: a time missed while the app was closed or the computer was asleep runs once when the app is open again. This can be turned off for each schedule.

Schedules run only while the app is open and the computer is awake. They are stored in `config/schedules.json`.

## v1.6.0

- **Device identity check**: the app remembers the HTTPS certificate and SSH key of each device after the first login. If they change, no password is sent and you decide with "Trust New Identity".
- **Signed updates**: from this version on, the app installs an update only if it carries a valid signature for exactly that version.
- **No built-in password**: new installations start without default passwords. Existing settings are kept. Standardizing to the old public default asks for confirmation.
- **Clearer failures**: network problems, wrong passwords and unsupported logins are reported separately, and a device that does not answer no longer uses up every password.
- **Checked device list**: invalid addresses stop the start and are named, and repeated devices run once.
- **Custom bundle ports**: set the ports and names of the bundle actions in Settings, for example 1002=Modem.
- **Works offline**: fonts are part of the app, so nothing is loaded from the internet to show the window.
- **Updated SSH and Excel libraries**: replaces versions with known vulnerabilities.

The first login after this update stores the current identity of each device, so run it from a network you trust.

## v1.5.0

- **Correct RMS export**: the CSV uses the serial number and MAC read from each device and the password that actually worked. Whitelisted client MACs are never exported as devices.
- **Protected settings**: settings are written safely with an automatic backup. A damaged file is kept and the backup is restored, and setup uses existing settings in the chosen folder instead of replacing them.
- **Reliable cancel**: a new operation cannot start until the cancelled one has really stopped. Reads stop at once, and a device that is being changed finishes first.
- **Close confirmation**: closing the window during an operation or update asks first.
- **Fresh files only**: each operation uses its own firmware or backup file, which is deleted afterwards. A failed upload stops the operation.

## v1.4.3

- **Visible, cancellable updates**: the download now shows its progress bar and can be cancelled. Slow connections no longer hit a five-minute limit.
- **Safer updates**: an update cannot start while an operation is running, and incomplete downloads are never installed.

## v1.4.2

- **Clear update errors**: a failed update check now explains the cause, such as GitHub's hourly limit (with the time to try again) or a missing connection, instead of "HTTP 500".

## v1.4.1

- **Readable update notes**: the update panel shows release notes with headings, lists and bold text instead of raw Markdown.

## v1.4.0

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

## v1.3.1

- **Strict AP Port Targeting**: Prevented AP checks and AP reboot requests from falling back to router/default HTTP(S) ports when an AP is slow or unreachable.
- **REST API Support for AP Extraction**: Fixed `extract_data_ap` so SSIDs and keys are properly fetched on REST-authenticated APs (not just UBUS).
- **Accurate Failure Reporting**: Eliminated false-positive `Success` statuses in `check_wifi`, `add_mac`, `clear_arp`, and `reboot`.
- **Backup Integrity Validation**: Enforced gzip magic-byte validation (`0x1f 0x8b`) across all backup download paths so error pages are never saved as `.tar.gz`.
- **JSON SSE Result Transport**: Replaced `|`-delimited `RESULT:` events with JSON serialization so special characters in SSIDs/passwords never corrupt table columns.
- **Teltonika RMS Bulk Import CSV**: Updated **Export for RMS** to match `mac,serial,name,password_confirmation` with `AA:BB:CC:DD:EE:FF` MAC formatting and role-based naming.
- **SSH Port & Quoting Fixes**: Respected configured SSH port in `standardize` / `backup_config` / `restore_config` fallbacks, added POSIX single-quote escaping for passwords, fixed `update_firmware` Excel headers, and masked passwords in console logs.
