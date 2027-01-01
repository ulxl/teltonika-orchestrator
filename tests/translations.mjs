// Checks that every text of the app has an Indonesian version. Run with: node tests/translations.mjs
import fs from 'node:fs';
import vm from 'node:vm';

const root = new URL('..', import.meta.url);
const read = path => fs.readFileSync(new URL(path, root), 'utf8').replace(/\r\n/g, '\n');
const files = (dir, type) => fs.readdirSync(new URL(dir, root)).filter(f => f.endsWith(type) && f !== 'main.rs').map(f => dir + f);

const page = vm.createContext({});
vm.runInContext(read('ui/lang-id.js') + read('ui/i18n.js') + `
    globalThis.INDONESIAN = INDONESIAN;
    globalThis.use = language => { currentLanguage = language; messagePatterns = compilePatterns(LANGUAGES[language]); };
    globalThis.t = t;
    globalThis.matches = text => messagePatterns.some(({ pattern }) => pattern.test(text));
    globalThis.translateLog = translateLog;`, page);

const problems = [];
const expect = (actual, wanted) => { if (actual !== wanted) problems.push(`expected "${wanted}"\n     got "${actual}"`); };

// Names and abbreviations that are the same in every language.
const SAME = /^(#|-|\d.*|v\d.*|admin|None|IP:Port|MAC|MACs|IMEI|ICCID|IMSI|RSSI|RSRP|RSRQ|SINR|SSIDs|Hilmy|English|Bahasa Indonesia|Teltonika|Orchestrator|Teltonika Orchestrator|Plus Jakarta Sans|AA:BB.*|<Workspace>.*|(UBUS|REST|REST Wi-Fi)? ?(HTTP|error) [\d ]+|[?()]+|[.\d]+s?%?)$/;

page.use('id');
const unknown = (where, text) => {
    const clean = text.replace(/\s+/g, ' ').trim();
    if (!clean || SAME.test(clean) || Object.hasOwn(page.INDONESIAN, text.trim()) || Object.hasOwn(page.INDONESIAN, clean)) return;
    if (!page.matches(text.trim())) problems.push(`${where}: no translation for "${clean}"`);
};

// Placeholders must survive the translation.
for (const [source, target] of Object.entries(page.INDONESIAN)) {
    const slots = text => [...new Set([...text.matchAll(/\{(\d)/g)].map(m => m[1]))].sort().join();
    if (slots(source) !== slots(target)) problems.push(`placeholders differ: "${source}"`);
}

// Markup: visible text and the attributes that are shown to the user.
const decode = text => text.replace(/&lt;/g, '<').replace(/&gt;/g, '>').replace(/&amp;/g, '&');
function checkMarkup(where, html) {
    const body = html.replace(/<(script|style|textarea|title)\b[\s\S]*?<\/\1>/g, tag => tag.match(/^<[^>]*>/)[0]);
    for (const [, text] of body.matchAll(/>([^<>]+)</g)) unknown(where, decode(text));
    for (const [, text] of body.matchAll(/\s(?:title|placeholder|aria-label)="([^"]*)"/g)) unknown(where, decode(text));
}
checkMarkup('ui/index.html', read('ui/index.html'));

// Page scripts: literals given to the translation helpers, and markup that is built there.
for (const file of files('ui/', '.js').filter(f => !/lang-|i18n/.test(f))) {
    for (const line of read(file).split('\n')) {
        for (const [, html] of line.matchAll(/innerHTML = ['`](.*)['`];/g)) checkMarkup(file, html.replace(/\$\{[^}]*\}/g, '7'));
        if (!/\b(t|setText|setAttr|textNode|setBadge|setEngineStatus|appendConsoleLog|new Error)\(/.test(line)) continue;
        for (const [, , text] of line.matchAll(/(['`])((?:\\.|(?!\1).)*)\1/g)) {
            const value = text.replace(/\$\{(?:[^{}]|\{[^}]*\})*\}/g, '7').replace(/\\n/g, '\n').replace(/\\(.)/g, '$1').replace(/^\[INFO\] /, '');
            if (/^[A-Z"].*[a-z]{2}/s.test(value)) unknown(file, /\s$/.test(value) && !Object.hasOwn(page.INDONESIAN, value.trim()) ? value + '7' : value.replace(/\($/, '(7)'));
        }
    }
}

// Messages of the app itself, which the page translates when it shows them.
const MESSAGE_LINE = /tx\.send|tx_stream\.send|failed\(|Err\(|conflict\(|error\(\d|map_err|no_answer\(|ok_or|errors\.push|details: vec!|record\(|write!\(f|MacPlan::Skip|seen = |NO_PASSWORD|succeeded\(target/;
const NOT_SHOWN = /^(\[UPDATE_(PROGRESS|CANCELLED|ERROR|SUCCESS|STATUS)\]|CANCEL_REQUESTED|RESULT:|DONE:|PROGRESS:|SCP_PROG:|https?:|cat |sysupgrade (-|\{)|sha256sum|\/|config|\{\}$|missing field)/;
for (const file of [...files('src/', '.rs'), ...files('src/teltonika/', '.rs')].filter(f => !/device_tests|excel|report/.test(f))) {
    for (const line of read(file).split(/#\[cfg\(test\)\]\nmod tests/)[0].split('\n')) {
        if (!MESSAGE_LINE.test(line)) continue;
        for (const [, text] of line.matchAll(/"((?:\\.|[^"\\])*)"/g)) {
            let value = text.replace(/\\(.)/g, '$1').replace(/^\[UPDATE_(SUCCESS|STATUS)\] |^LIVE:|^SCP_PROG:\{\}\|/, '');
            if (NOT_SHOWN.test(value) || !/[A-Za-z]{3,} |[a-z]{3,}: /.test(value)) continue;
            value = value.replace('password failed{}', 'password failed').replace(/\{[^{}]*\}/g, '7');
            if (/^\[[A-Z]+\] /.test(value)) {
                if (page.translateLog(value) === value && !/SN: 7/.test(value) && !/^\[\w+\] 7( 7)+\.?$/.test(value)) problems.push(`${file}: no translation for log "${value}"`);
            } else {
                unknown(file, value);
            }
        }
    }
}

// How the pieces work together.
expect(page.t('No answer during login (timed out)'), 'Perangkat nggak menjawab pas login (kelamaan nunggu)');
expect(page.t('restore command failed: exit code 1 bad file'), 'perintah restore gagal: kode error 1 bad file');
expect(page.translateLog('[ERROR] 10.0.0.1:8443 Wrong Password.'), '[ERROR] 10.0.0.1:8443 Password salah.');
expect(page.translateLog('[ERROR] router-1 Target port 443 unreachable. Skipping.'), '[ERROR] router-1 Port 443 nggak bisa dihubungi. Dilewati.');
expect(page.translateLog('[INFO] Working on 10.0.0.1...'), '[INFO] Lagi proses 10.0.0.1...');
expect(page.t('Updated 2 SSIDs, 1 already complete, 1 skipped (Guest: MAC filter is off)'), '2 SSID diupdate, 1 sudah lengkap, 1 dilewati (Guest: filter MAC mati)');
expect(page.t('Delete the schedule "Success"?'), 'Hapus jadwal "Success"?');
expect(page.t('Kantor Pusat 5G'), 'Kantor Pusat 5G');
page.use('en');
expect(page.t('Wrong Password'), 'Wrong Password');
expect(page.translateLog('[INFO] 10.0.0.1 Target is alive.'), '[INFO] 10.0.0.1 Target is alive.');

if (problems.length > 0) {
    console.error(problems.join('\n'));
    console.error(`\n${problems.length} problem(s). Add missing texts to ui/lang-id.js.`);
    process.exit(1);
}
console.log(`All texts are translated (${Object.keys(page.INDONESIAN).length} entries).`);
