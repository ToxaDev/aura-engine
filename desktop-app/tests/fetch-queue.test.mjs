import { test } from 'node:test';
import assert from 'node:assert/strict';
import { trackOfPath, createFetchQueue, QUEUE_STORE } from '../src/js/medialib/fetch-queue.js';

test('a lost file names its track: folders, a dash, a track number', () => {
    assert.deepEqual(trackOfPath('D:\\Music\\Daft Punk\\Random Access Memories\\08 - Get Lucky.flac'),
        { artist: 'Daft Punk', title: 'Get Lucky', album: 'Random Access Memories', trackNumber: 8 });
    assert.deepEqual(trackOfPath('D:/Music/Singles/Massive Attack - Teardrop.mp3'),
        { artist: 'Massive Attack', title: 'Teardrop', album: 'Singles', trackNumber: null });
    assert.equal(trackOfPath('D:/Music/x/50 Cent - In Da Club.mp3').artist, '50 Cent');
    assert.equal(trackOfPath('D:/Music/Air/1998 - Moon Safari/1-03 Kelly Watch the Stars.flac').title, 'Kelly Watch the Stars');
    assert.equal(trackOfPath('D:/Music/Air - (1998) Moon Safari/03. Kelly.flac').artist, 'Air');
    assert.deepEqual(trackOfPath('D:/Music/Michael Jackson 1991 - Dangerous/05 - Remember the Time.flac'),
        { artist: 'Michael Jackson', title: 'Remember the Time', album: 'Dangerous', trackNumber: 5 });
    assert.equal(trackOfPath('D:/Music/Blink 182 - Enema of the State/01. Dumpweed.flac').artist, 'Blink 182');
});

const memStore = () => { const m = new Map(); return { get: k => m.get(k) ?? null, set: (k, v) => m.set(k, v), m }; };

/// A source whose downloads end when the test says.
function fakeSource() {
    const open = new Map();
    let n = 0;
    return {
        open, cancelled: [],
        ready: () => true,
        get(offer, { onStart, onProgress }) {
            const id = `t${++n}`;
            onStart(id);
            onProgress(0.5, { quality: 'FLAC 16/44.1', size: 3e7, speed: 1e6, state: 'InProgress' });
            return new Promise((res, rej) => open.set(offer.track.name, { res, rej, id }));
        },
        async cancel(id) {
            this.cancelled.push(id);
            for (const [k, o] of open) if (o.id === id) { open.delete(k); o.rej(new Error('Cancelled')); }
        },
    };
}
const tick = () => new Promise(r => setImmediate(r));
const items = names => names.map(name => ({ track: { name, artist: 'A' }, origin: { path: `D:/lost/${name}.flac` } }));

test('three at a time; the next starts when one ends; arrivals are told', async () => {
    const src = fakeSource();
    const got = [];
    const q = createFetchQueue({ source: src, store: memStore(), parallel: 3, onArrived: (j, r) => got.push([j.origin.path, r.path]) });
    q.add(items(['a', 'b', 'c', 'd']));
    assert.deepEqual([...src.open.keys()], ['a', 'b', 'c']);
    assert.equal(q.list()[0].quality, 'FLAC 16/44.1');
    src.open.get('a').res({ path: 'D:/Music/A/a.flac' });
    await tick(); await tick();
    assert.deepEqual(got, [['D:/lost/a.flac', 'D:/Music/A/a.flac']]);
    assert.ok(src.open.has('d'));
    assert.equal(q.add(items(['b'])), 0, 'the same lost file is not added twice');
});

test('pause stops the transfer; resume, retry and cancel; Pause all holds the rest', async () => {
    const src = fakeSource();
    const q = createFetchQueue({ source: src, store: memStore(), parallel: 1 });
    q.add(items(['a', 'b']));
    const a = q.list()[0];
    await q.pause(a.id);
    await tick();
    assert.deepEqual(src.cancelled, ['t1']);
    assert.equal(a.state, 'paused');
    assert.ok(src.open.has('b'), 'the next one took the slot');
    src.open.get('b').rej(new Error('Nobody shares it'));
    await tick(); await tick();
    assert.equal(q.list()[1].state, 'failed');
    q.pauseAll();
    q.resume(a.id);
    assert.equal(src.open.has('a'), false, 'held');
    q.resumeAll();
    assert.ok(src.open.has('a'));
    await q.cancel(a.id);
    assert.equal(q.list().length, 1);
});

test('the queue outlives a restart: what ran waits again, finished ones are not kept', async () => {
    const store = memStore();
    const src = fakeSource();
    const q = createFetchQueue({ source: src, store, parallel: 1 });
    q.add(items(['a', 'b']));
    src.open.get('a').res({ path: 'x' });
    await tick(); await tick();
    const saved = JSON.parse(store.get(QUEUE_STORE));
    assert.deepEqual(saved.jobs.map(j => [j.track.name, j.state]), [['b', 'running']]);
    const idle = { ready: () => false, get: () => new Promise(() => {}) };
    const again = createFetchQueue({ source: idle, store });
    assert.deepEqual(again.list().map(j => [j.track.name, j.state]), [['b', 'waiting']]);
});

test('a track followed by its caller: progress, then the result; a cancel rejects', async () => {
    const src = fakeSource();
    const q = createFetchQueue({ source: src, store: memStore() });
    const seen = [];
    const p = q.fetch({ track: { name: 'x', artist: 'A' } }, { onProgress: v => seen.push(v) });
    assert.deepEqual(seen, [0.5]);
    src.open.get('x').res({ path: 'D:/Music/x.flac' });
    assert.equal((await p).path, 'D:/Music/x.flac');
    const c = q.fetch({ track: { name: 'y' } });
    await q.cancel(q.list().at(-1).id);
    await assert.rejects(c);
});

test('five at once, their starts a search gap apart', async () => {
    const { PARALLEL, SEARCH_GAP } = await import('../src/js/medialib/fetch-queue.js');
    assert.equal(PARALLEL, 5);
    const src = fakeSource();
    let t = 0;
    const timers = [];
    const q = createFetchQueue({ source: src, store: memStore(), gap: SEARCH_GAP, now: () => t, later: (fn, ms) => { timers.push({ fn, at: t + ms }); return timers.length; } });
    q.add([1, 2, 3].map(n => ({ track: { name: `t${n}`, artist: 'a' }, origin: { path: `p${n}` } })));
    await new Promise(r => setTimeout(r, 0));
    assert.equal(q.list().filter(j => j.state === 'running').length, 1);
    assert.equal(timers.length, 1);
    t = timers[0].at; timers.shift().fn();
    await new Promise(r => setTimeout(r, 0));
    assert.equal(q.list().filter(j => j.state === 'running').length, 2);
});
