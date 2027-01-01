// Reads the device list.

/** Same rules as `parse_target` in src/targets.rs. Returns null when the text is not a device address. */
function parseTarget(text) {
    const clean = text.trim().replace(/^https?:\/\//, '').replace(/\/+$/, '');
    const match = clean.match(/^([A-Za-z0-9.-]+)(?::(\d+))?$/);
    if (!match) return null;
    const [, host, port] = match;
    if (port !== undefined && (Number(port) < 1 || Number(port) > 65535)) return null;
    const labels = host.split('.');
    const valid = /^[\d.]+$/.test(host)
        ? labels.length === 4 && labels.every(l => /^(0|[1-9]\d{0,2})$/.test(l) && Number(l) <= 255)
        : host.length <= 253 && labels.every(l => l && !l.startsWith('-') && !l.endsWith('-'));
    if (!valid) return null;
    return { host, port: port === undefined ? null : Number(port) };
}

function isBundleAction() {
    return ['bundle_check', 'reconnect_rms_bundle'].includes(document.getElementById('action').value);
}

/** Splits the device list into usable targets, repeated ones and texts that are not an address. */
function readIpList() {
    const defaultPort = document.getElementById('port').value.trim();
    const bundle = isBundleAction();
    const seen = new Set();
    const list = { items: [], duplicates: [], invalid: [] };
    for (const text of document.getElementById('ips').value.split(/[\n,;]+/).map(t => t.trim()).filter(Boolean)) {
        const target = parseTarget(text);
        if (!target) {
            list.invalid.push(text);
            continue;
        }
        const key = target.host.toLowerCase() + (bundle ? '' : `:${target.port || defaultPort}`);
        if (seen.has(key)) {
            list.duplicates.push(text);
            continue;
        }
        seen.add(key);
        list.items.push(target.port && !bundle ? `${target.host}:${target.port}` : target.host);
    }
    return list;
}

function updateIpStats() {
    const { items, duplicates, invalid } = readIpList();
    const parts = [t(`${items.length} valid`)];
    if (duplicates.length) parts.push(t(`${duplicates.length} duplicate`));
    if (invalid.length) parts.push(t(`${invalid.length} invalid`));
    const counter = document.getElementById('ipCounter');
    counter.innerText = parts.join(', ');
    counter.classList.toggle('has-invalid', invalid.length > 0);
    counter.title = [
        invalid.length ? t(`Not an address: ${invalid.slice(0, 10).join(', ')}`) : '',
        duplicates.length ? t(`Runs once: ${duplicates.slice(0, 10).join(', ')}`) : ''
    ].filter(Boolean).join('\n');
}

/** Puts one address on each line. Duplicates are removed, invalid texts stay so they can be corrected. */
async function pasteAndCleanIps() {
    const box = document.getElementById('ips');
    try {
        const text = (await navigator.clipboard.readText()).trim();
        if (text) box.value = text.split(/[\n,; \t]+/).map(t => t.trim()).filter(Boolean).join('\n');
    } catch (_) {}
    const { items, invalid } = readIpList();
    box.value = [...items, ...invalid].join('\n');
    updateIpStats();
}
