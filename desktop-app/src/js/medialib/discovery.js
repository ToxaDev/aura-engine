// ══════════════════════════════════════════════════════════════════════
// The library's Discovery page (Library window, model.js TOOLS): music
// found in open data (discovery-brainz.js: ListenBrainz and MusicBrainz,
// anonymous asks, no key) — the world's chart, music from a country, a
// genre's popular tracks, search, the tracks like one, an artist's and an
// album's pages — with, on every track, whether it is already in the
// library: then a click plays it. A track that is not in the library keeps
// its last column for a source the listener set up (discovery-sources.js):
// the page hands it "Artist - Title" and nothing more.
//
// Read only: the page asks the catalogue and the library's index, and
// plays what is in the library. It never writes, moves or deletes a file.
// ══════════════════════════════════════════════════════════════════════

import { lib, onMediaLibrary, rescan } from './api.js';
import { courier, courierCard, courierReady, welcomeDialog, connectBanner, needsWelcome } from './discovery-courier.js';
import { playPaths, queuePaths, addTarget, shownPlayingPath } from './play.js';
import { PRESS_EVENT } from './press.js';
import { resRank, initials } from './model.js';
import { rowActions } from './row-actions.js';
import { COUNTRIES, askOf, shapeOf, shortCount } from './discovery-lastfm.js';
import { createListenBrainzClient, createMusicBrainzClient, CAPS, LB_HOME, MB_HOME, GENRE_CHIPS as GENRES, mergeTracks } from './discovery-brainz.js';
import { createFinder, sameArtist } from './discovery-match.js';
import { readySources, allSources, onSources, offerFor } from './discovery-sources.js';
import { fetchQueue } from './restore.js';
import { t as tr } from '../i18n.js';

const AT_STORE = 'auraDiscoverAt';
/// Which catalogue Discovery reads: 'listenbrainz' | 'musicbrainz'.
export const CATALOG_STORE = 'auraDiscoverCatalog';

/// The catalogues, for the switch in Discovery settings: open data only
/// (Anton 9.12).
export const CATALOGS = {
    listenbrainz: {
        name: 'ListenBrainz', via: 'MusicBrainz & ListenBrainz', home: LB_HOME, open: tr('disc.cat.open'), count: tr('disc.cat.count'),
        what: tr('disc.cat.lbWhat'),
    },
    musicbrainz: {
        name: 'MusicBrainz', via: 'MusicBrainz', home: MB_HOME, open: tr('disc.cat.open'), count: tr('disc.cat.count'),
        what: tr('disc.cat.mbWhat'),
    },
};

/// A genre chip's words where its key is not them.
const GENRE_LABEL = { rnb: 'R&B', 'hip-hop': 'Hip-Hop', soul: tr('disc.genre.soul'), soundtrack: tr('disc.genre.soundtrack') };
const COVER_STORE = 'auraDiscoverCovers';

const TEXTS = {
    viaTip: n => tr('disc.viaTip', { n }),
    search: n => tr('disc.search', { n }),
    catalog: tr('disc.catalog'),
    lbToken: {
        label: tr('disc.lbToken.label'), hint: tr('disc.lbToken.hint'), check: tr('disc.lbToken.check'),
        valid: user => tr('disc.lbToken.valid', { user }), invalid: tr('disc.lbToken.invalid'),
        unreached: tr('disc.lbToken.unreached'), forgotten: tr('disc.lbToken.forgotten'), kept: tail => tr('disc.lbToken.kept', { tail }),
    },
    notHere: n => tr('disc.notHere', { n }),
    back: tr('disc.back'),
    credit: n => tr('disc.credit', { n }),
    crumb: { search: q => tr('disc.crumb.search', { q }), similar: t => tr('disc.crumb.similar', { name: t.name }) },
    count: { artists: n => tr('disc.count.artists', { count: n }), albums: n => tr('disc.count.albums', { count: n }) },
    scopes: { world: tr('disc.scope.world'), country: tr('disc.scope.country'), genre: tr('disc.scope.genre') },
    kinds: { tracks: tr('disc.kind.tracks'), artists: tr('disc.kind.artists'), albums: tr('disc.kind.albums'), similar: tr('disc.kind.similar') },
    otherGenre: tr('disc.otherGenre'),
    genreAsk: tr('disc.genreAsk'),
    loading: n => tr('disc.loading', { n }),
    nothing: n => tr('disc.nothing', { n }),
    more: tr('disc.more'),
    inLib: tr('disc.inLib'),
    notInLib: tr('disc.notInLib'),
    checking: '…',
    playLocal: n => tr('disc.playLocal', { n }),
    onlyLocal: tr('disc.onlyLocal'),
    found: (n, all) => tr('disc.found', { n, all }),
    listeners: tr('disc.listeners'),
    head: {
        world: kind => tr('disc.head.world', { kind: kind.toUpperCase() }),
        country: (kind, c) => tr('disc.head.country', { kind: kind.toUpperCase(), country: c.toUpperCase() }),
        genre: (kind, t) => tr('disc.head.genre', { kind: kind.toUpperCase(), tag: t.toUpperCase() }),
        search: q => tr('disc.head.search', { q }),
        similar: t => tr('disc.head.similar', { name: t.name, artist: t.artist }),
    },
    m: {
        play: tr('disc.m.play'), queue: tr('disc.m.queue'), similar: tr('disc.m.similar'), artist: n => tr('disc.m.artist', { n }),
        album: tr('disc.m.album'), artistLib: n => tr('disc.m.artistLib', { n }),
    },
    added: (n, where) => (n ? tr('disc.added', { count: n, where }) : tr('disc.alreadyIn', { where })),
    plays: tr('disc.plays'),
    settings: tr('disc.settings'),
    src: {
        title: tr('disc.src.title'),
        none: tr('disc.src.none'),
        offer: o => o.label || o.source.name,
        offerTip: o => tr('disc.src.offerTip', { name: o.source.name }),
        getPlay: tr('disc.src.getPlay'), play: tr('disc.src.play'),
        fetching: tr('disc.src.fetching'), queued: tr('disc.src.queued'), switching: tr('disc.src.switching'),
        failed: tr('disc.src.failed'),
        failedTip: why => tr('disc.src.failedTip', { why: why || tr('disc.src.failedWhy') }),
        ready: tr('disc.src.ready'), off: tr('disc.src.off'),
    },
    close: tr('disc.close'),
};

