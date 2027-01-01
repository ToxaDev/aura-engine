// The interface's languages (Anton 9.12.2026).
//
// One dictionary per language in locales/<code>.js, a plain object of keys to
// words; English (locales/en.js) is the source and the fallback: a key the
// chosen language lacks shows in English, a key English lacks shows as
// itself and is reported once to the console log. The pages ask for words by
// key, `t('rack.declip')`, `t('queue.count', { count: 5 })`, and mark static
// HTML with data-i18n attributes (translateDom).
//
// The choice is kept in localStorage ('auraLang': 'auto' or a code). 'auto'
// takes the system's language when there is a dictionary for it, English
// otherwise. A change reloads the page: the words are taken once, as the
// page is built (the player plays on in the engine, which gets the same
// settings again and keeps its chain). Another window of the app hears the
// change through the storage event and reloads too.
//
// The dictionary is loaded before any module that imports this one runs
// (top-level await), so a word asked for at a module's top is already there.
//
// Formats (i18next JSON v4, so translation tools read the files as they are):
//   plurals  key_one, key_few, key_many, key_other … (Intl.PluralRules), chosen by vars.count
//   values   {{name}} in the words, filled from vars

import EN from '../locales/en.js';
import { AVAILABLE } from '../locales/index.js';

export const PREF_KEY = 'auraLang';

/// The languages the interface speaks (Anton 10.12.2026): code, its own
/// name, its English name. Each has a full dictionary (locales/<code>.js).
export const LANGUAGES = [
    ['en', 'English', 'English'],
    ['ru', 'Русский', 'Russian'],
    ['de', 'Deutsch', 'German'],
    ['fr', 'Français', 'French'],
    ['es', 'Español', 'Spanish'],
    ['it', 'Italiano', 'Italian'],
    ['pt-BR', 'Português (Brasil)', 'Portuguese (Brazil)'],
    ['pt-PT', 'Português (Portugal)', 'Portuguese (Portugal)'],
    ['nl', 'Nederlands', 'Dutch'],
    ['pl', 'Polski', 'Polish'],
    ['uk', 'Українська', 'Ukrainian'],
    ['cs', 'Čeština', 'Czech'],
    ['sv', 'Svenska', 'Swedish'],
    ['tr', 'Türkçe', 'Turkish'],
    ['el', 'Ελληνικά', 'Greek'],
    ['zh-Hans', '简体中文', 'Chinese (Simplified)'],
    ['ja', '日本語', 'Japanese'],
    ['ko', '한국어', 'Korean'],
];
const RTL = new Set(['ar', 'he', 'fa']);

/// The code of `tag` (a BCP 47 tag the system gives) among `codes`, or null.
/// Chinese goes by script and region (Taiwan, Hong Kong, Macau: traditional),
/// Portuguese by region (Brazil unless Portugal), Norwegian nn/no as bokmål.
export function matchLanguage(tag, codes = AVAILABLE) {
    if (!tag) return null;
    const l = String(tag).toLowerCase().replace(/_/g, '-');
    const has = c => (codes.includes(c) ? c : null);
    if (l.startsWith('zh')) return has(/hant|-tw|-hk|-mo/.test(l) ? 'zh-Hant' : 'zh-Hans');
    if (l.startsWith('pt')) return has(/-pt\b/.test(l) ? 'pt-PT' : 'pt-BR');
    if (/^(no|nn|nb)\b/.test(l)) return has('nb');
    const exact = codes.find(c => c.toLowerCase() === l);
    if (exact) return exact;
    return has(l.split('-')[0]);
}

/// The system's languages, best first. Without a page (scripts and tests run
/// by Node) there is no reader to speak to: English, whatever the OS says.
export function systemLanguages() {
    const nav = globalThis.navigator;
    if (!nav || typeof document === 'undefined') return [];
    return (nav.languages && nav.languages.length ? [...nav.languages] : [nav.language]).filter(Boolean);
}

/// The language the system would give: the first of its languages there is
/// a dictionary for, English otherwise.
export function systemLanguage(codes = AVAILABLE) {
    for (const tag of systemLanguages()) {
        const c = matchLanguage(tag, codes);
        if (c) return c;
    }
    return 'en';
}

/// What is kept: 'auto' or a code with a dictionary.
export function savedPref() {
    try {
        const v = globalThis.localStorage?.getItem(PREF_KEY);
        if (v && (v === 'auto' || AVAILABLE.includes(v))) return v;
    } catch (_) { /* no storage */ }
    return 'auto';
}

function resolve(pref) {
    return pref === 'auto' ? systemLanguage() : pref;
}

// ── the dictionary ────────────────────────────────────────────────────────

let cur = 'en';
let dict = EN;

