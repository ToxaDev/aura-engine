import test from 'node:test';
import assert from 'node:assert/strict';
import { askOf } from '../src/js/medialib/discovery-lastfm.js';

test('a genre asked in one country carries it; in all countries none', () => {
    const at = { mode: 'chart', scope: 'genre', kind: 'tracks', tag: 'rap' };
    assert.equal(askOf(at).params.country, undefined);
    assert.equal(askOf({ ...at, genreCountry: 'France' }).params.country, 'France');
    assert.equal(askOf({ ...at, kind: 'artists', genreCountry: 'France' }).params.country, 'France');
});
