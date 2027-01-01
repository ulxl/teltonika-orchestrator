// Settings window, theme and saved preferences.

function initTheme() {
    let saved = null;
    try {
        saved = localStorage.getItem('teltonika_theme');
    } catch (_) {}
    const systemPrefersDark = window.matchMedia && window.matchMedia('(prefers-color-scheme: dark)').matches;
    const isDark = saved !== null ? saved === 'dark' : Boolean(systemPrefersDark);
    applyTheme(isDark);

    if (window.matchMedia) {
        window.matchMedia('(prefers-color-scheme: dark)').addEventListener('change', (e) => {
            let userOverride = null;
            try {
                userOverride = localStorage.getItem('teltonika_theme');
            } catch (_) {}
            if (userOverride === null) {
                applyTheme(e.matches);
            }
        });
    }
}

function applyTheme(isDark) {
    if (isDark) {
        document.body.classList.add('dark-mode');
    } else {
        document.body.classList.remove('dark-mode');
    }
    updateThemeButton(isDark);
}

function toggleTheme() {
    const isDark = !document.body.classList.contains('dark-mode');
    const newTheme = isDark ? 'dark' : 'light';
    try {
        localStorage.setItem('teltonika_theme', newTheme);
        localStorage.setItem('teltonika_theme_pref', newTheme);
    } catch (_) {}
    applyTheme(isDark);
    const tpSelect = document.getElementById('settingsThemeSelect');
    if (tpSelect) tpSelect.value = newTheme;
    saveCurrentConfig();
}

function updateThemeButton(isDark) {
    const btn = document.getElementById('themeToggleBtn');
    if (btn) btn.setAttribute('aria-checked', isDark ? 'true' : 'false');
}

function initSettings() {
    initTheme();
    try {
        changeLanguage(localStorage.getItem('teltonika_language') || 'en', false);

        const savedFontFamily = localStorage.getItem('teltonika_font_family') || 'geist';
        changeFontFamily(savedFontFamily, false);
        const ffSelect = document.getElementById('settingsFontFamilySelect');
        if (ffSelect) ffSelect.value = savedFontFamily;

        const savedFontSize = localStorage.getItem('teltonika_font_size') || 'normal';
        changeFontSize(savedFontSize, false);
        const fsSelect = document.getElementById('settingsFontSizeSelect');
        if (fsSelect) fsSelect.value = savedFontSize;

        const savedWorkers = localStorage.getItem('teltonika_default_workers');
        if (savedWorkers) {
            document.getElementById('workers').value = savedWorkers;
            const swInput = document.getElementById('settingsDefaultWorkers');
            if (swInput) swInput.value = savedWorkers;
        }

        const savedThemePref = localStorage.getItem('teltonika_theme_pref') || 'system';
        const tpSelect = document.getElementById('settingsThemeSelect');
        if (tpSelect) tpSelect.value = savedThemePref;

        const savedWorkspaceDir = localStorage.getItem('teltonika_workspace_dir');
        if (savedWorkspaceDir) {
            currentWorkspaceDir = savedWorkspaceDir;
            const wsInput = document.getElementById('settingsWorkspaceDir');
            if (wsInput) wsInput.value = savedWorkspaceDir;
        }

        const rPort = localStorage.getItem('teltonika_default_router_port') || '443';
        const apPort = localStorage.getItem('teltonika_default_ap_port') || '443';
        const sshPort = localStorage.getItem('teltonika_default_ssh_port') || '22';
        if (document.getElementById('settingsRouterPort')) document.getElementById('settingsRouterPort').value = rPort;
        if (document.getElementById('settingsApPort')) document.getElementById('settingsApPort').value = apPort;
        if (document.getElementById('settingsSshPort')) document.getElementById('settingsSshPort').value = sshPort;
        if (document.getElementById('port')) document.getElementById('port').value = rPort;
    } catch (_) {}
}

function openSettingsModal() {
    const modal = document.getElementById('settingsModal');
    if (modal) modal.style.display = 'flex';
    const status = document.getElementById('settingsSaveStatus');
    if (status) status.style.display = 'none';
    const banner = document.getElementById('updateStatusBanner');
    const installBtn = document.getElementById('btnInstallUpdate');
    if (banner && installBtn && installBtn.style.display === 'none') {
        banner.style.display = 'none';
    }
}

