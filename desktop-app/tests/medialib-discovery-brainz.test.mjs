// Discovery on ListenBrainz and MusicBrainz (medialib/discovery-brainz.js):
// the page's asks answered in the same shapes as from Deezer, the lists a
// catalogue lacks refused in words, busy answers retried, the page's switch.

import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

import {
    createListenBrainzClient, createMusicBrainzClient, createAsker, CAPS, caaRelease, caaGroup, creditName,
    mbTrack, lbTrack, uniqueTracks, luc, lbTagOf, GENRE_CHIPS, APPLE_COUNTRIES, genreWords, ofGenre,
    appleMusicChart, appleMusicChartUrl,
} from '../src/js/medialib/discovery-brainz.js';
import { createDiskCache } from '../src/js/medialib/discovery-net.js';
import { askOf } from '../src/js/medialib/discovery-lastfm.js';

function memStorage() {
    const m = new Map();
    return { getItem: k => (m.has(k) ? m.get(k) : null), setItem: (k, v) => m.set(k, String(v)), removeItem: k => m.delete(k) };
}
const noPace = () => ({ turn: async () => {}, hold() {} });
const cache = key => createDiskCache({ storage: memStorage(), key });
const DP = '056e4f3e-d505-4dad-8ec1-d04f521cbb56';

/// The two services answering by URL; what was asked is kept.
function fake(routes) {
    const asked = [];
    const getJson = async url => {
        asked.push(url);
        for (const [re, fn] of routes) {
            const m = url.match(re);
            if (m) { const r = typeof fn === 'function' ? fn(new URL(url).searchParams, m) : fn; if (r instanceof Error) throw r; return r; }
        }
        const e = new Error('HTTP 404'); e.status = 404; throw e;
    };
    return { getJson, asked };
}
const opts = getJson => ({
    getJson, sleep: async () => {},
    cache: cache('lb'), mbCache: cache('mb'), lists: cache('lists'), pacer: noPace(), mbPacer: noPace(),
});
const mbOpts = getJson => ({ getJson, sleep: async () => {}, cache: cache('mb'), pacer: noPace() });

const ARTIST_SEARCH = [/ws\/2\/artist\?query=artist/, { artists: [{ id: 'x', name: 'Daft Punk Tribute' }, { id: DP, name: 'Daft Punk' }] }];

test('covers: a release by its two numbers, a release group by its id', () => {
    assert.equal(caaRelease('r1', 42, 250), 'https://coverartarchive.org/release/r1/42-250.jpg');
    assert.equal(caaRelease('', 42), '');
    assert.equal(caaGroup('g1', 500), 'https://coverartarchive.org/release-group/g1/front-500');
});

test('an artist credit reads as one name', () => {
    assert.equal(creditName([{ name: 'A', joinphrase: ' & ' }, { name: 'B', joinphrase: ' feat. ' }, { artist: { name: 'C' } }]), 'A & B feat. C');
});

test('a MusicBrainz recording: the official album first, its cover, one row per song', () => {
    const r = {
        id: 'rec1', title: 'Get Lucky', length: 248000, 'artist-credit': [{ name: 'Daft Punk' }],
        releases: [
            { title: 'Hits 2013', status: 'Official', 'release-group': { id: 'gc', 'primary-type': 'Album', 'secondary-types': ['Compilation'] } },
            { title: 'Random Access Memories', status: 'Official', 'release-group': { id: 'ram', 'primary-type': 'Album' } },
        ],
    };
    const t = mbTrack(r);
    assert.equal(t.album, 'Random Access Memories');
    assert.equal(t.image, caaGroup('ram'));
    assert.equal(t.duration, 248);
    assert.equal(t.url, 'https://musicbrainz.org/recording/rec1');
    assert.equal(uniqueTracks([t, { ...t, album: 'Other' }, { ...t, name: 'Lose Yourself to Dance', mbid: 'rec2' }]).length, 2);
});

test('a ListenBrainz row: name, artist, album, plays, cover', () => {
    const t = lbTrack({ track_name: 'SWIM', artist_name: 'BTS', release_name: 'ARIRANG', listen_count: 153158, caa_release_mbid: 'r', caa_id: 7, recording_mbid: 'm' });
    assert.deepEqual([t.name, t.artist, t.album, t.listeners, t.image], ['SWIM', 'BTS', 'ARIRANG', 153158, caaRelease('r', 7)]);
    assert.equal(lbTrack({ recording_name: 'Harder', artist_name: 'Daft Punk', total_listen_count: 5 }).listeners, 5);
});

test('Lucene characters are escaped in a phrase; genre chips in MusicBrainz names', () => {
    assert.equal(luc('AC/DC: "Back"'), 'AC\\/DC\\: \\"Back\\"');
    assert.equal(lbTagOf('hip-hop'), 'hip hop');
    assert.equal(lbTagOf('rnb'), 'r&b');
    assert.equal(lbTagOf('Rock'), 'rock');
    assert.ok(GENRE_CHIPS.includes('rap') && GENRE_CHIPS.includes('jazz'));
});

test('ListenBrainz: the world chart from the week\'s 500 most played, three of an artist at most, paged here', async () => {
    const rows = [];
    for (let i = 0; i < 120; i++) rows.push({ track_name: `t${i}`, artist_name: i < 30 ? 'BTS' : `A${i}`, listen_count: 1000 - i });
    const f = fake([[/stats\/sitewide\/recordings/, () => ({ payload: { total_recording_count: 500, offset: 0, recordings: rows } })]]);
    const c = createListenBrainzClient(opts(f.getJson));
    const ask = askOf({ mode: 'chart', scope: 'world', kind: 'tracks' }, 1);
    const r = await c.call(ask.method, ask.params);
    assert.deepEqual(r.items.slice(0, 4).map(t => t.name), ['t0', 't1', 't2', 't30']);
    assert.equal(r.items.length, 50);
    assert.equal(r.pages, 2, '3 + 90 tracks');
    const r2 = await c.call(ask.method, { ...ask.params, page: 2 });
    assert.equal(r2.items[0].name, 't77');
    const lbAsked = f.asked.filter(u => !u.includes('apple.com'));
    assert.equal(lbAsked.length, 1, 'one ask for every page (Apple’s charts answered nothing here)');
    assert.match(lbAsked[0], /count=500&offset=0&range=week/);
});

