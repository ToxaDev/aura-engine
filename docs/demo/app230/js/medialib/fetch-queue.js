// ══════════════════════════════════════════════════════════════════════
// The download queue: tracks fetched from Soulseek one after another, a
// few at a time (each from its own peer: courier.rs keeps one transfer per
// peer), with pause, cancel and retry. It is kept in localStorage, so what
// was left waiting goes on after the app starts again.
//
// Restore (a playlist's missing files) puts its tracks here; each one that
// arrives is written back into the playlists in place of the lost path.
// Upgrade (a file there is) too: only a copy better than the file is
// fetched; it takes the file's place, the old one going to the Recycle Bin.
// ══════════════════════════════════════════════════════════════════════

import { t as tr } from '../i18n.js';

export const QUEUE_STORE = 'auraFetchQueue';
/// Tracks fetched at once. Soulseek peers serve for free: a few, not dozens.
export const PARALLEL = 5;
/// The least time between two starts, ms. Every start is one search, and
/// Soulseek's server stops answering an account that searches too often
/// (about 34 searches in 220 s): one each 7 s stays under that for good.
export const SEARCH_GAP = 7000;

export const QUEUE_TEXTS = {
    title: tr('fq.title'),
    waiting: tr('fq.waiting'), paused: tr('fq.paused'), done: tr('fq.done'), searching: tr('fq.searching'),
    pauseAll: tr('fq.pauseAll'), resumeAll: tr('fq.resumeAll'), clear: tr('fq.clear'),
    pause: tr('fq.pause'), resume: tr('fq.resume'), cancel: tr('fq.cancel'), retry: tr('fq.retry'),
    retryAll: n => tr('fq.retryAll', { n }),
    count: (done, all) => tr('fq.count', { done, all }),
    queued: tr('fq.queued'),
    stopped: tr('fq.stopped'), cancelled: tr('fq.cancelled'),
    fromPeer: peer => tr('fq.fromPeer', { peer }),
    fromPeerOf: (peer, found) => tr('fq.fromPeerOf', { peer, found }),
    upgrade: tr('fq.upgrade'),
    again: tr('fq.again'),
    best: tr('fq.best'),
    upgraded: q => (q ? tr('fq.upgraded', { q }) : tr('fq.done')),
    tabDl: tr('fq.tabDl'), tabCv: tr('fq.tabCv'),
    cvWaiting: tr('fq.cvWaiting'), cvActive: tr('fq.cvActive'), cvDone: tr('fq.cvDone'),
    cvFailed: tr('fq.cvFailed'), cvSkipped: tr('fq.cvSkipped'), cvCancelled: tr('fq.cvCancelled'),
};

/// A file of the converter's batch as a row of the panel: its name, how far,
/// what it is doing. `f`: { path, name, status, filePct, badge, errorMsg }.
export function convRowOf(f) {
    const st = f?.status || 'pending';
    const pct = Math.max(0, Math.min(100, Number(f?.filePct) || 0));
    const skipped = f?.badge === 2;
    const state = st === 'done' ? (skipped ? 'skipped' : 'done') : st === 'active' ? 'running'
        : st === 'error' ? 'failed' : st === 'cancelled' ? 'cancelled' : 'waiting';
    const meta = state === 'running' ? `${QUEUE_TEXTS.cvActive} ${pct.toFixed(0)}%`
        : state === 'done' ? QUEUE_TEXTS.cvDone
        : state === 'skipped' ? [QUEUE_TEXTS.cvSkipped, f.badgeHint].filter(Boolean).join(' · ')
        : state === 'failed' ? [QUEUE_TEXTS.cvFailed, f.errorMsg].filter(Boolean).join(' · ')
        : state === 'cancelled' ? QUEUE_TEXTS.cvCancelled : QUEUE_TEXTS.cvWaiting;
    const bar = state === 'running' ? pct / 100 : state === 'waiting' ? 0 : 1;
    const name = f?.name || String(f?.path || '').split(/[\\/]/).pop();
    return { state, meta, bar, name, path: f?.path || '' };
}
const convEnded = r => r.state !== 'running' && r.state !== 'waiting';
/// The counts on a tab: how many are under way and how many in all.
export function tabCount(active, all) { return all ? (active ? `${active}/${all}` : String(all)) : ''; }

/// Finished: arrived, or (Upgrade) nothing better than the file there is.
const ended = j => j.state === 'done' || j.state === 'best';

/// A job's state in a word or two, for a row that stands for it (a gone
/// playlist row): Waiting, Searching…, Queued, 42 %, Paused.
export function rowStatus(j) {
    if (!j) return '';
    if (j.state === 'waiting') return QUEUE_TEXTS.waiting;
    if (j.state === 'paused') return QUEUE_TEXTS.paused;
    if (j.state === 'done') return QUEUE_TEXTS.done;
    if (j.state === 'best') return QUEUE_TEXTS.best;
    if (j.state !== 'running') return '';
    if (!j.transfer) return QUEUE_TEXTS.searching;
    if (j.queued) return QUEUE_TEXTS.queued;
    return `${Math.floor((j.pct || 0) * 100)} %`;
}

const defaultStore = {
    get: k => { try { return localStorage.getItem(k); } catch (_) { return null; } },
    set: (k, v) => { try { localStorage.setItem(k, v); } catch (_) {} },
};

/// "Artist", "Album", "Title" of a lost file, from its path and its row's
/// name: `…/Artist/Album/03 - Title.flac`, or `Artist - Title.mp3`.
/// A folder that names no artist or album: a drive, "CD2", "Disc 1",
/// "Music", "Downloads", "Various Artists"…
const GENERIC_FOLDER = /^(?:[a-z]:|(?:cd|disc|disk|side)\s*[-_.]?\s*\d{1,2}|(?:my\s+)?music|музыка|audio|mp3|flac|downloads?|загрузки|complete|incomplete|soulseek(?:\s+downloads)?|slskd|new folder|новая папка|various(?:\s+artists)?|va|unknown(?:\s+(?:artist|album))?|users?|home|public|desktop|documents)$/i;

