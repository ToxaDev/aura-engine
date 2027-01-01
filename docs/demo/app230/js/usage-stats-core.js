// Anonymous usage counts: the decisions, without the page (usage-stats.js
// draws and wires them; tests/usage-stats.test.mjs checks them).
//
// What goes, and nothing else: a random number made for this installation
// on its first start (not taken from the computer, and made anew when the
// counts are turned off and on again), the version and its interface
// update, the system (win, mac, linux), and for each day the minutes the
// window was open and the minutes music played; and for each day how the
// app was used, as minutes and counts under short names (feature keys, made
// in usage-stats.js: the chain's settings while music plays, the window's
// look, the section on screen, the windows open, the conversions started).
// No titles, paths, devices or names: a key is a setting, never a value
// taken from a file. It goes at the start and
// every ten minutes; the window's close ends the program at once, so the
// minutes since the last send wait here and go at the next start.
//
// On unless the listener turns it off (Anton 21.12.2026). Off forgets the
// number and the minutes not yet sent.

export const OFF_KEY = 'auraUsageOff';
export const ID_KEY = 'auraUsageId';
export const PENDING_KEY = 'auraUsagePending';
export const NOTICED_KEY = 'auraUsageNoticed';
/// The feature minutes and counts not yet sent: { day: { key: n } }.
export const FEAT_KEY = 'auraUsageFeat';
/// The notice is shown once: a listener who saw the first one (before the
/// feature keys) is not shown it again (Anton 24.12.2026); the privacy page
/// says what is counted now.
export const NOTICE_EDITION = '2';
/// A feature key: lower case, digits and : . _ -, at most 40 long.
export const KEY_RE = /^[a-z0-9][a-z0-9:._-]{0,39}$/;
export const MAX_KEYS_PER_DAY = 120;
export const MAX_COUNT = 100000;
/// Only for a test receiver; the program has no setting for it.
export const URL_KEY = 'auraUsageUrl';

export const PING_URL = 'https://toxadev-aura-engine-audio-upscaler.hf.space/api/ping';
export const SEND_EVERY_MIN = 10;
/// Days not sent for longer than this are dropped (the receiver refuses them).
export const KEEP_DAYS = 30;

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/;

/// The local day of `date` as yyyy-mm-dd: a day is the listener's own.
export function dayOf(date) {
    const p = n => String(n).padStart(2, '0');
    return `${date.getFullYear()}-${p(date.getMonth() + 1)}-${p(date.getDate())}`;
}

/// 'win', 'mac', 'linux' or 'other', from the browser's own words.
export function osOf(ua) {
    const s = String(ua || '');
    if (/Windows/i.test(s)) return 'win';
    if (/Mac OS X|Macintosh/i.test(s)) return 'mac';
    if (/Linux|X11/i.test(s)) return 'linux';
    return 'other';
}

function randomId(crypto) {
    if (crypto?.randomUUID) return crypto.randomUUID();
    const b = new Uint8Array(16);
    crypto.getRandomValues(b);
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    const h = [...b].map(x => x.toString(16).padStart(2, '0')).join('');
    return `${h.slice(0, 8)}-${h.slice(8, 12)}-${h.slice(12, 16)}-${h.slice(16, 20)}-${h.slice(20)}`;
}

