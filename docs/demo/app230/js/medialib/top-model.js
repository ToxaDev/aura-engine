// ══════════════════════════════════════════════════════════════════════
// My Top's plain logic: the arrows of the chart, albums and artists summed
// from the tracks' plays, the texts of when and how long. top.js draws them.
// A play is 30 s of a track's sound (the backend counts, plays.rs).
// ══════════════════════════════════════════════════════════════════════

import { t as tr } from '../i18n.js';

export const PERIODS = { week: tr('top.week'), month: tr('top.month'), year: tr('top.year'), all: tr('top.allTime') };
export const BY = { tracks: tr('top.byTracks'), albums: tr('top.byAlbums'), artists: tr('top.byArtists') };

/// The chart's arrow for a place now and in the period before.
export function arrow(rank, was) {
    if (was == null) return { cls: 'new', text: tr('top.new') };
    if (was > rank) return { cls: 'up', text: `▲${was - rank}` };
    if (was < rank) return { cls: 'down', text: `▼${rank - was}` };
    return { cls: 'same', text: '=' };
}

/// Albums or artists from the tracks: plays summed, best first, places given.
export function aggregate(tracks, by) {
    const m = new Map();
    for (const t of tracks || []) {
        const key = by === 'albums' ? t.albumId || `${t.albumArtist}\u0000${t.album}` : (t.albumArtist || t.artist || '').toLowerCase();
        if (!key) continue;
        if (!m.has(key)) {
            m.set(key, by === 'albums'
                ? { key, title: t.album || '', sub: t.albumArtist || t.artist || '', cover: t.cover, albumId: t.albumId, plays: 0, last: 0, tracks: 0, hiRes: !!t.hiRes, tag: t.tag }
                : { key, title: t.albumArtist || t.artist || '', sub: '', cover: t.cover, plays: 0, last: 0, tracks: 0 });
        }
        const e = m.get(key);
        e.plays += t.plays || 0;
        e.last = Math.max(e.last, t.last || 0);
        e.tracks += 1;
    }
    const list = [...m.values()].sort((a, b) => b.plays - a.plays || b.last - a.last || a.title.localeCompare(b.title));
    list.forEach((e, i) => { e.rank = i + 1; });
    for (const e of list) if (by === 'artists') e.sub = `${e.tracks} track${e.tracks === 1 ? '' : 's'}`;
    return list;
}

/// "today", "yesterday", "3 days ago", "last week", "2 weeks ago", a date.
export function lastText(last, now = Date.now() / 1000) {
    if (!last) return '';
    const day = 86400;
    const d0 = new Date(now * 1000); d0.setHours(0, 0, 0, 0);
    const start = d0.getTime() / 1000;
    if (last >= start) return tr('top.today');
    if (last >= start - day) return tr('top.yesterday');
    const days = Math.ceil((start - last) / day);
    if (days < 7) return tr('top.daysAgo', { count: days });
    if (days < 14) return tr('top.lastWeek');
    if (days < 60) return tr('top.weeksAgo', { count: Math.floor(days / 7) });
    return new Date(last * 1000).toLocaleDateString();
}

/// "41 h", "3 h 20 min", "35 min", "—".
export function hoursText(s) {
    if (!s || s < 60) return '—';
    const h = Math.floor(s / 3600), m = Math.round((s % 3600) / 60);
    if (!h) return tr('top.min', { m });
    return h >= 10 || !m ? tr('top.h', { h }) : tr('top.hMin', { h, m });
}

export const playsText = n => tr('top.plays', { count: n });

/// The share of plays in hi-res or DSD, "63 %" (or '—').
export function hiResShare(tracks) {
    let all = 0, hi = 0;
    for (const t of tracks || []) {
        all += t.plays || 0;
        if (t.hiRes || /DSD/i.test(t.tag || '')) hi += t.plays || 0;
    }
    return all ? `${Math.round((hi / all) * 100)} %` : '—';
}

/// Recently added, by day: [{ label, tracks }] — Today, Yesterday, This week, This month, Earlier.
export function byDay(tracks, now = Date.now() / 1000) {
    const d0 = new Date(now * 1000); d0.setHours(0, 0, 0, 0);
    const start = d0.getTime() / 1000, day = 86400;
    const label = a => (a >= start ? tr('top.dayToday') : a >= start - day ? tr('top.dayYesterday') : a >= start - 6 * day ? tr('top.dayWeek') : a >= start - 29 * day ? tr('top.dayMonth') : tr('top.dayEarlier'));
    const out = [];
    for (const t of tracks || []) {
        const l = label(t.added || 0);
        if (!out.length || out[out.length - 1].label !== l) out.push({ label: l, tracks: [] });
        out[out.length - 1].tracks.push(t);
    }
    return out;
}
