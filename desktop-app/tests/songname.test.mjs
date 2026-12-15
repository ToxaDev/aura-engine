// The interface's door to aura-songname (songname.js): what it sends to the
// command and the helpers over what comes back.
//
// Run with:  node --test "desktop-app/tests/**/*.test.mjs"

import test from 'node:test';
import assert from 'node:assert/strict';

const calls = [];
globalThis.window = {
    __TAURI__: { core: { invoke: async (cmd, args) => { calls.push([cmd, args]); return args.lines.map(l => ({ artist: 'A', title: l, version: ['Live'], confidence: 0.8 })); } } },
};
const { parseSong, parseSongs, needsCheck, songQuery, fullTitle } = await import('../src/js/songname.js');

test('one command call for many lines, hints passed through', async () => {
    calls.length = 0;
    const got = await parseSongs(['x', 'y'], { artists: ['Кино'], context: 'Kino' });
    assert.equal(got.length, 2);
    assert.deepEqual(calls, [['songname_parse', { lines: ['x', 'y'], artists: ['Кино'], context: 'Kino' }]]);
    assert.equal((await parseSong('z')).title, 'z');
    assert.deepEqual(calls[1][1], { lines: ['z'], artists: null, context: null });
    assert.deepEqual(await parseSongs([]), [], 'nothing to read: no call');
    assert.equal(calls.length, 2);
});

test('helpers', () => {
    assert.equal(needsCheck({ confidence: 0.4 }), true);
    assert.equal(needsCheck({ confidence: 0.8 }), false);
    assert.equal(needsCheck(null), true);
    assert.equal(songQuery({ artist: 'Кино', title: 'Группа крови' }), 'Кино - Группа крови');
    assert.equal(songQuery({ artist: null, title: 'Time' }), 'Time');
    assert.equal(fullTitle({ title: 'Song', version: ['Live', 'Acoustic'] }), 'Song (Live) (Acoustic)');
    assert.equal(window.songname.parse, parseSong);
});
