New in v1.10.0

- Firmware updates without SSH: firmware is now uploaded, checked and installed through the web interface of the device. The app no longer uses SSH at all, so only the HTTPS port is needed.
- Safer updates: the device must approve the file and confirm that it can keep its settings. Otherwise nothing is installed. Files for another device family are refused before the upload.
- No needless uploads: devices that already run the version of the file are skipped, so "Retry Failed" never installs it twice. This needs the original file name.
- New certificate after an update: some devices create a new certificate when they are updated. The app trusts it only if the device went offline for its own update and returns with the same serial number.
- Clearer next step: when a device shows an unexpected certificate, the message names the button to click.

Firmware updates need a device with REST API. Very old firmware has to be updated once by hand.
