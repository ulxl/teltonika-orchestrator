// Starts, follows and cancels operations.

/** What devices with current firmware ask of a password. */
function missingInPassword(password) {
    return [
        [password.length >= 8, 'at least 8 characters'],
        [/[A-Z]/.test(password), 'an uppercase letter'],
        [/[a-z]/.test(password), 'a lowercase letter'],
        [/[0-9]/.test(password), 'a number'],
        [/[^A-Za-z0-9]/.test(password), 'a symbol']
    ].filter(([present]) => !present).map(([, rule]) => rule);
}

/** Asks before actions that can lock out or interrupt devices. Every other action starts at once. */
function confirmRiskyAction(action, ips, file) {
    const count = ips.length;
    const password = document.getElementById('standardPasswordInput').value.split(',').map(p => p.trim()).filter(Boolean)[0] || '';
    const question = {
        update_firmware: `Update the firmware of ${count} device(s)?\n\nFile: ${file && file.name}\n\nThe devices keep their settings, restart and are offline for a few minutes.`,
        restore_config: `Restore this backup to ${count} device(s)?\n\nFile: ${file && file.name}\n\nTheir current configuration is replaced and they restart.`,
        standardize: `Change the admin password of ${count} device(s)?\n\nThe new password is the first one under Standard Admin Passwords.`
    }[action];
    if (!question) return true;
    const shown = ips.slice(0, 10).join('\n') + (count > 10 ? t(`\n...and ${count - 10} more`) : '');
    const warnings = [];
    if (action === 'standardize') {
        const missing = missingInPassword(password);
        if (missing.length > 0) warnings.push(t(`Warning: many devices will refuse this password. Missing: ${missing.join('; ')}.`));
        if (PUBLISHED_PASSWORDS.includes(password)) warnings.push(t('Warning: this password was the default of older app versions, so it is publicly known.'));
    }
    return confirm([t(question), ...warnings, shown].join('\n\n'));
}

/** Port 80 is the only one that is used without encryption. */
function confirmPlainHttp(targets, defaultPort) {
    const isPlain = targets.some(target => (target.split(':')[1] || String(defaultPort).trim()) === '80');
    return !isPlain || confirm(t('Port 80 is not encrypted, so others in the network can read your passwords. Use HTTPS (port 443) if possible. Continue anyway?'));
}

