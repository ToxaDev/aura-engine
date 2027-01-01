// ══════════════════════════════════════════════════════════════════════
// Is a Last.fm track already in the library? The library's own search
// (lib_search: every word of the ask somewhere in the title, artist,
// album, composer) gives the candidates; the names are compared here,
// forgiving what differs between a tag and Last.fm: case, accents,
// punctuation, "feat. …", "(Remastered 2011)", "- Live", "&" / "and".
// Read only: nothing in the music folders is touched.
// ══════════════════════════════════════════════════════════════════════

/// A name made plain for comparing.
export function plain(s) {
    return String(s || '')
        .normalize('NFKD').replace(/[̀-ͯ]/g, '')
        .toLowerCase()
        .replace(/ё/g, 'е')
        .replace(/&/g, ' and ')
        .replace(/[’'`´]/g, '')
        .replace(/[^\p{L}\p{N}]+/gu, ' ')
        .trim()
        .replace(/\s+/g, ' ');
}

const EXTRA = /\b(remaster(ed)?|\d{4} remaster(ed)?|live|mono|stereo|version|edit|mix|remix|radio|single|album|bonus|track|deluxe|mixed|explicit|clean|demo|acoustic|instrumental|original|extended)\b/;

/// Words of an addition that make another recording, not the same one
/// remastered (Anton 12.12: "Papercut (Japan edit)" and "Papercut (Dolby
/// Atmos mix)" lit up as the plain "Papercut" that played).
const OTHER_TAKE = /\b(live|edit|mix|remix|mixed|radio|demo|acoustic|instrumental|extended|version|atmos|dolby|cover|unplugged|session|rehearsal|karaoke|sped|slowed|reverb|nightcore)\b/g;

/// The other-recording words a title's additions carry ("live", "edit"…), in order.
export function takeOf(t) {
    const parts = [];
    String(t || '').replace(/[([]([^)\]]*)[)\]]/g, (m, inner) => { parts.push(inner); return m; });
    const tail = String(t || '').match(/\s+[-–—]\s+([^-–—]*)$/);
    if (tail) parts.push(tail[1]);
    const words = new Set();
    for (const p of parts) for (const w of p.toLowerCase().match(OTHER_TAKE) || []) words.add(w);
    return [...words].sort().join(' ');
}

/// The record's size a title's additions name, '7', '10' or '12' (a maxi is
/// the 12''), or '': the 12'' and the 7'' version are two recordings (Anton
/// 1.1.2027: one was downloaded, and the other's row turned In library too).
/// Not among takeOf's words: those also choose the copies fetched.
const INCHES = /(?<![\p{L}\p{N}])(7|10|12)(?:\s*(?:['’‘´`]{2}|["“”″])|[\s-]*inch(?![\p{L}\p{N}]))/iu;
export function inchesOf(t) {
    const s = String(t || '');
    const parts = [...s.matchAll(/[([]([^)\]]*)[)\]]/g)].map(m => m[1]);
    const tail = s.match(/\s+[-–—]\s+([^-–—]*)$/);
    if (tail) parts.push(tail[1]);
    for (const p of parts) {
        const m = p.match(INCHES);
        if (m) return m[1];
        if (/\bmaxi\b/i.test(p)) return '12';
    }
    return '';
}

/// The title without what is added around it: a part in brackets that only
/// says remaster / live / feat. / version, or a " - Remastered 2011" tail.
export function bareTitle(t) {
    let s = String(t || '');
    s = s.replace(/\s*[([](feat\.?|ft\.?|featuring|with)\s[^)\]]*[)\]]/gi, '');
    s = s.replace(/\s*[([]([^)\]]*)[)\]]/g, (m, inner) => (EXTRA.test(inner.toLowerCase()) ? '' : m));
    s = s.replace(/\s+[-–—]\s+([^-–—]*)$/, (m, tail) => (EXTRA.test(tail.toLowerCase()) ? '' : m));
    s = s.replace(/\s(feat\.?|ft\.?|featuring)\s.*$/i, '');
    return plain(s);
}

