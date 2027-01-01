// ══════════════════════════════════════════════════════════════════════
// Download and play, while it downloads: a track asked to play (the
// queue's `play`) starts playing before it is whole once its download is
// sure to stay ahead of the listening. Soulseek sends a file from its
// start to its end; the engine plays the growing file as it plays a
// station (`player_radio` with the address `courier_partial` gives,
// aura-core radio/growing.rs), and the session ends where the file does.
// A download too slow for that plays the moment it is here (the queue's
// onPlay), as before. FLAC, MP3, Ogg and WAV only: their bytes play in
// order; any other file waits to be whole.
// ══════════════════════════════════════════════════════════════════════

import { rememberGrowing } from '../radio.js';
import { takeTurn, isTurn, transportNow } from './play-turn.js';
import { SERVER_RUN } from './fetch-queue.js';

/// What the player shows of a Discovery track while it plays as it downloads.
export function trackMeta(t) {
    const name = v => String((v && typeof v === 'object' ? (v.name ?? v.title) : v) ?? '').trim();
    return {
        artist: name(t?.artist),
        title: String(t?.name ?? t?.title ?? '').trim(),
        album: name(t?.album),
        cover: String(t?.coverXl || t?.image || t?.cover || ''),
    };
}

/// Files whose bytes play as they come.
export const STREAMS = /\.(flac|mp3|ogg|oga|opus|wav)$/i;
/// The least of the file in before it may play: bytes, and seconds of it.
const MIN_BYTES = 512 * 1024;
const MIN_SECONDS = 4;
/// The download must end within this share of the track's length.
const AHEAD = 0.85;
/// This share in, it plays whatever the speed.
const HALF = 0.5;
/// Looked at again at most this often while it is not ready.
const EVERY_MS = 1000;

/// Bytes per second of a copy by what its quality says ("FLAC 24/96",
/// "MP3 320", "WAV 16/44.1"): lossless at 60 % of its PCM, a lossy one at
/// its bitrate; CD FLAC when it says nothing.
export function bytesPerSecond(quality) {
    const q = String(quality || '');
    const kbps = /(\d{2,4})\s*k?b?p?s?\s*$/i.exec(q);
    if (/mp3|ogg|opus|aac|vorbis/i.test(q) && kbps) return Number(kbps[1]) * 1000 / 8;
    const m = /(\d{1,2})\s*\/\s*(\d{2,3}(?:\.\d)?)/.exec(q);
    const bits = m ? Number(m[1]) : 16;
    const khz = m ? Number(m[2]) : 44.1;
    const pcm = bits * khz * 1000 * 2 / 8;
    return /wav|aiff|pcm/i.test(q) ? pcm : pcm * 0.6;
}

/// Whether a download (`size`, `pct` 0…1, `speed` B/s, `quality`) may
/// start playing now: enough of it is in, and at its speed the rest comes
/// before the listening gets there.
export function readyToStream({ size, pct, speed, quality }) {
    if (!(size > 0)) return false;
    if (!(speed > 0) && !((pct || 0) >= HALF)) return false;
    const bps = bytesPerSecond(quality);
    const seconds = size / bps;
    const have = (pct || 0) * size;
    if (have < Math.max(MIN_BYTES, MIN_SECONDS * bps)) return false;
    if (have >= size) return false;  // whole: the queue plays it
    // Half of it in: it plays, however the speed of the moment reads (a
    // pressed ▶ waited on to 80 % with a slow or unsteady sender, Anton 11.12).
    if (have >= size * HALF) return true;
    return (size - have) / speed <= seconds * AHEAD;
}