async function executeSequence(ipsToRun = null) {
    const isRetry = Boolean(ipsToRun);
    const list = isRetry ? { items: ipsToRun, invalid: [] } : readIpList();
    if (list.invalid.length > 0) {
        const shown = list.invalid.slice(0, 10).join('\n');
        const more = list.invalid.length > 10 ? t(`\n...and ${list.invalid.length - 10} more`) : '';
        alert(t(`These entries are not a valid address. Correct or remove them first:\n\n${shown}${more}`));
        return;
    }
    const ips = list.items;
    if (ips.length === 0) {
        alert(t('Please enter at least one IP address.'));
        return;
    }

    const action = document.getElementById('action').value;
    if (action === 'standardize') {
        const target = document.getElementById('standardPasswordInput').value.split(',').map(p => p.trim()).filter(Boolean)[0];
        if (!target) {
            alert(t('Please enter the new standard password first.'));
            return;
        }
    }
    if (action !== 'standardize' && !document.getElementById('passwords').value && currentStandardPasswords.length === 0) {
        alert(t('No password is set. Add your device passwords under Password Template.'));
        openTemplateModal();
        return;
    }
    const fileInput = document.getElementById('firmwareFileInput');
    if (action === 'update_firmware' && (!fileInput.files || !fileInput.files[0])) {
        alert(t('Please select a firmware (.bin) file first.'));
        return;
    }

    const backupInput = document.getElementById('backupFileInput');
    if (action === 'restore_config' && (!backupInput.files || !backupInput.files[0])) {
        alert(t('Please select a backup (.tar.gz) file first.'));
        return;
    }

    const file = (action === 'update_firmware' ? fileInput : backupInput).files[0];
    if (!confirmRiskyAction(action, ips, file)) return;
    if (!isBundleAction() && !confirmPlainHttp(ips, document.getElementById('port').value)) return;

    const enableMacFilter = action === 'add_mac' && document.getElementById('enableMacFilter').checked;
    if (enableMacFilter && !confirm(t(`Turn on the MAC whitelist on ${ips.length} device(s)? Every Wi-Fi client that is not listed will be disconnected.`))) {
        return;
    }

    const deviceType = document.getElementById('deviceType').value;
    const passwords = document.getElementById('passwords').value;
    const macs = document.getElementById('macInput').value;
    const username = document.getElementById('username').value;
    const port = document.getElementById('port').value;
    const workers = document.getElementById('workers').value;

    if (!isRetry) {
        pendingLogNodes = [];
        pendingResults = [];
        pendingProgress = null;
        if (rafId) {
            cancelAnimationFrame(rafId);
            rafId = null;
        }
        prepareTableRows(ips);
        document.getElementById('retryFailedBtn').style.display = 'none';
        document.getElementById('trustDevicesBtn').style.display = 'none';
        document.getElementById('openExcelBtn').style.display = 'none';
        document.getElementById('exportRmsBtn').style.display = 'none';
        document.getElementById('exportStatusText').innerText = '';
        document.getElementById('logsContainer').innerHTML = '';
        storedLogs = [];
        deviceInfo.clear();
        executionStartTime = Date.now();
    } else {
        execFailed = Math.max(0, execFailed - ips.length);
        ips.forEach(item => {
            const candidateRows = Array.from(document.querySelectorAll('#resultsBody tr[data-ip]')).filter(r => r.getAttribute('data-ip') === item);
            const tr = candidateRows.find(r => r.getAttribute('data-status') === 'Failed') || candidateRows[0];
            if (tr) {
                tr.setAttribute('data-status', 'Pending');
                setBadge(tr.children[2], 'badge-pending', 'Retrying');
            }
        });
        updateSummaryMetrics();
    }

    showExecutionUI();

    const formData = new FormData();
    formData.append('mode', action);
    formData.append('deviceType', deviceType);
    formData.append('ips', ips.join('\n'));
    formData.append('passwords', passwords);
    formData.append('mac_addresses', macs);
    formData.append('enable_mac_filter', enableMacFilter ? 'true' : 'false');
    formData.append('username', username);
    formData.append('port', port);
    formData.append('workers', workers);
    formData.append('is_retry', isRetry ? 'true' : 'false');

    if (action === 'standardize') {
        const stdInput = document.getElementById('standardPasswordInput');
        if (stdInput && stdInput.value.trim()) {
            formData.append('standard_password', stdInput.value.trim());
        }
    }

    if (action === 'update_firmware' && fileInput.files && fileInput.files[0]) {
        formData.append('firmware_file', fileInput.files[0]);
    }
    if (action === 'restore_config' && backupInput.files && backupInput.files[0]) {
        formData.append('backup_file', backupInput.files[0]);
    }

    try {
        // Listen first: fast failures are reported before the start request returns.
        await startLogStream();
        const res = await apiFetch('/api/start', { method: 'POST', body: formData });
        if (!res.ok) {
            if (eventSource) eventSource.close();
            const errMsg = await readError(res);
            alert(t(errMsg));
            resetExecutionUI();
            setEngineStatus('Engine Ready', '');
            return;
        }
        // The stream may have reported the end already.
        isFollowingRun = eventSource !== null;
        if (isFollowingRun && eventSource.readyState === EventSource.CONNECTING) setEngineStatus('Reconnecting...', 'running');
    } catch (e) {
        alert(t('Request failed: ' + (e.message || e)));
        resetExecutionUI();
        setEngineStatus('Engine Ready', '');
    }
}

