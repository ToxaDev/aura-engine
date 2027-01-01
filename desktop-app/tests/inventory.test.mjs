// What the filters on disk can play, and the ladder of taps and FS.
//
// Run with:  node --test "desktop-app/tests/**/*.test.mjs"

import test from 'node:test';
import assert from 'node:assert/strict';

import {
    inventory, comboAvailable, tapsAvailable,
    tapIndexFromSaved, TAP_PRESETS, FS_PRESETS, minFs, offered, fsForTaps, tapsForFs
} from '../src/js/inventory.js';

const K5 = 5_000;
const M1 = 1_000_000, M5 = 5_000_000, M10 = 10_000_000, M30 = 30_000_000;
const FS8_RATES = [352800, 384000];
const ALL_RATES = [88200, 96000, 176400, 192000, 352800, 384000, 705600, 768000, 1411200, 1536000];
const M100 = 100_000_000, M300 = 300_000_000, M500 = 500_000_000, G1 = 1_000_000_000;

/// Load the module's inventory with a hand-built matrix, the way the backend
/// would after scanning a particular set of extracted packs.
function install(spec) {
    inventory.cells.clear();
    inventory.known = true;
    for (const [taps, rates, phases = 'both'] of spec) {
        const byRate = new Map();
        for (const rate of rates) {
            byRate.set(rate, {
                linear: phases !== 'minimum',
                minimum: phases !== 'linear'
            });
        }
        inventory.cells.set(taps, byRate);
    }
}

test('Hybrid-Phase needs the minimum-phase half of the pair', () => {
    install([[M10, FS8_RATES, 'linear']]);
    assert.equal(comboAvailable(M10, 8, false), true);
    assert.equal(comboAvailable(M10, 8, true), false);
});

test('one rate family is enough to offer the multiplier', () => {
    // The 30M packs are split by family: a user may hold only the 44.1 half.
    install([[M30, [352800]]]);
    assert.equal(comboAvailable(M30, 8, false), true);
    // The per-file pre-flight is what catches a 48 kHz source against this.
});

test('an unanswered probe marks nothing and moves nothing', () => {
    install([]);
    inventory.known = false;
    // Every combination has to read as available, or the app would relocate a
    // user off settings whose filters are in fact right there — every one that
    // is a setting at all (a long rung below its FS never is).
    for (const taps of TAP_PRESETS) {
        for (const fs of FS_PRESETS) {
            assert.equal(comboAvailable(taps, fs, false), offered(taps, fs));
            assert.equal(comboAvailable(taps, fs, true), offered(taps, fs));
        }
    }
});

test('the ladder starts at 5k and keeps the long rungs in order', () => {
    assert.deepEqual(TAP_PRESETS, [K5, M1, M5, M10, M30, 2_000_000_000, 2_000_000_001]);
    assert.deepEqual(FS_PRESETS, [2, 4, 8, 16, 32]);
});

test('every rung and Auto is offered at every FS (2.0.1: the stored 100M..1G are gone)', () => {
    for (const taps of TAP_PRESETS) {
        assert.equal(minFs(taps), 2, `${taps}`);
        for (const fs of FS_PRESETS) {
            assert.equal(offered(taps, fs), true, `${taps} FS${fs}`);
            assert.equal(fsForTaps(taps, fs), fs);
            assert.equal(tapsForFs(taps, fs), taps);
        }
    }
    // Auto is made by formula: available with nothing installed.
    install([[M30, ALL_RATES]]);
    assert.equal(comboAvailable(2_000_000_000, 2, true), true);
    assert.equal(comboAvailable(2_000_000_001, 32, true), true);
});

test('a saved 100M..1G moves to Auto Shift, the grid those rungs had', () => {
    const shift = TAP_PRESETS.indexOf(2_000_000_001);
    for (const n of [M100, 180_000_000, M300, M500, G1]) assert.equal(tapIndexFromSaved({ convTapCount: n }), shift);
    assert.equal(tapIndexFromSaved({ convTapCount: 2_000_000_000 }), TAP_PRESETS.indexOf(2_000_000_000));
    assert.equal(tapIndexFromSaved({ convTapCount: M30 }), 4);
});

test('a tap setting saved as a slider position before 1.2.7 keeps its filter', () => {
    // Position 0..3 meant 1M/5M/10M/30M. Read against the new ladder
    // unchanged, every returning user would drop one rung — 30M to 10M.
    const cases = [[0, M1], [1, M5], [2, M10], [3, M30], ['3', M30], [9, M30]];
    for (const [pos, taps] of cases) {
        assert.equal(TAP_PRESETS[tapIndexFromSaved({ convTaps: pos })], taps, `old position ${pos}`);
    }
});

test('a tap setting saved as a count is taken as it is', () => {
    for (const taps of TAP_PRESETS) {
        assert.equal(TAP_PRESETS[tapIndexFromSaved({ convTapCount: taps })], taps);
    }
    // The count wins over a leftover position from an older save.
    assert.equal(TAP_PRESETS[tapIndexFromSaved({ convTapCount: K5, convTaps: 3 })], K5);
    // A count off the ladder falls back to the position, then to nothing.
    assert.equal(TAP_PRESETS[tapIndexFromSaved({ convTapCount: 65536, convTaps: 1 })], M5);
    assert.equal(tapIndexFromSaved({ convTapCount: 65536 }), null);
    assert.equal(tapIndexFromSaved({}), null);
});

