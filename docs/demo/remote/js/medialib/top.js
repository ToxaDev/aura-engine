// ══════════════════════════════════════════════════════════════════════
// The library's My Top and Recently added pages (Anton 08.12, organizer-
// mock.html screen 6). My Top: a chart by plays (a play = 30 s of a
// track's sound, counted by the engine, plays.rs) for a week, a month, a
// year or all time, as tracks, albums or artists, with the arrows of a
// chart; the mixes from the same history (On repeat, Forgotten favourites,
// Never played, Skipped a lot); how long was listened. Recently added: the
// newest tracks by day. Everything is counted on this computer only.
// ══════════════════════════════════════════════════════════════════════

import { lib } from './api.js';
import { coverUrl } from './model.js';
import { playPaths as playList, shownPlayingPath } from './play.js';
import { notePick } from './play-turn.js';
import { playerStatus } from '../player.js';
import { createFollow } from './follow.js';
import { AIR_EVENT, PRESS_EVENT, hasPress } from './press.js';
import { rowActions } from './row-actions.js';
import { PERIODS, BY, arrow, aggregate, lastText, hoursText, playsText, hiResShare, byDay } from './top-model.js';
import { t as tr } from '../i18n.js';

/// A Play here is a choice by hand: Discovery's list played down ends.
const playPaths = (...a) => { notePick(); return playList(...a); };

/// An album's or an artist's row Play, where a track's row has the library's
/// row actions (row-actions.js).
const PLAY_SVG = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M8 5v14l11-7z"/></svg>';
function rowPlay() {
    const b = document.createElement('button');
    b.className = 'ml-rowplay';
    b.title = tr('top.play');
    b.innerHTML = PLAY_SVG;
    return b;
}

/// The page's list goes on with the song (follow.js); returns what ends it.
function followSongs(list) {
    const follow = createFollow(list, {
        rowsOf: p => [...list.querySelectorAll('.ml-rowplay[data-path]')].filter(b => b.dataset.path === p).map(b => b.closest('.ml-tp-row')),
        isRow: e => e.matches('.ml-tp-row'),
    });
    const tell = () => { try { follow.song(shownPlayingPath(playerStatus()), { pressed: hasPress() }); } catch (_) { /* no player yet */ } };
    tell();
    globalThis.addEventListener?.(AIR_EVENT, tell);
    globalThis.addEventListener?.(PRESS_EVENT, tell);
    return () => { globalThis.removeEventListener?.(AIR_EVENT, tell); globalThis.removeEventListener?.(PRESS_EVENT, tell); };
}

const TEXTS = {
    top: tr('top.title'), recent: tr('top.recent'),
    play50: tr('top.play50'), playAll: tr('top.playAll'),
    mixes: { onRepeat: tr('top.mixRepeat'), forgotten: tr('top.mixForgotten'), never: tr('top.mixNever'), skipped: tr('top.mixSkipped') },
    mixTip: {
        onRepeat: tr('top.tipRepeat'),
        forgotten: tr('top.tipForgotten'),
        never: tr('top.tipNever'),
        skipped: tr('top.tipSkipped'),
    },
    rule: tr('top.rule'),
    sum: (n, h) => tr('top.sum', { count: n, h }),
    empty: tr('top.empty'),
    emptyMix: tr('top.emptyMix'),
    emptyRecent: tr('top.emptyRecent'),
    kpi: { heard: tr('top.kpiHeard'), plays: tr('top.kpiPlays'), hires: tr('top.kpiHires'), tracks: tr('top.kpiTracks') },
    back: tr('top.back'),
    skips: n => tr('top.skips', { count: n }),
};

function el(tag, cls, text) {
    const n = document.createElement(tag);
    if (cls) n.className = cls;
    if (text != null) n.textContent = text;
    return n;
}
const button = (cls, text) => { const b = el('button', cls, text); b.type = 'button'; return b; };
const store = {
    get: (k, d) => { try { return localStorage.getItem(k) || d; } catch (_) { return d; } },
    set: (k, v) => { try { localStorage.setItem(k, v); } catch (_) {} },
};

function thumb(url, title) {
    const box = el('div', 'ml-tp-cv');
    const src = coverUrl(url);
    if (src) {
        const img = el('img');
        img.alt = '';
        img.loading = 'lazy';
        img.src = src;
        img.onerror = () => { img.remove(); box.textContent = (title || '?').slice(0, 1); };
        box.append(img);
    } else box.textContent = (title || '?').slice(0, 1);
    return box;
}