/// A file or folder name as words: "REL_amp_Artemis_Delta-NIGHT_CITY" is
/// "REL & Artemis Delta - NIGHT CITY", "a-b-c-amp-d" is "a b c & d".
export function wordsOfName(s) {
    let t = String(s || '').replace(/(^|[\s_-])amp(?=[\s_-]|$)/gi, '$1&').replace(/&amp;/gi, '&');
    if (!/\s/.test(t) && t.includes('_')) {
        // Underscores for spaces: a lone "-" between words parts artist and title.
        t = t.replace(/_/g, ' ');
        if (!/\s-\s/.test(t) && (t.match(/-/g) || []).length === 1) t = t.replace(/\s*-\s*/, ' - ');
    } else if (!/\s/.test(t) && (t.match(/-/g) || []).length >= 2) {
        // A slug ("morgenshtern-klava-koka-mne-pokh"): its hyphens are spaces.
        t = t.replace(/-/g, ' ');
    } else {
        t = t.replace(/_/g, ' ');
    }
    return t.replace(/\s*&\s*/g, ' & ').replace(/\s+/g, ' ').trim();
}

export function trackOfPath(path, name) {
    const all = String(path || '').split(/[\\/]+/).filter(Boolean);
    const file = String(name || all.at(-1) || '');
    // Folders that name nothing ("E:", "MUSIC", "CD2") are not artist or album.
    const parts = [...all.slice(0, -1).filter(f => !GENERIC_FOLDER.test(f.trim())), all.at(-1) || ''];
    let base = wordsOfName(file.replace(/\.[A-Za-z0-9]{2,5}$/, '').trim());
    let num = null;
    // A leading track number ("03 - ", "1-03 ", "07. "); "50 Cent - …" keeps its 50.
    const m = /^(?:(\d{1,2})[-. ]+)?(\d{1,3})(\s*[-._)]\s*|\s+)(.+)$/.exec(base);
    if (m && !/^\d+$/.test(m[4]) && !(!m[3].trim() && /\s[-–—]\s/.test(m[4]))) { num = Number(m[2]); base = m[4].trim(); }
    let artist = '';
    let title = base;
    const dash = base.split(/\s+[-–—]\s+/);
    if (dash.length >= 2) { artist = dash[0].trim(); title = dash.slice(1).join(' - ').trim(); }
    // "CD2 - Cosmic Girl": the disc, not the artist.
    if (GENERIC_FOLDER.test(artist)) artist = '';
    const folders = parts.slice(0, -1);
    const album = folders.length >= 1 ? folders.at(-1) : '';
    // "Artist - Album" as one folder name, else the folder above the album's.
    const ad = album.split(/\s+[-–—]\s+/);
    // "Artist 1991 - Album": the year is the album's, not a word of the name.
    const adArtist = ad.length >= 2 && !/^\(?\d{4}\)?$/.test(ad[0].trim()) ? ad[0].trim().replace(/\s*[[(]?(19|20)\d{2}[\])]?$/, '').trim() || ad[0].trim() : '';
    if (!artist) artist = adArtist || (folders.length >= 2 ? folders.at(-2) : '');
    const albumName = adArtist ? ad.slice(1).join(' - ').replace(/^\(?\d{4}\)?\s*/, '').trim() : album.replace(/^\(?\d{4}\)?\s*[-.]?\s*/, '').trim();
    return { artist, title, album: albumName, trackNumber: num };
}

/// A playlist row's lost file named again from its path as the app reads
/// names now (a queue kept from before reads "E:" or "CD2" as the artist).
export function renamedOf(j) {
    if (j?.origin?.kind !== 'restore' || !j.origin.path || j.state === 'done') return j;
    const t = trackOfPath(j.origin.path);
    return { ...j, track: { ...j.track, name: t.title, artist: t.artist, album: t.album, trackNumber: t.trackNumber } };
}

/// What the library knows of a file's quality, as courier_fetch's
/// `betterThan`: its type (the file's extension, "dsd" for DSD), bits and
/// rate (Hz) of a PCM file (its tag "24/96"), a lossy file's kbps and rate.
export function betterThanOf(row) {
    const tag = String(row?.tag || '');
    const ext = (String(row?.path || '').match(/\.([A-Za-z0-9]{2,5})$/)?.[1] || '').toLowerCase();
    const pcm = /^(\d{1,2})\/(\d+(?:\.\d+)?)$/.exec(tag);
    const num = v => (Number(v) > 0 ? Math.round(Number(v)) : null);
    return {
        codec: /^DSD/i.test(tag) || row?.dsd ? 'dsd' : ext || tag.toLowerCase(),
        bits: pcm ? Number(pcm[1]) : null,
        rate: num(row?.rate) ?? (pcm ? Math.round(Number(pcm[2]) * 1000) : null),
        kbps: num(row?.kbps),
    };
}

