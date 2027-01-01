// Discovery's manners on the network (medialib/discovery-net.js: answers
// kept on disk, asks paced) and the page's place and words.

import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

import { createDiskCache, createPacer } from '../src/js/medialib/discovery-net.js';

function memStorage() {
    const m = new Map();
    return { getItem: k => (m.has(k) ? m.get(k) : null), setItem: (k, v) => m.set(k, String(v)), removeItem: k => m.delete(k) };
}

test('the disk cache outlives a run and lets old answers go', async () => {
    const storage = memStorage();
    let t = 0;
    const a = createDiskCache({ storage, key: 'k', now: () => t });
    a.set('x', { v: 1 }, 1000);
    await new Promise(r => setTimeout(r, 900));
    const b = createDiskCache({ storage, key: 'k', now: () => t });
    assert.deepEqual(b.get('x'), { v: 1 });
    t = 1001;
    assert.equal(b.get('x'), null);
    const small = createDiskCache({ storage: memStorage(), key: 's', max: 2 });
    small.set('a', 1, 1e9); small.set('b', 2, 1e9); small.get('a'); small.set('c', 3, 1e9);
    assert.equal(small.get('b'), null);
    assert.equal(small.get('a'), 1);
});

test('asks are spaced, and held after “slow down”', async () => {
    let t = 0;
    const waits = [];
    const p = createPacer({ gap: 150, now: () => t, wait: async ms => { waits.push(ms); t += ms; } });
    for (let i = 0; i < 3; i++) await p.turn();
    assert.deepEqual(waits, [150, 150]);
    p.hold(5000);
    await p.turn();
    assert.equal(waits.at(-1), 5000);
});

test('the page reads open data only: no key asked, no streaming service named, the data credited', () => {
    const page = readFileSync(new URL('../src/js/medialib/discovery.js', import.meta.url), 'utf8');
    assert.match(page, /listenbrainz: createListenBrainzClient/);
    assert.doesNotMatch(page, /readKey|keyCard|paintNoKey|Last\.fm|Deezer|deezer/);
    assert.match(page, /via: 'MusicBrainz & ListenBrainz'/);
    for (const f of ['discovery.js', 'discovery-courier.js', 'discovery-brainz.js', 'discovery-sources.js']) {
        const src = readFileSync(new URL(`../src/js/medialib/${f}`, import.meta.url), 'utf8');
        assert.doesNotMatch(src, /deezer/i, `${f} names no streaming service`);
    }
});

test('Discovery heads the side\'s LIBRARY, with no head of its own; the page has no title of its own', () => {
    const side = readFileSync(new URL('../src/js/medialib/side.js', import.meta.url), 'utf8');
    assert.match(side, /const order = \['discovery', \.\.\.SECTIONS/);
    assert.doesNotMatch(side, /LIB_TEXTS\.discover\b/);
    const page = readFileSync(new URL('../src/js/medialib/discovery.js', import.meta.url), 'utf8');
    assert.doesNotMatch(page, /ml-ds-title/);
    // Where the lists come from: the end of the summary line.
    assert.match(page, /sum\.append\(p, only, el\('span', 'ml-grow'\), via\);/);
});

test('in the Library window the page\'s search and settings stand in the window\'s head, whose arrows and path walk its places', () => {
    const page = readFileSync(new URL('../src/js/medialib/discovery.js', import.meta.url), 'utf8');
    assert.match(page, /if \(inHead\) \{ head\.hidden = true; node\.__head = \[sbox, gear\]; \}/);
    assert.match(page, /node\.__nav = \{/);
    for (const k of ['canBack', 'back', 'canForward', 'forward', 'home', 'crumbs']) assert.match(page, new RegExp(`\\b${k}\\b`));
    // A new place forgets the places ahead; Back keeps the one left for Forward.
    assert.match(page, /if \(push\) \{ S\.hist\.push\(\{ at: S\.at, top: list\.scrollTop \}\); S\.fwd = \[\]; \}/);
    const view = readFileSync(new URL('../src/js/medialib/view.js', import.meta.url), 'utf8');
    assert.match(view, /if \(toolNav\(\)\?\.back\?\.\(\)\) return true;/);
    assert.match(view, /if \(toolNav\(\)\?\.forward\?\.\(\)\) return true;/);
    assert.match(view, /toolHead\.replaceChildren\(\.\.\.own\);/);
});

test('the download queue keeps its scrollbar a lane of its own, clear of Pause and Cancel', () => {
    const css = readFileSync(new URL('../src/css/medialib-discovery.css', import.meta.url), 'utf8');
    const rows = css.match(/\.ml-fq-rows \{[^}]*\}/)[0];
    assert.match(rows, /overflow-y: scroll/);
    assert.match(rows, /padding-right: 8px/);
});
