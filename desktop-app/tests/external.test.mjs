// The EXT mark on a playlist's rows: a file outside the library's music
// folders (medialib/external.js).
//
// Run with:  node --test "desktop-app/tests/**/*.test.mjs"

import test from 'node:test';
import assert from 'node:assert/strict';

import { isExternal, plainPath, folderOf, extTip } from '../src/js/medialib/external.js';

const ROOTS = ['D:\\Music\\', '\\\\NAS\\share\\Hi-Res'];

test('a file in a music folder is not external, however its path is written', () => {
    for (const p of ['D:\\Music\\a.flac', 'd:/music/X/a.flac', '\\\\?\\D:\\Music\\a.flac', 'D:\\Music\\\\X\\.\\a.flac',
        '//nas/Share/hi-res/b.dsf', '\\\\?\\UNC\\nas\\share\\Hi-Res\\b.dsf', 'D:\\Music\\side.cue\\03.flac']) {
        assert.equal(isExternal(p, ROOTS), false, p);
    }
});

test('a file anywhere else is', () => {
    for (const p of ['E:\\Music\\a.flac', 'D:\\Music2\\a.flac', 'D:\\a.flac', 'D:\\Music\\..\\a.flac',
        '\\\\nas\\other\\Hi-Res\\b.dsf', '\\\\nas2\\share\\Hi-Res\\b.dsf', 'C:\\share\\Hi-Res\\b.dsf']) {
        assert.equal(isExternal(p, ROOTS), true, p);
    }
});

test('a whole drive, and Unix folders', () => {
    assert.equal(isExternal('E:\\x\\a.flac', ['E:\\']), false);
    assert.equal(isExternal('F:\\a.flac', ['E:\\']), true);
    assert.equal(isExternal('/mnt/music/a.flac', ['/mnt/music']), false);
    assert.equal(isExternal('/mnt/musical/a.flac', ['/mnt/music']), true);
    assert.equal(isExternal('/any/a.flac', ['/']), false);
});

test('nothing to tell by: no mark', () => {
    assert.equal(isExternal('E:\\a.flac', null), false, 'the folders are not known yet');
    assert.equal(isExternal('E:\\a.flac', []), false, 'no library');
    assert.equal(isExternal('https://radio/x', ROOTS), false);
    assert.equal(isExternal('', ROOTS), false);
});

test('the tip names the folder of the file', () => {
    assert.equal(folderOf('E:\\In\\side.cue\\03.flac'), 'E:\\In');
    assert.equal(folderOf('E:\\a.flac'), 'E:\\');
    assert.equal(folderOf('/a.flac'), '/');
    assert.equal(extTip('E:\\In\\a.flac'), 'External file — not in your library\nE:\\In');
    assert.equal(plainPath('D:\\'), 'd:');
});
