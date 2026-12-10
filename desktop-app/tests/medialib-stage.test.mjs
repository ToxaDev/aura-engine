// The library's Soundstage page: its reckoning apart from the page
// (js/medialib/stage-auto.js) — the objects' order with the drum group, the
// automatic placement, the closed kit moved as one, the record left as it is.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { objectsOf, autoPlace, engineParams, defaultObj, STYLES } from '../src/js/medialib/stage-auto.js';
import { TOOLS } from '../src/js/medialib/model.js';

const bands = k => Array.from({ length: 24 }, (_, i) => (i === k ? 1 : 0.1));
const obj = (id, extra = {}) => ({ id, label: id, rmsDb: -8, active: 0.8, transient: 0.3, centroid: 900, crestDb: 12, pan: 0, bands: bands(3), ...extra });

function info({ kit = false, stereo = false } = {}) {
    const objects = [obj('vocals', { bands: bands(8), transient: 0.2 })];
    if (kit) {
        for (const k of ['kick', 'snare', 'toms', 'hh', 'ride', 'crash', 'drums_rest']) objects.push(obj(k, { group: 'drums', pan: stereo && k === 'hh' ? -0.4 : 0 }));
        objects.push(obj('drums', { isGroup: true, transient: 0.9 }));
    } else objects.push(obj('drums', { transient: 0.9 }));
    objects.push(obj('bass', { bands: bands(1) }), obj('guitar', { bands: bands(6), pan: stereo ? 0.5 : 0 }),
        obj('piano', { bands: bands(6), transient: 0.5 }), obj('other', { rmsDb: -45, active: 0.01 }), obj('rest', { rmsDb: -20 }));
    return { objects, bpm: 120, duration: 200, stereo };
}

test('Soundstage stands above the Visualizer, which stays last', () => {
    assert.equal(TOOLS.at(-1), 'visualizer');
    assert.ok(TOOLS.indexOf('soundstage') === TOOLS.length - 2);
});

test('the drum group comes after the voice, its pieces under it', () => {
    const o = objectsOf(info({ kit: true }));
    assert.deepEqual(o.list.slice(0, 3).map(x => x.id), ['vocals', 'drums', 'kick']);
    assert.ok(o.kit);
    assert.ok(!objectsOf(info()).kit);
});

test('a style places the anchors in the middle and the parts on both sides', () => {
    const a = autoPlace(info(), 'modern');
    assert.equal(a.objects.vocals.pan, 0);
    assert.equal(a.objects.bass.pan, 0);
    assert.ok(a.objects.guitar.pan * a.objects.piano.pan < 0, 'two overlapping parts on opposite sides');
    assert.ok(a.objects.other.depth > 0.9, 'an all but empty part is parked at the back');
    assert.ok(Math.abs(a.global.delayMs - 375) < 1, 'a dotted eighth at 120 BPM');
    const m = autoPlace(info(), 'modern', 1);
    assert.equal(m.objects.guitar.pan, -a.objects.guitar.pan);
});

test('As recorded leaves a stereo record where it is', () => {
    const a = autoPlace(info({ stereo: true }), 'asis');
    assert.equal(a.objects.guitar.pan, 0.5);
    assert.deepEqual(a.objects.vocals, defaultObj(0));
    assert.ok(STYLES.asis);
});

test('a closed kit moves as one, each piece from where the record had it', () => {
    const inf = info({ kit: true, stereo: true });
    const a = autoPlace(inf, 'asis');
    const scene = { objects: a.objects, global: a.global, drumsOpen: false };
    scene.objects.drums.pan = 0.2;
    const p = engineParams(scene, inf);
    const ids = p.objects.map(o => o.id);
    assert.ok(!ids.includes('drums'), 'the group is no object of the engine’s');
    assert.ok(ids.includes('kick') && ids.includes('drums_rest'));
    const by = Object.fromEntries(p.objects.map(o => [o.id, o]));
    assert.ok(Math.abs(by.hh.pan - (-0.2)) < 1e-9);
    assert.ok(Math.abs(by.kick.pan - 0.2) < 1e-9);
    // opened: each piece its own
    scene.drumsOpen = true;
    scene.objects.hh.pan = -0.9;
    const q = Object.fromEntries(engineParams(scene, inf).objects.map(o => [o.id, o]));
    assert.equal(q.hh.pan, -0.9);
});
