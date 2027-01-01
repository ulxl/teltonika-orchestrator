// Results of past operations, read from the Excel files in the results folder.

let historyShown = 0;

async function readJson(path) {
    const res = await apiFetch(path);
    if (!res.ok) throw new Error(await readError(res));
    return res.json();
}

async function openResultFile(file) {
    try {
        const res = await apiFetch(`/api/open/${encodeURIComponent(file)}`);
        if (!res.ok) throw new Error(await readError(res));
    } catch (e) {
        alert(t(e.message));
    }
}

/** English name of an action, taken from the action list of the main page. */
function actionLabel(action) {
    const option = action && document.querySelector(`#action option[value="${CSS.escape(action)}"]`);
    return option ? option.firstChild.i18nSource : 'Older result';
}

function historyButton(text, action) {
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.className = 'btn btn-secondary btn-sm';
    setText(btn, text);
    btn.onclick = action;
    return btn;
}

function historyItem(entry) {
    const item = document.createElement('div');
    item.className = 'template-item';
    const info = document.createElement('div');
    info.className = 'template-item-info schedule-info';
    const name = document.createElement('span');
    name.className = 'template-item-name';
    setText(name, actionLabel(entry.action));
    const when = document.createElement('span');
    when.textContent = entry.time;
    const outcome = document.createElement('span');
    setText(outcome, entry.readable ? `${entry.success} of ${entry.total} succeeded` : 'This file cannot be read.');
    if (entry.failed > 0) outcome.style.color = 'var(--badge-danger-text)';
    info.append(name, when, outcome);

    const actions = document.createElement('div');
    actions.className = 'schedule-actions';
    if (entry.readable) actions.append(historyButton('View', () => showPastResult(entry)));
    actions.append(historyButton('Open Excel', () => openResultFile(entry.file)));
    item.append(info, actions);
    return item;
}

async function loadHistory(more = false) {
    const list = field('historyList');
    const moreBtn = field('historyMoreBtn');
    moreBtn.disabled = true;
    try {
        if (!more) {
            historyShown = 0;
            setText(list, 'Loading...');
        }
        const page = await readJson(`/api/history?skip=${historyShown}`);
        if (!more) list.replaceChildren();
        list.append(...page.entries.map(historyItem));
        historyShown += page.entries.length;
        if (page.total === 0) setText(list, 'No results yet.');
        setText(field('historyCount'), `${historyShown} of ${page.total} results`);
        moreBtn.style.display = historyShown < page.total ? 'inline-flex' : 'none';
    } catch (e) {
        if (more) alert(t(e.message));
        else setText(list, e.message);
    } finally {
        moreBtn.disabled = false;
    }
}

async function showPastResult(entry) {
    try {
        const report = await readJson(`/api/history/${encodeURIComponent(entry.file)}`);
        const head = document.createElement('tr');
        for (const title of ['#', ...report.headers]) {
            const th = document.createElement('th');
            setText(th, title);
            head.append(th);
        }
        const rows = report.rows.map((cells, index) => {
            const tr = document.createElement('tr');
            const failed = (cells[1] || '').startsWith('Failed');
            [String(index + 1), ...cells].forEach((text, i) => {
                const td = document.createElement('td');
                // Messages of the app are translated. Everything else is device data.
                const isMessage = i === 2 || ['Details', 'RMS State'].includes(report.headers[i - 1]) || (failed && i === 3);
                if (i === 2) setBadge(td, failed ? 'badge-danger' : text.startsWith('Success') ? 'badge-success' : 'badge-pending', text);
                else if (isMessage) setText(td, text);
                else td.textContent = text;
                tr.append(td);
            });
            return tr;
        });
        field('historyHead').replaceChildren(head);
        field('historyRows').replaceChildren(...rows);
        setText(field('historyAction'), actionLabel(report.action));
        field('historyTime').textContent = entry.time;
        field('historyOpenBtn').onclick = () => openResultFile(entry.file);
        showHistoryDetail(true);
    } catch (e) {
        alert(t(e.message));
    }
}

function showHistoryDetail(shown) {
    field('historyDetail').style.display = shown ? 'flex' : 'none';
    field('historyOverview').style.display = shown ? 'none' : 'flex';
}

function openHistoryModal() {
    showHistoryDetail(false);
    field('historyModal').style.display = 'flex';
    loadHistory();
}

function closeHistoryModal() {
    field('historyModal').style.display = 'none';
}
