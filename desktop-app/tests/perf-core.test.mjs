// The load badge and the load window: what the numbers read, which second the
// pointer is on, where the app was playing or converting.
import test from 'node:test';
import assert from 'node:assert/strict';

import {
    PERF_TIPS, loadText, loadText1, nearestIndex, stretches, scaleTop, clockText, pushCapped,
    ramText, ramScaleTop, gbAxisText,
} from '../src/js/perf-core.js';

test('the badge shows whole numbers, no sign', () => {
    assert.equal(loadText(12.3), '12');
    assert.equal(loadText(12.5), '13');
    assert.equal(loadText(0), '0');
    assert.equal(loadText(0.4), '0');
    assert.equal(loadText(100), '100');
    // Out of range is held to 0–100.
    assert.equal(loadText(140), '100');
    assert.equal(loadText(-3), '0');
    // Before the first second: a dash.
    assert.equal(loadText(undefined), '–');
    assert.equal(loadText(NaN), '–');
    assert.equal(loadText('7'), '–');
    assert.ok(!loadText(55).includes('%'));
});

test('the window reads to a tenth', () => {
    assert.equal(loadText1(3.14), '3.1');
    assert.equal(loadText1(0), '0.0');
    assert.equal(loadText1(101), '100.0');
    assert.equal(loadText1(null), '–');
});

test('the tips say what each part measures', () => {
    assert.match(PERF_TIPS.cpu, /all cores/);
    assert.match(PERF_TIPS.gpu, /video card/);
    assert.match(PERF_TIPS.gpu, /0 when the card is not used/);
});

const at = (...ts) => ts.map(t => ({ t, cpu: 0, gpu: 0 }));

test('the pointer finds the nearest second', () => {
    const s = at(1000, 2000, 3000, 5000);
    assert.equal(nearestIndex(s, 0), 0);
    assert.equal(nearestIndex(s, 1400), 0);
    assert.equal(nearestIndex(s, 1600), 1);
    assert.equal(nearestIndex(s, 2500), 1, 'a tie goes to the earlier');
    assert.equal(nearestIndex(s, 3900), 2);
    assert.equal(nearestIndex(s, 4100), 3);
    assert.equal(nearestIndex(s, 99999), 3);
    assert.equal(nearestIndex([], 1000), -1);
    assert.equal(nearestIndex(at(7), 1), 0);
});

test('the pointer lookup is a search, not a walk', () => {
    const s = Array.from({ length: 3600 }, (_, i) => ({ t: 1e12 + i * 1000 }));
    for (const i of [0, 1, 1799, 3598, 3599]) {
        assert.equal(nearestIndex(s, s[i].t + 300), i);
    }
});

test('playing and converting become stretches', () => {
    const s = [
        { t: 1000, play: false }, { t: 2000, play: true }, { t: 3000, play: true },
        { t: 4000, play: false }, { t: 5000, play: true },
    ];
    assert.deepEqual(stretches(s, 'play'), [{ t0: 1000, t1: 3000 }, { t0: 4000, t1: 5000 }]);
    assert.deepEqual(stretches(s, 'conv'), []);
    assert.deepEqual(stretches([], 'play'), []);
});

test('a gap in the seconds (the machine slept) ends a stretch', () => {
    const s = [{ t: 1000, play: true }, { t: 2000, play: true }, { t: 60000, play: true }, { t: 61000, play: true }];
    assert.deepEqual(stretches(s, 'play'), [{ t0: 0, t1: 2000 }, { t0: 59000, t1: 61000 }]);
});

test('the scale tops at a round number', () => {
    assert.equal(scaleTop(0), 5);
    assert.equal(scaleTop(4.9), 5);
    assert.equal(scaleTop(5.1), 10);
    assert.equal(scaleTop(18), 20);
    assert.equal(scaleTop(24), 25);
    assert.equal(scaleTop(26), 50);
    assert.equal(scaleTop(99), 100);
    assert.equal(scaleTop(250), 100);
    assert.equal(scaleTop(NaN), 5);
});

test('the clock reads HH:MM:SS', () => {
    const d = new Date(2026, 9, 19, 7, 5, 9);
    assert.equal(clockText(d.getTime()), '07:05:09');
});

test('the history keeps the newest', () => {
    const a = [];
    for (let i = 0; i < 10; i++) pushCapped(a, i, 4);
    assert.deepEqual(a, [6, 7, 8, 9]);
});

