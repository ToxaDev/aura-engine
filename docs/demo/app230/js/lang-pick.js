// The language button in the head's capsule (perf-badge.js headCap), and
// the list it opens: a search field, the suggested languages (the system's,
// the current one, English), then all of them. The search finds a language
// by its code, its own name, or its name in any of the listed languages
// («кит», «chin» and «中国» all find Chinese). Arrows, Enter, Esc.
// The choice goes to i18n.js, which keeps it and reloads the page in it.

import { t, lang, LANGUAGES, AVAILABLE, savedPref, systemLanguage, setLanguage } from './i18n.js';
import { headCap } from './perf-badge.js';

const RTL = new Set(['ar', 'he', 'fa']);
const SHORT = { 'zh-Hans': 'ZH-S', 'zh-Hant': 'ZH-T', 'pt-BR': 'PT-BR', 'pt-PT': 'PT-PT' };
export const shortCode = code => SHORT[code] || code.toUpperCase();

const GLOBE = '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.3" aria-hidden="true">'
    + '<circle cx="8" cy="8" r="6.3"/><ellipse cx="8" cy="8" rx="2.7" ry="6.3"/><path d="M1.9 6h12.2M1.9 10h12.2"/></svg>';
const LOUPE = '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" aria-hidden="true">'
    + '<circle cx="7" cy="7" r="4.6"/><path d="M10.4 10.4 14 14"/></svg>';
const CHECK = '<svg class="lp-check" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true">'
    + '<path d="M3 8.5 6.5 12 13 4.5"/></svg>';

/// The languages the list offers: those with a dictionary.
export function offered() {
    return LANGUAGES.filter(([code]) => AVAILABLE.includes(code));
}

/// `code`'s name in `inLang` (Intl), or '' when the engine has none.
export function nameIn(code, inLang) {
    try { return new Intl.DisplayNames([inLang], { type: 'language' }).of(code) || ''; } catch (_) { return ''; }
}

const namesCache = new Map();
/// `code`'s name in every listed language, the system's and the current
/// one first (the name a search hit shows under the row).
export function allNames(code) {
    if (namesCache.has(code)) return namesCache.get(code);
    const order = [systemLanguage(LANGUAGES.map(l => l[0])), lang(), ...LANGUAGES.map(l => l[0])];
    const out = [];
    for (const c of order) { const n = nameIn(code, c); if (n && !out.includes(n)) out.push(n); }
    namesCache.set(code, out);
    return out;
}

/// The rows a query `q` keeps, each { code, native, english, local, hit }:
/// `hit` is the name that matched when it is not one the row shows anyway.
export function search(q, list = offered(), cur = lang()) {
    const qs = q.trim().toLowerCase();
    const rows = list.map(([code, native, english]) => ({ code, native, english, local: nameIn(code, cur) || english, hit: '' }));
    const coll = new Intl.Collator(cur);
    rows.sort((a, b) => coll.compare(a.local, b.local));
    if (!qs) return rows;
    const has = s => s && s.toLowerCase().includes(qs);
    return rows.filter(r => {
        if ([r.code, r.native, r.english, r.local].some(has)) return true;
        const n = allNames(r.code).find(has);
        if (n) { r.hit = n; return true; }
        return false;
    });
}

