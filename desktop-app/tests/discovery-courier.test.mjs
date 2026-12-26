// Discovery's Soulseek source (medialib/discovery-courier.js) over a mocked
// app: what it asks the courier_* commands and what it gives Discovery.

import test from 'node:test';
import assert from 'node:assert/strict';

import {
    queryOf, queryVariantsOf, searchPlanOf, toCyrillic, fetchError, createCourierSource, COURIER_TEXTS, randomOf, randomName, randomPassword, needsWelcome, SHARE_DEFAULT, bannerState,
} from '../src/js/medialib/discovery-courier.js';

test('the Discovery page and the Library modules load (a syntax error there empties the whole Library)', async () => {
    for (const m of ['discovery.js', 'side.js', 'view.js', 'index.js']) {
        try { await import(`../src/js/medialib/${m}`); } catch (e) { assert.ok(!(e instanceof SyntaxError), `${m}: ${e.message}`); }
    }
});

test('the query is "Artist Title" (no dash), whatever shape the artist comes in', () => {
    assert.equal(queryOf({ name: 'Get Lucky', artist: 'Daft Punk' }), 'Daft Punk Get Lucky');
    assert.equal(queryOf({ name: 'Get Lucky', artist: { name: 'Daft Punk' } }), 'Daft Punk Get Lucky');
    assert.equal(queryOf({ name: ' Solo ' }), 'Solo');
    assert.equal(queryOf({}), '');
});

test('cascade search: the first ask keeps the named cut, without brackets, feat. or a remaster year; later asks drop it, then the artist', () => {
    const q = (artist, name) => queryOf({ artist, name });
    const v = (artist, name) => queryVariantsOf({ artist, name });
    assert.equal(q('Michael Jackson', 'Dirty Diana (2012 Remaster)'), 'Michael Jackson Dirty Diana');
    assert.equal(q('Daft Punk', 'Get Lucky (feat. Pharrell Williams) - Radio Edit'), 'Daft Punk Get Lucky Radio Edit');
    assert.equal(q('Nirvana', 'About a Girl (Live)'), 'Nirvana About a Girl Live');
    assert.equal(q('The Rolling Stones', "(I Can't Get No) Satisfaction - Mono Version"), 'The Rolling Stones I Can t Get No Satisfaction Mono Version');
    assert.equal(q('X', '(Remastered)'), 'X Remastered');
    assert.deepEqual(v('Nirvana', 'About a Girl (Live)'), ['Nirvana About a Girl Live', 'Nirvana About a Girl', 'About a Girl']);
    for (const [a, n, title] of [['Michael Jackson', 'Dirty Diana (2012 Remaster)', 'Dirty Diana'], ['Michael Jackson featuring Steve Stevens', 'Dirty Diana', 'Dirty Diana']]) {
        const all = v(a, n);
        assert.ok(all.includes(title), `${a} / ${n}: the title alone is asked at last (${all})`);
        assert.equal(new Set(all).size, all.length, 'no ask twice');
    }
});

test('a fetch that did not start says why', () => {
    assert.equal(fetchError({ status: 'Started', id: '7' }), null);
    assert.equal(fetchError({ status: 'NotFound' }), COURIER_TEXTS.notFound);
    assert.match(fetchError({ status: 'Unavailable', found: 3 }), /3 copies/);
    assert.match(fetchError({ status: 'Started' }), /failed/);
});

function mockApp(answers) {
    const calls = [];
    let handler = null;
    const invoke = async (cmd, args) => {
        calls.push([cmd, args]);
        const a = answers[cmd];
        return typeof a === 'function' ? a(args, handler) : a;
    };
    const listen = async (ev, fn) => { assert.equal(ev, 'courier-progress'); handler = fn; return () => { handler = null; }; };
    return { invoke, listen, calls, off: () => handler === null };
}

const SIGNED = { installed: true, signedIn: true, username: 'anton', downloadsDir: 'D:\\dl' };

