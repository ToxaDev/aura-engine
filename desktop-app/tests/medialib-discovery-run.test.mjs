// Discovery's list played down (medialib/discovery-run.js, Anton 24.12):
// the next tracks are fetched ahead and put into the queue after the ones
// above them; a track nowhere to be had is skipped; a next one still
// downloading at the end plays once it is in; repeat one fetches nothing.

import test from 'node:test';
import assert from 'node:assert/strict';

import { createDiscoveryRun, AHEAD } from '../src/js/medialib/discovery-run.js';

const flush = () => new Promise(r => setImmediate(r));

function rig({ local = {}, sources = {}, repeat = 'off' } = {}) {
    const items = ['a', 'b', 'c', 'd', 'e'].map(n => ({ title: n }));
    const st = { status: null, repeat, placed: [], played: [], fetched: [], pending: new Map(), seq: 0, picks: 0, cancelledIds: [] };
    const deps = {
        status: () => st.status,
        playingPath: s => s?.path ?? null,
        repeat: () => st.repeat,
        find: async t => (local[t.title] ? { path: local[t.title] } : null),
        offerFor: async t => (sources[t.title] === 'none' ? null : { source: { id: 'courier' }, t }),
        fetchQueue: {
            list: () => [],
            find: track => (st.pending.has(track.title) ? { id: `j-${track.title}`, state: 'running' } : null),
            cancel: id => {
                st.cancelledIds.push(id);
                const n = id.slice(2);
                const why = new Error('cancelled'); why.cancelled = true;
                st.pending.get(n)?.rej(why); st.pending.delete(n);
            },
            fetch: ({ track }) => {
                st.fetched.push(track.title);
                if (sources[track.title] === 'fail') return Promise.reject(new Error('x'));
                return new Promise((res, rej) => st.pending.set(track.title, { res, rej }));
            },
        },
        placeAfter: (path, after) => { st.placed.push([path, after[0] ?? null]); return true; },
        playAt: (paths, at) => { st.played.push([paths, at]); },
        every: () => 1, stop: () => {},
        transport: () => st.seq,
        picks: () => st.picks,
    };
    const run = createDiscoveryRun(deps);
    const playing = (path, pos = 10, dur = 200) => { st.status = { state: 'playing', path, positionS: pos, durationS: dur }; };
    const stopped = () => { st.status = { state: 'stopped' }; };
    const arrive = (n, path) => { st.pending.get(n).res({ path }); st.pending.delete(n); };
    const cancel = n => { const why = new Error('cancelled'); why.cancelled = true; st.pending.get(n).rej(why); st.pending.delete(n); };
    return { items, st, run, playing, stopped, arrive, cancel };
}

test('while a row plays, the next ones are fetched and go into the queue after it', async () => {
    const { items, st, run, playing, arrive } = rig({ local: { a: 'A.flac' } });
    run.start(items, 0, new Map([[0, 'A.flac']]));
    playing('A.flac');
    await run.tick(); await flush(); await flush();
    assert.deepEqual(st.fetched, ['b', 'c'], `${AHEAD} ahead`);
    arrive('b', 'B.flac'); await flush();
    assert.deepEqual(st.placed, [['B.flac', 'A.flac']]);
    arrive('c', 'C.flac'); await flush();
    assert.deepEqual(st.placed[1], ['C.flac', 'B.flac']);
    // B plays: D comes next.
    playing('B.flac'); await run.tick(); await flush(); await flush();
    assert.deepEqual(st.fetched, ['b', 'c', 'd']);
});

test('nothing is fetched before the pressed row plays, nor with repeat one', async () => {
    const { items, st, run, playing } = rig({ repeat: 'one' });
    run.start(items, 0);
    playing('other.flac'); await run.tick(); await flush();
    assert.deepEqual(st.fetched, []);
    run.learn(items, 0, 'A.flac');
    playing('A.flac'); await run.tick(); await flush();
    assert.deepEqual(st.fetched, [], 'repeat one: nothing ahead');
});

test('a track no source has is skipped, the one after it fetched in its place', async () => {
    const { items, st, run, playing } = rig({ sources: { b: 'none', c: 'fail' } });
    run.start(items, 0, new Map([[0, 'A.flac']]));
    playing('A.flac'); await run.tick();
    for (let i = 0; i < 6; i++) await flush();
    assert.deepEqual(st.fetched, ['c', 'd', 'e']);
});

test('the next one still downloading at the end plays the moment it is in', async () => {
    const { items, st, run, playing, stopped, arrive } = rig();
    run.start(items, 0, new Map([[0, 'A.flac']]));
    playing('A.flac', 198, 200); await run.tick(); await flush(); await flush();
    stopped(); await run.tick();
    arrive('b', 'B.flac'); await flush();
    assert.deepEqual(st.placed, [], 'played, not queued');
    assert.deepEqual(st.played, [[['A.flac', 'B.flac'], 1]]);
});

