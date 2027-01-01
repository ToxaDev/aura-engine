// The courier's rules (desktop-app/src/rules/50-courier.js), as the engine in
// the app and the streamer runs them: plain scripts adding to `rules`.
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync, readdirSync } from 'node:fs';
import vm from 'node:vm';

const dir = new URL('../src/rules/', import.meta.url);
const ctx = vm.createContext({ rules: {} });
for (const f of readdirSync(dir).filter((n) => n.endsWith('.js')).sort()) {
  vm.runInContext(readFileSync(new URL(f, dir), 'utf8'), ctx, { filename: f });
}
const { rules } = ctx;
const call = (name, arg) => JSON.parse(JSON.stringify(rules[name](JSON.parse(JSON.stringify(arg)))));

const copy = (filename, more = {}) => ({ filename, lossless: true, hires: false, kbps: null, rate: 44100, secs: null, match: 1, wait: 0, speed: 100, ...more });

test('every rules file runs', () => {
  assert.equal(typeof rules.courier_choose, 'function');
  assert.equal(typeof rules.queue_limits, 'function');
});

test('the file whose own name holds the title, a cappellas out, hi-res first', () => {
  const list = [
    copy(String.raw`x\AC-DC\Highway to Hell\05 - Beating Around the Bush.flac`, { hires: true, rate: 192000 }),
    copy(String.raw`y\AC-DC\01 - Highway To Hell.flac`),
    copy(String.raw`z\AC-DC - Highway to Hell (Acapella).flac`),
    copy(String.raw`w\AC-DC - Highway to Hell.flac`, { hires: true, rate: 96000 }),
  ];
  const r = call('courier_choose', { query: 'AC/DC Highway to Hell', title: 'Highway to Hell', list });
  assert.deepEqual(r.ranked, [3, 1]);
  assert.equal(r.better, null);
});

test('Upgrade keeps only better copies of the same recording; Download again any', () => {
  const now = { lossless: false, hires: false, kbps: 128, rate: 44100, title: 'B', artist: 'A', secs: null, again: false };
  const list = [copy('A - B.mp3', { lossless: false, kbps: 320 }), copy('A - B.mp3', { lossless: false, kbps: 128 }), copy('A - B (Remix).flac')];
  assert.deepEqual(call('courier_choose', { query: 'A - B', now, list }).better, [0]);
  const broken = { ...now, lossless: true, hires: true, kbps: 1400, again: true };
  assert.deepEqual(call('courier_choose', { query: 'A - B', now: broken, list }).better, [0, 1]);
});

test('a tag title naming a mash-up is another recording', () => {
  assert.equal(call('courier_other_recording', { asked: 'Dirt Off Your Shoulder', tag: 'Dirt Off Your Shoulder / Lying From You' }), true);
  assert.equal(call('courier_other_recording', { asked: 'Closer (feat. Halsey)', tag: 'Closer' }), false);
  assert.equal(call('courier_other_recording', { asked: 'Kino', tag: 'Кино' }), false);
  // The title written twice around its version is the song, not a medley (1.1.2027: a second copy was fetched for it).
  assert.equal(call('courier_other_recording', { asked: "'Cause You Are Young (12'' Version)", tag: 'Cause You Are Young (Maxi-Version) Cause You Are Young' }), false);
  assert.equal(call('courier_other_recording', { asked: 'Cause You Are Young', tag: 'Cause You Are Young (Maxi-Version) Strangers By Night' }), true);
  assert.equal(call('courier_other_recording', { asked: 'Bye', tag: 'Bye Bye' }), true);
  // Anton 25.12: a DJ's New Year countdown under the song's name.
  assert.equal(call('courier_other_recording', { asked: "I'm Good (Blue)", tag: "I'm Good (Blue) (Fatman Scoop - NYE 2023 Countdown)[Clean]" }), true);
  assert.equal(call('courier_other_recording', { asked: "I'm Good (Blue)", tag: "I'm Good (Blue) [Clean]" }), false);
  // Anton 01.01: the title said twice is the title; of one word, another song.
  assert.equal(call('courier_other_recording', { asked: "'Cause You Are Young (12'' Version)", tag: 'Cause You Are Young (Maxi-Version) Cause You Are Young' }), false);
  assert.equal(call('courier_other_recording', { asked: 'Everybody', tag: 'Everybody Everybody' }), true);
  // A real title that repeats its words, and a remix between the two, are not the song asked for.
  assert.equal(call('courier_other_recording', { asked: 'New York', tag: 'New York, New York' }), true);
  assert.equal(call('courier_other_recording', { asked: 'New York, New York', tag: 'New York, New York' }), false);
  assert.equal(call('courier_other_recording', { asked: 'Bye Bye', tag: 'Bye Bye Bye' }), true);
  assert.equal(call('courier_other_recording', { asked: 'Cause You Are Young', tag: 'Cause You Are Young (DJ Ivan Remix) Cause You Are Young' }), true);
  assert.equal(call('courier_other_recording', { asked: 'Cause You Are Young (Remix)', tag: 'Cause You Are Young (Remix) Cause You Are Young' }), false);
});