const ICON = {
    gear: '<svg viewBox="0 0 24 24" aria-hidden="true"><circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.7 1.7 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-1.8-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1.1-1.5 1.7 1.7 0 0 0-1.8.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0 .3-1.8 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.5-1.1 1.7 1.7 0 0 0-.3-1.8l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.8.3h.1a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.8-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.8v.1a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1z"/></svg>',
    back: '<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M10 3 5 8l5 5"/></svg>',
    close: '<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M4 4l8 8M12 4l-8 8"/></svg>',
    play: '<svg viewBox="0 0 10 12" aria-hidden="true"><path d="M1 1 9 6 1 11Z"/></svg>',
    get: '<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M8 2v8M4.5 7 8 10.5 11.5 7M3 13.5h10"/></svg>',
    out: '<svg viewBox="0 0 16 16" aria-hidden="true"><path d="M6 3H3v10h10v-3M9 3h4v4M13 3 7.5 8.5"/></svg>',
};
/// A button of an icon and words: the icon first.
function iconButton(cls, icon, text, tip) {
    const b = button(cls, null, tip);
    b.innerHTML = icon;
    if (text != null) b.append(el('span', null, text));
    return b;
}

function el(tag, cls, text) {
    const n = document.createElement(tag);
    if (cls) n.className = cls;
    if (text != null) n.textContent = text;
    return n;
}
const button = (cls, text, tip) => {
    const b = el('button', cls, text);
    b.type = 'button';
    if (tip) b.dataset.tip = tip;
    return b;
};
const store = {
    get: k => { try { return localStorage.getItem(k); } catch (_) { return null; } },
    set: (k, v) => { try { localStorage.setItem(k, v); } catch (_) {} },
};
const openExternal = url => {
    try { window.__TAURI__.shell.open(url); } catch (_) { try { window.open(url, '_blank', 'noopener'); } catch (_) {} }
};

// ── what lasts between visits of the page (the app's run) ──────────────
const clients = {};
const MAKE = { listenbrainz: createListenBrainzClient, musicbrainz: createMusicBrainzClient };
export const catalogId = () => { const c = store.get(CATALOG_STORE); return c in MAKE ? c : 'listenbrainz'; };
let client = null;
let cat = null;
function useCatalog(id) {
    const c = id in MAKE ? id : 'listenbrainz';
    if (!clients[c]) clients[c] = MAKE[c]();
    client = clients[c];
    cat = CATALOGS[c];
    client.caps = client.caps || CAPS[c];
    return c;
}
useCatalog(catalogId());
const finder = createFinder(q => lib('lib_search', { q }), t => resRank(t.tag));
let memory = null;   // { at, hist, fwd, top }

// Covers of tracks a list gave none for (track.getInfo's album
// picture), kept across runs, at most COVER_MAX.
const COVER_MAX = 1500;
let covers = null;
function coverStore() {
    if (!covers) {
        try { covers = new Map(Object.entries(JSON.parse(store.get(COVER_STORE) || '{}'))); } catch (_) { covers = new Map(); }
    }
    return covers;
}
let coverSave = 0;
function keepCover(k, url) {
    const m = coverStore();
    m.delete(k);
    m.set(k, url || '');
    while (m.size > COVER_MAX) m.delete(m.keys().next().value);
    clearTimeout(coverSave);
    coverSave = setTimeout(() => store.set(COVER_STORE, JSON.stringify(Object.fromEntries(m))), 1500);
}
// A few asks at a time, so the source is not asked faster than it likes.
const coverQ = [];
let coverBusy = 0;
function coverOf(t) {
    const k = `${t.artist}\u0001${t.name}`.toLowerCase();
    const m = coverStore();
    if (m.has(k)) return Promise.resolve(m.get(k));
    return new Promise(res => {
        coverQ.push({ t, k, res });
        pumpCovers();
    });
}
function pumpCovers() {
    while (coverBusy < 3 && coverQ.length) {
        const { t, k, res } = coverQ.shift();
        coverBusy++;
        client.call('track.getinfo', { artist: t.artist, track: t.name })
            .then(r => { keepCover(k, r.image || ''); res(r.image || ''); })
            .catch(() => res(''))
            .finally(() => { coverBusy--; setTimeout(pumpCovers, 120); });
    }
}

function defaultAt() {
    try {
        const a = JSON.parse(store.get(AT_STORE) || 'null');
        if (a?.mode === 'chart') return a;
    } catch (_) {}
    return { mode: 'chart', scope: 'world', kind: 'tracks', country: 'United States', tag: 'rock' };
}

/// An artist's round picture: the initials until the picture comes, and
/// they stay when there is none (open data has few pictures of artists).
function avatar(name, image) {
    const av = el('span', 'ml-ds-av', initials(name));
    if (image) {
        const im = el('img');
        im.alt = '';
        im.loading = 'lazy';
        im.decoding = 'async';
        im.draggable = false;
        im.addEventListener('load', () => av.classList.add('has-img'));
        im.addEventListener('error', () => im.remove());
        im.src = image;
        av.append(im);
    }
    return av;
}

