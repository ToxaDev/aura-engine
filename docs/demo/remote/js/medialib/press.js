// ══════════════════════════════════════════════════════════════════════
// The track a Play press asked for, before it is heard (Anton 10.12): the
// lists mark it as the one that plays from the press on — its row turns
// green, the row of what played before turns back at once — and only the
// ring round its Pause says it is still being made ready. A start that
// fails, is given up (PRESS_LIMIT_MS) or is overtaken by another track
// gives the mark back to what really plays.
// ══════════════════════════════════════════════════════════════════════

/// A press's track that is not heard yet: { path, at, seen }.
let pressed = null;
export const PRESS_LIMIT_MS = 30000;
/// The event the lists repaint on when the press's mark comes or goes.
export const PRESS_EVENT = 'aura:press-play';
/// The player moved on (another track, a start, a pause, a stop): every list
/// moves its green row in the same moment, so two rows are never green at
/// once, not even for the half second the lists' own clocks once took
/// (Anton 31.12). Sent by the player's status poll (player.js takeStatus).
export const AIR_EVENT = 'aura:air';
let airWas = null;
/// The status `s` came: the lists are told when what plays changed.
export function airStatus(s) {
    const key = s ? `${s.trackId ?? ''}|${s.state ?? ''}|${s.radio?.info?.url ?? ''}|${s.radio?.stopped ? 1 : 0}|${s.jump?.pending ? 1 : 0}` : '';
    if (key === airWas) return false;
    airWas = key;
    try { globalThis.dispatchEvent?.(new Event(AIR_EVENT)); } catch (_) { /* no window */ }
    return true;
}

/// A press whose track never sounded (Anton 11.12: an Opus file the player
/// could not read only went dark after 15 s): detail { path }; the library
/// says so instead of going quiet.
export const PRESS_FAILED_EVENT = 'aura:press-failed';

function tell() {
    try { globalThis.dispatchEvent?.(new Event(PRESS_EVENT)); } catch (_) { /* no window */ }
}

function failed(path) {
    try { globalThis.dispatchEvent?.(new CustomEvent(PRESS_FAILED_EVENT, { detail: { path } })); } catch (_) { /* no window */ }
}

/// Play pressed on `path`: the lists show it as the one that plays.
export function pressPlay(path, now = Date.now()) {
    if (!path) return;
    pressed = { path, at: now, seen: null };
    tell();
}

/// The start of `path` failed or was cancelled: the mark goes back to what
/// really plays.
export function pressFailed(path) {
    if (!pressed || (path != null && pressed.path !== path)) return;
    const p = pressed.path;
    pressed = null;
    tell();
    failed(p);
}

/// The press's track, while it is on its way (null when there is none, or
/// it is heard, failed or given up). `playing`: the path the player plays
/// now (playingPath), `s`: its status.
export function pressedPath(playing, s, now = Date.now()) {
    if (!pressed) return null;
    const p = pressed;
    const mine = playing === p.path;
    let done = false, bad = false;
    if (now - p.at > PRESS_LIMIT_MS) done = bad = true;
    // Heard: the player plays it, not still jumping to it.
    else if (mine && s?.state === 'playing' && !s?.jump?.pending) done = true;
    // Something else started after the press (the queue went on, another
    // window chose): the press is over.
    else if (!mine && playing && p.seen === 'mine') done = true;
    else if (mine) p.seen = 'mine';
    // The player holds it and has stopped: the start failed.
    else if (p.seen === 'mine' && !playing && s?.state === 'stopped') done = bad = true;
    if (done) {
        pressed = null;
        tell();
        if (bad) failed(p.path);
        return null;
    }
    return p.path;
}

/// What the lists show as the track that plays: the press's from the press
/// on, else the player's.
export function shownPath(playing, s, now = Date.now()) {
    return pressedPath(playing, s, now) ?? playing;
}

/// Whether a press waits for its sound (the lists repaint quicker then).
export function hasPress() { return pressed != null; }
/// The path of the press on its way to its sound, or null.
export function pressNow() { return pressed?.path ?? null; }

/// For the tests.
export function _resetPress() { pressed = null; }
