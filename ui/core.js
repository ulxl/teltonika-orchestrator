// Shared state, server requests and the wiring of buttons to functions.

const SESSION_TOKEN = window.__SESSION_TOKEN || '';

function apiFetch(url, options = {}) {
    return fetch(url, { ...options, headers: { ...(options.headers || {}), 'X-Session-Token': SESSION_TOKEN } });
}

async function readError(res) {
    const body = await res.text().catch(() => '');
    try {
        const parsed = JSON.parse(body);
        return parsed.message || parsed.error || body;
    } catch (_) {
        return body || `HTTP ${res.status}`;
    }
}

// Device data (SSIDs, logs, versions) is untrusted. Render it only through these text helpers.
function setLines(el, lines) {
    el.replaceChildren();
    lines.forEach((line, i) => {
        if (i > 0) el.appendChild(document.createElement('br'));
        el.appendChild(document.createTextNode(line));
    });
}

function setBadge(el, badgeClass, text) {
    const badge = document.createElement('span');
    badge.className = `badge ${badgeClass}`;
    setText(badge, text);
    el.replaceChildren(badge);
}

function setFileLabel(id, file, size) {
    const name = document.createElement('strong');
    name.textContent = file.name;
    document.getElementById(id).replaceChildren(textNode('Selected: '), name, ` (${size})`);
}

// The page policy blocks inline handlers, so the markup names an entry of this table instead.
const UI_ACTIONS = {
    toggleTheme: () => toggleTheme(),
    openSettingsModal: () => openSettingsModal(),
    editBundlePorts: () => editBundlePorts(),
    closeSettingsModal: () => closeSettingsModal(),
    saveSettingsModal: () => saveSettingsModal(),
    switchCategory: (el, arg) => switchCategory(arg),
    onActionChange: () => onActionChange(),
    pasteAndCleanIps: () => pasteAndCleanIps(),
    updateIpStats: () => updateIpStats(),
    openTemplateModal: () => openTemplateModal(),
    openHistoryModal: () => openHistoryModal(),
    closeHistoryModal: () => closeHistoryModal(),
    loadMoreHistory: () => loadHistory(true),
    backToHistory: () => showHistoryDetail(false),
    openScheduleModal: () => openScheduleModal(),
    closeScheduleModal: () => closeScheduleModal(),
    onScheduleActionChange: () => onScheduleActionChange(),
    cancelScheduleEdit: () => fillScheduleForm(),
    saveSchedule: () => saveSchedule(),
    closeTemplateModal: () => closeTemplateModal(),
    cancelTemplateEdit: () => cancelTemplateEdit(),
    saveOrUpdateTemplate: () => saveOrUpdateTemplate(),
    saveTemplateOnEnter: (el, arg, event) => { if (event.key === 'Enter') saveOrUpdateTemplate(); },
    templateSelected: () => { onTemplateSelect(); saveCurrentConfig(); },
    onStandardPasswordInputChange: (el) => onStandardPasswordInputChange(el.value),
    togglePasswordVisibility: (el, arg) => togglePasswordVisibility(arg, el),
    openFilePicker: (el, arg, event) => { if (event.target.id !== arg) document.getElementById(arg).click(); },
    onFirmwareFileSelected: (el) => onFirmwareFileSelected(el),
    onBackupFileSelected: (el) => onBackupFileSelected(el),
    executeSequence: () => executeSequence(),
    cancelSequence: () => cancelSequence(),
    switchOutputTab: (el, arg) => switchOutputTab(arg),
    filterResults: (el, arg) => filterResults(arg),
    setLogFilter: (el, arg) => setLogFilter(arg),
    applyLogFilter: () => applyLogFilter(),
    toggleAutoScroll: () => toggleAutoScroll(),
    exportLogsToFile: () => exportLogsToFile(),
    clearLogs: () => clearLogs(),
    changeBundlePorts: (el) => changeBundlePorts(el),
    retryFailedIps: () => retryFailedIps(),
    trustChangedDevices: () => trustChangedDevices(),
    openLatestExcel: () => openLatestExcel(),
    exportRmsCsv: () => exportRmsCsv(),
    openResultsFolder: () => openResultsFolder(),
    changeLanguage: (el) => changeLanguage(el.value),
    changeDefaultTheme: (el) => changeDefaultTheme(el.value),
    changeFontFamily: (el) => changeFontFamily(el.value),
    changeFontSize: (el) => changeFontSize(el.value),
    changeDefaultWorkers: (el) => changeDefaultWorkers(el.value),
    changeKeepResults: (el) => changeKeepResults(el),
    changeDefaultPorts: () => changeDefaultPorts(),
    openWorkspaceFolder: () => openWorkspaceFolder(),
    changeWorkspaceDir: (el) => changeWorkspaceDir(el.value),
    browseFolderFor: (el, arg) => browseFolderFor(arg),
    checkForAppUpdate: () => checkForAppUpdate(false),
    showAppUpdate: () => showAppUpdate(),
    installAppUpdate: () => installAppUpdate(),
    cancelAppUpdate: () => cancelAppUpdate(),
    openExternalUrl: (el, arg, event) => openExternalUrl(event, arg),
    submitFirstRunSetup: () => submitFirstRunSetup(),
    closeRebootConfirmModal: () => closeRebootConfirmModal(),
    executeRebootDevice: () => executeRebootDevice()
};