test('memory reads in MB under a gigabyte, in GB to a tenth above', () => {
    assert.equal(ramText(640), '640 MB');
    assert.equal(ramText(999.6), '1000 MB');
    assert.equal(ramText(1000), '1.0 GB');
    assert.equal(ramText(1229), '1.2 GB');
    assert.equal(ramText(16 * 1024), '16.0 GB');
    // Not read yet, or not readable: a dash.
    assert.equal(ramText(0), '–');
    assert.equal(ramText(undefined), '–');
    assert.equal(ramText(NaN), '–');
    assert.ok(PERF_TIPS.ram.includes('working set'));
});

test('the memory scale is a round number of GB, capped by the machine', () => {
    assert.equal(ramScaleTop(0), 512);
    assert.equal(ramScaleTop(300), 512);
    assert.equal(ramScaleTop(512), 512);
    assert.equal(ramScaleTop(700), 1024);
    assert.equal(ramScaleTop(5000), 8192);
    // An 8 GB machine (as the system reports it): the top is all of it, not 8192.
    assert.equal(ramScaleTop(5000, 7900), 7900);
    // A value above the reported total (should not happen) still fits.
    assert.equal(ramScaleTop(8000, 7900), 8000);
    // A big machine does not flatten a small line.
    assert.equal(ramScaleTop(900, 65536), 1024);
    assert.equal(ramScaleTop(NaN, 8192), 512);
});

test('the memory scale labels are GB', () => {
    assert.equal(gbAxisText(0), '0');
    assert.equal(gbAxisText(256), '0.25');
    assert.equal(gbAxisText(512), '0.5');
    assert.equal(gbAxisText(1024), '1');
    assert.equal(gbAxisText(3950), '3.9');
    assert.equal(gbAxisText(7900), '7.7');
    assert.equal(gbAxisText(16384), '16');
});

import { netText, netText1, netScaleTop, portLight, linkTip } from "../src/js/perf-core.js";
test('Soulseek speeds: the badge short, the window in MB/s, the scale 1-2-5', () => {
    assert.equal(netText(0), 'idle');
    assert.equal(netText(320_000), '320K');
    assert.equal(netText(1_430_000), '1.4M');
    assert.equal(netText(12_600_000), '13M');
    assert.equal(netText1(1_430_000), '1.4 MB/s');
    assert.equal(netScaleTop(0), 1e6);
    assert.equal(netScaleTop(1.5e6), 2e6);
    assert.equal(netScaleTop(3e6), 5e6);
    assert.equal(netScaleTop(6e6), 1e7);
});

test('the port light: green once open, amber while forwarded or asked, red when shut, grey when idle', () => {
    assert.equal(portLight('open'), 'open');
    assert.equal(portLight('mapped'), 'maybe');
    assert.equal(portLight('checking'), 'maybe');
    for (const p of ['closed', 'nat', 'taken', 'error']) assert.equal(portLight(p), 'shut');
    for (const p of ['idle', 'off', undefined]) assert.equal(portLight(p), 'off');
});

test('the port tip says the state, how, where, what to do, and both counts', () => {
    const open = linkTip({ running: true, port: 'open', via: 'UPnP', externalIp: '1.2.3.4', listenPort: 50300, incoming: 4, outgoing: 12 });
    assert.match(open, /Port open/);
    assert.match(open, /UPnP/);
    assert.match(open, /1\.2\.3\.4:50300/);
    assert.match(open, /↑ 12/);
    assert.match(open, /↓ 4/);
    assert.doesNotMatch(open, /To open it/);
    const shut = linkTip({ running: true, port: 'closed', listenPort: 50300, incoming: 0, outgoing: 7 });
    assert.match(shut, /closed/);
    assert.match(shut, /forward TCP port 50300/);
    assert.match(linkTip({ running: true, port: 'open', via: 'manual', listenPort: 50300, incoming: 2, outgoing: 1 }), /by hand/);
    assert.match(linkTip({ running: false }), /not running/);
    assert.match(linkTip({ running: true, port: 'mapped', via: 'UPnP', listenPort: 50300, incoming: null }), /not available/);
});

// Soulseek's connections over time: the badge's history and the window's tip.
import {
    LINK_KEEP_MS, LINK_KEEP_MAX, linkSample, trimLinks, parseLinks, stringifyLinks, appendLink,
    linkHoverTip, countScaleTop,
} from '../src/js/perf-core.js';

