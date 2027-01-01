// ══════════════════════════════════════════════════════════════════════
// A list follows the song (Anton 1.1: on the next song the green row went
// below the edge and the list stood still): it scrolls just as far as the
// two songs after it need to be in sight, and no further. A list the
// listener has scrolled away from the song is left where they put it, until
// they press Next or Previous.
// ══════════════════════════════════════════════════════════════════════

import { skippedNow } from './play-turn.js';
import { createGlide } from '../glide.js';

/// How many songs stand in sight after the one that plays, and before it.
export const AFTER = 2, BEFORE = 1;
/// The list's faded edge (edge-fade): a row under it is not in sight.
const EDGE = 34;

/// The scroll offset that has the row in sight with `below` px after it and
/// `above` before it; `top` itself when it has them already. `y`: the row's
/// top in the list. In a low list the row comes first, then what follows it.
export function followTop({ top, y, rowH, below = 0, above = 0, boxH, fullH }) {
    let t = top;
    if (y - above < t) t = y - above;
    if (y + rowH + below > t + boxH) t = y + rowH + below - boxH;
    if (t > y) t = y;
    return Math.max(0, Math.min(Math.max(0, fullH - boxH), Math.round(t)));
}

const shows = el => !!el && el.offsetHeight > 0;

/// The distance from row `el` to the far edge of the `n`th row in sight
/// after it (`dir` 1) or before it (-1); `isRow`: what counts as one.
function reach(el, n, dir, isRow) {
    const r = el.getBoundingClientRect();
    let far = 0;
    for (let e = el; n > 0 && (e = dir > 0 ? e.nextElementSibling : e.previousElementSibling);) {
        if (!shows(e) || !isRow(e)) continue;
        const b = e.getBoundingClientRect();
        far = dir > 0 ? b.bottom - r.bottom : r.top - b.top;
        n--;
    }
    return far;
}

/// Follows the song in `box`. `rowsOf(key)`: the rows of the song `key`
/// (a playlist may hold it twice: the nearest counts); `to(top)`: how the
/// list scrolls, in a glide when not given; `edge`: the height of its faded
/// edge, 0 for a list that has none.
export function createFollow(box, { rowsOf, isRow = () => true, to = null, edge = EDGE, skipped = skippedNow } = {}) {
    let last;
    const boxOf = () => box.getBoundingClientRect();
    const seen = el => {
        if (!shows(el)) return false;
        const b = boxOf(), r = el.getBoundingClientRect();
        return r.bottom > b.top && r.top < b.top + box.clientHeight;
    };
    const nearest = key => {
        const b = boxOf(), mid = b.top + box.clientHeight / 2;
        const off = el => Math.abs(el.getBoundingClientRect().top - mid);
        return [...rowsOf(key)].filter(shows).sort((x, y) => off(x) - off(y))[0] || null;
    };
    /// Where the list has to stand for the row `el`.
    const topFor = el => {
        const top = box.scrollTop;
        return followTop({
            top, y: top + el.getBoundingClientRect().top - boxOf().top, rowH: el.offsetHeight,
            below: reach(el, AFTER, 1, isRow) + edge, above: reach(el, BEFORE, -1, isRow) + edge,
            boxH: box.clientHeight, fullH: box.scrollHeight,
        });
    };
    let gliding = null;
    const glide = (top, key) => {
        gliding?.stop();
        const still = typeof document !== 'undefined' && document.hidden || globalThis.matchMedia?.('(prefers-reduced-motion: reduce)').matches;
        if (still) { box.scrollTop = top; return; }
        gliding ||= createGlide(box);
        gliding.to(top, () => {
            const el = key === last && box.clientHeight ? nearest(key) : null;
            return el && topFor(el);
        });
    };
    return {
        /// The song `key` is the marked one now (null: none, nothing moves).
        /// `pressed`: the listener chose it just now. True when it scrolled.
        song(key, { pressed = false } = {}) {
            if (key == null) { if (last === undefined) last = null; return false; }
            if (key === last) return false;
            const was = last;
            last = key;
            // The list only came up with its song: it stays as it opened.
            if (was === undefined && !pressed) return false;
            if (!box.clientHeight || box.scrollHeight <= box.clientHeight) return false;
            const el = nearest(key);
            if (!el) return false;
            if (!skipped() && !seen(el) && !(was != null && [...rowsOf(was)].some(seen))) return false;
            const t = topFor(el);
            if (Math.abs(t - box.scrollTop) < 1) return false;
            (to || glide)(t, key);
            return true;
        },
    };
}
