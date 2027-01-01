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
import { createPlaylist, entrySig, madeVersions, forgetVersions, checkConvRecords, getPlaylists, convertedFile, convertedWith, stampedOf, stampedVersionsOf, rackSig, withStage, forgetStampMatches } from '../library.js';
import { planFor, convertPaths, knownModulators, converterModulators, rackFs } from './convert.js';
import { state } from '../state.js';
import { renderFileQueue } from '../dropzone.js';
import { confirmAt } from '../confirm-pop.js';
import { playingVersion } from './play.js';
import { formatMenu } from './convert-format.js';
import { rateOfTag } from './model.js';
import { openMenu } from './menu.js';
import { fmtKind, time } from './model.js';
import { t as tr } from '../i18n.js';
import { pressPlay, pressedPath, hasPress, AIR_EVENT, PRESS_EVENT } from './press.js';
import { fetchQueue, upgradeTracks, UPGRADE_TEXTS } from './restore.js';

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
/// `value`: a format asked for (Convert as); none, what the player plays.
export async function convertTracks(paths, tag, toast = () => {}, value = null) {
    try {
        const r = await convertPaths(paths, value || planFor({ tag }).value);
        if (r.busy) toast(tr('lib.convBusy'));
        else if (r.unsupported) toast(tr('lib.convNoMod'));
        else if (r.started) toast(tr('lib.converting', { count: r.count }));
        else if (r.done) toast(tr('lib.convDone'));
    } catch (e) { toast(String(e?.message || e)); }
}

/// "Convert as": what the player plays first (ticked), then FLAC and each
/// DSD rate. A pick converts to that format now, with the rest of the
/// player's settings; it is not kept: the C goes on making what plays.
export function convertAsItems(tag, then = () => {}) {
    const mods = knownModulators();
    if (!mods) converterModulators().catch(() => {});
    const p = planFor({ tag });
    return formatMenu(mods, p.heard, { fs: rackFs(), srcRate: rateOfTag(tag) }).map(i => (i.sep ? i : {
        text: i.text,
        hint: i.heard ? '\u2713' : '',
        tap: () => then(i.value),
    }));
}

// ── a track's converted versions (Anton 14.12) ─────────────────────────
const low = p => String(p || '').toLowerCase();
const allRows = () => [...state.list, ...getPlaylists().flatMap(p => p.entries || [])];

/// Of these sources, the ones (lower-case) converted already with the
/// settings of now, in the format `value` (none: the player's): a row of
/// theirs has its record, or a file found by its stamp (none recorded: the
/// app was closed while it was made). A version pinned by hand does not
/// count (C makes the settings' own). A track with no row: a file its
/// stamp says was made with the rack.
function convertedSources(paths, value) {
    const fmt = value || undefined;
    const want = new Map(paths.map(p => [low(p), p]));
    const out = new Set();
    const seen = new Set();
    for (const e of allRows()) {
        const k = low(e.path);
        if (!e.path || !want.has(k) || out.has(k)) continue;
        seen.add(k);
        if (convertedWith(e, entrySig(e, fmt), fmt)) out.add(k);
    }
    for (const [k, p] of want) {
        if (!seen.has(k) && stampedOf(p, withStage(rackSig(fmt), p), fmt)) out.add(k);
    }
    return out;
}

/// Every converted version of `path` known to the app, the one its row plays
/// now first: [{ out, now }].
function versionsOf(path) {
    const k = low(path);
    const seen = new Map();
    for (const e of allRows()) {
        if (low(e.path) !== k) continue;
        const sig = entrySig(e);
        const now = convertedFile(e);
        if (now && !seen.has(low(now))) seen.set(low(now), { out: now, now: true });
        // Versions the stamps told of, made with any settings.
        for (const o of stampedVersionsOf(e.path)) if (!seen.has(low(o))) seen.set(low(o), { out: o, now: false });
        for (const c of e.convs || []) {
            const o = low(c.out);
            const now = c.sig === sig;
            if (!seen.has(o)) seen.set(o, { out: c.out, now });
            else if (now) seen.get(o).now = true;
        }
        for (const c of e.stale || []) if (!seen.has(low(c.out))) seen.set(low(c.out), { out: c.out, now: false });
    }
    for (const v of madeVersions()) {
        if (low(v.source) === k && !seen.has(low(v.out))) seen.set(low(v.out), { out: v.out, now: false });
    }
    return [...seen.values()].sort((a, b) => Number(b.now) - Number(a.now));
}

/// A version's name in a menu: what its file name says of it (rates, filter,
/// format), not the whole long name.
function versionLabel(out) {
    const name = String(out).split(/[\\/]/).pop();
    const ext = (name.match(/\.([a-z0-9]{2,5})$/i)?.[1] || '').toUpperCase();
    const inner = name.match(/\[AE · ([^\]]+)\]/)?.[1];
    if (!inner) return name;
    return `${inner.split(' · ').slice(0, 3).join(' · ')}${ext ? ` · ${ext}` : ''}`;
}

