// A list opens at the song the last session stopped on (medialib/reveal.js,
// Anton 31.12): once, until the listener touches it.

import test from 'node:test';
import assert from 'node:assert/strict';

import { chipCentre } from '../src/js/medialib/genre-carousel.js';
import { centredTop, createReveal } from '../src/js/medialib/reveal.js';

/// A box of `n` rows of 40 px, 400 px in sight.
function fakeBox(n = 50) {
    const on = new Map();
    const box = {
        clientHeight: 400, scrollHeight: n * 40, scrollTop: 0,
        addEventListener: (t, f) => on.set(t, f), removeEventListener: t => on.delete(t),
        getBoundingClientRect: () => ({ top: 100 }),
        fire: t => on.get(t)?.(),
        row: i => ({ offsetHeight: 40, getBoundingClientRect: () => ({ top: 100 + i * 40 - box.scrollTop, height: 40 }) }),
    };
    return box;
}

test('the row stands in the middle, and the ends of the list stay its ends', () => {
    assert.equal(centredTop({ top: 0, rowTop: 1200, rowH: 40, boxH: 400, fullH: 2000 }), 1020);
    assert.equal(centredTop({ top: 0, rowTop: 40, rowH: 40, boxH: 400, fullH: 2000 }), 0);
    assert.equal(centredTop({ top: 0, rowTop: 1960, rowH: 40, boxH: 400, fullH: 2000 }), 1600);
    assert.equal(centredTop({ top: 0, rowTop: 40, rowH: 40, boxH: 400, fullH: 200 }), 0);
});

test('it follows the row while the list settles, then leaves it be', () => {
    const box = fakeBox();
    const r = createReveal(box);
    assert.equal(r.row(box.row(30)), true);
    assert.equal(box.scrollTop, 1020);
    r.row(box.row(29));           // a row above was hidden
    assert.equal(box.scrollTop, 980);
    r.settle();
    assert.equal(r.over, true);
    assert.equal(r.row(box.row(5)), false, 'the next song does not pull the list');
    assert.equal(box.scrollTop, 980);
});

test('settled before the player has its track: the first marked row still counts, once', () => {
    const box = fakeBox();
    const r = createReveal(box);
    r.settle();
    assert.equal(r.over, false);
    assert.equal(r.row(box.row(30)), true);
    assert.equal(r.over, true);
});

test('a touched list, a list out of sight and a late mark are not scrolled', () => {
    for (const t of ['wheel', 'pointerdown', 'touchstart', 'keydown']) {
        const box = fakeBox();
        const r = createReveal(box);
        box.fire(t);
        assert.equal(r.row(box.row(30)), false, t);
        assert.equal(box.scrollTop, 0);
    }
    const hidden = fakeBox();
    hidden.clientHeight = 0;
    const h = createReveal(hidden);
    assert.equal(h.row(hidden.row(30)), false);
    assert.equal(h.over, false, 'it waits to be in sight');
    let t = 0;
    const late = fakeBox();
    const l = createReveal(late, { now: () => t, limit: 1000 });
    t = 1001;
    assert.equal(l.row(late.row(30)), false);
});

test('the chosen tag stands in the middle of its strip', () => {
    assert.equal(chipCentre(500, 80, 400), 340);
    assert.equal(chipCentre(500, 80, 900), 90, 'a wider strip: again in the middle');
});
