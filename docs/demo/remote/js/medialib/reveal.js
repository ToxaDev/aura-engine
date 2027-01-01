// ══════════════════════════════════════════════════════════════════════
// After a start of the app a list opens at the song it stopped on: its
// marked row in the middle (Anton 31.12). Once, and only until the
// listener touches the list: from then on it stays where they put it.
// ══════════════════════════════════════════════════════════════════════

/// How long after its first drawing a list still waits for its marked row:
/// the player has the last session's track ready up to 30 s after a start.
export const REVEAL_MS = 45000;
const TOUCH = ['wheel', 'pointerdown', 'touchstart', 'keydown'];

/// The scroll offset that puts a row in the middle of its box.
/// `rowTop`: the row's top from the box's own, as it is scrolled now.
export function centredTop({ top, rowTop, rowH, boxH, fullH }) {
    return Math.min(Math.max(0, fullH - boxH), Math.max(0, Math.round(top + rowTop - (boxH - rowH) / 2)));
}

/// One reveal of `box`. `row(el)` puts the marked row in the middle, again
/// each time it is told until `settle()` (rows above still come and go);
/// true when the row was in a box in sight. `end()` gives it up.
export function createReveal(box, { now = () => Date.now(), limit = REVEAL_MS } = {}) {
    const until = now() + limit;
    let over = false, shown = false, settled = false;
    function end() {
        if (over) return;
        over = true;
        for (const t of TOUCH) box.removeEventListener(t, end);
    }
    for (const t of TOUCH) box.addEventListener(t, end, { passive: true });
    return {
        row(el) {
            if (!over && now() > until) end();
            if (over || !el || !box.clientHeight || !el.offsetHeight) return false;
            const b = box.getBoundingClientRect(), r = el.getBoundingClientRect();
            box.scrollTop = centredTop({ top: box.scrollTop, rowTop: r.top - b.top, rowH: r.height, boxH: box.clientHeight, fullH: box.scrollHeight });
            shown = true;
            if (settled) end();
            return true;
        },
        settle() { settled = true; if (shown) end(); },
        end,
        get over() { return over; },
    };
}
