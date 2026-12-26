import { test } from 'node:test';
import assert from 'node:assert/strict';
import { arrow, aggregate, lastText, hoursText, hiResShare, byDay, playsText } from '../src/js/medialib/top-model.js';

test('arrows like a chart', () => {
    assert.deepEqual(arrow(1, 3), { cls: 'up', text: '▲2' });
    assert.deepEqual(arrow(3, 2), { cls: 'down', text: '▼1' });
    assert.deepEqual(arrow(2, 2), { cls: 'same', text: '=' });
    assert.deepEqual(arrow(4, null), { cls: 'new', text: 'NEW' });
});

const tr = [
    { path: 'a', album: 'DSOTM', albumId: 'x', albumArtist: 'Pink Floyd', plays: 5, last: 10, hiRes: true },
    { path: 'b', album: 'DSOTM', albumId: 'x', albumArtist: 'Pink Floyd', plays: 4, last: 20 },
    { path: 'c', album: 'RAM', albumId: 'y', albumArtist: 'Daft Punk', plays: 7, last: 5, tag: 'DSD64' },
];

test('albums and artists sum their tracks', () => {
    const al = aggregate(tr, 'albums');
    assert.deepEqual(al.map(a => [a.title, a.plays, a.rank]), [['DSOTM', 9, 1], ['RAM', 7, 2]]);
    const ar = aggregate(tr, 'artists');
    assert.deepEqual(ar.map(a => [a.title, a.plays, a.sub]), [['Pink Floyd', 9, '2 tracks'], ['Daft Punk', 7, '1 track']]);
});

test('texts', () => {
    const now = new Date(2026, 11, 8, 12).getTime() / 1000;
    assert.equal(lastText(now - 3600, now), 'today');
    assert.equal(lastText(now - 86400, now), 'yesterday');
    assert.equal(lastText(now - 3 * 86400, now), '3 days ago');
    assert.equal(lastText(now - 10 * 86400, now), 'last week');
    assert.equal(lastText(0, now), '');
    assert.equal(hoursText(41 * 3600), '41 h');
    assert.equal(hoursText(3 * 3600 + 1200), '3 h 20 min');
    assert.equal(hoursText(35 * 60), '35 min');
    assert.equal(hoursText(10), '—');
    assert.equal(hiResShare(tr), '75 %');
    assert.equal(playsText(1), '1 play');
});

test('recently added by day', () => {
    const now = new Date(2026, 11, 8, 12).getTime() / 1000;
    const g = byDay([{ added: now - 60 }, { added: now - 3600 }, { added: now - 86400 }, { added: now - 3 * 86400 }, { added: now - 40 * 86400 }], now);
    assert.deepEqual(g.map(x => [x.label, x.tracks.length]), [['Today', 2], ['Yesterday', 1], ['This week', 1], ['Earlier', 1]]);
});
