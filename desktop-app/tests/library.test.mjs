// Conversion records written before 1.5.0, opened by it.
//
// Run with:  node --test "desktop-app/tests/**/*.test.mjs"
//
// A record keeps the signature of the rack it was made with, and a row
// offers its converted file (✓, play from disk) only while the rack's
// signature matches. Until 1.5.0 a Window list named the file's window —
// Hann, Blackman, Nuttall — over a filter that was Kaiser all the same; the
// list is gone, and the records it named must still match.

import test from 'node:test';
import assert from 'node:assert/strict';

import { readFileSync } from 'node:fs';

import { rackSig, rackSigWithMOverride, normalizeSig, playedFile, cueForcesLive, heldAfterReload } from '../src/js/library.js';
import { setEqState } from '../src/js/eq-bridge.js';
import { flatState } from '../src/js/eq/state.js';

/// Enough of a rack for rackSig(): its sliders, selects and boxes.
function rack() {
    const els = {
        convTapSlider: { value: '1' }, convFsSlider: { value: '2' }, convApodizing: { value: '0' },
        convHeadroom: { value: '-0.5' }, convSubsonicHz: { value: '15' },
        convFirResampling: { checked: true }, convAdaptiveApodizer: { checked: true },
        convLabTfs: { checked: true }, convLabDeclip: { checked: true }, convLabIsp: { checked: true },
        convLabHeadroom: { checked: true }, convSubsonic: { checked: true },
    };
    globalThis.document = { getElementById: id => els[id] ?? null };
}

test('a record made under Hann, Blackman or Nuttall matches the rack again', () => {
    rack();
    const now = rackSig();
    assert.equal(JSON.parse(now).winType, 4);
    for (const w of [1, 2, 3]) {
        const old = now.replace('"winType":4', `"winType":${w}`);
        assert.notEqual(old, now);
        assert.equal(normalizeSig(old), now, `winType ${w}`);
    }
});

test('what needs no change is left as it was', () => {
    rack();
    const now = rackSig();
    assert.equal(normalizeSig(now), now);
    const custom = JSON.stringify({ fs: 8, taps: null, customFilterPath: 'x.npy', winType: null });
    assert.equal(normalizeSig(custom), custom);
    assert.equal(normalizeSig('not json'), 'not json');
});

test('CUE is baked: its row and its values are in the signature, a file made with them plays', () => {
    rack();
    const get = globalThis.document.getElementById;
    const box = { checked: false };
    globalThis.document = { getElementById: id => (id === 'convLabCue' ? box : get(id)) };
    const store = {};
    globalThis.localStorage = { getItem: k => store[k] ?? null, setItem: (k, v) => { store[k] = String(v); } };
    const plain = rackSig();
    const e = { id: 1, convs: [{ sig: plain, out: 'a [aura].flac' }] };

    assert.equal(cueForcesLive(), false);
    assert.equal(playedFile(e), 'a [aura].flac');
    assert.equal(JSON.parse(plain).cue, undefined, 'CUE off: the signature records had before CUE');

    // On: a file made without CUE plays live, one made with it from disk.
    box.checked = true;
    const withCue = rackSig();
    assert.notEqual(withCue, plain);
    assert.equal(JSON.parse(withCue).cue.stageWidth, 90);
    assert.equal(JSON.parse(withCue).cue.bypass, undefined, 'the A/B is no part of a file');
    assert.equal(playedFile(e), null);
    e.convs.push({ sig: withCue, out: 'a [aura cue].flac' });
    assert.equal(playedFile(e), 'a [aura cue].flac');

    // Another value in the SET window: that file is not what plays now.
    store.auraCue = JSON.stringify({ stageWidth: 40, bypass: true });
    assert.notEqual(rackSig(), withCue);
    assert.equal(playedFile(e), null);
    // The low edge: off it leaves the signature of files made before it.
    store.auraCue = JSON.stringify({ lowHz: 300 });
    assert.equal(JSON.parse(rackSig()).cue.lowHz, 300);
    store.auraCue = JSON.stringify({ lowHz: 0 });
    assert.equal(rackSig(), withCue);
    assert.equal(JSON.parse(withCue).cue.lowHz, undefined);
    store.auraCue = JSON.stringify({ bypass: true });
    assert.equal(rackSig(), withCue, 'A/B pressed moves no signature');

    box.checked = false;
    assert.equal(playedFile(e), 'a [aura].flac');

    // Converted again with the same settings under another name (made for
    // the output device: 48k→192k on a DAC that refuses 176.4 kHz): the
    // newest file plays, not the first one recorded.
    e.convs.push({ sig: plain, out: 'a [48k→192k].flac' });
    assert.equal(playedFile(e), 'a [48k→192k].flac');
    delete globalThis.localStorage;
});

