import './en-locale.mjs';
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createFetchQueue, mirrorOf, QUEUE_STORE } from '../src/js/medialib/fetch-queue.js';
import { watchStreams, rowButton } from '../src/js/medialib/stream-play.js';

const memStore = (init = {}) => { const m = new Map(Object.entries(init)); return { get: k => m.get(k) ?? null, set: (k, v) => m.set(k, v) }; };

function fakeServer() {
    const calls = [];
    let jobs = [];
    let seq = 0;
    return {
        calls,
        jobs: () => jobs,
        call: async (cmd, args) => {
            calls.push([cmd, args]);
            if (cmd === 'dlq_add') { for (const it of args.items) jobs.push({ id: ++seq, track: it.track, origin: it.origin, state: it.state || 'waiting', spec: it.spec }); return args.items.length; }
            if (cmd === 'dlq_pause') { jobs.find(j => j.id === args.id).state = 'paused'; return null; }
            if (cmd === 'dlq_list') return { jobs, held: false };
            return null;
        },
        specOf: it => ({ plan: [{ query: it.track.name }] }),
        words: w => `<${w}>`,
    };
}
const tick = () => new Promise(r => setTimeout(r, 0));

test('Restore and Upgrade go to the app queue, shown beside the page own', async () => {
    const srv = fakeServer();
    const q = createFetchQueue({ source: { get: async () => ({}) }, store: memStore(), server: srv, later: () => 0 });
    const n = q.add([{ track: { name: 'One', artist: 'A' }, origin: { kind: 'restore', path: 'a.mp3' } }, { track: { name: 'One' }, origin: { kind: 'restore', path: 'a.mp3' } }]);
    assert.equal(n, 1);
    await tick(); await tick();
    const add = srv.calls.find(c => c[0] === 'dlq_add');
    assert.deepEqual(add[1].items[0].spec, { plan: [{ query: 'One' }] });
    assert.equal(q.list().length, 1);
    assert.equal(q.list()[0].id, 's1');
    assert.equal(q.add([{ track: { name: 'One' }, origin: { kind: 'restore', path: 'a.mp3' } }]), 0, 'there already');
    await q.pause('s1');
    assert.deepEqual(srv.calls.find(c => c[0] === 'dlq_pause')[1], { id: 1 });
    assert.equal(q.list()[0].state, 'paused');
});

test('what the page kept of its own moves to the app queue once', async () => {
    const srv = fakeServer();
    const store = memStore({ [QUEUE_STORE]: JSON.stringify({ jobs: [{ id: 3, track: { name: 'Old' }, origin: { kind: 'restore', path: 'o.mp3' }, state: 'paused', resume: { peer: 'p', path: 'x' } }] }) });
    createFetchQueue({ source: { get: async () => ({}) }, store, server: srv, later: () => 0 });
    await tick(); await tick();
    const it = srv.calls.find(c => c[0] === 'dlq_add')[1].items[0];
    assert.equal(it.state, 'paused');
    assert.deepEqual(it.resume, { peer: 'p', path: 'x' });
    assert.equal(JSON.parse(store.get(QUEUE_STORE)).jobs.length, 0);
});

test('a server job reads as the page own, its reason in words', () => {
    const m = mirrorOf({ id: 7, state: 'failed', why: 'notFound', pct: 0.5, track: { name: 'X' } }, w => `<${w}>`);
    assert.equal(m.id, 's7');
    assert.equal(m.why, '<notFound>');
    assert.equal(m.pct, 0.5);
});

test('a Discovery download is fetched by the app queue and followed here', async () => {
    const srv = fakeServer();
    const base = srv.call;
    srv.call = async (cmd, args) => {
        if (cmd === 'dlq_fetch') { await base('dlq_add', { items: [args.item] }); return 1; }
        return base(cmd, args);
    };
    const q = createFetchQueue({ source: { get: async () => ({}) }, store: memStore(), server: srv, later: () => 0 });
    const seen = [];
    const p = q.fetch({ track: { name: 'D', artist: 'X' }, origin: { kind: 'discovery' } }, { onProgress: v => seen.push(v) });
    await tick(); await tick(); await tick();
    Object.assign(srv.jobs()[0], { state: 'running', pct: 0.4, quality: 'FLAC 16/44' });
    await q.refresh();
    Object.assign(srv.jobs()[0], { state: 'done', pct: 1, path: 'E:/M/X/D.flac' });
    await q.refresh();
    const r = await p;
    assert.equal(r.path, 'E:/M/X/D.flac');
    assert.equal(r.tag, 'FLAC');
    assert.deepEqual(seen, [0.4]);
});

