// ══════════════════════════════════════════════════════════════════════
// Restore: the rows of a playlist whose file is gone come back from
// Soulseek through the download queue (fetch-queue.js), into a music
// folder of the library; each playlist row then plays the new file.
// Upgrade: a file that is there gets a better copy the same way, in its
// own folder and name; the old file goes to the Recycle Bin.
// ══════════════════════════════════════════════════════════════════════

import { createFetchQueue, trackOfPath, upgradeItem, SEARCH_GAP } from './fetch-queue.js';
import { watchStreams, stopStreamOf, mayTakeOver, noteArrived, noteLost, neverOpened } from './stream-play.js';
import { courier, specOf, whyOf, keptRoot } from './discovery-courier.js';
import { playlists, playlistTracks, playPaths, reloadFile } from './play.js';
import { repointPaths } from '../library.js';
import { playFileAt } from '../player.js';
import { rescanFor, lib, onMediaLibrary } from './api.js';
import { followMoves } from './follow-moves.js';
import { t as tr } from '../i18n.js';

// A track the library saw move (renamed, moved, upgraded to another format):
// the playlists' rows follow it, on whatever page is open now or later.
let following = false;
onMediaLibrary(ev => {
    if (ev.type !== 'status' || following) return;
    if (ev.was && ev.status?.moveSeq === ev.was.moveSeq) return;
    following = true;
    followMoves(lib, repointPaths).catch(() => {}).finally(() => { following = false; });
});

export const RESTORE_TEXTS = {
    one: tr('restore.one'),
    oneTip: tr('restore.oneTip'),
    all: tr('restore.all'),
    allTip: tr('restore.allTip'),
    none: tr('restore.none'),
    noneAll: tr('restore.noneAll'),
    queued: n => tr('restore.queued', { count: n }),
    connect: tr('restore.connect'),
    row: tr('restore.row'),
    rowTip: tr('restore.rowTip'),
    rowQueued: tr('restore.rowQueued'),
};

export const UPGRADE_TEXTS = {
    row: tr('upgrade.row'),
    rowTip: tr('upgrade.rowTip'),
    all: tr('upgrade.all'),
    allTip: tr('upgrade.allTip'),
    none: tr('upgrade.none'),
    queued: n => tr('upgrade.queued', { n }),
    again: tr('upgrade.again'),
    againTip: tr('upgrade.againTip'),
    againQueued: n => tr('upgrade.againQueued', { n }),
};

/// Whether Soulseek is signed in (the queue waits for it otherwise).
export const courierReady = () => courier.ready();

const tauri = () => (typeof window !== 'undefined' ? window.__TAURI__ : null) || null;

/// Paths of `paths` that are not on disk now.
export async function missingOf(paths, invoke = (c, a) => tauri()?.core?.invoke(c, a)) {
    if (!paths.length) return [];
    const ok = await invoke('player_paths_exist', { paths });
    return paths.filter((_, i) => ok?.[i] === false);
}

/// The queue's item for a lost playlist row.
export function restoreItem(row) {
    const t = trackOfPath(row.path, row.name);
    return { track: { name: t.title, artist: t.artist, album: t.album, trackNumber: t.trackNumber }, origin: { kind: 'restore', path: row.path } };
}

