// Password templates.

async function loadTemplates() {
    try {
        const res = await apiFetch('/api/templates');
        if (res.ok) {
            const data = await res.json();
            currentTemplates = data.templates || [];
            configLoaded = true;
            if (data.workspace_dir) {
                currentWorkspaceDir = data.workspace_dir;
                const wsInput = document.getElementById('settingsWorkspaceDir');
                if (wsInput) wsInput.value = currentWorkspaceDir;
                try {
                    localStorage.setItem('teltonika_workspace_dir', currentWorkspaceDir);
                } catch (_) {}
            }
            if (data.results_dir) {
                currentResultsDir = data.results_dir;
                try {
                    localStorage.setItem('teltonika_results_dir', currentResultsDir);
                } catch (_) {}
            }
            if (data.language) {
                changeLanguage(data.language, false);
            }
            if (data.theme) {
                changeDefaultTheme(data.theme, false);
            }
            if (data.font_family) {
                changeFontFamily(data.font_family, false);
            }
            if (data.font_size) {
                changeFontSize(data.font_size, false);
            }
            if (data.default_workers) {
                document.getElementById('workers').value = data.default_workers;
                const swInput = document.getElementById('settingsDefaultWorkers');
                if (swInput) swInput.value = data.default_workers;
                try {
                    localStorage.setItem('teltonika_default_workers', data.default_workers);
                } catch (_) {}
            }
            if (data.default_router_port) {
                const el = document.getElementById('settingsRouterPort');
                if (el) el.value = data.default_router_port;
                try { localStorage.setItem('teltonika_default_router_port', data.default_router_port); } catch (_) {}
            }
            if (data.default_ap_port) {
                const el = document.getElementById('settingsApPort');
                if (el) el.value = data.default_ap_port;
                try { localStorage.setItem('teltonika_default_ap_port', data.default_ap_port); } catch (_) {}
            }
            keepResults = data.keep_results || 0;
            showKeepResults();
            if (Array.isArray(data.bundle_ports) && data.bundle_ports.length > 0) bundlePorts = data.bundle_ports;
            showBundlePorts();
            if (data.standard_passwords && Array.isArray(data.standard_passwords) && data.standard_passwords.length > 0) {
                currentStandardPasswords = data.standard_passwords;
                const stdInput = document.getElementById('standardPasswordInput');
                if (stdInput) stdInput.value = currentStandardPasswords.join(', ');
            }
            const isAP = document.getElementById('tabAP').classList.contains('active');
            const portInput = document.getElementById('port');
            if (portInput) {
                portInput.value = isAP ? getSavedApPort() : getSavedRouterPort();
            }
            renderTemplateSelect(data.active_template);
            if (data.is_first_run) {
                const wsInput = document.getElementById('firstRunWorkspaceDir');
                if (wsInput) wsInput.value = data.suggested_workspace_dir || '';
                const modal = document.getElementById('firstRunModal');
                if (modal) modal.style.display = 'flex';
            }
            if (data.notice) alert(data.notice.split('\n\n').map(t).join('\n\n'));
        } else {
            throw new Error(await readError(res));
        }
    } catch (e) {
        alert(t('Settings could not be loaded, so changes will not be saved. Restart the app to try again.\n\n' + e.message));
    }
}

function renderTemplateSelect(activeName) {
    const sel = document.getElementById('passwordTemplateSelect');
    if (!sel) return;
    sel.innerHTML = '';
    for (const template of currentTemplates) {
        const opt = document.createElement('option');
        opt.value = template.name;
        opt.innerText = template.name;
        sel.appendChild(opt);
    }
    if (activeName && currentTemplates.some(t => t.name === activeName)) {
        sel.value = activeName;
    } else if (currentTemplates.length > 0) {
        sel.value = currentTemplates[0].name;
    }
    onTemplateSelect();
}

