// The holiday head's season: 21 December to 6 January, every year, by the local date.
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const src = readFileSync(new URL('../src/js/head-snow.js', import.meta.url), 'utf8');
const at = src.indexOf('export function snowSeason');
const body = src.slice(at, src.indexOf('\n}', at) + 2).replace('export ', '');
const snowSeason = new Function('forced', `${body}; return snowSeason;`)(() => null);

test('the garland hangs from 21 December to 6 January, in any year', () => {
    for (const y of [2026, 2027, 2031]) {
        assert.equal(snowSeason(new Date(y, 11, 20, 23, 59)), false);
        assert.equal(snowSeason(new Date(y, 11, 21, 0, 0)), true);
        assert.equal(snowSeason(new Date(y, 11, 31, 23, 59)), true);
        assert.equal(snowSeason(new Date(y + 1, 0, 1)), true);
        assert.equal(snowSeason(new Date(y + 1, 0, 6, 23, 59)), true);
        assert.equal(snowSeason(new Date(y + 1, 0, 7, 0, 0)), false);
        assert.equal(snowSeason(new Date(y, 6, 1)), false);
    }
});