test('not ready and offers nothing until signed in; then every missing track gets the button', async () => {
    const app = mockApp({ courier_info: { installed: false, signedIn: false }, courier_sign_in: SIGNED });
    const src = createCourierSource(app);
    await src.refresh();
    assert.equal(src.ready(), false);
    assert.equal(await src.find({ name: 'X', artist: 'Y' }), null);
    let seen = null;
    src.onInfo(i => { seen = i; });
    await src.signIn('anton', 'pw');
    assert.deepEqual(app.calls.at(-1), ['courier_sign_in', { name: 'anton', pass: 'pw' }]);
    assert.equal(src.ready(), true);
    assert.equal(seen.username, 'anton');
    const o = await src.find({ name: 'X', artist: 'Y' });
    assert.equal(o.label, COURIER_TEXTS.get);
});

test('a saved account signs in on refresh without installing anything', async () => {
    const app = mockApp({ courier_info: { installed: true, signedIn: false, username: 'anton' }, courier_init: SIGNED });
    const src = createCourierSource(app);
    await src.refresh();
    assert.deepEqual(app.calls.map(c => c[0]), ['courier_info', 'courier_init']);
    assert.deepEqual(app.calls[1][1], { install: false });
    assert.equal(src.ready(), true);
});

const memStore = (init = {}) => { const m = new Map(Object.entries(init)); return { get: k => m.get(k) ?? null, set: (k, v) => m.set(k, v) }; };
const ROOTS = async () => ['D:\\Music', 'E:\\Hi-Res'];

test('get: fetch, progress of its own download only, then into the chosen music folder', async () => {
    const app = mockApp({
        courier_info: SIGNED,
        courier_fetch: { status: 'Started', id: 'd1', filename: 'Get Lucky.flac', quality: 'FLAC 24/96', found: 4, size: 41943040 },
        courier_wait: (_a, h) => {
            h({ payload: { id: 'other', state: 'InProgress', percent: 90 } });
            h({ payload: { id: 'd1', state: 'InProgress', percent: 50 } });
            return { state: 'Succeeded', path: 'D:\\dl\\peer\\Get Lucky.FLAC' };
        },
        lib_import_track: ({ ask }) => ({ path: `${ask.root}\\Daft Punk\\RAM\\Get Lucky.flac`, existed: false }),
    });
    const src = createCourierSource({ ...app, roots: ROOTS, store: memStore({ auraDiscoverCourierRoot: 'E:\\Hi-Res' }) });
    await src.refresh();
    const seen = [];
    const t = { name: 'Get Lucky', artist: 'Daft Punk', album: 'Random Access Memories', coverXl: 'https://c/xl.jpg' };
    const r = await src.get(await src.find(t), { track: t, onProgress: (p, s) => { seen.push(p); if (p === 0) assert.deepEqual([s.state, s.quality, s.size], ['Started', 'FLAC 24/96', 41943040]); } });
    assert.deepEqual(app.calls.find(c => c[0] === 'courier_fetch')[1], { query: 'Daft Punk Get Lucky', title: 'Get Lucky' });
    assert.deepEqual(app.calls.find(c => c[0] === 'courier_wait')[1], { id: 'd1' });
    assert.deepEqual(seen, [0, 0.5], 'found (what is coming), then its own progress only');
    assert.deepEqual(app.calls.find(c => c[0] === 'lib_import_track')[1].ask, {
        root: 'E:\\Hi-Res', artist: 'Daft Punk', album: 'Random Access Memories', track: null, title: 'Get Lucky',
        ext: 'flac', audioPath: 'D:\\dl\\peer\\Get Lucky.FLAC', coverUrl: 'https://c/xl.jpg',
    });
    assert.equal(r.path, 'E:\\Hi-Res\\Daft Punk\\RAM\\Get Lucky.flac');
    assert.equal(r.tag, 'FLAC');
    assert.ok(app.off(), 'the progress listener is let go');
});