function onTemplateSelect() {
    const sel = document.getElementById('passwordTemplateSelect');
    const pwdInput = document.getElementById('passwords');
    if (!sel || !pwdInput) return;
    const chosen = currentTemplates.find(t => t.name === sel.value);
    setText(document.getElementById('editTemplatesBtn'), (chosen || currentTemplates[0])?.passwords.length > 0 ? 'Edit' : 'Add Password');
    if (chosen) {
        pwdInput.value = chosen.passwords.join(', ');
    } else if (currentTemplates.length > 0) {
        sel.value = currentTemplates[0].name;
        pwdInput.value = currentTemplates[0].passwords.join(', ');
    } else {
        pwdInput.value = '';
    }
}

function noPasswordsSaved() {
    return currentTemplates.every(template => template.passwords.length === 0);
}

function openTemplateModal() {
    renderTemplateList();
    document.getElementById('templateModal').style.display = 'flex';
    // A template without passwords cannot be used, so the form is ready to fill it.
    const selected = currentTemplates.find(template => template.name === document.getElementById('passwordTemplateSelect').value);
    if (selected && selected.passwords.length === 0) editTemplate(selected.name);
}

function renderTemplateList() {
    const list = document.getElementById('templateList');
    if (!list) return;
    list.innerHTML = '';
    for (const template of currentTemplates) {
        const item = document.createElement('div');
        item.className = 'template-item';

        const info = document.createElement('div');
        info.className = 'template-item-info';

        const nameSpan = document.createElement('span');
        nameSpan.className = 'template-item-name';
        nameSpan.textContent = template.name;

        const countSpan = document.createElement('span');
        countSpan.className = 'template-item-count';
        setText(countSpan, template.passwords.length > 0 ? `Passwords: ${template.passwords.length}` : 'No password yet');

        info.appendChild(nameSpan);
        info.appendChild(countSpan);

        const actions = document.createElement('div');
        actions.style.display = 'flex';
        actions.style.gap = '6px';
        actions.style.alignItems = 'center';

        const editBtn = document.createElement('button');
        editBtn.type = 'button';
        editBtn.className = 'btn btn-secondary btn-sm';
        setText(editBtn, 'Edit');
        editBtn.onclick = () => editTemplate(template.name);

        const delBtn = document.createElement('button');
        delBtn.type = 'button';
        delBtn.className = 'btn btn-danger btn-sm';
        setText(delBtn, 'Delete');
        delBtn.onclick = () => deleteTemplate(template.name);

        actions.appendChild(editBtn);
        actions.appendChild(delBtn);

        item.appendChild(info);
        item.appendChild(actions);
        list.appendChild(item);
    }
    const pwInput = document.getElementById('newTemplatePasswords');
    if (pwInput) pwInput.type = 'password';
    const eyeBtn = document.getElementById('toggleNewTemplatePasswordsBtn');
    if (eyeBtn) {
        eyeBtn.innerHTML = '<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M1 12s4-8 11-8 11 8 11 8-4 8-11 8-11-8-11-8z"/><circle cx="12" cy="12" r="3"/></svg>';
    }
}

function closeTemplateModal() {
    cancelTemplateEdit();
    const pwInput = document.getElementById('newTemplatePasswords');
    if (pwInput) pwInput.type = 'password';
    const eyeBtn = document.getElementById('toggleNewTemplatePasswordsBtn');
    if (eyeBtn) {
        eyeBtn.innerHTML = '<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M1 12s4-8 11-8 11 8 11 8-4 8-11 8-11-8-11-8z"/><circle cx="12" cy="12" r="3"/></svg>';
    }
    document.getElementById('templateModal').style.display = 'none';
}

