import { test } from 'node:test';
import assert from 'node:assert/strict';
import { trackOfPath, renamedOf, createFetchQueue, QUEUE_STORE, trackKey, goneJob, needlessJob } from '../src/js/medialib/fetch-queue.js';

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

test('a lost file: folders that name nothing are no artist, "_amp_" is "&"', () => {
    assert.deepEqual(trackOfPath('E:\\MUSIC\\Македонский Ваня Граждане Бандиты.mp3'),
        { artist: '', title: 'Македонский Ваня Граждане Бандиты', album: '', trackNumber: null });
    assert.deepEqual(trackOfPath('E:\\MUSIC\\REL_amp_Artemis_Delta-NIGHT_CITY.mp3'),
        { artist: 'REL & Artemis Delta', title: 'NIGHT CITY', album: '', trackNumber: null });
    assert.deepEqual(trackOfPath('E:\\MUSIC\\morgenshtern-amp-klava-koka-mne-pokh.mp3'),
        { artist: '', title: 'morgenshtern & klava koka mne pokh', album: '', trackNumber: null });
    const cd = trackOfPath('E:\\MUSIC\\Jamiroquai\\Hits Unmixed\\CD2\\05 Cosmic Girl.mp3');
    assert.deepEqual(cd, { artist: 'Jamiroquai', title: 'Cosmic Girl', album: 'Hits Unmixed', trackNumber: 5 });
    assert.equal(trackOfPath('D:/Downloads/Ken Carson - Till I Die.mp3').artist, 'Ken Carson');
    assert.deepEqual(trackOfPath('E:/MUSIC/Jamiroquai/Hits Unmixed/CD2 - Cosmic Girl.mp3'),
        { artist: 'Jamiroquai', title: 'Cosmic Girl', album: 'Hits Unmixed', trackNumber: null });
    assert.equal(trackOfPath('D:/Music/AC_DC - Back_In_Black.mp3').title, 'Back In Black');
    assert.equal(trackOfPath('D:/Music/Jay-Z/Jay-Z - Empire State of Mind.mp3').artist, 'Jay-Z');
});