function bindUiActions() {
    for (const type of ['click', 'change', 'input', 'keydown']) {
        document.querySelectorAll(`[data-${type}]`).forEach(el => {
            const action = UI_ACTIONS[el.getAttribute(`data-${type}`)];
            el.addEventListener(type, event => action(el, el.dataset.arg, event));
        });
    }
}

/** Closes a dialog by Escape or a click outside. Unlike the Close button, this can happen by accident. */
function dismissDialog(overlay) {
    if (overlay.hasAttribute('data-unsaved') && !confirm(t('Close without saving? Your entries will be lost.'))) return;
    // Fields store their value when they lose the focus.
    document.activeElement?.blur();
    UI_ACTIONS[overlay.dataset.dismiss]();
}

function bindDialogDismissal() {
    const overlays = [...document.querySelectorAll('[data-dismiss]')];
    let pressedOn = null;
    // Selecting text may end outside the box, so the click must also start there.
    document.addEventListener('mousedown', event => { pressedOn = event.target; });
    for (const overlay of overlays) {
        overlay.addEventListener('click', event => {
            if (event.target === overlay && pressedOn === overlay) dismissDialog(overlay);
        });
        overlay.addEventListener('input', () => overlay.toggleAttribute('data-unsaved', overlay.matches('#templateModal, #scheduleModal')));
    }
    document.addEventListener('keydown', event => {
        if (event.key !== 'Escape' || event.repeat || event.isComposing) return;
        // An open list uses Escape for itself.
        if (CSS.supports('selector(select:open)') && document.querySelector('select:open')) return;
        const overlay = overlays.findLast(el => getComputedStyle(el).display !== 'none');
        if (overlay) dismissDialog(overlay);
    });
}

let eventSource = null;
let currentTemplates = [];
let configLoaded = false;

// Serial, MAC and working password per target, as confirmed by the device.
const deviceInfo = new Map();

let currentStandardPasswords = [];
let bundlePorts = [{ port: 1001, name: 'AP' }, { port: 1002, name: 'Modem' }, { port: 1003, name: 'Backup' }];

/** Defaults of versions before 1.6.0. They can be read by anyone on GitHub. */
const PUBLISHED_PASSWORDS = ['qwerty123', 'qwerty123!'];

let editingTemplateName = null;
let allTargetIps = [];
let executionStartTime = null;
let activeFilter = 'all';
let latestExcelFilename = '';
let autoScrollEnabled = true;
let activeLogFilter = 'all';
let logSearchQuery = '';
let storedLogs = [];
let isCancelling = false;
let isFollowingRun = false;
let keepResults = 0;
let currentWorkspaceDir = '';
let currentResultsDir = 'results';
let execTotal = 0;
let execSuccess = 0;
let execFailed = 0;
let pendingLogNodes = [];
let pendingResults = [];
let pendingProgress = null;
let rafId = null;

