// A list goes on with the song that plays (medialib/follow.js, Anton 1.1):
// two songs after it in sight, one at the least.

import test from 'node:test';
import assert from 'node:assert/strict';

import { followTop, createFollow } from '../src/js/medialib/follow.js';
import { noteSkip, skippedNow } from '../src/js/medialib/play-turn.js';

/// A box of `n` rows of 40 px, 400 px (ten rows) in sight, and its follower.
function listOf(n = 50, { hidden = [], boxH = 400, edge, skipped = () => false } = {}) {
    const rows = [];
    const box = {
        clientHeight: boxH, scrollTop: 0, get scrollHeight() { return rows.reduce((a, r) => a + r.offsetHeight, 0); },
        getBoundingClientRect: () => ({ top: 100 }),
    };
    for (let i = 0; i < n; i++) {
        rows.push({
            i, offsetHeight: hidden.includes(i) ? 0 : 40,
            getBoundingClientRect() { const top = 100 - box.scrollTop + rows.slice(0, i).reduce((a, r) => a + r.offsetHeight, 0); return { top, bottom: top + this.offsetHeight }; },
            get nextElementSibling() { return rows[i + 1] || null; },
            get previousElementSibling() { return rows[i - 1] || null; },
        });
    }
    const follow = createFollow(box, { rowsOf: k => (rows[k] ? [rows[k]] : []), to: t => { box.scrollTop = t; }, edge, skipped });
    /// How many whole rows after `i` are in sight.
    const after = i => rows.slice(i + 1).filter(r => r.offsetHeight && r.getBoundingClientRect().bottom <= 100 + boxH).length;
    return { box, follow, rows, after };
}

test('song after song to the end of the list: two more always in sight', () => {
    const { box, follow, after } = listOf(50);
    follow.song(0);
    for (let i = 1; i < 50; i++) {
        follow.song(i);
        assert.ok(after(i) >= Math.min(2, 49 - i), `song ${i}: ${after(i)} after it`);
    }
    assert.equal(box.scrollTop, 1600, 'the end of the list is its end');
});

test('with room below, the list stands still', () => {
    const { box, follow } = listOf();
    follow.song(0);
    assert.equal(follow.song(1), false);
    assert.equal(follow.song(5), false);
    assert.equal(box.scrollTop, 0);
});

test('a row pressed at the very edge, nothing played before: two more come up', () => {
    const { follow, after } = listOf();
    follow.song(null);
    assert.equal(follow.song(9), true);
    assert.equal(after(9), 2);
});

test('a list of whole rows (the queue): its last row pressed moves it by two rows, not three', () => {
    const { box, follow, after } = listOf(50, { edge: 0 });
    follow.song(null);
    follow.song(9);
    assert.equal(box.scrollTop, 80);
    assert.equal(after(9), 2);
});

test('back to the song before, above the edge: it comes down into sight', () => {
    const { box, follow } = listOf();
    follow.song(21);
    box.scrollTop = 800;
    follow.song(19);
    assert.equal(box.scrollTop, 760 - 40 - 34);
});

test('scrolled away by the listener: the next song does not pull the list; Next pressed does', () => {
    let pressed = false;
    const { box, follow, after } = listOf(50, { skipped: () => pressed });
    follow.song(3);
    box.scrollTop = 1200;
    assert.equal(follow.song(4), false);
    assert.equal(box.scrollTop, 1200);
    pressed = true;
    assert.equal(follow.song(5), true);
    assert.ok(box.scrollTop <= 200 && after(5) >= 2);
});

test('a page that opens with a song on the air stays as it was scrolled; told again, it does not move', () => {
    const { box, follow } = listOf();
    box.scrollTop = 40;
    assert.equal(follow.song(10), false);
    assert.equal(follow.song(10), false);
    assert.equal(box.scrollTop, 40);
});

test('hidden rows do not count as the next songs', () => {
    const { follow, after } = listOf(50, { hidden: [10, 11, 12] });
    follow.song(8);
    follow.song(9);
    assert.equal(after(9), 2);
});

test('a low list: the song itself is never pushed out', () => {
    assert.equal(followTop({ top: 0, y: 400, rowH: 40, below: 114, above: 74, boxH: 100, fullH: 2000 }), 400);
    assert.equal(followTop({ top: 0, y: 40, rowH: 40, below: 80, boxH: 400, fullH: 200 }), 0);
});

test('Next counts for the song that comes of it, not for one minutes later', () => {
    noteSkip(1000);
    assert.equal(skippedNow(3000), true);
    assert.equal(skippedNow(60000), false);
});
