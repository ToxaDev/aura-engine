// ══════════════════════════════════════════════════════════════════════
// The Organizer's plain logic (no page, no backend): the plan's entries in
// albums, what each state is called, the counts, the time left, what a
// file's tags were and become. organizer.js draws them.
// ══════════════════════════════════════════════════════════════════════

import { t as tr } from '../i18n.js';

/// The states the backend gives a plan entry, in the order they are shown.
export const STATES = ['ready', 'check', 'duplicate', 'unknown', 'inPlace'];

export const STATE_TEXT = {
    ready: tr('org.stReady'), check: tr('org.stCheck'), duplicate: tr('org.stDuplicate'), unknown: tr('org.stUnknown'), inPlace: tr('org.stInPlace'),
};

/// "98 %".
export const percent = c => `${Math.round((c || 0) * 100)} %`;

/// The confidence's colour class: g (sure), a (worth a look), u (unknown).
export function confClass(state) {
    if (state === 'ready' || state === 'inPlace') return 'g';
    if (state === 'check' || state === 'duplicate') return 'a';
    return 'u';
}

/// "about 24 min left", "about 40 s left", '' when not known.
export function etaText(s) {
    if (s == null || !isFinite(s)) return '';
    if (s < 60) return tr('org.etaS', { n: Math.max(1, Math.round(s / 5) * 5) });
    if (s < 3600) return tr('org.etaMin', { n: Math.round(s / 60) });
    const h = Math.floor(s / 3600), m = Math.round((s % 3600) / 60);
    return tr('org.etaHMin', { h, m });
}

/// The job's line: what it is doing, of how many.
export function jobLine(j) {
    if (!j) return '';
    switch (j.phase) {
        case 'listening':
        case 'looking': return tr('org.jobLooking', { looked: j.looked, files: j.files, found: j.found }) + movedText(j)
            + (j.waitingS ? tr('org.jobWaiting', { s: j.waitingS }) : '');
        case 'moving': return tr('org.jobMoving', { looked: j.looked, files: j.files }) + stayedText(j);
        case 'moved': return tr('org.jobMoved', { count: j.moved }) + stayedText(j);
        case 'done': return tr('org.jobDone', { found: j.found, files: j.files }) + movedText(j) + (j.note ? ` · ${j.note}` : '');
        case 'cancelled': return j.moved ? tr('org.jobCancelledMoved', { count: j.moved }) : tr('org.jobCancelled');
        case 'error': return tr('org.jobError', { error: j.error || tr('org.anError') });
        default: return '';
    }
}

/// " · 120 sorted" while moving (or once anything moved).
const movedText = j => (j.moved ? tr('org.movedText', { n: j.moved }) : '');
/// " · 2 stayed (Problems)": files a problem left where they were.
const stayedText = j => (j.problems ? tr('org.stayedText', { n: j.problems }) : '');

/// Both bars of the job, 0..1: heard (fingerprints) and looked up. The work
/// goes folder by folder, so both move together. Moving a finished plan has
/// nothing to hear: both bars show the files moved.
export function jobBars(j) {
    if (!j || !j.files) return { listen: 0, look: 0 };
    const look = Math.min(1, j.looked / j.files);
    if (j.phase === 'moving' || j.phase === 'moved') return { listen: look, look };
    return { listen: Math.min(1, j.printed / j.files), look };
}

/// Whether an entry can still be moved: it has a new place, is not moved yet,
/// and is found for sure (or, with `check`, the user looked and agreed).
const movable = (e, check) => !!e.to && !e.applied && (e.state === 'ready' || (check && e.state === 'check'));

/// What "Move matched albums" would move: the albums found for sure and their
/// files not moved yet (a problem's file waits for its own album button).
export function readyToMove(entries) {
    const albums = new Set();
    let files = 0;
    for (const e of entries || []) {
        if (!movable(e, false) || e.problem || !e.choice) continue;
        albums.add(e.choice.release);
        files++;
    }
    return { albums: albums.size, files };
}

/// Whether an album card offers "Move this album": a known release with files
/// found for sure or to check that are still where they were.
export const albumMovable = a => !!a?.choice && a.key !== '~unknown' && a.entries.some(e => movable(e, true));