function setEngineStatus(text, state) {
    const statusText = document.getElementById('connectionStatus');
    const statusDot = document.querySelector('.status-dot');
    if (statusText) setText(statusText, text);
    if (statusDot) {
        statusDot.className = 'status-dot' + (state ? ' ' + state : '');
    }
}

document.addEventListener('DOMContentLoaded', () => {
    translateMarkup(document.body);
    bindUiActions();
    bindDialogDismissal();
    initSettings();
    const settingsLoaded = loadTemplates();
    updateIpStats();
    switchCategory('general');
    initCopyListener();
    initTableResizing();
    settingsLoaded.then(followRunningOperation);
    refreshSchedules();
    setInterval(refreshSchedules, 5000);
    setTimeout(() => checkForAppUpdate(true), 2500);
});

function switchCategory(cat) {
    document.getElementById('tabGeneral').classList.toggle('active', cat === 'general');
    document.getElementById('tabRouter').classList.toggle('active', cat === 'router');
    document.getElementById('tabAP').classList.toggle('active', cat === 'ap');

    document.querySelectorAll('.opt-general').forEach(el => el.style.display = cat === 'general' ? 'block' : 'none');
    document.querySelectorAll('.opt-router').forEach(el => el.style.display = cat === 'router' ? 'block' : 'none');
    document.querySelectorAll('.opt-ap').forEach(el => el.style.display = cat === 'ap' ? 'block' : 'none');

    const select = document.getElementById('action');
    const portInput = document.getElementById('port');

    if (cat === 'general') {
        select.value = 'bundle_check';
        portInput.value = getSavedRouterPort();
        portInput.readOnly = false;
        portInput.style.opacity = '1';
    } else if (cat === 'router') {
        select.value = 'extract_data';
        portInput.value = getSavedRouterPort();
        portInput.readOnly = false;
        portInput.style.opacity = '1';
    } else if (cat === 'ap') {
        select.value = 'check_wifi';
        portInput.value = getSavedApPort();
        portInput.readOnly = false;
        portInput.style.opacity = '1';
    }

    document.getElementById('deviceType').value = cat === 'ap' ? 'ap' : 'router';
    onActionChange();
}