function showExecutionUI() {
    hideCancellingState();
    setEngineStatus('Running...', 'running');
    document.getElementById('runBtn').style.display = 'none';
    document.getElementById('stopBtn').style.display = 'inline-flex';
    document.getElementById('progressBox').style.display = 'block';
    document.getElementById('progressBar').style.width = '0%';
    document.getElementById('progressBar').style.background = 'var(--progress-active)';
}

/** Fills in what the live log did not deliver, and ends the operation here if it has ended. */
async function catchUp() {
    if (!isFollowingRun) return;
    const source = eventSource;
    const res = await apiFetch('/api/status');
    if (!res.ok) throw new Error(await readError(res));
    const run = await res.json();
    if (source !== eventSource || !isFollowingRun) return;
    flushDomUpdates();
    const open = new Set([...document.querySelectorAll('#resultsBody tr[data-status="Pending"]')].map(tr => tr.getAttribute('data-ip')));
    run.results.filter(r => open.has(r.ip)).forEach(r => applyResultPayload(JSON.stringify(r)));
    updateSummaryMetrics();
    if (!run.active) return finishExecution(run.file || '');
    document.getElementById('progressBar').style.width = `${execTotal > 0 ? (execSuccess + execFailed) / execTotal * 100 : 0}%`;
    if (!isCancelling) setEngineStatus('Running...', 'running');
}

/** Shows an operation that was already running when the page was loaded. */
async function followRunningOperation() {
    try {
        const run = await readJson('/api/status');
        if (!run.active || eventSource) return;
        const category = { clear_arp: 'router', extract_data: 'router', check_wifi: 'ap', add_mac: 'ap', extract_data_ap: 'ap' }[run.mode];
        switchCategory(category || 'general');
        document.getElementById('action').value = run.mode;
        onActionChange();
        document.getElementById('port').value = run.port;
        prepareTableRows([], run.targets);
        showExecutionUI();
        await startLogStream();
        isFollowingRun = true;
        await catchUp();
    } catch (e) {
        appendConsoleLog('[ERROR] ' + e.message);
    }
}

function showCancellingState() {
    isCancelling = true;
    const overlay = document.getElementById('cancellingOverlay');
    if (overlay) overlay.style.display = 'flex';
    const stopBtn = document.getElementById('stopBtn');
    if (stopBtn) {
        stopBtn.disabled = true;
        stopBtn.innerHTML = '<span class="spinner-sm"></span> Trying to cancel...';
        translateMarkup(stopBtn);
    }
    setEngineStatus('Cancelling...', 'cancelling');
}

function hideCancellingState() {
    isCancelling = false;
    const overlay = document.getElementById('cancellingOverlay');
    if (overlay) overlay.style.display = 'none';
    const stopBtn = document.getElementById('stopBtn');
    if (stopBtn) {
        stopBtn.disabled = false;
        setText(stopBtn, 'Cancel Operation');
    }
}

async function cancelSequence() {
    if (isCancelling) return;
    showCancellingState();
    appendConsoleLog('[INFO] Cancellation requested. Aborting workers and finalizing...');
    try {
        await apiFetch('/api/stop', { method: 'POST' });
    } catch (_) {}
    // Reads stop at once. A device that is being changed finishes first, so show the log meanwhile.
    setTimeout(() => {
        if (!isCancelling) return;
        document.getElementById('cancellingOverlay').style.display = 'none';
        setEngineStatus('Finishing current device...', 'cancelling');
        appendConsoleLog('[INFO] Waiting for the current device to finish safely. No further devices will be started.');
    }, 3000);
}

function scheduleDomFlush() {
    if (!rafId) {
        rafId = requestAnimationFrame(flushDomUpdates);
    }
}

