// The new Cue Consistency and Original Ambience, switched on once for everyone
// who updates, and the window that says so (new-stages.js).
import './en-locale.mjs';
import { test, beforeEach } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const html = readFileSync(new URL('../src/components/converter.html', import.meta.url), 'utf8');
const IDS = ['convLabAmbience', 'convLabCue', 'convLabXtc', 'convLabAlpha', 'convLabIsp', 'convLabDeclip'];
let els, store, body, changes;

/// An element: enough for the window and the switches.
function node(tag = 'div') {
    const e = { tag, kids: [], on: {}, attrs: {}, textContent: '', append(...k) { for (const x of k) { x.parent = e; e.kids.push(x); } },
        setAttribute(k, v) { e.attrs[k] = v; }, addEventListener(t, f) { (e.on[t] ??= []).push(f); },
        focus() { document.activeElement = e; }, remove() { e.parent.kids = e.parent.kids.filter(x => x !== e); },
        dispatchEvent(ev) { changes.push(e.id); return !ev; },
        fire(t, ev = {}) { const x = { stopped: false, stopPropagation() { x.stopped = true; }, preventDefault() { x.prevented = true; }, ...ev };
            for (let n = e; n && !x.stopped; n = n.parent) for (const f of n.on[t] ?? []) f(x); return x; } };
    return e;
}
globalThis.window = { addEventListener() {} };
globalThis.localStorage = { getItem: k => store[k] ?? null, setItem: (k, v) => { store[k] = String(v); }, removeItem: k => { delete store[k]; } };
globalThis.document = { getElementById: id => els[id] ?? null, createElement: node, addEventListener() {}, querySelector: () => null, querySelectorAll: () => [] };

const { loadSettings, saveSettings } = await import('../src/js/settings.js');
const N = await import('../src/js/new-stages.js');
const APP = { uiDir: false }, TEST = { uiDir: true };

beforeEach(() => { store = {}; changes = []; page(); });
/// The page loads again: the controls as the markup has them.
function page() {
    els = Object.fromEntries(IDS.map(id => [id, Object.assign(node('input'), { id, checked: /\bchecked\b/.test(html.match(new RegExp(`<input[^>]*id="${id}"[^>]*>`))[0]) })]));
    els.convAmbStrength = Object.assign(node('input'), { id: 'convAmbStrength', value: '0' });
    body = node('body'); document.body = body; document.activeElement = body;
}
const start = (info = APP) => { page(); const existing = loadSettings(); return N.switchNewStagesOn({ existing, info }); };
const was = (cue, more = {}) => { store.auraSettings = JSON.stringify({ settingsRev: 2, convFs: '3', labFeatures: { isp: true, cue, xtc: false }, ...more }); };
const on = () => [els.convLabCue.checked, els.convLabAmbience.checked, els.convAmbStrength.value];
const settle = () => new Promise(r => setTimeout(r));
const buttons = () => body.kids[0].kids[0].kids.at(-1).kids;   // [Turn off, Close]

test('Cue off before: both on, Ambience at Normal, and saved; the rest is as it was', () => {
    was(false);
    assert.equal(start(), true);
    assert.deepEqual(on(), [true, true, '0']);
    const s = JSON.parse(store.auraSettings);
    assert.equal(s.labFeatures.cue && s.labFeatures.ambience, true);
    assert.equal(s.labFeatures.isp, true);
    assert.equal(s.labFeatures.declip, false);
    assert.equal(els.convLabXtc.checked, false);
});

test('Cue on with its own parameters, BIT-PERFECT, presets: not a byte of them changes', () => {
    was(true);
    const mine = { auraCue: '{"strength":70,"lowHz":200}', auraPlayerBitPerfect: '1', auraPresets: '[{"cue":false}]', auraLibrary: '{"1":{}}' };
    Object.assign(store, mine);
    start();
    for (const [k, v] of Object.entries(mine)) assert.equal(store[k], v, k);
    assert.deepEqual(on(), [true, true, '0']);
});

