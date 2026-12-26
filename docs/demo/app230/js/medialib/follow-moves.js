// ══════════════════════════════════════════════════════════════════════
// Playlists follow the library's tracks. The library knows a track by its
// sound and keeps it when its file is renamed, moved or put in another
// format (an Upgrade, the Organizer, by hand); each such move it numbers.
// A page asks for the moves after the last it saw and repoints its rows,
// one move after another (a file moved twice ends where it is now), so a
// page closed for a while (a phone asleep) catches up when it comes back.
// ══════════════════════════════════════════════════════════════════════

export const MOVES_SEQ_KEY = 'auraLibMovesSeq';

/// Applies the library's moves after the last one seen; how many rows
/// changed. `lib`: the library command, `repoint(map)`: repointPaths.
export async function followMoves(lib, repoint, store = globalThis.localStorage) {
    const since = Number(store?.getItem(MOVES_SEQ_KEY)) || 0;
    let r = await lib('lib_moves', { since });
    // The library's moves began anew (its file was new): all of them.
    if (r && r.seq < since) r = await lib('lib_moves', { since: 0 });
    if (!r) return 0;
    let n = 0;
    for (const m of r.moves || []) {
        if (m.from && m.to && m.from !== m.to) n += repoint(new Map([[m.from, m.to]])) || 0;
    }
    store?.setItem(MOVES_SEQ_KEY, String(r.seq || 0));
    return n;
}