const esc = s => String(s).replace(/[&<>"]/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' }[c]));
function mark(s, qs) {
    if (!qs) return esc(s);
    const i = s.toLowerCase().indexOf(qs);
    return i < 0 ? esc(s) : esc(s.slice(0, i)) + '<mark>' + esc(s.slice(i, i + qs.length)) + '</mark>' + esc(s.slice(i + qs.length));
}

let pop = null, rows = [], act = -1;

export function initLangPick() {
    const cap = headCap();
    if (!cap || document.getElementById('langBtn')) return;
    const b = document.createElement('button');
    b.type = 'button';
    b.id = 'langBtn';
    b.className = 'lang-ib hd-ib';
    b.setAttribute('aria-haspopup', 'listbox');
    b.setAttribute('aria-label', t('lang.button'));
    b.dataset.tip = t('lang.button');
    b.innerHTML = GLOBE + `<span class="lang-code">${esc(shortCode(lang()))}</span>`;
    b.addEventListener('click', e => {
        if (e.detail > 0) b.blur();   // Space stays the player's
        pop ? close() : open(b);
    });
    cap.appendChild(b);
}

function open(btn) {
    btn.classList.add('open');
    btn.setAttribute('aria-expanded', 'true');
    pop = document.createElement('div');
    pop.className = 'lang-pop';
    pop.setAttribute('role', 'dialog');
    pop.setAttribute('aria-label', t('lang.title'));
    pop.innerHTML =
        `<div class="lp-head"><span class="lp-title">${esc(t('lang.title'))}</span><span class="lp-count">${offered().length}</span></div>`
        + `<div class="lp-search">${LOUPE}<input type="search" spellcheck="false" autocomplete="off" placeholder="${esc(t('lang.search'))}"></div>`
        + '<div class="lp-list" role="listbox"></div>'
        + `<div class="lp-foot"><span><kbd>↑</kbd> <kbd>↓</kbd> <kbd>Enter</kbd> ${esc(t('lang.hint'))}</span><span><kbd>Esc</kbd></span></div>`;
    document.body.appendChild(pop);
    place(btn);
    const inp = pop.querySelector('input');
    inp.addEventListener('input', () => fill(inp.value));
    inp.addEventListener('keydown', key);
    fill('');
    setTimeout(() => inp.focus(), 0);
    document.addEventListener('mousedown', outside, true);
    window.addEventListener('resize', closeOnResize);
}

function place(btn) {
    const r = btn.getBoundingClientRect();
    const w = 300;
    const x = Math.min(Math.max(8, r.left + r.width / 2 - w / 2), innerWidth - w - 8);
    pop.style.left = x + 'px';
    pop.style.top = (r.bottom + 6) + 'px';
    pop.querySelector('.lp-list').style.maxHeight = Math.max(120, Math.min(360, innerHeight - r.bottom - 130)) + 'px';
}

function closeOnResize() { close(); }
function outside(e) {
    if (!pop) return;
    if (pop.contains(e.target) || e.target.closest?.('#langBtn')) return;
    close();
}

function close() {
    if (!pop) return;
    pop.remove();
    pop = null;
    const b = document.getElementById('langBtn');
    b?.classList.remove('open');
    b?.setAttribute('aria-expanded', 'false');
    document.removeEventListener('mousedown', outside, true);
    window.removeEventListener('resize', closeOnResize);
}

function rowHtml(r, qs, { system = false, cur = false } = {}) {
    let second = r.local.toLowerCase() === r.native.toLowerCase() ? r.english : r.local;
    if (system) second = `${t('lang.system')} · ${r.local}`;
    if (r.hit) second = `${r.local} · ${r.hit}`;
    return `<div class="lp-row${cur ? ' cur' : ''}" role="option" aria-selected="${cur}" data-code="${esc(r.code)}">`
        + `<span class="lp-nat" lang="${esc(r.code)}" dir="${RTL.has(r.code) ? 'rtl' : 'ltr'}">${mark(r.native, qs)}</span>`
        + `<span class="lp-loc">${mark(second, qs)}</span>`
        + `<span class="lp-tag"><span class="lp-code">${esc(shortCode(r.code))}</span>${CHECK}</span></div>`;
}

function fill(q) {
    const qs = q.trim().toLowerCase();
    const list = pop.querySelector('.lp-list');
    const pref = savedPref(), cur = lang();
    const sys = systemLanguage();
    const isCur = code => (pref === 'auto' ? false : code === cur);
    let html = '';
    const found = search(q);
    if (!qs) {
        html += `<div class="lp-sec">${esc(t('lang.suggested'))}</div>`;
        // The system's language as the row that keeps following the system
        // ('auto'), then the chosen one and English, each once.
        const all = search('');
        const sysRow = all.find(r => r.code === sys);
        // The system's language chosen by hand is the same row: shown once,
        // as the chosen one.
        const sysSame = pref !== 'auto' && cur === sys;
        const shown = new Set(pref === 'auto' ? [sys] : []);
        if (sysRow && !sysSame) html += rowHtml(sysRow, '', { system: true, cur: pref === 'auto' }).replace('data-code=', 'data-auto="1" data-code=');
        for (const c of [pref === 'auto' ? null : cur, 'en']) {
            if (!c || shown.has(c)) continue;
            shown.add(c);
            const r = all.find(x => x.code === c);
            if (r) html += rowHtml(r, '', { cur: isCur(c) });
        }
        html += `<div class="lp-sec">${esc(t('lang.all'))}</div>`;
    }
    for (const r of found) html += rowHtml(r, qs, { cur: isCur(r.code) });
    if (qs && !found.length) html = `<div class="lp-empty">${esc(t('lang.none'))}</div>`;
    if (!qs) html += `<div class="lp-more">${esc(t('lang.more'))}</div>`;
    list.innerHTML = html;
    rows = [...list.querySelectorAll('.lp-row')];
    for (const r of rows) r.addEventListener('click', () => choose(r));
    act = qs && rows.length ? 0 : -1;
    paintAct();
}

function paintAct() {
    rows.forEach((r, i) => r.classList.toggle('act', i === act));
    rows[act]?.scrollIntoView({ block: 'nearest' });
}

function key(e) {
    if (e.key === 'ArrowDown') { act = Math.min(rows.length - 1, act + 1); paintAct(); e.preventDefault(); }
    else if (e.key === 'ArrowUp') { act = Math.max(0, act - 1); paintAct(); e.preventDefault(); }
    else if (e.key === 'Enter' && rows[act]) { choose(rows[act]); e.preventDefault(); }
    else if (e.key === 'Escape') { close(); e.preventDefault(); }
    // The player's keys (Space, arrows) stay out of the field.
    e.stopPropagation();
}

function choose(row) {
    const pref = row.dataset.auto ? 'auto' : row.dataset.code;
    close();
    setLanguage(pref);
    const code = document.querySelector('#langBtn .lang-code');
    if (code) code.textContent = shortCode(pref === 'auto' ? systemLanguage() : pref);
}
