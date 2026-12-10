// ══════════════════════════════════════════════════════════════════════
// The download queue: tracks fetched from Soulseek one after another, a
// few at a time (each from its own peer: courier.rs keeps one transfer per
// peer), with pause, cancel and retry. It is kept in localStorage, so what
// was left waiting goes on after the app starts again.
//
// Restore (a playlist's missing files) puts its tracks here; each one that
// arrives is written back into the playlists in place of the lost path.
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
    count: (done, all) => tr('fq.count', { done, all }),
    queued: tr('fq.queued'),
    stopped: tr('fq.stopped'), cancelled: tr('fq.cancelled'),
    fromPeer: peer => tr('fq.fromPeer', { peer }),
    fromPeerOf: (peer, found) => tr('fq.fromPeerOf', { peer, found }),
};

const defaultStore = {
    get: k => { try { return localStorage.getItem(k); } catch (_) { return null; } },
    set: (k, v) => { try { localStorage.setItem(k, v); } catch (_) {} },
};

/// "Artist", "Album", "Title" of a lost file, from its path and its row's
/// name: `…/Artist/Album/03 - Title.flac`, or `Artist - Title.mp3`.
export function trackOfPath(path, name) {
    const parts = String(path || '').split(/[\\/]+/).filter(Boolean);
    const file = String(name || parts.at(-1) || '');
    let base = file.replace(/\.[A-Za-z0-9]{2,5}$/, '').trim();
    let num = null;
    // A leading track number ("03 - ", "1-03 ", "07. "); "50 Cent - …" keeps its 50.
    const m = /^(?:(\d{1,2})[-. ]+)?(\d{1,3})(\s*[-._)]\s*|\s+)(.+)$/.exec(base);
    if (m && !/^\d+$/.test(m[4]) && !(!m[3].trim() && /\s[-–—]\s/.test(m[4]))) { num = Number(m[2]); base = m[4].trim(); }
    let artist = '';
    let title = base;
    const dash = base.split(/\s+[-–—]\s+/);
    if (dash.length >= 2) { artist = dash[0].trim(); title = dash.slice(1).join(' - ').trim(); }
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