/// The page's node (tools.js).
export function discoveryPage(ctx) {
    const node = el('div', 'ml-disc');
    const head = el('div', 'ml-ds-head');
    const bar = el('div', 'ml-ds-bar');
    const sum = el('div', 'ml-ds-sum');
    const list = el('div', 'ml-ds-list');
    const panel = el('div', 'ml-ds-set');
    panel.hidden = true;
    node.append(head, bar, sum, list, panel);
    // Soulseek not connected: a strip over the list; no account at all: the welcome window.
    const banner = connectBanner(courier, el, button, { onSettings: () => openSettings(), onAsk: () => welcome() });
    node.insertBefore(banner, bar);
    function welcome() {
        if (left || node.querySelector('.ml-ds-modal')) return;
        const w = welcomeDialog(courier, el, button, { onClose: () => ctx.leave?.() });
        node.append(w);
        w.querySelector('.ml-btn.pri')?.focus();
    }
    courierReady.then(() => { if (courier.known() && needsWelcome(courier.info())) welcome(); });

    const S = {
        at: memory?.at || defaultAt(),
        hist: memory?.hist || [],
        fwd: memory?.fwd || [],
        items: [], pages: 1, page: 1, loading: false, error: null,
        local: new Map(),      // item index → library track | null
        offers: new Map(),     // item index → offer
        getting: new Map(),    // item index → { state: 'fetching' | 'failed', why, pct, quality, size, speed }
        fresh: new Set(),      // paths downloaded on this page: Play on their rows until they play
        onlyLocal: store.get('auraDiscoverOnly') === '1',
        extra: null,           // header of an artist / album page
        seq: 0,
    };
    const keepTop = memory?.top || 0;
    let left = false;

    // ── the head: search and settings ───────────────────────────────────
    // In the Library window they stand in the window's head, where the
    // library's own search is, and its arrows and path walk the page's
    // places (`__nav`); elsewhere the page keeps a row of its own with Back.
    const inHead = !!ctx.head;
    const backB = iconButton('ml-ds-ib ml-ds-back', ICON.back, null, TEXTS.back);
    backB.setAttribute('aria-label', TEXTS.back);
    const sbox = el('label', 'ml-search ml-ds-search');
    sbox.innerHTML = '<svg viewBox="0 0 24 24"><circle cx="11" cy="11" r="7"/><path d="M20 20l-4-4"/></svg>';
    const q = el('input');
    q.type = 'search';
    q.placeholder = TEXTS.search(cat.name);
    q.spellcheck = false;
    sbox.append(q);
    const gear = iconButton('ml-ds-ib ml-ds-gear', ICON.gear, null, TEXTS.settings);
    gear.setAttribute('aria-label', TEXTS.settings);
    // Where the lists come from: a quiet link at the end of the summary
    // line, to the catalogue's site.
    const via = iconButton('ml-ds-via', ICON.out, '', '');
    via.addEventListener('click', () => openExternal(cat.home));
    function paintCatalog() {
        via.lastChild.textContent = TEXTS.credit(cat.via);
        via.dataset.tip = TEXTS.viaTip(cat.name);
        q.placeholder = TEXTS.search(cat.name);
    }
    paintCatalog();
    if (inHead) { head.hidden = true; node.__head = [sbox, gear]; }
    else head.append(backB, sbox, gear);

    backB.addEventListener('click', () => goBack());
    q.addEventListener('keydown', e => {
        if (e.key === 'Enter' && q.value.trim()) go({ mode: 'search', q: q.value.trim(), kind: S.at.mode === 'search' ? S.at.kind : 'tracks' });
        if (e.key === 'Escape') { q.value = ''; q.blur(); }
    });
    gear.addEventListener('click', () => (panel.hidden ? openSettings() : closeSettings()));

    // ── going places ────────────────────────────────────────────────────
    function go(at, { push = true } = {}) {
        if (push) { S.hist.push({ at: S.at, top: list.scrollTop }); S.fwd = []; }
        if (S.hist.length > 60) S.hist.shift();
        S.at = at;
        if (at.mode === 'chart') store.set(AT_STORE, JSON.stringify(at));
        load(0);
    }
    function goBack() {
        const h = S.hist.pop();
        if (!h) return false;
        S.fwd.push({ at: S.at, top: list.scrollTop });
        S.at = h.at;
        load(h.top);
        return true;
    }
    function goForward() {
        const h = S.fwd.pop();
        if (!h) return false;
        S.hist.push({ at: S.at, top: list.scrollTop });
        S.at = h.at;
        load(h.top);
        return true;
    }
    const goArtist = (name, kind) => go({ mode: 'artist', name, kind: kind === 'tracks' && caps().artistTracks === false ? 'albums' : kind || (caps().artistTracks === false ? 'albums' : 'tracks') });
    const goAlbum = (name, artist) => go({ mode: 'album', name, artist });
    const goSimilar = t => go({ mode: 'similar', track: { name: t.name, artist: t.artist } });
    /// The places after the page's name in the window's head.
    function crumbs() {
        const at = S.at;
        if (at.mode === 'search') return [{ text: TEXTS.crumb.search(at.q) }];
        if (at.mode === 'artist') return [{ text: at.name }];
        if (at.mode === 'album') return [{ text: at.artist, tap: () => goArtist(at.artist) }, { text: at.name }];
        if (at.mode === 'similar') return [{ text: TEXTS.crumb.similar(at.track) }];
        return [];
    }
    node.__nav = {
        canBack: () => S.hist.length > 0, back: goBack,
        canForward: () => S.fwd.length > 0, forward: goForward,
        home: () => go(defaultAt()),
        crumbs,
    };

    // ── the switches under the head ─────────────────────────────────────
    function chip(text, on, tap, cls = '', off = false) {
        const b = button(`ml-chip${on ? ' on' : ''}${cls ? ' ' + cls : ''}${off ? ' off' : ''}`, text, off ? TEXTS.notHere(cat.name) : null);
        if (off) b.disabled = true;
        else b.addEventListener('click', tap);
        return b;
    }
    const caps = () => client.caps || CAPS.listenbrainz;
    function kindChips(kinds) {
        const row = el('div', 'ml-ds-kinds');
        for (const k of kinds) {
            const off = (k === 'similar' && !caps().similar) || (k === 'albums' && S.at.mode === 'chart' && !caps().genreAlbums)
                || (k === 'tracks' && S.at.mode === 'artist' && caps().artistTracks === false);
            row.append(chip(TEXTS.kinds[k], S.at.kind === k, () => go({ ...S.at, kind: k }, { push: false }), '', off));
        }
        return row;
    }
    function paintBar() {
        bar.replaceChildren();
        const at = S.at;
        backB.disabled = !S.hist.length;
        ctx.navChanged?.();
        if (at.mode === 'chart') {
            const scopes = el('div', 'ml-ds-scopes');
            for (const s of ['world', 'country', 'genre']) {
                scopes.append(chip(TEXTS.scopes[s], at.scope === s, () => {
                    const kind = s !== 'genre' && at.kind === 'albums' ? 'tracks' : at.kind;
                    go({ ...at, scope: s, kind }, { push: false });
                }, '', !caps()[s]));
            }
            bar.append(scopes);
            if (at.scope === 'country') {
                const sel = el('select', 'ml-dp-sel ml-ds-country');
                for (const c of COUNTRIES) { const o = el('option', null, c.label); o.value = c.name; sel.append(o); }
                sel.value = at.country || 'United States';
                sel.addEventListener('change', () => go({ ...at, country: sel.value }, { push: false }));
                bar.append(sel);
            }
            bar.append(el('span', 'ml-grow'));
            bar.append(kindChips(at.scope === 'genre' ? ['tracks', 'artists', 'albums'] : ['tracks', 'artists']));
            if (at.scope === 'genre') {
                const g = el('div', 'ml-chips ml-ds-genres');
                const tags = GENRES.includes(at.tag) ? GENRES : [at.tag, ...GENRES];
                for (const t of tags) g.append(chip(GENRE_LABEL[t] || t, at.tag === t, () => go({ ...at, tag: t }, { push: false })));
                const other = el('input', 'ml-ds-tag');
                other.placeholder = TEXTS.otherGenre;
                other.title = TEXTS.genreAsk;
                other.addEventListener('keydown', e => {
                    if (e.key === 'Enter' && other.value.trim()) go({ ...at, tag: other.value.trim().toLowerCase() }, { push: false });
                });
                g.append(other);
                bar.append(g);
            }
        } else if (at.mode === 'search') {
            // The window's head names the search already.
            if (!inHead) bar.append(el('span', 'ml-ds-where', TEXTS.head.search(at.q)));
            bar.append(el('span', 'ml-grow'), kindChips(['tracks', 'artists', 'albums']));
        } else if (at.mode === 'artist') {
            bar.append(artistHead(at.name), el('span', 'ml-grow'), kindChips(['tracks', 'albums', 'similar']));
        } else if (at.mode === 'similar') {
            const w = el('span', 'ml-ds-where');
            w.append(el('span', null, tr('disc.like') + ' '), el('b', null, at.track.name), el('span', null, ' — '), artistLink(at.track.artist));
            bar.append(w);
        } else if (at.mode === 'album') {
            bar.append(albumHead());
        }
    }

    function artistLink(name, cls = 'ml-ds-alink') {
        const a = button(cls, name);
        a.addEventListener('click', e => { e.stopPropagation(); goArtist(name); });
        return a;
    }

    function artistHead(name) {
        const h = el('div', 'ml-ds-ahead');
        h.append(avatar(name, S.extra?.artist?.image));
        const mid = el('div', 'ml-ds-amid');
        if (inHead) h.classList.add('slim'); else mid.append(el('div', 'ml-ds-aname', name));
        const meta = el('div', 'ml-ds-ameta');
        const info = S.extra?.artist;
        if (info?.listeners) meta.append(el('span', null, `${shortCount(info.listeners)} ${cat.count}`));
        for (const t of (S.extra?.tags || []).slice(0, 5)) {
            const c = button('ml-ds-tagc', t);
            c.addEventListener('click', () => go({ mode: 'chart', scope: 'genre', kind: 'tracks', tag: t.toLowerCase(), country: defaultAt().country }));
            meta.append(c);
        }
        if (S.extra?.libArtist) meta.append(el('span', 'ml-ds-inlib', `${TEXTS.inLib} · ${TEXTS.count.albums(S.extra.libArtist.albums)}`));
        mid.append(meta);
        h.append(mid);
        return h;
    }

    function albumHead() {
        const a = S.extra?.album || { name: S.at.name, artist: S.at.artist };
        const h = el('div', 'ml-ds-ahead');
        const cv = el('div', 'ml-ds-alcv');
        if (a.image) { const i = el('img'); i.src = a.image; i.alt = ''; i.loading = 'lazy'; cv.append(i); } else cv.textContent = initials(a.name);
        const mid = el('div', 'ml-ds-amid');
        if (inHead) h.classList.add('slim'); else mid.append(el('div', 'ml-ds-aname', a.name));
        const meta = el('div', 'ml-ds-ameta');
        meta.append(artistLink(a.artist));
        for (const t of (S.extra?.tags || []).slice(0, 4)) meta.append(el('span', 'ml-ds-tagc', t));
        mid.append(meta);
        h.append(cv, mid);
        return h;
    }

    // ── loading ─────────────────────────────────────────────────────────
    async function load(top = 0, more = false) {
        const my = ++S.seq;
        S.error = null;
        if (!more) {
            S.items = []; S.page = 1; S.local = new Map(); S.offers = new Map(); S.getting = new Map(); S.extra = null;
            paintBar();
            paintSum();
            list.replaceChildren(el('div', 'ml-dp-note', TEXTS.loading(cat.name)));
        }
        S.loading = true;
        const ask = askOf(S.at, S.page);
        try {
            const [r, extra] = await Promise.all([
                client.call(ask.method, ask.params),
                more ? Promise.resolve(S.extra) : extraOf(S.at),
            ]);
            if (my !== S.seq || left) return;
            const from = S.items.length;
            // One row per song: a list (or its next page) can hold the same
            // song twice, as two recordings of it (Anton 9.12).
            S.items = S.items.concat(shapeOf(S.at) === 'tracks' ? mergeTracks(S.items, r.items) : r.items.filter(x => x.name));
            S.pages = r.pages || 1;
            if (!more) S.extra = { ...(extra || {}), ...(r.album ? { album: r.album, tags: r.tags } : {}) };
            S.loading = false;
            if (!more) paintBar();
            paintList(from);
            paintSum();
            if (!more && top) list.scrollTop = top;
            checkLocal(from, my);
        } catch (e) {
            if (my !== S.seq || left) return;
            S.loading = false;
            S.error = String(e?.message || e);
            if (!more) list.replaceChildren();
            list.append(el('div', `ml-dp-note${e?.unsupported ? '' : ' err'}`, S.error));
        }
    }

    /// The artist's words and whether the library has the artist.
    async function extraOf(at) {
        if (at.mode !== 'artist') return null;
        const out = {};
        try {
            const r = await client.call('artist.getinfo', { artist: at.name });
            out.artist = r.artist;
            out.tags = r.tags;
        } catch (_) {}
        try {
            const a = await lib('lib_artists', { q: at.name });
            out.libArtist = (a || []).find(x => sameArtist(x.name, at.name)) || null;
        } catch (_) {}
        return out;
    }

    /// Which tracks of the list from `from` on are in the library; the
    /// rows are painted again as the answers come.
    async function checkLocal(from, my) {
        if (shapeOf(S.at) !== 'tracks') return;
        const items = S.items.slice(from);
        await finder.findAll(items, (i, hit) => {
            if (my !== S.seq || left) return;
            S.local.set(from + i, hit);
            paintRow(from + i);
            paintSum();
            if (!hit && readySources().length) askOffer(from + i, my);
        });
        if (my === S.seq && !left) paintSum();
    }

    async function askOffer(i, my) {
        const o = await offerFor(S.items[i]);
        if (my !== S.seq || left || !o) return;
        S.offers.set(i, o);
        paintRow(i);
    }

    // ── painting ────────────────────────────────────────────────────────
    function paintSum() {
        sum.replaceChildren();
        const shape = shapeOf(S.at);
        if (shape !== 'tracks' || !S.items.length) {
            if (S.items.length) sum.append(el('span', 'ml-ds-found', TEXTS.count[shape](S.items.length)));
            sum.append(el('span', 'ml-grow'), via);
            return;
        }
        const known = [...S.local.values()];
        const hits = known.filter(Boolean).length;
        sum.append(el('span', 'ml-ds-found', known.length < S.items.length ? `${TEXTS.found(hits, S.items.length)} ${TEXTS.checking}` : TEXTS.found(hits, S.items.length)));
        const p = iconButton('ml-btn pri ml-ds-play', ICON.play, TEXTS.playLocal(hits));
        p.disabled = !hits;
        p.addEventListener('click', () => playLocal(0));
        const only = chip(TEXTS.onlyLocal, S.onlyLocal, () => {
            S.onlyLocal = !S.onlyLocal;
            store.set('auraDiscoverOnly', S.onlyLocal ? '1' : '0');
            paintSum();
            for (let i = 0; i < S.items.length; i++) paintRow(i);
        }, 'hr');
        sum.append(p, only, el('span', 'ml-grow'), via);
    }

    /// The library's copies of the list, in its order, from the item `i`.
    function playLocal(i) {
        const paths = [];
        let at = 0;
        S.items.forEach((t, k) => {
            const h = S.local.get(k);
            if (!h) return;
            if (k === i) at = paths.length;
            paths.push(h.path);
        });
        if (paths.length) playPaths(paths, { at }).catch(() => {});
    }

    function paintList(from) {
        if (from === 0) list.replaceChildren();
        list.querySelector('.ml-ds-more')?.remove();
        const shape = shapeOf(S.at);
        if (!S.items.length) { list.append(el('div', 'ml-dp-note', TEXTS.nothing(cat.name))); return; }
        let box = list.querySelector('.ml-ds-rows, .ml-ds-tiles');
        if (!box) {
            box = el('div', shape === 'albums' ? 'ml-ds-tiles' : 'ml-ds-rows');
            list.append(box);
        }
        for (let i = from; i < S.items.length; i++) {
            box.append(shape === 'albums' ? albumTile(S.items[i], i) : shape === 'artists' ? artistRow(S.items[i], i) : trackRow(S.items[i], i));
        }
        if (S.page < S.pages && askOf(S.at, 1).params.page) {
            const m = button('ml-btn ml-ds-more ml-dp-more', TEXTS.more);
            m.addEventListener('click', () => { S.page++; m.disabled = true; load(0, true); });
            list.append(m);
        }
    }

    function coverBox(t, cls = 'ml-ds-cv') {
        const box = el('div', cls);
        const put = url => {
            if (!url) { box.textContent = initials(t.album || t.name); return; }
            const img = el('img');
            img.alt = '';
            img.loading = 'lazy';
            img.decoding = 'async';
            img.draggable = false;
            img.src = url;
            img.addEventListener('error', () => { img.remove(); box.textContent = initials(t.name); }, { once: true });
            box.replaceChildren(img);
        };
        if (t.image) put(t.image);
        else {
            box.textContent = '';
            box.classList.add('wait');
            seen(box, () => coverOf(t).then(u => { box.classList.remove('wait'); put(u); }));
        }
        return box;
    }

    // The covers are asked for the rows that come into sight only.
    let io = null;
    function seen(elm, fn) {
        if (typeof IntersectionObserver === 'undefined') { fn(); return; }
        if (!io) {
            io = new IntersectionObserver(es => {
                for (const e of es) {
                    if (!e.isIntersecting) continue;
                    io.unobserve(e.target);
                    e.target.__seen?.();
                }
            }, { root: list, rootMargin: '200px' });
        }
        elm.__seen = fn;
        io.observe(elm);
    }

    function trackRow(t, i) {
        const r = el('div', 'ml-ds-row');
        r.dataset.i = i;
        fillTrackRow(r, t, i);
        return r;
    }

    function paintRow(i) {
        const r = list.querySelector(`.ml-ds-row[data-i="${i}"]`);
        if (!r) return;
        if (shapeOf(S.at) === 'tracks') fillTrackRow(r, S.items[i], i);
    }

    function fillTrackRow(r, t, i) {
        const hit = S.local.get(i);
        const known = S.local.has(i);
        r.replaceChildren();
        r.classList.toggle('local', !!hit);
        r.hidden = S.onlyLocal && known && !hit;
        let playing = false;
        try { playing = !!hit && shownPlayingPath(ctx.status?.()) === hit.path; } catch (_) {}
        r.classList.toggle('on-air', playing);
        r.append(el('span', 'ml-ds-n', String(i + 1)), coverBox(t));
        const mid = el('div', 'ml-ds-mid');
        mid.append(el('div', 'ml-ds-tn', t.name));
        const sub = el('div', 'ml-ds-sub');
        sub.append(artistLink(t.artist));
        if (t.album) sub.append(el('span', 'ml-ds-dot', ' · '), el('span', null, t.album));
        mid.append(sub);
        const stat = el('span', 'ml-ds-ls', t.listeners ? shortCount(t.listeners) : t.match != null ? `${Math.round(t.match * 100)}%` : '');
        if (t.listeners) stat.title = `${t.listeners.toLocaleString('en')} ${cat.count}`;
        const have = el('div', 'ml-ds-have');
        if (hit) {
            // In the library: the library's row actions, as in every track
            // list (Anton 10.12): format, length, Play (Pause while it
            // plays), Convert. Play stays in sight right after a download.
            have.append(rowActions({
                path: hit.path, tag: hit.tag, hiRes: hit.hiRes, name: t.name, durationS: hit.durationS,
                play: () => playLocal(i), toast: m => ctx.toast?.(m), menu: false, fresh: S.fresh.has(hit.path) && !playing,
            }));
            have.title = `${TEXTS.inLib.toLowerCase().replace(/^./, c => c.toUpperCase())}: ${hit.path}`;
        } else if (!known) {
            have.append(el('span', 'ml-ds-wait', TEXTS.checking));
        } else if (S.getting.get(i)?.state === 'fetching') {
            have.append(progressOf(S.getting.get(i)));
        } else if (S.getting.get(i)?.state === 'failed') {
            const b = button('ml-btn ml-ds-get failed', TEXTS.src.failed, TEXTS.src.failedTip(S.getting.get(i).why));
            b.addEventListener('click', e => { e.stopPropagation(); getAndPlay(t, i); });
            have.append(b);
        } else if (S.offers.get(i)) {
            const o = S.offers.get(i);
            const b = iconButton('ml-btn ml-ds-get', ICON.get, TEXTS.src.offer(o), TEXTS.src.offerTip(o));
            b.addEventListener('click', e => { e.stopPropagation(); getAndPlay(t, i); });
            have.append(b);
        } else {
            have.append(el('span', 'ml-ds-no', TEXTS.notInLib));
        }
        const more = button('ml-more', '⋯');
        const menu = pt => trackMenu(pt, t, i);
        more.addEventListener('click', e => { e.stopPropagation(); menu(more); });
        r.oncontextmenu = e => { e.preventDefault(); menu({ x: e.clientX, y: e.clientY }); };
        r.onclick = () => {
            if (S.local.get(i)) playLocal(i);
            else if (S.offers.get(i) || S.getting.get(i)?.state === 'failed') getAndPlay(t, i);
        };
        r.classList.toggle('can-get', !hit && !!S.offers.get(i) && S.getting.get(i)?.state !== 'fetching');
        r.append(mid, stat, have, more);
    }

    /// The track from the source that offers it into the library, then it
    /// plays: the row turns In library at once, the folders are read again
    /// so the library knows the file, and the player gets the path.
    async function getAndPlay(t, i) {
        if (S.getting.get(i)?.state === 'fetching') return;
        const my = S.seq;
        let o = S.offers.get(i);
        S.getting.set(i, { state: 'fetching' });
        paintRow(i);
        try {
            if (!o) {
                o = await offerFor(t);
                if (!o) throw new Error(tr('disc.noSource'));
                if (my === S.seq) S.offers.set(i, o);
            }
            // Soulseek's downloads go through the Library's queue (its panel
            // shows them, three at a time); other sources fetch at once.
            const viaQueue = o.source.id === 'courier' && fetchQueue;
            const follow = {
                track: t,
                onProgress: (p, s) => {
                    if (my !== S.seq || left) return;
                    const g = {
                        ...S.getting.get(i), state: 'fetching', started: true, pct: p, queued: s?.state === 'Queued', switching: s?.state === 'Switching',
                        quality: s?.quality ?? S.getting.get(i)?.quality, size: s?.size ?? S.getting.get(i)?.size, speed: s?.speed, peer: s?.peer ?? S.getting.get(i)?.peer, found: s?.found ?? S.getting.get(i)?.found,
                    };
                    S.getting.set(i, g);
                    // The row's bar is moved where it is: painting the row
                    // again each tick made the spinner jump.
                    if (!updateProgress(i, g)) paintRow(i);
                },
            };
            const r = viaQueue
                ? await fetchQueue.fetch({ track: t, origin: { kind: 'discovery' } }, follow)
                : await o.source.get(o, follow);
            if (my !== S.seq || left) { rescan().catch(() => {}); return; }
            S.getting.delete(i);
            S.local.set(i, { path: r.path, tag: r.tag || '', hiRes: false });
            S.fresh.add(r.path);
            paintRow(i);
            finder.forget();
            rescan().catch(() => {});
        } catch (e) {
            if (my !== S.seq || left) return;
            S.getting.set(i, { state: 'failed', why: String(e?.message || e) });
            paintRow(i);
        }
    }

    /// A download's look: a spinner while Soulseek is searched, then a bar
    /// with what is coming (format, size) and how fast.
    function progressOf(g) {
        const w = el('div', 'ml-ds-fetching');
        if (!g?.started) {
            w.append(el('span', 'ml-ds-spin'), el('span', 'ml-ds-pmeta', TEXTS.src.fetching));
            return w;
        }
        w.classList.add('bar');
        const track = el('div', 'ml-ds-pbar');
        track.append(el('i'));
        w.append(track, el('div', 'ml-ds-pmeta'));
        fillProgress(w, g);
        return w;
    }
    function fillProgress(w, g) {
        const bar = w.querySelector('.ml-ds-pbar i');
        if (bar) bar.style.transform = `scaleX(${Math.max(0, Math.min(1, g.pct || 0))})`;
        const parts = [g.quality, mbOf(g.size), g.switching ? TEXTS.src.switching : g.queued ? TEXTS.src.queued : g.speed ? `${mbOf(g.speed)}/s` : '', g.queued || g.switching ? '' : `${Math.round((g.pct || 0) * 100)}%`];
        w.querySelector('.ml-ds-pmeta').textContent = parts.filter(Boolean).join(' · ');
        w.classList.toggle('queued', !!g.queued);
        // Soulseek sends a file whole from one peer: which, and of how many copies.
        w.title = g.peer ? (g.found ? tr('disc.fromPeerOf', { peer: g.peer, found: g.found }) : tr('disc.fromPeer', { peer: g.peer })) : '';
    }
    /// Moves the bar of row `i` in place; false when it has none to move.
    function updateProgress(i, g) {
        const w = list.querySelector(`.ml-ds-row[data-i="${i}"] .ml-ds-fetching.bar`);
        if (!w) return false;
        fillProgress(w, g);
        return true;
    }
    const mbOf = b => (b > 0 ? (b >= 1e9 ? `${(b / 1e9).toFixed(2)} GB` : `${(b / 1e6).toFixed(b >= 1e8 ? 0 : 1)} MB`) : '');

    function trackMenu(pt, t, i) {
        const hit = S.local.get(i);
        const canGet = !hit && (S.offers.get(i) || S.getting.get(i)?.state === 'failed');
        ctx.menu?.(pt, [
            canGet && { text: TEXTS.src.getPlay, cls: 'pri', tap: () => getAndPlay(t, i) },
            canGet && { sep: true },
            hit && { text: TEXTS.m.play, cls: 'pri', tap: () => playLocal(i) },
            hit && { text: TEXTS.m.queue, tap: () => ctx.toast?.(TEXTS.added(queuePaths([hit.path]), addTarget().name)) },
            hit && { sep: true },
            caps().similar && { text: TEXTS.m.similar, tap: () => goSimilar(t) },
            { text: TEXTS.m.artist(t.artist), tap: () => goArtist(t.artist) },
            t.album && { text: TEXTS.m.album, tap: () => goAlbum(t.album, t.artist) },
            t.url && { sep: true },
            t.url && { text: cat.open, cls: 'dim', tap: () => openExternal(t.url) },
        ]);
    }

    function artistRow(a, i) {
        const r = el('div', 'ml-ds-row ml-ds-arow');
        r.dataset.i = i;
        const av = avatar(a.name, a.image);
        const mid = el('div', 'ml-ds-mid');
        mid.append(el('div', 'ml-ds-tn', a.name));
        const stat = el('span', 'ml-ds-ls', a.listeners ? shortCount(a.listeners) : a.match != null ? `${Math.round(a.match * 100)}%` : '');
        const have = el('div', 'ml-ds-have');
        lib('lib_artists', { q: a.name }).then(list2 => {
            const m = (list2 || []).find(x => sameArtist(x.name, a.name));
            if (m) have.append(el('span', 'ml-ds-inlib', `${TEXTS.inLib} · ${m.albums}`));
        }).catch(() => {});
        const more = button('ml-more', '⋯');
        const menu = pt => ctx.menu?.(pt, [
            { text: TEXTS.kinds.tracks, cls: 'pri', tap: () => goArtist(a.name, 'tracks') },
            { text: TEXTS.kinds.albums, tap: () => goArtist(a.name, 'albums') },
            caps().similar && { text: TEXTS.kinds.similar, tap: () => goArtist(a.name, 'similar') },
            a.url && { sep: true },
            a.url && { text: cat.open, cls: 'dim', tap: () => openExternal(a.url) },
        ]);
        more.addEventListener('click', e => { e.stopPropagation(); menu(more); });
        r.oncontextmenu = e => { e.preventDefault(); menu({ x: e.clientX, y: e.clientY }); };
        r.onclick = () => goArtist(a.name);
        r.append(el('span', 'ml-ds-n', String(i + 1)), av, mid, stat, have, more);
        return r;
    }

    function albumTile(a, i) {
        const t = button('ml-ds-tile');
        t.dataset.i = i;
        const cv = el('div', 'ml-ds-tcv');
        if (a.image) { const im = el('img'); im.src = a.image; im.alt = ''; im.loading = 'lazy'; im.draggable = false; cv.append(im); } else cv.textContent = initials(a.name);
        t.append(cv, el('div', 'ml-ds-tt', a.name), el('div', 'ml-ds-ta', a.artist));
        t.addEventListener('click', () => goAlbum(a.name, a.artist));
        return t;
    }

    // ── the sources ─────────────────────────────────────────────────────
    function sourcesCard() {
        const c = el('div', 'ml-ds-src');
        c.append(el('div', 'ml-dp-lbl', TEXTS.src.title));
        const all = allSources();
        if (!all.length) c.append(el('div', 'ml-ds-khint', TEXTS.src.none));
        for (const s of all) {
            const r = el('div', 'ml-ds-srow');
            let ok = false;
            try { ok = s.ready?.() !== false; } catch (_) {}
            const state = el('span', ok ? 'ml-ds-inlib' : 'ml-ds-no', ok ? TEXTS.src.ready : TEXTS.src.off);
            r.append(el('span', null, s.name || s.id), state);
            c.append(r);
            // Soulseek's own settings (login, password, the music folder) under its row.
            if (s.id === 'courier') {
                c.append(courierCard(s, el, button));
                s.onInfo?.(() => {
                    const on = s.ready?.() !== false;
                    state.className = on ? 'ml-ds-inlib' : 'ml-ds-no';
                    state.textContent = on ? TEXTS.src.ready : TEXTS.src.off;
                });
            }
        }
        return c;
    }

    /// The catalogue switch: ListenBrainz, MusicBrainz.
    function catalogCard() {
        const c = el('div', 'ml-ds-src ml-ds-cat');
        c.append(el('div', 'ml-dp-lbl', TEXTS.catalog));
        const now = catalogId();
        for (const [id, m] of Object.entries(CATALOGS)) {
            const r = el('label', 'ml-ds-share');
            const rb = el('input');
            rb.type = 'radio';
            rb.name = 'ml-ds-catalog';
            rb.value = id;
            rb.checked = id === now;
            rb.addEventListener('change', () => { if (rb.checked) switchCatalog(id); });
            const txt = el('div');
            txt.append(el('b', null, m.name), el('div', 'ml-ds-khint', m.what));
            r.append(rb, txt);
            c.append(r);
        }
        return c;
    }
    /// The optional ListenBrainz token (kept by the app, never by the page):
    /// lists ListenBrainz gives signed-in users only. Where there is an app.
    function tokenCard() {
        const invoke = window.__TAURI__?.core?.invoke;
        if (!invoke) return null;
        const T = TEXTS.lbToken;
        const c = el('div', 'ml-ds-src ml-ds-lbtoken');
        const row = el('div', 'ml-ds-krow');
        const inp = el('input', 'ml-ds-kin');
        inp.type = 'password';
        inp.autocomplete = 'off';
        inp.spellcheck = false;
        const go = button('ml-btn ml-ds-connect', T.check);
        row.append(el('span', 'ml-dp-lbl', T.label), inp, go);
        const sayEl = el('div', 'ml-ds-ksay');
        const say = (t, cls = '') => { sayEl.textContent = t; sayEl.className = `ml-ds-ksay ${cls}`; };
        c.append(row, el('div', 'ml-ds-khint', T.hint), sayEl);
        const shown = info => { inp.value = ''; inp.placeholder = info?.set ? T.kept(info.tail) : ''; };
        invoke('brainz_token_get').then(shown, () => {});
        const changed = () => { for (const k of Object.keys(clients)) clients[k].tokenChanged?.(); };
        go.addEventListener('click', async () => {
            go.disabled = true;
            say('');
            try {
                const typed = inp.value.trim();
                // An empty field forgets the kept token.
                if (!typed) { shown(await invoke('brainz_token_set', { token: null })); changed(); say(T.forgotten); return; }
                shown(await invoke('brainz_token_set', { token: typed }));
                const r = await invoke('brainz_token_check', { token: null });
                if (r?.valid) say(T.valid(r.user || ''), 'ok');
                else if (!r?.status || r.status >= 500 || r.status === 429) say(T.unreached, 'err');
                else { shown(await invoke('brainz_token_set', { token: null })); say(T.invalid, 'err'); }
                changed();
            } catch (e) {
                say(String(e?.message || e), 'err');
            } finally { go.disabled = false; }
        });
        inp.addEventListener('keydown', e => { if (e.key === 'Enter') go.click(); });
        return c;
    }
    function switchCatalog(id) {
        store.set(CATALOG_STORE, id);
        useCatalog(id);
        paintCatalog();
        S.hist = [];
        // A chart the new catalogue lacks: back to the world's.
        if (S.at.mode === 'chart' && !caps()[S.at.scope]) S.at = { ...S.at, scope: 'world', kind: 'tracks' };
        if (S.at.mode === 'artist' && S.at.kind === 'similar' && !caps().similar) S.at = { ...S.at, kind: 'tracks' };
        if (S.at.mode === 'artist' && S.at.kind === 'tracks' && caps().artistTracks === false) S.at = { ...S.at, kind: 'albums' };
        load(0);
    }

    function openSettings() {
        panel.replaceChildren();
        const box = el('div', 'ml-ds-setbox');
        const h = el('div', 'ml-ds-seth');
        const x = iconButton('ml-ds-ib', ICON.close, null, TEXTS.close);
        x.setAttribute('aria-label', TEXTS.close);
        x.addEventListener('click', closeSettings);
        h.append(el('span', 'ml-dp-title', TEXTS.settings), el('span', 'ml-grow'), x);
        box.append(h, catalogCard(), ...[tokenCard()].filter(Boolean), sourcesCard());
        panel.append(box);
        panel.hidden = false;
        gear.classList.add('on');
        x.focus();
        panel.onclick = e => { if (e.target === panel) closeSettings(); };
    }
    function closeSettings() { panel.hidden = true; gear.classList.remove('on'); }
    node.addEventListener('keydown', e => { if (e.key === 'Escape' && !panel.hidden) { e.stopPropagation(); closeSettings(); gear.focus(); } });

    // ── news: a scan that ends, a track that starts, a source ───────────
    const offLib = onMediaLibrary(ev => {
        if (ev.type === 'status' && ev.was?.scanning && !ev.status?.scanning) {
            finder.forget();
            if (shapeOf(S.at) === 'tracks' && S.items.length) { S.local = new Map(); checkLocal(0, S.seq); }
        }
        // A music folder added or removed: what Soulseek shares follows.
        if (ev.type === 'roots') courier.applySharing().catch(() => {});
    });
    const offSrc = onSources(() => { if (shapeOf(S.at) === 'tracks' && S.items.length) { S.offers = new Map(); checkLocal(0, S.seq); } });
    const paintAir = () => {
        if (left || shapeOf(S.at) !== 'tracks') return;
        let p = null;
        try { p = shownPlayingPath(ctx.status?.()); } catch (_) {}
        if (p === node.__air) return;
        node.__air = p;
        for (const [i, h] of S.local) if (h && (h.path === p || list.querySelector(`.ml-ds-row.on-air[data-i="${i}"]`))) paintRow(i);
    };
    // A Play press marks its row at once, not at the next tick (Anton 10.12).
    globalThis.addEventListener?.(PRESS_EVENT, paintAir);
    let airTimer = setInterval(paintAir, 1500);

    node.__after = () => load(keepTop);
    node.__refresh = () => {};
    node.__leave = () => {
        left = true;
        memory = { at: S.at, hist: S.hist, fwd: S.fwd, top: list.scrollTop };
        offLib(); offSrc();
        banner.destroy?.();
        clearInterval(airTimer);
        globalThis.removeEventListener?.(PRESS_EVENT, paintAir);
        io?.disconnect();
    };
    return node;
}
