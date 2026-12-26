// The Organizer's rules (rules/20-organizer.js): names, junk, the release
// choice and the sort plan, run as the app's engine runs them.
//
// Run with:  node --test desktop-app/tests/rules-organizer.test.mjs

import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import vm from 'node:vm';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const dir = path.join(here, '..', 'src', 'rules');
const ctx = vm.createContext({ rules: {} });
for (const f of ['00-common.js', '20-organizer.js']) vm.runInContext(fs.readFileSync(path.join(dir, f), 'utf8'), ctx, { filename: f });
const R = ctx.rules;
// Through JSON both ways, as the engine's calls go.
const call = (name, arg) => JSON.parse(JSON.stringify(R[name](JSON.parse(JSON.stringify(arg)))));

const fixture = (n) => JSON.parse(fs.readFileSync(path.join(here, '..', '..', 'crates', 'aura-organizer', 'tests', 'fixtures', n), 'utf8'));
const album = fixture('mb-get-lucky-album.json');
const radio = fixture('mb-get-lucky-radio.json');

test('names: what Windows takes, typographic marks become plain', () => {
    assert.equal(call('organizer_safe', 'AC/DC'), 'AC-DC');
    assert.equal(call('organizer_safe', 'What? Why: Because'), 'What Why - Because');
    assert.equal(call('organizer_safe', 'Ends with dots...'), 'Ends with dots');
    assert.equal(call('organizer_safe', 'CON'), 'CON_');
    assert.equal(call('organizer_safe', '  Группа   крови '), 'Группа крови');
    assert.equal(call('organizer_safe', ''), '_');
    assert.equal(call('organizer_safe', 'x'.repeat(300)).length, 120);
    assert.equal(call('organizer_safe', 'Don\u2019t Stop \u2010 Live'), "Don't Stop - Live");
    assert.equal(call('organizer_safe', 'A\u2014B\u00A0C \u201CD\u201D'), "A-B C 'D'");
    assert.equal(call('organizer_safe', 'Wait\u2026'), 'Wait');
});

test('names: album paths by the layout', () => {
    const l = call('organizer_layout_default', null);
    const f = { artist: 'Pink Floyd', albumArtist: 'Pink Floyd', album: 'The Dark Side of the Moon', title: 'Time', year: 1973, track: 4, disc: 1, discs: false };
    assert.equal(call('organizer_render', { template: l.album, fields: f, ext: 'FLAC' }), 'Pink Floyd/1973 - The Dark Side of the Moon/04. Time.flac');
    assert.equal(call('organizer_render', { template: l.album, fields: { ...f, year: null }, ext: 'mp3' }), 'Pink Floyd/The Dark Side of the Moon/04. Time.mp3');
    assert.equal(call('organizer_render', { template: l.album, fields: { ...f, disc: 2, discs: true }, ext: 'flac' }), 'Pink Floyd/1973 - The Dark Side of the Moon/2-04. Time.flac');
    const s = { artist: 'Daft Punk feat. Pharrell Williams', albumArtist: 'Daft Punk', album: 'Get Lucky', title: 'Get Lucky (radio edit)', year: 2013, track: 1, disc: 1, discs: false };
    assert.equal(call('organizer_render', { template: l.single, fields: s, ext: 'flac' }), 'Daft Punk/Singles/2013 - Get Lucky (radio edit).flac');
});

test('junk: site names and rates go, real titles stay', () => {
    assert.equal(call('organizer_clean', '01_coldplay_-_viva_la_vida_(zaycev.net)'), '01 coldplay - viva la vida');
    assert.equal(call('organizer_clean', 'Nothing Else Matters [320kbps]'), 'Nothing Else Matters');
    assert.equal(call('organizer_clean', 'Metallica - Nothing Else Matters - www.mp3-site.ru'), 'Metallica - Nothing Else Matters');
    assert.equal(call('organizer_clean', 'Song (muzofon.com) [VBR]'), 'Song');
    for (const t of ['Get Lucky (radio edit)', 'Time', 'Группа крови', 'Mr. Brightside', "Ain't No Sunshine (Live)", '1979', 'St. Elsewhere', 'Heroes [2017 Remaster]', 'AC/DC - T.N.T.']) {
        assert.equal(call('organizer_clean', t), t);
    }
    assert.deepEqual(call('organizer_junk_many', ['www.mp3-site.ru', 'Rock', '', '320']), [true, false, false, true]);
});

test('junk: placeholders, names, problems', () => {
    for (const t of ['Track 01', 'Дорожка 7', '03', '']) assert.equal(call('organizer_is_placeholder', t), true, t);
    for (const t of ['Time', '1979 Remastered']) assert.equal(call('organizer_is_placeholder', t), false, t);
    assert.deepEqual(call('organizer_split_name', '01 - Pink Floyd - Time'), ['Pink Floyd', 'Time']);
    assert.deepEqual(call('organizer_split_name', 'kino_-_gruppa_krovi'), ['kino', 'gruppa krovi']);
    assert.deepEqual(call('organizer_split_name', 'track03'), [null, 'track03']);
    assert.deepEqual(call('organizer_split_name', '1-05 Money'), [null, 'Money']);
    const p = call('organizer_problems', { stem: '01_coldplay_-_viva_la_vida_(zaycev.net)', title: 'Track 01', artist: '', album: '', year: '', comment: 'Downloaded from www.mp3-site.ru', hasCover: false });
    for (const x of ['junkInName', 'junkInTags', 'noTitle', 'noCover']) assert.ok(p.includes(x), x);
    assert.deepEqual(call('organizer_problems', { stem: '08. Get Lucky', title: 'Get Lucky', artist: 'Daft Punk', album: 'Random Access Memories', year: '2013', comment: '', hasCover: true }), []);
});