test('the row stays converted with CUE on and does not promise the disk', () => {
    const row = readFileSync(new URL('../src/js/dropzone.js', import.meta.url), 'utf8');
    assert.match(row, /const played = convertedFile\(e\);\s+const liveWhy = played \? liveReason\(e\) : null;\s+const fromDisk = !!played && !liveWhy;/);
    assert.match(row, /fromDisk \? tr\('row\.fromDisk'\) : liveWhy === 'volume'/);
    assert.match(row, /p\.fromDisk \? tr\('row\.playDisk'\) : tr\('row\.listen'\)/);
});

// DSF export (1.7.0): the output is part of what a record was made with.
// A FLAC rack keeps the signature it always had, so records made before
// stay converted; a DSF one names the rate and the modulator.
function dsfRack(format, rate, kind) {
    rack();
    const get = globalThis.document.getElementById;
    const out = { convOutFormat: { value: format }, convDsdRate: { value: rate }, convDsdModulator: { value: kind } };
    globalThis.document = { getElementById: id => out[id] ?? get(id) };
}

test('FLAC keeps the signature records were made with', () => {
    rack();
    const before = rackSig();
    dsfRack('flac', '256', 'sdm7');
    assert.equal(rackSig(), before);
    assert.equal(JSON.parse(before).out, undefined);
});

test('a change to DSF, its rate or its modulator is a file not made yet', () => {
    dsfRack('flac', '256', 'sdm7');
    const flac = rackSig();
    dsfRack('dsf', '256', 'sdm7');
    const d256 = rackSig();
    dsfRack('dsf', '128', 'sdm7');
    const d128 = rackSig();
    dsfRack('dsf', '256', 'sdm5');
    const d256b = rackSig();
    assert.equal(new Set([flac, d256, d128, d256b]).size, 4);
    assert.deepEqual(
        (({ out, dsdRate, modulator }) => ({ out, dsdRate, modulator }))(JSON.parse(d256)),
        { out: 'dsf', dsdRate: 256, modulator: 'sdm7' });
});

// Hybrid-Phase's sensitivity (HP's slider): in the signature only with HP
// on and off step 0, so records made before the slider stay converted.
function hpRack(hp, step) {
    rack();
    const get = globalThis.document.getElementById;
    const more = { convHybridPhase: { checked: hp }, convHpSens: { value: String(step) } };
    globalThis.document = { getElementById: id => more[id] ?? get(id) };
}

test('step 0 keeps the signature; another step with HP on is a file not made yet', () => {
    hpRack(true, 0);
    const zero = rackSig();
    assert.equal(JSON.parse(zero).hpSens, undefined);
    hpRack(true, 2);
    const up = rackSig();
    assert.equal(JSON.parse(up).hpSens, 2);
    assert.equal(up.replace(',"hpSens":2', ''), zero, 'only the field is added');
    hpRack(true, -1);
    assert.equal(JSON.parse(rackSig()).hpSens, -1);
    hpRack(false, 2);
    assert.equal(JSON.parse(rackSig()).hpSens, undefined, 'HP off: the step does nothing');
});

// ── EQ in rackSig ────────────────────────────────────────────────────────

