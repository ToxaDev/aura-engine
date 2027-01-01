// The analyzer's chain strip shows its chips as the player shows its badges:
// the same order (DSP_CHAIN) and the same hues (dsprack.css).
//
// Run with:  node --test "desktop-app/tests/**/*.test.mjs"

import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { DSP_CHAIN, FEAT, chainChips } from '../src/js/dsp-chain.js';

const css = name => readFileSync(new URL(`../src/css/${name}`, import.meta.url), 'utf8');
const hues = text => Object.fromEntries([...text.matchAll(/--lab-([a-z]+):\s*(#[0-9a-f]+)/gi)].map(m => [m[1], m[2].toLowerCase()]));

test('stages come in chain order, whatever order the line names them in', () => {
    const chips = chainChips('FILE·30M·XTC·EQ·αHP·HP·SUB15·CUE·ISP·DC');
    assert.deepEqual(chips.map(c => c.text), ['DC', 'ISP', 'SUB15', 'HP', 'αHP', 'CUE', 'XTC', 'EQ', '30M', 'FILE']);
});

test('each stage carries its own hue; αHP is not the fallback blue', () => {
    const by = Object.fromEntries(chainChips('αHP·HP·CUE·EQ·TFS').map(c => [c.text, c.hue]));
    assert.deepEqual(by, { 'αHP': 'ahp', HP: 'hp', CUE: 'cue', EQ: 'eq', TFS: 'tfs' });
});

test('the filter size, FILE and BIT-PERFECT are neutral', () => {
    for (const c of chainChips('FILE·Auto·BIT-PERFECT')) assert.equal(c.hue, null, c.text);
    assert.deepEqual(chainChips(''), []);
    assert.deepEqual(chainChips(null), []);
});

test('every stage of the chain has a hue in both stylesheets, the same in each', () => {
    const rack = hues(css('dsprack.css')), an = hues(css('analytics.css'));
    for (const id of DSP_CHAIN) {
        const { hue, tok } = FEAT.find(f => f.id === id);
        assert.ok(rack[hue], `dsprack.css has no --lab-${hue} (${tok})`);
        assert.equal(an[hue], rack[hue], `analytics.css --lab-${hue} (${tok})`);
    }
});

test('TFS is not a stage of the rack any more; a file made with it still shows its chip', () => {
    assert.ok(!DSP_CHAIN.includes('convLabTfs'));
    assert.deepEqual(chainChips('30M·TFS·ISP').map(c => c.text), ['ISP', 'TFS', '30M']);
});
