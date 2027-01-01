// The playlist goes on where the last session stopped (resume-point.js):
// the point kept while it plays, and the start that makes it ready.
//
// Run with:  node --test "desktop-app/tests/**/*.test.mjs"

import test from 'node:test';
import assert from 'node:assert/strict';

import { pointOf, createKeeper, readPoint, resumeAtStart, RESUME_KEY } from '../src/js/resume-point.js';

const row = { id: 7, path: 'D:\\Music\\a.flac', trackId: 70 };

test('a playing or paused file of a playlist is kept; a stream, the input and a stop are not', () => {
    assert.deepEqual(pointOf({ state: 'playing', trackId: 70, positionS: 95.04, durationS: 300 }, row, 2),
        { list: 2, path: row.path, at: 95 });
    assert.equal(pointOf({ state: 'stopped', trackId: 70 }, row, 2), null);
    assert.equal(pointOf({ state: 'playing', trackId: 70, radio: {} }, row, 2), null);
    assert.equal(pointOf({ state: 'playing', trackId: 70, input: { listening: true } }, row, 2), null);
    assert.equal(pointOf({ state: 'playing', trackId: 70 }, { ...row, path: 'https://x/y.flac' }, 2), null);
    assert.equal(pointOf({ state: 'playing', trackId: 70 }, row, null), null);
    // its last seconds: kept from its start
    assert.equal(pointOf({ state: 'paused', trackId: 70, positionS: 298, durationS: 300 }, row, 2).at, 0);
});

test('the keeper writes a new track or a pause at once, the seconds now and then', () => {
    const kept = [];
    let t = 0;
    const keep = createKeeper({ set: (k, v) => kept.push([k, JSON.parse(v)]) }, () => t);
    const p = at => ({ list: 1, path: 'a', at });
    keep(p(1), 'playing');
    t = 1000; keep(p(2), 'playing');
    t = 3500; keep(p(4), 'playing');
    t = 3600; keep(p(4.1), 'paused');
    t = 3700; keep({ list: 1, path: 'b', at: 0 }, 'playing');
    keep(null, 'stopped');
    assert.deepEqual(kept.map(([, v]) => [v.path, v.at]), [['a', 1], ['a', 4], ['a', 4.1], ['b', 0]]);
    assert.ok(kept.every(([k]) => k === RESUME_KEY));
});

test('a kept point is read back; junk is none', () => {
    const st = v => ({ get: () => v });
    assert.deepEqual(readPoint(st('{"list":3,"path":"p","at":12.5}')), { list: 3, path: 'p', at: 12.5 });
    assert.equal(readPoint(st('')), null);
    assert.equal(readPoint(st('{oops')), null);
    assert.equal(readPoint(st('{"list":3}')), null);
});

function deps(o = {}) {
    let t = 0;
    const did = { cued: null, shown: null, switched: null };
    const d = {
        point: { list: 1, path: 'd:/music/A.flac', at: 42 },
        clock: () => t,
        wait: async ms => { t += ms; },
        ready: () => true,
        activeId: () => 1,
        hasList: () => true,
        switchTo: id => { did.switched = id; },
        list: () => [{ id: 7, path: 'D:\\Music\\a.flac', trackId: 70 }],
        status: () => ({ state: 'stopped' }),
        exists: async () => true,
        cue: async (id, at) => { did.cued = [id, at]; return true; },
        show: id => { did.shown = id; },
        ...o,
    };
    return { d, did };
}

test('at the start the track is made ready where it stopped and its row shown', async () => {
    const { d, did } = deps();
    assert.equal(await resumeAtStart(d), 'cued');
    assert.deepEqual(did.cued, [70, 42]);
    assert.equal(did.shown, 7);
});

test('a file not on disk only has its row shown', async () => {
    const { d, did } = deps({ exists: async () => false });
    assert.equal(await resumeAtStart(d), 'shown');
    assert.equal(did.cued, null);
    assert.equal(did.shown, 7);
});

test('something played meanwhile is left alone', async () => {
    const { d, did } = deps({ status: () => ({ state: 'playing' }) });
    assert.equal(await resumeAtStart(d), 'none');
    assert.equal(did.cued, null);
    assert.equal(did.shown, null);
});

test('the kept playlist is opened when another one is shown; a deleted one is none', async () => {
    let active = 2;
    const { d, did } = deps({ activeId: () => active, switchTo: id => { active = id; } });
    assert.equal(await resumeAtStart(d), 'cued');
    assert.equal(active, 1);
    const gone = deps({ activeId: () => 2, hasList: () => false });
    assert.equal(await resumeAtStart(gone.d), 'none');
    assert.equal(gone.did.shown, null);
    void did;
});

test('the start waits for the rows and their tracks', async () => {
    let n = 0;
    const { d, did } = deps({
        list: () => (++n < 3 ? [] : n < 5 ? [{ id: 7, path: 'D:/Music/a.flac', trackId: null }] : [{ id: 7, path: 'D:/Music/a.flac', trackId: 70 }]),
    });
    assert.equal(await resumeAtStart(d), 'cued');
    assert.deepEqual(did.cued, [70, 42]);
});

test('no point, nothing done', async () => {
    const { d, did } = deps({ point: null });
    assert.equal(await resumeAtStart(d), 'none');
    assert.equal(did.shown, null);
});
