import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
    albumsOf, filterAlbums, tagChanges, etaText, jobLine, jobBars, percent, confClass, albumMeta, isRunning, durText, reportItems, chipHas,
    readyToMove, albumMovable, sizeText, leftoversSum, leftoverLine,
} from '../src/js/medialib/organizer-model.js';

const ch = (release, track, conf, extra = {}) => ({
    release, track, tracks: 10, disc: 1, confidence: conf, kind: 'Album', year: 1973,
    title: `T${track}`, artist: 'Pink Floyd', album: release === 'r1' ? 'The Dark Side of the Moon' : 'Wish You Were Here', albumArtist: 'Pink Floyd', ...extra,
});

const entries = [
    { from: 'D/b.mp3', to: 'P/x/06. T6.mp3', state: 'ready', choice: ch('r1', 6, 0.97) },
    { from: 'D/a.mp3', to: 'P/x/04. T4.mp3', state: 'ready', choice: ch('r1', 4, 0.98) },
    { from: 'D/c.mp3', to: 'P/y/01. T1.mp3', state: 'check', choice: ch('r2', 1, 0.7) },
    { from: 'D/n.wav', to: null, state: 'unknown', choice: null },
    { from: 'D/m.wav', to: null, state: 'unknown', choice: ch('r3', 1, 0.3, { album: 'Other' }) },
];

test('albums: one per release, tracks in order, to-check first, unknown last', () => {
    const a = albumsOf(entries);
    assert.deepEqual(a.map(x => x.key), ['r2', 'r1', '~unknown']);
    assert.deepEqual(a[1].entries.map(e => e.from), ['D/a.mp3', 'D/b.mp3']);
    assert.equal(a[1].conf, 0.97);
    assert.equal(a[2].entries.length, 2);
    assert.equal(a[0].state, 'check');
    assert.equal(albumMeta(a[1]), 'Album · 1973 · 2 files');
});

test('chips and search', () => {
    const a = albumsOf(entries);
    assert.deepEqual(filterAlbums(a, 'ready').map(x => x.key), ['r1']);
    assert.deepEqual(filterAlbums(a, 'all', 'wish').map(x => x.key), ['r2']);
    assert.equal(filterAlbums(a, 'unknown')[0].entries.length, 2);
});

test('tag changes: only what differs', () => {
    const c = ch('r1', 4, 0.98, { title: 'Time' });
    const t = tagChanges({ title: 'track03', artist: 'Pink Floyd', album: '', year: '2011', track: 3 }, c);
    assert.deepEqual(t.map(x => x.field), ['title', 'album', 'album artist', 'year', 'track']);
    assert.deepEqual(t.find(x => x.field === 'year'), { field: 'year', was: '2011', becomes: '1973' });
    assert.deepEqual(t.find(x => x.field === 'track'), { field: 'track', was: '3', becomes: '4 / 10' });
    assert.deepEqual(tagChanges(null, null), []);
});

test('job texts', () => {
    assert.equal(etaText(1440), 'about 24 min left');
    assert.equal(etaText(42), 'about 40 s left');
    assert.equal(etaText(4000), 'about 1 h 7 min left');
    assert.equal(etaText(null), '');
    const j = { phase: 'looking', files: 10, printed: 10, looked: 4, found: 3 };
    assert.equal(jobLine(j), 'Working: 4 of 10 files · 3 found');
    assert.equal(jobLine({ ...j, moved: 2 }), 'Working: 4 of 10 files · 3 found · 2 sorted');
    assert.equal(jobLine({ ...j, waitingS: 42 }), 'Working: 4 of 10 files · 3 found · the service is busy, going on in 42 s');
    assert.match(jobLine({ phase: 'done', found: 5, files: 9, note: 'busy' }), /^Done: 5 of 9 files found · busy$/);
    assert.deepEqual(jobBars(j), { listen: 1, look: 0.4 });
    assert.deepEqual(jobBars({ phase: 'listening', files: 4, printed: 1, looked: 0 }), { listen: 0.25, look: 0 });
    assert.ok(isRunning(j));
    assert.ok(!isRunning({ phase: 'done' }));
    assert.equal(percent(0.974), '97 %');
    assert.equal(confClass('check'), 'a');
});

test('report, chips of the moved and the problems, durations', () => {
    assert.equal(durText(42), '42 s');
    assert.equal(durText(300), '5 min');
    assert.equal(durText(8040), '2 h 14 min');
    assert.equal(durText(3 * 86400 + 7200), '3 d 2 h');
    const items = reportItems({ files: 10, found: 8, notFound: 2, moved: 6, albums: 1, coversFound: 1, coversMissing: 0, problems: 1, workS: 300 });
    assert.equal(items.find(i => i.key === 'notFound').chip, 'unknown');
    assert.equal(items.find(i => i.key === 'time').value, '5 min');
    assert.ok(chipHas('moved', { applied: true, state: 'ready' }));
    assert.ok(!chipHas('ready', { applied: true, state: 'ready' }));
    assert.ok(chipHas('problems', { problem: 'x', state: 'ready' }));
    assert.deepEqual(reportItems(null), []);
});