function flushDomUpdates() {
    rafId = null;

    if (pendingResults.length > 0) {
        const batch = pendingResults;
        pendingResults = [];
        let lastIp = '';
        for (let i = 0; i < batch.length; i++) {
            lastIp = applyResultPayload(batch[i]);
        }
        updateSummaryMetrics();
        if (autoScrollEnabled && lastIp) {
            const candidateRows = Array.from(document.querySelectorAll('#resultsBody tr[data-ip]')).filter(r => r.getAttribute('data-ip') === lastIp);
            const tr = candidateRows.find(r => r.getAttribute('data-status') !== 'Pending') || candidateRows[0];
            if (tr) tr.scrollIntoView({ block: 'nearest', behavior: 'auto' });
        }
    }

    if (pendingProgress !== null) {
        document.getElementById('progressBar').style.width = `${pendingProgress}%`;
        pendingProgress = null;
        updateSummaryMetrics();
    }

    if (pendingLogNodes.length > 0) {
        const container = document.getElementById('logsContainer');
        const frag = document.createDocumentFragment();
        for (let i = 0; i < pendingLogNodes.length; i++) {
            frag.appendChild(pendingLogNodes[i]);
        }
        pendingLogNodes = [];
        container.appendChild(frag);

        while (container.children.length > 1500) {
            container.removeChild(container.firstElementChild);
        }

        if (autoScrollEnabled) {
            container.scrollTop = container.scrollHeight;
        }
    }
}

function startLogStream() {
    if (eventSource) eventSource.close();
    eventSource = new EventSource('/api/stream?token=' + encodeURIComponent(SESSION_TOKEN));

    eventSource.onmessage = (event) => {
        const data = event.data;
        if (!data) return;

        if (data.startsWith('[UPDATE_PROGRESS]')) {
            const pct = data.replace('[UPDATE_PROGRESS]', '').trim();
            const bar = document.getElementById('updateProgressBar');
            const lbl = document.getElementById('updateProgressPercent');
            if (bar) bar.style.width = pct;
            if (lbl) lbl.innerText = pct;
            return;
        } else if (data.startsWith('[UPDATE_STATUS]')) {
            const msg = data.replace('[UPDATE_STATUS]', '').trim();
            document.getElementById('btnCancelUpdate').style.display = 'none';
            const lbl = document.getElementById('updateProgressLabel');
            if (lbl) setText(lbl, msg);
            return;
        } else if (data.startsWith('[UPDATE_SUCCESS]')) {
            const msg = data.replace('[UPDATE_SUCCESS]', '').trim();
            const lbl = document.getElementById('updateProgressLabel');
            if (lbl) setText(lbl, msg);
            const banner = document.getElementById('updateBannerText');
            if (banner) setText(banner, msg);
            return;
        } else if (data.startsWith('[UPDATE_ERROR]')) {
            const err = data.replace('[UPDATE_ERROR]', '').trim();
            setUpdateRunning(false);
            alert(t('Update error: ' + err));
            return;
        } else if (data.startsWith('[UPDATE_CANCELLED]')) {
            setUpdateRunning(false);
            return;
        }

        if (data.startsWith('PROGRESS:')) {
            const parts = data.substring(9).split('/');
            const cur = parseInt(parts[0]);
            const tot = parseInt(parts[1]);
            pendingProgress = tot > 0 ? (cur / tot) * 100 : 0;
            scheduleDomFlush();
        } else if (data.startsWith('SCP_PROG:')) {
            const raw = data.substring(9);
            const pipeIdx = raw.indexOf('|');
            if (pipeIdx !== -1) {
                const ip = raw.substring(0, pipeIdx);
                const msg = raw.substring(pipeIdx + 1);
                updateProgressLog(ip, msg);
            } else {
                appendConsoleLog(data);
            }
        } else if (data.startsWith('LIVE:')) {
            appendConsoleLog(`[INFO] ${data.substring(5)}`);
        } else if (data === 'RESYNC') {
            catchUp().catch(() => {});
        } else if (data.startsWith('CANCEL_REQUESTED')) {
            showCancellingState();
        } else if (data.startsWith('RESULT:')) {
            pendingResults.push(data.substring(7));
            scheduleDomFlush();
        } else if (data.startsWith('DONE:')) {
            flushDomUpdates();
            const filename = data.substring(5).trim();
            finishExecution(filename);
        } else {
            appendConsoleLog(data);
        }
    };

    const source = eventSource;
    return new Promise((resolve, reject) => {
        let wasOpen = false;
        source.onopen = () => {
            if (wasOpen) {
                appendConsoleLog('[INFO] The live log is connected again. Some lines may be missing, the results are complete.');
                catchUp().catch(() => {});
            }
            wasOpen = true;
            resolve();
        };
        source.onerror = () => {
            if (wasOpen && source.readyState === EventSource.CONNECTING) {
                // The browser connects again on its own. The operation itself keeps running.
                if (isFollowingRun) setEngineStatus('Reconnecting...', 'running');
                return;
            }
            source.close();
            setEngineStatus('Engine Ready', '');
            resetExecutionUI();
            reject(new Error('Cannot open the live log stream'));
        };
    });
}

