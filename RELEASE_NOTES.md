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
