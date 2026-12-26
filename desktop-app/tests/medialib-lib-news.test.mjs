// The library's own check every minute (medialib/model.js): the lists are
// drawn again only when the library changed, and the check itself does not
// show as a scan.

import test from 'node:test';
import assert from 'node:assert/strict';

import { libNews, scanShown, scanLine } from '../src/js/medialib/model.js';

const st = o => ({ scanning: false, albums: 10, tracks: 100, rev: 5, named: 3, roots: ['D:\\Music'], ...o });

test('a scan that changed nothing leaves the lists as they are', () => {
    assert.deepEqual(libNews(st({}), st({ scanning: true, quiet: true })), { lists: false, names: false });
    assert.deepEqual(libNews(st({}), st({ scanning: true })), { lists: false, names: false });
});

test('a new revision draws the lists again', () => {
    assert.equal(libNews(st({ rev: 6 }), st({})).lists, true);
    assert.equal(libNews(st({ rev: 6, scanning: true }), st({ scanning: true })).lists, true);
});

test('names found by MusicBrainz alone are only names', () => {
    assert.deepEqual(libNews(st({ named: 4 }), st({})), { lists: false, names: true });
    assert.deepEqual(libNews(st({ named: 4, rev: 6 }), st({})), { lists: true, names: false });
});

test('without a revision (an older program): a scan that ends, or other counts', () => {
    const old = o => { const s = st(o); delete s.rev; return s; };
    assert.equal(libNews(old({}), old({ scanning: true })).lists, true);
    assert.equal(libNews(old({ tracks: 101 }), old({})).lists, true);
    assert.equal(libNews(old({}), old({})).lists, false);
});

test('the first status says nothing changed', () => {
    assert.deepEqual(libNews(st({}), null), { lists: false, names: false });
});

test('a quiet scan does not show; one asked for, or one that reads, does', () => {
    assert.equal(scanShown(st({ scanning: true, quiet: true })), false);
    assert.equal(scanShown(st({ scanning: true, quiet: false })), true);
    assert.equal(scanShown(st({ scanning: true })), true, 'an older program: every scan shows');
    assert.equal(scanShown(st({})), false);
    assert.equal(scanLine(st({ scanning: true, quiet: true, done: 3, total: 9 })), scanLine(st({ done: 3, total: 9 })), 'the line says what is there');
    assert.notEqual(scanLine(st({ scanning: true, done: 3, total: 9 })), scanLine(st({ done: 3, total: 9 })));
});