test('once: a second start, and an update after the listener switched them off, leave the choice alone', () => {
    was(false);
    start();
    assert.equal(start(), false);
    assert.deepEqual(on(), [true, true, '0'], 'still on, from the settings');
    els.convLabCue.checked = els.convLabAmbience.checked = false;
    saveSettings();
    for (let i = 0; i < 3; i++) { assert.equal(start(), false); assert.deepEqual(on(), [false, false, '0']); }
});

test('a new install has both on, no window, and no switching on later', () => {
    assert.equal(start(), false);
    assert.deepEqual(on(), [true, true, '0']);
    assert.equal(N.newStagesDue(), false);
    els.convLabCue.checked = false;
    saveSettings();
    assert.equal(start(), false);
    assert.equal(els.convLabCue.checked, false);
});

test('a test run over the real settings does nothing, nor does an engine that does not say', () => {
    was(false);
    const before = { ...store };
    for (const info of [TEST, null, {}]) assert.equal(start(info), false);
    assert.deepEqual(store, before);
    assert.deepEqual(on(), [false, false, '0']);
    assert.equal(N.mayMigrate(null, true), true, "the streamer's remote: its settings are its own");
    assert.equal(start(APP), true, 'the installed program still does it');
});

test('a store that takes nothing: not switched on, or every start would do it again', () => {
    was(false);
    const set = localStorage.setItem;
    localStorage.setItem = () => { throw new Error('full'); };
    try { assert.equal(start(), false); } finally { localStorage.setItem = set; }
    assert.deepEqual(on(), [false, false, '0']);
});

test('the window: once, Close keeps both, the focus comes in and goes back', async () => {
    was(false);
    start();
    const shown = N.showNewStages();
    await settle();
    assert.equal(body.kids.length, 1);
    const [off, close] = buttons();
    assert.equal(document.activeElement, close);
    close.fire('keydown', { key: 'Tab' });
    assert.equal(document.activeElement, off);
    off.fire('keydown', { key: 'Tab' });
    assert.equal(document.activeElement, close);
    assert.equal(close.fire('keydown', { key: ' ' }).stopped, true, "the player's Space does not hear it");
    close.fire('click');
    await shown;
    assert.equal(body.kids.length, 0);
    assert.equal(document.activeElement, body);
    assert.deepEqual(on(), [true, true, '0']);
    start();
    await N.showNewStages();
    assert.equal(body.kids.length, 0, 'never a second time');
});

test('closed before it was shown: it comes at the next start', () => {
    was(true);
    start();
    start();
    assert.equal(N.newStagesDue(), true);
});

for (const cue of [false, true]) test(`Turn off: Cue ${cue ? 'on' : 'off'} as before, Ambience off, the player told`, async () => {
    was(cue, { convAmbStrength: 1 });
    start();
    const shown = N.showNewStages();
    await settle();
    buttons()[0].fire('click');
    await shown;
    assert.deepEqual(on(), [cue, false, '1']);
    assert.deepEqual(changes, cue ? ['convLabAmbience'] : ['convLabAmbience', 'convLabCue']);
    const s = JSON.parse(store.auraSettings);
    assert.deepEqual([s.labFeatures.cue, s.labFeatures.ambience], [cue, false]);
    assert.equal(start(), false);
    assert.deepEqual(on(), [cue, false, '1'], 'and stays so');
});

test('with BIT-PERFECT the window does not say they are heard now; Esc closes it', async () => {
    was(false);
    store.auraPlayerBitPerfect = '1';
    start();
    const shown = N.showNewStages();
    await settle();
    const text = body.kids[0].kids[0].kids[1].textContent;
    assert.match(text, /once BIT-PERFECT is off/);
    assert.doesNotMatch(text, /Have a listen/);
    buttons()[1].fire('keydown', { key: 'Escape' });
    await shown;
    assert.equal(store.auraPlayerBitPerfect, '1');
    assert.deepEqual(on(), [true, true, '0']);
});

test('the preview shows the window and changes nothing', async () => {
    was(false);
    start(TEST);
    const before = { ...store };
    const shown = N.showNewStages({ preview: true });
    await settle();
    buttons()[0].fire('click');
    await shown;
    assert.deepEqual(store, before);
    assert.deepEqual(on(), [false, false, '0']);
});