/// Deletes these versions for good (asked first, under `anchor`); the rows
/// that played them play their source again.
async function deleteVersions(outs, anchor, toast) {
    const n = outs.length;
    const ok = await confirmAt(anchor, { text: n > 1 ? tr('lib.delConvAskAll', { n }) : tr('conv.delAsk'), yes: tr('conv.del'), danger: true });
    if (!ok) return;
    let playing = null;
    try { playing = low(playingVersion(playerStatus())); } catch (_) {}
    const paths = outs.filter(p => low(p) !== playing);
    if (paths.length < n) toast(tr('conv.busy'));
    if (!paths.length) return;
    const invoke = window.__TAURI__?.core?.invoke;
    let res;
    try { res = await invoke('conv_trash', { paths }); }
    catch (e) { toast(String(e?.message || e)); return; }
    const gone = new Set(res.filter(r => r.ok).map(r => low(r.path)));
    const bad = res.filter(r => !r.ok);
    if (gone.size) toast(tr('lib.convDeleted', { n: gone.size }));
    if (bad.length) toast(tr('conv.failed', { n: bad.length }) + (bad[0].error ? `: ${bad[0].error}` : ''));
    if (gone.size) { forgetVersions(gone); forgetStampMatches(); }
    try { await checkConvRecords(state.list, invoke); renderFileQueue(); } catch (_) {}
    convertsAt = 0;
    paintRowPlays();
}

/// The menu's "Delete converted version": each version, and all of them.
function deleteItems(path, anchor, toast) {
    const vers = versionsOf(path);
    if (!vers.length) return [];
    return [
        { sep: true },
        { text: tr('lib.mDelConv'), sub: [
            ...vers.map(v => ({ text: versionLabel(v.out), hint: v.now ? '✓' : '', tip: v.out, tap: () => deleteVersions([v.out], anchor, toast) })),
            ...(vers.length > 1 ? [
                { sep: true },
                { text: tr('lib.mDelConvAll', { n: vers.length }), tap: () => deleteVersions(vers.map(v => v.out), anchor, toast) },
            ] : []),
        ] },
    ];
}

const added = (n, name) => (n ? tr('lib.added', { count: n, name }) : tr('lib.already', { name }));

/// A track's menu: play, queue, a playlist, convert, Upgrade (a better copy
/// from Soulseek in its place, when the app has the download queue).
export function trackMenu(at, { path, tag, name, play, toast = () => {}, dsd = false, kbps = 0, rate = 0, remove = null }) {
    const title = name || nameOf(path);
    // The card that asks before a delete stands under the menu's button, or
    // the row a right click opened it on.
    // The row's ⋯, whichever way the menu was opened (Anton 14.12): the card
    // points at it, and it stays shown while the card is up (medialib.css).
    const rowSel = '.ml-trk, .ml-fr, .ml-tp-row, .ml-ds-row';
    const row = at instanceof Element ? at.closest(rowSel)
        : document.elementFromPoint(at?.x ?? 0, at?.y ?? 0)?.closest(rowSel);
    const anchor = row?.querySelector('.ml-more') || (at instanceof Element ? at : row) || document.body;
    openMenu(at, [
        { text: tr('lib.play'), cls: 'pri', tap: play },
        { text: tr('lib.mQueue'), tap: () => toast(added(queuePaths([path]), addTarget().name)) },
        { sep: true },
        // The playlists in a menu of their own beside it (Anton 13.12): a
        // long list no longer pushes Upgrade and Convert out of sight.
        { text: tr('lib.mToPlaylist'), sub: [
            ...playlists().map(p => ({ text: p.name, hint: String(p.count), tap: () => toast(added(addToPlaylist(p.id, [path]), p.name)) })),
            { sep: true },
            { text: tr('lib.mNewPlaylist'), cls: 'dim', tap: () => { const id = createPlaylist(title); toast(added(addToPlaylist(id, [path]), title)); } },
        ] },
        // On a playlist's own page: the row out of it (the file stays).
        ...(remove ? [{ text: tr('lib.mFromPlaylist'), tap: remove }] : []),
        // Upgrade on its own, next to last, shimmering; Convert last.
        ...(fetchQueue ? [
            { sep: true },
            { text: UPGRADE_TEXTS.row, cls: 'upg', tip: UPGRADE_TEXTS.rowTip, tap: () => upgradeTracks([{ path, name, tag, dsd, kbps, rate }]).then(toast, e => toast(String(e?.message || e))) },
            // A broken file (Anton 24.12: cut short at its sender): the track again, its copy checked to the end.
            { text: UPGRADE_TEXTS.again, tip: UPGRADE_TEXTS.againTip, tap: () => upgradeTracks([{ path, name, tag, dsd, kbps, rate }], { again: true }).then(toast, e => toast(String(e?.message || e))) },
        ] : []),
        { sep: true },
        // Convert as only (Anton 14.12): the row's C makes what the player
        // plays; here another format, with the player's settings.
        { text: tr('lib.mConvertAs'), cls: 'cv', sub: convertAsItems(tag, v => convertTracks([path], tag, toast, v)) },
        ...deleteItems(path, anchor, toast),
    ]);
}