/// The queue's item for Upgrade: a track on disk (a library row: `path`,
/// `title`, `artist`, `album`, `trackNo`, `tag`, `kbps`, `rate`…; a
/// playlist's row has its `path` and `name` only, its name read from the path).
export function upgradeItem(row, { again = false } = {}) {
    const p = trackOfPath(row.path, row.name);
    const track = {
        name: row.title || p.title,
        artist: row.artist || row.albumArtist || p.artist,
        album: row.album || p.album,
        trackNumber: Number(row.trackNo) > 0 ? Number(row.trackNo) : p.trackNumber,
    };
    // The same recording only (Anton 13.12: "Get Some" by Warner & Chappell
    // Productions was upgraded into Hithouse's "Everybody (Got To Get Some)").
    const secs = Number(row.durationS) > 0 ? Number(row.durationS) : null;
    // Download again (Anton 24.12, a broken file): a copy as good as it will do.
    const betterThan = { ...betterThanOf(row), title: track.name || '', artist: track.artist || '', ...(secs ? { secs } : {}), ...(again ? { again: true } : {}) };
    return { track, origin: { kind: 'upgrade', path: row.path, betterThan } };
}

/// The key a track is known by in the queue: its artist's and title's
/// words, any case and spacing (Discovery finds its rows' downloads by it).
export function trackKey(t) {
    const norm = s => String(s || '').toLowerCase().replace(/\s+/g, ' ').trim();
    return `${norm(t?.artist)}\u001f${norm(t?.name || t?.title)}`;
}

/// A page's download state `g` (`{ state: 'fetching', job }`) whose job the
/// queue (`jobs`) no longer has: cancelled in the panel, its row is no longer
/// downloading.
export function goneJob(g, jobs) {
    return g?.state === 'fetching' && g.job != null && !(jobs || []).some(j => j.id === g.job);
}

/// The queue over a source (`get(offer, { track, onProgress, onStart })`,
/// `cancel(id)`); `onUpgraded(job, result)` for an upgrade that took its
/// new file; `onArrived(job, result)` for each finished track,
/// `onPlay(job, result)` after it for a track asked to play once it is here
/// (Download and play: `fetch({ …, play: true })`, `setPlay`);
/// `onLeft(paths, path)`: the growing files a job played and left for another
/// copy, and the file that came instead (null: none did);
/// `onCancel(job)` for each track cancelled (its stream stops, restore.js).
/// A job of the app's own queue (queue.rs) as the page's: its id marked
/// `s…`, its reason in words.
export function mirrorOf(sj, words = w => w) {
    return {
        id: `s${sj.id}`, server: true, track: sj.track || {}, origin: sj.origin || null, state: sj.state,
        why: sj.why ? words(sj.why) : null, pct: Number(sj.pct) || 0, quality: sj.quality || '', size: Number(sj.size) || 0,
        speed: Number(sj.speed) || 0, peer: sj.peer || '', found: Number(sj.found) || 0, queued: !!sj.queued,
        path: sj.path || null, transfer: sj.state === 'running' && (sj.quality || sj.peer) ? sj.resume?.id || SERVER_RUN : null,
    };
}
/// A transfer of the app's queue whose own id is not known (nothing to play
/// it by while it grows).
export const SERVER_RUN = 'server';

/// Another copy takes over from the one job `j` played while it grew: that
/// one's file is gone, its stream plays on from memory. Its path is kept
/// (`left`): a seek in the stream goes to the copy that arrives (Anton 01.01:
/// a copy refused by its tags, the seek hung and the amplitude went).
function leaveStream(j) {
    if (j.streamed && j.streamPath) j.left = [...(j.left || []), j.streamPath];
    return j;
}

/// The app's job as it is now (`next`) onto the page's (`old`): what the
/// page keeps of it (asked to play, its stream) stays. The app gives the
/// transfer's id until another copy takes over; the id goes on naming the
/// download then, but what played was the other copy's.
export function carryOver(old, next) {
    if (!old) return next;
    const real = t => !!t && t !== SERVER_RUN;
    const forget = () => Object.assign(leaveStream(old), { streamed: false, streamPath: null, streamAt: 0, streamNo: false, heardS: 0 });
    if (next.state === 'running' && real(old.transfer)) {
        if (next.transfer === SERVER_RUN) {
            if (!old.switched) forget();
            next.transfer = old.transfer;
            next.switched = true;
        } else if (real(next.transfer)) {
            if (next.transfer !== old.transfer) forget();
            next.switched = false;
        }
    }
    return Object.assign(old, next);
}
/// A failed download of Discovery's whose track is in the library after all
/// (`path`, its file): nothing is left to fetch, so its row in the panel goes
/// (Anton 31.12: he listened to a song while the panel said its download
/// failed). Upgrades and Restore keep theirs, and so does one that streamed:
/// cancelling it could stop what plays.
export function needlessJob(j, path) {
    return !!j && !!path && j.state === 'failed' && j.origin?.kind === 'discovery' && !j.streamed;
}
const isServer = id => typeof id === 'string' && id[0] === 's';

