// The library's rules (src/rules/30-library.js), run as the app's engine
// runs them: 00-common.js, then the file, in one context with `rules`.
//
// Run with:  node --test desktop-app/tests/rules-library.test.mjs

import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import vm from 'node:vm';

const dir = new URL('../src/rules/', import.meta.url);
const ctx = vm.createContext({ rules: {} });
for (const f of ['00-common.js', '30-library.js']) vm.runInContext(readFileSync(new URL(f, dir), 'utf8'), ctx, { filename: f });
const rules = ctx.rules;
// Values made in the context: compared as plain JSON.
const j = (v) => JSON.parse(JSON.stringify(v));

test('a track number is not part of the name', () => {
    const s = (x) => rules.library_strip_number({ s: x });
    assert.equal(s('01 - Numb'), 'Numb');
    assert.equal(s('01. Numb'), 'Numb');
    assert.equal(s('13 Numb'), 'Numb');
    assert.equal(s('1979'), '1979');
    assert.equal(s('1979 Remaster'), '1979 Remaster');
    assert.equal(s('7'), '7');
    assert.equal(rules.library_name_key({ s: '01 - Numb', ti: '01 - Numb' }), rules.library_name_key({ s: '13 Numb', ti: '13 Numb' }));
    assert.equal(rules.library_name_key({ s: 'x', ti: 'Numb  ' }), rules.library_name_key({ s: 'y', ti: 'numb' }));
});

const tr = (o) => ({ s: 'Numb', ti: 'Numb', ar: 'LP', e: 'flac', r: 44100, b: 16, c: 2, z: 100, d: 180, m: '', ...o });

test('exact copies and the same FLAC audio make sets; another rate does not', () => {
    const t = [tr({}), tr({ d: 180.3 }), tr({ r: 96000, z: 300 }), tr({ z: 101, m: 'ab' }), tr({ z: 102, m: 'ab' }), tr({ d: 200 })];
    const { sets, ek } = rules.library_dupe_sets({ t });
    assert.deepEqual(j(sets), [[0, 1], [3, 4]]);
    assert.equal(ek[0], ek[1]);
    assert.equal(ek[0], ek[5], 'one class; the length tells them apart');
});

const full = (t) => t.map((x, i) => ({ dsd: '', added: 10, path: `E:/m/${i}.flac`, pl: 12, pref: false, conv: 0, al: i, ...x }));
const albums = (n) => Array.from({ length: n }, () => ({ n: 1, cover: false, added: 0, fl: 4, pref: false }));

test('the main copy: conversions beside it, then the preferred folder, then the earlier', () => {
    const base = [tr({}), tr({})];
    const run = (t) => {
        const tt = full(t);
        const s = rules.library_dupe_sets({ t: tt });
        return j(rules.library_dupes({ t: tt, ek: s.ek, sets: s.sets, albums: albums(tt.length) }));
    };
    // One album folds into the other (single tracks): the main album's copy is main.
    assert.equal(run([{ ...base[0], added: 5 }, { ...base[1], added: 9 }]).groups[0].main, 0);
    assert.equal(run([{ ...base[0], added: 5 }, { ...base[1], added: 9, pref: true }]).groups[0].main, 0, 'folded: the album ranked first keeps it');
    const r = run([{ ...base[0], added: 5 }, { ...base[1], added: 9, conv: 1 }]);
    assert.equal(r.groups[0].main, 1);
    assert.equal(r.groups[0].exact, true);
    assert.deepEqual(r.twins, [{ main: 1, copies: [0], exact: true }]);
});

test('another kind of file of one song is a version, not a copy', () => {
    const tt = full([tr({}), tr({ e: 'mp3', z: 5, d: 181 })]);
    const s = rules.library_dupe_sets({ t: tt });
    const r = j(rules.library_dupes({ t: tt, ek: s.ek, sets: s.sets, albums: albums(2) }));
    assert.deepEqual(r.groups, []);
    assert.deepEqual(r.versions, [[0, 1]]);
});

test('album keys: a disc folder joins the folder up', () => {
    const r = j(rules.library_album_keys({ t: [
        { dir: 'E:\\A\\CD1', name: 'CD1', up: 'E:\\A', album: 'X' },
        { dir: 'E:\\A\\Disc 2', name: 'Disc 2', up: 'E:\\A', album: 'x' },
        { dir: 'E:\\A\\Bonus', name: 'Bonus', up: 'E:\\A', album: 'X' },
    ] }));
    assert.deepEqual(r.up, [true, true, false]);
    assert.equal(r.keys[0], r.keys[1]);
    assert.equal(r.keys[2], 'e:\\a\\bonus\0x');
    const n = j(rules.library_album_names({ albums: [{ folder: 'F', t: [{ album: '', aa: '', ar: 'A', year: '' }, { album: '', aa: '', ar: 'B', year: '1999' }] }] }));
    assert.deepEqual(n, [{ title: 'F', artist: 'Various Artists', year: '1999' }]);
});

test('names by sound: shown when sure and agreeing with good tags', () => {
    const n = (title, artist, sure = 0.9) => ({ title, artist, sure });
    const shown = (items) => j(rules.library_names_shown({ items }));
    assert.deepEqual(shown([
        { n: n('Yeah 3×', 'Chris Brown'), title: 'Closer', artist: 'The Chainsmokers ft. Halsey' },
        { n: n('Get Some', 'Warner & Chappell'), title: 'warner__chappell_-_get_some', artist: '' },
        { n: n('X', 'Y', 0.5), title: '', artist: '' },
        { n: n('Ayo Technology (radio edit)', '50 Cent'), title: 'Ayo Technology', artist: '50 Cent' },
    ]), [null, 'Get Some', null, 'Ayo Technology']);
    assert.equal(rules.library_names_title({ mb: 'One [live]', file: 'one - Live at Wembley' }), 'One [live]');
    assert.equal(rules.library_names_title({ mb: '(Untitled)', file: '' }), '(Untitled)');
});

test('thirty seconds of sound make one play; leaving earlier is a skip', () => {
    let st = { cur: null, pos: 0, heard: 0, counted: false };
    let plays = 0;
    const tick = (now) => {
        const r = rules.library_plays_tick({ ...st, now, dt: 1 });
        st = { cur: r.cur, pos: r.pos, heard: r.heard, counted: r.counted };
        return j(r.ev);
    };
    for (let s = 0; s <= 40; s++) plays += tick(['1', 'a', s, 0]).length;
    assert.equal(plays, 1);
    for (let s = 0; s < 10; s++) tick(['2', 'b', s, 0]);
    assert.deepEqual(tick(['3', 'c', 0, 0]), [['skip', 'b']]);
});

test('the chart and its arrows', () => {
    const DAY = 86400, now = 100 * DAY;
    const tracks = [
        { p: 'a', plays: 6, skips: 0, last: now - 2 * DAY, times: [now - 9 * DAY, ...Array(5).fill(now - 2 * DAY)] },
        { p: 'b', plays: 12, skips: 0, last: now - DAY, times: [...Array(9).fill(now - 10 * DAY), ...Array(3).fill(now - DAY)] },
        { p: 'c', plays: 0, skips: 1, last: 0, times: [] },
    ];
    const week = j(rules.library_plays_top({ now, period: 7 * DAY, limit: 10, tracks }));
    assert.deepEqual(week.map((t) => [t.path, t.plays, t.was]), [['a', 5, 2], ['b', 3, 1]]);
    const all = j(rules.library_plays_top({ now, period: null, limit: 10, tracks }));
    assert.equal(all[0].path, 'b');
    assert.equal(all[0].plays, 12);
});
