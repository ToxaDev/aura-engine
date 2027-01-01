// Any line of text to a song's artist and title, the junk taken off: file
// names, pasted YouTube titles, Spotify / Shazam share texts, typed queries.
// The rules are rules/10-songname.js, run by the app's rules engine behind
// the command songname_parse (crates/aura-songname); this is the
// interface's door to them.
//
//   import { parseSong, parseSongs } from './songname.js';
//
//   const p = await parseSong('KAZKA — ПЛАКАЛА [OFFICIAL VIDEO]');
//   // { artist: 'KAZKA', title: 'ПЛАКАЛА', featuring: [], version: [],
//   //   remaster: null, year: null, track: null, method: 'separator',
//   //   confidence: 0.8, placeholder: false, dropped: ['OFFICIAL VIDEO'], id: null }
//
//   const list = await parseSongs(fileNames, { artists: libraryArtists });
//
// Fields:
//   artist      null when the line names none
//   title       the title alone (no version, feat., remaster, junk)
//   featuring   ['Скриптонит'] from "feat. …" on either side
//   version     ['Live'], ['Skrillex Remix']: another recording, kept apart
//   remaster    '2011 Remaster', 'Mono': the same recording said again
//   year, track from "(2019)", "2026 - …", "01. …"
//   method      how it was read: template | library | separator | quotes | by | titleOnly | catalog
//   confidence  0..1; under 0.6 is worth a look (needsCheck)
//   dropped     what was thrown away ('zaycev.net', 'Official Video')
//
// Options:
//   artists     the library's artists: which half is the artist, and lines
//               with no separator ("Pink Floyd Time") split by them
//   context     the artist for lines that name none (the folder's, a tag's)
//
// For a try in DevTools (F12): await window.songname.parse('…')

const invoke = (cmd, args) => window.__TAURI__.core.invoke(cmd, args);

/// Many lines in one call (a folder of file names): one trip to Rust.
export async function parseSongs(lines, { artists, context } = {}) {
    const list = (lines || []).map(l => String(l ?? ''));
    if (!list.length) return [];
    return invoke('songname_parse', { lines: list, artists: artists || null, context: context || null });
}

/// One line.
export async function parseSong(line, opts) {
    const [p] = await parseSongs([line], opts);
    return p;
}

/// Too unsure to act on without a look or a catalog check.
export const needsCheck = p => !p || p.confidence < 0.6;

/// "Artist - Title" (or the title), for a search box or a file name.
export const songQuery = p => (p?.artist ? `${p.artist} - ${p.title}` : p?.title || '');

/// The title with its version, as a tag holds it: "Song (Live)".
export const fullTitle = p => [p?.title || '', ...(p?.version || []).map(v => `(${v})`)].join(' ').trim();

if (typeof window !== 'undefined') {
    window.songname = { parse: parseSong, parseMany: parseSongs, needsCheck, songQuery, fullTitle };
}
