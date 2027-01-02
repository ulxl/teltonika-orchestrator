// In-app updates and release notes.

function appendInlineMarkdown(el, text) {
    for (const part of text.split(/(\*\*[^*]+\*\*|`[^`]+`|\[[^\]]+\]\([^)\s]+\))/)) {
        const link = part.match(/^\[([^\]]+)\]\([^)\s]+\)$/);
        if (/^\*\*[^*]+\*\*$/.test(part)) {
            const bold = document.createElement('strong');
            bold.textContent = part.slice(2, -2);
            el.appendChild(bold);
        } else if (/^`[^`]+`$/.test(part)) {
            const code = document.createElement('code');
            code.textContent = part.slice(1, -1);
            el.appendChild(code);
        } else if (part) {
            el.appendChild(document.createTextNode(link ? link[1] : part));
        }
    }
}

// Covers the Markdown used in release notes: headings, lists, bold, code and links. Never parses HTML.
function renderReleaseNotes(el, markdown) {
    el.replaceChildren();
    let list = null;
    for (const raw of markdown.split(/\r?\n/)) {
        const line = raw.trim();
        const heading = line.match(/^#{1,6}\s+(.*)$/);
        const item = line.match(/^[-*+]\s+(.*)$/);
        if (!item) list = null;
        if (!line || /^(-{3,}|\*{3,})$/.test(line)) continue;
        if (item && !list) {
            list = document.createElement('ul');
            el.appendChild(list);
        }
        const block = document.createElement(item ? 'li' : heading ? 'h4' : 'p');
        appendInlineMarkdown(block, item ? item[1] : heading ? heading[1] : line);
        (item ? list : el).appendChild(block);
    }
}

async function checkForAppUpdate(silent = false) {
    const btn = document.getElementById('btnCheckUpdate');
    const banner = document.getElementById('updateStatusBanner');
    const bannerText = document.getElementById('updateBannerText');
    const notesText = document.getElementById('updateNotesText');
    const installBtn = document.getElementById('btnInstallUpdate');

    if (btn) {
        btn.disabled = true;
        setText(btn, 'Checking...');
    }

    try {
        const res = await apiFetch('/api/check-update');
        if (!res.ok) {
            const reason = (await res.json().catch(() => ({}))).message || `Update check failed (HTTP ${res.status}).`;
            if (!silent) {
                if (banner) {
                    banner.style.display = 'flex';
                    banner.style.background = 'rgba(239, 68, 68, 0.08)';
                    banner.style.borderColor = 'rgba(239, 68, 68, 0.25)';
                }
                if (bannerText) {
                    bannerText.style.color = '#ef4444';
                    setText(bannerText, reason);
                }
                if (installBtn) installBtn.style.display = 'none';
                if (notesText) notesText.innerText = '';
            }
            return;
        }

        const data = await res.json();
        document.getElementById('updateNoticeBtn').style.display = data.update_available ? 'inline-flex' : 'none';
        if (data.update_available) {
            setText(document.getElementById('updateNoticeText'), 'New version: ' + data.latest_version);
            if (banner) {
                banner.style.display = 'flex';
                banner.style.background = 'rgba(59, 130, 246, 0.08)';
                banner.style.borderColor = 'rgba(59, 130, 246, 0.25)';
            }
            if (bannerText) {
                bannerText.style.color = 'var(--accent-primary)';
                setText(bannerText, 'Update Available: ' + data.latest_version);
            }
            if (notesText) {
                renderReleaseNotes(notesText, data.release_notes || t('No release notes provided.'));
            }
            if (installBtn) {
                installBtn.style.display = 'inline-block';
                installBtn.disabled = false;
                setText(installBtn, 'Update to ' + data.latest_version);
            }
        } else {
            if (!silent) {
                if (banner) {
                    banner.style.display = 'flex';
                    banner.style.background = 'rgba(34, 197, 94, 0.08)';
                    banner.style.borderColor = 'rgba(34, 197, 94, 0.25)';
                }
                if (bannerText) {
                    bannerText.style.color = '#16a34a';
                    setText(bannerText, 'You are on the latest version (' + data.current_version + ')');
                }
                if (installBtn) installBtn.style.display = 'none';
                if (notesText) notesText.innerText = '';
                setTimeout(() => {
                    if (banner && installBtn && installBtn.style.display === 'none') {
                        banner.style.display = 'none';
                    }
                }, 3500);
            }
        }
    } catch (e) {
        if (!silent) {
            if (banner) {
                banner.style.display = 'flex';
                banner.style.background = 'rgba(239, 68, 68, 0.08)';
                banner.style.borderColor = 'rgba(239, 68, 68, 0.25)';
            }
            if (bannerText) {
                bannerText.style.color = '#ef4444';
                setText(bannerText, 'Error checking for updates: ' + e.message);
            }
            if (installBtn) installBtn.style.display = 'none';
            if (notesText) notesText.innerText = '';
            setTimeout(() => {
                if (banner && installBtn && installBtn.style.display === 'none') {
                    banner.style.display = 'none';
                }
            }, 3500);
        }
    } finally {
        if (btn) {
            btn.disabled = false;
            setText(btn, 'Check for Updates');
        }
    }
}

/** Shows the release notes and the update button. Nothing is installed before the user clicks it. */
function showAppUpdate() {
    openSettingsModal();
    document.getElementById('updateStatusBanner').scrollIntoView({ block: 'center' });
}

function setUpdateRunning(running) {
    document.getElementById('btnInstallUpdate').style.display = running ? 'none' : 'inline-block';
    document.getElementById('btnCheckUpdate').disabled = running;
    document.getElementById('updateProgressContainer').style.display = running ? 'flex' : 'none';
    const cancelBtn = document.getElementById('btnCancelUpdate');
    cancelBtn.style.display = running ? 'inline-block' : 'none';
    cancelBtn.disabled = false;
    setText(cancelBtn, 'Cancel');
    setText(document.getElementById('updateProgressLabel'), 'Downloading...');
    document.getElementById('updateProgressPercent').innerText = '0%';
    document.getElementById('updateProgressBar').style.width = '0%';
}

async function installAppUpdate() {
    setUpdateRunning(true);
    try {
        await startLogStream();
        const res = await apiFetch('/api/apply-update', { method: 'POST' });
        if (!res.ok) {
            const err = await res.json().catch(() => ({}));
            throw new Error(err.message || `HTTP ${res.status}`);
        }
    } catch (e) {
        setUpdateRunning(false);
        alert(t('Update not started: ' + e.message));
    }
}

async function cancelAppUpdate() {
    const cancelBtn = document.getElementById('btnCancelUpdate');
    cancelBtn.disabled = true;
    setText(cancelBtn, 'Cancelling...');
    // The stream reports the result. A refusal means the installation has already begun.
    await apiFetch('/api/cancel-update', { method: 'POST' }).catch(() => {});
}
