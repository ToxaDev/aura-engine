// ══════════════════════════════════════════════════════════════════════
// Discovery's row on the air: one green row, never two (Anton 24.12).
// From a Play press on, its row is the green one, while its track still
// downloads; the row of what played before turns back at once. Then the
// row whose track plays: its stream as it downloads, or its file.
// ══════════════════════════════════════════════════════════════════════

import { followStream, mayTakeOver } from './stream-play.js';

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
