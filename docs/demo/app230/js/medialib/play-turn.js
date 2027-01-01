// Whose turn it is to start playing (Anton 11.12): each press on a Play in the
// library or Discovery takes a new turn; a start still on its way (its row not
// yet ready, its stream not yet opened) gives up once a later press has taken
// one, so the track heard is always the one pressed last, never an earlier
// one that happened to get ready after it.

let turn = 0;

/// A new turn for a press on Play; returns its number.
export function takeTurn() {
    return ++turn;
}

/// The listener's own presses on the player's transport (Play, Pause, Stop,
/// Previous, Next): a track asked to play once it is downloaded gives up when
/// one came after the press (Anton 24.12: a track pressed 15 minutes before,
/// with other songs played and Stop pressed since, started on its own).
let transport = 0;
export function noteTransport() { transport++; }
export const transportNow = () => transport;

/// A track chosen by hand outside Discovery's lists (a row of the queue, the
/// Library, My Top): a Discovery list played down ends there and fetches
/// nothing more (Anton 1.1.2027: he picked songs in the queue, and the list
/// went on downloading and putting songs into it).
let picks = 0;
export function notePick() { picks++; }
export const picksNow = () => picks;

/// Next or Previous pressed: the lists go to the song that comes of it, even
/// scrolled away from the one before (follow.js).
const SKIP_MS = 10000;
let skipAt = -Infinity;
export function noteSkip(now = Date.now()) { skipAt = now; }
export const skippedNow = (now = Date.now()) => now - skipAt < SKIP_MS;

/// The latest press's turn.
export const turnNow = () => turn;

/// Whether the press of turn `t` is still the latest.
export function isTurn(t) {
    return t === turn;
}
