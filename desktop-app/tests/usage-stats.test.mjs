import test from 'node:test';
import assert from 'node:assert/strict';
import { webcrypto } from 'node:crypto';
import {
    createUsageMeter, dayOf, osOf, OFF_KEY, ID_KEY, PENDING_KEY, URL_KEY, PING_URL,
    FEAT_KEY, NOTICED_KEY, playKeys, convKeys, windowKey, tapsName, keyPart,
} from '../src/js/usage-stats-core.js';

function rig({ ok = true, at = new Date(2026, 11, 21, 20, 0), info = { version: '2.4.4', patch: 1, os: 'win' } } = {}) {
    const store = new Map();
    const storage = {
        getItem: k => store.get(k) ?? null,
        setItem: (k, v) => store.set(k, String(v)),
        removeItem: k => store.delete(k),
    };
    const sent = [];
    let clock = at;
    let reply = ok;
    let during = null;
    const post = async (url, text) => {
        sent.push({ url, body: JSON.parse(text) });
        if (during) during();
        return typeof reply === 'function' ? reply() : reply;
    };
    const m = createUsageMeter({ storage, post, now: () => new Date(clock), crypto: webcrypto, about: async () => info });
    return {
        m, store, sent,
        setClock: d => { clock = d; },
        setReply: r => { reply = r; },
        setDuring: f => { during = f; },
    };
}

test('the day is the local one, the system is named plainly', () => {
    assert.equal(dayOf(new Date(2026, 0, 5, 23, 59)), '2026-01-05');
    assert.equal(osOf('Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Edg/120'), 'win');
    assert.equal(osOf('Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)'), 'mac');
    assert.equal(osOf('Mozilla/5.0 (X11; Linux x86_64)'), 'linux');
    assert.equal(osOf(''), 'other');
});

test('a start sends the number, version, system and today, with no minutes yet', async () => {
    const r = rig();
    assert.equal(await r.m.send(), true);
    assert.equal(r.sent.length, 1);
    const { url, body } = r.sent[0];
    assert.equal(url, PING_URL);
    assert.deepEqual(Object.keys(body).sort(), ['days', 'id', 'os', 'ui', 'v']);
    assert.match(body.id, /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/);
    assert.equal(body.v, '2.4.4');
    assert.equal(body.ui, 1);
    assert.equal(body.os, 'win');
    assert.deepEqual(body.days, { '2026-12-21': [0, 0] });
});

test('the number stays from run to run', async () => {
    const r = rig();
    await r.m.send();
    await r.m.send();
    assert.equal(r.sent[0].body.id, r.sent[1].body.id);
    assert.equal(r.store.get(ID_KEY), r.sent[0].body.id);
});

test('minutes are counted open and playing, and go away once sent', async () => {
    const r = rig();
    r.m.minute(true);
    r.m.minute(true);
    r.m.minute(false);
    assert.deepEqual(r.m.pending(), { '2026-12-21': [3, 2] });
    await r.m.send();
    assert.deepEqual(r.sent[0].body.days, { '2026-12-21': [3, 2] });
    assert.deepEqual(r.m.pending(), {});
});

test('a failed send keeps the minutes for the next one (the close sends nothing)', async () => {
    const r = rig({ ok: false });
    r.m.minute(true);
    assert.equal(await r.m.send(), false);
    assert.deepEqual(r.m.pending(), { '2026-12-21': [1, 1] });
    r.setReply(async () => { throw new Error('offline'); });
    assert.equal(await r.m.send(), false);
    r.setReply(true);
    r.m.minute(false);
    await r.m.send();
    assert.deepEqual(r.sent.at(-1).body.days, { '2026-12-21': [2, 1] });
    assert.deepEqual(r.m.pending(), {});
});

test('a minute counted while a send is under way is not lost', async () => {
    const r = rig();
    r.m.minute(true);
    r.setDuring(() => r.m.minute(false));
    await r.m.send();
    assert.deepEqual(r.m.pending(), { '2026-12-21': [1, 0] });
});

test('days are kept apart and old ones are dropped', async () => {
    const r = rig({ ok: false });
    r.m.minute(true);
    r.setClock(new Date(2026, 11, 22, 0, 1));
    r.m.minute(false);
    assert.deepEqual(r.m.pending(), { '2026-12-21': [1, 1], '2026-12-22': [1, 0] });
    r.setClock(new Date(2027, 0, 30, 12, 0));
    assert.deepEqual(r.m.pending(), {});
});

test('a day never holds more than its minutes, playing never more than open', () => {
    const r = rig();
    r.store.set(PENDING_KEY, JSON.stringify({ '2026-12-21': [5000, 9000], bad: [1, 1], '2026-12-20': 'x' }));
    assert.deepEqual(r.m.pending(), { '2026-12-21': [1440, 1440] });
    r.m.minute(true);
    assert.deepEqual(r.m.pending(), { '2026-12-21': [1440, 1440] });
});

test('off sends nothing, forgets the number and the minutes; on again makes a new number', async () => {
    const r = rig();
    await r.m.send();
    const first = r.sent[0].body.id;
    r.m.minute(true);
    r.m.setEnabled(false);
    assert.equal(r.store.get(OFF_KEY), '1');
    assert.equal(r.store.has(ID_KEY), false);
    assert.equal(r.store.has(PENDING_KEY), false);
    r.m.minute(true);
    assert.equal(await r.m.send(), false);
    assert.equal(r.sent.length, 1);
    r.m.setEnabled(true);
    await r.m.send();
    assert.notEqual(r.sent[1].body.id, first);
    assert.deepEqual(r.sent[1].body.days, { '2026-12-21': [0, 0] });
});