function onActionChange() {
    const action = document.getElementById('action').value;
    const isAP = action.includes('wifi') || action.includes('mac') || action === 'extract_data_ap';
    const isFirmware = action === 'update_firmware';
    const isMac = action === 'add_mac';
    const isBundle = action.includes('bundle');

    const userInput = document.getElementById('username');
    const portInput = document.getElementById('port');

    if (document.getElementById('tabAP').classList.contains('active')) userInput.value = 'admin';
    portInput.readOnly = false;
    portInput.style.opacity = '1';

    const isRestore = action === 'restore_config';
    const isStandardize = action === 'standardize';

    document.getElementById('firmwareDropzone').style.display = isFirmware ? 'block' : 'none';
    const backupDropzone = document.getElementById('backupDropzone');
    if (backupDropzone) backupDropzone.style.display = isRestore ? 'block' : 'none';
    document.getElementById('macGroup').style.display = isMac ? 'flex' : 'none';
    document.getElementById('portGroup').style.display = isBundle ? 'none' : 'flex';
    showExamplePortsHint();

    const stdGroup = document.getElementById('standardPasswordGroup');
    if (stdGroup) {
        stdGroup.style.display = isStandardize ? 'block' : 'none';
        const stdInput = document.getElementById('standardPasswordInput');
        if (stdInput) {
            stdInput.type = 'password';
            if (currentStandardPasswords && currentStandardPasswords.length > 0) {
                stdInput.value = currentStandardPasswords.join(', ');
            }
        }
        const eyeBtn = document.getElementById('toggleStandardPasswordBtn');
        if (eyeBtn) {
            eyeBtn.innerHTML = '<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M1 12s4-8 11-8 11 8 11 8-4 8-11 8-11-8-11-8z"/><circle cx="12" cy="12" r="3"/></svg>';
        }
    }

    const header = document.getElementById('resultsHeader');
    if (action === 'check_wifi') {
        header.innerHTML = '<th style="width: 40px;">#</th><th>IP Address</th><th style="width: 90px;">Status</th><th>MAC Whitelist</th><th>SSID & Keys</th><th style="width: 170px;">Action</th>';
    } else if (action === 'add_mac') {
        header.innerHTML = '<th style="width: 40px;">#</th><th>IP Address</th><th style="width: 90px;">Status</th><th>Added MACs</th><th>Details</th><th style="width: 110px;">Action</th>';
    } else if (action === 'extract_data') {
        header.innerHTML = '<th style="width: 40px;">#</th><th>IP Address</th><th style="width: 90px;">Status</th><th>Firmware</th><th>Serial</th><th>MAC</th><th>IMEI</th><th>ICCID</th><th>IMSI</th><th>Operator</th><th>RSSI</th><th>RSRP</th><th>RSRQ</th><th>SINR</th><th style="width: 140px;">Action</th>';
    } else if (action === 'extract_data_ap') {
        header.innerHTML = '<th style="width: 40px;">#</th><th>IP Address</th><th style="width: 90px;">Status</th><th>Firmware</th><th>Serial</th><th>MAC</th><th>SSIDs</th><th style="width: 110px;">Action</th>';
    } else if (action === 'bundle_check') {
        header.innerHTML = '<th style="width: 40px;">#</th><th>IP:Port</th><th style="width: 90px;">Status</th><th>Serial</th><th>MAC</th><th>Password</th>';
    } else if (action === 'reconnect_rms_bundle') {
        header.innerHTML = '<th style="width: 40px;">#</th><th>IP:Port</th><th style="width: 90px;">Status</th><th>RMS State</th>';
    } else if (action === 'reconnect_rms') {
        header.innerHTML = '<th style="width: 40px;">#</th><th>IP Address</th><th style="width: 90px;">Status</th><th>RMS State</th>';
    } else if (action === 'update_firmware') {
        header.innerHTML = '<th style="width: 40px;">#</th><th>IP Address</th><th style="width: 90px;">Status</th><th>Password</th><th>Details</th>';
    } else if (action === 'standardize') {
        header.innerHTML = '<th style="width: 40px;">#</th><th>IP Address</th><th style="width: 90px;">Status</th><th>Old Password</th><th>New Password</th><th>Details</th>';
    } else if (action === 'backup_config') {
        header.innerHTML = '<th style="width: 40px;">#</th><th>IP Address</th><th style="width: 90px;">Status</th><th>Backup File</th><th>Subfolder</th><th>Size</th>';
    } else if (action === 'restore_config') {
        header.innerHTML = '<th style="width: 40px;">#</th><th>IP Address</th><th style="width: 90px;">Status</th><th>Details</th>';
    } else if (action === 'verify') {
        header.innerHTML = '<th style="width: 40px;">#</th><th>IP Address</th><th style="width: 90px;">Status</th><th>Password</th><th>Details</th>';
    } else {
        header.innerHTML = '<th style="width: 40px;">#</th><th>IP Address</th><th style="width: 90px;">Status</th><th>Details</th>';
    }

    const tbody = document.getElementById('resultsBody');
    if (tbody && (tbody.children.length === 0 || tbody.querySelector('td[colspan]'))) {
        const colCount = header.querySelectorAll('th').length;
        tbody.innerHTML = `<tr><td colspan="${colCount}" style="text-align: center; color: var(--text-secondary); padding: 48px;">Ready. Configure settings and click Run.</td></tr>`;
        translateMarkup(tbody);
    }
    const headerEl = document.getElementById('resultsHeader');
    const tableEl = document.getElementById('resultsTable') || (headerEl ? headerEl.closest('table') : null);
    if (tableEl) tableEl.style.width = '100%';
    initTableResizing();
    fitActionColumn();
    updateIpStats();
}

