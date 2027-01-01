import { test } from 'node:test';
import assert from 'node:assert/strict';
import { followMoves, MOVES_SEQ_KEY } from '../src/js/medialib/follow-moves.js';

const store = () => { const m = new Map(); return { getItem: k => m.get(k) ?? null, setItem: (k, v) => m.set(k, v) }; };

test('playlist rows follow the library moves in order, once', async () => {
    const rows = [{ path: 'a.mp3' }, { path: 'x.mp3' }];
    const repoint = map => { let n = 0; for (const r of rows) if (map.has(r.path)) { r.path = map.get(r.path); n++; } return n; };
    const moves = [{ seq: 1, from: 'a.mp3', to: 'b.mp3' }, { seq: 2, from: 'b.mp3', to: 'c.flac' }];
    const asked = [];
    const lib = async (cmd, a) => { asked.push(a.since); return { moves: moves.filter(m => m.seq > a.since), seq: 2 }; };
    const s = store();
    assert.equal(await followMoves(lib, repoint, s), 2);
    assert.deepEqual(rows.map(r => r.path), ['c.flac', 'x.mp3']);
    assert.equal(s.getItem(MOVES_SEQ_KEY), '2');
    assert.equal(await followMoves(lib, repoint, s), 0);
    assert.deepEqual(asked, [0, 2]);
});

test('moves begun anew are taken from the start', async () => {
    const rows = [{ path: 'a.mp3' }];
    const repoint = map => { const r = rows[0]; if (map.has(r.path)) { r.path = map.get(r.path); return 1; } return 0; };
    const lib = async (cmd, a) => ({ moves: a.since ? [] : [{ seq: 1, from: 'a.mp3', to: 'a.flac' }], seq: 1 });
    const s = store();
    s.setItem(MOVES_SEQ_KEY, '40');
    assert.equal(await followMoves(lib, repoint, s), 1);
    assert.equal(rows[0].path, 'a.flac');
});
