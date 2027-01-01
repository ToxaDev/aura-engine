// Settings saved by one version, opened by the next.
//
// Run with:  node --test "desktop-app/tests/**/*.test.mjs"
//
// A saved blob never mentions a stage that did not exist when it was written,
// so that stage keeps whatever the markup ships it as.
//
// And a blob does mention one setting it never chose: Polyphase FIR shipped
// unticked until 1.3.0, so every 1.2.x blob says "off", and every save since
// carried that forward. Only a blob written by 1.3.4 or later is believed.

import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

import { loadSettings, saveSettings } from '../src/js/settings.js';
import { state } from '../src/js/state.js';
import { getEqState, getEqPresets, setEqState, setEqPresets } from '../src/js/eq-bridge.js';
import { flatState } from '../src/js/eq/state.js';

/// The checkboxes as a fresh install has them, read from the markup rather
/// than repeated here.
const html = readFileSync(new URL('../src/components/converter.html', import.meta.url), 'utf8');
function markupChecked(id) {
    const m = html.match(new RegExp(`<input[^>]*id="${id}"[^>]*>`));
    assert.ok(m, `converter.html has no #${id}`);
    return /\bchecked\b/.test(m[0]);
}

const STAGES = ['convHybridPhase', 'convLabDeclip', 'convLabIsp',
    'convLabHeadroom', 'convLabAlpha', 'convLabAmbience', 'convLabCue', 'convLabXtc', 'convFirResampling'];

/// Just enough of a document and a store to open one saved blob.
function open(saved) {
    const els = Object.fromEntries(STAGES.map(id => [id, { checked: markupChecked(id) }]));
    globalThis.document = { getElementById: id => els[id] ?? null };
    globalThis.localStorage = { getItem: () => JSON.stringify(saved) };
    const restored = loadSettings();
    // A blob that throws part-way is treated as a first run and reports
    // false; every case here has to have been read to the end.
    assert.equal(restored, true, 'loadSettings gave up on the blob');
    return id => els[id].checked;
}

/// What a 1.2.9 installation wrote: no labFeatures at all.
const v129 = hp => ({ convFs: '2', convTapCount: 1000000, convHybridPhase: hp,
    convAdaptiveApodizer: true, convFirResampling: true, convSubsonic: false });

test('a 1.2.x setup with Hybrid-Phase on keeps it', () => {
    const on = open(v129(true));
    assert.equal(on('convHybridPhase'), true);
});

test('the stages 1.3.0 added still come up as a fresh install has them', () => {
    for (const hp of [true, false]) {
        const on = open(v129(hp));
        for (const id of ['convLabDeclip', 'convLabIsp', 'convLabHeadroom'])
            assert.equal(on(id), markupChecked(id), `${id} with Hybrid-Phase ${hp}`);
    }
});

test('a fresh install opens with everything on but XTC and the EQ', () => {
    for (const id of ['convLabDeclip', 'convLabIsp', 'convSubsonic', 'convLabHeadroom', 'convAdaptiveApodizer',
        'convFirResampling', 'convHybridPhase', 'convLabAlpha', 'convLabAmbience', 'convLabCue', 'convAlbumLevel'])
        assert.equal(markupChecked(id), true, id);
    for (const id of ['convLabXtc', 'convEq']) assert.equal(markupChecked(id), false, id);
});

test('settings already saved do not get the alpha or Cue Consistency switched on', () => {
    const old = open(v129(false));
    for (const id of ['convHybridPhase', 'convLabAlpha', 'convLabAmbience', 'convLabCue']) assert.equal(old(id), false, id);
    const since = open({ ...v129(false), labFeatures: { declip: true, isp: true, xtc: false } });
    for (const id of ['convHybridPhase', 'convLabAlpha', 'convLabAmbience', 'convLabCue']) assert.equal(since(id), false, id);
});

test('a setup saved since 1.3.0 is restored as it was saved', () => {
    const on = open({ ...v129(true), labFeatures: {
        declip: false, isp: true, tfsPhase: false, continuousAlpha: true,
        adaptiveHeadroom: false, xtc: false } });
    assert.equal(on('convHybridPhase'), true);
    assert.equal(on('convLabDeclip'), false);
    assert.equal(on('convLabIsp'), true);
    assert.equal(on('convLabAlpha'), true);
    assert.equal(on('convLabHeadroom'), false);
});

