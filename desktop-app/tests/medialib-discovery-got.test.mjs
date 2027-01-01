import test from 'node:test';
import assert from 'node:assert/strict';
import { createGot, GOT_STORE } from '../src/js/medialib/discovery-got.js';
import { createFinder, byPlace } from '../src/js/medialib/discovery-match.js';

const mem = (init = {}) => { const m = { ...init }; return { m, get: k => m[k] ?? null, set: (k, v) => { m[k] = v; } }; };
const T = { name: 'Any Time, Any Place', artist: 'Janet Jackson' };

test('a download is its track\'s after a restart, though its tags name another artist', async () => {
    const s = mem();
    const g = createGot(s);
    g.watch([{ id: 's1', state: 'running', track: T }]);
    g.watch([{ id: 's1', state: 'done', track: T, path: 'E:\\M\\a.flac' }]);
    const again = createGot(s);
    const search = async () => ({ tracks: [{ path: 'E:\\M\\a.flac', title: 'Any Time, Any Place', artist: 'Janet' }] });
    const got = async t => { const path = again.pathOf(t); return path && { path }; };
    assert.equal(await createFinder(search, () => 0).find(T), null, 'the names alone do not find it');
    assert.equal((await createFinder(search, () => 0, async p => p.map(() => true), () => {}, got).find(T)).path, 'E:\\M\\a.flac');
    assert.equal(await createFinder(search, () => 0, async p => p.map(() => false), () => {}, got).find(T), null, 'deleted from the disk');
});

test('a job done before the page looked, an upgrade and a cancelled one are not remembered', () => {
    const g = createGot(mem());
    g.watch([{ id: 1, state: 'done', track: T, path: 'x' }]);
    g.watch([{ id: 2, state: 'running', track: T, origin: { kind: 'upgrade' } }, { id: 3, state: 'running', track: T }]);
    g.watch([{ id: 2, state: 'done', track: T, path: 'y', origin: { kind: 'upgrade' } }, { id: 3, state: 'cancelled', track: T }]);
    assert.equal(g.pathOf(T), null);
});

test('it follows a moved file, keeps to its size and survives a broken store', () => {
    const s = mem({ [GOT_STORE]: '{broken' });
    const g = createGot(s, 2);
    g.remember(T, 'E:/M/a.flac');
    assert.equal(g.repoint(new Map([['e:\\m\\A.flac', 'E:\\N\\a.flac']])), 1);
    assert.equal(createGot(s).pathOf(T), 'E:\\N\\a.flac');
    g.remember({ name: 'B', artist: 'b' }, 'b');
    g.remember({ name: 'C', artist: 'c' }, 'c');
    assert.equal(g.pathOf(T), null);
    assert.equal(g.pathOf({ name: 'C', artist: 'c' }), 'c');
});

test('a file downloaded before is known by its place, though its tags say another edit or credit', async () => {
    const at = (path, title, artist) => ({ path, title, artist });
    const V = { name: 'Voyage Voyage (Electro Edit)', artist: 'Desireless & Dj Allan Back & DJ WS' };
    const file = at('E:\\MUSIC\\Desireless & Dj Allan Back & DJ WS\\Voyage Voyage (Electro Edit)\\Voyage Voyage (Electro Edit).mp3', 'Voyage Voyage (Electro Extended Edit)', 'Desireless, DJ Ws, DJ Allan Back');
    const search = async () => ({ tracks: [file] });
    assert.equal((await createFinder(search, () => 0).find(V))?.path, file.path);
    assert.equal(await createFinder(search, () => 0, async p => p.map(() => false)).find(V), null, 'deleted from the disk');
    const one = (t, f) => byPlace(t, [f]).length;
    assert.equal(one(T, at('/m/Janet Jackson/Janet/03 - Any Time, Any Place (2).flac', 'Any Time, Any Place', 'Janet')), 1);
    // The tags tell another song: a remix, another title, another artist.
    const F = { name: 'Free Your Mind', artist: 'Prospa & Sybil & Cloonee' };
    const f = 'E:\\MUSIC\\Prospa & Sybil & Cloonee\\Free Your Mind\\Free Your Mind.mp3';
    assert.equal(one(F, at(f, 'Free Your Mind (Tom Gasco & Elvix Garcia Remix)', 'Prospa & Cloonee feat. Sybil')), 0);
    assert.equal(one(F, at(f, 'NEL', 'Prospa')), 0);
    assert.equal(one({ name: 'Last Christmas (Single Version)', artist: 'Wham!' }, at('/m/Wham!/Hits/Last Christmas (Single Version).mp3', 'Last Christmas [bergwall Remix]', 'Wham')), 0);
    assert.equal(one({ name: 'Mami', artist: '730 Huncho & CrackHouse' }, at('/m/730 Huncho & CrackHouse/Mami/Mami.mp3', 'Mami', 'Pitbull')), 0);
    // Elsewhere: its place says nothing.
    assert.equal(one(V, { ...file, path: 'E:\\MUSIC\\Sets\\2026\\Voyage Voyage (Electro Edit).mp3' }), 0);
});