/// The row's right end. `play`: starts the track (in its list); `menu`:
/// false for a page with a menu of its own (Discovery's), or a function
/// (at) => void; `durationS`: the length shown before the buttons.
/// A track's badges, one over the other, bricks of one size (Anton 12.12),
/// the same in every list: the format in its colour, the channels (stereo
/// green, mono light blue), the bit rate (amber).
/// Three bricks of one size (Anton 12.12): the file's format (grey: FLAC,
/// MP3, WAV, OPUS…), its resolution (bits/kHz in green for PCM, DSD64 in
/// violet, a lossy file's kHz in grey), its bit rate (amber for lossy under
/// 256 kbps, green from 256 up and for lossless).
export function badgeStack(tag, hiRes, dsd, kbps, mode, rate = 0, path = '') {
    const box = el('span', 'ml-badges');
    const ext = (String(path).match(/\.([A-Za-z0-9]{2,5})$/)?.[1] || '').toUpperCase();
    const lossy = tag && !/\//.test(tag) && !/^DSD/i.test(tag);
    if (ext) box.append(el('span', 'ml-fmt ml-brick fx', ext));
    box.append(lossy ? el('span', 'ml-fmt', rate > 0 ? `${khz(rate)} kHz` : '') : fmtBadge(tag, hiRes, dsd));
    // Lossy under 256 kbps in amber; lossy from 256 up and lossless in the
    // green of the resolution (Anton 13.12).
    box.append(el('span', `ml-fmt ml-brick kb${lossy && kbps < 256 ? '' : ' good'}`, kbps ? `${kbps} kbps` : ''));
    return box;
}
const khz = r => { const k = r / 1000; return Number.isInteger(k) ? String(k) : k.toFixed(1); };

export function rowActions({ path, tag, hiRes, dsd, name, durationS, play, toast = () => {}, menu = true, fresh = false, kbps = 0, mode = '', rate = 0, remove = null }) {
    const box = el('span', 'ml-ra');
    box.append(badgeStack(tag, hiRes, dsd, kbps, mode, rate, path));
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
    // A click on the row itself: the same press, the row lit and its colour
    // at once, the sound when it comes (Anton 14.12: the row waited for the
    // player). The track that plays already is left alone.
    box.__play = () => {
        const s = playerStatus();
        const real = playingPath(s);
        if (pressedPath(real, s) === path || (real === path && s?.state === 'playing')) return;
        pressPlay(path);
        play?.();
        paintRowPlays();
        startTicker();
    };
    const cv = btn('ml-rowconv', CONVERT, tr('lib.mConvert', { t: target(tag) }));
    cv.dataset.path = path;
    cv.dataset.tag = tag || '';
    cv.addEventListener('click', async e => {
        e.stopPropagation();
        cv.disabled = true;
        try { await convertTracks([path], tag, toast); } finally { cv.disabled = false; }
    });
    box.append(pb, cv);
    if (menu) {
        const open = typeof menu === 'function' ? menu : at => trackMenu(at, { path, tag, name, play, toast, dsd, kbps, rate, remove });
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
    paintConverts();
    return all.length;
}

/// The C of a track converted already with what is heard now is not shown
/// (Anton 14.12); it comes back when a setting changes. Its place stays, so
/// the rows keep their columns.
let convertsAt = 0;
function paintConverts() {
    const now = performance.now();
    if (now - convertsAt < 500) return;
    convertsAt = now;
    const cvs = document.querySelectorAll('.ml-rowconv[data-path]');
    if (!cvs.length) return;
    // The format Convert makes for each tag; the C's of one format together.
    const values = new Map();
    const byValue = new Map();
    for (const cv of cvs) {
        const tag = cv.dataset.tag || '';
        if (!values.has(tag)) { try { values.set(tag, planFor({ tag }).value); } catch (_) { values.set(tag, null); } }
        const v = values.get(tag);
        if (!byValue.has(v)) byValue.set(v, []);
        byValue.get(v).push(cv);
    }
    for (const [v, list] of byValue) {
        let done;
        try { done = convertedSources(list.map(cv => cv.dataset.path), v); } catch (_) { continue; }
        for (const cv of list) cv.classList.toggle('ml-done', done.has(low(cv.dataset.path)));
    }
}

// The player moved on, or a press: Play/Pause and the green row follow at
// once, in the same moment as every other list (press.js AIR_EVENT).
const repaintNow = () => { if (ticker) paintRowPlays(); };
globalThis.addEventListener?.(AIR_EVENT, repaintNow);
globalThis.addEventListener?.(PRESS_EVENT, repaintNow);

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