test('the first music folder when none is chosen; none at all: nothing is fetched', async () => {
    const app = mockApp({
        courier_fetch: { status: 'Started', id: 'd3' },
        courier_wait: { state: 'Succeeded', path: 'C:\\dl\\x.mp3' },
        lib_import_track: ({ ask }) => ({ path: `${ask.root}\\x.mp3` }),
    });
    const r = await createCourierSource({ ...app, roots: ROOTS, store: memStore({ auraDiscoverCourierRoot: 'F:\\Gone' }) })
        .get({ track: { name: 'X', artist: 'Y' } });
    assert.equal(r.path, 'D:\\Music\\x.mp3');
    const none = mockApp({});
    await assert.rejects(createCourierSource({ ...none, roots: async () => [], store: memStore() }).get({ track: { name: 'X', artist: 'Y' } }),
        { message: COURIER_TEXTS.noRoots });
    assert.equal(none.calls.length, 0);
});

test('get fails with words when nothing is found or the download fails', async () => {
    const nf = createCourierSource({ ...mockApp({ courier_fetch: { status: 'NotFound' } }), roots: ROOTS, store: memStore() });
    await assert.rejects(nf.get({ track: { name: 'A', artist: 'B' } }), { message: COURIER_TEXTS.notFound });
    const app = mockApp({
        courier_fetch: { status: 'Started', id: 'd2' },
        courier_wait: { state: 'Failed', path: null, error: 'Rejected' },
    });
    await assert.rejects(createCourierSource({ ...app, roots: ROOTS, store: memStore() }).get({ track: { name: 'A', artist: 'B' } }), /failed: Rejected/);
    assert.ok(app.off());
    assert.ok(!app.calls.some(c => c[0] === 'lib_import_track'));
});

// ── one-click account, the welcome window, sharing ──────────────────────

test('a generated name is aura_ and 8 letters or digits, a password 20 characters, never twice the same', () => {
    const names = new Set();
    for (let i = 0; i < 200; i++) {
        const n = randomName();
        assert.match(n, /^aura_[a-z0-9]{8}$/);
        names.add(n);
        assert.match(randomPassword(), /^[A-Za-z2-9]{20}$/);
    }
    assert.equal(names.size, 200);
});

test('random characters: bytes past the last whole round of the alphabet are thrown away', () => {
    // alphabet of 3: 255 is past 255 = 3 × 85 → skipped; 0, 4, 5 → a, b, c
    let calls = 0;
    const bytes = b => { calls++; b.set([255, 0, 4, 5].slice(0, b.length)); return b; };
    assert.equal(randomOf('abc', 3, bytes), 'abc');
    assert.equal(calls, 1);
});

test('quick start: a new random account; a refused name is tried again with another, three times at most', async () => {
    let n = 0;
    const app = mockApp({
        courier_sign_in: ({ name }) => { n++; if (n < 3) throw new Error('Rejected: wrong password for an existing username'); return { ...SIGNED, username: name }; },
    });
    const src = createCourierSource({ ...app, roots: async () => [], store: memStore() });
    const i = await src.quickStart();
    const names = app.calls.filter(c => c[0] === 'courier_sign_in').map(c => c[1].name);
    assert.equal(names.length, 3);
    assert.equal(new Set(names).size, 3);
    assert.equal(i.username, names[2]);
    assert.ok(app.calls.every(c => c[0] !== 'courier_sign_in' || c[1].pass.length === 20));
    const never = mockApp({ courier_sign_in: () => { throw new Error('Rejected'); } });
    await assert.rejects(createCourierSource({ ...never, store: memStore() }).quickStart(), /Rejected/);
    assert.equal(never.calls.length, 3);
    const other = mockApp({ courier_sign_in: () => { throw new Error('the Soulseek server is unreachable'); } });
    await assert.rejects(createCourierSource({ ...other, store: memStore() }).quickStart(), /unreachable/);
    assert.equal(other.calls.length, 1, 'not a name problem: no second try');
});

test('sharing: nothing before the listener is asked; the music folders once agreed; none when turned off; sent only on a change', async () => {
    const store = memStore();
    const app = mockApp({ courier_sign_in: SIGNED, courier_info: SIGNED });
    const src = createCourierSource({ ...app, roots: ROOTS, store });
    await src.signIn('a', 'b');
    assert.ok(!app.calls.some(c => c[0] === 'courier_set_shared'), 'not asked: nothing sent');
    await src.setSharing(true);
    assert.deepEqual(app.calls.filter(c => c[0] === 'courier_set_shared').map(c => c[1].dirs), [['D:\\Music', 'E:\\Hi-Res']]);
    await src.refresh();
    assert.equal(app.calls.filter(c => c[0] === 'courier_set_shared').length, 1, 'unchanged: not sent again');
    await src.setSharing(false);
    assert.deepEqual(app.calls.filter(c => c[0] === 'courier_set_shared').at(-1)[1].dirs, []);
    assert.equal(src.sharing(), false);
    assert.equal(src.sharingAsked(), true);
});

