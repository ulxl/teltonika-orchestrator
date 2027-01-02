// Result table and exports.

function copyMac(btn, macText) {
    if (!macText || macText === '-' || macText === 'None') return;
    navigator.clipboard.writeText(macText).then(() => {
        const orig = btn.innerText;
        btn.innerText = t('Copied!');
        btn.style.background = 'var(--badge-success-bg)';
        btn.style.color = 'var(--badge-success-text)';
        setTimeout(() => {
            btn.innerText = orig;
            btn.style.background = '';
            btn.style.color = '';
        }, 1200);
    });
}

function initCopyListener() {
    document.getElementById('resultsBody').addEventListener('click', (e) => {
        const td = e.target.closest('td.copyable');
        if (!td) return;
        const text = td.innerText.trim();
        if (!text || text === '-' || text === 'N/A') return;
        navigator.clipboard.writeText(text).then(() => {
            const original = td.innerText;
            td.innerText = t('Copied!');
            td.style.color = 'var(--success)';
            setTimeout(() => {
                td.innerText = original;
                td.style.color = '';
            }, 800);
        });
    });
}

function copySsids(btn, ...pairs) {
    let lines = [];
    let count = 1;
    for (let i = 0; i < pairs.length; i += 2) {
        const s = pairs[i];
        const p = pairs[i + 1];
        if (s && s !== '-' && s !== 'N/A') {
            lines.push(`SSID${count}: ${s} Pass: ${p || 'N/A'}`);
            count++;
        }
    }
    if (lines.length === 0) return;
    const fullText = lines.join('\n');
    navigator.clipboard.writeText(fullText).then(() => {
        const orig = btn.innerText;
        btn.innerText = t('Copied!');
        btn.style.background = 'var(--success)';
        btn.style.color = '#000';
        setTimeout(() => {
            btn.innerText = orig;
            btn.style.background = '';
            btn.style.color = '';
        }, 1200);
    });
}

function filterResults(filter) {
    activeFilter = filter;
    document.getElementById('cardTotal').classList.toggle('active-filter', filter === 'all');
    document.getElementById('cardSuccess').classList.toggle('active-filter', filter === 'success');
    document.getElementById('cardFailed').classList.toggle('active-filter', filter === 'failed');

    const rows = document.querySelectorAll('#resultsBody tr[data-ip]');
    rows.forEach(row => {
        const isSuccess = row.getAttribute('data-status') === 'Success';
        const isFailed = row.getAttribute('data-status') === 'Failed';
        if (filter === 'all') row.style.display = '';
        else if (filter === 'success') row.style.display = isSuccess ? '' : 'none';
        else if (filter === 'failed') row.style.display = isFailed ? '' : 'none';
    });
}

function updateSummaryMetrics() {
    document.getElementById('valTotal').innerText = execTotal;
    document.getElementById('valSuccess').innerText = execSuccess;
    document.getElementById('valFailed').innerText = execFailed;

    if (executionStartTime) {
        const duration = ((Date.now() - executionStartTime) / 1000).toFixed(1);
        document.getElementById('valDuration').innerText = `${duration}s`;
    }
}

/** `targets` lists the rows of a running operation, where the bundle ports are already included. */
function prepareTableRows(ips, targets = null) {
    const tbody = document.getElementById('resultsBody');
    tbody.innerHTML = '';

    let targetItems = [];
    if (targets) {
        targetItems = [...targets];
    } else if (isBundleAction()) {
        ips.forEach(host => bundlePorts.forEach(b => targetItems.push(`${host}:${b.port}`)));
    } else {
        targetItems = [...ips];
    }

    allTargetIps = [...targetItems];
    execTotal = targetItems.length;
    execSuccess = 0;
    execFailed = 0;

    const header = document.getElementById('resultsHeader');
    const colCount = header ? header.querySelectorAll('th').length : 4;
    const extraCols = Math.max(1, colCount - 3);

    const frag = document.createDocumentFragment();
    targetItems.forEach((item, idx) => {
        const tr = document.createElement('tr');
        tr.id = `row_${idx}_${item.replace(/[^a-zA-Z0-9_-]/g, '_')}`;
        tr.setAttribute('data-ip', item);
        const itemPort = item.includes(':') ? item.split(':')[1] : (document.getElementById('port')?.value || getSavedRouterPort());
        tr.setAttribute('data-port', itemPort);
        tr.setAttribute('data-status', 'Pending');
        let dashes = '';
        for (let c = 0; c < extraCols; c++) {
            dashes += '<td style="color: var(--text-secondary);">-</td>';
        }
        tr.innerHTML = `
            <td style="color: var(--text-secondary);">${idx + 1}</td>
            <td class="copyable"></td>
            <td></td>
            ${dashes}
        `;
        tr.children[1].textContent = item;
        setBadge(tr.children[2], 'badge-pending', 'Pending');
        frag.appendChild(tr);
    });
    tbody.appendChild(frag);

    updateSummaryMetrics();
}