test('a look at Soulseek becomes a sample only while it runs', () => {
    assert.equal(linkSample(null, 1000), null);
    assert.equal(linkSample({ running: false, incoming: 3 }, 1000), null);
    assert.deepEqual(linkSample({ running: true, incoming: 4, outgoing: 120, port: 'open' }, 1000),
        { t: 1000, in: 4, out: 120, port: 'open' });
    // Counts the system cannot give read 0, never NaN.
    assert.deepEqual(linkSample({ running: true, incoming: null, outgoing: undefined }, 5),
        { t: 5, in: 0, out: 0, port: '' });
});

test('the history keeps the last half hour, oldest first, at most the cap', () => {
    const now = 10 * LINK_KEEP_MS;
    const list = [
        { t: now - LINK_KEEP_MS - 1, in: 1, out: 1 },
        { t: now - 1000, in: 3, out: 3 },
        { t: now - 5000, in: 2, out: 2 },
        null,
        { t: NaN, in: 9, out: 9 },
    ];
    assert.deepEqual(trimLinks(list, now).map(s => s.in), [2, 3]);
    const many = Array.from({ length: LINK_KEEP_MAX + 50 }, (_, i) => ({ t: now - i, in: i, out: 0 }));
    const kept = trimLinks(many, now);
    assert.equal(kept.length, LINK_KEEP_MAX);
    assert.equal(kept[kept.length - 1].t, now);
    assert.deepEqual(trimLinks('nonsense', now), []);
});

test('the stored history reads back what was written, and nonsense as nothing', () => {
    const list = [{ t: 1, in: 2, out: 3, port: 'open' }, { t: 6, in: 0, out: 7, port: '' }];
    assert.deepEqual(parseLinks(stringifyLinks(list)), list);
    assert.deepEqual(parseLinks(null), []);
    assert.deepEqual(parseLinks('{oops'), []);
    assert.deepEqual(parseLinks('{"a":1}'), []);
    assert.deepEqual(parseLinks('[[1,2,3,"nat"],["x"],5]'), [{ t: 1, in: 2, out: 3, port: 'nat' }]);
});

test('a new look is appended, an old or repeated one is not, and the old fall off', () => {
    const now = 100 * LINK_KEEP_MS;
    let raw = appendLink(null, { t: now - LINK_KEEP_MS - 10, in: 1, out: 1, port: '' }, now - LINK_KEEP_MS);
    assert.equal(parseLinks(raw).length, 1);
    raw = appendLink(raw, { t: now, in: 5, out: 9, port: 'open' }, now);
    assert.deepEqual(parseLinks(raw), [{ t: now, in: 5, out: 9, port: 'open' }]);
    raw = appendLink(raw, { t: now, in: 6, out: 6, port: 'open' }, now);
    assert.equal(parseLinks(raw).length, 1);
    // Half an hour at one look every 5 s stays small.
    let big = null;
    for (let i = 0; i < 360; i++) big = appendLink(big, { t: now + i * 5000, in: 1234, out: 2345, port: 'mapped' }, now + i * 5000);
    assert.ok(big.length < 20_000, `stored ${big.length} chars`);
});

test('the Connections tip gives the time, both counts, the speed and what they mean', () => {
    const s = { t: new Date(2026, 11, 11, 9, 5, 7).getTime(), in: 12, out: 340 };
    const tip = linkHoverTip(s, 1.5e6).split('\n');
    assert.equal(tip[0], '09:05:07');
    assert.equal(tip[1], '↓ 12 incoming · ↑ 340 outgoing');
    assert.equal(tip[2], 'Download: 1.5 MB/s');
    assert.match(tip.join('\n'), /Incoming: other Soulseek users/);
    assert.match(tip.join('\n'), /Outgoing/);
    assert.match(tip.join('\n'), /router/);
    // No speed known: no speed line.
    assert.ok(!linkHoverTip(s).includes('Download'));
    assert.equal(linkHoverTip(null), '');
});

test('the Connections scale tops at 5, 10, 20, 50, 100 …', () => {
    assert.equal(countScaleTop(0), 5);
    assert.equal(countScaleTop(5), 5);
    assert.equal(countScaleTop(6), 10);
    assert.equal(countScaleTop(11), 20);
    assert.equal(countScaleTop(21), 50);
    assert.equal(countScaleTop(400), 500);
    assert.equal(countScaleTop(3000), 5000);
    assert.equal(countScaleTop(NaN), 5);
});
