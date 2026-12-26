// The resolution is always Auto: everyone goes to Auto S once, then Auto and Auto S are the only choices.
import test from 'node:test';
import assert from 'node:assert/strict';
import { AUTO, AUTO_S, settle } from '../src/js/auto-taps.js';

const start = o => settle({ index: 0, moved: false, custom: false, saved: true, ...o });

test('after the update everyone is on Auto S, and whoever was elsewhere is told', () => {
    for (let index = 0; index < AUTO_S; index++) assert.deepEqual(start({ index }), { to: AUTO_S, tell: true }, `${index}`);
    assert.deepEqual(start({ index: AUTO_S }), { to: AUTO_S, tell: false });
});

test('a fresh install opens on Auto S without a word', () => {
    assert.deepEqual(start({ index: AUTO_S, saved: false }), { to: AUTO_S, tell: false });
});

test('moved once: Auto chosen by hand stays, a stored rung never does', () => {
    assert.deepEqual(start({ index: AUTO, moved: true }), { to: AUTO, tell: false });
    assert.equal(start({ index: 4, moved: true }).to, AUTO_S);
});

test('a custom filter plays on: the setting under it moves, nothing is said', () => {
    assert.deepEqual(start({ index: 4, custom: true }), { to: AUTO_S, tell: false });
});
