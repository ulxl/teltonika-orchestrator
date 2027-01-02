New in v1.9.2

- No SSH for everyday actions: password changes, backups and restores use only the web interface of the device, so its SSH port no longer matters for them. Only firmware updates still use SSH.
- No unencrypted fallback: checks and data reads no longer try port 80 when the HTTPS ports are closed. If you enter port 80 yourself, the app asks first.
- Password check: before a password change, the app warns when the new password misses a rule that many devices enforce.
- Clear refusals: when a device refuses a new password, the app shows the reason and its rule.

Restoring a device needs a firmware with REST API. Older devices without it can still be backed up and get a new password.