/// `server` (the app's own queue, queue.rs): `{ call(cmd, args), specOf(item),
/// words(why) }`. The tracks put in with `add` (Restore, Upgrade) go there
/// and go on with the page closed; this page shows them beside its own
/// (`fetch`: Discovery's, followed and played here).
export function createFetchQueue({ source, store = defaultStore, parallel = PARALLEL, gap = 0, onArrived, onPlay, onHandOver, onLeft, onCancel, onUpgraded, now = () => Date.now(), later = (fn, ms) => setTimeout(fn, ms), server = null } = {}) {
    let jobs = [];
    let mirror = [];
    let serverHeld = false;
    let seq = 0;
    let held = false;               // Pause all
    const subs = new Set();
    const live = new Map();          // job id → transfer id
    const stopped = new Set();       // job ids paused or cancelled while running

    try {
        const saved = JSON.parse(store.get(QUEUE_STORE) || 'null');
        if (saved?.jobs) {
            jobs = saved.jobs.map(j => ({ ...renamedOf(j), state: j.state === 'running' ? 'waiting' : j.state, pct: 0, speed: 0 }));
            seq = Math.max(0, ...jobs.map(j => j.id));
            held = !!saved.held;
        }
    } catch (_) {}

    const save = () => store.set(QUEUE_STORE, JSON.stringify({
        held,
        // `resume`: the copy a running download came from, so after a restart
        // of the app it goes on from the same file (Anton 12.12).
        jobs: jobs.filter(j => !ended(j)).map(({ id, track, origin, state, why, resume }) => ({ id, track, origin, state, why, resume })),
    }));
    /// What became of the copies `j` played and left: the file at `path`, or
    /// nothing (no copy came).
    const settleLeft = (j, path) => {
        const left = j.left;
        delete j.left;
        if (left) { try { onLeft?.(left, path || null); } catch (_) {} }
    };
    const tell = () => { for (const fn of [...subs]) { try { fn(q); } catch (_) {} } };
    const changed = () => { save(); tell(); };

    // ── the app's own queue ──
    let polling = null;
    let lastSeen = '';
    async function refresh() {
        if (!server) return;
        try {
            const r = await server.call('dlq_list', {});
            const was = new Map(mirror.map(j => [j.id, { j, state: j.state }]));
            mirror = (r?.jobs || []).map(sj => { const m = mirrorOf(sj, server.words); return carryOver(was.get(m.id)?.j, m); });
            // One asked to play is here: it plays now, as the page's own do.
            for (const j of mirror) {
                const before = was.get(j.id)?.state;
                if (j.state !== 'done' || !before || before === 'done' || !j.path) continue;
                // Upgraded or downloaded again: what plays takes the new file.
                if (j.origin?.kind === 'upgrade' && j.origin.path) { try { onUpgraded?.(j, { path: j.path }); } catch (_) {} continue; }
                settleLeft(j, j.path);
                if (j.streamed) { try { onHandOver?.(j, { path: j.path }); } catch (_) {} }
                else if (j.play) { try { onPlay?.(j, { path: j.path }); } catch (_) {} }
            }
            serverHeld = !!r?.held;
            const sig = JSON.stringify(r?.jobs || []);
            if (sig !== lastSeen) { lastSeen = sig; settle(); tell(); }
        } catch (_) {}
    }
    function poll() {
        clearTimeout(polling);
        const busy = mirror.some(j => j.state === 'running' || j.state === 'waiting');
        polling = later(async () => { await refresh(); poll(); }, busy ? 1000 : 5000);
    }
    const followers = new Map();   // server job id → { onProgress, resolve, reject }
    async function followServer(item, onProgress) {
        const id = await server.call('dlq_fetch', { item: { track: item.track, origin: item.origin || null, spec: server.specOf(item) } });
        if (!id) throw new Error(QUEUE_TEXTS.cancelled);
        await refresh();
        poll();
        return new Promise((resolve, reject) => {
            followers.set(`s${id}`, { onProgress, resolve, reject });
            settle();
        });
    }
    /// The page's followers of the app's jobs hear how theirs goes.
    function settle() {
        for (const [id, f] of followers) {
            const j = mirror.find(x => x.id === id);
            if (!j) {
                followers.delete(id);
                const why = new Error(QUEUE_TEXTS.cancelled);
                why.cancelled = true;
                f.reject(why);
            } else if (j.state === 'done') {
                followers.delete(id);
                const tag = (String(j.path || '').match(/\.([A-Za-z0-9]{2,5})$/)?.[1] || '').toUpperCase();
                f.resolve({ path: j.path, tag, quality: j.quality, existed: false });
            } else if (j.state === 'failed') {
                followers.delete(id);
                f.reject(new Error(j.why || QUEUE_TEXTS.stopped));
            } else if (j.state === 'running' && j.transfer) {
                try { f.onProgress?.(j.pct, { state: j.queued ? 'Queued' : 'InProgress', quality: j.quality, size: j.size, speed: j.speed, peer: j.peer, found: j.found }); } catch (_) {}
            }
        }
    }
    const toServer = async (cmd, args) => { try { await server.call(cmd, args); } catch (_) {} await refresh(); };
    if (server) {
        // What this page kept of its own (before the app ran the queue) goes there.
        const old = jobs.filter(j => !ended(j));
        if (old.length) {
            jobs = [];
            save();
            server.call('dlq_add', { items: old.map(j => ({ track: j.track, origin: j.origin, state: j.state, resume: j.resume || null, spec: server.specOf(j) })) })
                .catch(() => {}).finally(refresh);
        } else refresh();
        poll();
    }

    async function run(j) {
        j.state = 'running'; j.pct = 0; j.why = null;
        changed();
        const up = j.origin?.kind === 'upgrade' && j.origin.path;
        try {
            const r = await source.get({ track: j.track }, {
                track: j.track,
                resume: j.resume || null,
                // Upgrade: only a better copy, in the file's own place.
                ...(up ? { betterThan: j.origin.betterThan || null, replace: j.origin.path } : {}),
                onStart: (id, copy) => {
                    live.set(j.id, id); j.transfer = id;
                    if (copy?.peer && copy?.path) { j.resume = { id, peer: copy.peer, path: copy.path, size: copy.size || 0 }; save(); }
                    // Paused or cancelled while Soulseek was searched: the
                    // transfer that just started stops at once.
                    if (stopped.has(j.id)) source.cancel?.(id)?.catch?.(() => {});
                },
                onProgress: (p, s) => {
                    if (stopped.has(j.id)) return;
                    j.pct = p;
                    if (s?.quality) j.quality = s.quality;
                    if (s?.size) j.size = s.size;
                    j.speed = s?.speed || 0;
                    if (s?.peer) j.peer = s.peer;
                    if (s?.found) j.found = s.found;
                    j.queued = s?.state === 'Queued';
                    // Another copy takes over: what played while it grew was
                    // the other one's, so the track plays whole once here.
                    if (s?.state === 'Switching') { leaveStream(j); j.streamed = false; j.streamAt = 0; j.resume = null; save(); }
                    j.tell?.onProgress?.(p, s);
                    tell();
                },
            });
            if (stopped.has(j.id)) return;
            j.state = 'done'; j.pct = 1; j.path = r?.path; j.resume = null;
            try { await onArrived?.(j, r); } catch (_) {}
            if (up && r?.path) { try { onUpgraded?.(j, r); } catch (_) {} }
            j.tell?.resolve?.(r);
            settleLeft(j, r?.path);
            // Asked to play: it plays now (not kept over a restart of the app).
            // One that played while it downloaded (stream-play.js) plays on as it is.
            if (j.play && !j.streamed && r?.path) { try { onPlay?.(j, r); } catch (_) {} }
            // One that played while it downloaded goes on from the whole file,
            // where it was: timed, seekable, its length known (Anton 12.12).
            else if (j.streamed && r?.path) { try { onHandOver?.(j, r); } catch (_) {} }
        } catch (e) {
            // Made way for a track asked to play: it waits again, its caller still waiting.
            if (stopped.has(j.id)) { if (j.state !== 'waiting') j.tell?.reject?.(new Error(QUEUE_TEXTS.stopped)); return; }
            // Upgrade: the file there is is the best copy found. Not an error.
            if (e?.noBetter) {
                j.state = 'best'; j.why = null; j.resume = null; j.pct = 1;
                j.tell?.resolve?.(null);
                delete j.tell;
                return;
            }
            j.state = 'failed'; j.why = String(e?.message || e); j.resume = null;
            settleLeft(j, null);
            j.tell?.reject?.(e);
            delete j.tell;   // a retry from the panel runs on its own
        } finally {
            live.delete(j.id);
            stopped.delete(j.id);
            delete j.settling;
            changed();
            pump();
        }
    }

    function pump() {
        if (held || (source.ready && !source.ready())) return;
        let running = jobs.filter(j => j.state === 'running').length;
        for (const j of jobs) {
            if (running >= parallel) break;
            if (j.state !== 'waiting' || j.settling) continue;
            // The next start waits its turn: the starts are `gap` apart.
            const wait = gap ? lastStart + gap - now() : 0;
            if (wait > 0) {
                if (!due) due = later(() => { due = null; pump(); }, wait);
                break;
            }
            lastStart = now();
            running++;
            run(j);
        }
    }
    let lastStart = -Infinity;
    let due = null;

    /// A track to play goes ahead of the waiting ones that are only
    /// downloaded (behind the transfers running and other tracks to play).
    function place(j) {
        const at = j.play ? jobs.findIndex(x => x.state === 'waiting' && !x.play) : -1;
        if (at < 0) jobs.push(j); else jobs.splice(at, 0, j);
    }

    /// Play pressed on a track not here yet (Anton 12.12): it goes first. The
    /// last press wins: an earlier one not yet on the air only downloads now.
    /// With every place taken, the running download furthest from its end
    /// makes way: it waits right after this one and goes on from its part.
    function bump(j) {
        for (const x of [...jobs, ...mirror]) if (x !== j && x.play && !x.streamed && x.state !== 'done') x.play = false;
        if (j.state === 'paused' || j.state === 'failed') { j.state = 'waiting'; delete j.why; }
        if (j.state !== 'waiting') return;
        jobs = jobs.filter(x => x !== j);
        jobs.unshift(j);
        const running = jobs.filter(x => x.state === 'running');
        if (running.length < parallel) return;
        const free = running.filter(x => !x.play);
        if (!free.length) return;
        const v = free.reduce((a, b) => ((b.pct || 0) < (a.pct || 0) ? b : a));
        stopRunning(v, 'waiting');
        v.queued = false;
        jobs = jobs.filter(x => x !== v);
        jobs.splice(1, 0, v);
    }

    /// A running job paused or cancelled: its transfer is stopped in the
    /// source (not waited for: the panel and the rows follow at once); one
    /// still being searched for is stopped as it starts (`onStart`).
    function stopRunning(j, to) {
        stopped.add(j.id);
        j.state = to;
        j.settling = true;   // not started again before its run has ended
        const t = live.get(j.id);
        if (t) {
            try { source.cancel?.(t)?.catch?.(() => {}); } catch (_) {}
        }
    }

    const q = {
        list: () => (server ? [...jobs, ...mirror] : jobs),
        held: () => held || serverHeld,
        onChange(fn) { subs.add(fn); return () => subs.delete(fn); },
        /// Adds tracks (`{ track, origin }`); the same origin path is not added twice.
        add(items) {
            if (server) {
                const seen = new Set(mirror.filter(j => !ended(j) && j.state !== 'failed').map(j => j.origin?.path).filter(Boolean));
                const uniq = [];
                for (const it of items) {
                    const p = it.origin?.path;
                    if (p && seen.has(p)) continue;
                    if (p) seen.add(p);
                    uniq.push(it);
                }
                if (uniq.length) toServer('dlq_add', { items: uniq.map(it => ({ track: it.track, origin: it.origin || null, spec: server.specOf(it) })) }).then(poll);
                return uniq.length;
            }
            const have = new Set(jobs.filter(j => !ended(j)).map(j => j.origin?.path).filter(Boolean));
            let n = 0;
            for (const it of items) {
                if (it.origin?.path && have.has(it.origin.path)) continue;
                jobs.push({ id: ++seq, track: it.track, origin: it.origin || null, state: 'waiting', pct: 0 });
                n++;
            }
            changed();
            pump();
            return n;
        },
        /// One track through the queue, followed by its caller: resolves with
        /// the source's result, rejects when it fails or is cancelled.
        fetch(item, { onProgress } = {}) {
            // Only downloaded (not played here): the app's queue fetches it,
            // on with the page closed; this page follows it while it is open.
            if (server && !item.play) return followServer(item, onProgress);
            return new Promise((resolve, reject) => {
                const j = { id: ++seq, track: item.track, origin: item.origin || null, state: 'waiting', pct: 0, play: !!item.play, playFrom: item.playFrom ?? '', tell: { resolve, reject, onProgress } };
                place(j);
                if (j.play) bump(j);
                changed();
                pump();
            });
        },
        async pause(id) {
            if (isServer(id)) return toServer('dlq_pause', { id: Number(id.slice(1)) });
            const j = jobs.find(x => x.id === id);
            if (!j) return;
            if (j.state === 'running') stopRunning(j, 'paused');
            else if (j.state === 'waiting') j.state = 'paused';
            changed(); pump();
        },
        resume(id) {
            if (isServer(id)) return toServer('dlq_resume', { id: Number(id.slice(1)) }).then(poll);
            const j = jobs.find(x => x.id === id);
            if (j && (j.state === 'paused' || j.state === 'failed')) { j.state = 'waiting'; changed(); pump(); }
        },
        retry(id) { q.resume(id); },
        /// Play the track once it is here, or not (a waiting one moves ahead).
        setPlay(id, on, from = '') {
            if (isServer(id)) {
                // The app's queue downloads it; this page plays it (stream-play.js
                // while it grows, else once it is here).
                const m = mirror.find(x => x.id === id);
                if (!m || m.state === 'done') return;
                if (on) for (const x of [...jobs, ...mirror]) if (x !== m && x.play && !x.streamed && x.state !== 'done') x.play = false;
                m.play = !!on;
                m.playFrom = from;
                if (on && (m.state === 'paused' || m.state === 'failed')) q.resume(id);
                changed();
                return;
            }
            const j = jobs.find(x => x.id === id);
            if (!j || j.state === 'done') return;
            j.play = !!on;
            j.playFrom = from;
            if (j.play) bump(j);
            changed(); pump();
        },
        /// The newest job of a track (`trackKey`), or null.
        find(track) {
            const k = trackKey(track);
            for (let i = jobs.length - 1; i >= 0; i--) if (trackKey(jobs[i].track) === k) return jobs[i];
            for (let i = mirror.length - 1; i >= 0; i--) if (trackKey(mirror[i].track) === k) return mirror[i];
            return null;
        },
        /// Cancel (the panel's): the transfer stops, the track leaves the
        /// queue at once, its caller hears 'cancelled' (the row goes back
        /// to its Play and Download), and `onCancel` stops its stream.
        async cancel(id) {
            if (isServer(id)) {
                const m = mirror.find(x => x.id === id);
                if (m) { try { onCancel?.(m); } catch (_) {} }
                return toServer('dlq_cancel', { id: Number(id.slice(1)) });
            }
            const j = jobs.find(x => x.id === id);
            if (!j) return;
            if (j.state === 'running') stopRunning(j, 'cancelled');
            else j.state = 'cancelled';
            const tell = j.tell;
            delete j.tell;
            const why = new Error(QUEUE_TEXTS.cancelled);
            why.cancelled = true;
            tell?.reject?.(why);
            jobs = jobs.filter(x => x !== j);
            try { onCancel?.(j); } catch (_) {}
            changed(); pump();
        },
        /// Pause all: every download not done stops where it is and shows its
        /// Resume (Anton 12.12: the rows kept their Pause while the queue was
        /// only held). A running one goes on from its part when resumed.
        pauseAll() {
            if (server) toServer('dlq_pause_all', {});
            held = false;
            for (const j of jobs) {
                if (j.state === 'running') stopRunning(j, 'paused');
                else if (j.state === 'waiting') j.state = 'paused';
            }
            changed();
        },
        /// Whether Pause all has something to pause (else the head offers Resume all).
        anyActive: () => [...jobs, ...mirror].some(j => j.state === 'running' || j.state === 'waiting'),
        /// Every download that failed (a dropped link, no one would send it)
        /// is asked for again, the queue going on if it was held.
        retryAll() {
            if (server) toServer('dlq_retry_all', {}).then(poll);
            for (const j of jobs) if (j.state === 'failed' || j.state === 'paused') { j.state = 'waiting'; delete j.why; }
            held = false;
            changed(); pump();
        },
        resumeAll() {
            if (server) toServer('dlq_resume_all', {}).then(poll);
            held = false;
            for (const j of jobs) if (j.state === 'paused') j.state = 'waiting';
            changed(); pump();
        },
        clearDone() { if (server) toServer('dlq_clear_done', {}); jobs = jobs.filter(j => !ended(j)); changed(); },
        /// Starts what waits (the source became ready).
        kick: () => { pump(); if (server) refresh(); },
        /// The app's queue asked again now.
        refresh,
    };
    return q;
}

