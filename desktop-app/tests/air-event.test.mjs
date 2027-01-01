// The lists move their green row in one moment (medialib/press.js
// airStatus): the player's status tells them when what plays changed, and
// only then (Anton 31.12: two rows green for half a second at a next track).

import test from 'node:test';
import assert from 'node:assert/strict';

import { airStatus, AIR_EVENT } from '../src/js/medialib/press.js';

test('a next track, a pause, a stream: the lists are told once each; the same status again tells nothing', () => {
    const told = [];
    const had = globalThis.dispatchEvent;
    globalThis.dispatchEvent = ev => { told.push(ev.type); return true; };
    try {
        assert.equal(airStatus({ trackId: 1, state: 'playing' }), true);
        assert.equal(airStatus({ trackId: 1, state: 'playing', posS: 12 }), false, 'the clock alone is no news');
        assert.equal(airStatus({ trackId: 2, state: 'preparing' }), true);
        assert.equal(airStatus({ trackId: 2, state: 'playing' }), true);
        assert.equal(airStatus({ trackId: 2, state: 'paused' }), true);
        assert.equal(airStatus({ state: 'playing', radio: { info: { url: 'aura-growing:1:E:\\a.flac' } } }), true);
        assert.equal(airStatus(null), true);
        assert.equal(airStatus(null), false);
        assert.deepEqual(told, Array(6).fill(AIR_EVENT));
    } finally {
        globalThis.dispatchEvent = had;
    }
});