test('ListenBrainz: music from a country - its artists ranked by listens, their best tracks in rounds', async () => {
    const f = fake([
        [/ws\/2\/artist\?query=country%3AUA/, q => (Number(q.get('offset')) === 0
            ? { count: 3, artists: [{ id: 'oe', name: 'Okean Elzy' }, { id: 'dr', name: 'Drudkh' }, { id: 'zz', name: 'Nobody Heard' }] }
            : { count: 3, artists: [] })],
        [/stats\/sitewide\/artists/, { payload: { artists: [{ artist_mbid: 'jj', artist_name: 'Jinjer' }, { artist_mbid: 'us', artist_name: 'US Star' }] } }],
        [/metadata\/artist/, [{ artist_mbid: 'jj', name: 'Jinjer', area: 'Ukraine' }, { artist_mbid: 'us', name: 'US Star', area: 'United States' }]],
        [/popularity\/artist$/, [{ artist_mbid: 'oe', total_listen_count: 1900 }, { artist_mbid: 'dr', total_listen_count: 680 }, { artist_mbid: 'zz', total_listen_count: 0 }, { artist_mbid: 'jj', total_listen_count: 900 }]],
        [/lb-radio\/artist\/(\w+)/, (q, m) => ({ [m[1]]: [1, 2, 3, 4, 5].map(n => ({ recording_mbid: `${m[1]}${n}`, total_listen_count: 10 - n })) })],
        [/metadata\/recording/, q => Object.fromEntries(q.get('recording_mbids').split(',').map(id => [id, { recording: { name: id }, artist: { name: id.slice(0, 2) } }]))],
    ]);
    const bodies = [];
    const c = createListenBrainzClient(opts(async (url, body) => { if (body) bodies.push(body); return f.getJson(url); }));
    const ar = await c.call('geo.gettopartists', { country: 'Ukraine', page: 1, limit: 50 });
    assert.deepEqual(ar.items.map(a => [a.name, a.listeners]), [['Okean Elzy', 1900], ['Jinjer', 900], ['Drudkh', 680]]);
    assert.deepEqual(bodies[0].artist_mbids.sort(), ['dr', 'jj', 'oe', 'zz']);
    const tr = await c.call('geo.gettoptracks', { country: 'Ukraine', page: 1, limit: 50 });
    assert.deepEqual(tr.items.slice(0, 4).map(t => t.name), ['oe1', 'jj1', 'dr1', 'oe2']);
    assert.equal(tr.items.length, 12);
    assert.equal(f.asked.filter(u => /query=country/.test(u)).length, 1, 'the country is searched once');
    await assert.rejects(c.call('geo.gettoptracks', { country: 'Atlantis' }), e => e.unsupported);
    assert.equal(c.caps.country, true);
});

test('ListenBrainz refusing an artist’s top tracks (401): its MusicBrainz recordings ranked by their listens, one row a song, other takes out', async () => {
    const recs = Array.from({ length: 70 }, (_, i) => ({ id: `r${i}`, title: `T${i}` }));
    recs.push({ id: 'dup', title: 'T0' }, { id: 'live', title: 'T1 (Live)' }, { id: 'vid', title: 'T2', video: true });
    const bodies = [];
    const refused = Object.assign(new Error('HTTP 401'), { status: 401 });
    const f = fake([
        ARTIST_SEARCH,
        [/top-recordings-for-artist/, refused],
        [/ws\/2\/recording\?artist=056e/, q => { const off = Number(q.get('offset')); return { 'recording-count': recs.length, recordings: recs.slice(off, off + 100) }; }],
        [/lb-radio\/artist\/056e/, q => (assert.equal(q.get('max_similar_artists'), '0'), q.get('pop_begin') === '90' ? { [DP]: [{ recording_mbid: 'radio', total_listen_count: 1 }] } : {})],
        [/\/1\/popularity\/recording/, () => [...recs, { id: 'radio' }].map(r => ({ recording_mbid: r.id, total_listen_count: r.id === 'dup' ? 3 : r.id === 'live' ? 1000 : r.id === 'radio' ? 0.5 : 100 - Number(r.id.slice(1)) }))],
        [/metadata\/recording/, q => Object.fromEntries(q.get('recording_mbids').split(',').map(id => [id, { recording: { name: (recs.find(r => r.id === id) || { title: 'Radio' }).title }, artist: { name: 'Daft Punk' }, release: { name: 'LP' } }]))],
    ]);
    const c = createListenBrainzClient({ ...opts(async (url, body) => { if (body) bodies.push(body); return f.getJson(url); }), hasToken: async () => false });
    const r1 = await c.call('artist.gettoptracks', { artist: 'daft punk', page: 1, limit: 50 });
    assert.deepEqual(r1.items.slice(0, 3).map(t => t.name), ['T0', 'T1', 'T2']);
    assert.equal(r1.items[0].listeners, 103, 'two recordings of one song: one row, its listens summed');
    assert.ok(!r1.items.some(t => /Live/.test(t.name)), 'the live take is out');
    const r = await c.call('artist.gettoptracks', { artist: 'daft punk', page: 2, limit: 50 });
    assert.equal(r.items[0].name, 'T50');
    assert.equal(r.items.length, 21);
    assert.equal(r.items.at(-1).name, 'Radio', 'LB Radio’s popular band joins those MusicBrainz lists');
    assert.ok(bodies[0].recording_mbids.includes('r69') && bodies[0].recording_mbids.includes('radio') && !bodies[0].recording_mbids.includes('vid'));
    assert.equal(f.asked.filter(u => /top-recordings-for-artist/.test(u)).length, 1, 'its own list asked once');
    assert.equal(f.asked.filter(u => /recording\?artist/.test(u)).length, 1, 'the artist is browsed once for all pages');
});

test('ListenBrainz: the artist’s own top tracks when it gives them; its own albums with a token', async () => {
    const f = fake([
        ARTIST_SEARCH,
        [/popularity\/top-recordings-for-artist\/056e/, Array.from({ length: 70 }, (_, i) => ({ recording_name: `T${i}`, artist_name: 'Daft Punk', total_listen_count: 100 - i }))],
        [/popularity\/top-release-groups-for-artist\/056e/, [{ release_group_mbid: 'g', release_group_name: 'Discovery', artist_name: 'Daft Punk', total_listen_count: 9 }]],
    ]);
    const c = createListenBrainzClient({ ...opts(f.getJson), hasToken: async () => true });
    const r = await c.call('artist.gettoptracks', { artist: 'daft punk', page: 2, limit: 50 });
    assert.equal(r.items[0].name, 'T50');
    assert.equal(r.pages, 2);
    assert.deepEqual((await c.call('artist.gettopalbums', { artist: 'daft punk' })).items.map(a => a.name), ['Discovery']);
});

test('ListenBrainz: an artist’s albums - studio albums by their listens, then compilations and live ones', async () => {
    const bodies = [];
    const f = fake([
        ARTIST_SEARCH,
        [/ws\/2\/release-group\?artist=056e/, q => (assert.equal(q.get('type'), 'album'), { 'release-group-count': 3, 'release-groups': [
            { id: 'ha', title: 'Homework', 'first-release-date': '1997' },
            { id: 'di', title: 'Discovery', 'first-release-date': '2001' },
            { id: 'al', title: 'Alive 1997', 'first-release-date': '2001', 'secondary-types': ['Live'] },
        ] })],
        [/\/1\/popularity\/release-group/, [{ release_group_mbid: 'ha', total_listen_count: 10 }, { release_group_mbid: 'di', total_listen_count: 50 }, { release_group_mbid: 'al', total_listen_count: 999 }]],
    ]);
    const c = createListenBrainzClient({ ...opts(async (url, body) => { if (body) bodies.push(body); return f.getJson(url); }), hasToken: async () => false });
    const r = await c.call('artist.gettopalbums', { artist: 'daft punk' });
    assert.deepEqual(r.items.map(a => [a.name, a.playcount]), [['Discovery', 50], ['Homework', 10], ['Alive 1997', 999]]);
    assert.equal(r.items[0].artist, 'Daft Punk');
    assert.deepEqual(bodies[0].release_group_mbids.sort(), ['al', 'di', 'ha']);
});