/// The artists of a credit, each plain: "A feat. B", "A & B", "A, B", "A x B".
export function artistsOf(a) {
    return String(a || '')
        .split(/\s*(?:,|;|\/|\bfeat\.?|\bft\.?|\bfeaturing\b|\bwith\b|\bvs\.?|\bx\b|&|\band\b)\s*/i)
        .map(plain).filter(Boolean);
}

/// The same artist: the whole credit plain the same, or the same main
/// (first) artist ("The Beatles" and "Beatles" too). Only the main one: "Stan"
/// by "Eminem feat. Dido" is not "Stan" by "Dido with Eminem" (Anton 12.12:
/// one file played for both rows).
export function sameArtist(a, b) {
    const pa = plain(a).replace(/^the /, ''), pb = plain(b).replace(/^the /, '');
    if (!pa || !pb) return false;
    if (pa === pb) return true;
    const xa = artistsOf(a).map(x => x.replace(/^the /, ''));
    const xb = artistsOf(b).map(x => x.replace(/^the /, ''));
    return !!xa[0] && xa[0] === xb[0];
}

/// The same title: plain the same, or the same once the additions are off.
export function sameTitle(a, b) {
    const pa = plain(a), pb = plain(b);
    if (!pa || !pb) return false;
    if (pa === pb) return true;
    const ba = bareTitle(a), bb = bareTitle(b);
    if (!ba || ba !== bb || takeOf(a) !== takeOf(b)) return false;
    // Two sizes named: two recordings. One not named says nothing against it.
    const ia = inchesOf(a), ib = inchesOf(b);
    return !ia || !ib || ia === ib;
}

/// What to ask the library's search for a track: the title's longest words
/// with nothing but letters and digits (the search matches pieces of the
/// raw tags, so "don't" or "AC/DC" would miss), at most three.
export function askFor(track) {
    const words = s => String(s || '').toLowerCase().split(/\s+/).filter(w => /^[\p{L}\p{N}]+$/u.test(w));
    let w = words(bareTitleRaw(track.name));
    if (!w.length) w = words(track.name);
    w = [...new Set(w)].sort((x, y) => y.length - x.length).slice(0, 3);
    if (!w.length) {
        const a = words(track.artist).sort((x, y) => y.length - x.length);
        w = a.slice(0, 1);
    }
    return w.join(' ');
}

/// The title without brackets and tails, in its own letters (for askFor).
function bareTitleRaw(t) {
    return String(t || '').replace(/\s*[([][^)\]]*[)\]]/g, '').replace(/\s+[-–—]\s+.*$/, '');
}

/// The best copy of `track` among the library's `tracks` (lib_search's), or
/// null: the same title and artist; the higher resolution first.
export function bestMatch(track, tracks, rank = () => 0) {
    // By the names shown or by the file's own tags: a name found by sound
    // can be wrong (Anton 24.12: Closer shown as "Yeah 3×").
    const is = (title, artist) => title && sameTitle(title, track.name) && sameArtist(artist, track.artist);
    const hits = (tracks || []).filter(t => t?.path && (is(t.title, t.artist) || is(t.fileTitle, t.fileArtist)));
    if (!hits.length) return null;
    hits.sort((a, b) => rank(b) - rank(a));
    return hits[0];
}

