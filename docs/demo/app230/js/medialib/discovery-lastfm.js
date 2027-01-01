// ══════════════════════════════════════════════════════════════════════
// Discovery's window on Last.fm (its public API, read only): the charts of
// the world and of a country, the tops of a genre, search, the similar
// tracks, an artist's and an album's pages. The listener's own API key is
// kept in this app only (localStorage); nothing is sent but the asks below.
//
// The parsers turn Last.fm's several shapes of the same thing (an artist is
// { name } in a chart and a plain string in a search; one track of an album
// comes as an object, not a list) into one: a track { name, artist, album,
// url, image, listeners, playcount, match }, an artist { name, url, image,
// listeners }, an album { name, artist, url, image }.
// ══════════════════════════════════════════════════════════════════════

import { t as tr } from '../i18n.js';

export const API = 'https://ws.audioscrobbler.com/2.0/';
export const KEY_STORE = 'auraDiscoverKey';
export const KEY_PAGE = 'https://www.last.fm/api/account/create';

/// Last.fm's grey star, given where there is no picture: none.
const BLANK = '2a96cbd8b46e442fc41c2b86b821562f';

const list = x => (Array.isArray(x) ? x : x ? [x] : []);
const num = x => (x == null || x === '' ? null : Number(x) || 0);

/// The biggest picture of an `image` list up to `size` ('small', 'medium',
/// 'large', 'extralarge', 'mega'), or '' for none or the blank star.
export function pickImage(images, size = 'large') {
    const order = ['small', 'medium', 'large', 'extralarge', 'mega'];
    const cap = order.indexOf(size) < 0 ? 2 : order.indexOf(size);
    let best = '', rank = -1;
    for (const im of list(images)) {
        const url = (im && (im['#text'] || im.url)) || '';
        if (!url || url.includes(BLANK)) continue;
        const r = order.indexOf(im.size);
        if (r <= cap && r > rank) { best = url; rank = r; }
    }
    return best;
}

const artistName = a => (typeof a === 'string' ? a : a?.name || a?.['#text'] || '');

export function trackOf(t, extra = {}) {
    return {
        name: String(t?.name || ''),
        artist: artistName(t?.artist) || extra.artist || '',
        album: typeof t?.album === 'string' ? t.album : t?.album?.title || t?.album?.['#text'] || extra.album || '',
        url: t?.url || '',
        image: pickImage(t?.image) || extra.image || '',
        listeners: num(t?.listeners),
        playcount: num(t?.playcount),
        match: t?.match != null ? Number(t.match) : null,
        duration: num(t?.duration),
    };
}

export function artistOf(a) {
    return { name: String(a?.name || ''), url: a?.url || '', image: pickImage(a?.image), listeners: num(a?.listeners), match: a?.match != null ? Number(a.match) : null };
}

export function albumOf(a, extra = {}) {
    return {
        name: String(a?.name || a?.title || ''),
        artist: artistName(a?.artist) || extra.artist || '',
        url: a?.url || '',
        image: pickImage(a?.image, 'extralarge'),
        playcount: num(a?.playcount),
    };
}

/// How many pages a list has (Last.fm's @attr, or opensearch for a search).
export function pagesOf(o) {
    const at = o?.['@attr'];
    if (at?.totalPages) return Number(at.totalPages) || 1;
    const total = Number(o?.['opensearch:totalResults']) || 0;
    const per = Number(o?.['opensearch:itemsPerPage']) || 0;
    return per ? Math.max(1, Math.ceil(total / per)) : 1;
}