function finishExecution(filename) {
    isFollowingRun = false;
    flushDomUpdates();
    if (eventSource) {
        eventSource.close();
        eventSource = null;
    }
    const wasCancelled = isCancelling;
    hideCancellingState();
    resetExecutionUI();

    if (wasCancelled) {
        document.querySelectorAll('#resultsBody tr[data-status="Pending"]').forEach(tr => {
            tr.setAttribute('data-status', 'Cancelled');
            setBadge(tr.children[2], 'badge-pending', 'Cancelled');
        });
        setEngineStatus('Cancelled', '');
    } else {
        setEngineStatus('Engine Ready', '');
    }

    updateSummaryMetrics();

    const progressBar = document.getElementById('progressBar');
    progressBar.style.width = '100%';

    const failedCount = execFailed;
    const successCount = execSuccess;

    if (wasCancelled) {
        progressBar.style.background = '#f59e0b';
    } else if (failedCount === 0) {
        progressBar.style.background = '#10b981';
    } else if (successCount > 0) {
        progressBar.style.background = '#f59e0b';
    } else {
        progressBar.style.background = '#ef4444';
    }

    if (filename) {
        latestExcelFilename = filename;
        document.getElementById('openExcelBtn').style.display = 'inline-flex';
        setText(document.getElementById('exportStatusText'), `Exported: ${filename}`);
    }

    if (deviceInfo.size > 0) {
        const rmsBtn = document.getElementById('exportRmsBtn');
        if (rmsBtn) rmsBtn.style.display = 'inline-flex';
    }

    if (failedCount > 0) {
        document.getElementById('retryFailedBtn').style.display = 'inline-flex';
    }
    showTrustButton();
}

function changedDevices() {
    return [...document.querySelectorAll('#resultsBody tr[data-identity-changed]')].map(tr => tr.getAttribute('data-ip'));
}

function showTrustButton() {
    const count = changedDevices().length;
    const btn = document.getElementById('trustDevicesBtn');
    setText(btn, `Trust New Identity (${count})`);
    btn.style.display = count > 0 ? 'inline-flex' : 'none';
}

async function trustChangedDevices() {
    const targets = changedDevices();
    const shown = targets.slice(0, 15).join('\n') + (targets.length > 15 ? t(`\n...and ${targets.length - 15} more`) : '');
    if (!confirm(t(`These devices show another certificate than before:\n\n${shown}\n\nThis is normal after a replacement, reset or restore. Otherwise another machine may be answering at this address and could receive your passwords.\n\nTrust the new identity?`))) return;
    try {
        const res = await apiFetch('/api/trust-devices', {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({ targets })
        });
        if (!res.ok) throw new Error(await readError(res));
        document.querySelectorAll('#resultsBody tr[data-identity-changed]').forEach(tr => tr.removeAttribute('data-identity-changed'));
        showTrustButton();
        alert(t('The new identity is trusted. Click "Retry Failed" to run the action on these devices again.'));
    } catch (e) {
        alert(t('The new identity was not saved. ' + e.message));
    }
}