async function load(code) {
    if (code === 'en') return EN;
    const m = await import(`../locales/${code}.js`);
    return m.default || {};
}

try {
    const want = resolve(savedPref());
    if (want !== 'en') {
        dict = await load(want);
        cur = want;
    }
} catch (e) {
    // A dictionary that does not load: English, and a word in the log.
    cur = 'en'; dict = EN;
    globalThis.console?.warn?.('i18n: dictionary not loaded: ' + (e?.message || e));
}

/// The language the page speaks.
export function lang() { return cur; }
/// Its writing direction.
export function dir() { return RTL.has(cur) ? 'rtl' : 'ltr'; }

const missing = new Set();
let plural = null, pluralEn = null;
function pluralOf(code, n) {
    try {
        if (code === cur) return (plural ||= new Intl.PluralRules(cur)).select(n);
        return (pluralEn ||= new Intl.PluralRules('en')).select(n);
    } catch (_) { return n === 1 ? 'one' : 'other'; }
}

function find(d, code, key, vars) {
    if (vars && typeof vars.count === 'number') {
        const k = `${key}_${pluralOf(code, vars.count)}`;
        if (typeof d[k] === 'string') return d[k];
        if (typeof d[`${key}_other`] === 'string') return d[`${key}_other`];
    }
    return typeof d[key] === 'string' ? d[key] : null;
}

function fill(s, vars) {
    if (!vars) return s;
    return s.replace(/\{\{\s*(\w+)\s*\}\}/g, (m, name) => (vars[name] === undefined || vars[name] === null ? m : String(vars[name])));
}

/// The words for `key` in the page's language, English where it has none.
export function t(key, vars) {
    let s = cur === 'en' ? null : find(dict, cur, key, vars);
    if (s === null) s = find(EN, 'en', key, vars);
    if (s === null) {
        if (!missing.has(key)) {
            missing.add(key);
            globalThis.console?.warn?.('i18n: no words for ' + key);
        }
        return key;
    }
    return fill(s, vars);
}

/// Whether English has words for `key` (for words that are optional).
export function has(key) { return typeof EN[key] === 'string' || typeof EN[`${key}_other`] === 'string'; }

// ── the page ──────────────────────────────────────────────────────────────

const ATTRS = [
    ['data-i18n-title', 'title'],
    ['data-i18n-aria-label', 'aria-label'],
    ['data-i18n-placeholder', 'placeholder'],
    ['data-i18n-tip', 'data-tip'],
];

/// Puts the page's words into marked elements under `root`:
/// data-i18n (the text), data-i18n-html (markup from the dictionary, only
/// the app's own words), and the attributes in ATTRS. English is already
/// there as written, so English pages are left alone.
export function translateDom(root = globalThis.document) {
    if (!root || cur === 'en') return;
    const q = sel => (root.querySelectorAll ? [...root.querySelectorAll(sel)] : []);
    const self = sel => (root.matches && root.matches(sel) ? [root] : []);
    for (const el of [...self('[data-i18n]'), ...q('[data-i18n]')]) el.textContent = t(el.getAttribute('data-i18n'));
    for (const el of [...self('[data-i18n-html]'), ...q('[data-i18n-html]')]) el.innerHTML = t(el.getAttribute('data-i18n-html'));
    for (const [a, to] of ATTRS) {
        for (const el of [...self(`[${a}]`), ...q(`[${a}]`)]) el.setAttribute(to, t(el.getAttribute(a)));
    }
}

/// The page's lang and dir, for fonts, hyphenation, capitals (Turkish i) and
/// the writing direction.
export function markDocument(doc = globalThis.document) {
    const el = doc?.documentElement;
    if (!el) return;
    el.lang = cur;
    el.dir = dir();
}

/// Keeps `pref` ('auto' or a code) and reloads the page in it.
export function setLanguage(pref, { reload = true } = {}) {
    if (pref !== 'auto' && !AVAILABLE.includes(pref)) return;
    try { globalThis.localStorage?.setItem(PREF_KEY, pref); } catch (_) { /* no storage */ }
    if (reload && resolve(pref) !== cur) reloadPage();
}

function reloadPage() {
    const doc = globalThis.document;
    // A short fade, so the window does not blink to an empty frame.
    try { doc.documentElement.classList.add('lang-reloading'); } catch (_) {}
    setTimeout(() => globalThis.location?.reload(), 120);
}

// Another window chose: this one follows.
try {
    globalThis.addEventListener?.('storage', e => {
        if (e.key !== PREF_KEY) return;
        const want = resolve(e.newValue || 'auto');
        if (want !== cur) reloadPage();
    });
} catch (_) { /* no window */ }

markDocument();

export { AVAILABLE };
