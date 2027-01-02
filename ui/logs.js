// Live log.

const LOG_TAGS = { SUCCESS: 'badge badge-success', ERROR: 'badge badge-danger', INFO: 'badge badge-pending', DEBUG: '' };

function renderLogLine(line, time, msg) {
    const stamp = document.createElement('span');
    stamp.style.cssText = 'color:var(--text-muted);margin-right:8px;font-size: var(--font-size-xs);font-family:var(--font-mono);';
    stamp.textContent = time;
    line.replaceChildren(stamp);
    for (const part of msg.split(/(\[(?:SUCCESS|ERROR|INFO|DEBUG)\])/)) {
        const tag = part.startsWith('[') ? part.slice(1, -1) : '';
        if (tag in LOG_TAGS) {
            const badge = document.createElement('span');
            badge.className = LOG_TAGS[tag];
            badge.style.cssText = `font-size: var(--font-size-xs);margin-right:4px;${tag === 'DEBUG' ? 'color:#94a3b8;' : ''}`;
            badge.textContent = tag === 'DEBUG' ? part : tag;
            line.appendChild(badge);
        } else if (part) {
            line.appendChild(document.createTextNode(part));
        }
    }
}

function matchesCurrentLogFilter(level, text) {
    if (activeLogFilter !== 'all' && level !== activeLogFilter) return false;
    if (logSearchQuery && !text.includes(logSearchQuery)) return false;
    return true;
}

function setLogFilter(filter) {
    activeLogFilter = filter;
    document.querySelectorAll('.log-filter-btn').forEach(btn => {
        btn.classList.toggle('active', btn.getAttribute('data-filter') === filter);
    });
    applyLogFilter();
}

function applyLogFilter() {
    logSearchQuery = (document.getElementById('logSearchInput').value || '').toLowerCase().trim();
    const lines = document.querySelectorAll('#logsContainer .log-line');
    lines.forEach(line => {
        const lvl = line.getAttribute('data-level') || 'info';
        const txt = line.getAttribute('data-text') || '';
        line.style.display = matchesCurrentLogFilter(lvl, txt) ? '' : 'none';
    });
}

function toggleAutoScroll() {
    autoScrollEnabled = !autoScrollEnabled;
    const btn = document.getElementById('autoScrollToggleBtn');
    if (btn) {
        setText(btn, autoScrollEnabled ? 'Auto-scroll: ON' : 'Auto-scroll: OFF');
    }
}

function exportLogsToFile() {
    if (storedLogs.length === 0) {
        alert(t('No logs to export.'));
        return;
    }
    const text = storedLogs.map(l => `[${l.time}] ${l.msg}`).join('\n');
    const blob = new Blob([text], { type: 'text/plain;charset=utf-8' });
    const url = URL.createObjectURL(blob);
    const a = document.createElement('a');
    a.href = url;
    const timestamp = new Date().toISOString().replace(/[:.]/g, '-').slice(0, 19);
    a.download = `teltonika_logs_${timestamp}.txt`;
    document.body.appendChild(a);
    a.click();
    document.body.removeChild(a);
    URL.revokeObjectURL(url);
}

function clearLogs() {
    storedLogs = [];
    pendingLogNodes = [];
    document.getElementById('logsContainer').innerHTML = '';
}

/** The level comes from the English source. Search and export use the text on screen. */
function appendConsoleLog(source) {
    const time = new Date().toLocaleTimeString();
    const rawLower = source.toLowerCase();
    const msg = translateLog(source);
    let level = 'info';
    if (rawLower.includes('[error]') || rawLower.includes('failed')) level = 'error';
    else if (rawLower.includes('[success]')) level = 'success';
    else if (rawLower.includes('[debug]')) level = 'debug';

    storedLogs.push({ time, msg, level });

    const line = document.createElement('div');
    line.className = 'log-line';
    line.setAttribute('data-level', level);
    line.setAttribute('data-text', msg.toLowerCase());
    renderLogLine(line, time, msg);

    if (!matchesCurrentLogFilter(level, msg.toLowerCase())) {
        line.style.display = 'none';
    }

    pendingLogNodes.push(line);
    scheduleDomFlush();
}

function updateProgressLog(ip, msg) {
    const container = document.getElementById('logsContainer');
    const safeId = 'scp_prog_' + ip.replace(/[^a-zA-Z0-9_-]/g, '_');
    let line = document.getElementById(safeId);
    const time = new Date().toLocaleTimeString();
    if (!line) {
        line = document.createElement('div');
        line.id = safeId;
        line.className = 'log-line';
        line.setAttribute('data-level', 'info');
        line.setAttribute('data-text', msg.toLowerCase());
        container.appendChild(line);
    }
    renderLogLine(line, time, translateLog(msg));
    if (autoScrollEnabled) {
        container.scrollTop = container.scrollHeight;
    }
}
