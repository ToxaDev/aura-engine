// Covers kept on disk for good, each looked at again once in two months (Anton 12.12): a list seen before shows its pictures at
// once. A cover of the Cover Art Archive is a redirect to archive.org that the
// page's own cache does not keep, so each redraw asked the archive again and
// a few covers came seconds late. Here a picture is fetched once, kept as its
// bytes in IndexedDB, and shown from memory for the rest of the session.

const DB = 'auraCovers';
const STORE = 'img';
const CHECK_MS = 60 * 24 * 3600e3;  // a kept cover is looked at again once in two months
const MAX_KEPT = 4000;              // ~100 MB at most: the least recently shown go first
const DAY = 24 * 3600e3;

const mem = new Map();       // url -> object URL (this session)
const flying = new Map();    // url -> Promise<src>
let dbp = null;

function db() {
    const idb = globalThis.indexedDB;
    if (!idb) return Promise.resolve(null);
    return (dbp ??= new Promise(res => {
        try {
            const r = idb.open(DB, 1);
            r.onupgradeneeded = () => r.result.createObjectStore(STORE);
            r.onsuccess = () => { res(r.result); setTimeout(prune, 20000); };
            r.onerror = () => res(null);
        } catch (_) { res(null); }
    }));
}

function req(mode, fn) {
    return db().then(d => d && new Promise(res => {
        try {
            const tx = d.transaction(STORE, mode);
            const r = fn(tx.objectStore(STORE));
            tx.oncomplete = () => res(r?.result);
            tx.onerror = tx.onabort = () => res(undefined);
        } catch (_) { res(undefined); }
    }));
}

/// Covers are kept for good; only past MAX_KEPT the least recently shown
/// go, once a session, quietly.
async function prune() {
    const seen = [];
    await req('readonly', s => {
        const c = s.openCursor();
        c.onsuccess = () => { const cur = c.result; if (!cur) return; seen.push([cur.key, cur.value?.at || 0]); cur.continue(); };
        return c;
    });
    if (seen.length <= MAX_KEPT) return;
    seen.sort((a, b) => a[1] - b[1]);
    const drop = seen.slice(0, seen.length - MAX_KEPT).map(x => x[0]);
    req('readwrite', s => { for (const k of drop) s.delete(k); });
}

const same = async (a, b) => {
    if (a.size !== b.size) return false;
    const [x, y] = await Promise.all([a.arrayBuffer(), b.arrayBuffer()]);
    const u = new Uint8Array(x), v = new Uint8Array(y);
    for (let i = 0; i < u.length; i++) if (u[i] !== v[i]) return false;
    return true;
};
async function download(url) {
    const r = await fetch(url, { mode: 'cors', credentials: 'omit' });
    if (!r.ok) return null;
    const blob = await r.blob();
    return blob.size && /^image\//.test(blob.type || 'image/') ? blob : null;
}
/// A cover kept long ago is fetched again in the background, once in two
/// months and only when it is shown: a changed picture replaces the kept one
/// (seen from the next showing), the same one only renews its date.
async function recheck(url, kept) {
    try {
        const fresh = await download(url);
        if (!fresh) return;
        const now = Date.now();
        const blob = (await same(fresh, kept.blob)) ? kept.blob : fresh;
        req('readwrite', s => s.put({ blob, at: now, checked: now }, url));
    } catch (_) {}
}

const local = url => !/^https?:/i.test(url);

/// The picture's address to show at once, when this session has it.
export function coverNow(url) {
    if (!url || local(url)) return url || '';
    return mem.get(url) || '';
}

/// The picture's address: from memory, from disk, or fetched once and kept.
/// Whatever fails, the plain address (the page loads it as before).
export function coverSrc(url) {
    if (!url || local(url)) return Promise.resolve(url || '');
    const now = mem.get(url);
    if (now) return Promise.resolve(now);
    if (flying.has(url)) return flying.get(url);
    const p = (async () => {
        const kept = await req('readonly', s => s.get(url));
        let blob = kept?.blob;
        const now = Date.now();
        if (blob) {
            if (now - (kept.checked || kept.at || 0) > CHECK_MS) recheck(url, kept);
            else if (now - (kept.at || 0) > 7 * DAY) req('readwrite', s => s.put({ ...kept, at: now }, url));
        } else {
            try {
                blob = await download(url);
                if (!blob) return url;
                req('readwrite', s => s.put({ blob, at: now, checked: now }, url));
            } catch (_) { return url; }
        }
        const src = URL.createObjectURL(blob);
        mem.set(url, src);
        return src;
    })().finally(() => flying.delete(url));
    flying.set(url, p);
    return p;
}

/// Puts a cover into an <img>: at once from memory, else as soon as it is
/// read from disk or fetched (the box keeps its placeholder until then).
export function setCover(img, url) {
    const now = coverNow(url);
    if (now) { img.src = now; return; }
    coverSrc(url).then(src => { if (src) img.src = src; });
}

/// Fetches a list's covers ahead, so scrolling down finds them ready.
export function warmCovers(urls) {
    for (const u of urls) if (u && !mem.has(u)) coverSrc(u);
}
