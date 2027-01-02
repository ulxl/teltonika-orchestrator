// Scheduled operations.

const DAY_NAMES = ['Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun'];
let schedules = [];
let runningScheduleId = null;
let editingScheduleId = '';
let shownSchedules = '';

const field = id => document.getElementById(id);

async function postSchedule(path, body) {
    const res = await apiFetch('/api/schedules' + path, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(body)
    });
    if (!res.ok) throw new Error(await readError(res));
}

/** Runs all the time, so a scheduled operation is visible even when this window is closed. */
async function refreshSchedules() {
    try {
        const res = await apiFetch('/api/schedules');
        if (!res.ok) throw new Error(await readError(res));
        const data = await res.json();
        const wasRunning = runningScheduleId;
        schedules = data.schedules;
        runningScheduleId = data.running;
        if (runningScheduleId) {
            const current = schedules.find(s => s.id === runningScheduleId);
            setEngineStatus(`Scheduled: ${current ? current.name : t('running')}`, 'running');
        } else if (wasRunning && field('runBtn').style.display !== 'none') {
            setEngineStatus('Engine Ready', '');
        }
        // Drawn again only after a change, so a button never disappears during a click.
        const latest = JSON.stringify(data);
        if (latest !== shownSchedules) renderSchedules();
        shownSchedules = latest;
    } catch (e) {
        shownSchedules = '';
        setText(field('scheduleList'), e.message);
    }
}

function scheduleButton(text, style, action) {
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.className = `btn ${style} btn-sm`;
    setText(btn, text);
    btn.onclick = async () => {
        try {
            await action();
            await refreshSchedules();
        } catch (e) {
            alert(t(e.message));
        }
    };
    return btn;
}

function renderSchedules() {
    const list = field('scheduleList');
    list.innerHTML = '';
    if (schedules.length === 0) setText(list, 'No schedules yet.');
    for (const s of schedules) {
        const item = document.createElement('div');
        item.className = 'template-item';
        const info = document.createElement('div');
        info.className = 'template-item-info schedule-info';
        const name = document.createElement('span');
        name.className = 'template-item-name';
        name.textContent = s.enabled ? s.name : `${s.name} ${t('(off)')}`;
        const when = document.createElement('span');
        const action = field('scheduleAction').querySelector(`option[value="${s.action}"]`);
        const days = s.days.length === 7 ? t('Every day') : s.days.map(d => t(DAY_NAMES[d])).join(', ');
        when.textContent = `${action ? action.textContent : s.action} - ${days} ${t('at')} ${s.time}`;
        const last = document.createElement('span');
        last.textContent = s.id === runningScheduleId ? t('Running now...') : (s.last_run ? `${s.last_run}: ${t(s.last_result)}` : t('Has not run yet'));
        info.append(name, when, last);

        const actions = document.createElement('div');
        actions.className = 'schedule-actions';
        if (s.id === runningScheduleId) {
            actions.append(scheduleButton('Stop', 'btn-danger', () => apiFetch('/api/stop', { method: 'POST' })));
        } else {
            if (s.last_file) actions.append(scheduleButton('Report', 'btn-secondary', () => openResultFile(s.last_file)));
            actions.append(
                scheduleButton('Run Now', 'btn-secondary', () => postSchedule('/run', { id: s.id })),
                scheduleButton('Edit', 'btn-secondary', () => fillScheduleForm(s)),
                scheduleButton('Delete', 'btn-danger', async () => {
                    if (!confirm(t(`Delete the schedule "${s.name}"?`))) return;
                    await postSchedule('/delete', { id: s.id });
                    if (editingScheduleId === s.id) fillScheduleForm();
                })
            );
        }
        item.append(info, actions);
        list.append(item);
    }
}

/** Without a schedule, the form starts with the devices and login of the main page. */
function fillScheduleForm(s = null) {
    field('scheduleModal').removeAttribute('data-unsaved');
    editingScheduleId = s ? s.id : '';
    setText(field('scheduleFormTitle'), s ? `Edit "${s.name}"` : 'Add New Schedule');
    setText(field('scheduleSubmitBtn'), s ? 'Save Changes' : 'Add Schedule');
    field('cancelEditScheduleBtn').style.display = s ? 'inline-flex' : 'none';

    const template = field('scheduleTemplate');
    template.innerHTML = '';
    const names = currentTemplates.map(template => template.name);
    if (s && !names.includes(s.template)) names.push(s.template);
    for (const name of names) template.append(new Option(name, name));

    field('scheduleName').value = s ? s.name : '';
    field('scheduleAction').value = s ? s.action : 'backup_config';
    field('scheduleTime').value = s ? s.time : '02:00';
    template.value = s ? s.template : field('passwordTemplateSelect').value;
    field('scheduleUser').value = s ? s.username : 'admin';
    field('schedulePort').value = s ? s.port : getSavedRouterPort();
    field('scheduleTargets').value = s ? s.targets : readIpList().items.join('\n');
    field('scheduleEnabled').checked = s ? s.enabled : true;
    field('scheduleCatchUp').checked = s ? s.catch_up : true;
    const days = s ? s.days : [6];
    document.querySelectorAll('#scheduleDays input').forEach(box => { box.checked = days.includes(Number(box.value)); });
}

/** A new schedule for access points needs the port of the access points. */
function onScheduleActionChange() {
    const isAp = ['check_wifi', 'extract_data_ap'].includes(field('scheduleAction').value);
    if (!editingScheduleId) field('schedulePort').value = isAp ? getSavedApPort() : getSavedRouterPort();
}

async function saveSchedule() {
    const targets = field('scheduleTargets').value.split(/[\n,;]+/).map(t => t.trim()).filter(Boolean);
    if (field('scheduleAction').value !== 'bundle_check' && !confirmPlainHttp(targets.map(x => x.replace(/^https?:\/\//, '').replace(/\/+$/, '')), field('schedulePort').value)) return;
    try {
        await postSchedule('', {
            id: editingScheduleId,
            name: field('scheduleName').value.trim(),
            enabled: field('scheduleEnabled').checked,
            action: field('scheduleAction').value,
            targets: targets.join('\n'),
            template: field('scheduleTemplate').value,
            username: field('scheduleUser').value.trim(),
            port: field('schedulePort').value.trim(),
            days: [...document.querySelectorAll('#scheduleDays input:checked')].map(box => Number(box.value)),
            time: field('scheduleTime').value,
            catch_up: field('scheduleCatchUp').checked
        });
        fillScheduleForm();
        await refreshSchedules();
    } catch (e) {
        alert(t('The schedule was not saved. ' + e.message));
    }
}

function openScheduleModal() {
    fillScheduleForm();
    refreshSchedules();
    field('scheduleModal').style.display = 'flex';
}

function closeScheduleModal() {
    field('scheduleModal').style.display = 'none';
}
