// Discovery's asks through the app (medialib/discovery-brainz.js viaApp):
// a page given as it is, and an app too old to read it (Anton 21.12).
// Its own file: the module remembers an app that cannot ask.

import test from 'node:test';
import assert from 'node:assert/strict';

import { viaApp } from '../src/js/medialib/discovery-brainz.js';

const page = '<html><script type="application/json" id="serialized-server-data">{"data":[]}</script></html>';

test('the app gives a page as it is; an app that does not read it leaves the other asks to it', async () => {
    const calls = [];
    let gate = true;
    const run = async (cmd, { ask }) => {
        calls.push(ask.url);
        if (/music\.apple\.com/.test(ask.url) && !gate) throw 'only MusicBrainz, ListenBrainz and Apple\'s charts are asked here';
        return /music\.apple\.com/.test(ask.url) ? { status: 200, body: page } : { status: 200, body: '{"ok":1}' };
    };
    const get = viaApp(() => run);
    assert.equal(await get('https://music.apple.com/us/new/top-charts/songs/?genreId=18', undefined, { text: true }), page);
    gate = false;
    await assert.rejects(get('https://music.apple.com/us/new/top-charts/songs/?genreId=18', undefined, { text: true }));
    assert.deepEqual(await get('https://api.listenbrainz.org/1/x'), { ok: 1 });
    assert.equal(get.paced(), true, 'still through the app');
});
