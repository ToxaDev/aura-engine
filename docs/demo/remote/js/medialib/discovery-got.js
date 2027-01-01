// ══════════════════════════════════════════════════════════════════════
// What Discovery downloaded, by the track it was asked for. A file's own
// tags often name the track a little otherwise than the catalogue does
// ("Losing Grip (demo)" came tagged "Losing Grip", "Any Time, Any Place"
// by "Janet"), so the library's search by names does not find it, and the
// row offered Download again every day, one more copy each time (Anton
// 30.12). The file downloaded for a track is the track's, whatever its tags.
// ══════════════════════════════════════════════════════════════════════

import { matchKey } from './discovery-match.js';

export const GOT_STORE = 'auraDiscoverGot';
/// Tracks remembered; the oldest go first.
export const GOT_MAX = 4000;

const norm = p => String(p || '').replace(/\//g, '\\').toLowerCase();

/// `store`: `{ get(key), set(key, value) }`.
export function createGot(store, max = GOT_MAX) {
    let map = new Map();
    try { map = new Map(Object.entries(JSON.parse(store.get(GOT_STORE) || '{}')).filter(([, p]) => typeof p === 'string' && p)); } catch (_) {}
    const save = () => store.set(GOT_STORE, JSON.stringify(Object.fromEntries(map)));
    const usable = t => !!(t?.name && t?.artist);

    function remember(track, path) {
        if (!usable(track) || !path) return;
        const k = matchKey(track);
        if (map.get(k) === path) return;
        map.delete(k);
        map.set(k, path);
        while (map.size > max) map.delete(map.keys().next().value);
        save();
    }
    const pathOf = track => (usable(track) ? map.get(matchKey(track)) || null : null);
    /// Files renamed or moved (follow-moves.js): how many tracks follow.
    function repoint(moves) {
        const to = new Map([...moves].map(([a, b]) => [norm(a), b]));
        let n = 0;
        for (const [k, p] of map) {
            const q = to.get(norm(p));
            if (q) { map.set(k, q); n++; }
        }
        if (n) save();
        return n;
    }
    // Only a download seen coming in counts: one that was done before this
    // page looked may be of a run that took another recording's file for it.
    const coming = new Set();
    /// The queue's jobs as they are now.
    function watch(jobs) {
        for (const j of jobs || []) {
            if (j.state !== 'done') { coming.add(j.id); continue; }
            if (!coming.delete(j.id) || j.origin?.kind === 'upgrade') continue;
            remember(j.track, j.path);
        }
    }
    return { remember, pathOf, repoint, watch };
}