test('a lost file kept in the queue from before is named again from its path', () => {
    const old = { id: 1, state: 'failed', track: { name: 'Cosmic Girl', artist: 'CD2', album: 'Hits' }, origin: { kind: 'restore', path: 'E:\\MUSIC\\Jamiroquai\\Hits\\CD2\\Cosmic Girl.mp3' } };
    assert.equal(renamedOf(old).track.artist, 'Jamiroquai');
    const disc = { id: 2, state: 'failed', track: { name: 'X', artist: 'Y' }, origin: { kind: 'discovery' } };
    assert.equal(renamedOf(disc), disc);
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
    assert.equal(a.state, 'paused', 'Pause all: each row shows its Resume');
    q.resumeAll();
    assert.ok(src.open.has('a'), 'Resume all: each goes on');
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

test('Download and play: the track goes first (the running one makes way), plays once here, can be turned off and on', async () => {
    const src = fakeSource();
    const played = [];
    const q = createFetchQueue({ source: src, store: memStore(), parallel: 1, onPlay: (j, r) => played.push(r.path) });
    q.add(items(['a', 'b', 'c']));
    const p = q.fetch({ track: { name: 'x', artist: 'A' }, play: true });
    assert.deepEqual(q.list().map(j => j.track.name), ['x', 'a', 'b', 'c'], 'first; the running one right after it');
    assert.deepEqual(src.cancelled, ['t1'], 'the running one stopped, to go on from its part later');
    await tick(); await tick();
    assert.ok(src.open.has('x'));
    const y = q.fetch({ track: { name: 'y', artist: 'A' } });
    assert.equal(q.list().at(-1).track.name, 'y');
    src.open.get('x').res({ path: 'D:/M/x.flac' });
    assert.equal((await p).path, 'D:/M/x.flac');
    await tick();
    assert.deepEqual(played, ['D:/M/x.flac']);
    await tick(); await tick();
    assert.ok(src.open.has('a'), 'the one that made way goes on');
    // y: off at first; turned on, it goes first and plays.
    const yj = q.find({ artist: 'a', name: 'Y ' });
    assert.equal(yj.track.name, 'y');
    q.setPlay(yj.id, true);
    assert.equal(q.list().filter(j => j.state === 'waiting' || j.state === 'running')[0].track.name, 'y');
    q.setPlay(yj.id, false);
    assert.equal(yj.play, false);
    for (let i = 0; i < 6 && !src.open.has('y'); i++) {
        for (const [k, o] of src.open) if (k !== 'y') o.res({ path: `D:/M/${k}.flac` });
        await tick(); await tick();
    }
    src.open.get('y').res({ path: 'D:/M/y.flac' });
    await y;
    await tick();
    assert.deepEqual(played, ['D:/M/x.flac'], 'turned off: downloaded only');
});

test('a track is known by its artist and title in any case and spacing', () => {
    assert.equal(trackKey({ artist: 'Daft  Punk', name: 'Get Lucky' }), trackKey({ artist: 'daft punk', title: ' get lucky' }));
    assert.notEqual(trackKey({ artist: 'A', name: 'B' }), trackKey({ artist: 'A', name: 'C' }));
});

test('Cancel on a running download: it leaves the queue at once, its transfer is stopped, its caller hears a cancel', async () => {
    const src = fakeSource();
    // slskd slow to answer (a restart, a lost link): the panel does not wait for it.
    src.cancel = function (id) { this.cancelled.push(id); return new Promise(() => {}); };
    const gone = [];
    const q = createFetchQueue({ source: src, store: memStore(), onCancel: j => gone.push(j.id) });
    const seen = [];
    const p = q.fetch({ track: { name: 'x', artist: 'A' } }, { onProgress: v => seen.push(v) });
    const j = q.list()[0];
    await q.cancel(j.id);
    assert.equal(q.list().length, 0, 'the row is gone');
    assert.deepEqual(src.cancelled, ['t1']);
    assert.deepEqual(gone, [j.id], 'onCancel: its stream stops');
    await assert.rejects(p, e => e.cancelled === true);
    // The source winds down later: nothing more reaches the caller.
    src.open.get('x').rej(new Error('Cancelled'));
    await tick(); await tick();
    assert.deepEqual(seen, [0.5]);
    assert.equal(q.list().length, 0);
});

test('Cancel while Soulseek is still searched: the transfer is stopped the moment it starts', async () => {
    let start;
    const cancelled = [];
    const src = {
        ready: () => true,
        get(offer, { onStart, onProgress }) {
            return new Promise((res, rej) => { start = () => { onStart('t9'); onProgress(0.1, { state: 'InProgress' }); rej(new Error('Cancelled')); }; });
        },
        async cancel(id) { cancelled.push(id); },
    };
    const q = createFetchQueue({ source: src, store: memStore() });
    const p = q.fetch({ track: { name: 'y', artist: 'A' } }).catch(e => e);
    await q.cancel(q.list()[0].id);
    assert.deepEqual(cancelled, [], 'no transfer yet');
    start();
    assert.deepEqual(cancelled, ['t9']);
    assert.equal((await p).cancelled, true);
    assert.equal(q.list().length, 0);
});

test('a page row whose job the queue no longer has is no longer downloading', () => {
    const jobs = [{ id: 1 }, { id: 2 }];
    assert.equal(goneJob({ state: 'fetching', job: 3 }, jobs), true);
    assert.equal(goneJob({ state: 'fetching', job: 2 }, jobs), false);
    assert.equal(goneJob({ state: 'fetching' }, jobs), false, 'not through the queue (yet)');
    assert.equal(goneJob({ state: 'failed', job: 3 }, jobs), false);
    assert.equal(goneJob(undefined, jobs), false);
});

test('Retry all asks again for every download that failed, and lets a held queue go on', async () => {
    const src = fakeSource();
    const q = createFetchQueue({ source: src, store: memStore(), parallel: 3 });
    q.add(items(['a', 'b', 'c']));
    src.open.get('a').rej(new Error('slskd is not logged in to Soulseek'));
    src.open.get('b').rej(new Error('no one would send it'));
    await tick(); await tick();
    assert.deepEqual(q.list().map(j => j.state), ['failed', 'failed', 'running']);
    q.pauseAll();
    q.retryAll();
    await tick();
    assert.equal(q.held(), false);
    assert.deepEqual(q.list().map(j => j.state), ['running', 'running', 'running']);
    assert.ok(src.open.has('a') && src.open.has('b'));
});
test('a download cut by closing the app goes on from the same copy after the restart', async () => {
    const store = memStore();
    const asked = [];
    const src = {
        ready: () => true,
        get(offer, { onStart, resume }) {
            asked.push(resume);
            onStart('t1', { peer: 'bob', path: '@@x\\A\\Song.flac', size: 30e6 });
            return new Promise(() => {});   // still running when the app closes
        },
    };
    const q1 = createFetchQueue({ source: src, store, parallel: 1 });
    q1.add(items(['Song']));
    await tick();
    assert.equal(asked[0], null, 'a first start searches');
    // The app starts again on the same store.
    createFetchQueue({ source: src, store, parallel: 1 }).kick();
    await tick();
    assert.deepEqual(asked[1], { id: 't1', peer: 'bob', path: '@@x\\A\\Song.flac', size: 30e6 });
});

test('a row standing for a download says what it does now', async () => {
    const { rowStatus, QUEUE_TEXTS } = await import('../src/js/medialib/fetch-queue.js');
    assert.equal(rowStatus({ state: 'waiting' }), QUEUE_TEXTS.waiting);
    assert.equal(rowStatus({ state: 'running' }), QUEUE_TEXTS.searching);
    assert.equal(rowStatus({ state: 'running', transfer: 't', queued: true }), QUEUE_TEXTS.queued);
    assert.equal(rowStatus({ state: 'running', transfer: 't', pct: 0.426 }), '42 %');
    assert.equal(rowStatus({ state: 'failed' }), '');
});

test('a track asked to play does not take the player once something else was put on', async () => {
    const { mayTakeOver } = await import('../src/js/medialib/stream-play.js');
    const on = (id, state = 'playing') => ({ state, trackId: id });
    assert.equal(mayTakeOver({ playFrom: '' }, on(null, 'stopped')), true, 'nothing on: it plays');
    assert.equal(mayTakeOver({ playFrom: 't:5' }, on(5)), true, 'the same track still on: the listener waits for it');
    assert.equal(mayTakeOver({ playFrom: 't:5' }, on(9)), false, 'another track since: it only downloads');
    assert.equal(mayTakeOver({ playFrom: '' }, on(9, 'paused')), false, 'something put on since, even paused');
});

test('Stop, Pause or Play pressed on the player after the press: the track only downloads', async () => {
    const { mayTakeOver, airKey } = await import('../src/js/medialib/stream-play.js');
    const { noteTransport } = await import('../src/js/medialib/play-turn.js');
    const stopped = { state: 'stopped' };
    const j = { playFrom: airKey(stopped) };
    assert.equal(mayTakeOver(j, stopped), true, 'nothing touched since the press: it plays');
    noteTransport();
    assert.equal(mayTakeOver(j, stopped), false, 'Anton 24.12: played other songs, pressed Stop; it must not start later');
    assert.equal(mayTakeOver({ playFrom: airKey(stopped) }, stopped), true, 'a press after that arms it again');
});

test('Play pressed on a track not here yet goes first; the last press wins', async () => {
    const src = fakeSource();
    const q = createFetchQueue({ source: src, store: memStore(), parallel: 2 });
    q.add(items(['a', 'b', 'c']));
    await tick();
    const [a, b] = q.list();
    a.pct = 0.8; b.pct = 0.1;
    // Every place taken: the one furthest from its end makes way.
    const p1 = q.fetch({ track: { name: 'x', artist: 'A' }, play: true });
    await tick(); await tick();
    assert.ok(src.open.has('x'), 'the pressed one runs at once');
    assert.ok(src.cancelled.includes(b.id === 2 ? 't2' : 't1') || src.cancelled.length === 1);
    assert.equal(b.state, 'waiting', 'it waits again');
    assert.equal(q.list()[1], b, 'right after the pressed one');
    // Another press: the first one only downloads now.
    const x = q.list().find(j => j.track.name === 'x');
    q.setPlay(q.list().find(j => j.track.name === 'c').id, true);
    assert.equal(x.play, false);
    p1.catch(() => {});
});

test('a failed Discovery download whose track is in the library leaves the panel; the others stay', () => {
    const j = { state: 'failed', origin: { kind: 'discovery' } };
    assert.equal(needlessJob(j, 'E:\\Music\\a.mp3'), true);
    assert.equal(needlessJob(j, undefined), false, 'not in the library: its reason and Retry stay');
    assert.equal(needlessJob({ ...j, state: 'running' }, 'E:\\Music\\a.mp3'), false);
    assert.equal(needlessJob({ ...j, streamed: true }, 'E:\\Music\\a.mp3'), false, 'it may be what plays');
    for (const kind of ['upgrade', 'restore']) assert.equal(needlessJob({ ...j, origin: { kind } }, 'E:\\Music\\a.mp3'), false);
    assert.equal(needlessJob(null, 'E:\\Music\\a.mp3'), false);
});
