// The output device's ceiling as the page learns it (devceiling.js): a PCM
// stream held below the rack's FS, once the rack has stood, is kept per
// device; the strip's FS cell says it (rackstrip.js).

import test from 'node:test';
import assert from 'node:assert/strict';

import { makeCeilings, playedFs, SETTLE_MS, ceilingRate } from '../src/js/devceiling.js';
import { stripCells } from '../src/js/rackstrip.js';

const mem = () => { const m = new Map(); return { getItem: k => m.get(k) ?? null, setItem: (k, v) => m.set(k, v) }; };
const st = (outRate, extra = {}) => ({ state: 'playing', outRate, ...extra });
const A100 = 'a100';

test('the FS a PCM status plays at', () => {
    assert.equal(playedFs(st(192000)), 4);
    assert.equal(playedFs(st(176400)), 4);
    assert.equal(playedFs(st(705600)), 16);
    assert.equal(playedFs(st(96000)), 2);
    assert.equal(playedFs({ state: 'stopped', outRate: 192000 }), 0);
    assert.equal(playedFs(st(352800, { dsd: { rateHz: 11289600 } })), 0, 'DSD sets its own FS');
});

test('an A100 at FS8 plays FS4, 192 kHz: kept once the rack has stood', () => {
    const c = makeCeilings(mem());
    assert.equal(c.learn(st(192000), { rackFs: 8, deviceId: A100, now: 0 }), false, 'the old stream may still play');
    assert.equal(c.get(A100), null);
    assert.equal(c.learn(st(192000), { rackFs: 8, deviceId: A100, now: SETTLE_MS }), true);
    assert.deepEqual(c.get(A100), { fs: 4, rate: 192000 });
    assert.equal(c.above(A100, 16), true);
    assert.equal(c.above(A100, 4), false);
    assert.equal(c.get('mojo'), null, 'per device');
    assert.equal(ceilingRate(c.get(A100)), '192 kHz');
});

test('a switch FS2 -> FS8 on a device that takes it is not a ceiling', () => {
    const c = makeCeilings(mem());
    c.learn(st(88200), { rackFs: 2, deviceId: 'mojo', now: 0 });
    c.learn(st(88200), { rackFs: 8, deviceId: 'mojo', now: 100 });
    c.learn(st(88200), { rackFs: 8, deviceId: 'mojo', now: 1500 });
    c.learn(st(352800), { rackFs: 8, deviceId: 'mojo', now: 2000 });
    c.learn(st(352800), { rackFs: 8, deviceId: 'mojo', now: 9000 });
    assert.equal(c.get('mojo'), null);
});

test('a pending rebuild or BIT-PERFECT teaches nothing; a higher stream lifts the ceiling', () => {
    const c = makeCeilings(mem());
    c.learn(st(96000), { rackFs: 8, deviceId: A100, now: 0 });
    assert.equal(c.learn(st(96000, { pending: 'x' }), { rackFs: 8, deviceId: A100, now: 9000 }), false);
    assert.equal(c.learn(st(44100), { rackFs: 8, deviceId: A100, bitPerfect: true, now: 9000 }), false);
    c.learn(st(96000), { rackFs: 8, deviceId: A100, now: 9000 });
    assert.deepEqual(c.get(A100), { fs: 2, rate: 96000 });
    c.learn(st(192000), { rackFs: 8, deviceId: A100, now: 9500 });
    assert.deepEqual(c.get(A100), { fs: 4, rate: 192000 }, 'lifted, still below FS8');
    c.learn(st(384000), { rackFs: 8, deviceId: A100, now: 9600 });
    assert.equal(c.get(A100), null, 'the device takes the rack\'s FS: no ceiling');
});

test('kept between sessions', () => {
    const store = mem();
    const c = makeCeilings(store);
    c.learn(st(192000), { rackFs: 16, deviceId: A100, now: 0 });
    c.learn(st(192000), { rackFs: 16, deviceId: A100, now: SETTLE_MS });
    assert.deepEqual(makeCeilings(store).get(A100), { fs: 4, rate: 192000 });
});

const AS_SHIPPED = { fs: 8, taps: 30000000, custom: null, gpu: true, gpuNone: null, aa: true, apod: '0', hr: '-0.5', missing: false };
const fsCell = r => stripCells({ ...AS_SHIPPED, ...r }).find(c => c.id === 'fs');

test('the strip\'s FS cell: above the ceiling it says the device\'s max', () => {
    const c = fsCell({ ceiling: { fs: 4, rate: 192000 } });
    assert.equal(c.value, 'FS8');
    assert.equal(c.sub, 'max 192k');
    assert.equal(c.cls, 'capped');
    assert.match(c.tip, /FS8 is set, but the output device takes no more than 192 kHz: the player plays at ×4, 192 kHz/);
    assert.equal(fsCell({ fs: 4, ceiling: { fs: 4, rate: 192000 } }).sub, undefined);
    assert.equal(fsCell({}).cls, '');
});

test('listening: the FS that plays, held to the ceiling, and why', () => {
    const c = fsCell({ fs: 16, ceiling: { fs: 4, rate: 192000 }, playing: { fs: 4, rate: 192000, dsd: null } });
    assert.equal(c.value, 'FS4');
    assert.equal(c.sub, 'max 192k');
    assert.match(c.tip, /FS16 is set/);
    const free = fsCell({ fs: 8, playing: { fs: 8, rate: 384000, dsd: null } });
    assert.equal(free.value, 'FS8');
    assert.equal(free.cls, '');
});
