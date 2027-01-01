// ══════════════════════════════════════════════════════════════════════
// A list that turns to the song that plays glides there (Anton 1.1.2027:
// it jumped, and the eye lost its place): starts softly, stops softly, and
// takes a little longer the further it goes.
// ══════════════════════════════════════════════════════════════════════

/// How long a glide of `px` takes, ms.
export const glideMs = px => Math.min(900, 420 + Math.abs(px) * 0.9);

/// Soft at both ends; `t` from 0 to 1.
export const easeInOut = t => (t < 0.5 ? 4 * t * t * t : 1 - Math.pow(-2 * t + 2, 3) / 2);

/// The listener's own hand on the list: it is theirs from then on.
const TOUCH = ['wheel', 'pointerdown', 'touchstart', 'keydown'];

/// Glides `box`. `to(top, again)`: to the offset `top`. `again()` gives the
/// offset anew when the list was redrawn or shifted under the glide, null
/// when there is nothing to go to any more.
export function createGlide(box, { frame = f => requestAnimationFrame(f), cancel = id => cancelAnimationFrame(id) } = {}) {
    let raf = 0, from = 0, target = 0, start = null, ms = 0, last = 0, next = null;
    function stop() {
        if (!raf) return;
        cancel(raf);
        raf = 0;
        for (const t of TOUCH) box.removeEventListener(t, stop);
    }
    function tick(now) {
        start ??= now;
        const t = Math.min(1, Math.max(0, (now - start) / ms)), e = easeInOut(t);
        // Redrawn or shifted by someone else since the last frame: the rest
        // of the way, from where the list stands now.
        if (Math.abs(box.scrollTop - last) > 2) {
            const to = next ? next() : target;
            if (to == null) { stop(); return; }
            target = to;
            if (e < 0.95) from = (box.scrollTop - target * e) / (1 - e);
        }
        box.scrollTop = t < 1 ? from + (target - from) * e : target;
        last = box.scrollTop;
        if (t < 1) raf = frame(tick); else stop();
    }
    return {
        to(top, again = null) {
            stop();
            from = last = box.scrollTop;
            target = top;
            next = again;
            start = null;
            ms = glideMs(top - from);
            for (const t of TOUCH) box.addEventListener(t, stop, { passive: true });
            raf = frame(tick);
        },
        stop,
        get on() { return raf !== 0; },
    };
}
