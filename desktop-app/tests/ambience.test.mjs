// Original Ambience, page side: the strength on the button, and what of it
// reaches the player, the converter and a record's signature.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import './en-locale.mjs';

const els = { convAmbStrength: { value: '0' }, convLabAmbience: { checked: false } };
globalThis.document ??= { getElementById: id => els[id] ?? null, addEventListener() {}, querySelectorAll: () => [], querySelector: () => null };
globalThis.localStorage ??= { getItem: () => null, setItem() {} };
globalThis.window ??= { addEventListener() {} };
const { ambStepOf, ambStep, ambName, ambienceNow, ambienceSig } = await import('../src/js/ambience.js');
const { ambPlaces, ambAt, chainBadgesHtml } = await import('../src/js/dsprack.js');
const { FEAT_BY_ID, DSP_CHAIN, chainChips } = await import('../src/js/dsp-chain.js');
const { normTok } = await import('../src/js/arming.js');
const src = f => readFileSync(new URL(`../src/${f}`, import.meta.url), 'utf8');

test('anything but a step is Normal', () => {
    assert.deepEqual([-1, '1', 0, undefined, 'x', 2, 0.5, null].map(ambStepOf), [-1, 1, 0, 0, 0, 0, 0, 0]);
    assert.deepEqual([-1, 0, 1].map(ambName), ['Minimal', 'Normal', 'Strong']);
});

test('off: nothing in the signature, null to the engine, the slider keeps its place', () => {
    els.convAmbStrength.value = '1';
    assert.equal(ambStep(), 1);
    assert.equal(ambienceNow(), null);
    assert.deepEqual(ambienceSig(), {});
    els.convLabAmbience.checked = true;
    assert.equal(ambienceNow(), 1);
    assert.deepEqual(ambienceSig(), { ambience: 1 });
    els.convAmbStrength.value = '0';
    assert.deepEqual(ambienceSig(), { ambience: 0 }, 'Normal is said too: on is not off');
});

test('the slider: three whole-pixel steps, the thumb on its tick, the pointer snaps', () => {
    for (const w of [54, 55, 101]) for (const step of [-1, 0, 1]) {
        const p = ambPlaces(w, step);
        assert.ok(Number.isInteger(p.thumb) && p.ticks.every(Number.isInteger));
        assert.equal(p.thumb + 5, p.ticks[step + 1] + 1);
    }
    assert.deepEqual([0, 30, 37, 60, 64, 500].map(x => ambAt(x, 10, 54)), [-1, 0, 0, 1, 1, 1]);
});

test('it stands right before CUE and its token reads with and without a strength', () => {
    assert.equal(DSP_CHAIN.indexOf('convLabAmbience'), DSP_CHAIN.indexOf('convLabCue') - 1);
    assert.equal(FEAT_BY_ID.convLabAmbience.tok, 'AMB');
    const chips = chainChips('ISP·AMB+1·CUE·30M');
    assert.deepEqual(chips.map(c => [c.text, c.hue]).slice(1, 3), [['AMB+1', 'amb'], ['CUE', 'cue']]);
    assert.deepEqual(['AMB', 'AMB-1', 'AMB+1', 'AMB-L'].map(normTok), ['AMB', 'AMB', 'AMB', 'AMB-L']);
});

test('a queue row: waiting, its badge says the strength its batch started with; done, what the engine did', () => {
    const row = (more) => chainBadgesHtml({ rack: ['convLabAmbience', 'convLabCue'], ...more });
    els.convAmbStrength.value = '-1';
    assert.match(row({ sig: '{"ambience":1}' }), /data-lab-why="Strong\. Enabled[^"]*" data-lab-tok="AMB" data-lab-name="Original Ambience"/);
    assert.match(row({}), /data-lab-why="Minimal\. Enabled/);
    assert.match(row({ sig: '{"ambience":1}', labChain: [['AMB', 1, 'Strong: said by the engine']] }), /class="cb fired"[^>]*--lab-amb[^>]*data-lab-why="Strong: said by the engine"/);
    assert.doesNotMatch(chainBadgesHtml({ rack: ['convLabCue'] }), /AMB/);
});

test('a version in Conversions names its stages, the strength too', () => {
    const src_ = src('js/medialib/conversions.js');
    const tip = new Function('chainChips', 'ambName', src_.match(/const stagesTip = [\s\S]*?;\r?\n/)[0] + 'return stagesTip;')(chainChips, ambName);
    assert.equal(tip({ stages: ['ISP', 'AMB+1', 'CUE'] }), `${FEAT_BY_ID.convLabIsp.name}, Original Ambience: Strong, Cue Consistency`);
    assert.match(tip({ stages: ['AMB'] }), /: Normal$/);
    assert.match(tip({ stages: ['AMB-1'] }), /: Minimal$/);
});

test('the slider never switches the unit, and the word Recovery is nowhere', () => {
    const rack = src('js/dsprack.js');
    const set = rack.slice(rack.indexOf('function setAmbStep'), rack.indexOf('const ambUnitHtml'));
    assert.doesNotMatch(set, /toggle|checked/);
    for (const f of ['js/dsprack.js', 'js/ambience.js', 'locales/en.js']) {
        const lines = src(f).split('\n').filter(l => /ambience/i.test(l));
        assert.ok(lines.length && !lines.some(l => /recovery/i.test(l)), f);
    }
});

// The rack in units (Anton 1.01.2027): one height for every stage, HP two and the gap.
test('every stage is 1U high, HP 2U and the gap; the Library window has its own U', async () => {
    const { readFileSync } = await import('node:fs');
    const css = (n) => readFileSync(new URL(`../src/css/${n}.css`, import.meta.url), 'utf8');
    const rack = css('dsprack'), wide = css('landscape');
    assert.match(rack, /--u: 24px; --ug: 2px;/);
    assert.match(wide, /\.ls-sound \.lab-field \{ --u: 40px; --ug: 4px; --set-w: 50px; \}/);
    assert.match(rack, /\.lab-row > \.lab-badge \{[^}]*height: var\(--u\);[^}]*\}/);
    assert.match(rack, /height: calc\(2 \* var\(--u\) \+ var\(--ug\)\)/);
    // The badge in the analyzer is the same colour.
    const hue = (s) => s.match(/--lab-amb:\s*(#[0-9a-f]{6})/)[1];
    assert.equal(hue(rack), hue(css('analytics')));
});

test('the step\'s box is as wide as its longest name, and the Cue picture stays off the top edge', async () => {
    const { ambNameWidth } = await import('../src/js/dsprack.js');
    assert.equal(ambNameWidth(['Minimal', 'Normal', 'Strong']), 7);
    assert.equal(ambNameWidth(['最小', '標準', '強']), 3.2);
    const { stageTexture } = await import('../src/js/unit-texture.js');
    const tops = [...stageTexture().matchAll(/ (\d+)v-(\d+)"/g)].map(m => m[1] - m[2]);
    assert.equal(tops.length, 16);
    assert.ok(Math.min(...tops) >= 6, 'every column ends under the edge');
    assert.match(stageTexture(), /xMidYMax meet/);
});