// ── the panel at the foot of the Library ───────────────────────────────

const mb = b => (b > 0 ? `${(b / 1e6).toFixed(b >= 1e8 ? 0 : 1)} MB` : '');

/// A queue row's state in words: "FLAC 16/44.1 · 30 MB · 1.0 MB/s · 50%",
/// "Searching…", "Done"; an Upgrade's "Upgrade · Searching…", "Upgraded to
/// FLAC 16/44.1" or "Already the best copy found".
export function metaOf(j) {
    const up = j.origin?.kind === 'upgrade';
    if (up && j.state === 'done') return QUEUE_TEXTS.upgraded(j.quality);
    const what = j.state === 'running'
        ? [j.quality, mb(j.size), j.queued ? QUEUE_TEXTS.queued : j.speed ? `${mb(j.speed)}/s` : (j.quality ? '' : QUEUE_TEXTS.searching), j.pct ? `${Math.round(j.pct * 100)}%` : '']
        : j.state === 'failed' ? [j.why] : [QUEUE_TEXTS[j.state] || ''];
    if (up && j.state !== 'best') what.unshift(j.origin?.betterThan?.again ? QUEUE_TEXTS.again : QUEUE_TEXTS.upgrade);
    return what.filter(Boolean).join(' · ');
}

/// The panel: hidden while the queue is empty.
export function queuePanel(q, el, button, conv = null) {
    const box = el('div', 'ml-fq');
    const head = el('div', 'ml-fq-head');
    const sum = el('span', 'ml-fq-sum');
    // Two tabs (Anton 13.12): what downloads and what converts, each with a
    // turning dot while busy and its counts, so a conversion started from any
    // list is seen here and not looked for among hundreds of tracks.
    const tab = (text, which) => {
        const b = button('ml-fq-tab', '');
        b.append(el('i', 'ml-fq-spin'), el('span', '', text), el('b', 'ml-fq-n'));
        b.addEventListener('click', () => { side = which; chosen = true; paint(); });
        return b;
    };
    const tDl = tab(QUEUE_TEXTS.tabDl, 'dl');
    const tCv = tab(QUEUE_TEXTS.tabCv, 'cv');
    let side = 'dl', chosen = false;
    const cvRows = el('div', 'ml-fq-rows');
    const cvClear = button('ml-lk dim', QUEUE_TEXTS.clear);
    let cvHidden = new Set();
    const cvEndedAt = new Map();     // key → when its file ended
    const CV_LINGER_MS = 3000;
    let cvLinger = 0;
    const keyOf = (f, i) => `${i}|${f.path}`;
    cvClear.addEventListener('click', () => { (conv?.list() || []).forEach((f, i) => { if (convEnded(convRowOf(f))) cvHidden.add(keyOf(f, i)); }); paint(); });
    const toggle = button('ml-lk', '');
    const again = button('ml-lk', '');
    const clear = button('ml-lk dim', QUEUE_TEXTS.clear);
    const fold = button('ml-lk dim ml-fq-fold', '▾');
    const label = el('span', 'ml-dp-lbl', QUEUE_TEXTS.title);
    head.append(...(conv ? [tDl, tCv] : [label]), sum, el('span', 'ml-grow'), again, toggle, clear, cvClear, fold);
    const rows = el('div', 'ml-fq-rows');
    box.append(head, rows, cvRows);
    let folded = false;
    fold.addEventListener('click', () => { folded = !folded; paint(); });
    const offerResume = () => q.held() || (!q.anyActive() && q.list().some(j => j.state === 'paused'));
    toggle.addEventListener('click', () => (offerResume() ? q.resumeAll() : q.pauseAll()));
    clear.addEventListener('click', () => q.clearDone());
    again.addEventListener('click', () => q.retryAll());

    const rowOf = new Map();
    function rowFor(j) {
        let r = rowOf.get(j.id);
        if (r) return r;
        r = el('div', 'ml-fq-row');
        const name = el('span', 'ml-fq-name', `${j.track?.artist || ''}${j.track?.artist ? ' – ' : ''}${j.track?.name || j.track?.title || ''}`);
        const bar = el('div', 'ml-ds-pbar');
        bar.append(el('i'));
        const meta = el('span', 'ml-fq-meta');
        const act = el('span', 'ml-fq-act');
        r.append(name, bar, meta, act);
        r.parts = { bar: bar.firstChild, meta, act };
        rowOf.set(j.id, r);
        return r;
    }
    function fill(j) {
        const r = rowFor(j);
        r.className = `ml-fq-row ${j.state}`;
        r.parts.bar.style.transform = `scaleX(${ended(j) ? 1 : Math.max(0, Math.min(1, j.pct || 0))})`;
        r.parts.meta.textContent = metaOf(j);
        r.parts.meta.title = j.why || (j.peer ? (j.found ? QUEUE_TEXTS.fromPeerOf(j.peer, j.found) : QUEUE_TEXTS.fromPeer(j.peer)) : '');
        const acts = [];
        const act = (text, fn) => { const b = button('ml-lk dim', text); b.addEventListener('click', fn); acts.push(b); };
        if (j.state === 'running' || j.state === 'waiting') act(QUEUE_TEXTS.pause, () => q.pause(j.id));
        if (j.state === 'paused') act(QUEUE_TEXTS.resume, () => q.resume(j.id));
        if (j.state === 'failed') act(QUEUE_TEXTS.retry, () => q.retry(j.id));
        if (!ended(j)) act(QUEUE_TEXTS.cancel, () => q.cancel(j.id));
        // Buttons are made again only when the state changed (a tick keeps them).
        if (r.parts.act.dataset.s !== j.state) { r.parts.act.replaceChildren(...acts); r.parts.act.dataset.s = j.state; }
    }
    const cvRowOf = new Map();
    function paintConv(files) {
        const keep = new Set(files.map(f => f.key));
        for (const [k, r] of cvRowOf) if (!keep.has(k)) { r.remove(); cvRowOf.delete(k); }
        files.forEach((f, i) => {
            let r = cvRowOf.get(f.key);
            if (!r) {
                r = el('div', 'ml-fq-row');
                const bar = el('div', 'ml-ds-pbar');
                bar.append(el('i'));
                r.append(el('span', 'ml-fq-name'), bar, el('span', 'ml-fq-meta'), el('span', 'ml-fq-act'));
                r.parts = { name: r.children[0], bar: bar.firstChild, meta: r.children[2], act: r.children[3] };
                cvRowOf.set(f.key, r);
            }
            const v = convRowOf(f);
            r.className = `ml-fq-row ${v.state}`;
            r.parts.name.textContent = v.name;
            r.parts.name.title = v.path;
            r.parts.bar.style.transform = `scaleX(${v.bar})`;
            r.parts.meta.textContent = v.meta;
            r.parts.meta.title = v.meta;
            // Cancel on what runs or waits (Anton 14.12: a Convert pressed by
            // mistake); made again only when the state changed.
            if (r.parts.act.dataset.s !== v.state) {
                const acts = [];
                if (conv?.cancel && !convEnded(v)) {
                    const b = button('ml-lk dim', QUEUE_TEXTS.cancel);
                    b.addEventListener('click', () => { b.disabled = true; Promise.resolve(conv.cancel(f)).catch(() => {}).finally(() => conv.refresh?.().then(paint, () => {})); });
                    acts.push(b);
                }
                r.parts.act.replaceChildren(...acts);
                r.parts.act.dataset.s = v.state;
            }
            if (cvRows.children[i] !== r) cvRows.insertBefore(r, cvRows.children[i] || null);
        });
    }
    let cvWas = 0;
    function paint() {
        const all = q.list();
        const raw = conv ? (conv.list() || []).map((f, i) => ({ ...f, idx: i, key: keyOf(f, i) })) : [];
        // A file converted or cancelled leaves the panel 3 s later (Anton
        // 14.12); a failed one stays, for its reason. The panel folds away
        // once nothing is left in it.
        const now = Date.now();
        for (const f of raw) {
            const st = convRowOf(f).state;
            if (st === 'done' || st === 'skipped' || st === 'cancelled') {
                if (!cvEndedAt.has(f.key)) cvEndedAt.set(f.key, now);
                else if (now - cvEndedAt.get(f.key) >= CV_LINGER_MS) cvHidden.add(f.key);
            } else if (st === 'running' || st === 'waiting') {
                // The same file converted again (its key can be the old
                // one's): shown again, the panel with it (Anton 14.12).
                cvEndedAt.delete(f.key);
                cvHidden.delete(f.key);
            }
        }
        // Repainted each second only while a file ended and is still shown.
        if (!cvLinger && raw.some(f => cvEndedAt.has(f.key) && !cvHidden.has(f.key))) cvLinger = setTimeout(() => { cvLinger = 0; paint(); }, 1000);
        const files = raw.filter(f => !cvHidden.has(f.key));
        // A batch the converter no longer has: what was hidden is forgotten.
        if (conv && !raw.length) { cvHidden = new Set(); cvEndedAt.clear(); }
        const cvActive = files.filter(f => !convEnded(convRowOf(f))).length;
        // The side shown follows what was started last, until one is pressed;
        // a batch that starts converting shows itself again.
        if (cvActive && !cvWas) chosen = false;
        if (!chosen) side = cvActive > cvWas ? 'cv' : (!files.length ? 'dl' : (!all.length ? 'cv' : side));
        cvWas = cvActive;
        if (side === 'cv' && !files.length) side = 'dl';
        if (side === 'dl' && !all.length && files.length) side = 'cv';
        box.hidden = !all.length && !files.length;
        const dlActive = all.filter(j => !ended(j) && j.state !== 'failed' && j.state !== 'paused').length;
        if (conv) {
            tDl.classList.toggle('on', side === 'dl');
            tCv.classList.toggle('on', side === 'cv');
            tDl.classList.toggle('busy', dlActive > 0);
            tCv.classList.toggle('busy', cvActive > 0);
            tDl.querySelector('.ml-fq-n').textContent = tabCount(dlActive, all.length);
            tCv.querySelector('.ml-fq-n').textContent = tabCount(cvActive, files.length);
        }
        const cv = side === 'cv';
        for (const b of [toggle, again, clear]) b.style.display = cv ? 'none' : '';
        cvClear.style.display = cv ? '' : 'none';
        cvClear.hidden = !files.some(f => convEnded(convRowOf(f)));
        fold.textContent = folded ? '▸' : '▾';
        rows.hidden = folded || cv;
        cvRows.hidden = folded || !cv;
        if (conv) paintConv(files);
        if (cv) { sum.textContent = QUEUE_TEXTS.count(files.length - cvActive, files.length); return paintDl(all, true); }
        const done = all.filter(ended).length;
        sum.textContent = QUEUE_TEXTS.count(done, all.length);
        toggle.textContent = offerResume() ? QUEUE_TEXTS.resumeAll : QUEUE_TEXTS.pauseAll;
        clear.hidden = !done;
        const failed = all.filter(j => j.state === 'failed').length;
        again.hidden = !failed;
        again.textContent = QUEUE_TEXTS.retryAll(failed);
        paintDl(all);
    }
    function paintDl(all) {
        const keep = new Set(all.map(j => j.id));
        for (const [id, r] of rowOf) if (!keep.has(id)) { r.remove(); rowOf.delete(id); }
        all.forEach((j, i) => {
            fill(j);
            const r = rowOf.get(j.id);
            if (rows.children[i] !== r) rows.insertBefore(r, rows.children[i] || null);
        });
    }
    const off = q.onChange(paint);
    // The converter has no events: its batch is looked at twice a second
    // while it converts, once in 3 s when idle.
    let cvTimer = 0;
    const cvTick = async () => {
        try { await conv?.refresh?.(); } catch (_) {}
        paint();
        cvTimer = setTimeout(cvTick, conv?.busy() ? 700 : 3000);
    };
    if (conv) cvTimer = setTimeout(cvTick, 500);
    paint();
    box.destroy = () => { off(); clearTimeout(cvTimer); };
    return box;
}
