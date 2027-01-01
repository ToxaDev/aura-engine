// ══════════════════════════════════════════════════════════════════════
// Discovery's manners on the network: answers kept on disk between runs,
// and asks paced so a service is never asked faster than it allows.
// ══════════════════════════════════════════════════════════════════════

/// Asks spaced at least `gap` ms apart, one after another. `hold(ms)`:
/// the service asked to slow down, nothing goes out for `ms`. `wait` is
/// given for the tests.
export function createPacer({ gap = 250, now = () => Date.now(), wait = ms => new Promise(r => setTimeout(r, ms)) } = {}) {
    let next = 0;        // the earliest start of the next ask
    let holdUntil = 0;
    return {
        async turn() {
            const t = now();
            const at = Math.max(next, holdUntil, t);
            next = at + gap;
            if (at > t) await wait(at - t);
        },
        hold(ms) { holdUntil = Math.max(holdUntil, now() + ms); },
    };
}

/// Answers kept across runs in `storage` (localStorage: on disk with the
/// app's web data), each until its time is up; at most `max` of them and
/// about `maxChars` of text, the least recently asked going first.
export function createDiskCache({ storage = globalThis.localStorage, key, max = 400, maxChars = 3_000_000, now = () => Date.now() } = {}) {
    let map = null;
    let saveTimer = 0;
    const load = () => {
        if (map) return map;
        try { map = new Map(Object.entries(JSON.parse(storage?.getItem(key) || '{}'))); } catch (_) { map = new Map(); }
        return map;
    };
    const save = () => {
        clearTimeout(saveTimer);
        saveTimer = setTimeout(() => {
            const m = load();
            let json = JSON.stringify(Object.fromEntries(m));
            while (json.length > maxChars && m.size) { m.delete(m.keys().next().value); json = JSON.stringify(Object.fromEntries(m)); }
            try { storage?.setItem(key, json); } catch (_) {
                // Full: keep the newer half and try once more.
                for (let n = Math.ceil(m.size / 2); n > 0; n--) m.delete(m.keys().next().value);
                try { storage?.setItem(key, JSON.stringify(Object.fromEntries(m))); } catch (_) {}
            }
        }, 800);
    };
    return {
        get(k) {
            const m = load();
            const hit = m.get(k);
            if (!hit) return null;
            if (now() > hit.until) { m.delete(k); save(); return null; }
            m.delete(k); m.set(k, hit);   // most recently asked last
            return hit.v;
        },
        set(k, v, ms) {
            const m = load();
            m.delete(k);
            m.set(k, { until: now() + ms, v });
            while (m.size > max) m.delete(m.keys().next().value);
            save();
        },
        clear() { load().clear(); try { storage?.removeItem(key); } catch (_) {} },
        get size() { return load().size; },
    };
}

/// Finished lists kept in IndexedDB (Anton 12.12): the page's localStorage
/// holds ~5 M characters in all and the ask caches fill it, so a list put
/// there was lost at the next start. Same shape as the disk cache, but its
/// get is a promise. Without IndexedDB (tests) it keeps them in memory.
export function createIdbCache({ name = 'auraDiscover', store = 'lists', now = () => Date.now(), idb = globalThis.indexedDB } = {}) {
    const mem = new Map();
    let dbp = null;
    const db = () => {
        if (!idb) return Promise.resolve(null);
        return (dbp ??= new Promise(res => {
            try {
                const r = idb.open(name, 1);
                r.onupgradeneeded = () => r.result.createObjectStore(store);
                r.onsuccess = () => res(r.result);
                r.onerror = () => res(null);
            } catch (_) { res(null); }
        }));
    };
    const run = async (mode, fn) => {
        const d = await db();
        if (!d) return undefined;
        return new Promise(res => {
            try {
                const tx = d.transaction(store, mode);
                const r = fn(tx.objectStore(store));
                tx.oncomplete = () => res(r?.result);
                tx.onerror = tx.onabort = () => res(undefined);
            } catch (_) { res(undefined); }
        });
    };
    return {
        async get(k) {
            const hit = mem.get(k) ?? await run('readonly', s => s.get(k));
            if (!hit) return null;
            if (now() > hit.until) { mem.delete(k); run('readwrite', s => s.delete(k)); return null; }
            mem.set(k, hit);
            return hit.v;
        },
        set(k, v, ms) {
            const hit = { until: now() + ms, v };
            mem.set(k, hit);
            run('readwrite', s => s.put(hit, k));
        },
        clear() { mem.clear(); run('readwrite', s => s.clear()); },
    };
}
