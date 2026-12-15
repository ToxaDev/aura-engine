import './en-locale.mjs';
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createFetchQueue, mirrorOf, QUEUE_STORE } from '../src/js/medialib/fetch-queue.js';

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