function applyResultPayload(raw) {
    let ip = '';
    let status = 'Failed';
    let details = [];

    if (raw.startsWith('{')) {
        try {
            const parsed = JSON.parse(raw);
            ip = parsed.ip || '';
            status = parsed.status || 'Failed';
            details = Array.isArray(parsed.details) ? parsed.details : [];
            if (parsed.device) deviceInfo.set(ip, parsed.device);
            else deviceInfo.delete(ip);
        } catch (_) {
            const parts = raw.split('|');
            ip = parts[0] || '';
            status = parts[1] || 'Failed';
            details = parts.slice(2);
        }
    } else {
        const parts = raw.split('|');
        ip = parts[0] || '';
        status = parts[1] || 'Failed';
        details = parts.slice(2);
    }

    const isSuccess = status.startsWith('Success');
    const badgeClass = isSuccess ? 'badge-success' : 'badge-danger';
    const action = document.getElementById('action').value;

    const candidateRows = Array.from(document.querySelectorAll('#resultsBody tr[data-ip]')).filter(r => r.getAttribute('data-ip') === ip);
    const tr = candidateRows.find(r => r.getAttribute('data-status') === 'Pending') || candidateRows[0];
    if (tr) {
        const prevStatus = tr.getAttribute('data-status');
        if (prevStatus === 'Success') {
            if (!isSuccess) {
                execSuccess--;
                execFailed++;
            }
        } else if (prevStatus === 'Failed') {
            if (isSuccess) {
                execFailed--;
                execSuccess++;
            }
        } else {
            if (isSuccess) execSuccess++;
            else execFailed++;
        }
        tr.setAttribute('data-status', isSuccess ? 'Success' : 'Failed');
        setBadge(tr.children[2], badgeClass, status);

        if (details.length > 0) {
            while (tr.children.length > 3) {
                tr.removeChild(tr.lastChild);
            }

            if (action === 'check_wifi') {
                const tdMac = document.createElement('td');
                tdMac.className = 'copyable';
                setLines(tdMac, isSuccess ? (details[0] || '-').split('\n') : ['-']);
                tr.appendChild(tdMac);

                const ssidPairs = isSuccess ? details.slice(1) : [];
                const tdSsid = document.createElement('td');
                tdSsid.className = 'copyable';
                let ssidLines = [];
                let idx = 1;
                for (let i = 0; i < ssidPairs.length; i += 2) {
                    const s = ssidPairs[i];
                    const p = ssidPairs[i + 1];
                    if (s && s !== '-' && s !== 'N/A') {
                        ssidLines.push(`SSID${idx}: ${s} (Pass: ${p || 'N/A'})`);
                        idx++;
                    }
                }
                if (isSuccess) {
                    setLines(tdSsid, ssidLines.length > 0 ? ssidLines : ['-']);
                } else {
                    setText(tdSsid, details[0] || 'Failed');
                }
                tr.appendChild(tdSsid);

                const tdAction = document.createElement('td');
                tdAction.style.display = 'flex';
                tdAction.style.gap = '6px';
                if (isSuccess && details[0] && details[0] !== '-' && details[0] !== 'None') {
                    const btnMac = document.createElement('button');
                    btnMac.className = 'btn btn-secondary btn-sm';
                    setText(btnMac, 'Copy MAC');
                    btnMac.onclick = function() {
                        copyMac(this, details[0]);
                    };
                    tdAction.appendChild(btnMac);
                }
                if (isSuccess && ssidPairs.length > 0) {
                    const btn = document.createElement('button');
                    btn.className = 'btn btn-secondary btn-sm';
                    setText(btn, 'Copy SSID');
                    btn.onclick = function() {
                        copySsids(this, ...ssidPairs);
                    };
                    tdAction.appendChild(btn);
                }
                if (tdAction.children.length === 0) {
                    tdAction.innerText = '-';
                }
                tr.appendChild(tdAction);
            } else if (action === 'add_mac') {
                const tdMac = document.createElement('td');
                tdMac.className = 'copyable';
                setLines(tdMac, isSuccess ? (details[0] || '-').split('\n') : ['-']);
                tr.appendChild(tdMac);

                const tdDetail = document.createElement('td');
                tdDetail.className = 'copyable';
                setText(tdDetail, isSuccess ? (details[1] || 'Added') : (details[0] || 'Failed'));
                tr.appendChild(tdDetail);

                const tdAction = document.createElement('td');
                if (isSuccess && details[0] && details[0] !== '-' && details[0] !== 'None') {
                    const btnMac = document.createElement('button');
                    btnMac.className = 'btn btn-secondary btn-sm';
                    setText(btnMac, 'Copy MAC');
                    btnMac.onclick = function() {
                        copyMac(this, details[0]);
                    };
                    tdAction.appendChild(btnMac);
                } else {
                    tdAction.innerText = '-';
                }
                tr.appendChild(tdAction);
            } else if (action === 'extract_data') {
                const tdFw = document.createElement('td');
                tdFw.className = 'copyable';
                if (isSuccess) tdFw.innerText = details[0] || '-';
                else setText(tdFw, details[0] || 'Failed');
                tr.appendChild(tdFw);

                const tdSn = document.createElement('td');
                tdSn.className = 'copyable';
                tdSn.innerText = isSuccess ? (details[1] || '-') : '-';
                tr.appendChild(tdSn);

                const tdMac = document.createElement('td');
                tdMac.className = 'copyable';
                tdMac.innerText = isSuccess ? (details[2] || '-') : '-';
                tr.appendChild(tdMac);

                const tdImei = document.createElement('td');
                tdImei.className = 'copyable';
                tdImei.innerText = isSuccess ? (details[3] || '-') : '-';
                tr.appendChild(tdImei);

                const tdIccid = document.createElement('td');
                tdIccid.className = 'copyable';
                tdIccid.innerText = isSuccess ? (details[4] || '-') : '-';
                tr.appendChild(tdIccid);

                const tdImsi = document.createElement('td');
                tdImsi.className = 'copyable';
                tdImsi.innerText = isSuccess ? (details[5] || '-') : '-';
                tr.appendChild(tdImsi);

                const tdOperator = document.createElement('td');
                tdOperator.className = 'copyable';
                tdOperator.innerText = isSuccess ? (details[6] || '-') : '-';
                tr.appendChild(tdOperator);

                const tdRssi = document.createElement('td');
                tdRssi.className = 'copyable';
                tdRssi.innerText = isSuccess ? (details[7] || '-') : '-';
                tr.appendChild(tdRssi);

                const tdRsrp = document.createElement('td');
                tdRsrp.className = 'copyable';
                tdRsrp.innerText = isSuccess ? (details[8] || '-') : '-';
                tr.appendChild(tdRsrp);

                const tdRsrq = document.createElement('td');
                tdRsrq.className = 'copyable';
                tdRsrq.innerText = isSuccess ? (details[9] || '-') : '-';
                tr.appendChild(tdRsrq);

                const tdSinr = document.createElement('td');
                tdSinr.className = 'copyable';
                tdSinr.innerText = isSuccess ? (details[10] || '-') : '-';
                tr.appendChild(tdSinr);

                const tdAction = document.createElement('td');
                tdAction.style.whiteSpace = 'nowrap';
                const btnGroup = document.createElement('div');
                btnGroup.style.display = 'inline-flex';
                btnGroup.style.gap = '6px';
                btnGroup.style.alignItems = 'center';

                const btnRetry = document.createElement('button');
                btnRetry.type = 'button';
                btnRetry.className = 'btn btn-secondary btn-sm';
                btnRetry.style.padding = '3px 8px';
                btnRetry.style.fontSize = 'var(--font-size-xs)';
                btnRetry.style.lineHeight = '1';
                setAttr(btnRetry, 'title', 'Retry extraction for ' + ip);
                btnRetry.innerHTML = '<svg class="ui-icon" width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" style="margin-right: 3px;"><polyline points="1 4 1 10 7 10"/><path d="M3.51 15a9 9 0 1 0 2.13-9.36L1 10"/></svg>Retry';
                btnRetry.onclick = function() {
                    retrySingleDevice(ip, this);
                };

                const btnReboot = document.createElement('button');
                btnReboot.type = 'button';
                btnReboot.className = 'btn btn-danger btn-sm';
                btnReboot.style.padding = '3px 8px';
                btnReboot.style.fontSize = 'var(--font-size-xs)';
                btnReboot.style.lineHeight = '1';
                setAttr(btnReboot, 'title', 'Reboot device ' + ip);
                btnReboot.innerHTML = '<svg class="ui-icon" width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" style="margin-right: 3px;"><path d="M18.36 6.64a9 9 0 1 1-12.73 0"/><line x1="12" y1="2" x2="12" y2="12"/></svg>Reboot';
                btnReboot.onclick = function() {
                    promptRebootDevice(ip, this);
                };

                translateMarkup(btnRetry);
                translateMarkup(btnReboot);
                btnGroup.appendChild(btnRetry);
                btnGroup.appendChild(btnReboot);
                tdAction.appendChild(btnGroup);
                tr.appendChild(tdAction);
            } else if (action === 'extract_data_ap') {
                const tdFw = document.createElement('td');
                tdFw.className = 'copyable';
                tdFw.innerText = isSuccess ? (details[0] || '-') : '-';
                tr.appendChild(tdFw);

                const tdSn = document.createElement('td');
                tdSn.className = 'copyable';
                tdSn.innerText = isSuccess ? (details[1] || '-') : '-';
                tr.appendChild(tdSn);

                const tdMac = document.createElement('td');
                tdMac.className = 'copyable';
                tdMac.innerText = isSuccess ? (details[2] || '-') : '-';
                tr.appendChild(tdMac);

                const ssidPairs = isSuccess ? details.slice(3) : [];
                const tdSsid = document.createElement('td');
                tdSsid.className = 'copyable';
                let ssidLines = [];
                let idx = 1;
                for (let i = 0; i < ssidPairs.length; i += 2) {
                    const s = ssidPairs[i];
                    const p = ssidPairs[i + 1];
                    if (s && s !== '-' && s !== 'N/A') {
                        ssidLines.push(`SSID${idx}: ${s} (Pass: ${p || 'N/A'})`);
                        idx++;
                    }
                }
                if (isSuccess) {
                    setLines(tdSsid, ssidLines.length > 0 ? ssidLines : ['-']);
                } else {
                    setText(tdSsid, details[0] || 'Failed');
                }
                tr.appendChild(tdSsid);

                const tdAction = document.createElement('td');
                if (isSuccess && ssidPairs.length > 0) {
                    const btn = document.createElement('button');
                    btn.className = 'btn btn-secondary btn-sm';
                    setText(btn, 'Copy SSID');
                    btn.onclick = function() {
                        copySsids(this, ...ssidPairs);
                    };
                    tdAction.appendChild(btn);
                } else {
                    tdAction.innerText = '-';
                }
                tr.appendChild(tdAction);
            } else if (action === 'bundle_check') {
                const tdSn = document.createElement('td');
                tdSn.className = 'copyable';
                tdSn.innerText = isSuccess ? (details[0] || '-') : '-';
                tr.appendChild(tdSn);

                const tdMac = document.createElement('td');
                tdMac.className = 'copyable';
                tdMac.innerText = isSuccess ? (details[1] || '-') : '-';
                tr.appendChild(tdMac);

                const tdPwd = document.createElement('td');
                tdPwd.className = 'copyable';
                if (isSuccess) tdPwd.innerText = details[2] || '-';
                else setText(tdPwd, details[0] || 'Failed');
                tr.appendChild(tdPwd);
            } else if (action === 'standardize') {
                const tdOld = document.createElement('td');
                tdOld.className = 'copyable';
                if (details.length > 1) tdOld.innerText = details[0] || '-';
                else setText(tdOld, details[0] || '-');
                tr.appendChild(tdOld);

                const tdNew = document.createElement('td');
                tdNew.className = 'copyable';
                tdNew.innerText = isSuccess ? (details[1] || '-') : '-';
                tr.appendChild(tdNew);

                const tdDetail = document.createElement('td');
                tdDetail.className = 'copyable';
                setText(tdDetail, isSuccess ? (details[2] || 'Standardized successfully') : (details[2] || details[0] || 'Failed'));
                tr.appendChild(tdDetail);
            } else if (action === 'update_firmware') {
                const tdPwd = document.createElement('td');
                tdPwd.className = 'copyable';
                // A single detail is a message, not a password.
                if (details.length > 1) tdPwd.innerText = details[0] || '-';
                else setText(tdPwd, details[0] || '-');
                tr.appendChild(tdPwd);

                const tdDetail = document.createElement('td');
                tdDetail.className = 'copyable';
                setText(tdDetail, isSuccess ? (details[1] || 'Updated') : (details[1] || details[0] || 'Failed'));
                tr.appendChild(tdDetail);
            } else if (action === 'backup_config') {
                const tdFile = document.createElement('td');
                tdFile.className = 'copyable';
                tdFile.innerText = isSuccess ? (details[0] || '-') : '-';
                tr.appendChild(tdFile);

                const tdFolder = document.createElement('td');
                tdFolder.className = 'copyable';
                tdFolder.innerText = isSuccess ? (details[1] || '-') : '-';
                tr.appendChild(tdFolder);

                const tdSize = document.createElement('td');
                tdSize.className = 'copyable';
                setText(tdSize, isSuccess ? (details[2] || '-') : (details[2] || details[0] || 'Failed'));
                tr.appendChild(tdSize);
            } else if (action === 'verify') {
                const tdPwd = document.createElement('td');
                tdPwd.className = 'copyable';
                tdPwd.innerText = isSuccess ? (details[0] || '-') : '-';
                tr.appendChild(tdPwd);

                const tdDetail = document.createElement('td');
                tdDetail.className = 'copyable';
                setText(tdDetail, isSuccess ? 'Verified successfully' : (details[0] || 'Failed'));
                tr.appendChild(tdDetail);
            } else {
                const tdDetail = document.createElement('td');
                tdDetail.className = 'copyable';
                setText(tdDetail, details[0] || (isSuccess ? 'Success' : 'Failed'));
                tr.appendChild(tdDetail);
            }
        }
        const reason = isSuccess ? '' : (details[details.length - 1] || 'Failed');
        setAttr(tr.children[2], 'title', reason);
        tr.toggleAttribute('data-identity-changed', reason.includes('Device identity changed'));
        // Some actions have no column for messages, so the cause goes into the first one, as in the Excel file.
        if (reason && tr.children[3] && ![...tr.children].slice(3).some(td => td.textContent.includes(t(reason)))) {
            setText(tr.children[3], reason);
        }
        if (activeFilter === 'success') {
            tr.style.display = isSuccess ? '' : 'none';
        } else if (activeFilter === 'failed') {
            tr.style.display = isSuccess ? 'none' : '';
        }
    }
    return ip;
}

