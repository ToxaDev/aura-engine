// The radio's own filter: asked for once, made here, never for tracks.
import './en-locale.mjs';
import test from 'node:test';
import assert from 'node:assert/strict';
import { RADIO_TAPS, diskText, pairHere, radioStep } from '../src/js/radio-filter.js';
import { radioPlays, stripCells } from '../src/js/rackstrip.js';

const step = o => radioStep({ chosen: 0, auto: true, bitPerfect: false, known: true, has: () => false, ...o });

test('the first station asks; with a 10M or 30M filter here it plays', () => {
    assert.equal(step(), 'ask');
    for (const n of RADIO_TAPS) assert.equal(step({ has: t => t === n }), 'play');
});

test('the length chosen is made again for another FS, without the question', () => {
    assert.equal(step({ chosen: 30000000 }), 'make');
    assert.equal(step({ chosen: 30000000, has: t => t === 30000000 }), 'play');
    assert.equal(step({ chosen: 10000000, has: t => t === 30000000 }), 'make');
});

test('BIT-PERFECT, a stored length and an unread inventory ask nothing', () => {
    assert.equal(step({ bitPerfect: true }), 'play');
    assert.equal(step({ auto: false }), 'play');
    assert.equal(step({ known: false }), 'play');
});

test('a pair is both phases of both families', () => {
    const c = { linear: true, minimum: true };
    const cells = new Map([[10000000, new Map([[352800, c], [384000, c]])], [30000000, new Map([[352800, c], [384000, { linear: true, minimum: false }]])]]);
    assert.equal(pairHere(cells, 10000000, 8), true);
    assert.equal(pairHere(cells, 10000000, 16), false);
    assert.equal(pairHere(cells, 30000000, 8), false);
});

test('the size on disk', () => {
    assert.equal(diskText(10000000), '480 MB');
    assert.equal(diskText(30000000), '1.4 GB');
});

test('while a station plays the Resolution cell says its filter', () => {
    assert.equal(radioPlays({ state: 'playing', radio: {}, audible: { taps: '30M' } }), '30M');
    assert.equal(radioPlays({ state: 'playing', audible: { taps: '423M' } }), null);
    assert.equal(radioPlays({ state: 'stopped', radio: {}, audible: { taps: '30M' } }), null);
    const cell = r => stripCells({ fs: 8, taps: 2000000001, custom: null, apod: '0', hr: '0', ...r }).find(c => c.id === 'taps');
    assert.equal(cell({ radio: '30M' }).value, '30M');
    assert.equal(cell({ radio: null }).value, 'Auto S');
    assert.equal(cell({ radio: '30M', lowered: { asked: '30M', to: '10M', why: 'power' } }).value, '10M');
});