test('the welcome window is due only with no account at all; the box starts ticked', () => {
    assert.equal(needsWelcome({ signedIn: false, username: null }), true);
    assert.equal(needsWelcome({ signedIn: false, username: 'aura_x' }), false, 'a saved account that could not sign in now: the strip, not the window');
    assert.equal(needsWelcome({ signedIn: true, username: 'aura_x' }), false);
    assert.equal(SHARE_DEFAULT, true);
});
test('an artist the server will not search by name: a wildcard for its first letter, then the title with the name in the path; initials last', () => {
    const plan = searchPlanOf({ artist: 'The Beatles', name: 'Junk' });
    assert.deepEqual(plan.map(p => p.query), ['The Beatles Junk', 'Beatles Junk', '*eatles Junk', 'Junk', 'TB Junk']);
    assert.deepEqual(plan.find(p => p.query === 'Junk'), { query: 'Junk', need: 'Beatles' });
    assert.ok(plan.filter(p => p.query !== 'Junk').every(p => p.need === null));
});
test('a Russian song named in Latin letters is searched for in Cyrillic too, last', () => {
    assert.equal(toCyrillic('pokh'), 'пох');
    assert.equal(toCyrillic('mne'), 'мне');
    assert.equal(toCyrillic('shchastye'), 'щастые');
    assert.equal(toCyrillic('moy'), 'мой');
    const plan = searchPlanOf({ artist: '', name: 'morgenshtern & klava koka mne pokh' });
    assert.deepEqual(plan.at(-1), { query: 'morgenshtern мне пох', need: 'morgenshtern', title: 'мне пох' });
    assert.ok(!searchPlanOf({ artist: 'Massive Attack', name: 'Teardrop' }).some(p => /[а-я]/.test(p.query)), 'an English title stays as it is');
});
test('a search that holds the whole title carries it: the file\'s own name must hold it (AC/DC Highway to Hell, 20.12)', () => {
    const plan = searchPlanOf({ artist: 'AC/DC', name: 'Highway to Hell', album: 'Highway to Hell' });
    assert.ok(plan.length >= 1);
    for (const p of plan.filter(p => !p.need)) assert.equal(p.title, 'Highway to Hell', p.query);
    assert.equal(searchPlanOf({ artist: 'Queen', name: "Don't Stop Me Now" })[0].title, 'Don t Stop Me Now');
    assert.ok(!('title' in searchPlanOf({ artist: '', name: 'some_track_62566205' })[0]), 'a cleaned-up file name gives no title');
});
test('a title the server will not search for as a phrase: without its last word, that word in the path', () => {
    const plan = searchPlanOf({ artist: 'Ken Carson', name: 'Till I Die' });
    assert.deepEqual(plan.find(p => p.need === 'Die'), { query: 'Ken Carson Till I', need: 'Die', title: 'Till I Die' });
    assert.deepEqual(searchPlanOf({ artist: 'Jamiroquai', name: 'Cosmic Girl' }).find(p => p.need === 'Girl'), { query: 'Jamiroquai Cosmic', need: 'Girl', title: 'Cosmic Girl' });
    assert.ok(!searchPlanOf({ artist: 'Massive Attack', name: 'Teardrop' }).some(p => p.need === 'Teardrop'), 'one word: nothing to split');
    assert.deepEqual(searchPlanOf({ artist: '', name: 'Cosmic Girl' }).find(p => p.need === 'Girl'), { query: 'Cosmic', need: 'Girl', title: 'Cosmic Girl' });
    assert.deepEqual(searchPlanOf({ artist: '', name: 'Граждане бандиты едут' }).find(p => p.need), { query: 'Граждане бандиты', need: 'едут', title: 'Граждане бандиты едут' });
});
test('the "Create a free account" banner does not flash while the saved account signs in; it shows only with no account', async () => {
    const seen = [];
    let release;
    const app = mockApp({
        courier_info: { installed: true, signedIn: false, username: 'anton' },
        courier_init: () => new Promise(r => { release = () => r(SIGNED); }),
    });
    const src = createCourierSource(app);
    src.onInfo(() => seen.push(bannerState(src)));
    const done = src.refresh();
    await new Promise(r => setTimeout(r, 0));
    assert.equal(bannerState(src), 'none', 'signing in with the saved account');
    release();
    await done;
    assert.equal(bannerState(src), 'none', 'signed in');
    assert.ok(!seen.includes('create'), `never offered to create one: ${seen}`);

    const fresh = createCourierSource(mockApp({ courier_info: { installed: true, signedIn: false, username: null } }));
    await fresh.refresh();
    assert.equal(bannerState(fresh), 'create');

    const offline = createCourierSource(mockApp({
        courier_info: { installed: true, signedIn: false, username: 'anton' },
        courier_init: () => Promise.reject(new Error('No connection to Soulseek')),
    }));
    await offline.refresh().catch(() => {});
    assert.equal(bannerState(offline), 'failed');
    assert.equal(offline.failed(), 'No connection to Soulseek');
});
test('searches on Soulseek wait their turn (the limiter, here two at a time)', async () => {
    const { limiter, SEARCHES_AT_ONCE } = await import('../src/js/medialib/discovery-courier.js');
    assert.equal(SEARCHES_AT_ONCE, 1);
    const lim = limiter(2);
    let now = 0, most = 0;
    const ends = [];
    const job = i => lim(() => new Promise(r => { now++; most = Math.max(most, now); ends[i] = () => { now--; r(i); }; }));
    const all = [0, 1, 2, 3].map(job);
    await new Promise(r => setImmediate(r));
    assert.equal(now, 2);
    assert.ok(!ends[2], 'the third waits');
    ends[0]();
    await new Promise(r => setImmediate(r));
    assert.ok(ends[2], 'the third starts when one ends');
    ends[1](); await new Promise(r => setImmediate(r)); ends[2](); await new Promise(r => setImmediate(r)); ends[3]();
    assert.deepEqual(await Promise.all(all), [0, 1, 2, 3]);
    assert.equal(most, 2);
});
test('a freed search slot waits its breath before the next search', async () => {
    const { limiter } = await import('../src/js/medialib/discovery-courier.js');
    const timers = [];
    const lim = limiter(1, 4000, (fn, ms) => timers.push([fn, ms]));
    const order = [];
    const a = lim(async () => { order.push('a'); });
    const b = lim(async () => { order.push('b'); });
    await a;
    await new Promise(r => setImmediate(r));
    assert.deepEqual(order, ['a'], 'b waits the breath');
    assert.equal(timers[0][1], 4000);
    timers[0][0]();
    await b;
    assert.deepEqual(order, ['a', 'b']);
});
test('a library copy whose file is gone from the disk is not "In library"; the library is told to read its folders again (20.12)', async () => {
    const { createFinder } = await import('../src/js/medialib/discovery-match.js');
    const tracks = [
        { path: 'E:\\MUSIC\\AC_DC\\Highway to Hell\\Highway to Hell.flac', title: 'Highway to Hell', artist: 'AC/DC', tag: 'FLAC' },
    ];
    const gone = [];
    const f = createFinder(async () => ({ tracks }), () => 0, async ps => ps.map(() => false), ps => gone.push(...ps));
    assert.equal(await f.find({ name: 'Highway to Hell', artist: 'AC/DC' }), null);
    assert.deepEqual(gone, [tracks[0].path]);
    const kept = createFinder(async () => ({ tracks }), () => 0, async ps => ps.map(() => true));
    assert.equal((await kept.find({ name: 'Highway to Hell', artist: 'AC/DC' }))?.path, tracks[0].path);
    const noCheck = createFinder(async () => ({ tracks }), () => 0);
    assert.ok(await noCheck.find({ name: 'Highway to Hell', artist: 'AC/DC' }), 'without a check, as before');
});