/// storage: localStorage's getItem/setItem/removeItem. post(url, text):
/// resolves true when the receiver took it. now(): a Date. crypto: for the
/// number. about(): { version, patch, os }, or a promise of it.
export function createUsageMeter({ storage, post, now = () => new Date(), crypto = globalThis.crypto, about }) {
    const get = k => { try { return storage.getItem(k); } catch (_) { return null; } };
    const set = (k, v) => { try { storage.setItem(k, v); } catch (_) {} };
    const drop = k => { try { storage.removeItem(k); } catch (_) {} };

    const enabled = () => get(OFF_KEY) !== '1';

    function id() {
        let v = get(ID_KEY);
        if (!v || !UUID.test(v)) {
            v = randomId(crypto);
            set(ID_KEY, v);
        }
        return v;
    }

    /// { day: [open, play] }, only well-formed days within KEEP_DAYS.
    function pending() {
        let raw;
        try { raw = JSON.parse(get(PENDING_KEY) || '{}'); } catch (_) { raw = {}; }
        const oldest = new Date(now());
        oldest.setDate(oldest.getDate() - KEEP_DAYS);
        const limit = dayOf(oldest);
        const out = {};
        for (const [d, v] of Object.entries(raw && typeof raw === 'object' ? raw : {})) {
            if (!/^\d{4}-\d{2}-\d{2}$/.test(d) || d < limit || !Array.isArray(v)) continue;
            const open = Math.min(1440, Math.max(0, Math.floor(Number(v[0]) || 0)));
            const play = Math.min(open, Math.max(0, Math.floor(Number(v[1]) || 0)));
            out[d] = [open, play];
        }
        return out;
    }

    const keep = p => set(PENDING_KEY, JSON.stringify(p));

    function oldestDay() {
        const oldest = new Date(now());
        oldest.setDate(oldest.getDate() - KEEP_DAYS);
        return dayOf(oldest);
    }

    /// { day: { key: n } }, only well-formed days, keys and counts.
    function features() {
        let raw;
        try { raw = JSON.parse(get(FEAT_KEY) || '{}'); } catch (_) { raw = {}; }
        const limit = oldestDay();
        const out = {};
        for (const [d, m] of Object.entries(raw && typeof raw === 'object' ? raw : {})) {
            if (!/^\d{4}-\d{2}-\d{2}$/.test(d) || d < limit || !m || typeof m !== 'object') continue;
            const day = {};
            for (const [k, v] of Object.entries(m)) {
                const n = Math.min(MAX_COUNT, Math.max(0, Math.floor(Number(v) || 0)));
                if (KEY_RE.test(k) && n > 0 && Object.keys(day).length < MAX_KEYS_PER_DAY) day[k] = n;
            }
            if (Object.keys(day).length) out[d] = day;
        }
        return out;
    }

    const keepFeat = f => set(FEAT_KEY, JSON.stringify(f));

    /// Adds `n` to each of `keys` for today.
    function add(keys, n = 1) {
        if (!enabled() || !keys?.length) return;
        const f = features();
        const d = dayOf(now());
        const day = f[d] || {};
        for (const k of keys) {
            if (!KEY_RE.test(k)) continue;
            if (!(k in day) && Object.keys(day).length >= MAX_KEYS_PER_DAY) continue;
            day[k] = Math.min(MAX_COUNT, (day[k] || 0) + n);
        }
        if (Object.keys(day).length) { f[d] = day; keepFeat(f); }
    }

    /// One minute of the window open, music playing or not; `keys`: what
    /// was in use during it (each gets the minute).
    function minute(playing, keys = []) {
        if (!enabled()) return;
        add(keys, 1);
        const p = pending();
        const d = dayOf(now());
        const [open, play] = p[d] || [0, 0];
        p[d] = [Math.min(1440, open + 1), Math.min(1440, open + 1, play + (playing ? 1 : 0))];
        keep(p);
    }

    let sending = false;

    /// Sends what waits; today is always named, minutes or not, so a start
    /// counts. Resolves true when it went.
    async function send() {
        if (!enabled() || sending) return false;
        sending = true;
        try {
            const info = await about();
            const p = pending();
            const f = features();
            const today = dayOf(now());
            if (!p[today]) p[today] = [0, 0];
            const body = {
                id: id(),
                v: String(info?.version || ''),
                ui: Number(info?.patch) || 0,
                os: info?.os || 'other',
                days: p,
            };
            if (Object.keys(f).length) body.f = f;
            let ok = false;
            try { ok = await post(get(URL_KEY) || PING_URL, JSON.stringify(body)); } catch (_) { ok = false; }
            if (!ok || !enabled()) return false;
            // What was counted meanwhile stays: only the sent minutes go.
            const after = pending();
            for (const [d, [o, pl]] of Object.entries(p)) {
                if (!after[d]) continue;
                const left = [Math.max(0, after[d][0] - o), Math.max(0, after[d][1] - pl)];
                if (left[0] || left[1]) after[d] = left; else delete after[d];
            }
            keep(after);
            const fAfter = features();
            for (const [d, m] of Object.entries(f)) {
                if (!fAfter[d]) continue;
                for (const [k, n] of Object.entries(m)) {
                    const left = (fAfter[d][k] || 0) - n;
                    if (left > 0) fAfter[d][k] = left; else delete fAfter[d][k];
                }
                if (!Object.keys(fAfter[d]).length) delete fAfter[d];
            }
            keepFeat(fAfter);
            return true;
        } finally {
            sending = false;
        }
    }

    function setEnabled(on) {
        if (on) {
            drop(OFF_KEY);
        } else {
            set(OFF_KEY, '1');
            drop(ID_KEY);
            drop(PENDING_KEY);
            drop(FEAT_KEY);
        }
    }

    const noticed = () => !!get(NOTICED_KEY);
    const setNoticed = () => set(NOTICED_KEY, NOTICE_EDITION);

    return { enabled, setEnabled, minute, add, send, pending, features, noticed, setNoticed, id };
}