function eqRack(eqState) {
    rack();
    setEqState(eqState || flatState());
    // convEq checkbox not in the basic rack() stub — add it
    const get = globalThis.document.getElementById;
    const more = { convEq: { checked: eqState?.on || false } };
    globalThis.document = { getElementById: id => more[id] ?? get(id) };
}

test('rackSig is unchanged when EQ is off (backward compat)', () => {
    rack();
    setEqState(flatState());  // off, no bands
    const without = rackSig();
    eqRack(flatState());
    const withEqOff = rackSig();
    assert.equal(withEqOff, without, 'EQ off must not change the sig');
    assert.equal(JSON.parse(withEqOff).eq, undefined, 'eq field absent when off');
});

test('rackSig changes when EQ is on with a band', () => {
    eqRack(flatState());
    const off = rackSig();
    eqRack({ v: 1, on: true, name: 'Test', bands: [
        { type: 'bell', f: 1000, gain: -3, q: 0.71, slope: 12, on: true }
    ], preamp: null, output: 0 });
    const on = rackSig();
    assert.notEqual(on, off, 'EQ on must change the sig');
    assert.ok(JSON.parse(on).eq, 'eq field present when on');
});

test('rackSig changes when a band parameter changes, not when the name changes', () => {
    const base = { v: 1, on: true, name: 'Original', bands: [
        { type: 'bell', f: 1000, gain: -3, q: 0.71, slope: 12, on: true }
    ], preamp: null, output: 0 };
    eqRack(base);
    const sig1 = rackSig();
    // Change the name only — sig must not change
    eqRack({ ...base, name: 'Renamed' });
    const sig2 = rackSig();
    assert.equal(sig1, sig2, 'renaming a preset must not change the sig');
    // Change a band parameter — sig must change
    eqRack({ ...base, bands: [{ ...base.bands[0], gain: -5 }] });
    const sig3 = rackSig();
    assert.notEqual(sig1, sig3, 'changing a band gain must change the sig');
});

test('rackSigWithMOverride: EQ from M override (never stored) returns null → no eq field', () => {
    eqRack(flatState());
    const mo = { apodizing: 0, adaptiveApodizer: true, headroomDb: -0.5, hybridPhase: false, subsonicHz: 15, labFeatures: {} };
    const s = JSON.parse(rackSigWithMOverride(mo));
    assert.equal(s.eq, undefined, 'M override without eq in labFeatures must not add eq field');
});

test('an M override reads the step from its lab features', () => {
    hpRack(false, 0);
    const mo = { apodizing: 0, adaptiveApodizer: true, headroomDb: -0.5, hybridPhase: true, subsonicHz: 15, labFeatures: {} };
    assert.equal(JSON.parse(rackSigWithMOverride(mo)).hpSens, undefined);
    assert.equal(JSON.parse(rackSigWithMOverride({ ...mo, labFeatures: { hpSens: 0 } })).hpSens, undefined);
    assert.equal(JSON.parse(rackSigWithMOverride({ ...mo, labFeatures: { hpSens: -2 } })).hpSens, -2);
    assert.equal(JSON.parse(rackSigWithMOverride({ ...mo, hybridPhase: false, labFeatures: { hpSens: -2 } })).hpSens, undefined);
});

// The rows' signatures follow the format the player plays; a batch's own
// records the converter's Output controls (a Convert as holds them on its
// format for the batch, and the rows must not flip under it).
test('the rows follow the player\'s format, a batch the converter\'s controls', async () => {
    const { FROM_CONTROLS, entrySig } = await import('../src/js/library.js');
    const { state } = await import('../src/js/state.js');
    dsfRack('dsf', '128', 'sdm5');        // held by a Convert as
    state.playerOutFmt = 'flac';
    const rows = rackSig();
    assert.equal(JSON.parse(rows).out, undefined, 'the player plays PCM: the FLAC signature');
    assert.equal(JSON.parse(rackSig(FROM_CONTROLS)).dsdRate, 128, 'the batch writes what the controls say');
    assert.equal(rackSig('flac'), rows);
    state.playerOutFmt = '256:sdm7';
    const d = JSON.parse(rackSig());
    assert.deepEqual([d.out, d.dsdRate, d.modulator], ['dsf', 256, 'sdm7']);
    assert.equal(entrySig({ path: 'D:/m/a.flac', name: 'a.flac' }, 'flac'), rows);
    delete state.playerOutFmt;
});

