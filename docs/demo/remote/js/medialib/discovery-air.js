// ══════════════════════════════════════════════════════════════════════
// Discovery's row on the air: one green row, never two (Anton 24.12).
// From a Play press on, its row is the green one, while its track still
// downloads; the row of what played before turns back at once. Then the
// row whose track plays: its stream as it downloads, or its file.
// ══════════════════════════════════════════════════════════════════════

import { followStream, mayTakeOver } from './stream-play.js';
import { trackKey } from './fetch-queue.js';

/// Two paths of one file (case and slashes aside).
export function sameFile(a, b) {
    return !!a && !!b && String(a).replace(/\//g, '\\').toLowerCase() === String(b).replace(/\//g, '\\').toLowerCase();
}

/// A job pressed to play that waits for its sound (it downloads).
export function pendingPlay(j, s) {
    return !!j && !!j.play && !j.streamed && j.state !== 'done' && j.state !== 'failed' && j.state !== 'cancelled' && mayTakeOver(j, s);
}

/// The index of the row on the air, or -1.
/// `items`: the rows' tracks; `local`: index → library track ({ path });
/// `getting`: index → { state, play } (a download asked here);
/// `pressRow`: index of the last Play pressed here on a track to download;
/// `jobOf(track)`: its download job; `status`: the player's;
/// `pressed`: the path of a Play press on its way to its sound (press.js);
/// `playing`: the path the player plays (shownPlayingPath).
export function airRow({ items = [], local = new Map(), getting = new Map(), pressRow = null, jobOf = () => null, status = null, pressed = null, playing = null } = {}) {
    if (!items.length) return -1;
    // A press in the library (or a row's own Play here) on its way to its sound.
    if (pressed) {
        for (const [i, h] of local) if (h && sameFile(h.path, pressed)) return i;
        return -1;
    }
    // A Play pressed here on a track still downloading.
    if (pressRow != null && items[pressRow]) {
        const j = jobOf(items[pressRow]);
        const g = getting.get(pressRow);
        if (j ? pendingPlay(j, status) : g?.state === 'fetching' && g.play) return pressRow;
    }
    for (let i = 0; i < items.length; i++) if (pendingPlay(jobOf(items[i]), status)) return i;
    // What plays: a stream as it downloads, else a file of the library.
    let byPath = -1;
    for (let i = 0; i < items.length; i++) {
        const j = jobOf(items[i]);
        if (j && followStream(j, status)) return i;
        if (byPath < 0 && playing && sameFile(local.get(i)?.path, playing)) byPath = i;
    }
    return byPath;
}

/// The queue's jobs as the rows' stream buttons know them. A job may leave
/// the queue while its stream still plays (the finished ones cleared in the
/// Downloads panel): its button kept the ⏸ it had, lit for good beside the
/// song that played next (Anton 1.1). Such a job is kept here until its
/// stream is off the air; then its row is drawn again with the library's
/// own Play.
export function streamJobs(queue) {
    const shown = new Map();   // id → the job as it was last in the queue
    const inQueue = id => queue?.list().find(x => String(x.id) === String(id)) || null;
    return {
        /// The job `id`: the queue's, else the one kept.
        byId(id) {
            const j = inQueue(id);
            if (j && shown.has(String(id))) shown.set(String(id), j);
            return j || shown.get(String(id)) || null;
        },
        /// The job of `track`: the queue's, else one kept for it.
        of(track) {
            const j = queue?.find(track);
            if (j) return j;
            const key = trackKey(track);
            for (const [id, k] of shown) if (k.streamed && trackKey(k.track) === key && !inQueue(id)) return k;
            return null;
        },
        /// A button for job `j` is on a row.
        show(j) { if (j) shown.set(String(j.id), j); },
        /// Job `id` has left the queue and is not heard (status `s`): its
        /// button is to go.
        over(id, s) {
            if (inQueue(id)) return false;
            const k = shown.get(String(id));
            const air = k ? followStream(k, s) : null;
            if (air && air.state !== 'ended') return false;
            shown.delete(String(id));
            return true;
        },
    };
}