/// The queue over a source (`get(offer, { track, onProgress, onStart })`,
/// `cancel(id)`); `onArrived(job, result)` for each finished track.
export function createFetchQueue({ source, store = defaultStore, parallel = PARALLEL, gap = 0, onArrived, now = () => Date.now(), later = (fn, ms) => setTimeout(fn, ms) } = {}) {
    let jobs = [];
    let seq = 0;
    let held = false;               // Pause all
    const subs = new Set();
    const live = new Map();          // job id → transfer id
    const stopped = new Set();       // job ids paused or cancelled while running

    try {
        const saved = JSON.parse(store.get(QUEUE_STORE) || 'null');
        if (saved?.jobs) {
            jobs = saved.jobs.map(j => ({ ...j, state: j.state === 'running' ? 'waiting' : j.state, pct: 0, speed: 0 }));
            seq = Math.max(0, ...jobs.map(j => j.id));
            held = !!saved.held;
        }
    } catch (_) {}

    const save = () => store.set(QUEUE_STORE, JSON.stringify({
        held,
        jobs: jobs.filter(j => j.state !== 'done').map(({ id, track, origin, state, why }) => ({ id, track, origin, state, why })),
    }));
    const tell = () => { for (const fn of [...subs]) { try { fn(q); } catch (_) {} } };
    const changed = () => { save(); tell(); };

    async function run(j) {
        j.state = 'running'; j.pct = 0; j.why = null;
        changed();
        try {
            const r = await source.get({ track: j.track }, {
                track: j.track,
                onStart: id => live.set(j.id, id),
                onProgress: (p, s) => {
                    j.pct = p;
                    if (s?.quality) j.quality = s.quality;
                    if (s?.size) j.size = s.size;
                    j.speed = s?.speed || 0;
                    if (s?.peer) j.peer = s.peer;
                    if (s?.found) j.found = s.found;
                    j.queued = s?.state === 'Queued';
                    j.tell?.onProgress?.(p, s);
                    tell();
                },
            });
            if (stopped.has(j.id)) return;
            j.state = 'done'; j.pct = 1; j.path = r?.path;
            try { await onArrived?.(j, r); } catch (_) {}
            j.tell?.resolve?.(r);
        } catch (e) {
            if (stopped.has(j.id)) { j.tell?.reject?.(new Error(QUEUE_TEXTS.stopped)); return; }
            j.state = 'failed'; j.why = String(e?.message || e);
            j.tell?.reject?.(e);
            delete j.tell;   // a retry from the panel runs on its own
        } finally {
            live.delete(j.id);
            stopped.delete(j.id);
            changed();
            pump();
        }
    }

    function pump() {
        if (held || (source.ready && !source.ready())) return;
        let running = jobs.filter(j => j.state === 'running').length;
        for (const j of jobs) {
            if (running >= parallel) break;
            if (j.state !== 'waiting') continue;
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

    async function stopRunning(j, to) {
        stopped.add(j.id);
        j.state = to;
        const t = live.get(j.id);
        if (t) await source.cancel?.(t).catch?.(() => {});
    }

    const q = {
        list: () => jobs,
        held: () => held,
        onChange(fn) { subs.add(fn); return () => subs.delete(fn); },
        /// Adds tracks (`{ track, origin }`); the same origin path is not added twice.
        add(items) {
            const have = new Set(jobs.filter(j => j.state !== 'done').map(j => j.origin?.path).filter(Boolean));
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
            return new Promise((resolve, reject) => {
                const j = { id: ++seq, track: item.track, origin: item.origin || null, state: 'waiting', pct: 0, tell: { resolve, reject, onProgress } };
                jobs.push(j);
                changed();
                pump();
            });
        },
        async pause(id) {
            const j = jobs.find(x => x.id === id);
            if (!j) return;
            if (j.state === 'running') await stopRunning(j, 'paused');
            else if (j.state === 'waiting') j.state = 'paused';
            changed(); pump();
        },
        resume(id) {
            const j = jobs.find(x => x.id === id);
            if (j && (j.state === 'paused' || j.state === 'failed')) { j.state = 'waiting'; changed(); pump(); }
        },
        retry(id) { q.resume(id); },
        async cancel(id) {
            const j = jobs.find(x => x.id === id);
            if (!j) return;
            if (j.state === 'running') await stopRunning(j, 'cancelled');
            else j.tell?.reject?.(new Error(QUEUE_TEXTS.cancelled));
            jobs = jobs.filter(x => x !== j);
            changed(); pump();
        },
        pauseAll() { held = true; changed(); },
        resumeAll() { held = false; changed(); pump(); },
        clearDone() { jobs = jobs.filter(j => j.state !== 'done'); changed(); },
        /// Starts what waits (the source became ready).
        kick: () => pump(),
    };
    return q;
}

// ── the panel at the foot of the Library ───────────────────────────────

const mb = b => (b > 0 ? `${(b / 1e6).toFixed(b >= 1e8 ? 0 : 1)} MB` : '');

/// The panel: hidden while the queue is empty.
export function queuePanel(q, el, button) {
    const box = el('div', 'ml-fq');
    const head = el('div', 'ml-fq-head');
    const sum = el('span', 'ml-fq-sum');
    const toggle = button('ml-lk', '');
    const clear = button('ml-lk dim', QUEUE_TEXTS.clear);
    const fold = button('ml-lk dim ml-fq-fold', '▾');
    head.append(el('span', 'ml-dp-lbl', QUEUE_TEXTS.title), sum, el('span', 'ml-grow'), toggle, clear, fold);
    const rows = el('div', 'ml-fq-rows');
    box.append(head, rows);
    let folded = false;
    fold.addEventListener('click', () => { folded = !folded; paint(); });
    toggle.addEventListener('click', () => (q.held() ? q.resumeAll() : q.pauseAll()));
    clear.addEventListener('click', () => q.clearDone());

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
        r.parts.bar.style.transform = `scaleX(${j.state === 'done' ? 1 : Math.max(0, Math.min(1, j.pct || 0))})`;
        const what = j.state === 'running'
            ? [j.quality, mb(j.size), j.queued ? QUEUE_TEXTS.queued : j.speed ? `${mb(j.speed)}/s` : (j.quality ? '' : QUEUE_TEXTS.searching), j.pct ? `${Math.round(j.pct * 100)}%` : '']
            : j.state === 'failed' ? [j.why] : [QUEUE_TEXTS[j.state] || ''];
        r.parts.meta.textContent = what.filter(Boolean).join(' · ');
        r.parts.meta.title = j.why || (j.peer ? (j.found ? QUEUE_TEXTS.fromPeerOf(j.peer, j.found) : QUEUE_TEXTS.fromPeer(j.peer)) : '');
        const acts = [];
        const act = (text, fn) => { const b = button('ml-lk dim', text); b.addEventListener('click', fn); acts.push(b); };
        if (j.state === 'running' || j.state === 'waiting') act(QUEUE_TEXTS.pause, () => q.pause(j.id));
        if (j.state === 'paused') act(QUEUE_TEXTS.resume, () => q.resume(j.id));
        if (j.state === 'failed') act(QUEUE_TEXTS.retry, () => q.retry(j.id));
        if (j.state !== 'done') act(QUEUE_TEXTS.cancel, () => q.cancel(j.id));
        // Buttons are made again only when the state changed (a tick keeps them).
        if (r.parts.act.dataset.s !== j.state) { r.parts.act.replaceChildren(...acts); r.parts.act.dataset.s = j.state; }
    }
    function paint() {
        const all = q.list();
        box.hidden = !all.length;
        const done = all.filter(j => j.state === 'done').length;
        sum.textContent = QUEUE_TEXTS.count(done, all.length);
        toggle.textContent = q.held() ? QUEUE_TEXTS.resumeAll : QUEUE_TEXTS.pauseAll;
        clear.hidden = !done;
        fold.textContent = folded ? '▸' : '▾';
        rows.hidden = folded;
        const keep = new Set(all.map(j => j.id));
        for (const [id, r] of rowOf) if (!keep.has(id)) { r.remove(); rowOf.delete(id); }
        all.forEach((j, i) => {
            fill(j);
            const r = rowOf.get(j.id);
            if (rows.children[i] !== r) rows.insertBefore(r, rows.children[i] || null);
        });
    }
    const off = q.onChange(paint);
    paint();
    box.destroy = off;
    return box;
}
