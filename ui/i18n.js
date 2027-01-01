// Display language. English is the source text everywhere, other languages are looked up at display time.

const LANGUAGES = { en: {}, id: INDONESIAN };
let currentLanguage = 'en';
let messagePatterns = [];

/**
 * Keys may hold placeholders. {0} keeps the text as it is, {0:t} translates it too,
 * and {0:list} translates each reason of a list such as "Guest: MAC filter is off; Office: ...".
 */
function compilePatterns(dictionary) {
    const sources = Object.entries(dictionary).filter(([source]) => /\{\d/.test(source));
    // A pattern that begins with a placeholder matches many texts, so it is tried last.
    sources.sort(([a], [b]) => a.startsWith('{') - b.startsWith('{'));
    return sources.map(([source, target]) => {
        const kinds = [];
        const pattern = source.split(/(\{\d(?::\w+)?\})/).map(part => {
            const slot = part.match(/^\{(\d)(?::(\w+))?\}$/);
            if (!slot) return part.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
            kinds[slot[1]] = slot[2] || '';
            return '(.*?)';
        }).join('');
        return { pattern: new RegExp(`^${pattern}$`, 's'), kinds, target };
    });
}

function translateList(text) {
    return text.split('; ').map(entry => {
        if (t(entry) !== entry) return t(entry);
        const [, label, reason] = entry.match(/^(.*?: )?(.*)$/s);
        return (label || '') + t(reason);
    }).join('; ');
}

/** Returns the text in the chosen language. Unknown texts, such as device data, are returned unchanged. */
function t(text) {
    const dictionary = LANGUAGES[currentLanguage];
    const [, before, core, after] = String(text).match(/^(\s*)(.*?)(\s*)$/s);
    if (Object.hasOwn(dictionary, core)) return before + dictionary[core] + after;
    for (const { pattern, kinds, target } of messagePatterns) {
        const match = core.match(pattern);
        if (!match) continue;
        const values = match.slice(1).map((value, i) => kinds[i] === 't' ? t(value) : kinds[i] === 'list' ? translateList(value) : value);
        return before + target.replace(/\{(\d)\}/g, (_, i) => values[i]) + after;
    }
    return String(text);
}

/** Log lines are "[LEVEL] device message". The level and the device stay as they are. */
function translateLog(line) {
    const [, level, message] = line.match(/^((?:\[[A-Z]+\] )?)(.*)$/s);
    const [, device, rest] = message.match(/^(\S+ )?(.*)$/s);
    for (const [kept, text] of [[device || '', rest], ['', message]]) {
        const translated = t(text);
        if (translated !== text) return level + kept + translated;
        // Results are logged as a sentence, but shown in the table without the full stop.
        const withoutStop = t(text.replace(/\.$/, ''));
        if (text.endsWith('.') && withoutStop + '.' !== text) return level + kept + withoutStop + '.';
    }
    return line;
}

// Translated texts remember their source, so the language can change without loading the page again.

function textNode(source) {
    const node = document.createTextNode(t(source));
    node.i18nSource = source;
    return node;
}

function setText(el, source) {
    el.replaceChildren(textNode(source));
}

function setAttr(el, name, source) {
    el.i18nAttrs = { ...el.i18nAttrs, [name]: source };
    el.setAttribute(name, t(source));
}

function textNodes(root) {
    const nodes = [];
    const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
    while (walker.nextNode()) nodes.push(walker.currentNode);
    return nodes;
}

/** Translates markup that comes from this app. Never use it on device data. */
function translateMarkup(root) {
    for (const node of textNodes(root)) {
        if (node.i18nSource !== undefined || !node.textContent.trim() || node.parentElement.closest('script, style, textarea')) continue;
        node.i18nSource = node.textContent.replace(/\s+/g, ' ');
        node.textContent = t(node.i18nSource);
    }
    for (const name of ['title', 'placeholder', 'aria-label']) {
        root.querySelectorAll(`[${name}]`).forEach(el => {
            if (!el.i18nAttrs || !(name in el.i18nAttrs)) setAttr(el, name, el.getAttribute(name));
        });
    }
}

function setLanguage(language) {
    currentLanguage = Object.hasOwn(LANGUAGES, language) ? language : 'en';
    messagePatterns = compilePatterns(LANGUAGES[currentLanguage]);
    document.documentElement.lang = currentLanguage;
    for (const node of textNodes(document.body)) {
        if (node.i18nSource !== undefined) node.textContent = t(node.i18nSource);
    }
    document.querySelectorAll('*').forEach(el => {
        for (const [name, source] of Object.entries(el.i18nAttrs || {})) el.setAttribute(name, t(source));
    });
}
