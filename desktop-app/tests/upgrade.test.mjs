// Upgrade: a track that is on disk goes through the download queue
// (medialib/fetch-queue.js) and the Soulseek source (discovery-courier.js);
// only a copy better than the file is fetched, and it takes the file's place.

import './en-locale.mjs';
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { upgradeItem, betterThanOf, createFetchQueue, metaOf, rowStatus, QUEUE_TEXTS, QUEUE_STORE } from '../src/js/medialib/fetch-queue.js';
import { createCourierSource, COURIER_TEXTS, fetchError, searchPlanOf } from '../src/js/medialib/discovery-courier.js';

const memStore = () => { const m = new Map(); return { get: k => m.get(k) ?? null, set: (k, v) => m.set(k, v), m }; };
const tick = () => new Promise(r => setImmediate(r));

test('a library row is an Upgrade item: its tags name the track, its quality is what to beat', () => {
    const it = upgradeItem({ path: 'D:\\Music\\Air\\Moon Safari\\03 - Kelly.mp3', title: 'Kelly Watch the Stars', artist: 'Air', album: 'Moon Safari', trackNo: 3, tag: 'MP3', kbps: 128, rate: 44100 });
    assert.deepEqual(it.track, { name: 'Kelly Watch the Stars', artist: 'Air', album: 'Moon Safari', trackNumber: 3 });
    assert.deepEqual(it.origin, { kind: 'upgrade', path: 'D:\\Music\\Air\\Moon Safari\\03 - Kelly.mp3', betterThan: { codec: 'mp3', bits: null, rate: 44100, kbps: 128, title: 'Kelly Watch the Stars', artist: 'Air' } });
    // PCM: bits and rate from its tag when the row has no rate; DSD by its tag.
    assert.deepEqual(betterThanOf({ path: 'x/a.FLAC', tag: '24/96', kbps: 2400 }), { codec: 'flac', bits: 24, rate: 96000, kbps: 2400 });
    assert.deepEqual(betterThanOf({ path: 'x/a.flac', tag: '16/44.1' }), { codec: 'flac', bits: 16, rate: 44100, kbps: null });
    assert.equal(betterThanOf({ path: 'x/a.dsf', tag: 'DSD64', dsd: true }).codec, 'dsd');
    // A playlist's row knows its path only: the track is read from it.
    const pl = upgradeItem({ path: 'D:/Music/Daft Punk/RAM/08 - Get Lucky.mp3', name: '08 - Get Lucky.mp3' });
    assert.deepEqual(pl.track, { name: 'Get Lucky', artist: 'Daft Punk', album: 'RAM', trackNumber: 8 });
    assert.deepEqual(pl.origin.betterThan, { codec: 'mp3', bits: null, rate: null, kbps: null, title: 'Get Lucky', artist: 'Daft Punk' });
});

/// A source that answers each track as the test says.
function upSource(answer) {
    const asked = [];
    return {
        asked,
        ready: () => true,
        async get(offer, opts) {
            asked.push(opts);
            opts.onStart?.('t1');
            opts.onProgress?.(0, { state: 'Started', quality: 'FLAC 16/44.1', size: 3e7 });
            return answer(offer.track);
        },
    };
}

test('the queue asks only for a better copy, in the file\'s place; nothing better ends without an error', async () => {
    const src = upSource(t => {
        if (t.name === 'Best') { const e = new Error(COURIER_TEXTS.noBetter); e.noBetter = true; throw e; }
        return { path: 'D:\\Music\\A\\Better.flac', quality: 'FLAC 16/44.1' };
    });
    const store = memStore();
    const arrived = [];
    const q = createFetchQueue({ source: src, store, parallel: 2, onArrived: (j, r) => arrived.push([j.origin.path, r.path]) });
    const best = upgradeItem({ path: 'D:\\Music\\A\\Best.flac', title: 'Best', artist: 'A', tag: '24/96' });
    const up = upgradeItem({ path: 'D:\\Music\\A\\Better.mp3', title: 'Better', artist: 'A', tag: 'MP3', kbps: 128, rate: 44100 });
    assert.equal(q.add([best, up]), 2);
    await tick(); await tick();
    assert.deepEqual(src.asked.map(o => [o.replace, o.betterThan]), [
        ['D:\\Music\\A\\Best.flac', { codec: 'flac', bits: 24, rate: 96000, kbps: null, title: 'Best', artist: 'A' }],
        ['D:\\Music\\A\\Better.mp3', { codec: 'mp3', bits: null, rate: 44100, kbps: 128, title: 'Better', artist: 'A' }],
    ]);
    const [b, u] = q.list();
    assert.equal(b.state, 'best');
    assert.equal(b.why, null);
    assert.equal(metaOf(b), QUEUE_TEXTS.best);
    assert.equal(rowStatus(b), QUEUE_TEXTS.best);
    assert.equal(QUEUE_TEXTS.best, 'Already the best copy found');
    assert.equal(u.state, 'done');
    assert.equal(metaOf(u), 'Upgraded to FLAC 16/44.1');
    assert.deepEqual(arrived, [['D:\\Music\\A\\Better.mp3', 'D:\\Music\\A\\Better.flac']], 'only the upgraded one arrives');
    // Both are finished: not kept over a restart, cleared with the done ones, and may be asked again.
    assert.deepEqual(JSON.parse(store.get(QUEUE_STORE)).jobs, []);
    q.clearDone();
    assert.equal(q.list().length, 0);
    assert.equal(q.add([best]), 1);
});

