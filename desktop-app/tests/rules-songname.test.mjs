// rules/10-songname.js: lines of text to artist and title (the rules
// crates/aura-songname asks), run in a bare context as the app's engine runs them.
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import vm from 'node:vm';

const dir = new URL('../src/rules/', import.meta.url);
const ctx = vm.createContext({ rules: {} });
for (const f of ['00-common.js', '10-songname.js']) vm.runInContext(readFileSync(new URL(f, dir), 'utf8'), ctx, { filename: f });
const { rules } = ctx;
const parse = (line, artists, context) => rules.songname_parse({ lines: [line], artists, context })[0];
const plain = (v) => JSON.parse(JSON.stringify(v));

test('a line to artist, title, version, feat.', () => {
    const p = parse('01. Баста - Сансара (feat. Скриптонит) | Премьера клипа [zaycev.net].mp3');
    assert.equal(p.artist, 'Баста');
    assert.equal(p.title, 'Сансара');
    assert.deepEqual(plain(p.featuring), ['Скриптонит']);
    assert.equal(p.track, 1);
    assert.equal(p.method, 'separator');
    const q = parse('KAZKA — ПЛАКАЛА [OFFICIAL VIDEO]');
    assert.deepEqual([q.artist, q.title], ['KAZKA', 'ПЛАКАЛА']);
    const r = parse('Daft Punk - Get Lucky (Radio Edit) [2013 Remaster]');
    assert.deepEqual(plain(r.version), ['Radio Edit']);
    assert.equal(r.remaster, '2013 Remaster');
});

test('page titles and share texts', () => {
    const p = parse('Blinding Lights - song and lyrics by The Weeknd | Spotify');
    assert.deepEqual([p.artist, p.title, p.method], ['The Weeknd', 'Blinding Lights', 'template']);
    const y = parse('Плакала — KAZKA. Слушать онлайн на Яндекс Музыке');
    assert.deepEqual([y.artist, y.title], ['KAZKA', 'Плакала']);
});

test('Cyrillic words are whole words (Unicode \\b)', () => {
    assert.deepEqual(plain(rules.songname_classify('Ремикс')), ['version', 'Ремикс']);
    assert.deepEqual(plain(rules.songname_classify('Премьера клипа, 2024')), ['junk']);
    assert.deepEqual(plain(rules.songname_classify('Кинофильм')), ['keep']);
});

test('the library turns halves round and splits a line with no separator', () => {
    const a = ['Pink Floyd', 'KAZKA', 'The Weeknd'];
    assert.deepEqual([parse('Pink Floyd Time', a).artist, parse('Pink Floyd Time', a).title], ['Pink Floyd', 'Time']);
    const r = parse('Плакала - KAZKA', a);
    assert.deepEqual([r.artist, r.title], ['KAZKA', 'Плакала']);
    assert.ok(r.confidence >= Math.fround(0.9)); // f32, as Rust reads it
    assert.equal(parse('01. SHOW.flac', [], 'MORGENSHTERN').artist, 'MORGENSHTERN');
    assert.equal(rules.songname_knows({ artists: a, name: 'weeknd' }), true);
    assert.equal(rules.songname_hints_empty(['x', '!!']), true);
});

test('clean: organizer cases, percent, dots, underscores', () => {
    const t = (s) => rules.songname_clean(s).text;
    assert.equal(t('01_coldplay_-_viva_la_vida_(zaycev.net)'), 'coldplay - viva la vida');
    assert.equal(t('Nothing Else Matters [320kbps]'), 'Nothing Else Matters');
    assert.equal(t('AC/DC - T.N.T.'), 'AC/DC - T.N.T.');
    assert.equal(t('99 Luftballons'), '99 Luftballons');
    assert.equal(t('Pink%20Floyd%20-%20Time'), 'Pink Floyd - Time');
    assert.equal(t('%FF%20x'), '%FF%20x');
    assert.equal(t('Pink.Floyd.-.Time'), 'Pink Floyd - Time');
});

test('fold, similarity, placeholders', () => {
    assert.deepEqual(plain(rules.songname_fold(['Beyoncé & JAY-Z', 'Ёлка — Прованс', 'Don’t Stop'])), ['beyonce and jay z', 'елка прованс', 'dont stop']);
    assert.ok(rules.songname_similarity({ a: 'Metalica', b: 'Metallica' }) > 0.99);
    assert.ok(rules.songname_similarity({ a: 'Time', b: 'Money' }) < 0.01);
    for (const s of ['', '01', 'Track 01', 'Без названия']) assert.equal(rules.songname_is_placeholder(s), true, s);
    assert.equal(rules.songname_is_placeholder('1979'), false);
});

test('pick: the catalog song that fits, or none', () => {
    const cands = [{ artist: 'KAZKA', title: 'Плакала' }, { artist: 'Pink Floyd', title: 'Time' }];
    const p = rules.songname_pick({ artist: 'Kazka', title: 'Плакала', free: 'Kazka Плакала', candidates: cands });
    assert.equal(p.index, 0);
    assert.equal(rules.songname_pick({ artist: 'Unknown Band', title: 'Some Song', free: 'Unknown Band Some Song', candidates: cands }), null);
});

test('odd input does not throw', () => {
    for (const s of ['', ' ', '%', '%2', '%20%', '%й%20', '(((', ')))', '[', '*', '- - -', '01', '🎵', 'a - ', ' - b', '\uFEFF']) parse(s);
});