function resetExecutionUI() {
    hideCancellingState();
    document.getElementById('runBtn').style.display = 'inline-flex';
    document.getElementById('stopBtn').style.display = 'none';
}

function retryFailedIps() {
    const failedIps = [];
    document.querySelectorAll('#resultsBody tr[data-ip]').forEach(tr => {
        if (tr.getAttribute('data-status') === 'Failed') {
            failedIps.push(tr.getAttribute('data-ip'));
        }
    });
    if (failedIps.length > 0) {
        executeSequence(failedIps);
    }
}

let targetRebootIp = null;
let targetRebootPort = null;

function promptRebootDevice(ip, clickedEl) {
    if (!ip) return;
    targetRebootIp = ip;

    const row = clickedEl ? clickedEl.closest('tr') : Array.from(document.querySelectorAll('#resultsBody tr[data-ip]')).find(r => r.getAttribute('data-ip') === ip);
    const rowPort = row ? row.getAttribute('data-port') : null;
    const explicitPort = ip.includes(':') ? ip.split(':')[1] : null;
    const activePort = explicitPort || rowPort || document.getElementById('port')?.value || getSavedRouterPort();
    targetRebootPort = activePort;

    const ipDisplay = document.getElementById('rebootTargetIpDisplay');
    if (ipDisplay) ipDisplay.textContent = `${ip} (port ${activePort})`;
    const modal = document.getElementById('rebootConfirmModal');
    if (modal) modal.style.display = 'flex';
}

function closeRebootConfirmModal() {
    targetRebootIp = null;
    targetRebootPort = null;
    const modal = document.getElementById('rebootConfirmModal');
    if (modal) modal.style.display = 'none';
}

async function executeRebootDevice() {
    if (!targetRebootIp) return;
    const ipToReboot = targetRebootIp;
    const portToReboot = targetRebootPort || document.getElementById('port')?.value || getSavedRouterPort();
    const btn = document.getElementById('confirmRebootActionBtn');
    if (btn) {
        btn.disabled = true;
        setText(btn, 'Rebooting...');
    }

    try {
        const username = document.getElementById('username')?.value || 'admin';
        const rawPwds = document.getElementById('passwords')?.value || '';
        const passwords = rawPwds.split(',').map(p => p.trim()).filter(Boolean);

        const res = await apiFetch('/api/reboot', {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({
                ip: ipToReboot,
                username: username,
                port: portToReboot,
                passwords: passwords
            })
        });

        const rawText = await res.text().catch(() => '');
        let errMsg = rawText || `HTTP ${res.status}`;
        try {
            const parsed = JSON.parse(rawText);
            errMsg = parsed.message || parsed.error || errMsg;
        } catch (_) {}

        if (!res.ok) {
            alert(t(errMsg));
        } else {
            alert(t(`Reboot command sent to ${ipToReboot}: ${errMsg}`));
        }
    } catch (e) {
        alert(t('Reboot request error: ' + (e.message || e)));
    } finally {
        if (btn) {
            btn.disabled = false;
            setText(btn, 'Reboot Device');
        }
        closeRebootConfirmModal();
    }
}

function retrySingleDevice(ip, clickedEl) {
    if (!ip) return;
    const runBtn = document.getElementById('runBtn');
    if (runBtn && runBtn.style.display === 'none') {
        alert(t('An operation is already running. Please wait or cancel it before retrying a device.'));
        return;
    }
    if (clickedEl) {
        const row = clickedEl.closest('tr');
        if (row) {
            row.setAttribute('data-status', 'Failed');
        }
    }
    executeSequence([ip]);
}
