// ══════════════════════════════════════════════════════════════════════
// A track row's right end, the same in every list of the library (Anton
// 10.12): the track's format, its length, Play (Pause while it is the one
// that plays), Convert to what is heard now, and "more" (play, queue, add to
// a playlist, convert). Albums, search, playlists, My Top, Recently added
// and Discovery all use it; Discovery adds Download where the track is not
// in the library yet.
// ══════════════════════════════════════════════════════════════════════

import { playerStatus, togglePlayback } from '../player.js';
import { playingPath, queuePaths, addTarget, playlists, addToPlaylist } from './play.js';
import { createPlaylist } from '../library.js';
import { planFor, convertPaths } from './convert.js';
import { openMenu } from './menu.js';
import { fmtKind, time } from './model.js';
import { t as tr } from '../i18n.js';
import { pressPlay, pressedPath, hasPress } from './press.js';

// The triangle's box sits a little right of the middle, its weight (the
// centroid) a little left: it looks centred in the ring (Anton 10.12).
const PLAY = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M7.5 5v14L18 12z"/></svg>';
// The queue's Convert "C" (icons.js ICON_CONVERT), its circle's centre in
// the middle of the box (the queue's sits 1 unit right).
const CONVERT = '<svg viewBox="0.5 0 14 12" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" aria-hidden="true"><path d="M13 3.5A5.6 5.6 0 1 0 13 8.5"/></svg>';
const PAUSE = '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M7 5h3.5v14H7zM13.5 5H17v14h-3.5z"/></svg>';
const MORE = '<svg viewBox="0 0 16 16" aria-hidden="true"><circle cx="3" cy="8" r="1.5"/><circle cx="8" cy="8" r="1.5"/><circle cx="13" cy="8" r="1.5"/></svg>';

function el(tag, cls, text) {
    const n = document.createElement(tag);
    if (cls) n.className = cls;
    if (text != null) n.textContent = text;
    return n;
}
function btn(cls, html, tip) {
    const b = el('button', cls);
    b.type = 'button';
    b.innerHTML = html;
    if (tip) { b.title = tip; b.setAttribute('aria-label', tip); }
    return b;
}

/// The format's badge (green for hi-res, violet for DSD).
export function fmtBadge(tag, hiRes, dsd) {
    const s = el('span', 'ml-fmt', tag || '');
    const k = fmtKind(tag, hiRes, dsd);
    if (k) s.classList.add(k);
    return s;
}

const nameOf = path => String(path || '').split(/[\\/]/).pop().replace(/\.[a-z0-9]{2,5}$/i, '');
const target = tag => planFor({ tag }).text.replace(/^Convert\s*→\s*/, '');

/// `paths` converted to what is heard now; what happened as a toast.
export async function convertTracks(paths, tag, toast = () => {}) {
    try {
        const r = await convertPaths(paths, planFor({ tag }).value);
        if (r.busy) toast(tr('lib.convBusy'));
        else if (r.unsupported) toast(tr('lib.convNoMod'));
        else if (r.started) toast(tr('lib.converting', { count: r.count }));
    } catch (e) { toast(String(e?.message || e)); }
}

const added = (n, name) => (n ? tr('lib.added', { count: n, name }) : tr('lib.already', { name }));

/// A track's menu: play, queue, a playlist, convert.
export function trackMenu(at, { path, tag, name, play, toast = () => {} }) {
    const title = name || nameOf(path);
    openMenu(at, [
        { text: tr('lib.play'), cls: 'pri', tap: play },
        { text: tr('lib.mQueue'), tap: () => toast(added(queuePaths([path]), addTarget().name)) },
        { sep: true },
        { group: tr('lib.mToPlaylist') },
        ...playlists().map(p => ({ text: p.name, hint: String(p.count), tap: () => toast(added(addToPlaylist(p.id, [path]), p.name)) })),
        { text: tr('lib.mNewPlaylist'), cls: 'dim', tap: () => { const id = createPlaylist(title); toast(added(addToPlaylist(id, [path]), title)); } },
        { sep: true },
        { text: tr('lib.mConvert', { t: target(tag) }), cls: 'cv', tap: () => convertTracks([path], tag, toast) },
    ]);
}