test('a test receiver can be named in storage', async () => {
    const r = rig();
    r.store.set(URL_KEY, 'http://127.0.0.1:7861/api/ping');
    await r.m.send();
    assert.equal(r.sent[0].url, 'http://127.0.0.1:7861/api/ping');
});

test('nothing else leaves: no path, name or device in the body', async () => {
    const r = rig();
    r.m.minute(true);
    await r.m.send();
    const text = JSON.stringify(r.sent[0].body);
    assert.ok(text.length < 200, text);
});

test('features: minutes and counts go with the days, and only what was sent is taken off', async () => {
    const r = rig();
    r.m.minute(true, ['p:fs:16', 'w:library']);
    r.m.minute(false, ['w:library']);
    r.m.add(['c:runs', 'c:out:flac']);
    r.m.add(['c:files'], 12);
    assert.deepEqual(r.m.features(), { '2026-12-21': { 'p:fs:16': 1, 'w:library': 2, 'c:runs': 1, 'c:out:flac': 1, 'c:files': 12 } });
    r.setDuring(() => r.m.minute(true, ['p:fs:16']));
    await r.m.send();
    assert.deepEqual(r.sent[0].body.f, { '2026-12-21': { 'p:fs:16': 1, 'w:library': 2, 'c:runs': 1, 'c:out:flac': 1, 'c:files': 12 } });
    assert.deepEqual(r.m.features(), { '2026-12-21': { 'p:fs:16': 1 } });
});

test('no features: the body has no f, as before', async () => {
    const r = rig();
    await r.m.send();
    assert.equal('f' in r.sent[0].body, false);
});

test('a bad key is not kept; a day holds at most 120 keys; off forgets them', () => {
    const r = rig();
    r.m.add(['C:\\Music', 'Title With Spaces', 'ok:key']);
    assert.deepEqual(r.m.features(), { '2026-12-21': { 'ok:key': 1 } });
    r.m.add(Array.from({ length: 200 }, (_, i) => `k${i}`));
    assert.equal(Object.keys(r.m.features()['2026-12-21']).length, 120);
    r.m.setEnabled(false);
    assert.equal(r.store.has(FEAT_KEY), false);
    r.m.add(['x']);
    assert.equal(r.store.has(FEAT_KEY), false);
});

test('the notice is shown once: one seen before the feature keys is not shown again', () => {
    const r = rig();
    assert.equal(r.m.noticed(), false);
    r.store.set(NOTICED_KEY, '1');
    assert.equal(r.m.noticed(), true);
    r.store.delete(NOTICED_KEY);
    r.m.setNoticed();
    assert.equal(r.m.noticed(), true);
});

test('the chain as keys', () => {
    assert.deepEqual(playKeys({ mode: 'direct', output: { kind: 'pcm' }, fsMultiplier: 16 }), ['p:mode:direct', 'p:out:pcm']);
    const k = playKeys({
        mode: 'aura', fsMultiplier: 16, taps: 2000000000, autoShift: true, phase: 'hybrid',
        eq: { on: true, bands: [1, 2] }, xtc: false, cue: true, declip: true, isp: false, useGpu: true,
        adaptiveApodizer: true, subsonicHz: 20, adaptiveHeadroom: false, iirDcBlocking: false,
        output: { kind: 'dsd', multiple: 256, modulator: 'SDM5 Plus' }, dsd48k: true,
    });
    assert.deepEqual(k, ['p:mode:aura', 'p:out:dsd256', 'p:mod:sdm5-plus', 'p:fs:16', 'p:taps:autoshift', 'p:phase:hybrid',
        'p:eq', 'p:cue', 'p:declip', 'p:gpu', 'p:aa', 'p:sub', 'p:dsd48k']);
    assert.equal(tapsName(1000000, true), '1m');
    assert.equal(tapsName(2000000000, false), 'auto');
    assert.equal(tapsName(123, true), 'other');
    assert.equal(keyPart('../../Etc'), 'etc');
});

test('a station playing is counted as radio, a track is not', () => {
    const s = { mode: 'aura', output: { kind: 'pcm' }, taps: 2000000000, autoShift: true, phase: 'linear' };
    assert.ok(playKeys(s, true).includes('p:radio'));
    assert.ok(!playKeys(s).includes('p:radio'));
});

test('a conversion as keys', () => {
    assert.deepEqual(convKeys({ files: 3, fs: 8, out: null, taps: 30000000, autoShift: true, phase: 'linear', gpu: false }),
        ['c:runs', 'c:out:flac', 'c:fs:8', 'c:taps:30m', 'c:phase:linear']);
    assert.deepEqual(convKeys({ files: 1, fs: 16, out: { multiple: 128, kind: 'sdm7' }, custom: true, phase: 'alpha', gpu: true }),
        ['c:runs', 'c:out:dsd128', 'c:mod:sdm7', 'c:fs:16', 'c:taps:custom', 'c:phase:alpha', 'c:gpu']);
});

test('the other windows by label', () => {
    assert.equal(windowKey('analyzer-2'), 'win:analyzer');
    assert.equal(windowKey('vis-studio'), 'win:studio');
    assert.equal(windowKey('main'), null);
});