/// "2 h 14 min", "5 min", "40 s".
export function durText(s) {
    s = Math.max(0, Math.round(s || 0));
    if (s < 60) return tr('org.durS', { n: s });
    if (s < 3600) return tr('org.durMin', { n: Math.round(s / 60) });
    const d = Math.floor(s / 86400), h = Math.floor((s % 86400) / 3600), m = Math.round((s % 3600) / 60);
    return d ? tr('org.durDH', { d, h }) : tr('org.durHMin', { h, m });
}

/// The report's numbers, in the order shown: { key, value, label, chip
/// (the list it opens), cls }. Covers count albums; the rest, files.
export function reportItems(r) {
    if (!r) return [];
    return [
        { key: 'files', value: r.files, label: tr('org.rFiles'), chip: 'all', cls: '' },
        { key: 'found', value: r.found, label: tr('org.rFound'), chip: 'all', cls: 'ok' },
        { key: 'notFound', value: r.notFound, label: tr('org.rNotFound'), chip: 'unknown', cls: r.notFound ? 'unk' : '' },
        { key: 'moved', value: r.moved, label: tr('org.rSorted'), chip: 'moved', cls: 'ok' },
        { key: 'albums', value: r.albums, label: tr('org.rAlbums'), chip: 'moved', cls: '' },
        { key: 'coversFound', value: r.coversFound, label: tr('org.rCoversFound'), chip: 'moved', cls: '' },
        { key: 'coversMissing', value: r.coversMissing, label: tr('org.rNoCover'), chip: 'moved', cls: r.coversMissing ? 'chk' : '' },
        { key: 'problems', value: r.problems, label: tr('org.rProblems'), chip: 'problems', cls: r.problems ? 'chk' : '' },
        { key: 'time', value: durText(r.workS), label: tr('org.rTime'), chip: null, cls: '' },
    ];
}

export const isRunning = j => !!j && (j.phase === 'listening' || j.phase === 'looking' || j.phase === 'moving');

/// The entries as albums: one per release (its files in track order), the
/// unknown ones together at the end. Each album: { key, state (its worst),
/// conf (its lowest), choice (its first file's), entries }.
export function albumsOf(entries) {
    const by = new Map();
    for (const e of entries || []) {
        const key = e.choice && e.state !== 'unknown' ? e.choice.release : '~unknown';
        if (!by.has(key)) by.set(key, []);
        by.get(key).push(e);
    }
    const rank = s => STATES.indexOf(s);
    const albums = [...by.entries()].map(([key, list]) => {
        list.sort((a, b) => ((a.choice?.disc || 0) - (b.choice?.disc || 0)) || ((a.choice?.track || 0) - (b.choice?.track || 0)) || a.from.localeCompare(b.from));
        const worst = list.reduce((w, e) => (rank(e.state) > rank(w) && e.state !== 'inPlace' && e.state !== 'duplicate' ? e.state : w), list[0].state);
        return {
            key,
            state: key === '~unknown' ? 'unknown' : worst,
            conf: Math.min(...list.map(e => e.choice?.confidence ?? 0)),
            choice: key === '~unknown' ? null : list[0].choice,
            entries: list,
        };
    });
    const order = a => (a.key === '~unknown' ? 2 : a.state === 'check' ? 0 : 1);
    albums.sort((a, b) => order(a) - order(b) || (a.choice?.albumArtist || '').localeCompare(b.choice?.albumArtist || '') || (a.choice?.album || '').localeCompare(b.choice?.album || ''));
    return albums;
}

/// Whether an entry is under a chip: moved (sorted into place), problems (left
/// by a problem), ready (found, not moved yet), or a state.
export function chipHas(chip, e) {
    if (chip === 'all') return true;
    if (chip === 'moved') return !!e.applied;
    if (chip === 'problems') return !!e.problem;
    return e.state === chip && !e.applied;
}

