// ══════════════════════════════════════════════════════════════════════
// Discovery's list as it was last seen, kept across starts: its rows, and
// which of them the library has. The next start draws it at once, and the
// catalogue and the library are asked behind it (Anton 31.12: the list
// took some ten seconds to come, and only then scrolled to its song).
// ══════════════════════════════════════════════════════════════════════

import { createIdbCache } from './discovery-net.js';
import { matchKey } from './discovery-match.js';

const KEY = 'last';
const KEEP_MS = 30 * 24 * 60 * 60 * 1000;

/// `of`: what the list is of (its catalogue and its ask), so another list
/// is never drawn in its place.
export function createLastList(cache = createIdbCache({ name: 'auraDiscoverLast' })) {
    return {
        async get(of) {
            const s = await Promise.resolve(cache.get(KEY)).catch(() => null);
            if (s?.of !== of || !Array.isArray(s.items) || !s.items.length) return null;
            return { ...s, local: new Map(s.local || []) };
        },
        keep(of, { items, page, pages, extra, local }) {
            if (items?.length) cache.set(KEY, { of, items, page, pages, extra: extra || null, local: [...local] }, KEEP_MS);
        },
    };
}

const id = t => `${matchKey({ artist: t.artist || '', name: t.name || '' })}\u0001${t.image || ''}`;

/// Whether the list come anew is the one drawn: its rows, in their order
/// (more pages may stand below them).
export const sameList = (drawn, come) => come.length > 0 && come.length <= drawn.length && come.every((t, i) => id(t) === id(drawn[i]));

/// What is known of the drawn rows, for the rows come anew: index → library
/// track | null; a song that is new has none.
export function carryLocal(drawn, local, come) {
    const by = new Map();
    drawn.forEach((t, i) => { if (local.has(i)) by.set(matchKey(t), local.get(i)); });
    const out = new Map();
    come.forEach((t, i) => { const k = matchKey(t); if (by.has(k)) out.set(i, by.get(k)); });
    return out;
}
