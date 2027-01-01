// ══════════════════════════════════════════════════════════════════════
// Discovery's catalogue: ListenBrainz and MusicBrainz (MetaBrainz, open
// data, anonymous asks: no key, no token, no account). Each client answers
// the page's asks (in Last.fm's method names, which the page has always
// used) with neutral shapes: a track { name, artist, album, image, … },
// an artist, an album. The catalogue knows nothing of where a missing
// track might come from; the page hands "Artist - Title" to the source
// the listener set up (discovery-sources.js).
//
//   ListenBrainz  the world's chart (what its listeners played), music
//                 from a country (its artists by MusicBrainz, ranked by
//                 their listens on ListenBrainz), a genre's popular
//                 tracks by tag, an artist's top tracks and albums,
//                 similar artists, tracks like one (LB Radio). Search,
//                 artist info and albums come from MusicBrainz.
//   MusicBrainz   the catalogue only: search, an artist's albums and
//                 tracks, an album's track list. No charts, no
//                 popularity, no similar artists.
//
// Covers come from the Cover Art Archive. Both services ask for at most
// one request a second on average from one address: MusicBrainz is paced
// at 1.1 s, ListenBrainz at 0.35 s with its own rate headers obeyed; a
// "busy" answer (503/429) waits and tries again. Answers are kept on disk
// (a day for charts and searches, a week for pages and a country's
// artists), big ones cut to what the page shows first.
// MusicBrainz's core data is CC0; its tags are CC BY-NC-SA (credited on
// the page's head).
// ══════════════════════════════════════════════════════════════════════

import { createDiskCache, createIdbCache, createPacer } from './discovery-net.js';
import { t as tr } from '../i18n.js';

export const MB_API = 'https://musicbrainz.org/ws/2/';
export const LB_API = 'https://api.listenbrainz.org/1/';
export const LB_LABS = 'https://labs.api.listenbrainz.org/';
export const CAA = 'https://coverartarchive.org/';
export const MB_HOME = 'https://musicbrainz.org/';
export const LB_HOME = 'https://listenbrainz.org/';
export const MB_CACHE_STORE = 'auraDiscoverCacheMb';
export const LB_CACHE_STORE = 'auraDiscoverCacheLb';
/// Finished lists (a genre's top, its all-time top), kept across starts (Anton 12.12).
export const LIST_CACHE_STORE = 'auraDiscoverLists';
/// Sent when a genre's top fetched again behind the old one has come.
export const TOP_REFRESH_EVENT = 'aura-disc-top-refreshed';

/// ListenBrainz's similar-artists model (labs), as its own site uses it.
export const LB_SIMILAR_ALGO = 'session_based_days_7500_session_300_contribution_5_threshold_10_limit_100_filter_True_skip_30';

const DAY = 24 * 60 * 60 * 1000;
const list = x => (Array.isArray(x) ? x : x ? [x] : []);
const fold = s => String(s ?? '').normalize('NFKD').replace(/[̀-ͯ]/g, '').toLowerCase().replace(/[^\p{L}\p{N}]+/gu, ' ').trim();
/// Every word the catalogue says to the listener, whole sentences with
/// {placeholders} (the interface's translations take them from here).
export const BRAINZ_TEXTS = {
    notFound: tr('brainz.notFound'),
    noTrackList: tr('brainz.noTrackList'),
    noTag: tr('brainz.noTag'),
    noCountryArtists: tr('brainz.noCountryArtists'),
    noCountry: tr('brainz.noCountry'),
    offline: tr('brainz.offline'),
    busy: tr('brainz.busy'),
    failed: tr('brainz.failed'),
    mbNoCharts: tr('brainz.mbNoCharts'),
    lbAuth: tr('brainz.lbAuth'),
    mbNoSimilar: tr('brainz.mbNoSimilar'),
};
/// A text of BRAINZ_TEXTS with its {{placeholders}} filled.
export const say = (key, v = {}) => tr(`brainz.${key}`, v);
const nothing = (who, key = 'notFound', v = {}) => { const e = new Error(say(key, { who, ...v })); e.code = 6; return e; };
const cannot = text => { const e = new Error(text); e.code = 6; e.unsupported = true; return e; };

// ── covers ────────────────────────────────────────────────────────────

/// A release's cover by ListenBrainz's two numbers, `size` 250, 500 or 1200.
export function caaRelease(releaseMbid, caaId, size = 250) {
    return releaseMbid && caaId ? `${CAA}release/${releaseMbid}/${caaId}-${size}.jpg` : '';
}
/// A release group's front cover (a 404 when it has none: the page shows initials).
export const caaGroup = (rgid, size = 250) => (rgid ? `${CAA}release-group/${rgid}/front-${size}` : '');

// ── MusicBrainz's shapes as Discovery's ───────────────────────────────

/// "A & B feat. C" from an artist credit.
export function creditName(ac) {
    return list(ac).map(c => `${c?.name ?? c?.artist?.name ?? ''}${c?.joinphrase ?? ''}`).join('').trim();
}

/// The release a recording is best shown with: an official studio album
/// first (not a compilation, a live one or a soundtrack), then a single or
/// an EP, the earliest of equals.
export function canonicalRelease(rels) {
    const all = list(rels);
    const score = r => {
        const rg = r?.['release-group'] || {};
        const type = rg['primary-type'];
        return (r?.status === 'Official' ? 4 : 0) + (type === 'Album' ? 2 : type === 'Single' || type === 'EP' ? 1 : 0)
            - (list(rg['secondary-types']).length ? 3 : 0);
    };
    const date = r => String(r?.date || r?.['release-group']?.['first-release-date'] || '9999');
    return all.slice().sort((a, b) => (score(b) - score(a)) || date(a).localeCompare(date(b)))[0] || null;
}
const bestRelease = canonicalRelease;

export function mbTrack(r) {
    const rel = bestRelease(r?.releases);
    const rg = rel?.['release-group']?.id;
    return {
        name: String(r?.title || ''),
        artist: creditName(r?.['artist-credit']),
        album: rel?.title || '',
        url: r?.id ? `${MB_HOME}recording/${r.id}` : '',
        image: caaGroup(rg),
        listeners: null, playcount: null, match: null,
        duration: r?.length ? Math.round(r.length / 1000) : null,
        coverXl: caaGroup(rg, 500),
        mbid: r?.id || '',
        kinds: list(rel?.['release-group']?.['secondary-types']),
        dis: String(r?.disambiguation || ''),
    };
}
export function mbArtist(a) {
    return { name: String(a?.name || ''), url: a?.id ? `${MB_HOME}artist/${a.id}` : '', image: '', listeners: null, match: null, mbid: a?.id || '' };
}
export function mbGroup(g, extra = {}) {
    return {
        name: String(g?.title || ''),
        artist: creditName(g?.['artist-credit']) || extra.artist || '',
        url: g?.id ? `${MB_HOME}release-group/${g.id}` : '',
        image: caaGroup(g?.id),
        playcount: null,
        mbid: g?.id || '',
        year: String(g?.['first-release-date'] || '').slice(0, 4),
    };
}

/// Search results hold the same song many times (every release, every
/// edit): one row per artist and title, the first (best scored) kept.
export function uniqueTracks(items) {
    const seen = new Set();
    return items.filter(t => {
        const k = songKey(t);
        if (!t.name || seen.has(k) || (t.mbid && seen.has(t.mbid))) return false;
        if (t.mbid) seen.add(t.mbid);
        seen.add(k);
        return true;
    });
}

/// The song a track is, for telling repeats apart in a list: its artist
/// (without "feat. …") and its title (without "(feat. …)" or a remaster's
/// note), folded. Two recordings of one song (a single and the album, a
/// remaster) are one row (Anton 9.12).
/// Its artist is the credit's first name: "CODE KUNST, Jung Kook",
/// "j-hope feat. GloRilla", "V with Park Hyo Shin" and the lone "CODE KUNST"
/// are one song's rows; its title loses "(with …)" and an unbracketed
/// "feat. …" too (Anton 10.12: one song twice in the world's chart).
export function songKey(t) {
    const artist = leadArtist(t?.artist);
    const name = String(t?.name ?? '')
        .replace(/\s*[([][^)\]]*\b(feat\.?|ft\.?|featuring|with|remaster(ed)?|\d{4} mix|mono|stereo)\b[^)\]]*[)\]]/gi, '')
        .replace(/\s+-\s+[^-]*\bremaster(ed)?\b.*$/i, '')
        .replace(/\s+(feat\.?|ft\.|featuring)\s.*$/i, '');
    return `${fold(artist)}\u0001${fold(name) || fold(t?.name)}`;
}

/// The first name of an artist credit: "A, B", "A & B", "A feat. B",
/// "A with B", "A x B" → "A".
export function leadArtist(credit) {
    const s = String(credit ?? '').trim();
    return s.split(/\s*(?:,|;|\/|&|\+|×)\s*|\s+(?:feat\.?|ft\.?|featuring|with|x|and|и)\s+/i)[0] || s;
}

/// `incoming` without the songs `have` (or an earlier one of `incoming`)
/// already holds, by recording MBID or by songKey; a repeat's listens go to
/// the row that stays. `have` is changed in place for that; the new rows
/// come back.
export function mergeTracks(have, incoming) {
    const byKey = new Map(), byMbid = new Map();
    const note = t => { byKey.set(songKey(t), t); if (t.mbid) byMbid.set(t.mbid, t); };
    have.forEach(note);
    const out = [];
    for (const t of incoming) {
        if (!t?.name) continue;
        const twin = (t.mbid && byMbid.get(t.mbid)) || byKey.get(songKey(t));
        if (twin) {
            if (t.listeners != null) twin.listeners = (twin.listeners || 0) + t.listeners;
            if (!twin.image && t.image) { twin.image = t.image; twin.coverXl = t.coverXl; }
            continue;
        }
        note(t);
        out.push(t);
    }
    return out;
}

