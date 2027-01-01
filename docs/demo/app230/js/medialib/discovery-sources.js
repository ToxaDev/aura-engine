// ══════════════════════════════════════════════════════════════════════
// Where a track that is not in the library could come from: the place
// Discovery keeps for it. None is connected yet. The listener's own music
// server comes here later: it registers a source, and each row of a track
// missing from the library asks the sources for it and shows what they
// offer in its last column.
//
// A source: {
//   id, name,                         // 'home', 'My server'
//   ready()      -> bool              // connected and usable now
//   find(track)  -> Promise<offer|null>   // track: { name, artist, album }
//   get(offer, { onProgress }) -> Promise<{ path }>
// }
// offer: { source, label, tag?, size? } — label is the button's words
// ("FLAC 24/96"), tag the format as the library writes it.
//
// Rules for any source: it writes only into the folder the listener chose
// for downloads, never moves, renames or deletes anything in the music
// folders, and asks before writing.
// ══════════════════════════════════════════════════════════════════════

const sources = new Map();
const subs = new Set();

export function registerSource(src) {
    if (!src?.id || typeof src.find !== 'function') throw new Error('A source needs an id and find().');
    sources.set(src.id, src);
    for (const fn of [...subs]) { try { fn(); } catch (_) {} }
    return () => { sources.delete(src.id); for (const fn of [...subs]) { try { fn(); } catch (_) {} } };
}

/// The sources usable now.
export function readySources() {
    return [...sources.values()].filter(s => { try { return s.ready?.() !== false; } catch (_) { return false; } });
}

/// Every source known, ready or not (Discovery settings list them).
export const allSources = () => [...sources.values()];

/// Fires `fn()` when a source comes or goes.
export function onSources(fn) {
    subs.add(fn);
    return () => subs.delete(fn);
}

/// The first offer for `track` among the ready sources, or null.
export async function offerFor(track) {
    for (const s of readySources()) {
        try {
            const o = await s.find(track);
            if (o) return { ...o, source: s };
        } catch (_) {}
    }
    return null;
}