let rescanTimer = null;
/// The app's one queue (null outside the app).
export const fetchQueue = tauri()?.core?.invoke ? createFetchQueue({
    source: courier,
    gap: SEARCH_GAP,
    // Restore and Upgrade: the app's own queue (or the streamer's), which
    // goes on with no page open; their files are taken in there, and the
    // playlists follow through the library's moves (follow-moves.js).
    server: {
        call: (cmd, args) => tauri().core.invoke('dlq_call', { cmd, args }),
        specOf: it => specOf(it, keptRoot()),
        words: whyOf,
    },
    onArrived: (job, r) => {
        // Restored, or upgraded under another type (.mp3 → .flac): every playlist row follows.
        if (job.origin?.path && r?.path && r.path !== job.origin.path) {
            repointPaths(new Map([[job.origin.path, r.path]]));
            // …and its plays (Anton 13.12: an upgraded track left My Top).
            lib('lib_moved', { pairs: [[job.origin.path, r.path]] }).catch(() => {});
        }
        // The library reads its folders once the arrivals pause.
        clearTimeout(rescanTimer);
        rescanTimer = setTimeout(() => rescanFor().catch(() => {}), 2500);
    },
    // Upgraded or downloaded again (Anton 24.12: the new copy played only
    // after a restart): the row takes the new file, and if it was on the
    // air it goes on from the same second.
    onUpgraded: (job, r) => { reloadFile(job.origin.path, r.path).catch(() => {}); },
    // Download and play (Discovery): it plays the moment it is here, from
    // whichever page the listener is on by then.
    onPlay: async (job, r) => {
        // Something else put on since the press: it stays downloaded only.
        try { if (!mayTakeOver(job, await tauri()?.core?.invoke('player_status'))) return; } catch (_) {}
        playPaths([r.path]).catch(() => {});
    },
    // Played as it downloaded: the stream gives way to the whole file at the
    // second heard, if it is still what plays (paused: it stays paused there).
    // Played as it downloaded: its stream plays on to its end; a seek in it
    // from now on goes to the whole file (player.js).
    // A stream asked for just as the file was moved never opened it: the
    // whole file plays from there instead.
    onHandOver: async (job, r) => {
        noteArrived(job.streamPath, r.path);
        const at = neverOpened(await tauri()?.core?.invoke('player_status').catch(() => null), job.streamPath);
        if (at != null) playFileAt(r.path, at);
    },
    // A copy that played as it downloaded was refused (its tags name another
    // recording, it was cut short) and another took its place: a seek in its
    // stream, and its amplitude, go to the one that came.
    onLeft: (paths, path) => { for (const p of paths) path ? noteArrived(p, path) : noteLost(p); },
    // Cancelled while it played as it downloaded: its stream stops too.
    onCancel: job => { stopStreamOf(job, { invoke: (c, args) => tauri()?.core?.invoke(c, args) }); },
}) : null;
if (fetchQueue) courier.onInfo(i => { if (i.signedIn) fetchQueue.kick(); });
// Download and play: a track asked to play starts while it downloads when it can.
if (fetchQueue) watchStreams(fetchQueue, { invoke: (c, args) => tauri()?.core?.invoke(c, args) });

/// Puts the missing rows of the playlists `ids` (all when null) into the
/// queue; what to tell the listener.
export async function restorePlaylists(ids = null) {
    if (!fetchQueue) return RESTORE_TEXTS.connect;
    const want = ids ? new Set(ids) : null;
    const rows = [];
    for (const p of playlists()) if (!want || want.has(p.id)) rows.push(...playlistTracks(p.id));
    const seen = new Set();
    const uniq = rows.filter(r => r.path && !seen.has(r.path) && seen.add(r.path));
    const gone = new Set(await missingOf(uniq.map(r => r.path)));
    const lost = uniq.filter(r => gone.has(r.path));
    if (!lost.length) return ids ? RESTORE_TEXTS.none : RESTORE_TEXTS.noneAll;
    const n = fetchQueue.add(lost.map(restoreItem));
    return `${RESTORE_TEXTS.queued(n)}${courier.ready() ? '' : ' ' + RESTORE_TEXTS.connect}`;
}

/// Upgrade: `rows` (library rows, or a playlist's `{ path, name }`) that are
/// on disk into the queue, each fetched only if a better copy is found;
/// what to tell the listener.
export async function upgradeTracks(rows, { again = false } = {}) {
    if (!fetchQueue) return RESTORE_TEXTS.connect;
    const seen = new Set();
    const uniq = (rows || []).filter(r => r?.path && !seen.has(r.path) && seen.add(r.path));
    const gone = new Set(await missingOf(uniq.map(r => r.path)));
    const here = uniq.filter(r => !gone.has(r.path));
    if (!here.length) return UPGRADE_TEXTS.none;
    // What the library knows of each (its tags and quality), where it knows it.
    let info = [];
    try { info = (await lib('lib_tracks', { paths: here.map(r => r.path) })) || []; } catch (_) {}
    const n = fetchQueue.add(here.map((r, i) => upgradeItem({ ...r, ...(info[i] ? pick(info[i]) : {}) }, { again })));
    return `${again ? UPGRADE_TEXTS.againQueued(n) : UPGRADE_TEXTS.queued(n)}${courier.ready() ? '' : ' ' + RESTORE_TEXTS.connect}`;
}
const pick = k => ({ tag: k.tag, kbps: k.kbps, rate: k.rate, dsd: k.dsd, title: k.title, artist: k.artist, album: k.album, trackNo: k.trackNo, durationS: k.durationS });

/// Upgrade all: every track of the playlists `ids` that is on disk.
export function upgradePlaylists(ids) {
    const want = new Set(ids);
    const rows = [];
    for (const p of playlists()) if (want.has(p.id)) rows.push(...playlistTracks(p.id));
    return upgradeTracks(rows);
}