/// Lucene's special characters escaped, for a phrase in a MusicBrainz query.
export const luc = s => String(s ?? '').replace(/([+\-&|!(){}[\]^"~*?:\\/])/g, '\\$1');

// ── the search's words ────────────────────────────────────────────────
// MusicBrainz's search reads plain text as words of the title alone:
// "michael jackson dirty diana" found the songs NAMED Michael Jackson. So
// the listener's words are asked one by one, each to be in the title or in
// the artist's name, and the answers are put in order here: MusicBrainz
// has no popularity, so the recording on the most releases leads.
// ListenBrainz has a search of its own (one row a song, typos forgiven) and
// the listens of every recording: its catalogue asks that first.

/// The words of what the listener typed, folded as titles and names are
/// compared here.
export const searchWords = text => [...new Set(fold(text).split(' ').filter(Boolean))];
/// The same words as MusicBrainz's index holds them: "don't" stays a word.
export const queryWords = text => [...new Set(String(text ?? '').toLowerCase().replace(/[^\p{L}\p{N}'’]+/gu, ' ')
    .split(' ').map(w => w.replace(/^['’]+|['’]+$/g, '')).filter(Boolean))];

/// The query for `words`, each in the field `field` (a title) or in the
/// artist's name; '' for no words.
export function fieldedQuery(words, field, tail = '') {
    if (!words.length) return '';
    return words.map(w => `(${field}:${luc(w)}^2 OR artist:${luc(w)})`).join(' AND ') + tail;
}

/// How well a found row answers the words: 3 when the words that are not
/// the artist's name are the title exactly ("michael jackson dirty diana":
/// Dirty Diana by Michael Jackson), 2 when the words are the title exactly
/// or the artist's name alone, else 0.
export function searchRank(words, title, artist) {
    const a = new Set(fold(artist).split(' ').filter(Boolean));
    const bare = songKey({ artist: '', name: title }).slice(1);
    const t = new Set(bare.split(' ').filter(Boolean));
    const same = (list, set) => list.length === set.size && list.every(w => set.has(w));
    const rest = words.filter(w => !a.has(w));
    if (!rest.length) return 2;
    if (rest.length < words.length && same(rest, t)) return 3;
    if (same(words, t)) return 2;
    return 0;
}

/// The found rows in the order shown: by searchRank, then by their weight
/// (listens, or how many releases carry them), then as the search ranked them.
export function rankFound(words, rows, titleOf, artistOf, weightOf) {
    return rows
        .map((r, i) => ({ r, i, k: searchRank(words, titleOf(r), artistOf(r)) }))
        .sort((x, y) => (y.k - x.k) || (weightOf(y.r) - weightOf(x.r)) || (x.i - y.i))
        .map(x => x.r);
}

// ── one song, one row: the take people mean ───────────────────────────

/// Words of a live, karaoke, instrumental or remixed take.
const VARIANT = /\b(live|karaoke|instrumental|remix(es|ed)?|re-mix|a ?cappella|acapella)\b/i;
/// The listener asked for such a take ("hello live").
export const asksVariant = words => list(words).some(w => VARIANT.test(w));
/// A live, karaoke, instrumental or remixed take: by its title's note
/// ("(Live)", " - Remix"), MusicBrainz's comment, or its release's kind.
export function isVariant(t) {
    const notes = (String(t?.name ?? '').match(/[([][^)\]]*[)\]]|\s[-–]\s.*$/g) || []).join(' ');
    return VARIANT.test(notes) || VARIANT.test(String(t?.dis || ''))
        || list(t?.kinds).some(k => /^(live|karaoke|remix|dj-mix)$/i.test(k));
}
/// `rows` without other takes, unless that leaves nothing.
const plainTakes = rows => { const p = rows.filter(t => !isVariant(t)); return p.length ? p : rows; };

/// A search's answers from ListenBrainz's labs (typos forgiven, its own
/// canonical release) and MusicBrainz's index, one row a recording (labs'
/// first), with their listens; other takes dropped unless asked for; ranked
/// by rankFound, then one row a song (its best ranked recording).
export function mergeFound(words, labsRows, mbRows, listens = new Map()) {
    const byId = new Map();
    for (const t of [...list(labsRows), ...list(mbRows)]) if (t?.mbid && t.name && !byId.has(t.mbid)) byId.set(t.mbid, t);
    let rows = [...byId.values()].map(t => ({ ...t, listeners: listens.get(t.mbid) ?? t.listeners ?? null }));
    if (!asksVariant(words)) rows = plainTakes(rows);
    return uniqueTracks(rankFound(words, rows, t => t.name, t => t.artist, t => t.listeners || 0));
}

/// Found artists: the exact name first, then the most listened, then as
/// the search ranked them.
export function rankArtists(query, items) {
    const q = fold(query);
    return list(items).map((a, i) => ({ a, i, same: fold(a?.name) === q ? 1 : 0, n: Number(a?.listeners) || 0 }))
        .sort((x, y) => (y.same - x.same) || (y.n - x.n) || (x.i - y.i)).map(x => x.a);
}

/// An artist's top tracks from its recordings with their listens: other
/// takes out (unless nothing else), one row a song (the most listened
/// recording, the song's listens summed), the most listened first.
export function topSongs(rows) {
    const heard = plainTakes(list(rows).filter(t => t?.name && Number(t.listeners) > 0))
        .sort((a, b) => b.listeners - a.listeners);
    return mergeTracks([], heard).sort((a, b) => b.listeners - a.listeners);
}

/// An artist's albums with their listens: studio albums first, then the
/// rest (compilations, live, soundtracks), each the most listened first,
/// then the newest.
export function rankAlbums(groups, listens = new Map(), artist = '') {
    const rows = list(groups).filter(g => g?.id).map(g => ({
        ...mbGroup(g, { artist }), playcount: listens.get(g.id) ?? null, studio: !list(g?.['secondary-types']).length,
    }));
    return rows.sort((a, b) => (b.studio - a.studio) || ((b.playcount || 0) - (a.playcount || 0)) || String(b.year).localeCompare(String(a.year)))
        .map(({ studio, ...g }) => g);
}

// ── ListenBrainz's shapes ─────────────────────────────────────────────

/// One artist's tracks in a chart, at most this many.
export const PER_ARTIST = 3;

/// `tracks` in their order with no artist past PER_ARTIST (by the first
/// name of the credit: "BTS", "Jung Kook, BTS" count apart).
export function spread(tracks, per = PER_ARTIST) {
    const seen = new Map();
    return list(tracks).filter(t => {
        const k = fold(leadArtist(t?.artist));
        const n = (seen.get(k) || 0) + 1;
        seen.set(k, n);
        return n <= per;
    });
}

/// A row of sitewide stats or of an artist's popularity.
export function lbTrack(r) {
    const rel = r?.caa_release_mbid;
    return {
        name: String(r?.track_name ?? r?.recording_name ?? ''),
        artist: String(r?.artist_name || ''),
        album: String(r?.release_name || ''),
        url: r?.recording_mbid ? `${MB_HOME}recording/${r.recording_mbid}` : '',
        image: caaRelease(rel, r?.caa_id),
        listeners: r?.listen_count != null ? Number(r.listen_count) || 0 : r?.total_listen_count != null ? Number(r.total_listen_count) || 0 : null,
        playcount: null, match: null,
        duration: r?.length ? Math.round(r.length / 1000) : null,
        coverXl: caaRelease(rel, r?.caa_id, 1200),
        mbid: r?.recording_mbid || '',
    };
}
/// A recording of /metadata/recording (LB Radio, tags).
export function lbMetaTrack(mbid, m) {
    const rel = m?.release || {};
    return {
        name: String(m?.recording?.name || ''),
        artist: String(m?.artist?.name || ''),
        album: String(rel.name || ''),
        url: `${MB_HOME}recording/${mbid}`,
        image: caaRelease(rel.caa_release_mbid, rel.caa_id),
        listeners: null, playcount: null, match: null,
        duration: m?.recording?.length ? Math.round(m.recording.length / 1000) : null,
        coverXl: caaRelease(rel.caa_release_mbid, rel.caa_id, 1200),
        mbid,
        rg: rel.release_group_mbid || '',
        artistMbid: list(m?.artist?.artists)[0]?.artist_mbid || '',
    };
}
export function lbArtist(a) {
    return {
        name: String(a?.artist_name ?? a?.name ?? ''),
        url: (a?.artist_mbid) ? `${LB_HOME}artist/${a.artist_mbid}` : '',
        image: '',
        listeners: a?.listen_count != null ? Number(a.listen_count) || 0 : null,
        match: null,
        mbid: a?.artist_mbid || '',
    };
}
export function lbGroup(g) {
    const rg = g?.release_group || g?.release || {};
    return {
        name: String(g?.release_group_name ?? rg.name ?? ''),
        artist: String(g?.artist_name ?? g?.artist?.name ?? ''),
        url: g?.release_group_mbid ? `${MB_HOME}release-group/${g.release_group_mbid}` : '',
        image: caaRelease(g?.caa_release_mbid ?? rg.caa_release_mbid, g?.caa_id ?? rg.caa_id),
        playcount: g?.listen_count != null ? Number(g.listen_count) || 0 : g?.total_listen_count != null ? Number(g.total_listen_count) || 0 : null,
        mbid: g?.release_group_mbid || '',
    };
}

/// The best of `found` for `name`: the same name first, else the first.
export function pickNamed(found, name, key = 'name') {
    const want = fold(name);
    return list(found).find(x => fold(x?.[key]) === want) || list(found)[0] || null;
}

// ── asking ────────────────────────────────────────────────────────────

/// fetch() with JSON back; `status` kept on the error for the retries.
export async function fetchJson(url, body, o = {}) {
    let r;
    const init = body === undefined
        ? { headers: { Accept: 'application/json' } }
        : { method: 'POST', headers: { Accept: 'application/json', 'Content-Type': 'application/json' }, body: JSON.stringify(body) };
    try { r = await fetch(url, init); } catch (e) { throw new TypeError('unreachable'); }
    const reset = Number(r.headers?.get?.('x-ratelimit-reset-in')) || 0;
    const left = r.headers?.get?.('x-ratelimit-remaining');
    if (!r.ok) {
        const e = new Error(`HTTP ${r.status}`);
        e.status = r.status;
        e.resetIn = reset;
        throw e;
    }
    if (o.text) return typeof r.text === 'function' ? r.text() : '';
    const j = typeof r.text === 'function' ? jsonOf(await r.text()) : await r.json();
    if (left != null && Number(left) <= 1 && reset) Object.defineProperty(j, '__slowFor', { value: reset * 1000, enumerable: false });
    return j;
}

/// An answer's JSON. A web page instead (the service's "Verifying your
/// browser" wall, put up for a while after many asks, or a proxy's error
/// page) is a busy answer, not a broken one: said so, not a parse error.
export function jsonOf(text) {
    const s = String(text ?? '').trimStart();
    if (s.startsWith('<')) {
        const e = new Error('not JSON (a web page)');
        e.status = 503;
        e.page = true;
        throw e;
    }
    return JSON.parse(s);
}

const wait = ms => new Promise(r => setTimeout(r, ms));

/// The app's (or the streamer's) command runner, where there is one.
const appInvoke = () => {
    try { return (typeof window !== 'undefined' && window.__TAURI__?.core?.invoke) || null; } catch (_) { return null; }
};
let appless = false;

/// Asks through the app (brainz_fetch: its own name to the services, one
/// pace for every page, busy answers waited out there, answers kept on its
/// disk for `ttl` seconds); fetch() where there is no app to ask.
export function viaApp(invoke = appInvoke) {
    const getJson = async (url, body, o = {}) => {
        const run = !appless && invoke();
        if (!run) return fetchJson(url, body, o);
        let a;
        try {
            a = await run('brainz_fetch', {
                ask: { method: body === undefined ? 'GET' : 'POST', url, body: body === undefined ? null : JSON.stringify(body), ttl: Math.max(0, Math.round(o.ttl || 0)) },
            });
        } catch (_) { a = undefined; }
        // A page the app does not read (an app older than the interface
        // pack: its gate lets no such page through) is not reached; the
        // other asks still go through the app.
        if (o.text && typeof a?.status !== 'number') throw new Error('not read by this app');
        if (typeof a?.status !== 'number') {
            // No such command (an older app under a newer interface pack, a
            // page with a stand-in app): fetch() from now on, paced here.
            appless = true;
            return fetchJson(url, body, o);
        }
        if (!a.status) throw new TypeError('unreachable');
        if (a.status < 200 || a.status >= 300) {
            const e = new Error(`HTTP ${a.status}`);
            e.status = a.status;
            throw e;
        }
        if (o.text) return String(a.body ?? '');
        try {
            return jsonOf(a.body);
        } catch (e) {
            // A page the app kept on its disk (an app before it learnt not to
            // keep one): asked again, not kept.
            if (!e.page || !(a.from_cache || a.fromCache) || o.again) throw e;
            return getJson(url, body, { ...o, ttl: 0, again: true });
        }
    };
    getJson.viaApp = true;
    /// The app paces and retries (while it answers).
    getJson.paced = () => !appless && !!invoke();
    return getJson;
}
/// How Discovery asks: through the app when there is one.
const defaultGetJson = () => (appInvoke() ? viaApp() : fetchJson);

/// Whether the listener gave a ListenBrainz token (the app keeps it).
export async function appHasToken(invoke = appInvoke) {
    const run = invoke();
    if (!run) return false;
    try { return !!(await run('brainz_token_get'))?.set; } catch (_) { return false; }
}

/// One service's asks: paced, kept on disk, retried while busy.
export function createAsker({ who, getJson = fetchJson, cache, pacer, keepFor = () => DAY, tries = 4, sleep = wait }) {
    const flying = new Map();
    /// `body`: asked by POST; `shrink(j)`: what of the answer is kept.
    /// `text`: the answer is a page, given as it is (not JSON).
    return async function get(url, { body, shrink, text } = {}) {
        const key = body === undefined ? url : `${url}#${JSON.stringify(body)}`;
        const hit = cache.get(key);
        if (hit) return hit;
        if (flying.has(key)) return flying.get(key);
        const p = (async () => {
            for (let i = 0; ; i++) {
                // Through the app: its pace and its retries.
                const app = !!getJson.paced?.();
                if (!app) await pacer.turn();
                try {
                    const raw = await getJson(url, body, { ttl: keepFor(url) / 1000, text });
                    if (raw?.__slowFor) pacer.hold(raw.__slowFor);
                    const j = shrink ? shrink(raw) : raw;
                    cache.set(key, j, keepFor(url));
                    return j;
                } catch (e) {
                    if (e instanceof TypeError) throw new Error(say('offline', { who }));
                    if (e.status === 404) return null;
                    const busy = e.status === 503 || e.status === 429 || e.status === 502;
                    if (busy && !app && i < tries - 1) {
                        const ms = Math.max(1500 * (i + 1), (e.resetIn || 0) * 1000);
                        pacer.hold(ms);
                        await sleep(0);
                        continue;
                    }
                    if (busy) throw new Error(say('busy', { who }));
                    const err = new Error(say('failed', { who, error: e.message || e }));
                    err.status = e.status;
                    throw err;
                }
            }
        })().finally(() => flying.delete(key));
        flying.set(key, p);
        return p;
    };
}

const qs = q => {
    const u = new URLSearchParams();
    for (const [k, v] of Object.entries(q)) if (v != null && v !== '') u.set(k, String(v));
    return u.size ? `?${u}` : '';
};
const mbKeep = url => (/\/ws\/2\/(recording|artist|release-group|release)\?query=/.test(url) ? DAY : 7 * DAY);
const lbKeep = url => (/stats\/sitewide\/recordings|lb-radio/.test(url) ? DAY : 7 * DAY);

/// MusicBrainz's part, shared by both clients.
function musicBrainz({ get }) {
    const mb = (path, q = {}, o) => get(`${MB_API}${path}${qs({ ...q, fmt: 'json' })}`, o);
    const paging = p => {
        const limit = Math.min(Number(p.limit) || 50, 100);
        const page = Number(p.page) || 1;
        return { limit, offset: (page - 1) * limit, page };
    };
    const pagesOf = (count, pg) => Math.max(1, Math.min(Math.ceil((Number(count) || 0) / pg.limit), 20));

    const artistCache = new Map();
    async function artistOf(name) {
        const k = fold(name);
        if (artistCache.has(k)) return artistCache.get(k);
        const j = await mb('artist', { query: `artist:"${luc(name)}"`, limit: 10 });
        const a = pickNamed(j?.artists, name);
        if (!a) throw nothing('MusicBrainz');
        artistCache.set(k, a);
        return a;
    }

    return {
        mb, paging, pagesOf, artistOf,
        async searchTracks(p) {
            // A hundred a page: the order is made here, of what came.
            const pg = paging({ ...p, limit: 100 });
            const words = searchWords(p.track);
            const ask = query => mb('recording', { query, limit: pg.limit, offset: pg.offset });
            let j = words.length ? await ask(fieldedQuery(queryWords(p.track), 'recording', ' AND video:false')) : null;
            // Words in neither a title nor a name (an album's, a typo): as typed.
            if (!list(j?.recordings).length) j = await ask(p.track);
            const found = rankFound(words, list(j?.recordings), r => r?.title, r => creditName(r?.['artist-credit']), r => list(r?.releases).length);
            return { items: uniqueTracks(found.map(mbTrack)), pages: pagesOf(j?.count, pg) };
        },
        async searchArtists(p) {
            const pg = paging(p);
            const j = await mb('artist', { query: p.artist, limit: pg.limit, offset: pg.offset });
            return { items: list(j?.artists).map(mbArtist), pages: pagesOf(j?.count, pg) };
        },
        async searchAlbums(p) {
            const pg = paging(p);
            const words = searchWords(p.album);
            const ask = query => mb('release-group', { query, limit: pg.limit, offset: pg.offset });
            let j = words.length ? await ask(fieldedQuery(queryWords(p.album), 'releasegroup')) : null;
            if (!list(j?.['release-groups']).length) j = await ask(p.album);
            const found = rankFound(words, list(j?.['release-groups']), g => g?.title, g => creditName(g?.['artist-credit']), g => list(g?.releases).length);
            return { items: found.map(g => mbGroup(g)), pages: pagesOf(j?.count, pg) };
        },
        /// An artist's albums, the newest first.
        async artistAlbums(p) {
            const a = await artistOf(p.artist);
            const j = await mb('release-group', { artist: a.id, type: 'album', limit: 100 });
            const items = list(j?.['release-groups']).filter(g => !list(g?.['secondary-types']).length)
                .map(g => mbGroup(g, { artist: a.name }))
                .sort((x, y) => String(y.year).localeCompare(String(x.year)));
            return { items, pages: 1 };
        },
        /// An artist's tracks from its official albums, as MusicBrainz's
        /// search ranks them (not by popularity: MusicBrainz has none).
        async artistTracks(p) {
            const a = await artistOf(p.artist);
            const pg = paging(p);
            const j = await mb('recording', { query: `arid:${a.id} AND status:official AND primarytype:album AND video:false`, limit: pg.limit, offset: pg.offset });
            return { items: uniqueTracks(list(j?.recordings).map(mbTrack)), pages: pagesOf(j?.count, pg) };
        },
        async artistInfo(p) {
            const a = await artistOf(p.artist);
            const j = await mb(`artist/${a.id}`, { inc: 'tags' });
            const tags = list(j?.tags).filter(t => t.count > 0).sort((x, y) => y.count - x.count).map(t => t.name);
            return { items: [], pages: 1, artist: mbArtist(j || a), tags, similar: [], mbid: a.id };
        },
        /// An album's track list: its official release with the most common shape.
        async albumInfo(p) {
            const found = await mb('release-group', { query: `releasegroup:"${luc(p.album)}" AND artist:"${luc(p.artist)}"`, limit: 10 });
            let g = pickNamed(found?.['release-groups'], p.album, 'title');
            if (!g) g = pickNamed((await mb('release-group', { query: `${p.artist} ${p.album}`, limit: 10 }))?.['release-groups'], p.album, 'title');
            if (!g) throw nothing('MusicBrainz');
            const rj = await mb('release', { 'release-group': g.id, inc: 'recordings artist-credits', status: 'official', limit: 25 });
            const rels = list(rj?.releases);
            const rel = rels.find(r => r?.country === 'XW') || rels.find(r => list(r?.media).every(m => /CD|Digital/.test(m?.format || ''))) || rels[0];
            if (!rel) throw nothing('MusicBrainz', 'noTrackList');
            const head = mbGroup(g);
            let n = 0;
            const items = [];
            for (const m of list(rel.media)) {
                for (const t of list(m?.tracks)) {
                    n++;
                    items.push({
                        name: String(t?.title || t?.recording?.title || ''),
                        artist: creditName(t?.['artist-credit']) || head.artist,
                        album: head.name,
                        url: t?.recording?.id ? `${MB_HOME}recording/${t.recording.id}` : '',
                        image: head.image, coverXl: caaGroup(g.id, 500),
                        listeners: null, playcount: null, match: null,
                        duration: t?.length ? Math.round(t.length / 1000) : null,
                        trackNumber: n,
                        mbid: t?.recording?.id || '',
                    });
                }
            }
            return { items, pages: 1, album: head, tags: list(g?.tags).map(t => t.name).filter(Boolean) };
        },
        /// A track's cover, for a row that came without one.
        async trackInfo(p) {
            const j = await mb('recording', { query: `recording:"${luc(p.track)}" AND artist:"${luc(p.artist)}"`, limit: 5 });
            const r = pickNamed(list(j?.recordings), p.track, 'title');
            if (!r) throw nothing('MusicBrainz');
            const v = mbTrack(r);
            return { items: [v], pages: 1, image: v.image };
        },
    };
}

/// The genre chips of Discovery's Genre view, in this order. Hip-hop and rap
/// are one chip (Anton 11.12): the charts and tags hold them as one genre.
export const GENRE_CHIPS = ['pop', 'rap', 'rock', 'electronic', 'dance', 'rnb', 'indie', 'alternative', 'metal', 'punk',
    'jazz', 'classical', 'soul', 'funk', 'blues', 'folk', 'country', 'reggae', 'latin', 'ambient', 'soundtrack'];

/// Discovery's genre chips in MusicBrainz's genre names (its tags).
export const LB_TAGS = {
    'hip-hop': 'hip hop', rap: 'rap', rnb: 'r&b', alternative: 'alternative rock', soul: 'soul', soundtrack: 'soundtrack',
    asian: 'k-pop', african: 'afrobeats', kids: "children's music", dance: 'dance', electronic: 'electronic',
};
export const lbTagOf = tag => LB_TAGS[String(tag ?? '').trim().toLowerCase()] || String(tag ?? '').trim().toLowerCase();

/// The words a track's tags must hold to count as the chip's genre, and
/// the tags that hold them yet are another genre (Linkin Park's "rap rock"
/// is not rap). A typed genre is its own word.
export const GENRE_WORDS = {
    'hip-hop': { words: ['hip hop', 'hip-hop', 'hiphop', 'rap'], not: ['rap rock', 'rap metal'] },
    rap: { words: ['rap', 'hip hop', 'hip-hop', 'hiphop'], not: ['rap rock', 'rap metal'] },
    electronic: { words: ['electronic', 'electronica', 'house', 'techno', 'edm'] },
    dance: { words: ['dance', 'dance-pop', 'edm', 'house', 'eurodance'] },
    rnb: { words: ['r&b', 'rnb', 'rhythm and blues'] },
    alternative: { words: ['alternative', 'alternative rock'] },
    reggae: { words: ['reggae', 'dancehall', 'dub'] },
    latin: { words: ['latin', 'reggaeton', 'salsa'] },
    soundtrack: { words: ['soundtrack', 'film score', 'score'] },
};
export function genreWords(tag) {
    const k = String(tag ?? '').trim().toLowerCase();
    return GENRE_WORDS[k] || { words: [...new Set([k, lbTagOf(k)])], not: [] };
}
const wordIn = (tag, w) => new RegExp(`(^|[\\s/-])${w.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}($|[\\s/-])`).test(tag);
/// Whether a recording of /metadata/recording (inc=tag) is of the genre:
/// one of its three strongest tags (of the recording, its release group or
/// its artist) names it. LB Radio's tag pool alone also holds songs one
/// listener once tagged so (Coldplay as hip hop, Anton 11.12).
/// Only the nearest tags speak (the recording's, else its release group's,
/// else its artist's; a level of single tags is passed over), and the genre must be among its three strongest and
/// at least half as strong as the strongest: "In the Zone" is pop 8 and hip
/// hop 2, which put Britney Spears's "Toxic" in the rap top (Anton 11.12).
export function ofGenre(m, { words, not = [] }) {
    for (const k of ['recording', 'release_group', 'artist']) {
        const ts = list(m?.tag?.[k]).map(t => ({ t: String(t?.tag ?? '').toLowerCase(), c: Number(t?.count) || 0 })).filter(t => t.c > 0).sort((a, b) => b.c - a.c);
        // A level only one listener tagged once is too thin to speak.
        if (!ts.length || (ts[0].c < 2 && k !== 'artist')) continue;
        const cut = Math.max(ts[Math.min(2, ts.length - 1)].c, ts[0].c / 2);
        return ts.some(x => x.c >= cut && !not.includes(x.t) && words.some(w => wordIn(x.t, w)));
    }
    return false;
}

// ── the clients ───────────────────────────────────────────────────────

/// Discovery's countries (by the names the page keeps) → the ISO code
/// MusicBrainz searches by, and the name MusicBrainz gives the area.
export const COUNTRY_CODES = {
    'United States': ['US', 'United States'], 'United Kingdom': ['GB', 'United Kingdom'], Germany: ['DE', 'Germany'],
    France: ['FR', 'France'], 'Russian Federation': ['RU', 'Russia'], Ukraine: ['UA', 'Ukraine'], Belarus: ['BY', 'Belarus'],
    Kazakhstan: ['KZ', 'Kazakhstan'], Poland: ['PL', 'Poland'], Italy: ['IT', 'Italy'], Spain: ['ES', 'Spain'],
    Portugal: ['PT', 'Portugal'], Netherlands: ['NL', 'Netherlands'], Belgium: ['BE', 'Belgium'], Sweden: ['SE', 'Sweden'],
    Norway: ['NO', 'Norway'], Finland: ['FI', 'Finland'], Denmark: ['DK', 'Denmark'], 'Czech Republic': ['CZ', 'Czechia'],
    Austria: ['AT', 'Austria'], Switzerland: ['CH', 'Switzerland'], Ireland: ['IE', 'Ireland'], Greece: ['GR', 'Greece'],
    Turkey: ['TR', 'Türkiye'], Israel: ['IL', 'Israel'], Canada: ['CA', 'Canada'], Mexico: ['MX', 'Mexico'],
    Brazil: ['BR', 'Brazil'], Argentina: ['AR', 'Argentina'], Chile: ['CL', 'Chile'], Colombia: ['CO', 'Colombia'],
    Japan: ['JP', 'Japan'], 'Korea, Republic of': ['KR', 'South Korea'], China: ['CN', 'China'], India: ['IN', 'India'],
    Indonesia: ['ID', 'Indonesia'], Philippines: ['PH', 'Philippines'], Australia: ['AU', 'Australia'],
    'New Zealand': ['NZ', 'New Zealand'], 'South Africa': ['ZA', 'South Africa'],
};
const AREA_ALIASES = { turkey: 'türkiye', 'czech republic': 'czechia', 'korea, republic of': 'south korea', 'russian federation': 'russia' };
const areaKey = s => { const k = String(s ?? '').trim().toLowerCase(); return AREA_ALIASES[k] || k; };

/// A genre's top: LB Radio's pool in these popularity bands (0: the most
/// played), the most played TAG_LOOK of it read, TAG_TOP songs kept.
/// One band, few asks and a pause between them: many large asks at once
/// put up ListenBrainz's "Verifying your browser" wall (combo-all, 11.12).
const TAG_BANDS = [[0, 30]];
const TAG_LOOK = 300, TAG_TOP = 100, TAG_GAP = 1000;

// ── Apple Music's charts ──────────────────────────────────────────────
// What is played now (Anton 11.12: "a top of late, not of all time"):
// Apple's public feed of a country's most played songs (its RSS
// Generator, made for showing on sites), read through the app, a day kept.
// Each song links to Apple Music and the page says where the list is from.

export const APPLE_FEED = 'https://rss.marketingtools.apple.com/api/v2/';
/// The countries whose charts make the world's and the genres' lists.
export const APPLE_COUNTRIES = ['us', 'gb', 'ca', 'au', 'de', 'fr', 'es', 'it', 'nl', 'pl', 'ua', 'br', 'mx', 'se', 'jp', 'kr'];
/// A genre chip → Apple's genre names (a song's first genre, its label's).
export const APPLE_GENRES = {
    pop: /^(pop|k-pop|j-pop|indie pop|pop latino|teen pop)$/, 'hip-hop': /hip-hop|rap/, rap: /hip-hop|rap/, rock: /rock/,
    electronic: /electronic|dance|house|techno/, dance: /dance|house/, rnb: /r&b/, indie: /indie|alternative/, alternative: /alternative/,
    metal: /metal/, punk: /punk/, jazz: /jazz/, classical: /classical/, soul: /soul|r&b/, funk: /funk/, blues: /blues/,
    folk: /folk|singer\/songwriter/, country: /country|americana/, reggae: /reggae|dancehall/, latin: /latin|urbano|reggaeton|mexicana|salsa/,
    ambient: /ambient|new age/, soundtrack: /soundtrack/,
};
/// A genre chip → the iTunes Store's genre, whose own chart a country has
/// (Anton 12.12: Dance in the US was the country's top cut down to its few
/// dance songs, then filled with all-time hits).
export const ITUNES_GENRES = {
    pop: 14, rap: 18, 'hip-hop': 18, rock: 21, electronic: 7, dance: 17, rnb: 15, indie: 20, alternative: 20,
    metal: 1153, punk: 1006, jazz: 11, classical: 5, soul: 15, blues: 2, folk: 10, country: 6, reggae: 24,
    latin: 12, ambient: 13, soundtrack: 16, 'k-pop': 51, 'j-pop': 27,
};
export const ITUNES_FEED = 'https://itunes.apple.com/';
/// A genre chip → Apple Music's own genre chart, of what is streamed now
/// (Anton 21.12: the top did not match Apple Music's; the iTunes Store's
/// chart above is of downloads bought, old hits mostly). Read from Apple
/// Music's public charts page of the genre in one country: its 50 songs.
/// The genres Apple Music has no chart of keep the iTunes Store's.
export const APPLE_MUSIC_GENRES = {
    pop: 14, rap: 18, 'hip-hop': 18, rock: 21, electronic: 7, dance: 17, rnb: 15, soul: 15, indie: 20, alternative: 20,
    metal: 1153, jazz: 11, classical: 5, blues: 2, folk: 10, country: 6, reggae: 24, latin: 12, soundtrack: 16, 'k-pop': 51,
};
export const APPLE_MUSIC = 'https://music.apple.com/';
/// Apple Music has no world chart of a genre; "All countries" shows its
/// US chart, the one Apple's genre charts are read by (Anton 21.12: the 16
/// countries together brought the UK's and Canada's old hits, God's Plan,
/// Passionfruit, in among what is played now).
export const APPLE_GENRE_WORLD = 'us';
export const appleMusicChartUrl = (cc, id) => `${APPLE_MUSIC}${cc}/new/top-charts/songs/?genreId=${id}`;
export const appleMusicAlbumsUrl = (cc, id) => `${APPLE_MUSIC}${cc}/new/top-charts/albums/?genreId=${id}`;
/// The world's chart as Apple Music shows it: its "Top 100: Global", a
/// playlist it makes of the most played songs of all its countries, daily.
export const APPLE_GLOBAL = `${APPLE_MUSIC}us/playlist/top-100-global/pl.d25f5d1181894928af76c85c967f8f31`;
/// The rows of an Apple Music page (its server's data in the page) of the
/// kind asked (trackLockup: songs, squareLockup: albums); null: none in it.
function appleMusicRows(html, kind) {
    const m = String(html ?? '').match(/<script[^>]*id="serialized-server-data"[^>]*>([\s\S]*?)<\/script>/);
    if (!m) return null;
    let page;
    try { page = JSON.parse(m[1]); } catch (_) { return null; }
    const sec = list(list(page?.data)[0]?.data?.sections).find(s => s?.itemKind === kind && list(s?.items).length);
    return sec ? list(sec.items) : null;
}
const amArt = (r, n) => {
    const art = String(r?.artwork?.dictionary?.url || '');
    return art ? art.replace('{w}', n).replace('{h}', n).replace('{f}', 'jpg') : '';
};
const amNames = links => list(links).map(a => String(a?.title || '')).filter(Boolean).join(' & ');
const amLinkUrl = link => String(link?.segue?.destination?.contentDescriptor?.url || '');
/// The songs of an Apple Music chart or playlist page, in their order, in
/// the page's shape; null: no songs in it.
export function appleMusicChart(html) {
    const rows = appleMusicRows(html, 'trackLockup');
    if (!rows) return null;
    return rows.map(r => {
        const ms = Number(r?.duration) || 0;
        return {
            name: String(r?.title || ''), artist: amNames(r?.subtitleLinks) || String(r?.artistName || ''),
            lead: String(list(r?.subtitleLinks)[0]?.title || ''), artistUrl: amLinkUrl(list(r?.subtitleLinks)[0]),
            album: String(list(r?.tertiaryLinks)[0]?.title || '').replace(/\s+-\s+(Single|EP)$/i, ''),
            url: String(r?.contentDescriptor?.url || ''), image: amArt(r, 300), coverXl: amArt(r, 1200),
            listeners: null, playcount: null, match: null, duration: ms > 1000 ? Math.round(ms / 1000) : null, mbid: '', via: 'apple', genre: '',
        };
    }).filter(t => t.name && t.artist);
}
/// The albums of Apple Music's albums chart page, in their order.
export function appleMusicAlbums(html) {
    const rows = appleMusicRows(html, 'squareLockup');
    if (!rows) return null;
    return rows.map(r => ({
        name: String(list(r?.titleLinks)[0]?.title || '').replace(/\s+-\s+(Single|EP)$/i, ''), artist: amNames(r?.subtitleLinks),
        url: String(r?.contentDescriptor?.url || ''), image: amArt(r, 300), coverXl: amArt(r, 1200), playcount: null, mbid: '', via: 'apple',
    })).filter(a => a.name && a.artist);
}
/// The artists of a chart, in the order of their best song: each once.
export function chartArtists(tracks) {
    const seen = new Map();
    for (const t of list(tracks)) {
        const name = t?.lead || leadArtist(t?.artist);
        const k = fold(name);
        if (k && !seen.has(k)) seen.set(k, { name, url: t.artistUrl || '', image: '', listeners: null, match: null, mbid: t.artistMbid || '' });
    }
    return [...seen.values()];
}
/// A song of the iTunes Store's genre chart, in the page's shape.
export function itunesTrack(e) {
    const label = x => String(x?.label ?? '');
    const imgs = list(e?.['im:image']);
    const art = label(imgs[imgs.length - 1]);
    return {
        name: label(e?.['im:name']), artist: label(e?.['im:artist']),
        album: label(e?.['im:collection']?.['im:name']).replace(/\s+-\s+(Single|EP)$/i, ''),
        url: label(e?.id), image: appleArt(art, 300), coverXl: appleArt(art, 1200),
        listeners: null, playcount: null, match: null, duration: null, mbid: '', via: 'apple',
        genre: String(e?.category?.attributes?.label || ''),
    };
}
export function appleGenreOf(tag) {
    const k = String(tag ?? '').trim().toLowerCase();
    return APPLE_GENRES[k] || new RegExp(`(^|[\\s/-])${k.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}($|[\\s/-])`);
}
const appleArt = (u, n) => (u ? String(u).replace(/\/\d+x\d+bb\./, `/${n}x${n}bb.`) : '');
/// A song of Apple's feed, in the page's shape; `via` says whose it is.
export function appleTrack(r) {
    const genres = list(r?.genres).map(g => String(g?.name || '')).filter(g => g && g !== 'Music');
    return {
        name: String(r?.name || ''), artist: String(r?.artistName || ''), album: '',
        url: String(r?.url || ''), image: appleArt(r?.artworkUrl100, 300), coverXl: appleArt(r?.artworkUrl100, 1200),
        listeners: null, playcount: null, match: null, duration: null, mbid: '', via: 'apple', genre: genres[0] || '',
    };
}
/// Many countries' charts as one: a song's score is its ranks' sum (the
/// first of a hundred 100, the last 1).
export function appleMerge(charts, keyOf = songKey) {
    const score = new Map(), row = new Map();
    for (const c of list(charts)) list(c).forEach((t, i) => {
        const k = keyOf(t);
        score.set(k, (score.get(k) || 0) + 100 - Math.min(i, 99));
        if (!row.has(k)) row.set(k, t);
    });
    return [...row.keys()].sort((a, b) => score.get(b) - score.get(a)).map(k => row.get(k));
}

/// What each catalogue can show; the page dims the rest.
export const CAPS = {
    listenbrainz: { world: true, country: true, genre: true, genreAlbums: true, similar: true },
    musicbrainz: { world: false, country: false, genre: false, genreAlbums: false, similar: false },
};

/// MusicBrainz: the catalogue only.
export function createMusicBrainzClient({
    getJson = defaultGetJson(), now = () => Date.now(), sleep = wait,
    cache = createDiskCache({ key: MB_CACHE_STORE, now, maxChars: 1_500_000 }), pacer = createPacer({ gap: 1100, now }),
} = {}) {
    const get = createAsker({ who: 'MusicBrainz', getJson, cache, pacer, keepFor: mbKeep, sleep });
    const M = musicBrainz({ get });
    const noCharts = () => { throw cannot(say('mbNoCharts')); };
    const noSimilar = () => { throw cannot(say('mbNoSimilar')); };
    const METHODS = {
        'chart.gettoptracks': noCharts, 'chart.gettopartists': noCharts,
        'tag.gettoptracks': noCharts, 'tag.gettopartists': noCharts, 'tag.gettopalbums': noCharts,
        'geo.gettoptracks': noCharts, 'geo.gettopartists': noCharts,
        'track.search': M.searchTracks, 'artist.search': M.searchArtists, 'album.search': M.searchAlbums,
        'artist.gettoptracks': M.artistTracks, 'artist.gettopalbums': M.artistAlbums,
        'artist.getsimilar': noSimilar, 'track.getsimilar': noSimilar,
        'artist.getinfo': M.artistInfo, 'album.getinfo': M.albumInfo, 'track.getinfo': M.trackInfo,
    };
    return {
        id: 'musicbrainz', caps: CAPS.musicbrainz,
        async call(method, params = {}) {
            const fn = METHODS[String(method).toLowerCase()];
            return fn ? fn(params || {}) : { items: [], pages: 1 };
        },
        forget: () => cache.clear(),
    };
}

/// ListenBrainz, with MusicBrainz for search, artist info and albums.
export function createListenBrainzClient({
    getJson = defaultGetJson(), now = () => Date.now(), sleep = wait,
    // The two ask caches share the page's ~5 M characters with the settings: 1.5 M each.
    cache = createDiskCache({ key: LB_CACHE_STORE, now, maxChars: 1_500_000 }),
    mbCache = createDiskCache({ key: MB_CACHE_STORE, now, maxChars: 1_500_000 }),
    lists = createIdbCache({ name: LIST_CACHE_STORE, now }),
    pacer = createPacer({ gap: 350, now }), mbPacer = createPacer({ gap: 1100, now }),
    range = 'week',
    hasToken = appHasToken,
} = {}) {
    const lbGet = createAsker({ who: 'ListenBrainz', getJson, cache, pacer, keepFor: lbKeep, sleep });
    const M = musicBrainz({ get: createAsker({ who: 'MusicBrainz', getJson, cache: mbCache, pacer: mbPacer, keepFor: mbKeep, sleep }) });
    let tokenAsk = null;
    const signedIn = () => (tokenAsk ??= Promise.resolve().then(() => hasToken()).catch(() => false));
    const lb = (path, q = {}, o) => lbGet(`${LB_API}${path}${qs(q)}`, o);
    const appleGet = createAsker({ who: 'Apple Music', getJson, cache, pacer, keepFor: () => DAY / 2, sleep });
    // Only the songs are kept, not Apple's whole answer: 16 charts stay small.
    const appleSongs = j => (Array.isArray(j) ? j : list(j?.feed?.results).map(appleTrack).filter(t => t.name && t.artist));
    async function appleCountry(cc) {
        return appleSongs(await appleGet(`${APPLE_FEED}${cc}/music/most-played/100/songs.json`, { shrink: appleSongs }));
    }
    const itunesSongs = j => (Array.isArray(j) ? j : list(j?.feed?.entry ?? []).map(itunesTrack).filter(t => t.name && t.artist));
    /// The iTunes Store's chart of genre `id` in country `cc`: up to 100 songs.
    async function itunesGenre(cc, id) {
        return itunesSongs(await appleGet(`${ITUNES_FEED}${cc}/rss/topsongs/limit=100/genre=${id}/json`, { shrink: itunesSongs }));
    }
    const appleMusicSongs = h => (Array.isArray(h) ? h : appleMusicChart(h) || []);
    const appleMusicAlbumRows = h => (Array.isArray(h) ? h : appleMusicAlbums(h) || []);
    /// Apple Music's "Top 100: Global".
    async function appleGlobal() {
        const all = appleMusicSongs(await appleGet(APPLE_GLOBAL, { shrink: appleMusicSongs, text: true }));
        if (!all.length) throw nothing('Apple Music');
        return all;
    }
    /// Apple Music's albums chart of genre `id` in the country (none: APPLE_GENRE_WORLD's).
    async function appleMusicGenreAlbums(cc, id) {
        return appleMusicAlbumRows(await appleGet(appleMusicAlbumsUrl(cc || APPLE_GENRE_WORLD, id), { shrink: appleMusicAlbumRows, text: true }));
    }
    /// Apple Music's chart of genre `id` in country `cc`: 50 songs, in its order.
    async function appleMusicGenre(cc, id) {
        return appleMusicSongs(await appleGet(appleMusicChartUrl(cc, id), { shrink: appleMusicSongs, text: true }));
    }
    let appleAll = null, appleAt = 0;
    async function appleWorld() {
        if (appleAll && now() - appleAt < 6 * 3600e3) return appleAll;
        const charts = [];
        for (const cc of APPLE_COUNTRIES) { try { charts.push(await appleCountry(cc)); } catch (_) {} }
        const all = appleMerge(charts);
        if (!all.length) throw nothing('Apple Music');
        appleAll = all; appleAt = now();
        return all;
    }
    const appleCode = country => (COUNTRY_CODES[country]?.[0] || '').toLowerCase();

    /// Recordings by their ids, with names, artist and cover (50 an ask).
    async function recordings(mbids) {
        const out = [];
        const ids = [...new Set(list(mbids).filter(Boolean))];
        for (let i = 0; i < ids.length; i += 50) {
            const part = ids.slice(i, i + 50);
            const j = await lb('metadata/recording/', { recording_mbids: part.join(','), inc: 'artist release' });
            for (const id of part) if (j?.[id]) out.push(lbMetaTrack(id, j[id]));
        }
        return out.filter(t => t.name);
    }
    const slice = (all, p) => {
        const limit = Number(p.limit) || 50;
        const page = Number(p.page) || 1;
        return { items: all.slice((page - 1) * limit, page * limit), pages: Math.max(1, Math.ceil(all.length / limit)) };
    };
    const statsPage = async (kind, p, shape, key) => {
        const limit = Math.min(Number(p.limit) || 50, 100);
        const page = Number(p.page) || 1;
        const j = await lb(`stats/sitewide/${kind}`, { count: limit, offset: (page - 1) * limit, range });
        const pl = j?.payload || {};
        const total = Number(pl[`total_${key}_count`]) || 0;
        return { items: list(pl[kind.replace('-', '_')]).map(shape), pages: Math.max(1, Math.min(Math.ceil(total / limit), 10)) };
    };
    /// The world's tracks: the week's 500 most played, at most PER_ARTIST
    /// of one artist (a new album's fans otherwise fill the whole chart:
    /// Anton 10.12, BTS ARIRANG), then paged.
    let world = null, worldAt = 0;
    async function worldTracks(p) {
        if (!world || now() - worldAt > 6 * 3600e3) {
            worldAt = now();
            const j = await lb('stats/sitewide/recordings', { count: 500, offset: 0, range });
            world = spread(uniqueTracks(list(j?.payload?.recordings).map(lbTrack)));
        }
        return slice(world, p);
    }
    /// A genre's popular tracks. LB Radio's tag pool is a random draw, and
    /// its popularity scale runs the other way (0: the most played; the old
    /// 60–100 gave a genre's least played songs: "the top does not work",
    /// Anton 11.12). So: the two most played bands of the pool, ranked by
    /// their listens, the songs truly of the genre kept, at most PER_ARTIST
    /// of one artist. The pool is kept a day, so the top holds still.
    const tagCache = new Map();
    async function allTimeTag(tag) {
        const k = fold(tag);
        if (tagCache.has(k)) return tagCache.get(k);
        const kept0 = await lists.get(`all|${k}`);
        if (kept0) { tagCache.set(k, kept0); return kept0; }
        const ids = [];
        for (const [begin, end] of TAG_BANDS) {
            const j = await lb('lb-radio/tags', { tag: lbTagOf(tag), operator: 'or', pop_begin: begin, pop_end: end, count: 1000 },
                { shrink: a => list(a).map(r => ({ recording_mbid: r?.recording_mbid })) });
            await sleep(TAG_GAP);
            for (const r of list(j)) if (r?.recording_mbid) ids.push(r.recording_mbid);
        }
        const pool = [...new Set(ids)];
        let counts = new Map();
        try { counts = await listensOf('recording', pool); } catch (_) {}
        await sleep(TAG_GAP);
        const ranked = pool.sort((a, b) => (counts.get(b) || 0) - (counts.get(a) || 0));
        const want = genreWords(tag);
        const kept = [], loose = [];
        for (let i = 0; i < Math.min(ranked.length, TAG_LOOK); i += 50) {
            const part = ranked.slice(i, i + 50);
            const j = await lb('metadata/recording/', { recording_mbids: part.join(','), inc: 'artist tag release' });
            for (const id of part) {
                if (!j?.[id]) continue;
                const t = { ...lbMetaTrack(id, j[id]), listeners: counts.has(id) ? counts.get(id) : null };
                if (t.name) (ofGenre(j[id], want) ? kept : loose).push(t);
            }
            if (spread(kept).length >= TAG_TOP) break;
            await sleep(TAG_GAP);
        }
        // No song carries the genre plainly (a rare typed tag): the pool by
        // its listens, as LB Radio gives it.
        const items = spread(uniqueTracks(kept.length ? kept : loose)).slice(0, TAG_TOP);
        if (!items.length) throw nothing('ListenBrainz', 'noTag', { tag });
        tagCache.set(k, items);
        lists.set(`all|${k}`, items, 7 * DAY);
        return items;
    }
    /// A genre's top: what is played now (Apple's charts, the songs whose
    /// genre it is), then, when that is short (a rare genre), its all-time
    /// top of ListenBrainz below.
    /// A top once seen shows at once, however old: past its half day it is
    /// fetched again behind it, the page saying so, and swapped in when it
    /// comes (Anton 13.12: the genres loaded again every morning).
    const freshCache = new Map();
    const refreshing = new Set();
    const refreshed = () => globalThis.dispatchEvent?.(new CustomEvent(TOP_REFRESH_EVENT));
    async function tagTracks(tag, country = '') {
        const cc = country ? appleCode(country) : '';
        const k = `${fold(tag)}|${cc}`;
        if (freshCache.has(k)) return freshCache.get(k);
        const kept = await lists.get(`top4|${k}`);
        if (kept) {
            freshCache.set(k, kept);
            if (!(await lists.get(`top4t|${k}`)) && !refreshing.has(k)) {
                refreshing.add(k);
                fetchTag(tag, cc, k)
                    .then(items => { if (items.length) freshCache.set(k, items); })
                    .catch(() => {})
                    .finally(() => { refreshing.delete(k); refreshed(); });
            }
            return kept;
        }
        const items = await fetchTag(tag, cc, k);
        freshCache.set(k, items);
        return items;
    }
    /// The genre's top fetched (`tagTracks`): kept a month, fresh half a day.
    async function fetchTag(tag, cc, k) {
        const am = APPLE_MUSIC_GENRES[String(tag ?? '').trim().toLowerCase()];
        if (am) {
            // Apple Music's own chart of the genre, as it shows it: the chosen
            // country's, else APPLE_GENRE_WORLD's.
            let items = [];
            try { items = (await appleMusicGenre(cc || APPLE_GENRE_WORLD, am)).slice(0, TAG_TOP); } catch (_) {}
            if (items.length) {
                lists.set(`top4|${k}`, items, 30 * DAY);
                lists.set(`top4t|${k}`, 1, DAY / 2);
                return items;
            }
        }
        const g = appleGenreOf(tag);
        const id = ITUNES_GENRES[String(tag ?? '').trim().toLowerCase()];
        const charts = [];
        // The genre's own chart: the chosen country's, else the 16 countries' together.
        if (id) for (const c of cc ? [cc] : APPLE_COUNTRIES) { try { charts.push(await itunesGenre(c, id)); } catch (_) {} }
        // And the genre's songs among what is most played there now.
        try { charts.push((cc ? await appleCountry(cc) : await appleWorld()).filter(t => g.test(t.genre.toLowerCase()))); } catch (_) {}
        let items = spread(appleMerge(charts)).slice(0, TAG_TOP);
        // Nothing of it in Apple's charts at all: the genre's all-time top (a
        // genre Apple has no chart of); never mixed into a chart of now.
        if (!items.length) items = spread(await allTimeTag(tag)).slice(0, TAG_TOP);
        if (items.length) {
            lists.set(`top4|${k}`, items, 30 * DAY);
            lists.set(`top4t|${k}`, 1, DAY / 2);
        }
        return items;
    }
    /// Listens of many recordings, artists or release groups (`kind`), by id.
    async function listensOf(kind, ids) {
        const key = `${kind.replace('-', '_')}_mbids`;
        const all = [...new Set(list(ids).filter(Boolean))];
        const counts = new Map();
        for (let i = 0; i < all.length; i += 500) {
            const j = await lb(`popularity/${kind}`, {}, { body: { [key]: all.slice(i, i + 500) } });
            for (const r of list(j)) {
                const id = r?.[key.slice(0, -1)];
                if (id) counts.set(id, Number(r.total_listen_count) || 0);
            }
        }
        return counts;
    }
    /// A search for tracks: ListenBrainz's labs search (canonical
    /// recordings, typos forgiven) and MusicBrainz's index (each word in the
    /// title or the artist's name) together, by their listens; MusicBrainz's
    /// plain search when both find nothing.
    async function searchTracks(p) {
        const words = searchWords(p.track);
        const front = (rel, size) => (rel ? `${CAA}release/${rel}/front-${size}` : '');
        const [labs, mbj] = await Promise.all([
            lbGet(`${LB_LABS}recording-search/json${qs({ query: p.track })}`).catch(() => []),
            words.length
                ? M.mb('recording', { query: fieldedQuery(queryWords(p.track), 'recording', ' AND video:false'), limit: 100 }).catch(() => null)
                : null,
        ]);
        const labsRows = list(labs).filter(r => r?.recording_mbid && r.recording_name).map(r => ({
            ...lbTrack({ ...r, artist_name: r.artist_credit_name }),
            image: front(r.release_mbid, 250), coverXl: front(r.release_mbid, 1200),
        }));
        const mbRows = list(mbj?.recordings).map(mbTrack);
        if (!labsRows.length && !mbRows.length) return M.searchTracks(p);
        let counts = new Map();
        try { counts = await listensOf('recording', [...labsRows, ...mbRows].map(t => t.mbid)); } catch (_) {}
        return slice(mergeFound(words, labsRows, mbRows, counts), p);
    }
    /// A search for artists: MusicBrainz's, the exact name first, then by listens.
    async function searchArtists(p) {
        const r = await M.searchArtists(p);
        let counts = new Map();
        try { counts = await listensOf('artist', r.items.map(a => a.mbid)); } catch (_) {}
        return { ...r, items: rankArtists(p.artist, r.items.map(a => ({ ...a, listeners: counts.get(a.mbid) ?? null }))) };
    }
    const groupKey = t => t.rg || `${fold(t.artist)}\u0001${fold(t.album)}`;

    // An artist's popular recordings: the answer can be a megabyte; the
    // first 150 rows are kept.
    const KEEP_REC = ['recording_name', 'artist_name', 'release_name', 'caa_release_mbid', 'caa_id', 'recording_mbid', 'total_listen_count', 'length'];
    const shrinkRows = (j, keep, n = 150) => list(j).slice(0, n).map(r => Object.fromEntries(keep.filter(k => r?.[k] != null).map(k => [k, r[k]])));
    const topRecordings = mbid => lb(`popularity/top-recordings-for-artist/${mbid}`, {}, { shrink: j => shrinkRows(j, KEEP_REC) });

    /// The artist's popular part by LB Radio: its recordings in the top
    /// popularity bands (a sample of each, up to 100), with their listens.
    /// Two cheap asks; the hits are in the first.
    async function radioPool(mbid) {
        const out = [];
        for (const [b, e] of [[90, 100], [70, 90]]) {
            const j = await lb(`lb-radio/artist/${mbid}`, { mode: 'easy', max_similar_artists: 0, max_recordings_per_artist: 100, pop_begin: b, pop_end: e }, {
                shrink: j => Object.fromEntries(Object.entries(j || {}).map(([k, v]) => [k, list(v).map(r => ({ recording_mbid: r?.recording_mbid, total_listen_count: r?.total_listen_count }))])),
            });
            out.push(...Object.entries(j || {}).filter(([k]) => k === mbid).flatMap(([, v]) => list(v)).filter(r => r?.recording_mbid));
        }
        return out;
    }
    /// The artist's recordings by MusicBrainz, up to BROWSE_MAX (its
    /// browse goes by title, A to Z: a part would miss the hits of the
    /// later letters).
    const BROWSE_MAX = 1000;
    async function browseRecordings(mbid) {
        const out = [];
        for (let off = 0; off < BROWSE_MAX; off += 100) {
            const j = await M.mb('recording', { artist: mbid, limit: 100, offset: off }, {
                shrink: j => ({ 'recording-count': j?.['recording-count'], recordings: list(j?.recordings).map(r => ({ id: r?.id, title: r?.title, length: r?.length, disambiguation: r?.disambiguation || undefined, video: r?.video || undefined })) }),
            });
            out.push(...list(j?.recordings).filter(r => r?.id && !r.video));
            if (off + 100 >= (Number(j?.['recording-count']) || 0)) break;
        }
        return out;
    }
    /// An artist's top tracks: ListenBrainz's own list (it refuses it for
    /// some artists to anonymous asks, 401), else the artist's recordings
    /// (by MusicBrainz when `deep`, and LB Radio's popular bands) ranked by
    /// their listens on ListenBrainz; one row a song.
    const topCache = new Map();
    async function artistTop(a, deep = true) {
        const k = `${a.id}\u0001${deep}`;
        if (topCache.has(k)) return topCache.get(k);
        let out = null;
        try { out = topSongs(list(await topRecordings(a.id)).map(lbTrack)); } catch (_) {}
        if (!out?.length) {
            const pool = new Map();
            const browsed = deep ? await browseRecordings(a.id) : [];
            for (const r of browsed) pool.set(r.id, { title: r.title, length: r.length, dis: r.disambiguation || '', listens: null });
            let radio = [];
            try { radio = await radioPool(a.id); } catch (e) { if (!browsed.length) throw e; }
            for (const r of radio) pool.set(r.recording_mbid, { ...(pool.get(r.recording_mbid) || {}), listens: Number(r.total_listen_count) || 0 });
            const counts = browsed.length ? await listensOf('recording', [...pool.keys()]) : new Map();
            for (const [id, n] of counts) { const v = pool.get(id); if (v) v.listens = n; }
            const best = [...pool.entries()].filter(([, v]) => v.listens > 0).sort((x, y) => y[1].listens - x[1].listens).slice(0, 150);
            const meta = new Map((await recordings(best.map(([id]) => id))).map(t => [t.mbid, t]));
            out = topSongs(best.map(([id, v]) => ({
                ...(meta.get(id) || { name: v.title || '', artist: a.name, album: '', url: `${MB_HOME}recording/${id}`, image: '', coverXl: '', playcount: null, match: null, mbid: id, duration: v.length ? Math.round(v.length / 1000) : null }),
                dis: v.dis || '', listeners: v.listens,
            })));
        }
        topCache.set(k, out);
        return out;
    }
    /// An artist's albums ranked by their listens (MusicBrainz's albums,
    /// ListenBrainz's popularity); ListenBrainz's own list first when signed in.
    async function artistTopAlbums(a) {
        if (await signedIn()) {
            try {
                const all = list(await lb(`popularity/top-release-groups-for-artist/${a.id}`)).map(lbGroup).map(g => ({ ...g, artist: g.artist || a.name }));
                if (all.length) return all;
            } catch (_) {}
        }
        const groups = [];
        for (let off = 0; off < 300; off += 100) {
            const j = await M.mb('release-group', { artist: a.id, type: 'album', limit: 100, offset: off });
            groups.push(...list(j?.['release-groups']));
            if (off + 100 >= (Number(j?.['release-group-count']) || 0)) break;
        }
        let counts = new Map();
        try { counts = await listensOf('release-group', groups.map(g => g.id)); } catch (_) {}
        return rankAlbums(groups, counts, a.name);
    }

    /// The most played artists on ListenBrainz with their country, once a
    /// week: big countries' stars, whom a search by country may miss.
    async function globalArtists() {
        const s = await lb('stats/sitewide/artists', { count: 500, range: 'year' }, {
            shrink: j => ({ payload: { artists: list(j?.payload?.artists).map(a => ({ artist_mbid: a.artist_mbid, artist_name: a.artist_name })) } }),
        });
        const all = list(s?.payload?.artists).filter(a => a.artist_mbid);
        const out = [];
        for (let i = 0; i < all.length; i += 50) {
            const part = all.slice(i, i + 50).map(a => a.artist_mbid);
            const m = await lb('metadata/artist/', { artist_mbids: part.join(',') }, {
                shrink: j => list(j).map(a => ({ artist_mbid: a.artist_mbid || a.mbid, name: a.name, area: a.area || '' })),
            });
            out.push(...list(m));
        }
        return out;
    }
    /// A country's artists: those MusicBrainz places there (tagged ones,
    /// up to 500), and the world's most played from there; ranked by
    /// their listens on ListenBrainz.
    const countryCache = new Map();
    async function countryArtists(country) {
        const [code, area] = COUNTRY_CODES[country] || [];
        if (!code) throw cannot(say('noCountry', { country }));
        if (countryCache.has(code)) return countryCache.get(code);
        const pool = new Map();
        for (let off = 0; off < 500; off += 100) {
            const j = await M.mb('artist', { query: `country:${code} AND tag:*`, limit: 100, offset: off });
            for (const a of list(j?.artists)) if (a?.id) pool.set(a.id, a.name);
            if (off + 100 >= (Number(j?.count) || 0)) break;
        }
        try {
            for (const a of await globalArtists()) if (a.artist_mbid && areaKey(a.area) === areaKey(area)) pool.set(a.artist_mbid, a.name);
        } catch (_) {}
        const ids = [...pool.keys()];
        const counts = new Map();
        for (let i = 0; i < ids.length; i += 200) {
            const part = ids.slice(i, i + 200);
            const j = await lb('popularity/artist', {}, { body: { artist_mbids: part } });
            for (const r of list(j)) if (r?.artist_mbid) counts.set(r.artist_mbid, Number(r.total_listen_count) || 0);
        }
        const items = ids.filter(id => counts.get(id) > 0).sort((a, b) => counts.get(b) - counts.get(a)).slice(0, 100)
            .map(id => ({ ...lbArtist({ artist_mbid: id, name: pool.get(id) }), listeners: counts.get(id) }));
        if (!items.length) throw nothing('ListenBrainz', 'noCountryArtists', { country });
        countryCache.set(code, items);
        return items;
    }
    /// A country's tracks: its 15 most played artists, their 4 best each,
    /// taken in rounds so no artist fills the top.
    async function countryTracks(country) {
        const arts = (await countryArtists(country)).slice(0, 15);
        const lists = [];
        for (const a of arts) {
            try { lists.push((await artistTop({ id: a.mbid, name: a.name }, false)).slice(0, 4)); } catch (_) { lists.push([]); }
        }
        const out = [];
        for (let i = 0; i < 4; i++) for (const l of lists) if (l[i]) out.push(l[i]);
        return out;
    }

    /// What MusicBrainz answers in place of a list ListenBrainz refused.
    const LB_REFUSED_TO_MB = { 'artist.gettoptracks': 'artistTracks', 'artist.gettopalbums': 'artistAlbums' };
    const METHODS = {
        // The charts as Apple Music shows them, in its order (Anton 21.12):
        // the world's its "Top 100: Global", a country's its "Top Songs" there
        // (Apple's feed of it), a genre's its chart of the genre; the artists
        // those charts' own, by their best song. ListenBrainz where Apple has none.
        'chart.gettoptracks': async p => {
            try { return slice(await appleGlobal(), p); } catch (_) {}
            try { const a = spread(await appleWorld()); if (a.length) return slice(a, p); } catch (_) {}
            return worldTracks(p);
        },
        'chart.gettopartists': async p => {
            try { const a = chartArtists(await appleGlobal()); if (a.length) return slice(a, p); } catch (_) {}
            return statsPage('artists', p, lbArtist, 'artist');
        },
        'geo.gettoptracks': async p => {
            const cc = appleCode(p.country);
            if (cc) try { const a = await appleCountry(cc); if (a.length) return slice(a, p); } catch (_) {}
            return slice(await countryTracks(p.country), p);
        },
        'geo.gettopartists': async p => {
            const cc = appleCode(p.country);
            if (cc) try { const a = chartArtists(await appleCountry(cc)); if (a.length) return slice(a, p); } catch (_) {}
            return slice(await countryArtists(p.country), p);
        },
        'tag.gettoptracks': async p => slice(await tagTracks(p.tag, p.country), p),
        'tag.gettopartists': async p => {
            const seen = new Map();
            for (const t of await tagTracks(p.tag, p.country)) {
                const name = t.lead || t.artist;
                const k = fold(name);
                if (k && !seen.has(k)) seen.set(k, { name, url: t.artistUrl || (t.artistMbid ? `${LB_HOME}artist/${t.artistMbid}` : ''), image: '', listeners: null, match: null, mbid: t.artistMbid });
            }
            return { items: [...seen.values()], pages: 1 };
        },
        'tag.gettopalbums': async p => {
            const am = APPLE_MUSIC_GENRES[String(p.tag ?? '').trim().toLowerCase()];
            if (am) try { const a = await appleMusicGenreAlbums(p.country ? appleCode(p.country) : '', am); if (a.length) return { items: a.slice(0, TAG_TOP), pages: 1 }; } catch (_) {}
            const seen = new Map();
            for (const t of await allTimeTag(p.tag)) {
                const k = groupKey(t);
                if (t.album && !seen.has(k)) seen.set(k, { name: t.album, artist: t.artist, url: t.rg ? `${MB_HOME}release-group/${t.rg}` : '', image: t.image, playcount: null, mbid: t.rg });
            }
            return { items: [...seen.values()], pages: 1 };
        },
        'track.search': searchTracks, 'artist.search': searchArtists, 'album.search': M.searchAlbums,
        'artist.gettoptracks': async p => slice(await artistTop(await M.artistOf(p.artist)), p),
        'artist.gettopalbums': async p => {
            const a = await M.artistOf(p.artist);
            const all = await artistTopAlbums(a);
            return all.length ? slice(all, p) : M.artistAlbums(p);
        },
        'artist.getsimilar': async p => {
            const a = await M.artistOf(p.artist);
            const j = await lbGet(`${LB_LABS}similar-artists/json${qs({ artist_mbids: a.id, algorithm: LB_SIMILAR_ALGO })}`);
            const rows = list(j).filter(x => x?.artist_mbid && x.artist_mbid !== a.id);
            const top = Number(rows[0]?.score) || 1;
            return {
                items: rows.slice(0, Number(p.limit) || 60).map(x => ({ ...lbArtist({ artist_mbid: x.artist_mbid, name: x.name }), match: Math.min(1, (Number(x.score) || 0) / top) })),
                pages: 1,
            };
        },
        'track.getsimilar': async p => {
            const a = await M.artistOf(p.artist);
            const j = await lb(`lb-radio/artist/${a.id}`, { mode: 'easy', max_similar_artists: 12, max_recordings_per_artist: 6, pop_begin: 0, pop_end: 100 });
            const ids = [];
            // The seed artist's own tracks after the others', mixed in rounds.
            const groups = Object.entries(j || {}).sort(([x], [y]) => (x === a.id) - (y === a.id)).map(([, v]) => list(v));
            for (let i = 0; groups.some(g => g[i]); i++) for (const g of groups) if (g[i]) ids.push(g[i].recording_mbid);
            const items = (await recordings(ids)).filter(t => fold(t.name) !== fold(p.track));
            return { items: items.slice(0, Math.min(Number(p.limit) || 50, 100)), pages: 1 };
        },
        'artist.getinfo': M.artistInfo,
        'album.getinfo': M.albumInfo,
        'track.getinfo': M.trackInfo,
    };
    return {
        id: 'listenbrainz', caps: CAPS.listenbrainz,
        async call(method, params = {}) {
            const m = String(method).toLowerCase();
            const fn = METHODS[m];
            if (!fn) return { items: [], pages: 1 };
            try {
                return await fn(params || {});
            } catch (e) {
                // ListenBrainz shuts some lists to anonymous asks (401/403):
                // an artist's tracks and albums come from MusicBrainz then
                // (Anton 9.12), the rest says so in words.
                if (e?.status !== 401 && e?.status !== 403) throw e;
                const alt = LB_REFUSED_TO_MB[m];
                if (alt) return M[alt](params || {});
                throw cannot(say('lbAuth', { status: e.status }));
            }
        },
        __lists: lists,
        /// Whether the genre's top shown is being fetched again behind it.
        refreshingTag: (tag, country = '') => refreshing.has(`${fold(tag)}|${country ? appleCode(country) : ''}`),
        forget: () => { cache.clear(); mbCache.clear(); lists.clear(); topCache.clear(); freshCache.clear(); tagCache.clear(); appleAll = null; },
        /// The token was set or forgotten: asked again at the next list.
        tokenChanged: () => { tokenAsk = null; topCache.clear(); },
    };
}