test('an Upgrade waiting or searching says it is one', () => {
    const j = { state: 'waiting', origin: { kind: 'upgrade', path: 'x.mp3' } };
    assert.equal(metaOf(j), `${QUEUE_TEXTS.upgrade} · ${QUEUE_TEXTS.waiting}`);
    assert.equal(metaOf({ ...j, state: 'running' }), `${QUEUE_TEXTS.upgrade} · ${QUEUE_TEXTS.searching}`);
    assert.equal(metaOf({ state: 'done', origin: { kind: 'restore', path: 'x' } }), QUEUE_TEXTS.done);
});

function mockApp(answers) {
    const calls = [];
    const invoke = async (cmd, args) => {
        calls.push([cmd, args]);
        const a = answers[cmd];
        return typeof a === 'function' ? a(args) : a;
    };
    return { invoke, listen: async () => () => {}, calls };
}
const ROOTS = async () => ['D:\\Music'];
// No breath between searches here (the app's turn keeps 4 s between them).
const now = fn => fn();

test('Soulseek: the file to beat goes with every search; a better copy replaces the file, not into a music folder', async () => {
    const have = { codec: 'mp3', bits: null, rate: 44100, kbps: 128 };
    const app = mockApp({
        courier_fetch: { status: 'Started', id: 'd1', quality: 'FLAC 16/44.1', size: 100 },
        courier_wait: { state: 'Succeeded', path: 'D:\\dl\\peer\\Song.flac' },
        lib_replace_track: ({ ask }) => ({ path: ask.old.replace(/\.mp3$/, '.flac') }),
    });
    const src = createCourierSource({ ...app, roots: ROOTS, store: memStore(), searchTurn: now });
    const r = await src.get({ track: { name: 'Song', artist: 'A' } }, { track: { name: 'Song', artist: 'A' }, betterThan: have, replace: 'D:\\Music\\A\\Song.mp3' });
    assert.deepEqual(app.calls.find(c => c[0] === 'courier_fetch')[1], { query: 'A Song', title: 'Song', betterThan: have });
    assert.deepEqual(app.calls.find(c => c[0] === 'lib_replace_track')[1], { ask: { old: 'D:\\Music\\A\\Song.mp3', source: 'D:\\dl\\peer\\Song.flac' } });
    assert.ok(!app.calls.some(c => c[0] === 'lib_import_track'));
    assert.equal(r.path, 'D:\\Music\\A\\Song.flac');
    assert.equal(r.replaced, 'D:\\Music\\A\\Song.mp3');
});

test('Soulseek: copies found but none better is "Already the best copy found", whatever the later searches say', async () => {
    const t = { name: 'Some Long Song', artist: 'Artist' };
    assert.ok(searchPlanOf(t).length >= 2, 'more than one search');
    let n = 0;
    const app = mockApp({ courier_fetch: () => (n++ === 0 ? { status: 'NoBetter', found: 5 } : { status: 'NotFound' }) });
    const src = createCourierSource({ ...app, roots: ROOTS, store: memStore(), searchTurn: now });
    await assert.rejects(src.get({ track: t }, { track: t, betterThan: { codec: 'flac', bits: 24, rate: 96000 }, replace: 'D:\\x.flac' }),
        e => e.noBetter === true && e.message === 'Already the best copy found');
    assert.equal(app.calls.filter(c => c[0] === 'courier_fetch').length, searchPlanOf(t).length, 'every search is tried for a better one');
    // Nothing found at all is still "not found".
    const none = createCourierSource({ ...mockApp({ courier_fetch: { status: 'NotFound' } }), roots: ROOTS, store: memStore(), searchTurn: now });
    await assert.rejects(none.get({ track: t }, { track: t, betterThan: {}, replace: 'D:\\x.flac' }), e => !e.noBetter && e.message === COURIER_TEXTS.notFound);
    assert.equal(fetchError({ status: 'NoBetter' }), COURIER_TEXTS.noBetter);
});

import { convRowOf, tabCount } from '../src/js/medialib/fetch-queue.js';

test('a converting file is a row with its percent, done and failed ones end', () => {
    assert.equal(convRowOf({ path: 'E:\\m\\a.flac', status: 'active', filePct: 42.4 }).state, 'running');
    assert.equal(convRowOf({ path: 'E:\\m\\a.flac', status: 'active', filePct: 42.4 }).bar, 0.424);
    assert.equal(convRowOf({ path: 'E:\\m\\a.flac', status: 'active' }).name, 'a.flac');
    assert.equal(convRowOf({ status: 'pending' }).state, 'waiting');
    assert.equal(convRowOf({ status: 'done' }).bar, 1);
    assert.equal(convRowOf({ status: 'done', badge: 2 }).state, 'skipped');
    assert.equal(convRowOf({ status: 'error', errorMsg: 'x' }).state, 'failed');
    assert.equal(tabCount(2, 5), '2/5');
    assert.equal(tabCount(0, 5), '5');
    assert.equal(tabCount(0, 0), '');
});
