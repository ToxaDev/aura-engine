// The interface pack in the page: the version line, and when the update
// dialog offers an interface update and in which words.
// Run with:  node --test "desktop-app/tests/**/*.test.mjs"
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { versionLabel, uiOffer, uiSkipKey, uiOfferTexts, autoStep, onAir, IN_USE_MS, LONG_TRACK_S } from '../src/js/ui-pack.js';

const check = (over = {}) => ({
    enabled: true, available: false, current: '1.6.2', tag: 'v1.6.2', ui_current: 0,
    ui_pack: { patch: 1, notes: '- Fixed: the scale.', label: '1.6.2 · UI 1' }, ...over,
});

test('the version reads as the bare number, an interface update served or not', () => {
    assert.equal(versionLabel('1.6.2', 0), '1.6.2');
    assert.equal(versionLabel('1.6.2', 1), '1.6.2');
    assert.equal(versionLabel('1.6.2', 12), '1.6.2');
});

test('an interface update is offered only without an app update, and only a newer one', () => {
    assert.deepEqual(uiOffer(check()), { patch: 1, notes: '- Fixed: the scale.', version: '1.6.2' });
    assert.equal(uiOffer(check({ available: true })), null, 'an app update wins');
    assert.equal(uiOffer(check({ enabled: false })), null);
    assert.equal(uiOffer(check({ ui_pack: null })), null);
    assert.equal(uiOffer(check({ ui_current: 1 })), null, 'the one served now');
    assert.equal(uiOffer(check({ ui_current: 2 })), null, 'an older one');
    assert.equal(uiOffer(check({ ui_current: 1, ui_pack: { patch: 2, notes: '' } })).patch, 2);
    assert.equal(uiOffer(null), null);
});

test('the dialog says it in its own words, and Skip remembers this update only', () => {
    const o = uiOffer(check());
    const t = uiOfferTexts(o);
    assert.equal(t.badge, 'Interface update 1 for 1.6.2 is available — click to update');
    assert.equal(t.title, 'Interface update available');
    assert.equal(t.line, 'Interface update 1 for Aura Engine 1.6.2 is ready to install. Only the interface changes; the music plays on.');
    assert.equal(t.skip, 'Skip this update');
    assert.equal(uiSkipKey(o), 'ui:v1.6.2-p1');
    assert.notEqual(uiSkipKey(o), 'v1.6.2', 'skipping it never skips the app release');
});

test('the update dialog installs an interface update with its own command, and shows notes as text', () => {
    const src = readFileSync(new URL('../src/js/update.js', import.meta.url), 'utf8');
    assert.match(src, /invoke\(_ui \? 'ui_pack_install' : 'update_install'\)/);
    const notes = src.slice(src.indexOf('function renderUiNotes'));
    assert.match(notes.slice(0, notes.indexOf('\n}')), /textContent/);
    assert.doesNotMatch(notes.slice(0, notes.indexOf('\n}')), /innerHTML/);
});

test('an interface update goes in at once, at a song\'s end, or after a countdown', () => {
    const quiet = onAir({ state: 'paused', trackId: 1 });
    const song = (id, at, prev) => onAir({ state: 'playing', trackId: id, positionS: at, durationS: 200 }, prev);
    const d = (over = {}) => autoStep({ on: true, skipped: false, idleMs: IN_USE_MS, converting: false, dialog: false, full: false, air: quiet, before: null, ...over });
    assert.equal(d(), 'now', 'nothing plays');
    assert.equal(d({ idleMs: 0 }), 'wait', 'not under the hands');
    for (const no of [{ on: false }, { skipped: true }, { converting: true }, { dialog: true }, { full: true }]) assert.equal(d(no), 'wait');

    const a = song(1, 50), b = song(1, 51, a), c = song(2, 0.5, b);
    assert.equal(d({ air: a }), 'wait', 'the first look knows no song before');
    assert.equal(d({ air: b, before: a }), 'wait', 'the song goes on');
    assert.equal(d({ air: c, before: b }), 'now', 'the next one started');
    assert.equal(d({ air: c, before: b, idleMs: 0 }), 'ask', 'the window in use');
    const end = song(1, 199, b), again = song(1, 0.3, end);
    assert.equal(d({ air: again, before: end }), 'now', 'repeat one');
    assert.equal(d({ air: song(1, 2, a), before: a }), 'wait', 'a seek back is no end');

    assert.equal(d({ air: onAir({ state: 'playing', radio: { url: 'x' } }) }), 'ask');
    assert.equal(d({ air: onAir({ state: 'playing', input: { listening: true } }) }), 'ask');
    assert.equal(d({ air: onAir({ state: 'playing', trackId: 1, durationS: LONG_TRACK_S + 1 }) }), 'ask', 'a long mix');
});
