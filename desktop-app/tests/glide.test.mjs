// A list glides to the song that plays (js/glide.js, Anton 1.1.2027).

import test from 'node:test';
import assert from 'node:assert/strict';

import { createGlide, glideMs, easeInOut } from '../src/js/glide.js';

/// A box and a clock of 60 frames a second; `run(n)`: n frames.
function rig(top = 0) {
    const on = new Map(), box = { scrollTop: top, addEventListener: (t, f) => on.set(t, f), removeEventListener: t => on.delete(t) };
    let cb = null, now = 1000;
    const g = createGlide(box, { frame: f => { cb = f; return 1; }, cancel: () => { cb = null; } });
    const seen = [];
    const run = (n = 200) => { for (; n > 0 && cb; n--) { const f = cb; cb = null; now += 1000 / 60; f(now); seen.push(box.scrollTop); } };
    return { box, g, run, seen, touch: t => on.get(t)?.(), held: () => on.size };
}

test('it goes there in many small steps, soft at both ends, and lets the list go', () => {
    const { box, g, run, seen, held } = rig();
    g.to(124);
    run();
    assert.equal(box.scrollTop, 124);
    assert.ok(seen.length > 25, `${seen.length} frames`);
    const steps = seen.map((v, i) => v - (seen[i - 1] ?? 0));
    assert.ok(Math.max(...steps) < 15 && Math.min(...steps) >= 0);
    assert.ok(steps[2] < 1 && steps.at(-1) < 1);
    assert.equal(g.on, false);
    assert.equal(held(), 0);
});

test('the wheel or a press takes the list at once', () => {
    for (const t of ['wheel', 'pointerdown']) {
        const { box, g, run, touch } = rig();
        g.to(600);
        run(15);
        const at = box.scrollTop;
        touch(t);
        run();
        assert.equal(box.scrollTop, at);
    }
});

test('rows added above while it goes: on to where the song is now', () => {
    const { box, g, run } = rig(100);
    g.to(200, () => 320);
    run(12);
    box.scrollTop += 120;
    run();
    assert.equal(box.scrollTop, 320);
});

test('another list under it: it stops', () => {
    const { box, g, run } = rig(500);
    g.to(700, () => null);
    run(12);
    box.scrollTop = 0;
    run();
    assert.equal(box.scrollTop, 0);
    assert.equal(g.on, false);
});

test('further takes longer, never long', () => {
    assert.ok(glideMs(60) < glideMs(-300));
    assert.equal(glideMs(1e6), 900);
    assert.equal(easeInOut(0), 0);
    assert.equal(easeInOut(1), 1);
});
