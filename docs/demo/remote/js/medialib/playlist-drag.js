// ══════════════════════════════════════════════════════════════════════
// playlist-drag.js — the open playlist's page dragged about as the queue on
// the right is: a row to a new place (list-drag.js), and files from outside
// into the gap that opens under them (dropzone.js asks where the pointer is
// and calls the target registered here). The page scrolls smoothly, not by
// whole rows, and has the playlist's head above its rows.
// ══════════════════════════════════════════════════════════════════════

import { initListDrag } from '../list-drag.js';
import { rowsAt, gapSlot, edgeAt, edgePacer, EDGE_BAND } from '../list-geom.js';
import { addDropTarget } from '../dropzone.js';

const ROW = '.ml-pltracks > .ml-trk';
const ROLL_MS = 180;

/// Scrolls `el` by steps that add up, however quick they come.
function roller(el) {
    let target = 0, from = 0, start = 0, raf = 0;
    const tick = now => {
        const t = Math.min(1, Math.max(0, (now - start) / ROLL_MS));
        el.scrollTop = from + (target - from) * (1 - Math.pow(1 - t, 3));
        raf = t < 1 ? requestAnimationFrame(tick) : 0;
    };
    return {
        by(px) {
            if (!raf) target = el.scrollTop;
            target = Math.max(0, Math.min(el.scrollHeight - el.clientHeight, target + px));
            from = el.scrollTop;
            start = performance.now();
            if (!raf) raf = requestAnimationFrame(tick);
        },
        stop() { cancelAnimationFrame(raf); raf = 0; return el.scrollTop; },
    };
}

/**
 * @param {HTMLElement} scroll  the page's scrolling box
 * @param {{ isOpen: () => boolean,
 *           onMove: (from: number, to: number) => void,
 *           onFiles: (paths: string[], at: number) => Promise<void>,
 *           onIdle: () => void }} opts
 *   onIdle: nothing is dragged any more (a redraw put off can be made)
 */
export function initPlaylistDrag(scroll, { isOpen, onMove, onFiles, onIdle }) {
    const roll = roller(scroll);
    const rowsOf = () => [...scroll.querySelectorAll(ROW)];
    let dragging = false;
    let dropping = false;   // the files go in: the page is redrawn under its gap

    /// The rows' numbers as they stand (none of them moved aside yet).
    function geo() {
        const rows = rowsOf();
        if (!rows.length) return null;
        const a = rows[0].getBoundingClientRect();
        const step = rows.length > 1 ? rows[1].getBoundingClientRect().top - a.top : a.height;
        const head = a.top - scroll.getBoundingClientRect().top - scroll.clientTop + scroll.scrollTop;
        return { rowH: a.height, gap: step - a.height, pad: 0, head, step };
    }

    const rowDrag = initListDrag(scroll, {
        rowSel: ROW,
        idOf: el => parseInt(el.dataset.pos),
        mouseOnly: true,
        geo,
        scrollRows: dir => roll.by(dir * geo().step),
        stopScroll: () => roll.stop(),
        onStart: () => { dragging = true; },
        onEnd: () => { dragging = false; onIdle(); },
        onDrop: onMove,
    });

    // ── files from outside ──────────────────────────────────────────────
    let g = null, at = null, pace = null, tail = null, over = false;

    const paint = () => rowsOf().forEach((r, i) => {
        r.classList.add('pl-drag-shift');
        const t = at != null && i >= at ? `translateY(${g.step}px)` : '';
        if (r.style.transform !== t) r.style.transform = t;
    });

    const target = {
        /// The pointer (page px) is over the open playlist, and nothing (a
        /// dialog, the full screen view) lies on it.
        over([x, y]) {
            if (!isOpen()) return false;
            const r = scroll.getBoundingClientRect();
            if (x < r.left || x > r.right || y < r.top || y > r.bottom) return false;
            const hit = document.elementFromPoint(x, y);
            return !!hit && scroll.contains(hit);
        },
        /// Once a frame with the pointer over it: the gap under it. `still`:
        /// the files are let go, nothing scrolls any more.
        hover([, y], now, still = false) {
            if (!over) {
                over = true;
                g = geo();
                at = null;
                pace = edgePacer();
                const list = scroll.querySelector('.ml-pltracks');
                list?.classList.add('drag-over');
                scroll.classList.add('pl-drag-active');
                if (g) {
                    tail = document.createElement('div');
                    tail.className = 'pl-drop-tail';
                    tail.style.height = `${g.step}px`;
                    list.append(tail);
                }
            }
            if (!g) { at = 0; return; }
            if (still) roll.stop();
            const h = scroll.clientHeight;
            const v = y - scroll.getBoundingClientRect().top - scroll.clientTop;
            if (!still) {
                const edge = edgeAt(v, h, EDGE_BAND * g.step);
                const dir = pace(now, edge.dir, edge.depth);
                if (dir) roll.by(dir * g.step);
            }
            const inView = Math.max(0, Math.min(h - 1, v));
            const slot = gapSlot(rowsAt(inView, scroll.scrollTop, { pad: g.head, gap: g.gap, step: g.step }), at, rowsOf().length);
            if (slot !== at) { at = slot; paint(); }
        },
        /// The pointer went elsewhere, or the files are in: the gap closes.
        leave() {
            if (!over) return;
            over = false;
            at = null;
            roll.stop();
            tail?.remove();
            tail = null;
            scroll.querySelector('.ml-pltracks')?.classList.remove('drag-over');
            scroll.classList.remove('pl-drag-active');
            const rows = rowsOf();
            for (const r of rows) r.style.transform = '';
            setTimeout(() => { if (!over && !dragging) for (const r of rows) r.classList.remove('pl-drag-shift'); }, 200);
            onIdle();
        },
        /// The files let go here: into the gap. The page is drawn again with
        /// them before the gap closes, so the rows under it do not jump.
        async drop(paths) {
            const slot = at ?? 0;
            dropping = true;
            try { await onFiles(paths, slot); } finally { dropping = false; }
        },
    };
    const offTarget = addDropTarget(target);

    return {
        busy: () => dragging || (over && !dropping),
        destroy() { rowDrag.destroy(); offTarget(); roll.stop(); },
    };
}
