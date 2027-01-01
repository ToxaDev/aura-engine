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

import { lib, onMediaLibrary, rescan, libStatus } from './api.js';
import { courier, courierCard, courierReady, welcomeDialog, connectBanner, needsWelcome } from './discovery-courier.js';
import { playPaths, queuePaths, addTarget, shownPlayingPath, playlists, addToPlaylist, playingPath, placeAfter } from './play.js';
import { togglePlayback, playFileAt, playerStatus, playerRepeat } from '../player.js';
import { createDiscoveryRun } from './discovery-run.js';
import { takeTurn, transportNow, notePick, picksNow } from './play-turn.js';
import { followStream, rowButton, playStream, playGrowingFrom, growingUrl, airKey, growingOnAir } from './stream-play.js';
import { airRow, streamJobs, sameFile as sameFileOf } from './discovery-air.js';
import { PRESS_EVENT, AIR_EVENT, pressNow } from './press.js';
import { setCover, warmCovers } from './image-cache.js';
import { resRank, initials, libNews } from './model.js';
import { rowActions } from './row-actions.js';
import { COUNTRIES, askOf, shapeOf, shortCount } from './discovery-lastfm.js';
import { createListenBrainzClient, createMusicBrainzClient, CAPS, LB_HOME, MB_HOME, GENRE_CHIPS as GENRES, mergeTracks, TOP_REFRESH_EVENT } from './discovery-brainz.js';
import { createFinder, sameArtist } from './discovery-match.js';
import { createGot } from './discovery-got.js';
import { followMoves } from './follow-moves.js';
import { readySources, allSources, onSources, offerFor } from './discovery-sources.js';
import { fetchQueue, upgradeTracks, UPGRADE_TEXTS } from './restore.js';
import { spotifyRef, spotifyTracks, listRows } from './list-import.js';
import { createPlaylist } from '../library.js';
import { goneJob, needlessJob } from './fetch-queue.js';
import { t as tr } from '../i18n.js';
import { genreCarousel } from './genre-carousel.js';
import { createReveal } from './reveal.js';
import { createFollow } from './follow.js';
import { createLastList, sameList, carryLocal } from './last-list.js';
import { readPoint } from '../resume-point.js';
export { genreCarousel };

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
const GENRE_LABEL = { rnb: 'R&B', 'hip-hop': 'Hip-Hop', rap: tr('disc.genre.rap'), soul: tr('disc.genre.soul'), soundtrack: tr('disc.genre.soundtrack') };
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
    openApple: tr('disc.openApple'),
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
    updating: tr('disc.updating'),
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
        playTip: o => tr('disc.src.playTip', { name: o.source.name }),
        getAndPlay: tr('disc.src.getAndPlay'),
        armOff: tr('disc.src.armOff'), armWait: tr('disc.src.armWait'),
        armPause: tr('disc.src.armPause'), armResume: tr('disc.src.armResume'), armAgain: tr('disc.src.armAgain'),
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
    pause: '<svg viewBox="0 0 10 12" aria-hidden="true"><path d="M1.5 1h2.5v10H1.5zM6 1h2.5v10H6z"/></svg>',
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
// What was downloaded for which track: found again though its tags name it
// otherwise, and after the file was moved (the library's moves).
const got = createGot(store);
if (fetchQueue) {
    got.watch(fetchQueue.list());
    fetchQueue.onChange(() => got.watch(fetchQueue.list()));
}
const GOT_MOVES = { getItem: () => store.get('auraDiscoverGotMoves'), setItem: (_, v) => store.set('auraDiscoverGotMoves', v) };
let gotMoves = null;
const followGot = () => (gotMoves = gotMoves || followMoves(lib, m => got.repoint(m), GOT_MOVES).catch(() => {}));
async function gotFile(track) {
    await followGot();
    const path = got.pathOf(track);
    if (!path) return null;
    const known = (await lib('lib_tracks', { paths: [path] }).catch(() => null))?.[0];
    return { ...known, path, tag: known?.tag || (path.match(/\.([A-Za-z0-9]{2,5})$/)?.[1] || '').toUpperCase() };
}
const finder = createFinder(q => lib('lib_search', { q }), t => resRank(t.tag),
    paths => { const inv = window.__TAURI__?.core?.invoke; return inv ? inv('player_paths_exist', { paths }) : Promise.resolve(paths.map(() => true)); },
    () => rescan().catch(() => {}), gotFile);