/// The answer of each method, as { items, pages }.
export const PARSE = {
    'chart.gettoptracks': j => ({ items: list(j?.tracks?.track).map(t => trackOf(t)), pages: pagesOf(j?.tracks) }),
    'chart.gettopartists': j => ({ items: list(j?.artists?.artist).map(artistOf), pages: pagesOf(j?.artists) }),
    'geo.gettoptracks': j => ({ items: list(j?.tracks?.track).map(t => trackOf(t)), pages: pagesOf(j?.tracks) }),
    'geo.gettopartists': j => ({ items: list(j?.topartists?.artist).map(artistOf), pages: pagesOf(j?.topartists) }),
    'tag.gettoptracks': j => ({ items: list(j?.tracks?.track).map(t => trackOf(t)), pages: pagesOf(j?.tracks) }),
    'tag.gettopartists': j => ({ items: list(j?.topartists?.artist).map(artistOf), pages: pagesOf(j?.topartists) }),
    'tag.gettopalbums': j => ({ items: list(j?.albums?.album).map(a => albumOf(a)), pages: pagesOf(j?.albums) }),
    'track.search': j => ({ items: list(j?.results?.trackmatches?.track).map(t => trackOf(t)), pages: pagesOf(j?.results) }),
    'artist.search': j => ({ items: list(j?.results?.artistmatches?.artist).map(artistOf), pages: pagesOf(j?.results) }),
    'album.search': j => ({ items: list(j?.results?.albummatches?.album).map(a => albumOf(a)), pages: pagesOf(j?.results) }),
    'track.getsimilar': j => ({ items: list(j?.similartracks?.track).map(t => trackOf(t)), pages: 1 }),
    'artist.gettoptracks': j => ({ items: list(j?.toptracks?.track).map(t => trackOf(t)), pages: pagesOf(j?.toptracks) }),
    'artist.gettopalbums': j => {
        const artist = j?.topalbums?.['@attr']?.artist || '';
        return { items: list(j?.topalbums?.album).map(a => albumOf(a, { artist })).filter(a => a.name && a.name !== '(null)'), pages: pagesOf(j?.topalbums) };
    },
    'artist.getsimilar': j => ({ items: list(j?.similarartists?.artist).map(artistOf), pages: 1 }),
    'album.getinfo': j => {
        const a = j?.album || {};
        const head = albumOf(a);
        const items = list(a?.tracks?.track).map(t => trackOf(t, { artist: head.artist, album: head.name, image: head.image }));
        return { items, pages: 1, album: head, tags: list(a?.tags?.tag).map(t => t.name).filter(Boolean) };
    },
    'track.getinfo': j => {
        const t = j?.track || {};
        return { items: [trackOf(t)], pages: 1, image: pickImage(t?.album?.image, 'large') };
    },
    'artist.getinfo': j => {
        const a = j?.artist || {};
        return {
            items: [], pages: 1,
            artist: { ...artistOf(a), listeners: num(a?.stats?.listeners), playcount: num(a?.stats?.playcount) },
            tags: list(a?.tags?.tag).map(t => t.name).filter(Boolean),
            similar: list(a?.similar?.artist).map(artistOf),
        };
    },
};

/// Last.fm's errors in words a listener can act on.
export function errorText(code, message) {
    if (code === 10 || code === 26) return tr('disc.lastfm.badKey');
    if (code === 29) return tr('disc.lastfm.slowDown');
    if (code === 6) return message || tr('disc.lastfm.notFound');
    if (code === 11 || code === 16) return tr('disc.lastfm.down');
    return message || tr('disc.lastfm.error', { code });
}

/// The address of one ask.
export function urlOf(method, params, key) {
    const u = new URLSearchParams({ method, api_key: key, format: 'json', autocorrect: '1' });
    for (const [k, v] of Object.entries(params || {})) if (v != null && v !== '') u.set(k, String(v));
    return `${API}?${u}`;
}

/// A client: `call(method, params)` resolves to the parsed answer (PARSE)
/// or throws an Error with the words of errorText. Answers are kept for
/// `ttl` ms, so going back and forth asks Last.fm once. `fetchFn` and
/// `getKey` are given for the tests.
export function createClient({ fetchFn = (...a) => fetch(...a), getKey = readKey, ttl = 10 * 60 * 1000, now = () => Date.now() } = {}) {
    const kept = new Map();
    async function call(method, params = {}) {
        const key = getKey();
        if (!key) { const e = new Error(tr('disc.lastfm.noKey')); e.noKey = true; throw e; }
        const m = method.toLowerCase();
        const url = urlOf(m, params, key);
        const hit = kept.get(url);
        if (hit && now() - hit.at < ttl) return hit.v;
        let r;
        try {
            r = await fetchFn(url, { headers: { Accept: 'application/json' } });
        } catch (_) {
            throw new Error(tr('disc.lastfm.offline'));
        }
        let j = null;
        try { j = await r.json(); } catch (_) {}
        if (j?.error) { const e = new Error(errorText(j.error, j.message)); e.code = j.error; throw e; }
        if (!r.ok || !j) throw new Error(r.status ? tr('disc.lastfm.answered', { status: r.status }) : tr('disc.lastfm.answeredNothing'));
        const v = (PARSE[m] || (x => ({ items: [], pages: 1, raw: x })))(j);
        kept.set(url, { at: now(), v });
        if (kept.size > 300) kept.delete(kept.keys().next().value);
        return v;
    }
    return { call, forget: () => kept.clear() };
}

export function readKey() {
    try { return (localStorage.getItem(KEY_STORE) || '').trim(); } catch (_) { return ''; }
}
export function writeKey(k) {
    try {
        const v = String(k || '').trim();
        if (v) localStorage.setItem(KEY_STORE, v); else localStorage.removeItem(KEY_STORE);
    } catch (_) {}
}
/// A key looks like 32 hex digits.
export const keyLooksRight = k => /^[0-9a-f]{32}$/i.test(String(k || '').trim());

