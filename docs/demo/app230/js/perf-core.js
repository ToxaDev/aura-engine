// This app's load — the arithmetic the badge and the load window share, kept
// free of the page so node tests can hold it to account. A sample is one
// second from the backend (perf.rs): { t: ms since 1970 at its end, cpu, gpu
// (0–100), ram (working set, MB), play, conv }.

import { t } from './i18n.js';

export const PERF_TIPS = {
    cpu: t('perf.cpu'),
    gpu: t('perf.gpu'),
    ram: t('perf.ram'),
    net: t('perf.net'),
};

/** The light of Soulseek's port, by courier_link's `port` word: "open"
 *  (others reach us), "maybe" (the router forwards it, nobody came in yet, or
 *  still asking), "shut" (they cannot), "off" (Soulseek not running). */
export function portLight(port) {
    if (port === 'open') return 'open';
    if (port === 'mapped' || port === 'checking') return 'maybe';
    if (port === 'idle' || port === 'off' || !port) return 'off';
    return 'shut';
}

/** The NET badge's port tip (Anton 11.12): what the light says, how it is
 *  known, the address, and what to do when shut; then the two counts. */
export function linkTip(l) {
    if (!l || !l.running) return t('net.port.idle');
    const port = l.port || 'checking';
    const lines = [t(`net.port.${port}`)];
    const at = l.externalIp && l.listenPort ? `${l.externalIp}:${l.listenPort}` : (l.listenPort ? String(l.listenPort) : '');
    if (l.via === 'manual') lines.push(t('net.via.manual', { port: l.listenPort ?? '' }));
    else if (l.via) lines.push(t('net.via.router', { via: l.via }));
    if (at && l.externalIp) lines.push(t('net.at', { at }));
    if (port === 'closed' || port === 'nat' || port === 'taken' || port === 'error' || port === 'off') {
        lines.push(t('net.fix', { port: l.listenPort ?? 50300 }));
    }
    if (l.incoming == null) lines.push(t('net.noCount'));
    else lines.push(t('net.counts', { out: l.outgoing ?? 0, in: l.incoming }));
    return lines.join('\n');
}

/** A download speed (bytes a second) for the badge: "1.4M", "320K", "idle" when nothing comes. */
export function netText(bps) {
    if (typeof bps !== 'number' || !Number.isFinite(bps) || bps <= 0) return 'idle';
    if (bps >= 1e6) return `${(bps / 1e6).toFixed(bps >= 1e7 ? 0 : 1)}M`;
    return `${Math.max(1, Math.round(bps / 1e3))}K`;
}

/** A speed for the window's readout: MB/s. */
export function netText1(bps) {
    const v = Number.isFinite(bps) ? Math.max(0, bps) : 0;
    return `${(v / 1e6).toFixed(v >= 1e7 ? 0 : v >= 1e5 ? 1 : 2)} MB/s`;
}

/** The top of the Download graph's scale: 1, 2, 5, 10 … MB/s at or above the highest. */
export function netScaleTop(maxBps) {
    const m = Number.isFinite(maxBps) ? Math.max(0, maxBps) : 0;
    for (let top = 1e6; ; top *= 10) for (const k of [1, 2, 5]) if (k * top >= m) return k * top;
}

/** Memory for the badge and the readout: MB under 1 GB, GB to a tenth above; a dash before the first second. */
export function ramText(mb) {
    if (typeof mb !== 'number' || !Number.isFinite(mb) || mb <= 0) return '–';
    if (mb < 1000) return `${Math.round(mb)} MB`;
    return `${(mb / 1024).toFixed(1)} GB`;
}

/**
 * The top of the memory graph's scale, in MB: a round number of GB at or
 * above the highest value (½ GB at the least), never above the machine's RAM
 * when it is known (`totalMb` > 0), so a full scale reads "all of it".
 */
export function ramScaleTop(maxMb, totalMb = 0) {
    const m = Number.isFinite(maxMb) ? Math.max(0, maxMb) : 0;
    let top = 512;
    while (top < m) top *= 2;
    return totalMb > 0 && top > totalMb ? Math.max(totalMb, m) : top;
}

/** An MB value as GB for the memory graph's scale: whole, or to a tenth / hundredth when small. */
export function gbAxisText(mb) {
    const g = (Number.isFinite(mb) ? mb : 0) / 1024;
    if (g === 0) return '0';
    return String(+g.toFixed(g >= 10 ? 0 : g >= 1 ? 1 : 2));
}

/** A load for the badge: a whole number, no sign; a dash before the first second. */
export function loadText(v) {
    if (typeof v !== 'number' || !Number.isFinite(v)) return '–';
    return String(Math.round(Math.min(100, Math.max(0, v))));
}

/** A load for the window's readout, to a tenth. */
export function loadText1(v) {
    if (typeof v !== 'number' || !Number.isFinite(v)) return '–';
    return Math.min(100, Math.max(0, v)).toFixed(1);
}

/** The index of the sample nearest to time `t` (samples sorted by t), or -1. */
export function nearestIndex(samples, t) {
    const n = samples.length;
    if (!n) return -1;
    let lo = 0, hi = n - 1;
    while (lo < hi) {
        const mid = (lo + hi) >> 1;
        if (samples[mid].t < t) lo = mid + 1; else hi = mid;
    }
    if (lo > 0 && Math.abs(samples[lo - 1].t - t) <= Math.abs(samples[lo].t - t)) return lo - 1;
    return lo;
}