test('matcher: the album cut goes to the original album, the radio edit to the single', () => {
    const c = call('organizer_choose', { rec: album, fileS: 369, sound: 0.97, votes: {} });
    assert.equal(c.album, 'Random Access Memories');
    assert.equal(c.kind, 'Album');
    assert.equal(c.albumArtist, 'Daft Punk');
    assert.equal(c.artist, 'Daft Punk feat. Pharrell Williams & Nile Rodgers');
    assert.deepEqual([c.track, c.tracks, c.disc], [8, 13, 1]);
    assert.equal(c.year, 2013);
    assert.equal(c.release, 'f6758afb-ecff-410e-8979-b131cfa3c6d3');
    assert.ok(c.confidence >= 0.9);
    assert.ok(c.others.some((o) => o.kind === 'Single'));
    assert.ok(c.others.some((o) => o.kind === 'Compilation'));
    const r = call('organizer_choose', { rec: radio, fileS: 248.4, sound: 0.95, votes: {} });
    assert.equal(r.kind, 'Single');
    assert.equal(r.release, '1ddb40a4-d7d7-44f3-8f12-7617484e7983');
    assert.equal(r.title, 'Get Lucky (radio edit)');
    assert.equal(call('organizer_choose', { rec: radio, fileS: 369, sound: 0.95, votes: {} }), null);
    const v = call('organizer_choose', { rec: radio, fileS: 249.3, sound: 0.95, votes: { '2117a947-593c-4e05-8dad-2014c3d802e9': 0.9 } });
    assert.equal(v.kind, 'Compilation');
    assert.equal(v.albumArtist, 'Various Artists');
});

test('plan: sure, doubtful, unknown and copies; votes; emptied folders', () => {
    const ch = (title, track, confidence) => ({ recording: `rec-${title}`, release: 'rel', releaseGroup: 'rg', kind: 'Album', title, artist: 'Pink Floyd', album: 'The Dark Side of the Moon', albumArtist: 'Pink Floyd', year: 1973, track, tracks: 10, disc: 1, confidence, others: [] });
    const items = [
        { path: 'Downloads/track03.mp3', choice: ch('Time', 4, 0.98) },
        { path: 'Downloads/New Folder/04 Time.mp3', choice: ch('Time', 4, 0.93) },
        { path: 'Downloads/money.flac', choice: ch('Money', 6, 0.75) },
        { path: 'Downloads/noise.wav', choice: null },
        { path: 'Pink Floyd/1973 - The Dark Side of the Moon/05. The Great Gig in the Sky.flac', choice: ch('The Great Gig in the Sky', 5, 0.99) },
        { path: 'Downloads/speak.flac', choice: ch('Speak to Me', 1, 0.97) },
    ];
    const taken = ['pink floyd/1973 - the dark side of the moon/01. speak to me.flac', ...items.map((i) => i.path.toLowerCase())];
    const p = call('organizer_plan', { items, layout: { album: '', single: '', compilation: '' }, taken });
    const by = (f) => p.find((e) => e.from === f);
    assert.equal(by('Downloads/track03.mp3').to, 'Pink Floyd/1973 - The Dark Side of the Moon/04. Time.mp3');
    assert.equal(by('Downloads/track03.mp3').state, 'ready');
    assert.equal(by('Downloads/New Folder/04 Time.mp3').state, 'duplicate');
    assert.equal(by('Downloads/New Folder/04 Time.mp3').sameAs, 'Downloads/track03.mp3');
    assert.equal(by('Downloads/money.flac').state, 'check');
    assert.equal(by('Downloads/noise.wav').state, 'unknown');
    assert.equal(by('Pink Floyd/1973 - The Dark Side of the Moon/05. The Great Gig in the Sky.flac').state, 'inPlace');
    assert.equal(by('Downloads/speak.flac').state, 'duplicate');
    const v = call('organizer_votes', [['a', 'b'], ['a'], ['c']]);
    assert.ok(Math.abs(v.a - 2 / 3) < 1e-9);
    assert.deepEqual(call('organizer_votes', [['a']]), {});
    assert.deepEqual(call('organizer_emptied', p), [['Downloads', 1]]);
});

test('settle: one folder at once gives the same plan as the steps', () => {
    const files = [{ path: 'Downloads/get lucky.flac', duration: 369.4, cands: [[album, 0.96]] }];
    const p = call('organizer_settle', { files, layout: {}, taken: [] });
    assert.equal(p[0].state, 'ready');
    assert.equal(p[0].to, 'Daft Punk/2013 - Random Access Memories/08. Get Lucky.flac');
});

test('lookups: hits, search terms, tag values', () => {
    assert.deepEqual(call('organizer_sound_hits', [{ recording: 'a', score: 0.9 }, { recording: 'b', score: 0.4 }]), [{ recording: 'a', sure: 0.9 }]);
    assert.deepEqual(call('organizer_search_terms', { artist: '', title: 'Track 03', stem: 'track03' }), null);
    assert.deepEqual(call('organizer_search_terms', { artist: '', title: '', stem: '01 - Kino - Gruppa krovi (zaycev.net)' }), { artist: 'Kino', title: 'Gruppa krovi' });
    assert.equal(call('organizer_tag_sure', '833f00e1-781f-4edd-90e4-e52712618862'), 0.99);
    assert.equal(call('organizer_tag_sure', 'x'), null);
    const v = call('organizer_tag_values', { title: 'T', artist: 'A', album: 'B', albumArtist: 'A', track: 0, recording: 'r', release: 's', releaseGroup: 'g', year: null, tracks: 0, disc: 1 });
    assert.deepEqual(v.map(([k]) => k), ['title', 'artist', 'album', 'albumArtist', 'mbRecording', 'mbRelease', 'mbReleaseGroup', 'disc']);
});