/// The countries offered for the charts. Last.fm takes the ISO 3166-1
/// English names (its own spelling for a few); `label` is what is shown.
export const COUNTRIES = [
    ['United States', 'United States'], ['United Kingdom', 'United Kingdom'], ['Germany', 'Germany'], ['France', 'France'],
    ['Russian Federation', 'Russia'], ['Ukraine', 'Ukraine'], ['Belarus', 'Belarus'], ['Kazakhstan', 'Kazakhstan'],
    ['Poland', 'Poland'], ['Italy', 'Italy'], ['Spain', 'Spain'], ['Portugal', 'Portugal'], ['Netherlands', 'Netherlands'],
    ['Belgium', 'Belgium'], ['Sweden', 'Sweden'], ['Norway', 'Norway'], ['Finland', 'Finland'], ['Denmark', 'Denmark'],
    ['Czech Republic', 'Czechia'], ['Austria', 'Austria'], ['Switzerland', 'Switzerland'], ['Ireland', 'Ireland'],
    ['Greece', 'Greece'], ['Turkey', 'Turkey'], ['Israel', 'Israel'], ['Canada', 'Canada'], ['Mexico', 'Mexico'],
    ['Brazil', 'Brazil'], ['Argentina', 'Argentina'], ['Chile', 'Chile'], ['Colombia', 'Colombia'],
    ['Japan', 'Japan'], ['Korea, Republic of', 'South Korea'], ['China', 'China'], ['India', 'India'],
    ['Indonesia', 'Indonesia'], ['Philippines', 'Philippines'], ['Australia', 'Australia'], ['New Zealand', 'New Zealand'],
    ['South Africa', 'South Africa'],
].map(([name, label]) => ({ name, label }));

/// Genres offered as chips (Last.fm tags); any other can be typed.
export const GENRES = [
    'rock', 'pop', 'electronic', 'hip-hop', 'jazz', 'classical', 'metal', 'indie', 'alternative', 'ambient',
    'soul', 'rnb', 'blues', 'folk', 'punk', 'house', 'techno', 'trance', 'reggae', 'country', 'soundtrack',
    'synthpop', 'post-rock', 'progressive rock', 'lounge', 'chillout', 'dance', 'funk', 'disco', 'acoustic',
];

/// "1.2M", "34K", "980".
export function shortCount(n) {
    n = Number(n) || 0;
    if (n >= 1e6) return `${(n / 1e6).toFixed(n >= 1e7 ? 0 : 1).replace(/\.0$/, '')}M`;
    if (n >= 1e3) return `${(n / 1e3).toFixed(n >= 1e4 ? 0 : 1).replace(/\.0$/, '')}K`;
    return String(n);
}

/// What Discovery shows, as one ask of Last.fm: { method, params }.
/// `at`: { mode: 'chart', scope: 'world' | 'country' | 'genre', kind,
/// country, tag } | { mode: 'search', q, kind } | { mode: 'artist', name,
/// kind } | { mode: 'similar', track: { name, artist } } | { mode: 'album',
/// name, artist }. kind: 'tracks' | 'artists' | 'albums' | 'similar'.
export function askOf(at, page = 1, limit = 50) {
    const paged = p => ({ ...p, page, limit });
    switch (at?.mode) {
        case 'chart': {
            if (at.scope === 'country') {
                return at.kind === 'artists'
                    ? { method: 'geo.gettopartists', params: paged({ country: at.country }) }
                    : { method: 'geo.gettoptracks', params: paged({ country: at.country }) };
            }
            if (at.scope === 'genre') {
                // A genre in one country's chart (Anton 12.12); none: the 16 countries' together.
                const where = at.genreCountry ? { country: at.genreCountry } : {};
                if (at.kind === 'artists') return { method: 'tag.gettopartists', params: paged({ tag: at.tag, ...where }) };
                if (at.kind === 'albums') return { method: 'tag.gettopalbums', params: paged({ tag: at.tag, ...where }) };
                return { method: 'tag.gettoptracks', params: paged({ tag: at.tag, ...where }) };
            }
            return at.kind === 'artists'
                ? { method: 'chart.gettopartists', params: paged({}) }
                : { method: 'chart.gettoptracks', params: paged({}) };
        }
        case 'search':
            if (at.kind === 'artists') return { method: 'artist.search', params: paged({ artist: at.q }) };
            if (at.kind === 'albums') return { method: 'album.search', params: paged({ album: at.q }) };
            return { method: 'track.search', params: paged({ track: at.q }) };
        case 'artist':
            if (at.kind === 'albums') return { method: 'artist.gettopalbums', params: paged({ artist: at.name }) };
            if (at.kind === 'similar') return { method: 'artist.getsimilar', params: { artist: at.name, limit: 60 } };
            return { method: 'artist.gettoptracks', params: paged({ artist: at.name }) };
        case 'similar':
            return { method: 'track.getsimilar', params: { artist: at.track?.artist, track: at.track?.name, limit: 100 } };
        case 'album':
            return { method: 'album.getinfo', params: { artist: at.artist, album: at.name } };
        default:
            return { method: 'chart.gettoptracks', params: paged({}) };
    }
}

/// What a list holds: 'tracks', 'artists' or 'albums'.
export function shapeOf(at) {
    if (at?.mode === 'album' || at?.mode === 'similar') return 'tracks';
    if (at?.mode === 'artist') return at.kind === 'albums' ? 'albums' : at.kind === 'similar' ? 'artists' : 'tracks';
    return at?.kind === 'artists' ? 'artists' : at?.kind === 'albums' ? 'albums' : 'tracks';
}