/// A growing file that is whole now, as the library's file it became: its
/// stream plays out as it is (a switch to the file meant silence while the
/// file was analysed, Anton 12.12); a seek in it goes to the file.
/// Kept for the window's life: an interface update loads the page again
/// while the stream plays on.
const ARRIVED_STORE = 'auraArrivedStreams';
const arrived = new Map((() => { try { return JSON.parse(sessionStorage.getItem(ARRIVED_STORE)) || []; } catch (_) { return []; } })());
const pathKey = p => String(p || '').replace(/\//g, '\\').toLowerCase();
export function noteArrived(streamPath, path) {
    if (streamPath && path) { arrived.set(pathKey(streamPath), path); lost.delete(pathKey(streamPath)); }
    while (arrived.size > 32) arrived.delete(arrived.keys().next().value);
    try { sessionStorage.setItem(ARRIVED_STORE, JSON.stringify([...arrived])); } catch (_) {}
}
export function arrivedAs(streamPath) {
    return arrived.get(pathKey(streamPath)) || null;
}
/// Growing files that are gone with no file come instead (every copy
/// refused or failed): a seek in their stream waits for nothing.
const lost = new Set();
export function noteLost(streamPath) {
    if (streamPath && !arrivedAs(streamPath)) lost.add(pathKey(streamPath));
    while (lost.size > 32) lost.delete(lost.values().next().value);
}
/// A growing file's address, its path the library's file once it arrived
/// (the download's own file is gone from where it grew). That file is whole
/// whatever its size: another copy of the song may be smaller than the one
/// that played, and read as still growing it was read again for ever.
export function arrivedUrl(url) {
    const g = parseGrowing(url);
    const whole = g && arrivedAs(g.path);
    return whole ? `${SCHEME}1:${whole}` : url;
}

/// What the player has on now, as a key: '' when nothing plays or is paused.
export function airKey(s) {
    return airOf(s) + `#${transportNow()}`;
}
function airOf(s) {
    if (!s || !s.state || s.state === 'stopped') return '';
    const url = s.radio && !s.radio.stopped ? s.radio.info?.url : null;
    return url ? `r:${url}` : s.trackId != null ? `t:${s.trackId}` : '';
}

/// Whether a track asked to play once it is here may still take the player
/// (Anton 12.12): not when the listener has put something else on since the
/// press (`j.playFrom`, what was on then) — it then only downloads.
export function mayTakeOver(j, s) {
    const [air, seq] = String(j?.playFrom ?? '').split('#');
    // Pause, Stop or another Play pressed on the player since: it only downloads.
    if (seq != null && seq !== '' && Number(seq) !== transportNow()) return false;
    const now = airOf(s);
    return !now || now === air;
}

/// Watches the queue `q` and plays each track asked for while it downloads.
export function watchStreams(q, { invoke, now = () => Date.now() } = {}) {
    if (!q || !invoke) return () => {};
    async function start(j) {
        j.streamAt = now();
        try {
            const p = await invoke('courier_partial', { id: j.transfer });
            if (p?.locked) { j.streamNo = true; return; }   // slskd keeps it to itself until it is whole: it plays then
            if (!p?.url || !p.path) return;            // nothing on the disk yet: looked at again
            if (!STREAMS.test(p.path)) { j.streamNo = true; return; }
            if (!j.play || j.state !== 'running' || j.streamed) return;
            if (!mayTakeOver(j, await invoke('player_status').catch(() => null))) { q.setPlay(j.id, false); return; }
            rememberGrowing(p.path, trackMeta(j.track));
            await invoke('player_radio', { url: p.url });
            j.streamed = true;
            j.streamPath = p.path;
            j.heardS = 0;
        } catch (_) {
            // Not this time; looked at again.
        }
    }
    return q.onChange(() => {
        for (const j of q.list()) {
            if (!j.play || j.streamed || j.streamNo || j.state !== 'running' || !j.transfer || j.transfer === SERVER_RUN) continue;
            if (j.streamAt && now() - j.streamAt < EVERY_MS) continue;
            if (!readyToStream(j)) continue;
            start(j);
        }
    });
}

// ── the row's ▶ (Discovery): this track's own player button ───────────
// Dim ▶: download only; pressed, it plays (at once when enough is in).
// Lit, pulsing ▶: plays as soon as enough is in; pressed, download only.
// ⏸ while its stream plays, ▶ while it is paused: the bottom player's
// pause and resume. ▶ after a Stop: plays on from where it stopped, while
// it downloads as a stream that skips what was heard
// (`aura-growing:<size>:<skip_ms>:<path>`, aura-core radio/growing.rs),
// once whole as the file, sought there.

const SCHEME = 'aura-growing:';

/// The size, the milliseconds skipped and the path of a growing file's
/// address, or null. The skip is an all-digit field after the size; a
/// path never is one (a Windows path holds a ':' of its own).
export function parseGrowing(url) {
    const u = String(url || '');
    if (!u.startsWith(SCHEME)) return null;
    const rest = u.slice(SCHEME.length);
    const a = rest.indexOf(':');
    if (a <= 0 || !/^\d+$/.test(rest.slice(0, a))) return null;
    const size = Number(rest.slice(0, a));
    let path = rest.slice(a + 1);
    let skipMs = 0;
    const m = /^(\d+):/.exec(path);
    if (m) { skipMs = Number(m[1]); path = path.slice(m[0].length); }
    return size > 0 && path ? { size, skipMs, path } : null;
}

/// The address of `url`'s growing file played on from `skipMs`.
export function growingUrl(url, skipMs = 0) {
    const g = parseGrowing(url);
    if (!g) return url;
    const ms = Math.max(0, Math.round(Number(skipMs) || 0));
    return `${SCHEME}${g.size}:${ms ? `${ms}:` : ''}${g.path}`;
}

const samePath = (a, b) => !!a && !!b && String(a).replace(/\//g, '\\').toLowerCase() === String(b).replace(/\//g, '\\').toLowerCase();

const nap = ms => new Promise(r => setTimeout(r, ms));
/// How long a seek waits for a file on its way into the library.
const ARRIVE_WAIT_MS = 60000;

/// The growing file of the address `url` played from `at` s (a seek in its
/// stream, the row's ▶ after a Stop). Three places it can be in:
/// * still landing: its stream starts again from there, `room` s at most
///   (what is in);
/// * whole in the library: `playFile(path, at)`;
/// * between the two (Anton 21.12): slskd has moved it out of its unfinished
///   folder and it is being taken into the library, some seconds. A stream
///   opened then found no file and held the player for 20 s. What plays goes
///   on, and the file plays from `at` once it is here.
/// True when it was started; false when a later press, a Stop or another
/// track came first, or the file never came.
export async function playGrowingFrom(url, at, { invoke, playFile, room = Infinity, sleep = nap, now = () => Date.now() } = {}) {
    const g = parseGrowing(url);
    if (!g || !invoke) return false;
    const t = takeTurn();
    const there = arrivedAs(g.path);
    if (there) { await playFile(there, at); return true; }
    const here = await invoke('player_paths_exist', { paths: [g.path] }).then(r => r?.[0] !== false, () => true);
    if (!isTurn(t)) return false;
    if (here) {
        await invoke('player_radio', { url: growingUrl(url, Math.max(0, Math.min(at, room)) * 1000) });
        return true;
    }
    const status = () => invoke('player_status').catch(() => null);
    const air = airKey(await status());
    for (const end = now() + ARRIVE_WAIT_MS; isTurn(t) && now() < end;) {
        const whole = arrivedAs(g.path);
        if (whole) { await playFile(whole, at); return true; }
        if (lost.has(pathKey(g.path))) return false;
        await sleep(250);
        const s = await status();
        if (s && airKey(s) !== air) return false;
    }
    return false;
}

/// Where a stream of the growing file `path` was to start, in seconds, when
/// it never opened the file (moved away as it was asked for); null when it
/// plays, is over, or is not on.
export function neverOpened(s, path) {
    const i = s?.radio?.info;
    const g = parseGrowing(i?.url);
    if (!g || !samePath(g.path, path) || s.radio.stopped || i.connects !== 0 || i.errorKind === 'stopped') return null;
    return g.skipMs / 1000;
}

/// What the player does with the growing file `path`, from its status `s`:
/// { state: 'playing' | 'paused' | 'preparing', posS } while its stream is
/// on the air, { state: 'ended' } when it played to its end, else null.
/// `posS`: the second of the track heard (what a skip left out counted).
export function streamOnAir(s, path) {
    const r = s?.radio;
    const g = parseGrowing(r?.info?.url);
    if (!g || !samePath(g.path, path)) return null;
    if (r.info.errorKind === 'stopped' || s.radioError === 'stopped') return { state: 'ended' };
    if (r.stopped || !s.state || s.state === 'stopped') return null;
    const rate = Number(r.info.rate) || 0;
    const posS = g.skipMs / 1000 + (rate > 0 && Number.isFinite(r.heardFrame) && r.heardFrame > 0 ? r.heardFrame / rate : 0);
    const state = s.state === 'paused' ? 'paused' : s.state === 'playing' ? 'playing' : 'preparing';
    return { state, posS };
}

/// The growing file the player's stream plays now, for the seek bar's
/// amplitude (seek-wave.js): { url, path, posS }, or null (no such stream,
/// or it is over).
export function growingOnAir(s) {
    const url = s?.radio?.info?.url;
    const g = parseGrowing(url);
    if (!g) return null;
    const air = streamOnAir(s, g.path);
    return air && air.state !== 'ended' ? { url, path: g.path, posS: air.posS } : null;
}

/// A download cancelled (the Downloads panel): its stream stops if it is
/// what the player plays now (this job's growing file); anything else plays
/// on. True when it was stopped.
export async function stopStreamOf(j, { invoke } = {}) {
    if (!j?.streamed || !j.streamPath || !invoke) return false;
    try {
        const air = streamOnAir(await invoke('player_status'), j.streamPath);
        if (!air || air.state === 'ended') return false;
        await invoke('player_stop');
        return true;
    } catch (_) {
        return false;
    }
}

/// The job's stream as the status shows it; what was heard is kept on the
/// job (`heardS`, where ▶ plays on from), 0 once it played to its end.
export function followStream(j, s) {
    if (!j?.streamed || !j.streamPath) return null;
    const air = streamOnAir(s, j.streamPath);
    if (air?.state === 'ended') { j.heardS = 0; return null; }
    if (air && air.posS > 0) j.heardS = air.posS;
    return air;
}

/// The row's button for job `j` and its stream on the air (`followStream`):
/// 'play' (dim ▶), 'wait' (lit ▶, plays as soon as enough is in), 'pause'
/// (⏸, it plays), 'resume' (▶, paused), 'again' (▶, stopped: plays on
/// from `heardS`).
export function rowButton(j, air) {
    if (!j) return 'play';
    if (air?.state === 'playing' || air?.state === 'preparing') return 'pause';
    if (air?.state === 'paused') return 'resume';
    if (j.fileWait) return 'wait';           // pressed; its file is on its way into the library
    if (j.streamed && j.streamPath) return 'again';
    if (j.play && j.state !== 'done') return 'wait';
    return 'play';
}

/// The row's ▶ pressed on job `j` while it downloads: its stream on the
/// air from `skipS` (0: its start). False when it cannot yet (nothing on
/// the disk, or a file slskd keeps to itself, or one that plays only whole);
/// null when a later press took its turn.
export async function playStream(j, { invoke, skipS = 0 } = {}) {
    if (!j?.transfer || !invoke) return false;
    const t = takeTurn();
    try {
        const p = await invoke('courier_partial', { id: j.transfer });
        // Another Play pressed while the file was looked up: that one plays.
        if (!isTurn(t)) return null;
        if (p?.locked) { j.streamNo = true; return false; }
        if (!p?.url || !p.path || !STREAMS.test(p.path)) return false;
        // The listener's press on the row's ▶ (Discovery).
        rememberGrowing(p.path, trackMeta(j.track));
        await invoke('player_radio', { url: growingUrl(p.url, skipS * 1000) });
        j.streamed = true;
        j.streamPath = p.path;
        j.streamAt = Date.now();
        j.heardS = skipS;
        return true;
    } catch (_) {
        return false;
    }
}
