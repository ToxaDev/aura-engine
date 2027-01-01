import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spotifyRef, embedTracks, listRows, placeholderPath } from '../src/js/medialib/list-import.js';

test('a Spotify link names its playlist or album', () => {
    assert.deepEqual(spotifyRef('https://open.spotify.com/playlist/6LJiByrYPNR9ytQtg2B6no?si=419027d600744d47'), { kind: 'playlist', id: '6LJiByrYPNR9ytQtg2B6no' });
    assert.deepEqual(spotifyRef('open.spotify.com/intl-de/album/4aawyAB9vmqN3uQ7FjRGTy'), { kind: 'album', id: '4aawyAB9vmqN3uQ7FjRGTy' });
    assert.equal(spotifyRef('Lil Uzi Vert'), null);
});

test('an embed page gives its tracks, the first artist to search by', () => {
    const data = { props: { pageProps: { state: { data: { entity: { name: 'TOP', trackList: [
        { title: 'Patek', subtitle: 'Future, Lil Uzi Vert' }, { title: 'YOSEMITE', subtitle: 'Travis Scott' }, { title: '', subtitle: 'x' },
    ] } } } } } };
    const r = embedTracks(`<html><script id="__NEXT_DATA__" type="application/json">${JSON.stringify(data)}</script></html>`);
    assert.equal(r.title, 'TOP');
    assert.deepEqual(r.tracks.map(t => [t.artist, t.name]), [['Future', 'Patek'], ['Travis Scott', 'YOSEMITE']]);
    assert.equal(embedTracks('<html></html>'), null);
});

test('the whole list as rows: the library files, waiting rows for the rest, downloaded unless queued', async () => {
    const added = [];
    const queued = { state: 'running', origin: null };
    const queue = { find: t => (t.name === 'B' ? queued : null), add: items => { added.push(...items); return items.length; } };
    const r = await listRows([{ name: 'A', artist: 'x' }, { name: 'B', artist: 'x' }, { name: 'C', artist: 'x' }], { list: 'TOP', queue, have: async t => (t.name === 'C' ? { path: 'E:\\M\\c.flac' } : null), root: 'E:\\MUSIC' });
    assert.deepEqual([r.added, r.had, r.queued], [1, 1, 1]);
    assert.deepEqual(r.paths, ['E:\\MUSIC\\.aura-list\\TOP\\x - A.flac', 'E:\\MUSIC\\.aura-list\\TOP\\x - B.flac', 'E:\\M\\c.flac']);
    assert.equal(added[0].origin.path, r.paths[0], 'its file fills the row when it comes');
    assert.equal(queued.origin.path, r.paths[1], 'a track queued before fills its row too');
    assert.equal(placeholderPath('A/B', { artist: 'x', name: 'y?' }, 'D:\\'), 'D:\\.aura-list\\A B\\x - y.flac');
});