test('ListenBrainz: a genre’s top from the most played bands of LB Radio’s pool, by listens, only songs of the genre', async () => {
    const bands = [];
    const tagged = (tag, count) => ({ tag, count });
    const f = fake([
        [/lb-radio\/tags/, q => {
            assert.equal(q.get('tag'), 'hip hop');
            bands.push(`${q.get('pop_begin')}-${q.get('pop_end')}`);
            return [{ recording_mbid: 'a', percent: 1 }, { recording_mbid: 'cold', percent: 2 }, { recording_mbid: 'b', percent: 20 }, { recording_mbid: 'a', percent: 30 }];
        }],
        [/popularity\/recording/, [
            { recording_mbid: 'a', total_listen_count: 50 }, { recording_mbid: 'b', total_listen_count: 900 }, { recording_mbid: 'cold', total_listen_count: 5000 },
        ]],
        [/metadata\/recording/, q => {
            assert.equal(q.get('recording_mbids'), 'cold,b,a');
            assert.match(q.get('inc'), /tag/);
            return {
                a: { recording: { name: 'Song A' }, artist: { name: 'X', artists: [{ artist_mbid: 'xa' }] }, release: { name: 'LP', release_group_mbid: 'g1', caa_release_mbid: 'r', caa_id: 1 },
                    tag: { artist: [tagged('east coast hip hop', 7), tagged('jazz rap', 2)] } },
                b: { recording: { name: 'Song B' }, artist: { name: 'Y', artists: [{ artist_mbid: 'ya' }] }, release: { name: 'EP', release_group_mbid: 'g2' },
                    tag: { release_group: [tagged('hip hop', 4)], artist: [tagged('pop', 9)] } },
                // In the pool, one listener once tagged it so: not of the genre.
                cold: { recording: { name: 'Yellow' }, artist: { name: 'Coldplay' }, release: { name: 'Parachutes' },
                    tag: { artist: [tagged('alternative rock', 36), tagged('pop', 15), tagged('pop rock', 13), tagged('hip hop', 1)] } },
            };
        }],
    ]);
    const c = createListenBrainzClient(opts(f.getJson));
    const r = await c.call('tag.gettoptracks', { tag: 'hip-hop', page: 1, limit: 50 });
    assert.deepEqual(bands, ['0-30'], 'one ask, the most played band (0 is the most played)');
    assert.deepEqual(r.items.map(t => [t.name, t.listeners]), [['Song B', 900], ['Song A', 50]]);
    const al = await c.call('tag.gettopalbums', { tag: 'hip-hop' });
    assert.deepEqual(al.items.map(a => a.name), ['EP', 'LP']);
    const ar = await c.call('tag.gettopartists', { tag: 'hip-hop' });
    assert.deepEqual(ar.items.map(a => a.name), ['Y', 'X']);
    assert.equal(f.asked.filter(u => /lb-radio/.test(u)).length, 1, 'the pool is asked once');
    assert.ok(f.asked.filter(u => !u.includes('apple.com')).length <= 3, 'a tag ask, a listens ask, a names ask');
});

test('Apple Music: the world from many countries’ charts by their ranks, a genre by its own iTunes chart and the songs’ own genre, no all-time songs in it', async () => {
    const song = (name, artist, genre) => ({ name, artistName: artist, url: `https://music.apple.com/x/${name}`, artworkUrl100: 'https://is1-ssl.mzstatic.com/a/100x100bb.jpg', genres: [{ name: genre }, { name: 'Music' }] });
    const charts = {
        us: [song('Hell At Night', 'BigXthaPlug', 'Hip-Hop/Rap'), song('Golden', 'HUNTR/X', 'Pop'), song('luther', 'Kendrick Lamar', 'Hip-Hop/Rap')],
        ua: [song('Golden', 'HUNTR/X', 'Pop'), song('Не виновен', 'Icegergert', 'Hip-Hop/Rap')],
    };
    const f = fake([
        [/marketingtools\.apple\.com\/api\/v2\/(\w+)\/music\/most-played\/100\/songs\.json/, (q, m) => (charts[m[1]] ? { feed: { results: charts[m[1]] } } : null)],
        // The iTunes Store's rap chart (genre 18) of the US only.
        [/itunes\.apple\.com\/(\w+)\/rss\/topsongs\/limit=100\/genre=18\/json/, (q, m) => (m[1] === 'us' ? { feed: { entry: [
            { 'im:name': { label: 'Bigger Rap' }, 'im:artist': { label: 'Newcomer' }, id: { label: 'https://music.apple.com/us/x' },
              'im:image': [{ label: 'https://is1-ssl.mzstatic.com/a/170x170bb.png' }], category: { attributes: { label: 'Hip-Hop/Rap' } } },
        ] } } : { feed: {} })],
        [/lb-radio\/tags/, [{ recording_mbid: 'old' }]],
        [/popularity\/recording/, [{ recording_mbid: 'old', total_listen_count: 99 }]],
        [/metadata\/recording/, { old: { recording: { name: 'Lose Yourself' }, artist: { name: 'Eminem' }, release: { name: '8 Mile' }, tag: { artist: [{ tag: 'hip hop', count: 30 }] } } }],
    ]);
    const c = createListenBrainzClient(opts(f.getJson));
    const w = await c.call('chart.gettoptracks', { page: 1, limit: 50 });
    assert.deepEqual(w.items.map(t => t.name), ['Golden', 'Hell At Night', 'Не виновен', 'luther']);
    assert.equal(w.items[0].via, 'apple');
    assert.equal(w.items[0].url, 'https://music.apple.com/x/Golden');
    assert.match(w.items[0].image, /300x300bb\.jpg$/);
    const ua = await c.call('geo.gettoptracks', { country: 'Ukraine', page: 1, limit: 50 });
    assert.deepEqual(ua.items.map(t => t.name), ['Golden', 'Не виновен']);
    const rap = await c.call('tag.gettoptracks', { tag: 'rap', page: 1, limit: 50 });
    assert.deepEqual(rap.items.map(t => t.name), ['Bigger Rap', 'Hell At Night', 'Не виновен', 'luther'], 'the genre’s chart and the most played of it, no all-time song');
    assert.equal(f.asked.filter(u => u.includes('marketingtools.apple.com')).length, APPLE_COUNTRIES.length, 'each country’s top asked once');
    assert.equal(f.asked.filter(u => u.includes('itunes.apple.com')).length, APPLE_COUNTRIES.length, 'each country’s rap chart asked once');
    assert.ok(!f.asked.some(u => /lb-radio/.test(u)), 'no all-time top asked');
    // Kept across starts: a new client on the same stores asks nothing for the same genre (Anton 12.12).
    const lists = c.__lists;
    const again = createListenBrainzClient({ ...opts(f.getJson), lists });
    const before = f.asked.length;
    const rap2 = await again.call('tag.gettoptracks', { tag: 'rap', page: 1, limit: 50 });
    assert.deepEqual(rap2.items.map(t => t.name), rap.items.map(t => t.name));
    assert.equal(f.asked.length, before, 'served from the kept list');
    // Past half a day: the old top at once, the new one fetched behind it (Anton 13.12).
    let T = Date.now();
    const aged = createDiskCache({ storage: memStorage(), key: 'aged', now: () => T });
    await createListenBrainzClient({ ...opts(f.getJson), lists: aged }).call('tag.gettoptracks', { tag: 'rap', page: 1, limit: 50 });
    T += 13 * 3600e3;
    const later = createListenBrainzClient({ ...opts(f.getJson), lists: aged });
    const n0 = f.asked.length;
    const old = await later.call('tag.gettoptracks', { tag: 'rap', page: 1, limit: 50 });
    assert.deepEqual(old.items.map(t => t.name), rap.items.map(t => t.name), 'the old top shown at once');
    assert.equal(later.refreshingTag('rap'), true, 'and fetched again behind it');
    for (let i = 0; i < 200 && later.refreshingTag('rap'); i++) await new Promise(r => setImmediate(r));
    assert.equal(later.refreshingTag('rap'), false);
    assert.ok(f.asked.length > n0, 'the charts asked again');
});