function formatMacColon(raw) {
    const first = (raw || '').replace(/[\n\r]+/g, ' ').split(' ')[0].trim();
    if (!first || first === '-' || first.toUpperCase() === 'N/A' || first.toUpperCase() === 'NONE') {
        return '';
    }
    const hexOnly = first.replace(/[^0-9a-fA-F]/g, '').toUpperCase();
    if (hexOnly.length === 12) {
        return hexOnly.match(/.{2}/g).join(':');
    }
    return first.toUpperCase();
}

function csvEscape(val) {
    const str = String(val || '');
    if (/[",\r\n]/.test(str)) {
        return `"${str.replace(/"/g, '""')}"`;
    }
    return str;
}

function formatRmsDeviceName(rawIp, rowPort) {
    const hasPort = rawIp.includes(':');
    const port = (hasPort ? rawIp.split(':')[1] : (rowPort || '')).trim();
    const entry = bundlePorts.find(b => String(b.port) === port);
    return entry ? `xxx-${entry.name}` : 'xxx';
}

function exportRmsCsv() {
    const rows = document.querySelectorAll('#resultsBody tr[data-ip]');
    if (rows.length === 0) {
        alert(t('No device results available to export.'));
        return;
    }
    const csvLines = ['mac,serial,name,password_confirmation'];
    let count = 0;

    rows.forEach(r => {
        const ip = r.getAttribute('data-ip') || '';
        const info = deviceInfo.get(ip);
        if (r.getAttribute('data-status') !== 'Success' || !info) return;
        const name = formatRmsDeviceName(ip, r.getAttribute('data-port'));
        csvLines.push([formatMacColon(info.mac), info.serial, name, info.password].map(csvEscape).join(','));
        count++;
    });

    if (count === 0) {
        alert(t('No devices with Serial Number or MAC Address found in results to export for RMS.'));
        return;
    }

    const csvContent = csvLines.join('\r\n');
    const blob = new Blob([csvContent], { type: 'text/csv;charset=utf-8' });
    const url = URL.createObjectURL(blob);
    const a = document.createElement('a');
    a.href = url;
    const timestamp = new Date().toISOString().replace(/[:.]/g, '-').slice(0, 19);
    a.download = `teltonika_rms_import_${timestamp}.csv`;
    document.body.appendChild(a);
    a.click();
    document.body.removeChild(a);
    URL.revokeObjectURL(url);
}

async function openLatestExcel() {
    if (latestExcelFilename) await openResultFile(latestExcelFilename);
}
