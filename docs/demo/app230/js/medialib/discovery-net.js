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