test('Stop mid-track, or another track put on, ends the run', async () => {
    const r1 = rig();
    r1.run.start(r1.items, 0, new Map([[0, 'A.flac']]));
    r1.playing('A.flac', 50, 200); await r1.run.tick();
    r1.stopped(); await r1.run.tick();
    assert.equal(r1.run.current(), null);

    const r2 = rig();
    r2.run.start(r2.items, 0, new Map([[0, 'A.flac']]));
    r2.playing('A.flac'); await r2.run.tick();
    r2.playing('elsewhere.flac'); await r2.run.tick();
    assert.equal(r2.run.current(), null);
});

test('while the pressed row plays as it downloads, the next ones are fetched; at the stream end the next plays', async () => {
    // Anton 25.12: the pressed row streamed and nothing under it was fetched.
    const { items, st, run, playing, stopped, arrive } = rig();
    run.start(items, 0);
    playing('aura-growing:9:C:\\dl\\a.flac', 30, 0);
    await run.tick(); await flush(); await flush();
    assert.deepEqual(st.fetched, ['b', 'c']);
    arrive('b', 'B.flac'); await flush();
    run.learn(items, 0, 'A.flac');
    stopped(); await run.tick(); await flush();
    assert.deepEqual(st.played.at(-1), [['A.flac', 'B.flac'], 1], 'B plays after the stream ended by itself');
});

test('Stop pressed while the row plays as it downloads ends the run', async () => {
    const { items, st, run, playing, stopped, arrive } = rig();
    run.start(items, 0);
    playing('aura-growing:9:C:\\dl\\a.flac', 30, 0);
    await run.tick(); await flush(); await flush();
    arrive('b', 'B.flac'); await flush();
    st.seq += 1;
    stopped(); await run.tick(); await flush();
    assert.equal(run.current(), null);
    assert.equal(st.played.length, 0);
});

test('Cancel of a download ahead ends the run: nothing more is fetched, the other one ahead is cancelled (Anton 30.12)', async () => {
    const { items, st, run, playing, cancel } = rig({ local: { a: 'A.flac' } });
    run.start(items, 0, new Map([[0, 'A.flac']]));
    playing('A.flac');
    await run.tick(); await flush(); await flush();
    assert.deepEqual(st.fetched, ['b', 'c']);
    cancel('b'); await flush(); await flush();
    assert.equal(run.current(), null, 'the run is over');
    assert.deepEqual(st.cancelledIds, ['j-c'], 'its other download ahead goes too');
    await run.tick(); await flush();
    assert.deepEqual(st.fetched, ['b', 'c'], 'd is never fetched');
});

test('Stop mid-track ends the run and cancels its downloads ahead', async () => {
    const { items, st, run, playing, stopped } = rig({ local: { a: 'A.flac' } });
    run.start(items, 0, new Map([[0, 'A.flac']]));
    playing('A.flac', 30, 200);
    await run.tick(); await flush(); await flush();
    stopped(); st.seq++;
    await run.tick(); await flush();
    assert.equal(run.current(), null);
    assert.deepEqual(st.cancelledIds.sort(), ['j-b', 'j-c']);
});

test('Stop while the next one is waited for ends the run', async () => {
    const { items, st, run, playing, stopped } = rig({ local: { a: 'A.flac' } });
    run.start(items, 0, new Map([[0, 'A.flac']]));
    playing('A.flac', 198, 200);
    await run.tick(); await flush(); await flush();
    stopped();
    await run.tick(); await flush();
    assert.ok(run.current(), 'its end: b is waited for');
    st.seq++;
    await run.tick(); await flush();
    assert.equal(run.current(), null, 'a press while waiting ends it');
});

test('a track chosen by hand in the queue ends the run, even one of its own: nothing more is fetched or queued (Anton 1.1.2027)', async () => {
    const { items, st, run, playing, arrive } = rig();
    run.start(items, 0, new Map([[0, 'A.flac']]));
    playing('A.flac'); await run.tick(); await flush(); await flush();
    arrive('b', 'B.flac'); await flush();
    assert.deepEqual(st.fetched, ['b', 'c']);
    st.picks++; playing('B.flac');
    await run.tick(); await flush(); await flush();
    assert.equal(run.current(), null);
    assert.deepEqual(st.fetched, ['b', 'c'], 'nothing more');
    assert.deepEqual(st.cancelledIds, ['j-c'], 'the one on its way is cancelled');
    assert.deepEqual(st.placed.map(x => x[0]), ['B.flac']);
});

test('a download that arrives after a choice by hand, before the next look, stays out of the queue', async () => {
    const { items, st, run, playing, arrive } = rig();
    run.start(items, 0, new Map([[0, 'A.flac']]));
    playing('A.flac'); await run.tick(); await flush(); await flush();
    st.picks++;
    arrive('b', 'B.flac'); await flush();
    assert.deepEqual(st.placed, []);
    assert.equal(run.current(), null);
});

test('Next in the player keeps the list going', async () => {
    const { items, st, run, playing, arrive } = rig();
    run.start(items, 0, new Map([[0, 'A.flac']]));
    playing('A.flac'); await run.tick(); await flush(); await flush();
    arrive('b', 'B.flac'); await flush();
    st.seq++; playing('B.flac'); await run.tick(); await flush(); await flush();
    assert.deepEqual(st.fetched, ['b', 'c', 'd']);
});
