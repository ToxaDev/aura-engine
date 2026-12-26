// Discovery's list played down (Anton 24.12): Play on a row of a list plays
// that row, then the rows under it. The tracks the library has are in the
// player's queue at once; while one plays, the next ones the library has not
// are downloaded ahead and put into the queue right after the tracks above
// them, so the player goes on to them by itself, gapless. With repeat one
// nothing is fetched ahead; with repeat all the queue loops by itself.
//
// A track no source has, or whose download fails, is skipped: the one after
// it is fetched in its place. A next track still downloading when the one
// before it ends: the player stops there, and the track plays the moment it
// is in. The run ends when something else plays, on Stop, or at the list's end.
//
// Everything it touches comes in `deps`, so the tests drive it by hand.

export const AHEAD = 2;           // tracks ready or on their way after the one that plays
export const TICK_MS = 1500;
export const END_SLACK_S = 4;     // a stop this close to the end is the track's end

const samePath = (a, b) => !!a && !!b && String(a).toLowerCase() === String(b).toLowerCase();

/// `deps`: status() → the player's status; playingPath(s) → the path of what
/// plays; repeat() → 'off' | 'all' | 'one'; find(t) → the library's hit
/// ({ path }) or null; offerFor(t) → a source's offer or null; fetchQueue
/// (Soulseek's downloads) or null; prep(t) → the track as the queue takes
/// it; placeAfter(path, after) → puts path into the playing queue after the
/// first of `after` it holds (true when it did); playAt(paths, at) plays
/// `paths` as the queue from `at`; rescan(); every(fn, ms) / stop(h).
export function createDiscoveryRun(deps) {
    let run = null;

    function end() {
        if (!run) return;
        deps.stop?.(run.timer);
        run = null;
    }

    /// Plays `items` (the page's list, read live: more pages grow it) down
    /// from `at`; `known` holds the paths the page knows already (index → path).
    function start(items, at, known = new Map()) {
        end();
        const r = {
            items, cur: at, armed: false, last: null, waiting: null,
            paths: new Map(),      // index → path (in the library)
            none: new Set(),       // not in the library (to fetch)
            failed: new Set(),     // nowhere to be had: skipped
            asking: new Set(),     // asked the library or a source, or downloading
        };
        for (const [k, p] of known) if (p) r.paths.set(k, p);
        run = r;
        r.timer = deps.every?.(() => tick(r), TICK_MS);
        return r;
    }

    /// The page downloaded or found the row `k` itself.
    function learn(items, k, path) {
        if (!run || run.items !== items || !path) return;
        run.paths.set(k, path);
        run.none.delete(k);
        run.failed.delete(k);
    }

    const indexOf = (r, p) => { for (const [k, q] of r.paths) if (samePath(q, p)) return k; return -1; };
    const isStream = p => /^aura-growing:/i.test(String(p || ''))
        || !!deps.fetchQueue?.list?.().some(j => samePath(j.streamPath, p));

    async function tick(r) {
        if (run !== r) return;
        let s = null;
        try { s = deps.status(); } catch (_) {}
        const state = s?.state || 'stopped';
        const p = state === 'stopped' ? null : deps.playingPath(s);
        if (p) {
            const k = indexOf(r, p);
            if (k >= 0) { r.cur = k; r.armed = true; r.waiting = null; }
            // Something else put on: the run is over.
            else if (r.armed && !isStream(p)) { end(); return; }
            r.last = { k: r.cur, pos: Number(s?.positionS) || 0, dur: Number(s?.durationS) || 0, stream: isStream(p), seq: deps.transport?.() };
        } else if (r.last && r.waiting == null) {
            const { pos, dur, stream, seq } = r.last;
            r.last = null;
            // Stop pressed mid-track: the run is over. Its end: the next
            // one plays once it is here (nothing left to wait for: over).
            // A stream's length is not known as it downloads: it ended by
            // itself when nothing was pressed on the player meanwhile.
            const atEnd = stream && seq != null ? deps.transport?.() === seq : dur > 0 && pos >= dur - END_SLACK_S;
            if (!atEnd) { end(); return; }
            const n = nextAfter(r, r.cur);
            if (n < 0) { end(); return; }
            if (r.paths.has(n)) { play(r, n); return; }
            r.waiting = r.cur;
        }
        if (deps.repeat() === 'one') return;
        // Fetched ahead once the run's own track is on (or plays as it
        // downloads): not while the press still waits on it.
        if (r.armed || (p && isStream(p))) ahead(r);
    }

    /// The first row after `k` that may still play (not skipped), or -1.
    function nextAfter(r, k) {
        for (let j = k + 1; j < r.items.length; j++) if (!r.failed.has(j)) return j;
        return -1;
    }

    /// The next AHEAD rows after the one that plays: each one asked of the
    /// library, then fetched when it is not there.
    function ahead(r) {
        let n = 0;
        for (let j = r.cur + 1; j < r.items.length && n < AHEAD; j++) {
            if (r.failed.has(j)) continue;
            n++;
            if (r.paths.has(j) || r.asking.has(j)) continue;
            r.asking.add(j);
            (r.none.has(j) ? fetch(r, j) : look(r, j)).catch(() => {});
        }
    }

    async function look(r, j) {
        let hit = null;
        try { hit = await deps.find(r.items[j]); } catch (_) {}
        if (run !== r) return;
        if (hit?.path) { r.asking.delete(j); arrived(r, j, hit.path); return; }
        r.none.add(j);
        await fetch(r, j);
    }

    async function fetch(r, j) {
        const t = r.items[j];
        try {
            const o = await deps.offerFor(t);
            if (!o) throw new Error('no source');
            const viaQueue = o.source?.id === 'courier' && deps.fetchQueue;
            const got = viaQueue
                ? await deps.fetchQueue.fetch({ track: deps.prep ? deps.prep(t) : t, origin: { kind: 'discovery' }, play: false }, { track: t })
                : await o.source.get(o, { track: t });
            if (!got?.path) throw new Error('no file');
            if (!viaQueue) deps.rescan?.();
            if (run !== r) return;
            r.asking.delete(j);
            r.none.delete(j);
            arrived(r, j, got.path);
        } catch (_) {
            if (run !== r) return;
            r.asking.delete(j);
            r.failed.add(j);
            // Waiting on this one: the next one is waited on in its place.
            if (r.waiting != null && nextAfter(r, r.waiting) < 0) end();
            else ahead(r);
        }
    }

    /// Row `j`'s file is here: into the queue after the rows above it, or
    /// played at once when the player stopped waiting for it.
    function arrived(r, j, path) {
        r.paths.set(j, path);
        if (r.waiting != null && nextAfter(r, r.waiting) === j) { play(r, j); return; }
        const above = [];
        for (let k = j - 1; k >= 0; k--) if (r.paths.has(k)) above.push(r.paths.get(k));
        try { deps.placeAfter(path, above); } catch (_) {}
    }

    /// The run's tracks as the queue, played from row `j`.
    function play(r, j) {
        r.waiting = null;
        const paths = [];
        let at = 0;
        for (let k = 0; k < r.items.length; k++) {
            if (!r.paths.has(k)) continue;
            if (k === j) at = paths.length;
            paths.push(r.paths.get(k));
        }
        r.cur = j;
        Promise.resolve(deps.playAt(paths, at)).catch(() => {});
    }

    return { start, learn, end, tick: () => run && tick(run), current: () => run };
}