/// What 1.3.0–1.3.3 wrote on the first change after an update from 1.2.x:
/// labFeatures now present, but the pair and the PFR box as they were
/// inherited, not chosen.
const v133 = (hp, tfs, pfr) => ({ ...v129(hp), convFirResampling: pfr, labFeatures: {
    declip: true, isp: true, tfsPhase: tfs, continuousAlpha: false,
    adaptiveHeadroom: true, xtc: false } });

test('Polyphase FIR comes up on from any blob older than 1.3.4', () => {
    for (const blob of [{ ...v129(true), convFirResampling: false },
                        { ...v129(false), convFirResampling: false },
                        v133(true, false, false), v133(false, true, false)]) {
        assert.equal(open(blob)('convFirResampling'), true, JSON.stringify(blob));
    }
});

test('Polyphase FIR switched off in 1.3.4 or later stays off', () => {
    const on = open({ ...v133(false, true, false), settingsRev: 2 });
    assert.equal(on('convFirResampling'), false);
});

test('the markup ships Polyphase FIR on', () => {
    assert.equal(markupChecked('convFirResampling'), true);
});

test('while a track holds Polyphase FIR on, the settings keep the listener\'s own', () => {
    // player.js switches PFR on for the track and back on Stop; a save in
    // between (any other change, or the app closed mid-track) keeps "off".
    const els = { convFirResampling: { checked: true } };
    globalThis.document = { getElementById: id => els[id] ?? null };
    let saved = null;
    globalThis.localStorage = { getItem: () => null, setItem: (_, v) => { saved = JSON.parse(v); } };
    state.pfrBeforePlay = false;
    try { saveSettings(); } finally { state.pfrBeforePlay = null; }
    assert.equal(saved.convFirResampling, false);
    saveSettings();
    assert.equal(saved.convFirResampling, true, 'nothing held: the box as it is');
});

test('a setup that named a window opens, and no list is left to name one', () => {
    // Until 1.5.0 a Window list (Kaiser, Nuttall, Blackman, Hann, Hamming)
    // changed only the file's name: every built-in filter is Kaiser.
    assert.doesNotMatch(html, /id="convWindow"/);
    const on = open({ ...v133(true, false, true), settingsRev: 2, convWindow: '0' });
    assert.equal(on('convHybridPhase'), true);
    assert.equal(on('convFirResampling'), true);
});

test('the hidden upsampler switch is kept through a save and a load, and only as one of its values', () => {
    const els = {};
    globalThis.document = { getElementById: id => els[id] ?? null };
    let saved = null;
    globalThis.localStorage = { getItem: () => null, setItem: (_, v) => { saved = JSON.parse(v); } };
    state.upsampler = null;
    saveSettings();
    assert.equal('upsampler' in saved, false, 'unset: not written');
    state.upsampler = 'multi';
    saveSettings();
    assert.equal(saved.upsampler, 'multi');
    state.upsampler = null;
    open({ ...v133(false, true, true), settingsRev: 2, upsampler: 'multi' });
    assert.equal(state.upsampler, 'multi');
    open({ ...v133(false, true, true), settingsRev: 2, upsampler: 'turbo' });
    assert.equal(state.upsampler, null);
    open({ ...v133(false, true, true), settingsRev: 2 });
    assert.equal(state.upsampler, null);
});

test('the single-stage fallback survives a save and a load; an old save without the field keeps the default', () => {
    const els = {};
    globalThis.document = { getElementById: id => els[id] ?? null };
    let saved = null;
    globalThis.localStorage = { getItem: () => null, setItem: (_, v) => { saved = JSON.parse(v); } };
    state.upsampler = 'single';
    saveSettings();
    assert.equal(saved.upsampler, 'single');
    state.upsampler = null;
    open({ ...v133(false, true, true), settingsRev: 2, upsampler: saved.upsampler });
    assert.equal(state.upsampler, 'single');
    // A save from before the switch existed: null = the engine's default (multistage), nothing sent.
    open(v133(false, true, true));
    assert.equal(state.upsampler, null);
    state.upsampler = null;
});

// ── EQ round-trip ──────────────────────────────────────────────────────

