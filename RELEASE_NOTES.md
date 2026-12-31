New in v1.6.0

- Device identity check: the app remembers the HTTPS certificate and SSH key of each device after the first login. If they change, no password is sent and you decide with "Trust New Identity".
- Signed updates: from this version on, the app installs an update only if it carries a valid signature for exactly that version.
- No built-in password: new installations start without default passwords. Existing settings are kept. Standardizing to the old public default asks for confirmation.
- Clearer failures: network problems, wrong passwords and unsupported logins are reported separately, and a device that does not answer no longer uses up every password.
- Checked device list: invalid addresses stop the start and are named, and repeated devices run once.
- Custom bundle ports: set the ports and names of the bundle actions in Settings, for example 8443=Modem.
- Works offline: fonts are part of the app, so nothing is loaded from the internet to show the window.
- Updated SSH and Excel libraries: replaces versions with known vulnerabilities.

The first login after this update stores the current identity of each device.
Try firmware upgrade and restore on one device before running them on a fleet.