let memory = null;   // { at, hist, fwd, top }
const lastList = createLastList();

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
/// The track with the cover its row shows (a list gave none: the one found
/// for it since), for the player while it plays as it downloads and for the
/// file it is saved as.
function withCover(t) {
    if (t?.coverXl || t?.image) return t;
    const c = coverStore().get(`${t?.artist}\u0001${t?.name}`.toLowerCase());
    return c ? { ...t, image: c } : t;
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

// Play on a row plays the list down from it (Anton 24.12, discovery-run.js):
// the next tracks are downloaded ahead and go on in the player. It outlives
// the page: the list plays on while the listener is elsewhere.
const listRun = createDiscoveryRun({
    // A track that plays as it downloads is the player's stream, not a
    // track of its list (Anton 25.12: the rows under it were not fetched).
    status: () => {
        const s = playerStatus();
        const g = growingOnAir(s);
        return g ? { ...s, state: 'playing', growing: g.url, positionS: g.posS } : s;
    },
    playingPath: s => s?.growing || playingPath(s),
    transport: () => transportNow(),
    picks: () => picksNow(),
    repeat: () => playerRepeat(),
    find: t => finder.find(t),
    offerFor: t => offerFor(t),
    fetchQueue,
    prep: t => withCover(t),
    placeAfter: (path, after) => placeAfter(path, after),
    playAt: (paths, at) => playPaths(paths, { at }),
    rescan: () => { finder.forget(); rescan().catch(() => {}); },
    every: (fn, ms) => setInterval(fn, ms),
    stop: h => clearInterval(h),
});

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
        setCover(im, image);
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

    /// The downloads behind the rows' stream buttons (armButton).
    const armJobs = streamJobs(fetchQueue);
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
        pressRow: null,        // { i, seq }: the row whose Play was pressed last, to download and play
    };
    const keepTop = memory?.top || 0;
    // The first opening since the app started: at the song it stopped on.
    let reveal = null, revealOf = null;
    const firstOpen = !memory;
    // The first list of a start: drawn as it was last seen, at once.
    let fromLast = firstOpen;
    // The file the last session stopped on: its row is known before the
    // player has it ready.
    const stoppedOn = firstOpen ? readPoint({ get: k => { try { return localStorage.getItem(k); } catch (_) { return null; } } })?.path : null;
    const listOf = () => JSON.stringify([cat?.name, askOf(S.at, 1)]);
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
        // Apple's charts in the list: said first (Anton 11.12).
        const apple = S.items?.some?.(t => t?.via === 'apple');
        via.lastChild.textContent = TEXTS.credit(apple ? `Apple Music · ${cat.via}` : cat.via);
        via.dataset.tip = TEXTS.viaTip(cat.name);
        q.placeholder = TEXTS.search(cat.name);
    }
    paintCatalog();
    if (inHead) { head.hidden = true; node.__head = [sbox, gear]; }
    else head.append(backB, sbox, gear);

    backB.addEventListener('click', () => goBack());
    q.addEventListener('keydown', e => {
        // A Spotify playlist's or album's link: its tracks into the downloads (Anton 12.12).
        if (e.key === 'Enter' && spotifyRef(q.value)) { importLink(spotifyRef(q.value)); return; }
        if (e.key === 'Enter' && q.value.trim()) go({ mode: 'search', q: q.value.trim(), kind: S.at.mode === 'search' ? S.at.kind : 'tracks' });
        if (e.key === 'Escape') { q.value = ''; q.blur(); }
    });
    gear.addEventListener('click', () => (panel.hidden ? openSettings() : closeSettings()));

    /// A pasted link's tracks: those not in the library go to the downloads.
    async function importLink(ref) {
        const invoke = window.__TAURI__?.core?.invoke;
        const say = m => { q.value = ''; q.placeholder = m; ctx.toast?.(m); };
        if (!invoke || !fetchQueue) return say(tr('disc.importNeedsApp'));
        q.disabled = true;
        const was = q.placeholder;
        q.value = ''; q.placeholder = tr('disc.importReading');
        try {
            const { title, tracks } = await spotifyTracks(ref, invoke);
            const name = title || 'Spotify';
            // The whole list as a playlist (its own, or the one of that name):
            // the library's tracks in it at once, the others as they arrive.
            const r = await listRows(tracks, { list: name, queue: fetchQueue, have: t => finder.find(t), root: libStatus()?.roots?.[0] });
            const id = playlists().find(p => p.name === name)?.id ?? createPlaylist(name);
            addToPlaylist(id, r.paths);
            say(tr('disc.imported', { title: name, n: r.added, had: r.had, queued: r.queued }));
        } catch (e) {
            say(String(e?.message || e));
        } finally {
            q.disabled = false;
            setTimeout(() => { if (!q.value) q.placeholder = was; }, 15000);
        }
    }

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
    /// The tile size of the library's albums, for this page's album tiles:
    /// moved here, it moves the library's own slider (kept with it).
    function tileSlider() {
        const own = node.closest?.('.ml')?.querySelector('.ml-zoom');
        const z = own ? own.cloneNode(true) : null;
        if (!z) return el('span');
        z.hidden = false;
        const input = z.querySelector('input');
        input.value = own.querySelector('input').value;
        input.addEventListener('input', () => {
            const o = own.querySelector('input');
            o.value = input.value;
            o.dispatchEvent(new Event('input'));
        });
        return z;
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
            if (at.scope === 'genre') {
                // A genre's chart in one country, or in all of them (Anton 12.12).
                const sel = el('select', 'ml-dp-sel ml-ds-country');
                const all = el('option', null, tr('disc.allCountries')); all.value = ''; sel.append(all);
                for (const c of COUNTRIES) { const o = el('option', null, c.label); o.value = c.name; sel.append(o); }
                sel.value = at.genreCountry || '';
                sel.addEventListener('change', () => go({ ...at, genreCountry: sel.value }, { push: false }));
                bar.append(sel);
            }
            bar.append(el('span', 'ml-grow'));
            bar.append(kindChips(at.scope === 'genre' ? ['tracks', 'artists', 'albums'] : ['tracks', 'artists']));
            // The albums' tiles: the library's tile size, its slider here too.
            if (at.kind === 'albums') bar.append(tileSlider());
            if (at.scope === 'genre') {
                const g = el('div', 'ml-ds-genres');
                const shown = at.tag === 'hip-hop' ? 'rap' : at.tag;
                const tags = GENRES.includes(shown) ? GENRES : [shown, ...GENRES];
                g.append(genreCarousel('disc', tags.map(t => () => chip(GENRE_LABEL[t] || t, shown === t, () => go({ ...at, tag: t }, { push: false })))));
                // No typed genre: the strip has enough, and it takes the whole width (Anton 12.12).
                bar.append(g);
                g.firstChild?.place?.();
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
            c.addEventListener('click', () => go({ mode: 'chart', scope: 'genre', kind: 'tracks', tag: t.toLowerCase(), country: defaultAt().country, genreCountry: S.at.genreCountry || '' }));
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
        if (a.image) { const i = el('img'); setCover(i, a.image); i.alt = ''; i.loading = 'lazy'; cv.append(i); } else cv.textContent = initials(a.name);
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
    /// `inPlace`: the list shown stands until the one asked for has come.
    async function load(top = 0, more = false, inPlace = false) {
        const my = ++S.seq;
        S.error = null;
        if (!more && !inPlace) {
            S.items = []; S.page = 1; S.local = new Map(); S.offers = new Map(); S.getting = new Map(); S.extra = null;
            paintBar();
            paintSum();
        }
        S.loading = true;
        const ask = askOf(S.at, S.page);
        if (reveal && !more) {
            // Another list chosen since: it opens at its top.
            const of = JSON.stringify(ask);
            if (revealOf == null) revealOf = of; else if (of !== revealOf) reveal.end();
        }
        let drawn = inPlace;
        if (!more && !inPlace) {
            const last = fromLast ? await lastList.get(listOf()) : null;
            fromLast = false;
            if (my !== S.seq || left) return;
            if (last) {
                drawn = true;
                S.items = last.items; S.page = last.page || 1; S.pages = last.pages || 1; S.extra = last.extra; S.local = last.local;
                paintBar();
                paintCatalog();
                paintList(0);
                paintSum();
                markAir();
            } else list.replaceChildren(el('div', 'ml-dp-note', TEXTS.loading(cat.name)));
        }
        try {
            const [r, extra] = await Promise.all([
                client.call(ask.method, ask.params),
                more ? Promise.resolve(S.extra) : extraOf(S.at),
            ]);
            if (my !== S.seq || left) return;
            if (drawn) {
                const come = shapeOf(S.at) === 'tracks' ? mergeTracks([], r.items) : r.items.filter(x => x.name);
                const same = sameList(S.items, come);
                S.updating = /^tag\./.test(ask.method) && !!client.refreshingTag?.(ask.params.tag, ask.params.country);
                S.extra = { ...(extra || {}), ...(r.album ? { album: r.album, tags: r.tags } : {}) };
                S.loading = false;
                // Another list by now: its rows in place of the old, where it is
                // scrolled to; the green row in sight does not move.
                const at = list.scrollTop;
                const airTop = () => {
                    const a = list.querySelector('.ml-ds-row.on-air');
                    if (!a?.offsetHeight) return null;
                    const y = a.getBoundingClientRect().top - list.getBoundingClientRect().top;
                    return { y, seen: y > -a.offsetHeight && y < list.clientHeight };
                };
                const was = airTop();
                if (!same && come.length) {
                    S.local = carryLocal(S.items, S.local, come);
                    S.items = come; S.page = 1; S.pages = r.pages || 1;
                    S.getting = new Map(); S.offers = new Map(); S.pressRow = null;
                    paintList(0);
                }
                warmCovers(S.items.map(x => x.image).filter(Boolean));
                paintBar();
                paintCatalog();
                paintSum();
                markAir();
                const now = was?.seen && !same ? airTop() : null;
                if (now) list.scrollTop += now.y - was.y; else if (!same) list.scrollTop = at;
                checkLocal(0, my);
                return;
            }
            const from = S.items.length;
            // One row per song: a list (or its next page) can hold the same
            // song twice, as two recordings of it (Anton 9.12).
            S.items = S.items.concat(shapeOf(S.at) === 'tracks' ? mergeTracks(S.items, r.items) : r.items.filter(x => x.name));
            S.pages = r.pages || 1;
            // A genre's top older than half a day shows while a new one comes.
            S.updating = !more && /^tag\./.test(ask.method) && !!client.refreshingTag?.(ask.params.tag, ask.params.country);
            warmCovers(r.items.map(x => x.image).filter(Boolean));   // the whole list's covers ahead
            if (!more) S.extra = { ...(extra || {}), ...(r.album ? { album: r.album, tags: r.tags } : {}) };
            S.loading = false;
            if (!more) paintBar();
            paintCatalog();
            paintList(from);
            paintSum();
            if (!more && top) list.scrollTop = top;
            checkLocal(from, my);
        } catch (e) {
            if (my !== S.seq || left) return;
            S.loading = false;
            // The list last seen stays: the catalogue is out of reach.
            if (drawn) { checkLocal(0, my); return; }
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
        // The rows in sight first, then away from them.
        const c = from === 0 && list.scrollHeight ? Math.floor((list.scrollTop + list.clientHeight / 2) / list.scrollHeight * S.items.length) : from;
        const order = S.items.map((_, i) => i).slice(from).sort((a, b) => Math.abs(a - c) - Math.abs(b - c));
        await finder.findAll(order.map(i => S.items[i]), (n, hit) => {
            if (my !== S.seq || left) return;
            const i = order[n] - from;
            // As it was already shown: the row is not drawn again.
            const same = S.local.has(from + i) && JSON.stringify(S.local.get(from + i)) === JSON.stringify(hit);
            S.local.set(from + i, hit);
            dropNeedless(from + i);
            listRun.learn(S.items, from + i, hit?.path);
            if (!same) { paintRow(from + i); paintSum(); }
            if (!hit && readySources().length) askOffer(from + i, my);
        });
        if (my !== S.seq || left) return;
        paintSum();
        // Which rows are here (and hidden) is known: the reveal's last move.
        markAir();
        reveal?.settle();
        lastList.keep(listOf(), S);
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
        if (S.updating) sum.append(el('span', 'ml-ds-upd', TEXTS.updating));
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

    /// A search's results are a pick, not a list to play down (Anton 30.12):
    /// Play there plays that one track, and nothing after it is fetched.
    const playsOn = () => S.at?.mode !== 'search';

    /// The library's copies of the list, in its order, from the item `i`.
    function playLocal(i) {
        if (!playsOn()) {
            const h = S.local.get(i);
            notePick();   // one track of a search: a list played down before it is over
            if (h) playPaths([h.path], { at: 0 }).catch(() => {});
            return;
        }
        const paths = [];
        let at = 0;
        S.items.forEach((t, k) => {
            const h = S.local.get(k);
            if (!h) return;
            if (k === i) at = paths.length;
            paths.push(h.path);
        });
        if (paths.length) playPaths(paths, { at }).catch(() => {});
        if (paths.length) listRun.start(S.items, i, knownPaths());
    }

    /// The rows' library paths the page knows (index → path).
    function knownPaths() {
        const m = new Map();
        for (const [k, h] of S.local) if (h?.path) m.set(k, h.path);
        return m;
    }

    function paintList(from) {
        if (from === 0) { near?.disconnect(); near = null; list.replaceChildren(); }
        list.querySelector('.ml-ds-more')?.remove();
        const shape = shapeOf(S.at);
        if (!S.items.length) { list.append(el('div', 'ml-dp-note', TEXTS.nothing(cat.name))); return; }
        let box = list.querySelector('.ml-ds-rows, .ml-ds-tiles');
        if (!box) {
            box = el('div', shape === 'albums' ? 'ml-ds-tiles' : 'ml-ds-rows');
            list.append(box);
        }
        const long = from === 0 && shape === 'tracks' && S.items.length > LONG && typeof IntersectionObserver === 'function';
        const at = long ? opensAt() : 0;
        const rows = [];
        for (let i = from; i < S.items.length; i++) {
            rows.push(shape === 'albums' ? albumTile(S.items[i], i) : shape === 'artists' ? artistRow(S.items[i], i) : trackRow(S.items[i], i, long && Math.abs(i - at) > ABOUT));
        }
        box.append(...rows);
        if (long) drawNear(rows);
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
            // The letters until the picture is in (Anton 12.12): an <img> still
            // loading showed as an empty framed square.
            if (!box.firstChild) box.textContent = initials(t.album || t.name);
            const img = el('img');
            img.alt = '';
            img.decoding = 'async';
            img.draggable = false;
            img.addEventListener('load', () => box.replaceChildren(img), { once: true });
            img.addEventListener('error', () => { if (!img.isConnected) box.textContent = initials(t.album || t.name); }, { once: true });
            setCover(img, url);
        };
        if (t.image) put(t.image);
        else {
            box.textContent = initials(t.album || t.name);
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

    function trackRow(t, i, shell = false) {
        const r = el('div', 'ml-ds-row');
        r.dataset.i = i;
        r.__shell = shell;
        fillTrackRow(r, t, i);
        return r;
    }

    // A long list (Anton 31.12: "and with 1000 songs?"): the rows about the
    // one it opens at are drawn, the others stand empty in their places, the
    // same height, and are drawn as they come near the sight.
    const LONG = 120, ABOUT = 30;
    let near = null;
    function drawNear(rows) {
        const shells = rows.filter(r => r.__shell);
        if (!shells.length) return;
        const draw = r => { if (!r.__shell) return; r.__shell = false; r.style.minHeight = r.style.boxSizing = ''; fillTrackRow(r, S.items[Number(r.dataset.i)], Number(r.dataset.i)); };
        const h = rows.find(r => !r.__shell && r.offsetHeight)?.offsetHeight || 46;
        for (const r of shells) { r.style.boxSizing = 'border-box'; r.style.minHeight = `${h}px`; }
        near = new IntersectionObserver(es => {
            for (const e of es) if (e.isIntersecting) { near?.unobserve(e.target); draw(e.target); }
        }, { root: list, rootMargin: '800px' });
        for (const r of shells) near.observe(r);
    }
    /// The row a list opens at: the song on the air, or the one the last session stopped on.
    function opensAt() {
        const on = airRowNow();
        if (on >= 0) return on;
        if (stoppedOn) for (const [i, h] of S.local) if (h && sameFile(h.path, stoppedOn)) return i;
        return 0;
    }

    function paintRow(i) {
        const r = list.querySelector(`.ml-ds-row[data-i="${i}"]`);
        if (!r) return;
        if (shapeOf(S.at) === 'tracks') fillTrackRow(r, S.items[i], i);
    }

    function fillTrackRow(r, t, i) {
        adoptJob(t, i);
        const hit = S.local.get(i);
        const known = S.local.has(i);
        r.replaceChildren();
        r.classList.toggle('local', !!hit);
        r.hidden = S.onlyLocal && known && !hit;
        if (r.__shell) { r.classList.remove('on-air'); markSoon(); return; }
        // Green or not: all the rows at once, once this paint is over.
        r.classList.remove('on-air');
        markSoon();
        r.append(el('span', 'ml-ds-n', String(i + 1)), coverBox(t));
        const mid = el('div', 'ml-ds-mid');
        mid.append(el('div', 'ml-ds-tn', t.name));
        const sub = el('div', 'ml-ds-sub');
        sub.append(artistLink(t.artist));
        if (t.album) sub.append(el('span', 'ml-ds-dot', ' · '), el('span', null, t.album));
        // A song of Apple's charts: a quiet link to it, seen on hovering the
        // row (always, faintly, where there is no mouse: the remote).
        if (t.via === 'apple' && t.url) {
            const am = el('a', 'ml-ds-am', 'Apple Music');
            am.href = t.url;
            am.title = TEXTS.openApple;
            am.addEventListener('click', e => { e.preventDefault(); e.stopPropagation(); openExternal(t.url); });
            sub.append(am);
        }
        mid.append(sub);
        const stat = el('span', 'ml-ds-ls', t.listeners ? shortCount(t.listeners) : t.match != null ? `${Math.round(t.match * 100)}%` : '');
        if (t.listeners) stat.title = `${t.listeners.toLocaleString('en')} ${cat.count}`;
        const have = el('div', 'ml-ds-have');
        if (hit) {
            // In the library: the library's row actions, as in every track
            // list (Anton 10.12): format, length, Play (Pause while it
            // plays), Convert. Play stays in sight right after a download.
            const acts = rowActions({
                path: hit.path, tag: hit.tag, hiRes: hit.hiRes, dsd: hit.dsd, kbps: hit.kbps, rate: hit.rate, mode: hit.mode, name: t.name, durationS: hit.durationS,
                play: () => playLocal(i), toast: m => ctx.toast?.(m), menu: false, fresh: false, // Play only on hover, as on every row (Anton 12.12)
            });
            // Downloaded while it played as a stream: the row's ▶ stays its
            // stream's button (pause, resume, on from a Stop) until the
            // file itself plays.
            const sj = armJobs.of(t);
            if (sj?.state === 'done' && sj.streamed && sj.streamPath) acts.querySelector('.ml-rowplay')?.replaceWith(armButton(sj.id));
            have.append(acts);
            have.title = `${TEXTS.inLib.toLowerCase().replace(/^./, c => c.toUpperCase())}: ${hit.path}`;
        } else if (!known) {
            have.append(el('span', 'ml-ds-wait', TEXTS.checking));
        } else if (S.getting.get(i)?.state === 'fetching') {
            have.append(progressOf(S.getting.get(i)));
        } else if (S.getting.get(i)?.state === 'failed') {
            const b = button('ml-btn ml-ds-get failed', TEXTS.src.failed, TEXTS.src.failedTip(S.getting.get(i).why));
            const again = !!S.getting.get(i).play;
            b.addEventListener('click', e => { e.stopPropagation(); getAndPlay(t, i, again); });
            have.append(b);
        } else if (S.offers.get(i)) {
            // Two ways (Anton 11.12): Play — downloaded, then it plays the
            // moment it is here; the source's own button — downloaded only.
            const o = S.offers.get(i);
            const p = iconButton('ml-btn ml-ds-get ml-ds-getplay', ICON.play, TEXTS.src.play, TEXTS.src.playTip(o));
            p.addEventListener('click', e => { e.stopPropagation(); getAndPlay(t, i, true); });
            const b = iconButton('ml-btn ml-ds-get', ICON.get, TEXTS.src.offer(o), TEXTS.src.offerTip(o));
            b.addEventListener('click', e => { e.stopPropagation(); getAndPlay(t, i); });
            const two = el('span', 'ml-ds-gets');
            two.append(p, b);
            have.append(two);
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
    async function getAndPlay(t, i, play = false) {
        if (S.getting.get(i)?.state === 'fetching') return;
        const my = S.seq;
        const items = S.items;
        let o = S.offers.get(i);
        // A failed try of this track left in the queue gives way to this one.
        const old = fetchQueue?.find(t);
        if (old?.state === 'failed') fetchQueue.cancel(old.id).catch?.(() => {});
        S.getting.set(i, { state: 'fetching', play });
        if (play) S.pressRow = { i, seq: S.seq };
        paintRow(i);
        // Download and play: the rows under it follow it (discovery-run.js).
        if (play && playsOn()) listRun.start(S.items, i, knownPaths());
        else if (play) notePick();
        markAir();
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
                ? await fetchQueue.fetch({ track: withCover(t), origin: { kind: 'discovery' }, play, playFrom: airKey(statusNow()) }, follow)
                : await o.source.get(o, follow);
            // The queue plays its own (restore.js, onPlay); another source's here.
            if (!viaQueue) got.remember(t, r?.path);
            if (!viaQueue && play && r?.path) playPaths([r.path]).catch(() => {});
            if (my !== S.seq || left) { rescan().catch(() => {}); return; }
            S.getting.delete(i);
            S.local.set(i, { path: r.path, tag: r.tag || '', hiRes: false });
            fillHit(i, r.path);
            listRun.learn(S.items, i, r.path);
            S.fresh.add(r.path);
            paintRow(i);
            finder.forget();
            rescan().catch(() => {});
        } catch (e) {
            // Cancelled in the Downloads panel: the list it played down from
            // stops there, its downloads ahead with it (Anton 30.12).
            if (e?.cancelled && listRun.current()?.items === items) listRun.end(true);
            if (my !== S.seq || left) return;
            // Cancelled in the Downloads panel: the row's Play and Download again.
            if (e?.cancelled) S.getting.delete(i);
            else S.getting.set(i, { state: 'failed', why: String(e?.message || e), play });
            paintRow(i);
        }
    }

    /// A download's look: a spinner while Soulseek is searched, then a bar
    /// with what is coming (format, size) and how fast.
    function progressOf(g) {
        const w = el('div', 'ml-ds-fetching');
        if (!g?.started) {
            w.append(el('span', 'ml-ds-spin'), el('span', 'ml-ds-pmeta', TEXTS.src.fetching));
        } else {
            w.classList.add('bar');
            const track = el('div', 'ml-ds-pbar');
            track.append(el('i'));
            const line = el('div', 'ml-ds-pline');
            line.append(el('div', 'ml-ds-pmeta'));
            w.append(track, line);
            fillProgress(w, g);
        }
        // The track's own player button while it downloads (armButton).
        if (g?.job && fetchQueue) (w.querySelector('.ml-ds-pline') || w).append(armButton(g.job));
        return w;
    }

    // ── the row's ▶: this download's track as a player button ────────────
    // (Anton 11.12) Dim ▶: download only, pressed it plays (at once when
    // enough is in: stream-play.js watchStreams). Lit, pulsing: plays as
    // soon as enough is in, pressed download only. ⏸ / ▶ while its stream
    // plays / is paused: the bottom player's pause and resume. ▶ after a
    // Stop: on from where it stopped (a stream that skips what was heard,
    // or the file once whole, sought there).

    const statusNow = () => { try { return ctx.status?.() || null; } catch (_) { return null; } };
    const jobOf = id => armJobs.byId(id);   // the app's own are 's5'
    const ARM_TIP = () => ({ play: TEXTS.src.armOff, wait: TEXTS.src.armWait, pause: TEXTS.src.armPause, resume: TEXTS.src.armResume, again: TEXTS.src.armAgain });

    function armButton(id) {
        const j = jobOf(id);
        armJobs.show(j);
        const kind = rowButton(j, followStream(j, statusNow()));
        const b = iconButton(`ml-ds-arm ${kind}${kind === 'play' ? '' : ' on'}`, kind === 'pause' ? ICON.pause : ICON.play, null, ARM_TIP()[kind]);
        b.dataset.job = String(id);
        b.dataset.kind = kind;
        b.setAttribute('aria-pressed', kind === 'play' ? 'false' : 'true');
        b.addEventListener('click', e => { e.stopPropagation(); pressArm(id); });
        return b;
    }

    async function pressArm(id) {
        const j = jobOf(id);
        if (!j) return;
        const kind = rowButton(j, followStream(j, statusNow()));
        if (kind === 'pause' || kind === 'resume') togglePlayback();
        else if (kind === 'wait' && j.fileWait) { takeTurn(); j.fileWait = false; }   // no longer waited for
        else if (kind === 'wait') fetchQueue.setPlay(id, false);
        else if (kind === 'play') fetchQueue.setPlay(id, true, airKey(statusNow()));
        else if (j.state === 'done' && j.path) playFileFrom(j);
        else {
            const invoke = (c, a) => window.__TAURI__?.core?.invoke(c, a);
            const at = j.heardS || 0;
            const path = j.streamPath;
            // Its file is no longer where it grew: on its way into the library.
            if (await playStream(j, { invoke, skipS: at }) === false && path && !j.streamNo) {
                j.fileWait = true;
                paintArms();
                playGrowingFrom(growingUrl(`aura-growing:${j.size || 1}:${path}`), at, { invoke, playFile: playFileAt })
                    .catch(() => {}).finally(() => { j.fileWait = false; paintArms(); });
            }
        }
        markAir();
        for (const ms of [250, 900]) setTimeout(paintArms, ms);
    }

    /// The downloaded file of a track stopped while it streamed: played,
    /// then sought to where the stream stopped. Its row's ▶ is the
    /// library's own from then on.
    async function playFileFrom(j) {
        const at = j.heardS || 0;
        const path = j.path;
        const rows = [...S.items.keys()].filter(i => armJobs.of(S.items[i]) === j);
        j.streamed = false;
        j.streamPath = null;
        rows.forEach(paintRow);
        await playFileAt(path, at);
    }

    /// The player moved: each streamed job keeps where it is heard, and the
    /// rows' buttons follow (play, pause, stopped).
    function paintArms() {
        if (left || !fetchQueue) return;
        const s = statusNow();
        for (const j of fetchQueue.list()) followStream(j, s);
        for (const b of list.querySelectorAll('.ml-ds-arm[data-job]')) {
            // Its job left the queue (cleared in the panel) and its stream is
            // over: the row's own Play again, never a ⏸ left lit (Anton 1.1).
            if (armJobs.over(b.dataset.job, s)) {
                const r = b.closest('.ml-ds-row[data-i]');
                if (r) paintRow(Number(r.dataset.i)); else b.remove();
                continue;
            }
            const j = jobOf(b.dataset.job);
            if (!j) continue;
            const air = followStream(j, s);
            if (rowButton(j, air) !== b.dataset.kind) b.replaceWith(armButton(j.id));
        }
        markAir();
    }

    // ── the row on the air: one green row, never two (discovery-air.js) ─
    function sameFile(a, b) { return sameFileOf(a, b); }
    /// The index of the row on the air, or -1.
    function airRowNow() {
        if (shapeOf(S.at) !== 'tracks') return -1;
        const status = statusNow();
        let playing = null;
        try { playing = shownPlayingPath(status); } catch (_) {}
        const pr = S.pressRow;
        return airRow({
            items: S.items, local: S.local, getting: S.getting, status, playing, pressed: pressNow(),
            pressRow: pr && pr.seq === S.seq ? pr.i : null,
            jobOf: t => armJobs.of(t),
        });
    }
    const follow = createFollow(list, {
        rowsOf: k => [...list.querySelectorAll('.ml-ds-row[data-i]')].filter(r => songOf(Number(r.dataset.i)) === k),
        isRow: e => e.matches('.ml-ds-row'),
    });
    /// A row's song by its names: its place may change as the list comes anew.
    const songOf = i => (S.items[i] ? `${S.items[i].artist || ''}\u0001${S.items[i].name || ''}` : null);
    let markQueued = false;
    function markSoon() {
        if (markQueued) return;
        markQueued = true;
        queueMicrotask(() => { markQueued = false; markAir(); });
    }
    /// Each row green or not, as airRowNow says.
    function markAir() {
        if (left) return;
        const on = airRowNow();
        for (const r of list.querySelectorAll('.ml-ds-row[data-i]')) {
            const mine = Number(r.dataset.i) === on;
            r.classList.toggle('on-air', mine);
            if (mine && reveal && !reveal.over) reveal.row(r);
        }
        if (on >= 0) follow.song(songOf(on), { pressed: pressNow() != null || (S.pressRow?.seq === S.seq && S.pressRow.i === on) });
        // Nothing in the player yet: the row it is about to have.
        if (on < 0 && stoppedOn && reveal && !reveal.over && !node.__air) {
            for (const [i, h] of S.local) {
                if (h && sameFile(h.path, stoppedOn)) { reveal.row(list.querySelector(`.ml-ds-row[data-i="${i}"]`)); break; }
            }
        }
    }

    // ── the download queue's tracks on this page ─────────────────────────
    // A download outlives the page: leaving Discovery and coming back, a row
    // shows its track's job in the queue (its bar, its state), not Download.

    /// A queue job as a row's download state.
    function fromJob(j) {
        if (j.state === 'failed') return { state: 'failed', why: j.why, play: !!j.play, job: j.id };
        return {
            state: 'fetching', job: j.id, play: !!j.play,
            started: j.state === 'running' && !!(j.quality || j.pct), pct: j.pct || 0,
            queued: j.state !== 'running' || !!j.queued,
            quality: j.quality, size: j.size, speed: j.speed, peer: j.peer, found: j.found,
        };
    }
    /// Whether a finished download's file is still on the disk: true, false,
    /// or null while it is asked (`then` runs once it is known). Anton 20.12:
    /// the file deleted, its done job kept the row "In library" and Play
    /// said the file was not found.
    const jobFiles = new Map();
    function jobOnDisk(path, then) {
        const v = jobFiles.get(path);
        if (v === true || v === false) return v;
        if (v) return null;
        const inv = window.__TAURI__?.core?.invoke;
        if (!inv) { jobFiles.set(path, true); return true; }
        jobFiles.set(path, inv('player_paths_exist', { paths: [path] })
            .then(r => jobFiles.set(path, r?.[0] !== false), () => jobFiles.set(path, true))
            .then(() => { try { then(); } catch (_) {} }));
        return null;
    }
    /// A row filled from a download knows only its path: its badges (format,
    /// resolution, kbps) come from the library's row of that file, as in every
    /// other list (Anton 30.12: an MP3 showed no kbps in Discovery). The
    /// library may not know the file yet: the scan that ends asks again.
    function fillHit(i, path) {
        const my = S.seq;
        lib('lib_tracks', { paths: [path] }).then(info => {
            const k = info?.[0];
            if (!k || my !== S.seq || left) return;
            const h = S.local.get(i);
            if (!h || !sameFile(h.path, path)) return;
            S.local.set(i, { ...h, tag: k.tag || h.tag, hiRes: !!k.hiRes, dsd: k.dsd, kbps: k.kbps, rate: k.rate, mode: k.mode, durationS: k.durationS ?? h.durationS });
            paintRow(i);
        }, () => {});
    }
    /// Row `i` takes its track's job from the queue. True when it changed.
    function adoptJob(t, i) {
        if (!fetchQueue || !t || S.local.get(i)) return false;
        const j = fetchQueue.find(t);
        if (!j) return false;
        if (j.state === 'done') {
            if (!j.path) return false;
            // Its file deleted since: the row offers Play and Download again.
            if (jobOnDisk(j.path, () => fromQueue()) !== true) return false;
            S.getting.delete(i);
            S.local.set(i, { path: j.path, tag: '', hiRes: false });
            fillHit(i, j.path);
            S.fresh.add(j.path);
            return true;
        }
        if (j.state === 'cancelled') return false;
        const g = fromJob(j);
        const was = S.getting.get(i);
        S.getting.set(i, g);
        return !was || was.state !== g.state || !!was.started !== !!g.started || !!was.play !== !!g.play || was.job !== g.job;
    }
    /// Row `i`'s track is in the library: its failed download leaves the panel.
    const dropped = new Set();
    function dropNeedless(i) {
        const j = fetchQueue?.find(S.items[i]);
        if (!needlessJob(j, S.local.get(i)?.path) || dropped.has(j.id)) return;
        dropped.add(j.id);
        Promise.resolve(fetchQueue.cancel(j.id)).catch(() => {}).finally(() => dropped.delete(j.id));
    }
    /// The queue moved: the rows of its tracks follow.
    function fromQueue() {
        if (left || shapeOf(S.at) !== 'tracks') return;
        S.items.forEach((t, i) => {
            // A row downloading through a job the queue no longer has
            // (cancelled in the panel): its Play and Download again.
            if (goneJob(S.getting.get(i), fetchQueue.list())) { S.getting.delete(i); paintRow(i); return; }
            if (S.local.get(i)) { dropNeedless(i); return; }
            if (!S.local.has(i) || !fetchQueue.find(t)) return;
            if (adoptJob(t, i) || (S.getting.get(i)?.state === 'fetching' && !updateProgress(i, S.getting.get(i)))) paintRow(i);
        });
    }
    const offQueue = fetchQueue?.onChange(fromQueue) || (() => {});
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
        // Still searching: the spinner shown already stays as it is (Anton
        // 12.12: drawn again on each change of the queue, it restarted and jerked).
        if (!g?.started && list.querySelector(`.ml-ds-row[data-i="${i}"] .ml-ds-fetching:not(.bar)`)) return true;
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
            canGet && { text: TEXTS.src.getAndPlay, cls: 'pri', tap: () => getAndPlay(t, i, true) },
            canGet && { text: TEXTS.src.getPlay, tap: () => getAndPlay(t, i) },
            canGet && { sep: true },
            hit && { text: TEXTS.m.play, cls: 'pri', tap: () => playLocal(i) },
            hit && { text: TEXTS.m.queue, tap: () => ctx.toast?.(TEXTS.added(queuePaths([hit.path]), addTarget().name)) },
            // A broken copy in the library (Anton 24.12): the track again, checked to its end.
            hit && fetchQueue && { text: UPGRADE_TEXTS.again, tip: UPGRADE_TEXTS.againTip, tap: () => upgradeTracks([{ path: hit.path }], { again: true }).then(m => ctx.toast?.(m), e => ctx.toast?.(String(e?.message || e))) },
            hit && { sep: true },
            caps().similar && { text: TEXTS.m.similar, tap: () => goSimilar(t) },
            { text: TEXTS.m.artist(t.artist), tap: () => goArtist(t.artist) },
            t.album && { text: TEXTS.m.album, tap: () => goAlbum(t.album, t.artist) },
            t.url && { sep: true },
            t.url && { text: t.via === 'apple' ? TEXTS.openApple : cat.open, cls: 'dim', tap: () => openExternal(t.url) },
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
        if (a.image) { const im = el('img'); setCover(im, a.image); im.alt = ''; im.loading = 'lazy'; im.draggable = false; cv.append(im); } else cv.textContent = initials(a.name);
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
        // A scan over, or files come in: the rows know their files anew (with their badges).
        if ((ev.type === 'status' && libNews(ev.status, ev.was).lists) || ev.type === 'changed') {
            finder.forget();
            gotMoves = null;
            // What the rows show stands until the answers come.
            if (shapeOf(S.at) === 'tracks' && S.items.length && !S.loading) checkLocal(0, S.seq);
        }
        // A music folder added or removed: what Soulseek shares follows.
        if (ev.type === 'roots') courier.applySharing().catch(() => {});
    });
    const offSrc = onSources(() => { if (shapeOf(S.at) === 'tracks' && S.items.length) { S.offers = new Map(); checkLocal(0, S.seq); } });
    const paintAir = () => {
        if (left || shapeOf(S.at) !== 'tracks') return;
        paintArms();
        let p = null;
        try { p = shownPlayingPath(ctx.status?.()); } catch (_) {}
        if (p === node.__air) return;
        const was = node.__air;
        node.__air = p;
        // The rows of what played and of what plays now: their buttons follow.
        for (const [i, h] of S.local) if (h && (sameFile(h.path, p) || sameFile(h.path, was))) paintRow(i);
    };
    // A Play press marks its row at once, not at the next tick (Anton 10.12).
    globalThis.addEventListener?.(PRESS_EVENT, paintAir);
    // The next track, a pause, a stop: the green row moves in the same moment
    // as in every other list, never two green at once (Anton 31.12).
    globalThis.addEventListener?.(AIR_EVENT, paintAir);
    let airTimer = setInterval(paintAir, 1500);

    /// The genre's new top came: shown in place of the old, where it was scrolled to.
    function onTopRefreshed() {
        if (left || !S.updating || S.loading) return;
        S.updating = false;
        load(0, false, true);
    }
    globalThis.addEventListener?.(TOP_REFRESH_EVENT, onTopRefreshed);
    node.__after = () => {
        if (firstOpen) reveal = createReveal(list);
        return load(keepTop);
    };
    node.__refresh = () => {};
    node.__leave = () => {
        left = true;
        reveal?.end();
        memory = { at: S.at, hist: S.hist, fwd: S.fwd, top: list.scrollTop };
        offLib(); offSrc(); offQueue();
        globalThis.removeEventListener?.(TOP_REFRESH_EVENT, onTopRefreshed);
        banner.destroy?.();
        clearInterval(airTimer);
        globalThis.removeEventListener?.(PRESS_EVENT, paintAir);
        globalThis.removeEventListener?.(AIR_EVENT, paintAir);
        io?.disconnect();
        near?.disconnect();
    };
    return node;
}

