import test from 'node:test';
import assert from 'node:assert/strict';
import { sameTitle, matchKey, createFinder } from '../src/js/medialib/discovery-match.js';
import { createGot } from '../src/js/medialib/discovery-got.js';

test('another take is not the same title; a remaster or a feat. is', () => {
    assert.equal(sameTitle('Papercut', 'Papercut (Japan edit)'), false);
    assert.equal(sameTitle('Papercut', 'Papercut (Dolby Atmos mix)'), false);
    assert.equal(sameTitle('Papercut', 'Papercut - Live'), false);
    assert.equal(sameTitle('Papercut', 'Papercut - 2011 Remaster'), true);
    assert.equal(sameTitle('Papercut', 'Papercut (Remastered)'), true);
    assert.equal(sameTitle('Numb (feat. X)', 'Numb'), true);
    assert.equal(sameTitle('Papercut (Live)', 'Papercut [live]'), true);
    assert.notEqual(matchKey({ artist: 'Linkin Park', name: 'Papercut' }), matchKey({ artist: 'Linkin Park', name: 'Papercut (Japan edit)' }));
});

// Anton 1.1.2027: a search for "Cause You Are Young" showed the 12'' and the
// 7'' version; the 12'' one alone was downloaded, and both rows turned In library.
const CATCH = 'C.C. Catch';
const TWELVE = { artist: CATCH, name: "'Cause You Are Young (12'' Version)" };
const SEVEN = { artist: CATCH, name: "'Cause You Are Young (7'' version)" };

test("the 12'' and the 7'' version are two recordings, however the inches are written", () => {
    assert.notEqual(matchKey(TWELVE), matchKey(SEVEN));
    assert.equal(sameTitle(TWELVE.name, SEVEN.name), false);
    for (const s of ['12" Version', '12\u2033 Version', '12\u201d version', '12-inch version', '12 Inch Version', 'Maxi-Version']) {
        assert.equal(sameTitle(TWELVE.name, `'Cause You Are Young (${s})`), true, s);
        assert.equal(matchKey({ artist: CATCH, name: `'Cause You Are Young (${s})` }), matchKey(TWELVE), s);
        assert.equal(sameTitle(SEVEN.name, `'Cause You Are Young (${s})`), false, s);
    }
    assert.equal(sameTitle("Boys - 7'' Version", 'Boys (7" Version)'), true);
    // A file that names no inches still is the version; a number in a title is no record's size.
    assert.equal(sameTitle(TWELVE.name, "'Cause You Are Young (Version)"), true);
    assert.equal(matchKey({ artist: 'A', name: 'Song (2012 Version)' }), matchKey({ artist: 'A', name: 'Song (Version)' }));
});

test("the file downloaded for the 12'' version is not the 7'' one's", async () => {
    const kept = new Map();
    const got = createGot({ get: k => kept.get(k) ?? null, set: (k, v) => kept.set(k, v) });
    const path = "E:\\MUSIC\\C.C. Catch\\Ultimate C.C. Catch\\'Cause You Are Young (12'' Version).flac";
    got.remember(TWELVE, path);
    const file = { path, title: 'Cause You Are Young', artist: CATCH };
    const finder = createFinder(async () => ({ tracks: [file] }), undefined, null, undefined, async t => { const p = got.pathOf(t); return p ? { path: p } : null; });
    assert.equal((await finder.find(TWELVE))?.path, path);
    assert.equal(await finder.find(SEVEN), null);
    // Remembered by an older version, under the key without the inches: known by its place.
    const old = createFinder(async () => ({ tracks: [file] }));
    assert.equal((await old.find(TWELVE))?.path, path);
    assert.equal(await old.find(SEVEN), null);
});
