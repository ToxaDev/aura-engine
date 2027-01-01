// A playlist's rows changed on its page in the Library: one taken out, one
// dragged to a new place, files dropped in between (medialib/playlist-edit.js,
// library.js removeSaved / moveSaved / insertSaved) — the playlist's saved
// list, and the player's own rows when it plays behind the one shown.
//
// Run with:  node --test "desktop-app/tests/**/*.test.mjs"

import test from 'node:test';
import assert from 'node:assert/strict';

import { isAt, takeOut, moveTo, putIn, filesUnder } from '../src/js/medialib/playlist-edit.js';
import { dragTop, rowsAt } from '../src/js/list-geom.js';
import { state } from '../src/js/state.js';

const abc = () => ['a', 'b', 'c', 'd'].map(path => ({ path }));
const names = l => l.map(e => e.path).join('');

test('a row moves to its slot in the new order', () => {
    const go = (from, to) => { const l = abc(); return [moveTo(l, from, to), names(l)]; };
    assert.deepEqual(go(0, 2), [true, 'bcad']);
    assert.deepEqual(go(3, 0), [true, 'dabc']);
    assert.deepEqual(go(1, 99), [true, 'acdb'], 'past the end: last');
    assert.deepEqual(go(2, 2), [false, 'abcd']);
    assert.deepEqual(go(7, 0), [false, 'abcd'], 'no such row');
});

test('a row is taken out, rows are put in before a place', () => {
    const l = abc();
    assert.equal(takeOut(l, 1).path, 'b');
    assert.equal(takeOut(l, 9), null);
    assert.equal(putIn(l, 1, [{ path: 'x' }, { path: 'y' }]), 1);
    assert.equal(names(l), 'axycd');
    assert.equal(putIn(l, null, [{ path: 'z' }]), 5);
    assert.equal(names(l), 'axycdz');
});

test('a page drawn before the list changed touches no other row', () => {
    assert.equal(isAt(abc(), 1, 'b'), true);
    assert.equal(isAt(abc(), 1, 'a'), false);
    assert.equal(isAt(abc(), 4), false);
});

test('a dropped folder gives its files, then its subfolders\'; one outside the library fails', async () => {
    const tree = {
        M: { dirs: [{ path: 'M/2' }, { path: 'M/bad' }], files: [{ path: 'M/1.flac' }] },
        'M/2': { dirs: [], files: [{ path: 'M/2/3.flac' }] },
    };
    const browse = async p => { if (!tree[p]) throw new Error('not in the library'); return tree[p]; };
    assert.deepEqual(await filesUnder('M', browse), ['M/1.flac', 'M/2/3.flac']);
    await assert.rejects(filesUnder('X', browse));
});

test('the rows\' numbers under a tall head: the slot is counted from the first row', () => {
    const g = { rowH: 38, step: 38, pad: 0, head: 200, h: 500 };
    assert.equal(dragTop(200 + 38 * 3, 0, g), 3);
    assert.equal(dragTop(0, 200 + 38 * 5, g), 5, 'scrolled past the head: the first row in view');
    assert.equal(rowsAt(200 + 38 * 2 + 19, 0, { pad: g.head, gap: 0, step: g.step }), 2.5);
});

// ── the saved lists, with library.js itself ─────────────────────────────
async function page({ held = false } = {}) {
    const lists = [{ id: 1, name: 'A', paths: ['a1', 'a2', 'a3'] }, { id: 2, name: 'B', paths: ['b1', 'b2'] }];
    const kept = new Map([['auraPlaylists', JSON.stringify({
        version: 1, active: 1, plSeq: 3,
        playlists: lists.map(p => ({ id: p.id, name: p.name, entries: p.paths.map(path => ({ path, name: path, convs: [] })) })),
    })]]);
    globalThis.localStorage = { getItem: k => kept.get(k) ?? null, setItem: (k, v) => kept.set(k, String(v)) };
    globalThis.document = { getElementById: () => null, querySelector: () => null };
    globalThis.requestAnimationFrame = () => 0;
    const calls = [];
    const invoke = async (cmd, a) => {
        if (cmd.startsWith('player_re')) calls.push([cmd, a]);
        return cmd === 'player_paths_exist' ? a.paths.map(() => true) : [];
    };
    globalThis.window = { __TAURI__: { core: { invoke } } };
    const lib = await import(`../src/js/library.js?edit=${Math.random()}`);
    const now = { id: null, state: 'stopped' };
    let seq = 1;
    const stopped = [];
    const take = entries => entries.forEach(e => { e.trackId = seq++; });
    await lib.initLibrary({
        listHooks: {
            nowPlaying: () => ({ ...now }),
            stopIfOn: es => stopped.push(...es.map(e => e.path)),
            addedTo: async (es, id) => { calls.push(['addedTo', id]); take(es); },
        },
        renderFileQueue: () => {}, convLive: () => false, addFiles: (_, es) => take(es),
    });
    if (held) { now.id = state.list[1].trackId; now.state = 'playing'; }
    lib.switchPlaylist(2);
    calls.length = 0;
    const saved = id => lib.getPlaylists().find(p => p.id === id).entries.map(e => e.path).join(' ');
    return { lib, calls, stopped, saved };
}

test('a playlist not shown is changed in its saved list; the one shown is not touched', async () => {
    const { lib, calls, saved } = await page();
    assert.equal(lib.moveSaved(1, 0, 2), true);
    assert.equal(saved(1), 'a2 a3 a1');
    assert.equal(lib.removeSaved(1, 1), true);
    assert.equal(lib.insertSaved(1, 1, ['x', 'y']), 1);
    assert.equal(saved(1), 'a2 x y a1');
    assert.equal(lib.removeSaved(1, 9), false);
    assert.equal(lib.moveSaved(2, 0, 1), false, 'the one shown is the list\'s own to change');
    assert.deepEqual(state.list.map(e => e.path), ['b1', 'b2']);
    assert.deepEqual(calls, [], 'the player holds none of its tracks');
});

test('a playlist that plays behind the one shown: the player follows, and it comes back as it was made', async () => {
    const { lib, calls, stopped, saved } = await page({ held: true });
    lib.moveSaved(1, 0, 2);
    assert.deepEqual(calls.splice(0), [['player_reorder', { ids: [2, 3, 1] }]]);
    lib.insertSaved(1, 1, ['x']);
    await new Promise(r => setImmediate(r));
    const [added, order] = calls.splice(0);
    assert.deepEqual(added, ['addedTo', 1]);
    assert.equal(order[0], 'player_reorder');
    assert.equal(order[1].ids.length, 4);
    assert.deepEqual([order[1].ids[0], ...order[1].ids.slice(2)], [2, 3, 1]);
    lib.removeSaved(1, 0);   // a2, on the air
    assert.deepEqual(stopped, ['a2']);
    assert.deepEqual(calls.splice(0), [['player_remove', { id: 2 }]]);
    assert.equal(saved(1), 'x a3 a1');
    lib.switchPlaylist(1);
    assert.deepEqual(state.list.map(e => e.path), ['x', 'a3', 'a1']);
});
