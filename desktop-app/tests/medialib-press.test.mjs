// A Play press marks its track as the one that plays at once (Anton 10.12):
// the lists' green row follows shownPath from the press, not from the first
// sound; a failed or given-up start gives the mark back to what plays.
import { test, beforeEach } from 'node:test';
import assert from 'node:assert/strict';
import { pressPlay, pressFailed, pressedPath, shownPath, hasPress, PRESS_LIMIT_MS, PRESS_EVENT, _resetPress } from '../src/js/medialib/press.js';

beforeEach(() => _resetPress());

const playing = { state: 'playing' };

test('the pressed track is shown at once, the old one no longer', () => {
    pressPlay('B', 1000);
    assert.equal(shownPath('A', playing, 1001), 'B');
    assert.ok(hasPress());
});

test('still B while the player prepares it, done when it is heard', () => {
    pressPlay('B', 0);
    assert.equal(shownPath('B', { state: 'preparing' }, 10), 'B');
    assert.equal(shownPath('B', { state: 'playing', jump: { pending: true } }, 20), 'B');
    assert.equal(pressedPath('B', playing, 30), null, 'heard: the press is over');
    assert.equal(shownPath('B', playing, 40), 'B');
    assert.ok(!hasPress());
});

test('a failed start gives the mark back to what plays', () => {
    pressPlay('B', 0);
    pressFailed('B');
    assert.equal(shownPath('A', playing, 5), 'A');
});

test('a failure of another track leaves the press alone', () => {
    pressPlay('B', 0);
    pressFailed('C');
    assert.equal(shownPath('A', playing, 5), 'B');
});

test('given up after the limit', () => {
    pressPlay('B', 0);
    assert.equal(shownPath('A', playing, PRESS_LIMIT_MS + 1), 'A');
    assert.ok(!hasPress());
});

test('another track starting after the press took it ends the press', () => {
    pressPlay('B', 0);
    assert.equal(shownPath('B', { state: 'preparing' }, 10), 'B');
    assert.equal(shownPath('C', { state: 'preparing' }, 20), 'C');
});

test('the player stopping after taking it is a failed start', () => {
    pressPlay('B', 0);
    shownPath('B', { state: 'preparing' }, 10);
    assert.equal(shownPath(null, { state: 'stopped' }, 20), null);
});

test('the lists are told when the mark comes and goes', () => {
    let n = 0;
    const f = () => n++;
    globalThis.addEventListener?.(PRESS_EVENT, f);
    if (!globalThis.addEventListener) return; // no EventTarget on this node
    pressPlay('B', 0);
    pressFailed('B');
    globalThis.removeEventListener(PRESS_EVENT, f);
    assert.equal(n, 2);
});

test('a press that never sounds tells the library, one that is heard does not', async () => {
    const { pressPlay, pressFailed, pressedPath, PRESS_FAILED_EVENT, _resetPress } = await import('../src/js/medialib/press.js');
    const got = [];
    const on = ev => got.push(ev.detail.path);
    globalThis.addEventListener?.(PRESS_FAILED_EVENT, on);
    try {
        _resetPress();
        pressPlay('a.opus', 0);
        pressFailed('a.opus');
        pressPlay('b.flac', 0);
        pressedPath('b.flac', { state: 'playing' }, 10);
        pressPlay('c.flac', 0);
        pressedPath(null, { state: 'stopped' }, 40000);
        if (globalThis.addEventListener) assert.deepEqual(got, ['a.opus', 'c.flac']);
    } finally {
        globalThis.removeEventListener?.(PRESS_FAILED_EVENT, on);
        _resetPress();
    }
});