/// The row's right end. `play`: starts the track (in its list); `menu`:
/// false for a page with a menu of its own (Discovery's), or a function
/// (at) => void; `durationS`: the length shown before the buttons.
export function rowActions({ path, tag, hiRes, dsd, name, durationS, play, toast = () => {}, menu = true, fresh = false }) {
    const box = el('span', 'ml-ra');
    box.append(fmtBadge(tag, hiRes, dsd));
    box.append(el('span', 'ml-td', durationS > 0 ? time(durationS) : ''));
    const pb = btn('ml-rowplay' + (fresh ? ' fresh' : ''), PLAY, tr('lib.play'));
    pb.dataset.path = path;
    pb.dataset.mode = 'play';
    pb.addEventListener('click', e => {
        e.stopPropagation();
        const s = playerStatus();
        const real = playingPath(s);
        if (pressedPath(real, s) === path) return; // already on its way
        if (real === path && (s.state === 'playing' || s.state === 'paused')) togglePlayback();
        else {
            // Pause at once, a ring turning round it until the first sound
            // (Anton 10.12: a press with nothing to see for 5 s looked hung);
            // the green row moves to this track at once too (press.js).
            pressPlay(path);
            play?.();
        }
        paintRowPlays();
        startTicker();
    });
    const cv = btn('ml-rowconv', CONVERT, tr('lib.mConvert', { t: target(tag) }));
    cv.addEventListener('mouseenter', () => { cv.title = tr('lib.mConvert', { t: target(tag) }); });
    cv.addEventListener('click', async e => {
        e.stopPropagation();
        cv.disabled = true;
        try { await convertTracks([path], tag, toast); } finally { cv.disabled = false; }
    });
    box.append(pb, cv);
    if (menu) {
        const open = typeof menu === 'function' ? menu : at => trackMenu(at, { path, tag, name, play, toast });
        const mb = btn('ml-more', MORE, tr('lib.more'));
        mb.addEventListener('click', e => { e.stopPropagation(); open(mb); });
        box.append(mb);
        box.__menu = open;
    }
    paintOne(pb, playerStatus());
    startTicker();
    return box;
}

/// The press's track is being made ready (or still on its way to the
/// player): Pause shows already, a ring turns round it. Given up after
/// PRESS_LIMIT_MS (a track that never starts goes back to Play).
function arming(path, real, s) {
    if (real === path && s?.state === 'preparing') return true;
    return pressedPath(real, s) === path;
}

/// Play turns Pause on the track that plays, and back; from the press to
/// the first sound it is Pause with a turning ring.
function paintOne(b, s) {
    const real = playingPath(s);
    const shown = pressedPath(real, s) ?? real;
    const arm = arming(b.dataset.path, real, s);
    // The row of the press's track is the one on the air from the press on;
    // the row of what played before is not (Anton 10.12).
    const on = shown === b.dataset.path;
    b.classList.toggle('arming', arm);
    const mode = arm || (on && s?.state === 'playing') ? 'pause' : 'play';
    if (b.dataset.mode !== mode) {
        b.dataset.mode = mode;
        b.innerHTML = mode === 'pause' ? PAUSE : PLAY;
        const t = mode === 'pause' ? tr('row.pause') : tr('lib.play');
        b.title = t;
        b.setAttribute('aria-label', t);
    }
    b.classList.toggle('on', on);
    b.closest('.ml-trk, .ml-tp-row, .ml-ds-row, .ml-fr')?.classList.toggle('ml-on-air', on);
}

export function paintRowPlays() {
    const all = document.querySelectorAll('.ml-rowplay[data-path]');
    if (!all.length) return 0;
    let s = null;
    try { s = playerStatus(); } catch (_) {}
    for (const b of all) paintOne(b, s);
    return all.length;
}

let ticker = 0;
function startTicker() {
    if (ticker) return;
    // Quicker while a press waits for its sound: the ring goes as it is heard.
    let n = 0;
    ticker = setInterval(() => {
        if (!hasPress() && n++ % 4) return;
        if (!paintRowPlays()) { clearInterval(ticker); ticker = 0; }
    }, 150);
}