function editTemplate(name) {
    const template = currentTemplates.find(item => item.name === name);
    if (!template) return;
    editingTemplateName = template.name;
    document.getElementById('newTemplateName').value = template.name;
    const pwInput = document.getElementById('newTemplatePasswords');
    if (pwInput) {
        pwInput.value = template.passwords.join(', ');
        pwInput.type = 'password';
        pwInput.focus();
    }
    const eyeBtn = document.getElementById('toggleNewTemplatePasswordsBtn');
    if (eyeBtn) {
        eyeBtn.innerHTML = '<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M1 12s4-8 11-8 11 8 11 8-4 8-11 8-11-8-11-8z"/><circle cx="12" cy="12" r="3"/></svg>';
    }
    const title = document.getElementById('templateFormTitle');
    if (title) setText(title, `Edit Template: ${template.name}`);
    const submitBtn = document.getElementById('templateSubmitBtn');
    if (submitBtn) setText(submitBtn, 'Save Changes');
    const cancelBtn = document.getElementById('cancelEditTemplateBtn');
    if (cancelBtn) cancelBtn.style.display = 'inline-block';
}

function cancelTemplateEdit() {
    document.getElementById('templateModal').removeAttribute('data-unsaved');
    editingTemplateName = null;
    const nameInput = document.getElementById('newTemplateName');
    if (nameInput) nameInput.value = '';
    const pwInput = document.getElementById('newTemplatePasswords');
    if (pwInput) {
        pwInput.value = '';
        pwInput.type = 'password';
    }
    const eyeBtn = document.getElementById('toggleNewTemplatePasswordsBtn');
    if (eyeBtn) {
        eyeBtn.innerHTML = '<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M1 12s4-8 11-8 11 8 11 8-4 8-11 8-11-8-11-8z"/><circle cx="12" cy="12" r="3"/></svg>';
    }
    const title = document.getElementById('templateFormTitle');
    if (title) setText(title, 'Add New Template');
    const submitBtn = document.getElementById('templateSubmitBtn');
    if (submitBtn) setText(submitBtn, 'Add Template');
    const cancelBtn = document.getElementById('cancelEditTemplateBtn');
    if (cancelBtn) cancelBtn.style.display = 'none';
}

async function saveOrUpdateTemplate() {
    const name = document.getElementById('newTemplateName').value.trim();
    const passwords = document.getElementById('newTemplatePasswords').value.split(',').map(p => p.trim()).filter(Boolean);
    if (!name) {
        alert(t('Enter a name for the template first.'));
        document.getElementById('newTemplateName').focus();
        return;
    }
    if (passwords.length === 0) {
        alert(t('Enter at least one device password first.'));
        document.getElementById('newTemplatePasswords').focus();
        return;
    }
    const sameName = currentTemplates.find(t => t.name === name);
    if (sameName && name !== editingTemplateName && sameName.passwords.length > 0) {
        alert(t(`A template named "${name}" already exists. Use another name, or click Edit next to it.`));
        document.getElementById('newTemplateName').focus();
        return;
    }
    const isFirst = noPasswordsSaved();
    // A template that was still empty is replaced by the one that takes its name.
    if (sameName && name !== editingTemplateName) currentTemplates = currentTemplates.filter(t => t !== sameName);

    if (editingTemplateName) {
        const idx = currentTemplates.findIndex(t => t.name === editingTemplateName);
        if (idx !== -1) {
            currentTemplates[idx] = { name, passwords };
        } else {
            currentTemplates.push({ name, passwords });
        }
        cancelTemplateEdit();
    } else {
        currentTemplates.push({ name, passwords });
        document.getElementById('newTemplateName').value = '';
        document.getElementById('newTemplatePasswords').value = '';
        document.getElementById('templateModal').removeAttribute('data-unsaved');
    }

    // The selection is stored too, so it must change before saving.
    renderTemplateSelect(name);
    await saveTemplates();
    if (isFirst) closeTemplateModal();
    else renderTemplateList();
}

async function addNewTemplate() {
    await saveOrUpdateTemplate();
}

async function deleteTemplate(name) {
    if (!confirm(t(`Are you sure you want to delete template "${name}"?`))) {
        return;
    }
    if (editingTemplateName === name) {
        cancelTemplateEdit();
    }
    currentTemplates = currentTemplates.filter(t => t.name !== name);
    const selected = document.getElementById('passwordTemplateSelect').value;
    renderTemplateSelect(selected);
    await saveTemplates();
    renderTemplateList();
}

async function saveTemplates() {
    await saveCurrentConfig();
}