/**
 * The stretches where `key` (play / conv) held, as [{ t0, t1 }]: a sample
 * covers the second before its time, so neighbours join; a gap of more than
 * `gapMs` (a sleeping machine) ends a stretch.
 */
export function stretches(samples, key, gapMs = 2500) {
    const out = [];
    let cur = null;
    let prevT = null;
    for (const s of samples) {
        const joined = cur && prevT !== null && s.t - prevT <= gapMs;
        if (s[key]) {
            if (joined) {
                cur.t1 = s.t;
            } else {
                if (cur) out.push(cur);
                cur = { t0: s.t - 1000, t1: s.t };
            }
        } else if (cur) {
            out.push(cur);
            cur = null;
        }
        prevT = s.t;
    }
    if (cur) out.push(cur);
    return out;
}

/** The top of a graph's scale: a round number at or above the highest value, 5 at the least. */
export function scaleTop(maxValue) {
    const m = Number.isFinite(maxValue) ? maxValue : 0;
    for (const top of [5, 10, 20, 25, 50, 100]) {
        if (m <= top) return top;
    }
    return 100;
}

/** HH:MM:SS of a time, in the local zone. */
export function clockText(ms) {
    const d = new Date(ms);
    const p = n => String(n).padStart(2, '0');
    return `${p(d.getHours())}:${p(d.getMinutes())}:${p(d.getSeconds())}`;
}

/** Keep at most `cap` samples, the newest; returns the same array. */
export function pushCapped(samples, s, cap = 3600) {
    samples.push(s);
    if (samples.length > cap) samples.splice(0, samples.length - cap);
    return samples;
}

// Soulseek's peer connections over time (Anton 11.12): the badge writes a
// sample on each look (courier_link, every few seconds while Soulseek runs) to
// localStorage, so the load window (same origin) opens with the last half hour
// drawn. A sample: { t, in, out, port } — in = peers that connected here,
// out = peers this computer connected to, port = courier_link's port word.

/** The localStorage key of the connection history. */
export const LINK_HISTORY_KEY = 'auraPerfLinkHistory';
/** How long the connection history goes back. */
export const LINK_KEEP_MS = 30 * 60 * 1000;
/** At most this many samples are kept (half an hour at one every 5 s, and some). */
export const LINK_KEEP_MAX = 400;

/** One sample from a courier_link answer at `now`, or null when Soulseek is not running. */
export function linkSample(l, now = Date.now()) {
    if (!l || !l.running) return null;
    const n = v => (Number.isFinite(Number(v)) && v != null ? Math.max(0, Math.round(Number(v))) : 0);
    return { t: now, in: n(l.incoming), out: n(l.outgoing), port: typeof l.port === 'string' ? l.port : '' };
}

/** The samples of the last `keepMs` before `now`, oldest first, at most `max` (the newest). */
export function trimLinks(list, now = Date.now(), keepMs = LINK_KEEP_MS, max = LINK_KEEP_MAX) {
    const out = (Array.isArray(list) ? list : [])
        .filter(s => s && Number.isFinite(s.t) && s.t >= now - keepMs && s.t <= now + 60_000)
        .sort((a, b) => a.t - b.t);
    return out.length > max ? out.slice(out.length - max) : out;
}

/** The stored history (a JSON string of [t, in, out, port] rows) as samples; [] for anything unreadable. */
export function parseLinks(raw) {
    let rows;
    try { rows = JSON.parse(raw || '[]'); } catch (_) { return []; }
    if (!Array.isArray(rows)) return [];
    const out = [];
    for (const r of rows) {
        if (!Array.isArray(r) || !Number.isFinite(r[0])) continue;
        out.push({ t: r[0], in: Number(r[1]) || 0, out: Number(r[2]) || 0, port: typeof r[3] === 'string' ? r[3] : '' });
    }
    return out;
}

/** Samples as the stored string: compact rows, so half an hour stays small. */
export function stringifyLinks(list) {
    return JSON.stringify((list || []).map(s => [s.t, s.in, s.out, s.port || '']));
}

/** The stored history `raw` with `sample` added and the old dropped, as the string to store. */
export function appendLink(raw, sample, now = Date.now()) {
    const list = parseLinks(raw);
    if (sample && (!list.length || sample.t > list[list.length - 1].t)) list.push(sample);
    return stringifyLinks(trimLinks(list, now));
}

/** The load window's tip over the Connections graph: the time, the two counts,
 *  the download speed when known, and what the counts mean. */
export function linkHoverTip(s, speedBps) {
    if (!s) return '';
    const lines = [clockText(s.t), t('perfwin.linksTipCounts', { in: s.in, out: s.out })];
    if (Number.isFinite(speedBps)) lines.push(t('perfwin.linksTipSpeed', { speed: netText1(speedBps) }));
    lines.push('', t('perfwin.linksTipIn'), t('perfwin.linksTipOut'), t('perfwin.linksTipRouter'));
    return lines.join('\n');
}

/** The top of the Connections graph's scale: 5, 10, 20, 50, 100 … at or above the highest count. */
export function countScaleTop(max) {
    const m = Number.isFinite(max) ? Math.max(0, max) : 0;
    if (m <= 5) return 5;
    for (let top = 10; ; top *= 10) for (const k of [1, 2, 5]) if (k * top >= m) return k * top;
}