/// Albums shown under a chip: all, moved, problems, ready, check, unknown, duplicate.
export function filterAlbums(albums, chip, q = '') {
    const needle = q.trim().toLowerCase();
    return albums
        .map(a => ({ ...a, entries: a.entries.filter(e => chipHas(chip, e) && (!needle || [e.from, e.to, e.choice?.album, e.choice?.artist, e.choice?.title].some(x => String(x || '').toLowerCase().includes(needle)))) }))
        .filter(a => a.entries.length);
}

/// What changes in a file's tags: [{ field, was, becomes }] (only changes).
export function tagChanges(was, c) {
    if (!c) return [];
    const w = was || {};
    const out = [];
    const add = (field, a, b) => {
        const x = String(a ?? '').trim(), y = String(b ?? '').trim();
        if (y && x !== y) out.push({ field, was: x, becomes: y });
    };
    add('title', w.title, c.title);
    add('artist', w.artist, c.artist);
    add('album', w.album, c.album);
    add('album artist', w.albumArtist, c.albumArtist);
    add('year', w.year, c.year);
    if (c.track) add('track', w.track || '', c.tracks ? `${c.track} / ${c.tracks}` : c.track);
    return out;
}

/// "Album · 1973 · 10 tracks" for an album's head.
export function albumMeta(a) {
    const c = a.choice;
    if (!c) return '';
    return [c.kind, c.year, tr('org.files', { count: a.entries.length })].filter(Boolean).join(' · ');
}

/// The folder of a relative path, or '' at the top.
export const folderOf = p => String(p || '').replace(/\/[^/]*$/, '').replace(/^[^/]*$/, '');

/// Whether `path` is `root` or inside it (either slash, any case: Windows).
export function under(path, root) {
    const n = s => String(s || '').replace(/\\/g, '/').replace(/\/+$/, '').toLowerCase();
    const p = n(path), r = n(root);
    return !!r && (p === r || p.startsWith(r + '/'));
}

/// The tracks in each music folder, from the library's albums ({ folder, tracks }).
export function rootTracks(roots, albums) {
    const m = new Map((roots || []).map(r => [r, 0]));
    for (const a of albums || []) {
        const r = (roots || []).find(x => under(a.folder, x));
        if (r) m.set(r, m.get(r) + (a.tracks || 0));
    }
    return m;
}

/// The folders to offer and the one chosen: the user's own pick if it is
/// still there, else the music folder with the most tracks (not an empty one
/// that happens to come first), else the first.
export function scopeChoice(roots, kept, counts) {
    const opts = [...(roots || [])];
    if (kept && !opts.includes(kept)) opts.push(kept);
    if (kept) return { opts, value: kept };
    let best = opts[0] || '';
    for (const r of opts) if ((counts?.get(r) || 0) > (counts?.get(best) || 0)) best = r;
    return { opts, value: best };
}

/// A size for people: "820 KB", "12.4 MB", "3.1 GB".
export function sizeText(b) {
    const n = Number(b) || 0;
    if (n < 1024 * 1024) return `${Math.max(1, Math.round(n / 1024))} KB`;
    if (n < 1024 ** 3) return `${(n / 1024 ** 2).toFixed(n < 10 * 1024 ** 2 ? 1 : 0)} MB`;
    return `${(n / 1024 ** 3).toFixed(1)} GB`;
}

/// The old folders with no music left, summed: { count, bytes, files }.
export function leftoversSum(list) {
    const l = list || [];
    return { count: l.length, bytes: l.reduce((s, f) => s + (f.bytes || 0), 0), files: l.reduce((s, f) => s + (f.files || 0), 0) };
}

/// A leftover folder's line: its path inside the music folder, size, files and a few names.
export function leftoverLine(f, root) {
    let p = String(f.path || '');
    const r = String(root || '').replace(/[\\/]+$/, '');
    if (r && p.toLowerCase().startsWith(r.toLowerCase())) p = p.slice(r.length).replace(/^[\\/]+/, '');
    const n = f.files || 0;
    const what = n ? tr('org.filesSize', { count: n, size: sizeText(f.bytes) }) : tr('org.empty');
    return `${p} — ${what}` + ((f.examples || []).length ? `: ${f.examples.join(', ')}` : '');
}