export function topPage(ctx) {
    const node = el('div', 'ml-topp');
    const head = el('div', 'ml-tp-head');
    const mixes = el('div', 'ml-tp-mixes');
    const list = el('div', 'ml-tp-list');
    const kpis = el('div', 'ml-tp-kpis');
    node.append(head, mixes, list, kpis);
    node.__leave = followSongs(list);
    const S = {
        period: store.get('auraTop.period', 'month'),
        by: store.get('auraTop.by', 'tracks'),
        mix: null, data: null, mixData: null,
    };

    function chip(text, on, fn, tip) {
        const b = button('ml-chip' + (on ? ' on' : ''), text);
        if (tip) b.dataset.tip = tip;
        b.addEventListener('click', fn);
        return b;
    }

    function paintHead() {
        const title = el('span', 'ml-tp-title', TEXTS.top);
        const kids = [title];
        if (S.mix) {
            const back = button('ml-lk', TEXTS.back);
            back.addEventListener('click', () => { S.mix = null; paint(); });
            kids.push(back, el('span', 'ml-tp-mixname', TEXTS.mixes[S.mix]));
        } else {
            for (const [k, t] of Object.entries(PERIODS)) kids.push(chip(t, S.period === k, () => { S.period = k; store.set('auraTop.period', k); load(); }));
            kids.push(el('span', 'ml-tp-gap'));
            for (const [k, t] of Object.entries(BY)) kids.push(chip(t, S.by === k, () => { S.by = k; store.set('auraTop.by', k); paint(); }));
        }
        const play = button('ml-btn ml-tp-play', S.mix ? TEXTS.playAll : TEXTS.play50);
        play.addEventListener('click', () => {
            const paths = currentTracks().slice(0, S.mix ? 500 : 50).map(t => t.path);
            if (paths.length) playPaths(paths).catch(e => ctx.toast(String(e?.message || e)));
        });
        kids.push(el('span', 'ml-grow'), play);
        head.replaceChildren(...kids);
    }

    function paintMixes() {
        mixes.hidden = !!S.mix;
        const n = S.mixData?.neverCount;
        mixes.replaceChildren(
            ...Object.entries(TEXTS.mixes).map(([k, t]) => chip(k === 'never' && n ? `${t} · ${n}` : t, false, async () => {
                S.mix = k;
                if (!S.mixData) await loadMixes();
                paint();
            }, TEXTS.mixTip[k])),
            el('span', 'ml-grow'),
            el('span', 'ml-tp-rule', S.data ? `${TEXTS.rule} · ${TEXTS.sum(S.data.plays || 0, hoursText(S.data.heardS)).toUpperCase()}` : TEXTS.rule),
        );
    }

    const MIN_PLAYS = 5;
    const currentTracks = () => (S.mix ? S.mixData?.[S.mix] || [] : S.data?.tracks || []);

    function trackRow(t, i, all, max) {
        const r = el('div', 'ml-tp-row');
        const rank = el('span', 'ml-tp-k', String(S.mix ? i + 1 : t.rank));
        const mid = el('div', 'ml-tp-mid');
        const title = el('div', 'ml-tp-t', t.title || t.path.split(/[\\/]/).pop());
        if (!S.mix) {
            const a = arrow(t.rank, t.was);
            title.append(el('span', 'ml-tp-ar ' + a.cls, a.text));
        }
        mid.append(title, el('div', 'ml-tp-s', [t.artist || t.albumArtist, t.album].filter(Boolean).join(' · ')));
        const bar = el('div', 'ml-tp-bar');
        if (!S.mix && max) {
            const i2 = el('i');
            i2.style.width = `${Math.max(3, Math.round(((t.plays || 0) / max) * 100))}%`;
            bar.append(i2);
        }
        const info = S.mix === 'skipped' ? TEXTS.skips(t.skips || 0) : S.mix ? lastText(t.added) : `${playsText(t.plays || 0)} · ${lastText(t.last)}`;
        const play = () => playPaths(all.map(x => x.path), { at: i }).catch(() => {});
        const ra = rowActions({ path: t.path, tag: t.tag, hiRes: t.hiRes, dsd: t.dsd, kbps: t.kbps, rate: t.rate, mode: t.mode, name: t.title, durationS: t.durationS, play, toast: ctx.toast });
        r.append(rank, thumb(t.cover, t.album || t.title), mid, bar, el('span', 'ml-tp-n', info), ra);
        r.addEventListener('dblclick', ra.__play);
        r.oncontextmenu = e => { e.preventDefault(); ra.__menu?.({ x: e.clientX, y: e.clientY }); };
        return r;
    }

    function groupRow(g, max, tracks) {
        const r = el('div', 'ml-tp-row');
        const bar = el('div', 'ml-tp-bar');
        const i2 = el('i');
        i2.style.width = `${Math.max(3, Math.round((g.plays / max) * 100))}%`;
        bar.append(i2);
        const mid = el('div', 'ml-tp-mid');
        mid.append(el('div', 'ml-tp-t', g.title), el('div', 'ml-tp-s', g.sub));
        r.append(el('span', 'ml-tp-k', String(g.rank)), thumb(g.cover, g.title), mid, bar, el('span', 'ml-tp-n', `${playsText(g.plays)} · ${lastText(g.last)}`));
        const p = rowPlay();
        const mine = tracks.filter(t => (S.by === 'albums' ? (t.albumId || `${t.albumArtist}\u0000${t.album}`) === g.key : (t.albumArtist || t.artist || '').toLowerCase() === g.key));
        p.addEventListener('click', () => playPaths(mine.map(t => t.path)).catch(() => {}));
        r.append(p);
        return r;
    }

    function paintList() {
        const tracks = currentTracks();
        if (!tracks.length) {
            list.replaceChildren(el('div', 'ml-og-note', S.mix ? TEXTS.emptyMix : TEXTS.empty));
            return;
        }
        if (S.mix || S.by === 'tracks') {
            // My Top's songs: those heard MIN_PLAYS times at least (Anton 12.12).
            const shown = S.mix ? tracks : tracks.filter(t => (t.plays || 0) >= MIN_PLAYS);
            if (!shown.length) { list.replaceChildren(el('div', 'ml-og-note', tr('top.minPlays', { n: MIN_PLAYS }))); return; }
            const max = Math.max(...shown.map(t => t.plays || 0), 1);
            list.replaceChildren(...shown.slice(0, 300).map((t, i) => trackRow(t, i, shown, max)));
        } else {
            const groups = aggregate(tracks, S.by);
            const max = Math.max(...groups.map(g => g.plays), 1);
            list.replaceChildren(...groups.slice(0, 200).map(g => groupRow(g, max, tracks)));
        }
    }

    function paintKpis() {
        kpis.hidden = !!S.mix || !S.data?.tracks?.length;
        if (kpis.hidden) return;
        const k = (v, t) => { const d = el('div', 'ml-og-kpi'); d.append(el('b', null, v), el('span', null, t)); return d; };
        kpis.replaceChildren(
            k(hoursText(S.data.heardS), TEXTS.kpi.heard),
            k(String(S.data.plays || 0), TEXTS.kpi.plays),
            k(String(S.data.tracks.length), TEXTS.kpi.tracks),
            k(hiResShare(S.data.tracks), TEXTS.kpi.hires),
        );
    }

    function paint() { paintHead(); paintMixes(); paintList(); paintKpis(); }

    async function load() {
        try { S.data = await lib('lib_top', { period: S.period }); } catch (e) { S.data = null; ctx.toast(String(e?.message || e)); }
        paint();
    }
    async function loadMixes() {
        try { S.mixData = await lib('lib_mixes'); } catch (_) { S.mixData = {}; }
    }

    node.__after = async () => { paint(); await load(); await loadMixes(); paintMixes(); };
    node.__refresh = () => load();
    return node;
}