function togglePasswordVisibility(inputId, btn) {
    const input = document.getElementById(inputId);
    if (!input) return;
    const isPass = input.type === 'password';
    input.type = isPass ? 'text' : 'password';
    if (btn) {
        btn.innerHTML = isPass
            ? '<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M17.94 17.94A10.07 10.07 0 0 1 12 20c-7 0-11-8-11-8a18.45 18.45 0 0 1 5.06-5.94M9.9 4.24A9.12 9.12 0 0 1 12 4c7 0 11 8 11 8a18.5 18.5 0 0 1-2.16 3.19m-6.72-1.07a3 3 0 1 1-4.24-4.24"/><line x1="1" y1="1" x2="23" y2="23"/></svg>'
            : '<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M1 12s4-8 11-8 11 8 11 8-4 8-11 8-11-8-11-8z"/><circle cx="12" cy="12" r="3"/></svg>';
    }
}

function onStandardPasswordInputChange(val) {
    if (val && val.trim()) {
        const parsed = val.split(',').map(s => s.trim()).filter(Boolean);
        if (parsed.length > 0) {
            currentStandardPasswords = parsed;
            saveCurrentConfig();
        }
    }
}

async function closeSettingsModal() {
    await saveCurrentConfig();
    const modal = document.getElementById('settingsModal');
    if (modal) modal.style.display = 'none';
    const banner = document.getElementById('updateStatusBanner');
    const installBtn = document.getElementById('btnInstallUpdate');
    if (banner && installBtn && installBtn.style.display === 'none') {
        banner.style.display = 'none';
    }
}

async function saveSettingsModal() {
    const saved = await saveCurrentConfig();
    const status = saved && document.getElementById('settingsSaveStatus');
    if (status) {
        status.style.display = 'inline';
        setTimeout(() => {
            if (status) status.style.display = 'none';
        }, 2500);
    }
}

function changeDefaultTheme(mode, persist = true) {
    try {
        localStorage.setItem('teltonika_theme_pref', mode);
        if (mode === 'system') {
            localStorage.removeItem('teltonika_theme');
            const isDark = window.matchMedia && window.matchMedia('(prefers-color-scheme: dark)').matches;
            applyTheme(Boolean(isDark));
        } else if (mode === 'dark') {
            localStorage.setItem('teltonika_theme', 'dark');
            applyTheme(true);
        } else if (mode === 'light') {
            localStorage.setItem('teltonika_theme', 'light');
            applyTheme(false);
        }
    } catch (_) {}
    const tpSelect = document.getElementById('settingsThemeSelect');
    if (tpSelect) tpSelect.value = mode;
    if (persist) {
        saveCurrentConfig();
    }
}

function changeLanguage(language, persist = true) {
    setLanguage(language);
    document.getElementById('settingsLanguageSelect').value = currentLanguage;
    try {
        localStorage.setItem('teltonika_language', currentLanguage);
    } catch (_) {}
    updateIpStats();
    renderSchedules();
    if (persist) {
        saveCurrentConfig();
    }
}

function changeFontFamily(familyKey, persist = true) {
    document.body.classList.remove('font-family-geist', 'font-family-inter', 'font-family-jakarta', 'font-family-system');
    document.body.classList.add(`font-family-${familyKey}`);
    const ffSelect = document.getElementById('settingsFontFamilySelect');
    if (ffSelect) ffSelect.value = familyKey;
    try {
        localStorage.setItem('teltonika_font_family', familyKey);
    } catch (_) {}
    if (persist) {
        saveCurrentConfig();
    }
}

function changeFontSize(sizeKey, persist = true) {
    document.body.classList.remove('font-compact', 'font-normal', 'font-large');
    document.body.classList.add(`font-${sizeKey}`);
    document.body.style.zoom = '';
    const fsSelect = document.getElementById('settingsFontSizeSelect');
    if (fsSelect) fsSelect.value = sizeKey;
    try {
        localStorage.setItem('teltonika_font_size', sizeKey);
    } catch (_) {}
    if (persist) {
        saveCurrentConfig();
    }
}

function changeDefaultWorkers(val, persist = true) {
    const num = Math.max(1, Math.min(50, parseInt(val) || 5));
    document.getElementById('workers').value = num;
    const swInput = document.getElementById('settingsDefaultWorkers');
    if (swInput) swInput.value = num;
    try {
        localStorage.setItem('teltonika_default_workers', num);
    } catch (_) {}
    if (persist) {
        saveCurrentConfig();
    }
}

