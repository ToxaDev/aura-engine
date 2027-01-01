// ══════════════════════════════════════════════════════════════════════
// Where the listening stopped: the playlist, the track and the second the
// player was at, kept while it plays. The next start finds that row in
// view and, when its file is whole on disk, the track ready on pause at
// that second (`player_cue_at`): ▶ goes on from there. Nothing plays by
// itself. A file not on disk (gone, a stream, still downloading) only
// has its row shown.
// ══════════════════════════════════════════════════════════════════════

export const RESUME_KEY = 'auraResumePoint';
/// Written at most this often while it plays (a pause or a new track at once).
const SAVE_EVERY_MS = 3000;
/// This near its end, the track is kept from its start.
const END_TAIL_S = 5;
/// How long the start waits for the list to be in the player.
const WAIT_MS = 30000;
const LOOK_EVERY_MS = 250;

const isStream = p => /^[a-z][a-z0-9+.-]*:\/\//i.test(String(p || '')) && !/^file:\/\//i.test(String(p || ''));

/// The point to keep for a status, or null when there is none to keep
/// (stopped, a stream, the input, a row not in a playlist).
/// `entry`: the list's row of the track on the air; `listId`: its playlist.
export function pointOf(s, entry, listId) {
    if (!s || (s.state !== 'playing' && s.state !== 'paused')) return null;
    if (s.radio || s.input?.listening || s.trackId == null) return null;
    if (!entry?.path || isStream(entry.path) || listId == null) return null;
    const dur = Number(s.durationS) || 0;
    let at = Math.max(0, Number(s.positionS) || 0);
    if (dur > 0 && at > dur - END_TAIL_S) at = 0;
    return { list: listId, path: entry.path, at: Math.round(at * 10) / 10 };
}

/// Keeps the point of each status it is shown, now and then.
export function createKeeper(store, now = () => Date.now()) {
    let last = null, lastState = null, lastAt = 0;
    return function keep(point, state) {
        if (!point) return;
        const t = now();
        const moved = !last || last.path !== point.path || last.list !== point.list
            || state !== lastState || Math.abs(point.at - last.at) > 30;
        if (!moved && (t - lastAt < SAVE_EVERY_MS || last.at === point.at)) return;
        last = point;
        lastState = state;
        lastAt = t;
        store.set(RESUME_KEY, JSON.stringify(point));
    };
}

/// The kept point, or null.
export function readPoint(store) {
    try {
        const p = JSON.parse(store.get(RESUME_KEY) || 'null');
        if (!p || typeof p.path !== 'string' || !p.path || p.list == null) return null;
        return { list: p.list, path: p.path, at: Math.max(0, Number(p.at) || 0) };
    } catch (_) {
        return null;
    }
}

const samePath = (a, b) => String(a || '').replace(/\\/g, '/').toLowerCase() === String(b || '').replace(/\\/g, '/').toLowerCase();

/// At the start: the kept point's row shown, and its track made ready on
/// pause where it stopped when its file is on disk. What it needs:
///   point, clock(), ready() → the playlists are read,
///   activeId(), hasList(id), switchTo(id), list() → the shown rows,
///   status() → the player's last status, exists(path) → Promise<bool>,
///   cue(trackId, at) → Promise<bool>, show(entryId), wait(ms).
/// Resolves to what it did: 'cued' | 'shown' | 'none'.
export async function resumeAtStart(d) {
    const p = d.point;
    if (!p) return 'none';
    // The playlists are read first (library.js restore()).
    for (const end = d.clock() + WAIT_MS; !d.ready(); await d.wait(LOOK_EVERY_MS)) {
        if (d.clock() >= end) return 'none';
    }
    if (d.activeId() !== p.list) {
        if (!d.hasList(p.list)) return 'none';
        d.switchTo(p.list);
    }
    let entry = null;
    for (const end = d.clock() + WAIT_MS; d.clock() < end; await d.wait(LOOK_EVERY_MS)) {
        // Something was played meanwhile: the listener chose.
        const s = d.status();
        if (s && s.state && s.state !== 'stopped') return 'none';
        if (d.activeId() !== p.list) return 'none';
        // The rows come a moment after the playlists; the tracks after them.
        entry = d.list().find(e => samePath(e.path, p.path)) || null;
        if (entry && (entry.trackId != null || entry.unreadable)) break;
    }
    if (!entry) return 'none';
    d.show(entry.id);
    if (entry.trackId == null || isStream(entry.path)) return 'shown';
    const whole = await d.exists(entry.path).catch(() => false);
    if (!whole) return 'shown';
    const s = d.status();
    if (s && s.state && s.state !== 'stopped') return 'none';
    const ok = await d.cue(entry.trackId, p.at).catch(() => false);
    return ok ? 'cued' : 'shown';
}
