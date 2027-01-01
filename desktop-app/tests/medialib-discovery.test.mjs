// Discovery (medialib/discovery-*.js): Last.fm's answers made one shape, the
// ask for each place, and whether a Last.fm track is in the library.

import test from 'node:test';
import assert from 'node:assert/strict';

import {
    PARSE, pickImage, askOf, shapeOf, urlOf, createClient, errorText, keyLooksRight, shortCount, COUNTRIES,
} from '../src/js/medialib/discovery-lastfm.js';
import {
    plain, bareTitle, sameTitle, sameArtist, askFor, bestMatch, createFinder,
} from '../src/js/medialib/discovery-match.js';
import { registerSource, readySources, offerFor } from '../src/js/medialib/discovery-sources.js';
import { TOOLS } from '../src/js/medialib/model.js';

const BLANK = 'https://lastfm.freetls.fastly.net/i/u/34s/2a96cbd8b46e442fc41c2b86b821562f.png';

test('Discovery is the first of the Library window pages, the Visualizer still last', () => {
    assert.equal(TOOLS[0], 'discovery');
    assert.equal(TOOLS.at(-1), 'visualizer');
});

test('pictures: the largest allowed, never the grey star', () => {
    const im = [
        { size: 'small', '#text': 'https://x/s.jpg' }, { size: 'medium', '#text': 'https://x/m.jpg' },
        { size: 'large', '#text': 'https://x/l.jpg' }, { size: 'extralarge', '#text': 'https://x/xl.jpg' },
    ];
    assert.equal(pickImage(im), 'https://x/l.jpg');
    assert.equal(pickImage(im, 'extralarge'), 'https://x/xl.jpg');
    assert.equal(pickImage([{ size: 'large', '#text': BLANK }]), '');
    assert.equal(pickImage(undefined), '');
});

test('the shapes of Last.fm made one', () => {
    const chart = PARSE['chart.gettoptracks']({
        tracks: { track: [{ name: 'Song', artist: { name: 'Band' }, listeners: '1200', playcount: '5000', url: 'u', image: [{ size: 'large', '#text': BLANK }] }], '@attr': { totalPages: '20' } },
    });
    assert.deepEqual(chart.items[0], { name: 'Song', artist: 'Band', album: '', url: 'u', image: '', listeners: 1200, playcount: 5000, match: null, duration: null });
    assert.equal(chart.pages, 20);

    const search = PARSE['track.search']({
        results: { 'opensearch:totalResults': '120', 'opensearch:itemsPerPage': '50', trackmatches: { track: [{ name: 'S', artist: 'A', listeners: '3' }] } },
    });
    assert.equal(search.items[0].artist, 'A');
    assert.equal(search.pages, 3);

    const geoA = PARSE['geo.gettopartists']({ topartists: { artist: { name: 'One', listeners: '9' } } });
    assert.equal(geoA.items.length, 1);
    assert.equal(geoA.items[0].name, 'One');

    const album = PARSE['album.getinfo']({
        album: {
            name: 'LP', artist: 'Band', image: [{ size: 'extralarge', '#text': 'https://x/c.jpg' }],
            tracks: { track: { name: 'Only', artist: { name: 'Band' }, duration: 200 } }, tags: { tag: [{ name: 'rock' }] },
        },
    });
    assert.equal(album.album.name, 'LP');
    assert.deepEqual(album.items.map(t => [t.name, t.artist, t.album, t.image]), [['Only', 'Band', 'LP', 'https://x/c.jpg']]);
    assert.deepEqual(album.tags, ['rock']);

    const sim = PARSE['track.getsimilar']({ similartracks: { track: [{ name: 'B', artist: { name: 'Y' }, match: 0.42 }] } });
    assert.equal(sim.items[0].match, 0.42);

    const tops = PARSE['artist.gettopalbums']({ topalbums: { '@attr': { artist: 'Z' }, album: [{ name: '(null)' }, { name: 'Good', artist: { name: 'Z' } }] } });
    assert.deepEqual(tops.items.map(a => a.name), ['Good']);
});

test('each place is one ask', () => {
    assert.deepEqual(askOf({ mode: 'chart', scope: 'world', kind: 'tracks' }), { method: 'chart.gettoptracks', params: { page: 1, limit: 50 } });
    assert.equal(askOf({ mode: 'chart', scope: 'world', kind: 'artists' }).method, 'chart.gettopartists');
    assert.deepEqual(askOf({ mode: 'chart', scope: 'country', kind: 'tracks', country: 'Germany' }, 2), { method: 'geo.gettoptracks', params: { country: 'Germany', page: 2, limit: 50 } });
    assert.equal(askOf({ mode: 'chart', scope: 'country', kind: 'artists', country: 'Japan' }).method, 'geo.gettopartists');
    assert.equal(askOf({ mode: 'chart', scope: 'genre', kind: 'albums', tag: 'jazz' }).method, 'tag.gettopalbums');
    assert.equal(askOf({ mode: 'search', q: 'x', kind: 'artists' }).method, 'artist.search');
    assert.deepEqual(askOf({ mode: 'similar', track: { name: 'T', artist: 'A' } }), { method: 'track.getsimilar', params: { artist: 'A', track: 'T', limit: 100 } });
    assert.equal(askOf({ mode: 'artist', name: 'A', kind: 'similar' }).method, 'artist.getsimilar');
    assert.equal(askOf({ mode: 'album', name: 'L', artist: 'A' }).method, 'album.getinfo');
    assert.equal(shapeOf({ mode: 'artist', kind: 'similar' }), 'artists');
    assert.equal(shapeOf({ mode: 'album' }), 'tracks');
    assert.equal(shapeOf({ mode: 'chart', kind: 'albums' }), 'albums');
    assert.ok(COUNTRIES.some(c => c.name === 'Russian Federation' && c.label === 'Russia'));
});

