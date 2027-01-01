// The output device's ceiling, as the player shows it to the page.
//
// The engine holds the FS to the highest rate the device takes
// (family.rs `device_fs`: an AirPulse A100, 192 kHz at most, plays FS8 and
// FS16 as FS4) and says only the stream's rate (`outRate`). A PCM stream
// at a lower FS than the rack asks, once the rack has stood a while, is
// that ceiling: it is kept per device, so the FS marks above it read as
// "plays as FS4" before they are picked, and a stream higher than the
// kept one lifts it again (another driver, the device's own setting).

const KEY = 'auraDeviceCeiling';
/// How long the rack's FS and the device stand before a lower stream is
/// taken for the ceiling (the stream of the FS before a change plays on
/// while the new one is made).
export const SETTLE_MS = 4000;

const fam = hz => (hz % 11025 === 0 ? 44100 : 48000);

/// The FS a PCM status plays at, or 0 (stopped, DSD, no stream).
export function playedFs(s) {
    if (!s || !['playing', 'paused'].includes(s.state)) return 0;
    if (s.dsd && Number(s.dsd.rateHz) > 0 && !s.dsd.asIs) return 0;
    const out = Number(s.outRate) || 0;
    return out > 0 ? Math.max(1, Math.round(out / fam(out))) : 0;
}

function load(store) {
    try { return JSON.parse(store?.getItem(KEY) || '{}') || {}; } catch { return {}; }
}
function save(store, all) {
    try { store?.setItem(KEY, JSON.stringify(all)); } catch { /* private mode */ }
}

const devKey = id => String(id || '');

/// A tracker of ceilings over `store` (localStorage in the page).
export function makeCeilings(store = globalThis.localStorage) {
    let all = load(store);
    let since = { rack: 0, dev: null, at: 0 };
    let hook = null;

    const get = id => {
        const c = all[devKey(id)];
        return c && c.fs > 0 && c.rate > 0 ? { fs: c.fs, rate: c.rate } : null;
    };
    const set = (id, c) => {
        const k = devKey(id);
        if (c) all[k] = c; else delete all[k];
        save(store, all);
        hook?.();
    };

    return {
        /// The device's ceiling { fs, rate } or null (none known).
        get,
        /// Whether `fs` is above the device's ceiling.
        above: (id, fs) => { const c = get(id); return !!c && fs > c.fs; },
        onChange(fn) { hook = fn; },
        /// Learn from a status. `rackFs`: the FS the rack asks; `bitPerfect`:
        /// no chain, no FS. True when the kept ceiling changed.
        learn(s, { rackFs, deviceId, bitPerfect = false, now = Date.now() }) {
            const dev = devKey(deviceId);
            if (since.rack !== rackFs || since.dev !== dev) {
                const devChanged = since.dev !== null && since.dev !== dev;
                since = { rack: rackFs, dev, at: now };
                if (devChanged) hook?.();
            }
            if (bitPerfect || s?.pending || s?.rebuilding) return false;
            const fs = playedFs(s);
            if (!fs) return false;
            const out = Number(s.outRate);
            const kept = get(dev);
            // Higher than kept: the device takes more than we thought.
            if (kept && fs > kept.fs) {
                set(dev, fs < rackFs ? { fs, rate: out } : null);
                return true;
            }
            if (fs < rackFs && now - since.at >= SETTLE_MS && (!kept || kept.fs !== fs || kept.rate !== out)) {
                set(dev, { fs, rate: out });
                return true;
            }
            return false;
        },
        forget(id) { set(id, null); },
    };
}

export const ceilings = makeCeilings();

const kHz = hz => { const k = hz / 1000; return Number.isInteger(k) ? k.toFixed(0) : k.toFixed(1); };
/// "192 kHz", "176.4 kHz".
export const ceilingRate = c => `${kHz(c.rate)} kHz`;