// ── the feature keys: settings as short names (no values from files) ──

/// A name made safe for a key: lower case, the allowed characters only.
export const keyPart = v => String(v ?? '').toLowerCase().replace(/[^a-z0-9_-]+/g, '-').replace(/^-+|-+$/g, '').slice(0, 24) || 'other';

const TAPS = new Map([[5000, '5k'], [1000000, '1m'], [5000000, '5m'], [10000000, '10m'], [30000000, '30m']]);
const IDEAL_SLOT = 2_000_000_000;

/// The filter's size as named in the rack: 5k … 30m, auto, autoshift.
export function tapsName(taps, autoShift) {
    const n = Number(taps);
    if (n === IDEAL_SLOT) return autoShift ? 'autoshift' : 'auto';
    return TAPS.get(n) || 'other';
}

/// What the chain is set to while music plays, from the player's own
/// settings (player.js collectPlayerSettings): one key per setting.
/// `radio`: a station plays, not a track.
export function playKeys(s, radio = false) {
    if (!s || typeof s !== 'object') return [];
    const out = [`p:mode:${s.mode === 'direct' ? 'direct' : 'aura'}`];
    if (radio) out.push('p:radio');
    const o = s.output || {};
    out.push(o.kind === 'dsd' ? `p:out:dsd${Number(o.multiple) || 0}` : 'p:out:pcm');
    if (o.kind === 'dsd' && o.modulator) out.push(`p:mod:${keyPart(o.modulator)}`);
    if (s.mode === 'direct') return out;
    if (s.fsMultiplier) out.push(`p:fs:${Number(s.fsMultiplier) || 0}`);
    out.push(`p:taps:${tapsName(s.taps, s.autoShift)}`);
    out.push(`p:phase:${['hybrid', 'alpha', 'linear'].includes(s.phase) ? s.phase : 'other'}`);
    const flags = {
        eq: s.eq?.on, xtc: s.xtc, cue: s.cue, amb: s.ambience != null, declip: s.declip, isp: s.isp, gpu: s.useGpu,
        aa: s.adaptiveApodizer, sub: Number(s.subsonicHz) > 0, ahr: s.adaptiveHeadroom, dc: s.iirDcBlocking,
        dsd48k: o.kind === 'dsd' && s.dsd48k,
    };
    for (const [k, on] of Object.entries(flags)) if (on) out.push(`p:${k}`);
    return out;
}

/// A conversion batch started: { files, fs, out ({ multiple, kind } or null
/// for FLAC), phase, gpu, custom }. Counts, not minutes.
export function convKeys(c) {
    if (!c) return [];
    const out = ['c:runs'];
    out.push(c.out ? `c:out:dsd${Number(c.out.multiple) || 0}` : 'c:out:flac');
    if (c.out?.kind) out.push(`c:mod:${keyPart(c.out.kind)}`);
    if (c.fs) out.push(`c:fs:${Number(c.fs) || 0}`);
    out.push(`c:taps:${c.custom ? 'custom' : tapsName(c.taps, c.autoShift)}`);
    out.push(`c:phase:${['hybrid', 'alpha', 'linear'].includes(c.phase) ? c.phase : 'other'}`);
    if (c.gpu) out.push('c:gpu');
    return out;
}

/// The app's other windows, by label, as keys.
export function windowKey(label) {
    const l = String(label || '');
    if (l.startsWith('analyzer')) return 'win:analyzer';
    return { eq: 'win:eq', cue: 'win:cue', perf: 'win:perf', 'vis-studio': 'win:studio', 'xtc-geometry': 'win:xtc' }[l] || null;
}