test('the client: the key, the errors, an answer kept', async () => {
    const u = urlOf('geo.gettoptracks', { country: 'Germany', page: 1 }, 'k');
    assert.ok(u.startsWith('https://ws.audioscrobbler.com/2.0/?'));
    assert.match(u, /method=geo\.gettoptracks/);
    assert.match(u, /country=Germany/);
    assert.match(u, /format=json/);

    let asked = 0;
    const ok = createClient({
        getKey: () => 'k',
        fetchFn: async () => { asked++; return { ok: true, status: 200, json: async () => ({ tracks: { track: [{ name: 'S', artist: { name: 'A' } }] } }) }; },
    });
    const a = await ok.call('chart.getTopTracks', { page: 1 });
    await ok.call('chart.getTopTracks', { page: 1 });
    assert.equal(a.items[0].name, 'S');
    assert.equal(asked, 1);

    const none = createClient({ getKey: () => '' });
    await assert.rejects(none.call('chart.gettoptracks'), e => e.noKey === true);

    const bad = createClient({ getKey: () => 'k', fetchFn: async () => ({ ok: false, status: 403, json: async () => ({ error: 10, message: 'Invalid API key' }) }) });
    await assert.rejects(bad.call('chart.gettoptracks'), e => e.code === 10 && /API key/.test(e.message));

    const off = createClient({ getKey: () => 'k', fetchFn: async () => { throw new TypeError('Failed to fetch'); } });
    await assert.rejects(off.call('chart.gettoptracks'), /cannot be reached/);

    assert.match(errorText(29), /slow down/);
    assert.ok(keyLooksRight('0123456789abcdef0123456789ABCDEF'));
    assert.ok(!keyLooksRight('short'));
    assert.equal(shortCount(1234567), '1.2M');
    assert.equal(shortCount(45210), '45K');
    assert.equal(shortCount(980), '980');
});

test('names compared as a listener would', () => {
    assert.equal(plain('Beyoncé & JAY-Z'), 'beyonce and jay z');
    assert.equal(plain("Don't Stop Me Now"), 'dont stop me now');
    assert.equal(bareTitle('Hey Jude - Remastered 2015'), 'hey jude');
    assert.equal(bareTitle('Song (feat. Someone)'), 'song');
    assert.equal(bareTitle('Song (Live at Wembley)'), 'song');
    assert.equal(bareTitle('Song (Part 2)'), 'song part 2');
    assert.ok(sameTitle('Bohemian Rhapsody - Remastered 2011', 'Bohemian Rhapsody'));
    assert.ok(!sameTitle('Song (Part 2)', 'Song'));
    assert.ok(sameArtist('The Beatles', 'Beatles'));
    assert.ok(sameArtist('Daft Punk feat. Pharrell Williams', 'Daft Punk'));
    assert.ok(sameArtist('Земфира', 'земфира'));
    assert.ok(!sameArtist('Queen', 'Queens of the Stone Age'));
    assert.ok(sameArtist('Eminem', 'Eminem featuring Dido'));
    assert.ok(!sameArtist('Eminem featuring Dido', 'Dido with Eminem'), 'the main artist decides');
});

test('the library is asked words it can find', () => {
    assert.equal(askFor({ name: "Don't Stop Me Now", artist: 'Queen' }), 'stop now me');
    assert.equal(askFor({ name: 'Hey Jude - Remastered 2015', artist: 'The Beatles' }), 'jude hey');
    assert.equal(askFor({ name: 'Кино', artist: 'X' }), 'кино');
    assert.equal(askFor({ name: '...', artist: 'Moby' }), 'moby');
});

test('the best copy in the library: same title and artist, the higher resolution', () => {
    const tracks = [
        { path: 'a.mp3', title: 'Song', artist: 'Band', tag: 'MP3' },
        { path: 'b.flac', title: 'Song (Remastered)', artist: 'Band', tag: '24/96' },
        { path: 'c.flac', title: 'Song', artist: 'Other', tag: '24/192' },
    ];
    const rank = t => ({ MP3: 1, '24/96': 5, '24/192': 6 }[t.tag] || 0);
    assert.equal(bestMatch({ name: 'Song', artist: 'Band' }, tracks, rank).path, 'b.flac');
    assert.equal(bestMatch({ name: 'Nope', artist: 'Band' }, tracks, rank), null);
});

test('the finder asks the library once per track', async () => {
    const asks = [];
    const f = createFinder(async q => { asks.push(q); return { tracks: [{ path: 'x.flac', title: 'Song', artist: 'Band', tag: 'FLAC' }] }; });
    const hits = [];
    await f.findAll([{ name: 'Song', artist: 'Band' }, { name: 'Song', artist: 'Band' }, { name: 'Other', artist: 'Band' }], (i, h) => { hits[i] = h?.path || null; }, 1);
    assert.deepEqual(hits, ['x.flac', 'x.flac', null]);
    assert.deepEqual(asks, ['song', 'other']);
    f.forget();
    await f.find({ name: 'Song', artist: 'Band' });
    assert.equal(asks.length, 3);
});

test('sources: none by default; one that is ready gives its offer', async () => {
    assert.equal(readySources().length, 0);
    assert.equal(await offerFor({ name: 'S', artist: 'A' }), null);
    const off = registerSource({ id: 'home', name: 'My server', ready: () => true, find: async t => (t.name === 'S' ? { label: 'FLAC' } : null), get: async () => ({ path: 'p' }) });
    const o = await offerFor({ name: 'S', artist: 'A' });
    assert.equal(o.label, 'FLAC');
    assert.equal(o.source.id, 'home');
    off();
    assert.equal(readySources().length, 0);
});
