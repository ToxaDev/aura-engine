// ══════════════════════════════════════════════════════════════════════
// Restore: the rows of a playlist whose file is gone come back from
// Soulseek through the download queue (fetch-queue.js), into a music
// folder of the library; each playlist row then plays the new file.
// ══════════════════════════════════════════════════════════════════════

import { createFetchQueue, trackOfPath, SEARCH_GAP } from './fetch-queue.js';
import { courier } from './discovery-courier.js';
import { playlists, playlistTracks } from './play.js';
import { repointPaths } from '../library.js';
import { rescan } from './api.js';
import { t as tr } from '../i18n.js';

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
    onArrived: (job, r) => {
        if (job.origin?.path && r?.path) repointPaths(new Map([[job.origin.path, r.path]]));
        // The library reads its folders once the arrivals pause.
        clearTimeout(rescanTimer);
        rescanTimer = setTimeout(() => rescan().catch(() => {}), 4000);
    },
}) : null;
if (fetchQueue) courier.onInfo(i => { if (i.signedIn) fetchQueue.kick(); });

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