function eqSaveLoad(eq, presets) {
    const els = { convEq: { checked: eq?.on || false } };
    globalThis.document = { getElementById: id => els[id] ?? null };
    setEqState(eq || flatState());
    setEqPresets(presets || []);
    let saved = null;
    globalThis.localStorage = { getItem: () => null, setItem: (_, v) => { saved = JSON.parse(v); } };
    saveSettings();
    assert.ok(saved, 'saveSettings must write something');
    // Restore via loadSettings
    setEqState(flatState());
    setEqPresets([]);
    els.convEq.checked = false;
    globalThis.localStorage = { getItem: () => JSON.stringify(saved), setItem: () => {} };
    loadSettings();
    return { saved, eq: getEqState(), presets: getEqPresets(), checked: els.convEq.checked };
}

test('eq state survives a save and load round-trip', () => {
    const st = { v: 1, on: true, name: 'HD 600', bands: [
        { type: 'bell', f: 1000, gain: -3, q: 0.71, slope: 12, on: true }
    ], preamp: null, output: 0 };
    const { eq, checked } = eqSaveLoad(st, []);
    assert.equal(eq.name, 'HD 600');
    assert.equal(eq.bands.length, 1);
    assert.equal(eq.on, true);
    assert.equal(checked, true, 'convEq checkbox must be restored');
});

test('eqPresets survive a save and load round-trip', () => {
    const preset = { name: 'Custom', state: { v: 1, on: false, name: 'Custom', bands: [], preamp: null, output: 1.5 } };
    const { presets } = eqSaveLoad(flatState(), [preset]);
    assert.equal(presets.length, 1);
    assert.equal(presets[0].name, 'Custom');
});

test('an old blob without eq comes up as flat off', () => {
    // Reset state before test
    setEqState(flatState());
    setEqPresets([]);
    const STAGES = ['convHybridPhase', 'convLabDeclip', 'convLabIsp',
        'convLabHeadroom', 'convLabAlpha', 'convLabXtc', 'convFirResampling', 'convEq'];
    const htmlFile = readFileSync(new URL('../src/components/converter.html', import.meta.url), 'utf8');
    function markupChecked(id) {
        const m = htmlFile.match(new RegExp(`<input[^>]*id="${id}"[^>]*>`));
        return m ? /\bchecked\b/.test(m[0]) : false;
    }
    const els = Object.fromEntries(STAGES.map(id => [id, { checked: markupChecked(id) }]));
    globalThis.document = { getElementById: id => els[id] ?? null };
    // A blob with no eq field at all (pre-EQ version)
    const blobNoEq = { convFs: '2', convTapCount: 1000000, convHybridPhase: false,
        convAdaptiveApodizer: true, convFirResampling: true, convSubsonic: false,
        labFeatures: { declip: true, isp: true, tfsPhase: true, continuousAlpha: false,
            adaptiveHeadroom: true, xtc: false } };
    globalThis.localStorage = { getItem: () => JSON.stringify(blobNoEq), setItem: () => {} };
    loadSettings();
    assert.equal(getEqState().on, false, 'old blob: EQ defaults to off');
    assert.equal(getEqState().bands.length, 0, 'old blob: EQ defaults to flat (no bands)');
    assert.equal(els.convEq.checked, false, 'old blob: convEq checkbox off');
});

test('nothing is saved before the saved settings are read: the markup\'s rack never replaces the listener\'s (22.11)', async () => {
    const mod = await import('../src/js/settings.js?fresh=' + Date.now());
    let wrote = 0;
    const prevLs = globalThis.localStorage, prevDoc = globalThis.document;
    globalThis.localStorage = { setItem: () => { wrote++; }, getItem: () => null };
    globalThis.document = { getElementById: () => null };
    try {
        mod.saveSettings();
        assert.equal(wrote, 0, 'before loadSettings');
        mod.loadSettings();
        mod.saveSettings();
        assert.equal(wrote, 1, 'after it');
    } finally { globalThis.localStorage = prevLs; globalThis.document = prevDoc; }
});

test('TFS left the rack: a setup saved with it opens, and is saved without it', () => {
    const on = open(v133(false, true, true));
    assert.equal(on('convHybridPhase'), false);
    assert.equal(html.includes('convLabTfs'), false);
    let kept = null;
    globalThis.localStorage = { getItem: () => null, setItem: (_, v) => { kept = JSON.parse(v); } };
    saveSettings();
    assert.equal(kept.labFeatures.tfsPhase, false);
});
