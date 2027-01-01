// The new Cue Consistency and Original Ambience, switched on once for everyone
// who updates (Anton 01.01), and the one window that says so.
//
// Once: NEW_STAGES_KEY remembers it, and what the two were before, so a
// listener who switches them off keeps them off through every later update,
// and Turn off in the window puts the rack back as it was. A new install has
// both on from the markup and is never asked. Nothing else of the settings is
// touched: Cue's own parameters, BIT-PERFECT, presets, converted files.
//
// Never in a test run (AURA_UI_DIR): it shares the settings with the
// installed program, whose own first start has to do this. The engine says
// which it is (ui_pack_info `uiDir`); one that says nothing is left alone.
import { t } from './i18n.js';
import { ambStepOf } from './ambience.js';
import { saveSettings } from './settings.js';

export const NEW_STAGES_KEY = 'auraNewStages';
const BITPERFECT_KEY = 'auraPlayerBitPerfect';
const $ = id => document.getElementById(id);

function read() {
    try {
        const raw = localStorage.getItem(NEW_STAGES_KEY);
        if (raw === null) return null;
        try { return JSON.parse(raw) || {}; } catch (_) { return {}; }
    } catch (_) { return {}; }
}
function write(rec) {
    try { localStorage.setItem(NEW_STAGES_KEY, JSON.stringify(rec)); return true; } catch (_) { return false; }
}

/// Whether this page may do it at all: the installed program or the
/// streamer's remote, not a test run.
export const mayMigrate = (info, remote = !!globalThis.window?.__AURA_REMOTE__) => remote || info?.uiDir === false;

/// Right after loadSettings: `existing` is whether there were settings to
/// load. True when it switched the two on.
export function switchNewStagesOn({ existing, info }) {
    if (!mayMigrate(info) || read()) return false;
    if (!existing) { write({ v: 1, fresh: true }); return false; }
    const cue = $('convLabCue'), amb = $('convLabAmbience'), strength = $('convAmbStrength');
    if (!cue || !amb || !strength) return false;
    // The marker first: without it the next start would do it all again.
    if (!write({ v: 1, due: true, before: { cue: cue.checked, strength: ambStepOf(strength.value) } })) return false;
    cue.checked = true;
    amb.checked = true;
    strength.value = '0';
    saveSettings();
    return true;
}

/// The window is owed: the two were switched on and it has not been seen.
export const newStagesDue = () => read()?.due === true;

/// Cue as it was before the update, Original Ambience off. Through the
/// switches' own change events, as a press in the rack: the player follows.
export function newStagesOff() {
    const before = read()?.before ?? {};
    $('convAmbStrength').value = String(ambStepOf(before.strength));
    for (const [id, on] of [['convLabAmbience', false], ['convLabCue', before.cue === true]]) {
        const box = $(id);
        if (!box || box.checked === on) continue;
        box.checked = on;
        box.dispatchEvent(new Event('change', { bubbles: true }));
    }
    window.__dspSyncRack?.();
    saveSettings();
}

/// The window itself. Resolves 'close' or 'off'; what either does is the
/// caller's. Its keys stay in it: Tab goes round its two buttons, Esc closes.
export function askNewStages(doc = document) {
    const el = (tag, cls, text) => {
        const e = doc.createElement(tag);
        e.className = cls;
        if (text !== undefined) e.textContent = text;
        return e;
    };
    let bitPerfect = false;
    try { bitPerfect = localStorage.getItem(BITPERFECT_KEY) === '1'; } catch (_) { /* no storage */ }
    const shade = el('div', 'crp-shade');
    const win = el('div', 'crp-win nst-win');
    win.setAttribute('role', 'dialog');
    win.setAttribute('aria-modal', 'true');
    const title = el('h3', 'crp-title', t('newStages.title'));
    const text = el('p', 'nst-text', t(bitPerfect ? 'newStages.bitPerfect' : 'newStages.text'));
    title.id = 'nstTitle';
    text.id = 'nstText';
    win.setAttribute('aria-labelledby', title.id);
    win.setAttribute('aria-describedby', text.id);
    const row = el('div', 'crp-row');
    const off = el('button', 'crp-btn', t('newStages.off'));
    const close = el('button', 'crp-btn crp-primary', t('newStages.close'));
    off.type = close.type = 'button';
    row.append(off, close);
    win.append(title, text, row);
    shade.append(win);
    const last = doc.activeElement;
    doc.body.append(shade);
    close.focus?.();
    return new Promise(resolve => {
        const done = (answer) => {
            shade.remove();
            try { last?.focus?.({ preventScroll: true }); } catch (_) { /* gone */ }
            resolve(answer);
        };
        off.addEventListener('click', () => done('off'));
        close.addEventListener('click', () => done('close'));
        shade.addEventListener('keydown', e => {
            // None of the player's own keys while the window is up.
            e.stopPropagation();
            if (e.key === 'Escape') { e.preventDefault(); done('close'); }
            if (e.key === 'Tab') { e.preventDefault(); (doc.activeElement === close ? off : close).focus?.(); }
        });
    });
}

/// Once, after `after` (the other windows of a first start): said, then never
/// again, whatever the answer. `preview` shows it and changes nothing.
export async function showNewStages({ after = null, preview = false } = {}) {
    await Promise.resolve(after).catch(() => {});
    if (preview) return void await askNewStages();
    const rec = read();
    if (rec?.due !== true) return;
    write({ ...rec, due: false });
    if (await askNewStages() === 'off') newStagesOff();
}