test('a genre’s words: rap rock is not rap, a typed tag is its own word', () => {
    const W = genreWords('rap');
    assert.equal(ofGenre({ tag: { artist: [{ tag: 'rap rock', count: 9 }, { tag: 'nu metal', count: 8 }] } }, W), false);
    assert.equal(ofGenre({ tag: { artist: [{ tag: 'gangsta rap', count: 3 }] } }, W), true);
    assert.equal(ofGenre({ tag: { recording: [{ tag: 'trap', count: 3 }] } }, W), false, 'a word, not a part of one');
    // "Toxic": no recording tags; "In the Zone" pop 8 … hip hop 2 is not rap.
    const toxic = {
        tag: {
            release_group: [{ tag: 'pop', count: 8 }, { tag: 'general teen pop', count: 3 }, { tag: 'synth-pop', count: 2 }, { tag: 'dance-pop', count: 2 }, { tag: 'hip hop', count: 2 }],
            artist: [{ tag: 'pop', count: 26 }, { tag: 'teen pop', count: 9 }],
        },
    };
    assert.equal(ofGenre(toxic, W), false);
    // The nearest level speaks: a pop recording of a hip hop artist is not rap.
    assert.equal(ofGenre({ tag: { release_group: [{ tag: 'pop', count: 5 }], artist: [{ tag: 'hip hop', count: 8 }] } }, W), false);
    // A level of one-off tags is passed over.
    assert.equal(ofGenre({ tag: { recording: [{ tag: 'banger', count: 1 }], artist: [{ tag: 'hip hop', count: 8 }, { tag: 'pop rap', count: 6 }] } }, W), true);
    assert.deepEqual(genreWords('Trip Hop').words, ['trip hop']);
    assert.ok(GENRE_CHIPS.includes('rap') && !GENRE_CHIPS.includes('hip-hop'), 'one chip: Apple has one Hip-Hop/Rap');
    assert.equal(lbTagOf('rap'), 'rap');
});

test('ListenBrainz: similar artists with a match, the artist itself left out', async () => {
    const f = fake([ARTIST_SEARCH, [/similar-artists\/json/, [
        { artist_mbid: 'n', name: 'Nile Rodgers', score: 10000 }, { artist_mbid: DP, name: 'Daft Punk', score: 9000 }, { artist_mbid: 'g', name: 'Gorillaz', score: 5000 },
    ]]]);
    const c = createListenBrainzClient(opts(f.getJson));
    const r = await c.call('artist.getsimilar', { artist: 'Daft Punk' });
    assert.deepEqual(r.items.map(a => [a.name, a.match]), [['Nile Rodgers', 1], ['Gorillaz', 0.5]]);
});

test('ListenBrainz: tracks like one from LB Radio, others first, the track itself left out', async () => {
    const f = fake([ARTIST_SEARCH,
        [/lb-radio\/artist\/056e/, { [DP]: [{ recording_mbid: 'own' }], o: [{ recording_mbid: 'o1' }, { recording_mbid: 'o2' }] }],
        [/metadata\/recording/, { own: { recording: { name: 'Get Lucky' }, artist: { name: 'Daft Punk' } }, o1: { recording: { name: 'Le Freak' }, artist: { name: 'Chic' } }, o2: { recording: { name: 'Good Times' }, artist: { name: 'Chic' } } }],
    ]);
    const c = createListenBrainzClient(opts(f.getJson));
    const r = await c.call('track.getsimilar', { artist: 'Daft Punk', track: 'Get Lucky' });
    assert.deepEqual(r.items.map(t => t.name), ['Le Freak', 'Good Times']);
});

test('MusicBrainz: no charts and no similar, in words; search and albums work', async () => {
    const f = fake([
        [/ws\/2\/recording\?query=get\+lucky/, { count: 120, recordings: [{ id: 'r', title: 'Get Lucky', 'artist-credit': [{ name: 'Daft Punk' }] }, { id: 'r2', title: 'Get Lucky', 'artist-credit': [{ name: 'Daft Punk' }] }] }],
        ARTIST_SEARCH,
        [/ws\/2\/release-group\?artist=056e/, { 'release-groups': [
            { id: 'h', title: 'Homework', 'first-release-date': '1997-01-20' },
            { id: 'ram', title: 'Random Access Memories', 'first-release-date': '2013-05-17' },
            { id: 'live', title: 'Alive 2007', 'first-release-date': '2007', 'secondary-types': ['Live'] },
        ] }],
    ]);
    const c = createMusicBrainzClient(mbOpts(f.getJson));
    await assert.rejects(c.call('chart.gettoptracks', {}), e => e.unsupported && /no charts/.test(e.message));
    await assert.rejects(c.call('artist.getsimilar', { artist: 'Daft Punk' }), e => e.unsupported);
    const s = await c.call('track.search', { track: 'get lucky', page: 1, limit: 50 });
    assert.equal(s.items.length, 1);
    // A hundred a page, so the order is made of more.
    assert.equal(s.pages, 2);
    const al = await c.call('artist.gettopalbums', { artist: 'Daft Punk' });
    assert.deepEqual(al.items.map(a => a.name), ['Random Access Memories', 'Homework']);
    assert.deepEqual(CAPS.musicbrainz, { world: false, country: false, genre: false, genreAlbums: false, similar: false });
});

test('MusicBrainz: an album’s track list with numbers, from its worldwide release', async () => {
    const f = fake([
        [/ws\/2\/release-group\?query=releasegroup/, { 'release-groups': [{ id: 'ram', title: 'Random Access Memories', 'artist-credit': [{ name: 'Daft Punk' }] }] }],
        [/ws\/2\/release\?release-group=ram/, { releases: [
            { id: 'jp', country: 'JP', media: [{ format: 'CD', tracks: [{ title: 'x' }] }] },
            { id: 'xw', country: 'XW', media: [{ format: 'Digital Media', tracks: [
                { title: 'Give Life Back to Music', length: 274000, recording: { id: 'g1' } }, { title: 'Get Lucky', recording: { id: 'g8' } },
            ] }] },
        ] }],
    ]);
    const c = createMusicBrainzClient(mbOpts(f.getJson));
    const r = await c.call('album.getinfo', { artist: 'Daft Punk', album: 'Random Access Memories' });
    assert.deepEqual(r.items.map(t => [t.trackNumber, t.name, t.artist]), [[1, 'Give Life Back to Music', 'Daft Punk'], [2, 'Get Lucky', 'Daft Punk']]);
    assert.equal(r.album.image, caaGroup('ram'));
    assert.equal(r.items[0].coverXl, caaGroup('ram', 500));
});

