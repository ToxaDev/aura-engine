// The load badge's numbers: the processor and the card averaged over a few
// seconds, so that background work in bursts does not make them jump.
import test from 'node:test';
import assert from 'node:assert/strict';
import { BADGE_AVG_S, mean } from '../src/js/perf-badge.js';

test('the badge averages the processor and the card over three seconds', () => {
    assert.equal(BADGE_AVG_S, 3);
    const s = [{ cpu: 2, gpu: 0 }, { cpu: 38, gpu: 6 }, { cpu: 20, gpu: 3 }];
    assert.equal(mean(s, 'cpu'), 20);
    assert.equal(mean(s, 'gpu'), 3);
});

test('no samples or a missing value read 0, not NaN', () => {
    assert.equal(mean([], 'cpu'), 0);
    assert.equal(mean([{ cpu: 4 }, {}], 'cpu'), 2);
});

test('each look while Soulseek runs goes into the connection history', async () => {
    const { rememberLink } = await import('../src/js/perf-badge.js');
    const { LINK_HISTORY_KEY, parseLinks } = await import('../src/js/perf-core.js');
    const m = new Map();
    const store = { getItem: k => m.get(k) ?? null, setItem: (k, v) => m.set(k, v) };
    rememberLink({ running: false, incoming: 1, outgoing: 1 }, store, 1000);
    assert.equal(m.size, 0);
    rememberLink({ running: true, incoming: 2, outgoing: 30, port: 'open' }, store, 1000);
    rememberLink({ running: true, incoming: 0, outgoing: 31, port: 'open' }, store, 6000);
    assert.deepEqual(parseLinks(m.get(LINK_HISTORY_KEY)).map(s => [s.in, s.out]), [[2, 30], [0, 31]]);
    // A store that throws (full) is no trouble.
    rememberLink({ running: true, incoming: 1 }, { getItem: () => null, setItem: () => { throw new Error('full'); } }, 1);
});
