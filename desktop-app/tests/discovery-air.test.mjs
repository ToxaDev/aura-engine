// Discovery's green row (medialib/discovery-air.js): one row, never two
// (Anton 24.12: the 4th song stopped, Play on the 5th — both stayed green;
// after a pause the 4th was green and the 5th, playing, was not).

import test from 'node:test';
import assert from 'node:assert/strict';

import { airRow, sameFile } from '../src/js/medialib/discovery-air.js';

const items = [{ name: 'a' }, { name: 'b' }, { name: 'c' }, { name: 'd' }, { name: 'e' }];
const PART = 'E:\\slskd\\incomplete\\e.flac';
const radio = (path, state = 'playing') => ({ state, trackId: 9, radio: { info: { url: `aura-growing:1000:${path}` }, heardFrame: 0 } });

test('a Play pressed on a track to download: its row, at once, and not the one that played', () => {
    const local = new Map([[3, { path: 'E:\\Music\\d.flac' }]]);
    const jobs = new Map([[items[4], { play: true, state: 'running', playFrom: 't:4' }]]);
    const r = airRow({
        items, local, pressRow: 4, jobOf: t => jobs.get(t) || null,
        status: { state: 'playing', trackId: 4 }, playing: 'E:\\Music\\d.flac',
    });
    assert.equal(r, 4);
    // Before its job is in the queue: what the row asked for.
    assert.equal(airRow({ items, local, pressRow: 4, getting: new Map([[4, { state: 'fetching', play: true }]]), playing: 'E:\\Music\\d.flac' }), 4);
});

test('the 4th stopped, the 5th plays as it downloads: only the 5th', () => {
    const local = new Map([[3, { path: 'E:\\Music\\d.flac' }]]);
    // The 4th once played as a stream too: its done job is not on the air.
    const jobs = new Map([
        [items[3], { state: 'done', streamed: true, streamPath: 'E:\\slskd\\incomplete\\d.flac' }],
        [items[4], { play: true, state: 'running', streamed: true, streamPath: PART }],
    ]);
    const s = radio(PART);
    assert.equal(airRow({ items, local, jobOf: t => jobs.get(t) || null, status: s, playing: null }), 4);
    // Paused: still the 5th.
    assert.equal(airRow({ items, local, jobOf: t => jobs.get(t) || null, status: radio(PART, 'paused'), playing: null }), 4);
});

test('the 5th downloaded and its file plays: the 5th, whatever the case of its path', () => {
    const local = new Map([[3, { path: 'E:\\Music\\d.flac' }], [4, { path: 'E:\\Music\\Drake\\e.flac' }]]);
    const jobs = new Map([[items[4], { state: 'done', streamed: true, streamPath: PART }]]);
    assert.equal(airRow({ items, local, jobOf: t => jobs.get(t) || null, status: { state: 'playing', trackId: 5 }, playing: 'e:/music/drake/e.flac' }), 4);
});

test('a press in the library wins; a press on a track not on the page leaves no row green', () => {
    const local = new Map([[3, { path: 'E:\\Music\\d.flac' }], [4, { path: 'E:\\Music\\e.flac' }]]);
    assert.equal(airRow({ items, local, pressed: 'E:\\Music\\e.flac', playing: 'E:\\Music\\d.flac' }), 4);
    assert.equal(airRow({ items, local, pressed: 'E:\\Music\\x.flac', playing: 'E:\\Music\\d.flac' }), -1);
});

test('a press given up (something else put on since) is not green', () => {
    const local = new Map([[3, { path: 'E:\\Music\\d.flac' }]]);
    const jobs = new Map([[items[4], { play: true, state: 'running', playFrom: '' }]]);
    assert.equal(airRow({ items, local, pressRow: 4, jobOf: t => jobs.get(t) || null, status: { state: 'playing', trackId: 4 }, playing: 'E:\\Music\\d.flac' }), 3);
    assert.equal(airRow({ items: [] }), -1);
    assert.ok(sameFile('E:/A/b.flac', 'e:\\a\\B.flac'));
});