test('a busy answer waits and is asked again; kept on disk after', async () => {
    let n = 0;
    const holds = [];
    const get = createAsker({
        who: 'MusicBrainz', sleep: async () => {}, cache: cache('t'), pacer: { turn: async () => {}, hold: ms => holds.push(ms) },
        getJson: async () => { n++; if (n < 3) { const e = new Error('HTTP 503'); e.status = 503; throw e; } return { ok: 1 }; },
    });
    assert.deepEqual(await get('u'), { ok: 1 });
    assert.deepEqual(await get('u'), { ok: 1 });
    assert.equal(n, 3);
    assert.deepEqual(holds, [1500, 3000]);
});

test('a POST is kept by its body; a big answer is kept cut down', async () => {
    let n = 0;
    const get = createAsker({ who: 'ListenBrainz', sleep: async () => {}, cache: cache('p'), pacer: noPace(), getJson: async (u, body) => { n++; return body ? body.ids.map(i => i * 2) : Array(500).fill({ a: 1, b: 2 }); } });
    assert.deepEqual(await get('u', { body: { ids: [1, 2] } }), [2, 4]);
    assert.deepEqual(await get('u', { body: { ids: [3] } }), [6]);
    assert.deepEqual(await get('u', { body: { ids: [1, 2] } }), [2, 4]);
    assert.equal((await get('v', { shrink: j => j.slice(0, 3) })).length, 3);
    assert.equal((await get('v')).length, 3);
    assert.equal(n, 3);
});

test('busy for good: said so; offline: said so', async () => {
    const busy = createAsker({ who: 'MusicBrainz', sleep: async () => {}, cache: cache('b'), pacer: noPace(), getJson: async () => { const e = new Error('x'); e.status = 503; throw e; } });
    await assert.rejects(busy('u'), /MusicBrainz is busy/);
    const off = createAsker({ who: 'ListenBrainz', sleep: async () => {}, cache: cache('o'), pacer: noPace(), getJson: async () => { throw new TypeError('unreachable'); } });
    await assert.rejects(off('u'), /ListenBrainz cannot be reached/);
});

