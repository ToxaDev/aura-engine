import test from 'node:test';
import assert from 'node:assert/strict';
import { createLastList, sameList, carryLocal } from '../src/js/medialib/last-list.js';

const t = (name, artist = 'A') => ({ name, artist });
const store = () => { const m = new Map(); return { get: async k => m.get(k) ?? null, set: (k, v) => m.set(k, structuredClone(v)) }; };

test('the list last seen comes back with what the library has of it', async () => {
    const l = createLastList(store());
    l.keep('rock', { items: [t('One'), t('Two')], page: 1, pages: 3, extra: null, local: new Map([[0, { path: 'C:/a.flac' }], [1, null]]) });
    const s = await l.get('rock');
    assert.equal(s.items.length, 2);
    assert.equal(s.local.get(0).path, 'C:/a.flac');
    assert.ok(s.local.has(1), 'known not to be in the library');
    assert.equal(await l.get('jazz'), null, 'another list is not drawn in its place');
});

test('an empty list is not kept, and a cache that fails gives none', async () => {
    const l = createLastList(store());
    l.keep('rock', { items: [], local: new Map() });
    assert.equal(await l.get('rock'), null);
    assert.equal(await createLastList({ get: () => Promise.reject(new Error('x')), set() {} }).get('rock'), null);
});

test('the same rows come anew are not drawn again', () => {
    const drawn = [t('One'), t('Two'), t('Three')];
    assert.ok(sameList(drawn, [t('One'), t('Two')]), 'more pages stand below');
    assert.ok(!sameList(drawn, [t('Two'), t('One')]));
    assert.ok(!sameList(drawn, []));
});

test('what is known of a song goes with it to its new place', () => {
    const m = carryLocal([t('One'), t('Two')], new Map([[0, { path: 'a' }], [1, null]]), [t('New'), t('Two'), t('One')]);
    assert.ok(!m.has(0));
    assert.equal(m.get(1), null);
    assert.equal(m.get(2).path, 'a');
});
