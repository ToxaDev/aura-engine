import test from 'node:test';
import assert from 'node:assert/strict';
import { sameTitle, matchKey } from '../src/js/medialib/discovery-match.js';

test('another take is not the same title; a remaster or a feat. is', () => {
    assert.equal(sameTitle('Papercut', 'Papercut (Japan edit)'), false);
    assert.equal(sameTitle('Papercut', 'Papercut (Dolby Atmos mix)'), false);
    assert.equal(sameTitle('Papercut', 'Papercut - Live'), false);
    assert.equal(sameTitle('Papercut', 'Papercut - 2011 Remaster'), true);
    assert.equal(sameTitle('Papercut', 'Papercut (Remastered)'), true);
    assert.equal(sameTitle('Numb (feat. X)', 'Numb'), true);
    assert.equal(sameTitle('Papercut (Live)', 'Papercut [live]'), true);
    assert.notEqual(matchKey({ artist: 'Linkin Park', name: 'Papercut' }), matchKey({ artist: 'Linkin Park', name: 'Papercut (Japan edit)' }));
});
