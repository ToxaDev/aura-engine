// The rules of 40-brainz.js (an imported track's name, the radio catalog),
// run as the app's engine runs them: 00-common.js, then the file, with a
// `rules` global.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import vm from 'node:vm';
import { fileURLToPath } from 'node:url';

const dir = path.join(path.dirname(fileURLToPath(import.meta.url)), '..', 'src', 'rules');
const ctx = vm.createContext({});
vm.runInContext('globalThis.rules = {};', ctx);
for (const f of ['00-common.js', '40-brainz.js']) vm.runInContext(fs.readFileSync(path.join(dir, f), 'utf8'), ctx, { filename: f });
// Answers through JSON, as the engine gives them.
const r = (name, arg) => JSON.parse(JSON.stringify(ctx.rules[name](JSON.parse(JSON.stringify(arg ?? null)))));

test('an imported track: artist, album, number and title, names a path can have', () => {
  assert.deepEqual(r('import_target', { artist: 'AC/DC', album: 'Back in Black', title: 'Back in Black', track: 6, ext: 'flac' }),
    { artist: 'AC_DC', album: 'Back in Black', name: '06 - Back in Black.flac' });
  assert.equal(r('import_target', { artist: '', album: '', title: '', track: null, ext: 'mp3' }).name, 'Unknown Track.mp3');
  const n = (s, f = 'x') => r('import_clean_name', { s, fallback: f });
  assert.equal(n('What? Why: "Now"'), 'What_ Why_ _Now_');
  assert.equal(n('..\\..\\Windows'), '_.._Windows');
  assert.equal(n('  Album.  '), 'Album');
  assert.equal(n('///', 'Unknown Artist'), 'Unknown Artist');
  assert.equal(n('CON'), 'CON_');
  assert.equal(n('com1.live'), 'com1.live_');
  assert.equal(n('COMA'), 'COMA');
  assert.equal(n('Тина Кароль'), 'Тина Кароль');
  assert.equal([...n('a'.repeat(300))].length, 120);
  assert.equal(n('a\u0000b\tc'), 'a_b_c');
});

const record = (name, url, codec, hls = 0) => ({
  stationuuid: '9617a958-0601-11e8-ae97-52543be04c81', name, url, url_resolved: url,
  homepage: 'https://radioparadise.com/', favicon: 'https://radioparadise.com/apple-touch-icon.png',
  tags: 'california,eclectic,free,internet,non-commercial,paradise,radio', country: 'The United States Of America',
  countrycode: 'us', language: 'english', votes: 318132, codec, bitrate: 320, hls, clickcount: 461,
});

test('a station record becomes a row, or is not listed', () => {
  const s = r('radio_station', record(' RP ', 'http://stream-uk1.radioparadise.com/aac-320', 'aac'));
  assert.equal(s.name, 'RP');
  assert.equal(s.codec, 'AAC');
  assert.equal(s.countrycode, 'US');
  assert.deepEqual(s.tags, ['california', 'eclectic', 'free', 'internet', 'non-commercial']);
  assert.equal(s.plays, true);
  assert.equal(r('radio_station', record('x', 'http://a.example/s', 'MP4')).plays, false, 'not yet');
  assert.equal(r('radio_station', record('x', 'http://a.example/s', 'UNKNOWN')).codec, '');
  assert.equal(r('radio_station', record('x', 'http://a.example/s', 'AAC,H.264')), null, 'video');
  assert.equal(r('radio_station', record('Groove', 'https://ice2.somafm.com/g', 'MP3')), null, 'a forbidden service');
  assert.equal(r('radio_station', record('x', 'ftp://a.example/s', 'MP3')), null);
  const odd = r('radio_station', { name: 'N', url: 'http://given.example/s', url_resolved: '', bitrate: '128', hls: '0', votes: null, favicon: 'data:x' });
  assert.deepEqual([odd.url, odd.bitrate, odd.votes, odd.favicon, odd.hls], ['http://given.example/s', 128, 0, '', false]);
  assert.equal(r('radio_blocked', { name: 'Radio Somalia', addresses: ['https://notsomafm.com/x', 'https://somafm.com.example.org/'] }), false);
  assert.equal(r('radio_blocked', { name: 'x', addresses: ['http://user@SomaFM.com:8000/drone'] }), true);
  assert.equal(r('radio_host', 'http://[2a01:4f8::1]:80/x'), '2a01:4f8::1');
  assert.equal(r('radio_host', 'example.org/x'), null);
});

test('a search is asked of the catalog as chosen', () => {
  const get = (p, k) => (p.find(([pk]) => pk === k) || [])[1];
  const p = r('radio_params', { name: ' jazz ', tag: 'smooth jazz', country: 'ch', order: 'clickcount', offset: 50 });
  assert.deepEqual([get(p, 'name'), get(p, 'tagExact'), get(p, 'countrycode'), get(p, 'reverse'), get(p, 'limit'), get(p, 'offset')],
    ['jazz', 'true', 'CH', 'true', '500', '50']);
  const asks = (quality, codec, order = '') => r('radio_asks', { quality, codec, order });
  assert.equal(asks('', '').length, 1);
  const l = asks('lossless', '');
  assert.deepEqual([get(l[0], 'codec'), get(l[1], 'codec'), get(l[1], 'bitrateMin')], ['FLAC', 'OGG', '600']);
  assert.deepEqual(asks('lossless', 'MP3'), []);
  assert.equal(asks('1000', '').length, 3);
  assert.equal(asks('+320', '').length, 2);
  assert.equal(asks('', '', 'quality').length, 2);
  assert.equal(r('radio_page_size', { name: '  ' }), 50);
});

test('a page, two pages merged, and the lists', () => {
  const page = r('radio_page', { list: [record('A', 'http://a.example/s', 'MP3'), record('B', 'http://somafm.com/x', 'MP3')], page: 2 });
  assert.deepEqual([page.stations.length, page.count, page.more, page.formatsRev], [1, 2, true, 3]);
  const m = r('radio_merge', [
    { stations: [{ uuid: 'a', name: 'A' }, { uuid: 'b', name: 'B' }], count: 2, more: false },
    { stations: [{ uuid: 'b', name: 'B' }, { uuid: '', url: 'u', name: 'C' }], count: 3, more: true },
  ]);
  assert.deepEqual([m.stations.map((s) => s.name), m.count, m.more], [['A', 'B', 'C'], 3, true]);
  const v = r('radio_lists', {
    tags: [{ name: 'pop', stationcount: 5000 }, { name: 'Jazz', stationcount: 900 }, { name: 'jazz', stationcount: 900 }, { name: '', stationcount: 3 }],
    countries: [{ name: 'Switzerland', iso_3166_1: 'CH', stationcount: 400 }, { name: 'Austria', iso_3166_1: 'at', stationcount: 300 }, { name: 'X', iso_3166_1: '', stationcount: 1 }],
    languages: [{ name: 'english', stationcount: '9000' }],
  });
  assert.deepEqual(v.tags, [{ name: 'pop', count: 5000 }, { name: 'jazz', count: 900 }]);
  assert.deepEqual(v.countries.map((c) => c.code), ['AT', 'CH']);
  assert.deepEqual(v.languages, [{ name: 'english', count: 9000 }]);
});