// The width the Action column needs so that none of its buttons is cut off.
function actionColumnWidth(columns) {
    let width = 0;
    document.querySelectorAll('#resultsBody .row-actions').forEach(group => {
        const cell = group.parentElement;
        if (cell.parentElement.cells.length !== columns || group.offsetWidth === 0) return;
        const style = getComputedStyle(cell);
        width = Math.max(width, Math.ceil(group.getBoundingClientRect().width + parseFloat(style.paddingLeft) + parseFloat(style.paddingRight)) + 1);
    });
    return width;
}

// Widens the Action column when its buttons do not fit: the text can be longer
// in another language, the font larger, or a saved width too small.
function fitActionColumn() {
    const ths = document.querySelectorAll('#resultsHeader th');
    const table = document.getElementById('resultsTable');
    if (!table || ths.length === 0) return;
    const last = ths[ths.length - 1];
    const missing = actionColumnWidth(ths.length) - last.getBoundingClientRect().width;
    if (missing <= 0) return;
    last.style.width = Math.ceil(last.getBoundingClientRect().width + missing) + 'px';
    if (table.style.width.endsWith('px')) {
        table.style.width = Math.ceil(table.getBoundingClientRect().width + missing) + 'px';
    }
}

// Results can arrive many at a time, so the column is measured once per frame.
let actionFitPending = false;
function scheduleActionColumnFit() {
    if (actionFitPending) return;
    actionFitPending = true;
    requestAnimationFrame(() => {
        actionFitPending = false;
        fitActionColumn();
    });
}