test('the page: the catalogue switch in settings, the lists it lacks dimmed, its name in the head', () => {
    const src = readFileSync(new URL('../src/js/medialib/discovery.js', import.meta.url), 'utf8');
    assert.match(src, /CATALOG_STORE = 'auraDiscoverCatalog'/);
    for (const id of ['listenbrainz', 'musicbrainz']) assert.match(src, new RegExp(`${id}: \\{`));
    assert.match(src, /catalogCard\(\), \.\.\.\[tokenCard\(\)\]\.filter\(Boolean\), sourcesCard\(\)/);
    // The ListenBrainz token: only where there is an app to keep it; set, checked, forgotten there.
    assert.match(src, /function tokenCard\(\) \{\s+const invoke = window\.__TAURI__\?\.core\?\.invoke;\s+if \(!invoke\) return null;/);
    for (const c of ['brainz_token_get', 'brainz_token_set', 'brainz_token_check']) assert.ok(src.includes(`'${c}'`), c);
    assert.match(src, /!caps\(\)\[s\]/);
    assert.match(src, /caps\(\)\.similar && \{ text: TEXTS\.m\.similar/);
    assert.match(src, /TEXTS\.credit\(apple \? `Apple Music · \$\{cat\.via\}` : cat\.via\)/);
});

test('a song shows once: two recordings of it, a remaster, a feat., a next page', async () => {
    const { mergeTracks, songKey, uniqueTracks } = await import('../src/js/medialib/discovery-brainz.js');
    assert.equal(songKey({ artist: 'Queen', name: 'Bohemian Rhapsody - Remastered 2011' }), songKey({ artist: 'queen', name: 'Bohemian Rhapsody' }));
    assert.equal(songKey({ artist: 'Daft Punk feat. Pharrell Williams', name: 'Get Lucky (feat. Pharrell Williams)' }), songKey({ artist: 'Daft Punk', name: 'Get Lucky' }));
    assert.notEqual(songKey({ artist: 'A', name: 'Song' }), songKey({ artist: 'A', name: 'Song (Live)' }));
    const have = [{ name: 'Get Lucky', artist: 'Daft Punk', mbid: 'm1', listeners: 10 }];
    const add = mergeTracks(have, [
        { name: 'Get Lucky', artist: 'Daft Punk', mbid: 'm2', listeners: 5 },
        { name: 'Other', artist: 'X', mbid: 'm1', listeners: 1 },
        { name: 'Lose Yourself to Dance', artist: 'Daft Punk', mbid: 'm3', listeners: 3 },
        { name: 'Lose Yourself To Dance', artist: 'Daft Punk', mbid: 'm4', listeners: 2 },
    ]);
    assert.deepEqual(add.map(t => t.mbid), ['m3']);
    assert.equal(have[0].listeners, 16);
    assert.equal(add[0].listeners, 5);
    assert.equal(uniqueTracks([{ name: 'A', artist: 'B', mbid: 'x' }, { name: 'A (2015 Remaster)', artist: 'B', mbid: 'y' }]).length, 1);
});

test('ListenBrainz refusing an anonymous ask (401): the artist\'s tracks come from MusicBrainz, the rest says why', async () => {
    const { createListenBrainzClient } = await import('../src/js/medialib/discovery-brainz.js');
    const store = new Map();
    globalThis.localStorage ??= { getItem: k => store.get(k) ?? null, setItem: (k, v) => store.set(k, String(v)), removeItem: k => store.delete(k) };
    const getJson = async url => {
        if (url.includes('api.listenbrainz.org')) { const e = new Error('HTTP 401'); e.status = 401; throw e; }
        if (url.includes('/ws/2/artist')) return { artists: [{ id: 'a1', name: 'Урал Гайсин' }] };
        if (url.includes('/ws/2/recording')) return { count: 1, recordings: [{ id: 'r1', title: 'Песня', 'artist-credit': [{ name: 'Урал Гайсин' }] }] };
        return {};
    };
    const c = createListenBrainzClient({ getJson, sleep: async () => {} });
    const r = await c.call('artist.gettoptracks', { artist: 'урал гайсин' });
    assert.deepEqual(r.items.map(t => t.name), ['Песня']);
    await assert.rejects(c.call('track.getsimilar', { artist: 'урал гайсин', track: 'x' }), /signed-in user \(HTTP 401\)/);
});

test('the search asks each word of the title or of the artist, and puts the song by that artist first', async () => {
    const { searchWords, queryWords, fieldedQuery, searchRank, rankFound } = await import('../src/js/medialib/discovery-brainz.js');
    assert.deepEqual(queryWords("Michael Jackson – Don't Stop"), ['michael', 'jackson', "don't", 'stop']);
    assert.equal(fieldedQuery(['dirty', 'diana'], 'recording', ' AND video:false'),
        '(recording:dirty^2 OR artist:dirty) AND (recording:diana^2 OR artist:diana) AND video:false');
    const w = searchWords('michael jackson dirty diana');
    assert.equal(searchRank(w, 'Dirty Diana', 'Michael Jackson'), 3);
    assert.equal(searchRank(w, 'Dirty Diana (2012 Remaster)', 'Michael Jackson'), 3);
    assert.equal(searchRank(w, 'Dirty Diana (Michael Jackson Cover)', 'Red Handed Denial'), 0);
    assert.equal(searchRank(w, 'Michael Jackson', 'Rodney Rude'), 0);
    assert.equal(searchRank(searchWords('bohemian rhapsody'), 'Bohemian Rhapsody', 'Queen'), 2);
    const rows = [['Michael Jackson', 'Rodney Rude', 1], ['Dirty Diana (Michael Jackson Cover)', 'Red Handed Denial', 1], ['Dirty Diana', 'Michael Jackson', 2], ['Dirty Diana', 'Michael Jackson', 101]];
    assert.deepEqual(rankFound(w, rows, r => r[0], r => r[1], r => r[2]).map(r => r[2]), [101, 2, 1, 1]);

    // MusicBrainz's catalogue: the fielded query, the plain one when it finds nothing.
    const f = fake([
        [/ws\/2\/recording\?query=%28recording/, p => (/dirty/.test(p.get('query')) ? { count: 2, recordings: [
            { id: 'c', title: 'Dirty Diana (Michael Jackson Cover)', 'artist-credit': [{ name: 'Red Handed Denial' }], releases: [{ title: 'Dirty Diana' }] },
            { id: 'o', title: 'Dirty Diana', 'artist-credit': [{ name: 'Michael Jackson' }], releases: [{ title: 'Bad' }, { title: 'Best' }] },
        ] } : { count: 0, recordings: [] })],
        [/ws\/2\/recording\?query=zzz/, { count: 1, recordings: [{ id: 'z', title: 'Zzz', 'artist-credit': [{ name: 'Y' }] }] }],
    ]);
    const mb = createMusicBrainzClient(mbOpts(f.getJson));
    const s = await mb.call('track.search', { track: 'Michael Jackson dirty diana', page: 1, limit: 50 });
    assert.deepEqual(s.items.map(t => `${t.artist}: ${t.name}`), ['Michael Jackson: Dirty Diana', 'Red Handed Denial: Dirty Diana (Michael Jackson Cover)']);
    assert.match(decodeURIComponent(f.asked[0]).replace(/\+/g, ' '), /\(recording:michael\^2 OR artist:michael\)/);
    assert.equal((await mb.call('track.search', { track: 'zzz', page: 1, limit: 50 })).items[0].name, 'Zzz');
});

test('ListenBrainz searches tracks in its labs and in MusicBrainz together, the most listened first, other takes out', async () => {
    const f = fake([
        [/labs\.api\.listenbrainz\.org\/recording-search\/json\?query=bohemian/, [
            { recording_name: 'Bohemian Rhapsody', recording_mbid: 'cover', release_name: 'Classic Rock', release_mbid: 'r2', artist_credit_name: 'London Symphony Orchestra' },
            { recording_name: 'Bohemian Rhapsody', recording_mbid: 'queen', release_name: 'A Night at the Opera', release_mbid: 'r1', artist_credit_name: 'Queen' },
        ]],
        [/\/1\/popularity\/recording/, [{ recording_mbid: 'queen', total_listen_count: 2302841 }, { recording_mbid: 'cover', total_listen_count: 12 }, { recording_mbid: 'panic', total_listen_count: 5000 }, { recording_mbid: 'qlive', total_listen_count: 90000 }]],
        [/recording-search\/json\?query=nothing/, []],
        [/ws\/2\/recording\?query=/, q => (/bohemian/.test(q.get('query')) ? { count: 3, recordings: [
            { id: 'queen', title: 'Bohemian Rhapsody', 'artist-credit': [{ name: 'Queen' }] },
            { id: 'qlive', title: 'Bohemian Rhapsody (Live Aid)', 'artist-credit': [{ name: 'Queen' }] },
            { id: 'panic', title: 'Bohemian Rhapsody', 'artist-credit': [{ name: 'Panic! at the Disco' }], releases: [{ title: 'Suicide Squad', status: 'Official', 'release-group': { id: 'ss', 'primary-type': 'Album', 'secondary-types': ['Soundtrack'] } }] },
        ] } : /nothing/.test(q.get('query')) ? { count: 1, recordings: [{ id: 'n', title: 'Nothing', 'artist-credit': [{ name: 'A' }] }] } : { count: 0, recordings: [] })],
    ]);
    const c = createListenBrainzClient(opts(f.getJson));
    const s = await c.call('track.search', { track: 'bohemian rhapsody', page: 1, limit: 50 });
    assert.deepEqual(s.items.map(t => t.artist), ['Queen', 'Panic! at the Disco', 'London Symphony Orchestra']);
    assert.equal(s.items[0].listeners, 2302841);
    assert.equal(s.items[0].album, 'A Night at the Opera', 'the labs row (its canonical release) is kept');
    assert.match(s.items[0].image, /coverartarchive\.org\/release\/r1\/front-250$/);
    const live = await c.call('track.search', { track: 'bohemian rhapsody live', page: 1, limit: 50 });
    assert.ok(live.items.some(t => t.mbid === 'qlive'), 'asked for: the live take stays');
    assert.equal((await c.call('track.search', { track: 'nothing', page: 1, limit: 50 })).items[0].name, 'Nothing');
});

test('the search ranking: the canonical release, other takes, artists by exact name and listens', async () => {
    const { canonicalRelease, isVariant, asksVariant, mergeFound, rankArtists, topSongs, rankAlbums } = await import('../src/js/medialib/discovery-brainz.js');
    const rel = (title, status, type, sec, date) => ({ title, status, date, 'release-group': { 'primary-type': type, 'secondary-types': sec } });
    assert.equal(canonicalRelease([
        rel('Greatest Hits', 'Official', 'Album', ['Compilation'], '1981'), rel('Live Killers', 'Official', 'Album', ['Live'], '1979'),
        rel('Single', 'Official', 'Single', [], '1975-10'), rel('Bootleg', 'Bootleg', 'Album', [], '1970'),
        rel('A Night at the Opera (2011)', 'Official', 'Album', [], '2011'), rel('A Night at the Opera', 'Official', 'Album', [], '1975-11-21'),
    ]).title, 'A Night at the Opera');
    assert.ok(isVariant({ name: 'Hello (Live at Wembley)' }) && isVariant({ name: 'Hello - Instrumental' }) && isVariant({ name: 'Hello', dis: 'karaoke version' }));
    assert.ok(isVariant({ name: 'Hello', kinds: ['Live'] }) && isVariant({ name: 'Hello (Club Remix)' }));
    assert.ok(!isVariant({ name: 'Live and Let Die' }) && !isVariant({ name: 'Hello (2012 Remaster)' }), 'a word of the title itself is no take');
    assert.ok(asksVariant(['hello', 'live']) && !asksVariant(['hello']));
    const m = mergeFound(['hello'], [{ mbid: 'a', name: 'Hello', artist: 'Adele', album: '25' }], [
        { mbid: 'a', name: 'Hello', artist: 'Adele', album: 'Hello (single)' }, { mbid: 'k', name: 'Hello (Karaoke)', artist: 'Adele' },
        { mbid: 'b', name: 'Hello', artist: 'Lionel Richie' }, { mbid: 'c', name: 'Hello', artist: 'Adele', album: 'x' },
    ], new Map([['a', 10], ['b', 20], ['c', 99], ['k', 1000]]));
    assert.deepEqual(m.map(t => t.mbid), ['c', 'b'], 'one row a song, its most listened recording; the karaoke out');
    assert.deepEqual(rankArtists('Queen', [{ name: 'Queen Latifah', listeners: 900 }, { name: 'Queen', listeners: 5 }, { name: 'Queen', listeners: 70 }]).map(a => a.listeners), [70, 5, 900]);
    assert.deepEqual(topSongs([{ name: 'A', artist: 'X', listeners: 5 }, { name: 'B', artist: 'X', listeners: 7 }, { name: 'a', artist: 'X', listeners: 4 }, { name: 'C', artist: 'X', listeners: 0 }])
        .map(t => [t.name, t.listeners]), [['A', 9], ['B', 7]]);
    assert.deepEqual(rankAlbums([{ id: 'x', title: 'Gold', 'secondary-types': ['Compilation'] }, { id: 'y', title: 'Arrival' }], new Map([['x', 9], ['y', 1]]), 'ABBA')
        .map(g => [g.name, g.artist]), [['Arrival', 'ABBA'], ['Gold', 'ABBA']]);
});

test('through the app: brainz_fetch with the time the answer is kept; fetch() where the app has no such command', async () => {
    const { viaApp } = await import('../src/js/medialib/discovery-brainz.js');
    const calls = [];
    const g = viaApp(() => async (cmd, a) => { calls.push([cmd, a]); return a.ask.url.endsWith('/busy') ? { status: 503, body: '' } : a.ask.url.endsWith('/off') ? { status: 0, body: 'dns' } : { status: 200, body: '{"ok":1}' }; });
    assert.equal(g.viaApp, true);
    assert.deepEqual(await g('https://musicbrainz.org/ws/2/x', undefined, { ttl: 86400 }), { ok: 1 });
    await g('https://api.listenbrainz.org/1/p', { ids: [1] });
    assert.deepEqual(calls.map(([c, a]) => [c, a.ask.method, a.ask.body, a.ask.ttl]), [['brainz_fetch', 'GET', null, 86400], ['brainz_fetch', 'POST', '{"ids":[1]}', 0]]);
    await assert.rejects(g('https://musicbrainz.org/busy'), e => e.status === 503);
    await assert.rejects(g('https://musicbrainz.org/off'), e => e instanceof TypeError);
    assert.equal(g.paced(), true, 'the app paces');

    // An app without the command (an older one under a newer interface): fetch(), paced by the page again.
    const asked = [];
    const realFetch = globalThis.fetch;
    globalThis.fetch = async url => { asked.push(url); return { ok: true, status: 200, headers: { get: () => null }, json: async () => ({ via: 'fetch' }) }; };
    try {
        const old = viaApp(() => async () => { throw 'Command brainz_fetch not found'; });
        assert.deepEqual(await old('https://musicbrainz.org/ws/2/y'), { via: 'fetch' });
        assert.deepEqual(asked, ['https://musicbrainz.org/ws/2/y']);
        assert.equal(old.paced(), false);
        let turns = 0;
        const get = createAsker({ who: 'MusicBrainz', getJson: old, cache: cache('fb'), pacer: { turn: async () => { turns++; }, hold() {} }, sleep: async () => {} });
        await get('https://musicbrainz.org/ws/2/z');
        assert.equal(turns, 1);
    } finally { globalThis.fetch = realFetch; }
});

test("the world's chart: at most three tracks of one artist, the order kept (a new album's fans fill it otherwise)", async () => {
    const { spread, PER_ARTIST } = await import('../src/js/medialib/discovery-brainz.js');
    assert.equal(PER_ARTIST, 3);
    const rows = ['BTS', 'BTS', 'Rosé', 'BTS', 'bts', 'Jung Kook, BTS', 'BTS feat. Halsey', 'Taylor Swift'].map((artist, i) => ({ artist, name: `t${i}` }));
    assert.deepEqual(spread(rows).map(t => t.name), ['t0', 't1', 't2', 't3', 't5', 't7']);
});

test("one song once in a chart: the credit's first name and the title without (with …) / feat. make its key", async () => {
    const { songKey, uniqueTracks, leadArtist } = await import('../src/js/medialib/discovery-brainz.js');
    const same = (a, b) => assert.equal(songKey(a), songKey(b), `${a.artist} / ${a.name} = ${b.artist} / ${b.name}`);
    same({ artist: 'CODE KUNST, Jung Kook', name: 'Love is Blind (Feat. Jung Kook of BTS)' }, { artist: 'CODE KUNST', name: 'Love Is Blind (Feat. Jung Kook of BTS)' });
    same({ artist: 'RM, youjeen', name: 'Wild Flower (with youjeen)' }, { artist: 'RM', name: 'Wild Flower (with youjeen)' });
    same({ artist: 'j-hope feat. GloRilla', name: "Killin' It Girl" }, { artist: 'j-hope, GloRilla', name: "Killin' It Girl (feat. GloRilla)" });
    same({ artist: 'V with Park Hyo Shin', name: 'Winter Ahead' }, { artist: 'V, Park Hyo Shin', name: 'Winter Ahead (with PARK HYO SHIN)' });
    assert.notEqual(songKey({ artist: 'BTS', name: 'SWIM' }), songKey({ artist: 'BTS', name: 'NORMAL' }));
    assert.equal(leadArtist('Jay-Z'), 'Jay-Z');
    assert.equal(leadArtist('Billie Eilish x Khalid'), 'Billie Eilish');
    assert.equal(uniqueTracks([{ artist: 'A, B', name: 'S' }, { artist: 'A', name: 'S' }]).length, 1);
});

test('a web page instead of JSON (the ListenBrainz "Verifying your browser" wall) is a busy answer, and one the app kept is asked again', async () => {
    // A fresh copy of the module: another test left it asking fetch() for good.
    const { jsonOf, viaApp } = await import('../src/js/medialib/discovery-brainz.js?fresh-page-test');
    assert.deepEqual(jsonOf(' {"a":1}'), { a: 1 });
    assert.throws(() => jsonOf('<!DOCTYPE html><title>Verifying your browser</title>'), e => e.status === 503 && e.page === true);
    const asks = [];
    const run = async (cmd, a) => {
        asks.push(a.ask.ttl);
        return asks.length === 1 ? { status: 200, body: '<!DOCTYPE html>', fromCache: true } : { status: 200, body: '{"ok":true}', fromCache: false };
    };
    const get = viaApp(() => run);
    assert.deepEqual(await get('https://api.listenbrainz.org/1/x', undefined, { ttl: 86400 }), { ok: true });
    assert.deepEqual(asks, [86400, 0]);
});
/// Apple Music's charts page as its server sends it: the songs in its data.
const amItem = (title, artists, album, ms = 187907) => ({
    title, subtitleLinks: artists.map(a => ({ title: a })), tertiaryLinks: [{ title: album }], duration: ms,
    artwork: { dictionary: { url: 'https://is1-ssl.mzstatic.com/image/thumb/a/b.jpg/{w}x{h}bb.{f}' } },
    contentDescriptor: { kind: 'song', url: `https://music.apple.com/us/album/${encodeURIComponent(title)}/1?i=2` },
});
const amPage = items => `<!DOCTYPE html><html><head><title>Top 200</title></head><body><script type="application/json" id="serialized-server-data">${
    JSON.stringify({ data: [{ intent: { genreId: '18' }, data: { sections: [{ id: 'most-played', itemKind: 'trackLockup', items }] } }] })}</script></body></html>`;

test('Apple Music’s chart page: its songs in its order, the artists as it names them', () => {
    const t = appleMusicChart(amPage([
        amItem('VOGUE (feat. Tame Impala & FKA twigs)', ['Don Toliver'], 'NITROUS'),
        amItem('Raindance', ['Dave', 'Tems'], 'Raindance - Single', 220000),
        amItem('', ['Nobody'], 'x'),
    ]));
    assert.deepEqual(t.map(x => [x.name, x.artist, x.album, x.duration]), [
        ['VOGUE (feat. Tame Impala & FKA twigs)', 'Don Toliver', 'NITROUS', 188],
        ['Raindance', 'Dave & Tems', 'Raindance', 220],
    ]);
    assert.equal(t[0].image, 'https://is1-ssl.mzstatic.com/image/thumb/a/b.jpg/300x300bb.jpg');
    assert.equal(t[0].coverXl, 'https://is1-ssl.mzstatic.com/image/thumb/a/b.jpg/1200x1200bb.jpg');
    assert.equal(t[0].via, 'apple');
    assert.equal(appleMusicChart('<html>nothing</html>'), null);
    assert.equal(appleMusicChartUrl('us', 18), 'https://music.apple.com/us/new/top-charts/songs/?genreId=18');
});

test('a genre’s top is Apple Music’s own chart of it, as it shows it (Anton 21.12: not the iTunes Store’s sales)', async () => {
    const pages = {
        us: [amItem('VOGUE', ['Don Toliver'], 'NITROUS'), amItem('In A Minute', ['Lil Baby'], 'x'), amItem('Freestyle', ['Lil Baby'], 'y'),
            amItem('Frozen', ['Lil Baby'], 'z'), amItem('Sum 2 Prove', ['Lil Baby'], 'w')],
        gb: [amItem('Raindance', ['Dave', 'Tems'], 'x'), amItem('VOGUE', ['Don Toliver'], 'NITROUS')],
    };
    const f = fake([
        [/music\.apple\.com\/(\w+)\/new\/top-charts\/songs\/\?genreId=18$/, (q, m) => (pages[m[1]] ? amPage(pages[m[1]]) : '<html></html>')],
        [/itunes\.apple\.com/, () => { throw new Error('the iTunes Store is not asked'); }],
        [/marketingtools\.apple\.com/, () => { throw new Error('the most played is not asked'); }],
    ]);
    const c = createListenBrainzClient(opts(f.getJson));
    const us = await c.call('geo.gettoptracks', { country: 'United States', page: 1, limit: 50 }).catch(() => null);
    const rap = await c.call('tag.gettoptracks', { tag: 'rap', country: 'United States', page: 1, limit: 50 });
    assert.deepEqual(rap.items.map(t => t.name), ['VOGUE', 'In A Minute', 'Freestyle', 'Frozen', 'Sum 2 Prove'], 'Apple Music’s order, one artist’s many songs kept');
    assert.ok(f.asked.some(u => u === 'https://music.apple.com/us/new/top-charts/songs/?genreId=18'));
    const all = await c.call('tag.gettoptracks', { tag: 'hip-hop', page: 1, limit: 50 });
    assert.deepEqual(all.items.map(t => t.name), rap.items.map(t => t.name), 'all countries: the US chart (Anton 21.12: the UK’s old hits stay out)');
    assert.ok(!all.items.some(t => t.name === 'Raindance'));
    assert.ok(!f.asked.some(u => u.includes('music.apple.com/gb/')), 'no other country asked');
    assert.ok(!f.asked.some(u => /itunes\.apple\.com/.test(u)), 'no iTunes Store chart');
    void us;
});


test('the world’s chart is Apple Music’s “Top 100: Global”, its artists by their best song; a genre’s albums Apple Music’s chart of them', async () => {
    const albumPage = rows => `<script type="application/json" id="serialized-server-data">${JSON.stringify({ data: [{ data: { sections: [
        { itemKind: 'squareLockup', items: rows.map(([name, artist]) => ({ titleLinks: [{ title: name }], subtitleLinks: [{ title: artist }],
            contentDescriptor: { url: `https://music.apple.com/us/album/${name}/1` }, artwork: { dictionary: { url: 'https://x/{w}x{h}bb.{f}' } } })) }] } }] })}</script>`;
    const playlist = `<script type="application/json" id="serialized-server-data">${JSON.stringify({ data: [{ data: { sections: [
        { itemKind: 'containerDetailHeaderLockup', items: [{ title: 'Top 100: Global' }] },
        { itemKind: 'trackLockup', items: [amItem('All I Want for Christmas Is You', ['Mariah Carey'], 'Merry Christmas'),
            amItem('Golden', ['HUNTR/X', 'EJAE'], 'KPop Demon Hunters'), amItem('Fantasy', ['Mariah Carey'], 'Daydream')] }] } }] })}</script>`;
    const f = fake([
        [/music\.apple\.com\/us\/playlist\/top-100-global\//, playlist],
        [/music\.apple\.com\/us\/new\/top-charts\/albums\/\?genreId=18$/, albumPage([['NITROUS', 'Don Toliver'], ['FRESH (Deluxe)', 'Lil Baby']])],
        [/music\.apple\.com\/gb\/new\/top-charts\/albums\/\?genreId=18$/, albumPage([['FRESH (Deluxe)', 'Lil Baby']])],
        [/stats\/sitewide/, () => { throw new Error('ListenBrainz is not asked'); }],
    ]);
    const c = createListenBrainzClient(opts(f.getJson));
    const w = await c.call('chart.gettoptracks', { page: 1, limit: 50 });
    assert.deepEqual(w.items.map(t => t.name), ['All I Want for Christmas Is You', 'Golden', 'Fantasy'], 'its order, an artist’s songs all kept');
    const wa = await c.call('chart.gettopartists', { page: 1, limit: 50 });
    assert.deepEqual(wa.items.map(a => a.name), ['Mariah Carey', 'HUNTR/X']);
    const al = await c.call('tag.gettopalbums', { tag: 'rap', country: 'United States' });
    assert.deepEqual(al.items.map(a => [a.name, a.artist]), [['NITROUS', 'Don Toliver'], ['FRESH (Deluxe)', 'Lil Baby']]);
    const all = await c.call('tag.gettopalbums', { tag: 'rap' });
    assert.deepEqual(all.items.map(a => a.name), ['NITROUS', 'FRESH (Deluxe)'], 'all countries: the US chart');
});