test('scope: the music folder with the most tracks by default, the user\'s pick kept', async () => {
    const { rootTracks, scopeChoice, under } = await import('../src/js/medialib/organizer-model.js');
    const [home, music] = [String.raw`C:\Users\A\Music`, String.raw`E:\MUSIC`];
    const roots = [home, music];
    const albums = [{ folder: String.raw`E:\MUSIC\Pink Floyd\1973`, tracks: 10 }, { folder: 'e:/music/x', tracks: 2 }, { folder: String.raw`E:\MUSICAL\y`, tracks: 50 }];
    const c = rootTracks(roots, albums);
    assert.equal(c.get(music), 12);
    assert.equal(c.get(home), 0);
    assert.equal(scopeChoice(roots, null, c).value, music);
    assert.equal(scopeChoice(roots, home, c).value, home);
    assert.deepEqual(scopeChoice(roots, 'D:/Old', c).opts, [...roots, 'D:/Old']);
    assert.equal(scopeChoice([], null, c).value, '');
    assert.equal(scopeChoice(roots, null, new Map()).value, home);
    assert.ok(under(music, music + '\\') && !under(String.raw`E:\MUSICAL`, music));
});

test('a finished plan: what Move matched albums and Move this album would move', () => {
    const e = (from, state, release, extra = {}) => ({ from, to: release ? `X/${from}` : null, state, choice: release ? ch(release, 1, 0.9) : null, ...extra });
    const list = [
        e('a1', 'ready', 'r1'), e('a2', 'ready', 'r1'), e('b1', 'ready', 'r2', { applied: true }),
        e('c1', 'check', 'r3'), e('d1', 'ready', 'r4', { problem: 'busy' }), e('u1', 'unknown', null),
    ];
    assert.deepEqual(readyToMove(list), { albums: 1, files: 2 });
    assert.deepEqual(readyToMove([]), { albums: 0, files: 0 });
    const albums = albumsOf(list);
    const by = r => albums.find(a => a.key === r);
    assert.ok(albumMovable(by('r1')) && albumMovable(by('r3')) && albumMovable(by('r4')));
    assert.ok(!albumMovable(by('r2')), 'already sorted');
    assert.ok(!albumMovable(by('~unknown')));
});

test('moving a finished plan: running, its line and bars', () => {
    const j = { phase: 'moving', files: 10, printed: 0, looked: 4, found: 0, moved: 4, problems: 1 };
    assert.ok(isRunning(j));
    assert.match(jobLine(j), /^Sorting into the music folder: 4 of 10 files · 1 stayed/);
    assert.deepEqual(jobBars(j), { listen: 0.4, look: 0.4 });
    const d = { ...j, phase: 'moved', looked: 10, moved: 9 };
    assert.ok(!isRunning(d));
    assert.match(jobLine(d), /^Done: 9 files are sorted/);
    assert.equal(isRunning(null), false);
});

test('leftover folders: sizes, the sum and each line', () => {
    assert.equal(sizeText(300), '1 KB');
    assert.equal(sizeText(5 * 1024 * 1024), '5.0 MB');
    assert.equal(sizeText(300 * 1024 * 1024), '300 MB');
    assert.equal(sizeText(3.1 * 1024 ** 3), '3.1 GB');
    const list = [
        { path: 'E:\\MUSIC\\Old Rip', bytes: 2048, files: 3, examples: ['album.cue', 'rip.log', 'cover.jpg'] },
        { path: 'E:\\MUSIC\\Empty', bytes: 0, files: 0, examples: [] },
    ];
    assert.deepEqual(leftoversSum(list), { count: 2, bytes: 2048, files: 3 });
    assert.deepEqual(leftoversSum(null), { count: 0, bytes: 0, files: 0 });
    assert.equal(leftoverLine(list[0], 'E:\\MUSIC'), 'Old Rip — 3 files, 2 KB: album.cue, rip.log, cover.jpg');
    assert.equal(leftoverLine(list[1], 'E:\\MUSIC\\'), 'Empty — empty');
    assert.equal(leftoverLine({ path: '/m/a/b', files: 1, bytes: 10, examples: ['x.json'] }, '/m'), 'a/b — 1 file, 1 KB: x.json');
});

test('the report says Sorted, not NEW LIBRARY', () => {
    const it = reportItems({ files: 1, moved: 1 }).find(i => i.key === 'moved');
    assert.equal(it.label, 'Sorted');
});