function initTableResizing() {
    const header = document.getElementById('resultsHeader');
    const table = document.getElementById('resultsTable') || (header ? header.closest('table') : null);
    if (!table || !header) return;
    const ths = header.querySelectorAll('th');
    if (ths.length === 0) return;

    try {
        for (let i = 0; i < localStorage.length; i++) {
            const k = localStorage.key(i);
            if (k && k.startsWith('teltonika_col_widths_')) {
                const val = JSON.parse(localStorage.getItem(k) || '[]');
                if (Array.isArray(val)) {
                    const total = val.reduce((a, b) => a + b, 0);
                    if (total < 350 || val.some(w => w < 12)) {
                        localStorage.removeItem(k);
                    }
                }
            }
        }
    } catch (_) {}

    const action = document.getElementById('action').value;
    let savedWidths = null;
    try {
        const raw = localStorage.getItem('teltonika_col_widths_' + action);
        if (raw) {
            const parsed = JSON.parse(raw);
            if (Array.isArray(parsed) && parsed.length === ths.length) {
                const total = parsed.reduce((a, b) => a + b, 0);
                if (total >= 350 && parsed.every(w => w >= 12)) {
                    savedWidths = parsed;
                } else {
                    localStorage.removeItem('teltonika_col_widths_' + action);
                }
            } else {
                localStorage.removeItem('teltonika_col_widths_' + action);
            }
        }
    } catch (_) {
        savedWidths = null;
    }

    if (savedWidths) {
        ths.forEach((th, idx) => {
            th.style.width = savedWidths[idx] + 'px';
        });
        const total = savedWidths.reduce((a, b) => a + b, 0);
        const containerW = table.parentElement ? table.parentElement.clientWidth : 0;
        table.style.width = Math.max(containerW, total) + 'px';
    } else {
        table.style.width = '100%';
        ths.forEach(th => {
            if (!th.getAttribute('style') || !th.getAttribute('style').includes('width')) {
                th.style.width = '';
            }
        });
    }

    ths.forEach((th, idx) => {
        let span = th.querySelector('.th-text');
        if (!span) {
            const rawTitle = th.innerText.trim();
            if (!th.getAttribute('title')) {
                setAttr(th, 'title', rawTitle);
            }
            const textNodes = Array.from(th.childNodes).filter(n => n.nodeType === Node.TEXT_NODE);
            const text = textNodes.map(n => n.textContent).join('').trim();
            textNodes.forEach(n => n.remove());
            span = document.createElement('span');
            span.className = 'th-text';
            setText(span, text || rawTitle);
            th.insertBefore(span, th.firstChild);
        }

        const oldResizer = th.querySelector('.col-resizer');
        if (oldResizer) oldResizer.remove();

        if (idx === ths.length - 1) return;

        const resizer = document.createElement('div');
        resizer.className = 'col-resizer';
        th.appendChild(resizer);

        resizer.addEventListener('mousedown', (e) => {
            e.preventDefault();
            e.stopPropagation();

            const startX = e.pageX;
            const containerW = table.parentElement ? table.parentElement.clientWidth : 0;

            const initialWidths = Array.from(ths).map(t => Math.round(t.getBoundingClientRect().width));
            ths.forEach((t, i) => {
                t.style.width = initialWidths[i] + 'px';
            });

            const initialTableWidth = initialWidths.reduce((a, b) => a + b, 0);
            table.style.width = initialTableWidth + 'px';

            const startColWidth = initialWidths[idx];
            const lastIdx = ths.length - 1;
            const startLastWidth = initialWidths[lastIdx];
            const minLastWidth = Math.max(20, actionColumnWidth(ths.length));
            const sumOthers = initialTableWidth - startLastWidth - startColWidth;

            resizer.classList.add('resizing');
            document.body.style.cursor = 'col-resize';
            document.body.style.userSelect = 'none';

            function onMouseMove(moveEvent) {
                const diff = moveEvent.pageX - startX;
                const newColWidth = Math.max(12, Math.round(startColWidth + diff));
                const delta = newColWidth - startColWidth;

                th.style.width = newColWidth + 'px';

                const freeWidth = containerW - sumOthers - newColWidth;
                const lastColWidth = Math.max(minLastWidth, initialTableWidth + delta >= containerW ? startLastWidth : freeWidth);
                const newTableWidth = sumOthers + newColWidth + lastColWidth;
                table.style.width = newTableWidth > containerW ? newTableWidth + 'px' : '100%';
                ths[lastIdx].style.width = lastColWidth + 'px';
            }

            function onMouseUp() {
                resizer.classList.remove('resizing');
                document.body.style.cursor = '';
                document.body.style.userSelect = '';
                document.removeEventListener('mousemove', onMouseMove);
                document.removeEventListener('mouseup', onMouseUp);

                try {
                    const finalWidths = Array.from(ths).map(t => Math.max(12, Math.round(t.getBoundingClientRect().width)));
                    localStorage.setItem('teltonika_col_widths_' + action, JSON.stringify(finalWidths));
                } catch (_) {}
            }

            document.addEventListener('mousemove', onMouseMove);
            document.addEventListener('mouseup', onMouseUp);
        });
    });
}

function onFirmwareFileSelected(input) {
    if (input.files && input.files[0]) {
        const file = input.files[0];
        setFileLabel('firmwareFileLabel', file, `${(file.size / 1024 / 1024).toFixed(2)} MB`);
    }
}

function onBackupFileSelected(input) {
    if (input.files && input.files[0]) {
        const file = input.files[0];
        setFileLabel('backupFileLabel', file, `${(file.size / 1024).toFixed(1)} KB`);
    }
}

function switchOutputTab(tab) {
    document.getElementById('tabResultsBtn').classList.toggle('active', tab === 'results');
    document.getElementById('tabLogsBtn').classList.toggle('active', tab === 'logs');
    document.getElementById('resultsContainer').style.display = tab === 'results' ? 'block' : 'none';
    document.getElementById('logsContainer').style.display = tab === 'logs' ? 'block' : 'none';
    const toolbar = document.getElementById('consoleToolbar');
    if (toolbar) toolbar.style.display = tab === 'logs' ? 'flex' : 'none';
    if (tab === 'results') fitActionColumn();
}