export function recentPage(ctx) {
    const node = el('div', 'ml-topp');
    const head = el('div', 'ml-tp-head');
    const list = el('div', 'ml-tp-list');
    node.append(head, list);
    node.__leave = followSongs(list);
    let tracks = [];

    function paint() {
        const play = button('ml-btn ml-tp-play', TEXTS.playAll);
        play.addEventListener('click', () => tracks.length && playPaths(tracks.map(t => t.path)).catch(e => ctx.toast(String(e?.message || e))));
        head.replaceChildren(el('span', 'ml-tp-title', TEXTS.recent), el('span', 'ml-tp-rule', tracks.length ? tr('top.days30', { count: tracks.length }) : ''), el('span', 'ml-grow'), play);
        if (!tracks.length) { list.replaceChildren(el('div', 'ml-og-note', TEXTS.emptyRecent)); return; }
        const kids = [];
        let i = 0;
        for (const g of byDay(tracks)) {
            kids.push(el('div', 'ml-tp-day', g.label));
            for (const t of g.tracks) {
                const at = i++;
                const r = el('div', 'ml-tp-row');
                const mid = el('div', 'ml-tp-mid');
                mid.append(el('div', 'ml-tp-t', t.title || t.path.split(/[\\/]/).pop()), el('div', 'ml-tp-s', [t.artist || t.albumArtist, t.album].filter(Boolean).join(' · ')));
                const play = () => playPaths(tracks.map(x => x.path), { at }).catch(() => {});
                const ra = rowActions({ path: t.path, tag: t.tag, hiRes: t.hiRes, dsd: t.dsd, kbps: t.kbps, rate: t.rate, mode: t.mode, name: t.title, durationS: t.durationS, play, toast: ctx.toast });
                r.append(el('span', 'ml-tp-k'), thumb(t.cover, t.album || t.title), mid, el('div', 'ml-tp-bar'), el('span', 'ml-tp-n', lastText(t.added)), ra);
                r.addEventListener('dblclick', ra.__play);
                r.oncontextmenu = e => { e.preventDefault(); ra.__menu?.({ x: e.clientX, y: e.clientY }); };
                kids.push(r);
            }
        }
        list.replaceChildren(...kids);
    }

    async function load() {
        try { tracks = (await lib('lib_recent', { days: 30 })).tracks || []; } catch (_) { tracks = []; }
        paint();
    }
    node.__after = () => load();
    node.__refresh = () => load();
    return node;
}