// ── ▶ on a download the app's queue runs (Anton 21.12: it did nothing) ──
/// One job of the app's queue, `later` run by hand: `step(change)` changes
/// the job and lets the page look again.
async function armed(over = {}) {
    const job = { id: 5, track: { name: 'One', artist: 'A' }, state: 'running', pct: 0.1, size: 30e6, speed: 5e6, quality: 'FLAC 16/44.1', peer: 'p', resume: { id: 'tr-1', peer: 'p', path: 'x' }, ...over };
    const cmds = [], played = [], handed = [], cancelled = [];
    const q = createFetchQueue({
        source: { get: async () => ({}) }, store: memStore(), later: () => 0,
        server: { call: async (c, a) => { cmds.push([c, a]); return c === 'dlq_list' ? { jobs: [structuredClone(job)] } : null; }, specOf: () => ({}), words: w => w },
        onPlay: (j, r) => played.push(r.path), onHandOver: (j, r) => handed.push([j.streamPath, r.path]), onCancel: j => cancelled.push(j.streamPath),
    });
    const calls = [];
    let locked = false;
    const invoke = async (c, a) => {
        calls.push([c, a]);
        if (c === 'courier_partial') return locked ? { path: 'D:\\in\\One.flac', locked: true } : { path: 'D:\\in\\One.flac', url: 'aura-growing:30000000:D:\\in\\One.flac' };
        return null;
    };
    let clock = 1e6;
    watchStreams(q, { invoke, now: () => (clock += 2000) });
    const step = async change => { Object.assign(job, change); await q.refresh(); await tick(); await tick(); };
    await step({});
    const radio = () => calls.filter(c => c[0] === 'player_radio').length;
    return { q, step, calls, radio, cmds, played, handed, cancelled, lock: () => { locked = true; } };
}

test('▶ on the app queue\'s download plays what is in, and it goes on from there', async () => {
    const x = await armed();
    assert.equal(x.radio(), 0, 'only downloaded until ▶ is pressed');
    x.q.setPlay('s5', true);
    await tick(); await tick();
    assert.deepEqual(x.calls.find(c => c[0] === 'courier_partial')[1], { id: 'tr-1' });
    assert.equal(x.radio(), 1);
    await x.step({ pct: 0.6 });
    assert.equal(x.q.list()[0].streamed, true, 'kept as the queue is read again');
    assert.equal(x.radio(), 1, 'started once');
    await x.step({ state: 'done', pct: 1, path: 'D:\\M\\One.flac', resume: null });
    assert.deepEqual(x.handed, [['D:\\in\\One.flac', 'D:\\M\\One.flac']]);
    assert.deepEqual(x.played, [], 'not started over');
});

test('▶ pressed too early waits, lit, and plays once enough is in', async () => {
    const x = await armed({ pct: 0.001 });
    x.q.setPlay('s5', true);
    await tick();
    assert.equal(x.radio(), 0);
    assert.equal(rowButton(x.q.list()[0], null), 'wait');
    await x.step({ pct: 0.2 });
    assert.equal(x.radio(), 1);
});

test('a file that cannot be read while it grows plays once it is here; ▶ pressed again takes it back', async () => {
    const x = await armed();
    x.lock();
    x.q.setPlay('s5', true);
    await tick(); await tick();
    await x.step({ state: 'done', path: 'D:\\M\\One.flac' });
    await x.step({});
    assert.deepEqual([x.radio(), x.played], [0, ['D:\\M\\One.flac']]);
    const y = await armed({ pct: 0.001 });
    y.q.setPlay('s5', true);
    y.q.setPlay('s5', false);
    await y.step({ state: 'done', path: 'D:\\M\\One.flac' });
    assert.deepEqual(y.played, []);
});

test('another copy takes over: the download keeps its id, the stream of the first copy is forgotten once', async () => {
    const x = await armed({ pct: 0.001 });
    x.q.setPlay('s5', true);
    await x.step({ resume: null, pct: 0 });
    assert.equal(x.q.list()[0].transfer, 'tr-1');
    await x.step({ pct: 0.3 });
    assert.equal(x.radio(), 1);
    await x.step({ pct: 0.4 });
    assert.equal(x.q.list()[0].streamed, true);
    assert.equal(x.radio(), 1);
    await x.q.cancel('s5');
    assert.deepEqual(x.cancelled, ['D:\\in\\One.flac'], 'cancelled: its stream stops');
});