function getSavedRouterPort() {
    const el = document.getElementById('settingsRouterPort');
    if (el && el.value) return el.value;
    try {
        const p = localStorage.getItem('teltonika_default_router_port');
        if (p) return p;
    } catch (_) {}
    return '443';
}

function getSavedApPort() {
    const el = document.getElementById('settingsApPort');
    if (el && el.value) return el.value;
    try {
        const p = localStorage.getItem('teltonika_default_ap_port');
        if (p) return p;
    } catch (_) {}
    return '443';
}

function getSavedSshPort() {
    const el = document.getElementById('settingsSshPort');
    if (el && el.value) return el.value;
    try {
        const p = localStorage.getItem('teltonika_default_ssh_port');
        if (p) return p;
    } catch (_) {}
    return '22';
}

function changeDefaultPorts() {
    const rPort = getSavedRouterPort();
    const apPort = getSavedApPort();
    const sshPort = getSavedSshPort();
    try {
        localStorage.setItem('teltonika_default_router_port', rPort);
        localStorage.setItem('teltonika_default_ap_port', apPort);
        localStorage.setItem('teltonika_default_ssh_port', sshPort);
    } catch (_) {}
    const isAP = document.getElementById('tabAP').classList.contains('active');
    const portInput = document.getElementById('port');
    if (portInput) {
        portInput.value = isAP ? apPort : rPort;
    }
    saveCurrentConfig();
}

function formatBundlePorts(ports) {
    return ports.map(b => `${b.port}=${b.name}`).join(', ');
}

/** Reads "6443=AP, 8443=Modem". Throws an error that names the wrong entry. */
function parseBundlePorts(text) {
    const ports = [];
    for (const entry of text.split(',').map(e => e.trim()).filter(Boolean)) {
        const match = entry.match(/^(\d+)\s*=\s*(.+)$/);
        const port = match ? Number(match[1]) : 0;
        if (port < 1 || port > 65535) throw new Error(`"${entry}" is not valid. Use port=name, for example 8443=Modem.`);
        if (ports.some(b => b.port === port)) throw new Error(`Port ${port} is listed twice.`);
        ports.push({ port, name: match[2].trim() });
    }
    if (ports.length === 0) throw new Error('Enter at least one port.');
    return ports;
}

function showBundlePorts() {
    document.getElementById('settingsBundlePorts').value = formatBundlePorts(bundlePorts);
    const list = bundlePorts.map(b => b.port).join(', ');
    setText(document.querySelector('#action option[value="reconnect_rms_bundle"]'), `Reconnect RMS (Bundle: ${list})`);
    setText(document.querySelector('#action option[value="bundle_check"]'), `Check Info (Bundle: ${list})`);
}

function changeBundlePorts(input) {
    try {
        bundlePorts = parseBundlePorts(input.value);
    } catch (e) {
        alert(t('Bundle ports were not changed. ' + e.message));
        showBundlePorts();
        return;
    }
    showBundlePorts();
    saveCurrentConfig();
}

function showKeepResults() {
    const select = document.getElementById('settingsKeepResults');
    // A number that was typed into the settings file is shown and kept too.
    if (![...select.options].some(o => Number(o.value) === keepResults)) {
        const option = new Option('', keepResults);
        setText(option, `Latest ${keepResults}`);
        select.append(option);
    }
    select.value = String(keepResults);
}

function changeKeepResults(select) {
    const wanted = Number(select.value);
    const deletesMore = wanted > 0 && (keepResults === 0 || wanted < keepResults);
    if (!deletesMore || confirm(t(`Keep only the latest ${wanted} Excel results? Older ones are deleted for good after the next operation.`))) {
        keepResults = wanted;
        saveCurrentConfig();
    }
    showKeepResults();
}

