New in v1.5.0

- Correct RMS export: the CSV uses the serial number and MAC read from each device and the password that actually worked. Whitelisted client MACs are never exported as devices.
- Protected settings: settings are written safely with an automatic backup. A damaged file is kept and the backup is restored, and setup uses existing settings in the chosen folder instead of replacing them.
- Reliable cancel: a new operation cannot start until the cancelled one has really stopped. Reads stop at once, and a device that is being changed finishes first.
- Close confirmation: closing the window during an operation or update asks first.
- Fresh files only: each operation uses its own firmware or backup file, which is deleted afterwards. A failed upload stops the operation.

Try firmware upgrade and restore on one device before running them on a fleet.