test('a pin is what plays, not what Convert counts as made', async () => {
    const { convertedWith, convertedFile, entrySig } = await import('../src/js/library.js');
    const { state } = await import('../src/js/state.js');
    rack();
    state.playerOutFmt = 'flac';
    const e = { path: 'D:/m/p.flac', name: 'p.flac', convs: [], pin: { out: 'D:/m/p [AE · old].flac', dsd: 0 } };
    globalThis.window = { __TAURI__: { core: { invoke: async () => [] } } };
    assert.equal(convertedFile(e), 'D:/m/p [AE · old].flac');
    assert.equal(convertedWith(e, entrySig(e)), null);
    e.convs = [{ sig: entrySig(e), out: 'D:/m/p [AE · now].flac' }];
    assert.equal(convertedWith(e, entrySig(e)), 'D:/m/p [AE · now].flac');
    delete globalThis.window;
    delete state.playerOutFmt;
});

test('the stamps asked and waited for; a file being written is not taken for done', async () => {
    const { resolveStamps, convertedWith, entrySig, forgetStampMatches } = await import('../src/js/library.js');
    const { state } = await import('../src/js/state.js');
    rack();
    state.playerOutFmt = 'flac';
    let asks = 0;
    globalThis.window = { __TAURI__: { core: { invoke: async (cmd, args) => {
        assert.equal(cmd, 'conv_matching');
        asks++;
        return args.sources.map(s => ({ source: s, out: s.replace('.flac', ' [AE · x].flac'), kind: 'pcm', dsd: null }));
    } } } };
    forgetStampMatches();
    const e = { path: 'D:/m/s.flac', name: 's.flac' };
    await resolveStamps([e]);
    assert.equal(asks, 1);
    assert.equal(convertedWith(e, entrySig(e)), 'D:/m/s [AE · x].flac', 'known at once, no wait for the next ask');
    await resolveStamps([e]);
    assert.equal(asks, 1, 'answered once: not asked again');
    // The same file converted again right now: its old file is no ✓.
    const before = state.convFileQueue;
    state.convFileQueue = [{ path: e.path, status: 'active', sig: entrySig(e) }];
    assert.equal(convertedWith(e, entrySig(e)), null);
    state.convFileQueue = before;
    delete globalThis.window;
    delete state.playerOutFmt;
});

test('a page loaded again keeps the playlist that plays while another is shown', () => {
    const pls = [{ id: 1, entries: [{ path: 'a', name: 'a' }, { path: 'b', name: 'b' }, { path: 'a', name: 'a' }] }, { id: 2, entries: [{ path: 'c', name: 'c' }] }];
    const queue = [{ id: 10, path: 'a', list: 1 }, { id: 11, path: 'b', list: 1 }, { id: 12, path: 'a', list: 1 }, { id: 20, path: 'c', list: 2 }];
    let n = 0;
    const held = (status, active) => heldAfterReload(queue, status, pls, active, () => n++);
    const h = held({ trackId: 11, state: 'playing' }, 2);
    assert.equal(h.plId, 1);
    assert.deepEqual(h.entries.map(e => e.trackId), [10, 11, 12]);
    assert.equal(held({ trackId: 11, state: 'playing' }, 1), null, 'the one shown needs no holding');
    assert.equal(held({ trackId: 11, state: 'stopped' }, 2), null);
    assert.equal(held({ trackId: 99, state: 'playing' }, 2), null);
    assert.equal(held(null, 2), null);
});