/// The files among `tracks` that stand where a download of `track` is put
/// (`<Artist>/<Album>/<Title>`, import.rs), the higher resolution first: one
/// downloaded before the app remembered them is known by its place, though
/// its tags say another edit or credit (Anton 31.12: "Voyage Voyage (Electro
/// Edit)" was tagged "Electro Extended Edit" and was asked for again). Not
/// when the tags tell another song: another title, a remix or a live take of
/// a track that is neither, an artist who is none of the track's.
export function byPlace(track, tracks, rank = () => 0) {
    const artists = artistsOf(track.artist);
    const known = a => {
        const its = artistsOf(a);
        return !its.length || its.some(x => artists.some(y => x === y || ` ${x} `.includes(` ${y} `) || ` ${y} `.includes(` ${x} `)));
    };
    const fits = t => {
        const parts = String(t?.path || '').split(/[\\/]+/);
        if (parts.length < 4) return false;
        const stem = parts.at(-1).replace(/\.[^.]+$/, '').replace(/^\d+ - /, '').replace(/ \(\d\)$/, '');
        if (!plain(track.name) || plain(stem) !== plain(track.name) || plain(parts.at(-3)) !== plain(track.artist)) return false;
        const title = t.fileTitle || t.title || '', artist = t.fileArtist || t.artist || '';
        if (title && bareTitle(title) !== bareTitle(track.name)) return false;
        const its = takeOf(title).split(' ').filter(Boolean), asked = takeOf(track.name).split(' ').filter(Boolean);
        // One edit or version for another passes; a remix for an edit does not.
        if (its.length && (!asked.length || its.some(w => !asked.includes(w) && !/^(edit|mix|mixed|radio|extended|version)$/.test(w)))) return false;
        return known(artist);
    };
    return (tracks || []).filter(fits).sort((a, b) => rank(b) - rank(a));
}

export const matchKey = t => {
    const inches = inchesOf(t.name);
    return `${plain(t.artist)}\u0001${bareTitle(t.name)}\u0001${takeOf(t.name)}${inches && ` ${inches}''`}`;
};

/// A finder over the library: `find(track)` gives the local copy ({ path,
/// tag, hiRes, title, artist, album }) or null, asked once per track until
/// `forget()` (a scan ended). `search(q)` is lib_search. `exists(paths)`
/// (player_paths_exist): a copy whose file is gone from the disk is not the
/// track's (Anton 20.12: a deleted file stayed "In library" and would not
/// play); `gone(paths)` is told of such files, once each, so the library
/// reads its folders again. `got(track)`: the file downloaded for the track
/// ({ path, … }) or null (discovery-got.js), for one the names do not find.
export function createFinder(search, rank, exists = null, gone = () => {}, got = async () => null) {
    const kept = new Map();
    const told = new Set();
    async function onDisk(hit) {
        if (!hit || !exists) return hit;
        try {
            const r = await exists([hit.path]);
            if (r?.[0] !== false) return hit;
        } catch (_) { return hit; }
        if (!told.has(hit.path)) { told.add(hit.path); try { gone([hit.path]); } catch (_) {} }
        return null;
    }
    async function downloaded(track) {
        try {
            const h = await got(track);
            return h?.path && (!exists || (await exists([h.path]))?.[0] !== false) ? h : null;
        } catch (_) { return null; }
    }
    async function find(track) {
        const k = matchKey(track);
        if (kept.has(k)) return kept.get(k);
        const p = (async () => {
            const q = askFor(track);
            if (!q) return downloaded(track);
            try {
                const r = await search(q);
                const all = (r?.tracks || []).slice();
                // The best copy still on the disk.
                for (;;) {
                    const hit = bestMatch(track, all, rank);
                    if (!hit) break;
                    if (await onDisk(hit)) return hit;
                    all.splice(all.indexOf(hit), 1);
                }
                const its = await downloaded(track);
                if (its) return its;
                for (const hit of byPlace(track, all, rank)) if (await onDisk(hit)) return hit;
                return null;
            } catch (_) { return null; }
        })();
        kept.set(k, p);
        return p;
    }
    /// Finds for many, a few at a time; `each(i, hit)` as they come.
    async function findAll(tracks, each = () => {}, width = 6) {
        let next = 0;
        const run = async () => {
            while (next < tracks.length) {
                const i = next++;
                const hit = await find(tracks[i]);
                each(i, hit);
            }
        };
        await Promise.all(Array.from({ length: Math.min(width, tracks.length) }, run));
    }
    return { find, findAll, forget: () => kept.clear() };
}
