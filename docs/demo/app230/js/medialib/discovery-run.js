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
// A download of the run's cancelled (the queue's Cancel) ends it too, and a run
// that ends by a press takes its downloads ahead with it (Anton 30.12: Stop,
// then Cancel after Cancel, and it went on fetching down the list). So does a
// track chosen by hand in the queue, the Library or My Top, even one the run
// put there itself (Anton 1.1.2027: each song picked in the queue made it
// download two more and the queue grew). Next and Previous keep it going.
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
/// `paths` as the queue from `at`; picks() → how many tracks were chosen by
/// hand outside the list so far; rescan(); every(fn, ms) / stop(h).
export function createDiscoveryRun(deps) {
    let run = null;

    /// `drop`: the run's own downloads still on their way are cancelled.
    function end(drop = false) {
        if (!run) return;
        const r = run;
        deps.stop?.(r.timer);
        run = null;
        if (!drop || !deps.fetchQueue) return;
        for (const [j, track] of r.queued) {
            if (r.paths.has(j)) continue;
            try {
                const job = deps.fetchQueue.find?.(track);
                if (job && job.state !== 'done' && job.state !== 'cancelled') Promise.resolve(deps.fetchQueue.cancel(job.id)).catch(() => {});
            } catch (_) {}
        }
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
            queued: new Map(),     // index → the track the run gave the queue
            waitSeq: null,         // the player's presses when the waiting began
            picks: deps.picks?.(), // a later one chosen by hand ends the run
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

    /// The run is over: another took its place, or a track was chosen by hand.
    function over(r) {
        if (run === r && deps.picks?.() !== r.picks) end(true);
        return run !== r;
    }

    async function tick(r) {
        if (over(r)) return;
        let s = null;
        try { s = deps.status(); } catch (_) {}
        const state = s?.state || 'stopped';
        const p = state === 'stopped' ? null : deps.playingPath(s);
        if (p) {
            const k = indexOf(r, p);
            if (k >= 0) { r.cur = k; r.armed = true; r.waiting = null; }
            // Something else put on: the run is over.
            else if (r.armed && !isStream(p)) { end(true); return; }
            r.last = { k: r.cur, pos: Number(s?.positionS) || 0, dur: Number(s?.durationS) || 0, stream: isStream(p), seq: deps.transport?.() };
        } else if (r.last && r.waiting == null) {
            const { pos, dur, stream, seq } = r.last;
            r.last = null;
            // Stop pressed mid-track: the run is over. Its end: the next
            // one plays once it is here (nothing left to wait for: over).
            // A stream's length is not known as it downloads: it ended by
            // itself when nothing was pressed on the player meanwhile.
            const atEnd = stream && seq != null ? deps.transport?.() === seq : dur > 0 && pos >= dur - END_SLACK_S;
            if (!atEnd) { end(true); return; }
            const n = nextAfter(r, r.cur);
            if (n < 0) { end(); return; }
            if (r.paths.has(n)) { play(r, n); return; }
            r.waiting = r.cur;
            r.waitSeq = deps.transport?.() ?? null;
        } else if (!p && r.waiting != null && r.waitSeq != null && deps.transport?.() !== r.waitSeq) {
            // Waiting for the next one, and Stop (or any press) came: over.
            end(true); return;
        }
        if (deps.repeat() === 'one') return;
        // Fetched ahead while the run's own track is on (or plays as it
        // downloads), or the next one is waited for: not while the press
        // still waits on it, and not once the player stopped.
        if ((p && (r.armed || isStream(p))) || r.waiting != null) ahead(r);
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
        if (over(r)) return;
        if (hit?.path) { r.asking.delete(j); arrived(r, j, hit.path); return; }
        r.none.add(j);
        await fetch(r, j);
    }

    async function fetch(r, j) {
        const t = r.items[j];
        try {
            const o = await deps.offerFor(t);
            if (over(r)) return;
            if (!o) throw new Error('no source');
            const viaQueue = o.source?.id === 'courier' && deps.fetchQueue;
            const track = deps.prep ? deps.prep(t) : t;
            if (viaQueue) r.queued.set(j, track);
            const got = viaQueue
                ? await deps.fetchQueue.fetch({ track, origin: { kind: 'discovery' }, play: false }, { track: t })
                : await o.source.get(o, { track: t });
            if (!got?.path) throw new Error('no file');
            if (!viaQueue) deps.rescan?.();
            if (over(r)) return;
            r.asking.delete(j);
            r.none.delete(j);
            arrived(r, j, got.path);
        } catch (e) {
            if (over(r)) return;
            // Cancelled in the queue: the run is over, the next one is not fetched.
            if (e?.cancelled) { end(true); return; }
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