async function saveCurrentConfig() {
    // Without the loaded settings, saving would replace the templates with an empty list.
    if (!configLoaded) return false;
    const themeSelect = document.getElementById('settingsThemeSelect');
    const theme = themeSelect ? themeSelect.value : (document.body.classList.contains('dark-mode') ? 'dark' : 'light');
    const fontFamilySelect = document.getElementById('settingsFontFamilySelect');
    const fontFamily = fontFamilySelect ? fontFamilySelect.value : 'geist';
    const fontSizeSelect = document.getElementById('settingsFontSizeSelect');
    const fontSize = fontSizeSelect ? fontSizeSelect.value : 'normal';
    const workersInput = document.getElementById('settingsDefaultWorkers');
    const workers = workersInput ? (parseInt(workersInput.value) || 5) : 5;
    const wsDirInput = document.getElementById('settingsWorkspaceDir');
    const wsDir = wsDirInput ? (wsDirInput.value.trim() || currentWorkspaceDir) : currentWorkspaceDir;
    currentWorkspaceDir = wsDir;

    const routerPort = parseInt(getSavedRouterPort()) || 443;
    const apPort = parseInt(getSavedApPort()) || 443;
    const sshPort = parseInt(getSavedSshPort()) || 22;

    try {
        localStorage.setItem('teltonika_theme_pref', theme);
        localStorage.setItem('teltonika_font_family', fontFamily);
        localStorage.setItem('teltonika_font_size', fontSize);
        localStorage.setItem('teltonika_default_workers', workers);
        localStorage.setItem('teltonika_workspace_dir', wsDir);
        localStorage.setItem('teltonika_default_router_port', routerPort);
        localStorage.setItem('teltonika_default_ap_port', apPort);
        localStorage.setItem('teltonika_default_ssh_port', sshPort);
    } catch (_) {}

    const stdInput = document.getElementById('standardPasswordInput');
    if (stdInput && stdInput.value.trim()) {
        const parsed = stdInput.value.split(',').map(s => s.trim()).filter(Boolean);
        if (parsed.length > 0) {
            currentStandardPasswords = parsed;
        }
    }

    try {
        const res = await apiFetch('/api/templates', {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({
                templates: currentTemplates,
                active_template: document.getElementById('passwordTemplateSelect') ? document.getElementById('passwordTemplateSelect').value : '',
                standard_passwords: currentStandardPasswords,
                workspace_dir: wsDir,
                theme: theme,
                language: currentLanguage,
                font_family: fontFamily,
                font_size: fontSize,
                default_workers: workers,
                default_router_port: routerPort,
                default_ap_port: apPort,
                default_ssh_port: sshPort,
                bundle_ports: bundlePorts,
                keep_results: keepResults
            })
        });
        if (!res.ok) throw new Error(await readError(res));
        return true;
    } catch (e) {
        alert(t('Settings were not saved. ' + e.message));
        return false;
    }
}

async function changeWorkspaceDir(val, persist = true) {
    const cleaned = (val || '').trim();
    currentWorkspaceDir = cleaned;
    const wsInput = document.getElementById('settingsWorkspaceDir');
    if (wsInput) wsInput.value = cleaned;
    try {
        localStorage.setItem('teltonika_workspace_dir', cleaned);
    } catch (_) {}
    if (persist) {
        await saveCurrentConfig();
    }
}

async function openWorkspaceFolder() {
    try {
        await apiFetch('/api/open-workspace-dir', { method: 'POST' });
    } catch (_) {}
}

async function openResultsFolder() {
    try {
        await apiFetch('/api/open-results-dir', { method: 'POST' });
    } catch (_) {}
}

async function openTemplatesFolder() {
    try {
        await apiFetch('/api/open-templates-dir', { method: 'POST' });
    } catch (_) {}
}

async function openExternalUrl(event, url) {
    if (event) {
        event.preventDefault();
        event.stopPropagation();
    }
    try {
        const res = await apiFetch('/api/open-url', {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({ url: url })
        });
        if (!res.ok) {
            window.open(url, '_blank');
        }
    } catch (_) {
        window.open(url, '_blank');
    }
}

async function browseFolderFor(targetInputId) {
    try {
        const res = await apiFetch('/api/browse-folder', { method: 'POST' });
        if (res.ok) {
            const data = await res.json();
            if (data && data.path) {
                const el = document.getElementById(targetInputId);
                if (el) el.value = data.path;
            }
        }
    } catch (_) {}
}

async function submitFirstRunSetup() {
    const wsDir = document.getElementById('firstRunWorkspaceDir').value.trim();
    if (!wsDir) {
        alert(t('Please specify a Workspace folder.'));
        return;
    }
    try {
        const res = await apiFetch('/api/setup', {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({ workspace_dir: wsDir })
        });
        if (res.ok) {
            document.getElementById('firstRunModal').style.display = 'none';
            await loadTemplates();
            if (currentTemplates.every(t => t.passwords.length === 0)) openTemplateModal();
        } else {
            alert(t('Setup failed. ' + await readError(res)));
        }
    } catch (e) {
        alert(t('Error connecting to engine: ' + e));
    }
}
