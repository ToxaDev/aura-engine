// The genres as one endless strip of chips (Discovery, the library's albums,
// the streamer's remote): the same everywhere (Anton 12.12).

function el(tag, cls) {
    const e = document.createElement(tag);
    if (cls) e.className = cls;
    return e;
}

/// Fewer chips than this stay a plain line: a loop of a few would show
/// them repeated side by side.
const MIN_LOOP = 7;

/// The genres as one endless line (Anton 12.12): three copies of the chips
/// side by side, the middle one in sight; a scroll that runs into an outer
/// copy is carried back by one copy's width, so it never ends. Arrows at the
/// sides, the wheel and a swipe move it; the edges fade under the arrows.
/// Where the strip stood, as how far past the start of the middle copy:
/// a redraw of the bar (a genre pressed, Tracks / Artists / Albums) puts it
/// back there instead of moving anything (Anton 12.12).
/// One place per strip (`key`: Discovery's, the library's), kept for the session.
const phases = new Map();
/// The strips the listener has moved or pressed in this session. Until then
/// a strip keeps its chosen chip in the middle, whatever comes after its
/// first drawing: the window taking its size, the fonts, the genres read,
/// the last session's genre put back (Anton 31.12).
const moved = new Set();
/// The scroll that puts a chip in the middle of its strip.
export const chipCentre = (chipAt, chipW, stripW) => chipAt - (stripW - chipW) / 2;
/// Runs `fn` when a strip or its chosen chip takes its size, until `done()`.
function whenSized(track, on, fn, done) {
    let ro = null;
    const run = () => { fn(); if (done()) ro?.disconnect(); };
    if (typeof ResizeObserver === 'function') {
        ro = new ResizeObserver(run);
        ro.observe(track);
        if (on) ro.observe(on);
    }
    requestAnimationFrame(run);
}
export function genreCarousel(key, makers) {
    // Too few to go round: the chips as a plain line.
    if (makers.length < MIN_LOOP) {
        const row = el('div', 'ml-chips ml-ds-gplain');
        for (const make of makers) row.append(make());
        // Wider than its place: the chosen chip in the middle here too.
        const on = [...row.children].find(c => c.classList.contains('on'));
        const touch = () => moved.add(key);
        for (const t of ['pointerdown', 'wheel', 'touchstart']) row.addEventListener(t, touch, { passive: true });
        row.place = () => {
            if (!on || moved.has(key) || !row.isConnected || !row.clientWidth) return;
            row.scrollLeft = chipCentre(on.getBoundingClientRect().left - row.getBoundingClientRect().left + row.scrollLeft, on.offsetWidth, row.clientWidth);
        };
        whenSized(row, on, row.place, () => moved.has(key));
        return row;
    }
    let genrePhase = phases.get(key) ?? null;
    const keep = v => { genrePhase = v; phases.set(key, v); };
    const n = makers.length;
    const wrap = el('div', 'ml-ds-gcar');
    const track = el('div', 'ml-chips ml-ds-gtrack');
    for (let copy = 0; copy < 3; copy++) {
        for (const make of makers) {
            const c = make();
            if (copy !== 1) { c.tabIndex = -1; c.setAttribute('aria-hidden', 'true'); }
            track.append(c);
        }
    }
    // Where a chip sits in the strip's scroll (not its parent's offsets).
    const at = c => c.getBoundingClientRect().left - track.getBoundingClientRect().left + track.scrollLeft;
    // One copy's exact width: the step from a chip to the same chip of the next copy.
    const setW = () => (n && track.children[n] ? at(track.children[n]) - at(track.children[0]) : 0);
    const mid = () => at(track.children[n]) - parseFloat(getComputedStyle(track).paddingLeft || 0);
    let w = 0;
    // Kept inside the middle copy; the jump is one exact copy, so nothing moves to the eye.
    const wrapAround = () => {
        if (!w) w = setW();
        if (!w) return;
        const m = mid();
        if (track.scrollLeft < m - w / 2) track.scrollLeft += w;
        else if (track.scrollLeft > m + w / 2) track.scrollLeft -= w;
    };
    let ready = false;
    // Noted at once, not only on the scroll event (it comes a frame later,
    // after a press may already have redrawn the bar).
    const note = () => { if (!ready) return; wrapAround(); keep(track.scrollLeft - mid()); };
    track.addEventListener('scroll', note, { passive: true });
    let drag = null, coast = 0, swallowUntil = 0;
    const stop = () => { cancelAnimationFrame(coast); coast = 0; };
    const arrow = (side, dir) => {
        const b = el('button', `ml-ds-garr ${side}`);
        b.type = 'button';
        b.setAttribute('aria-label', dir < 0 ? '<' : '>');
        b.innerHTML = `<svg viewBox="0 0 12 20" aria-hidden="true"><path d="${dir < 0 ? 'M10 2 2 10l8 8' : 'M2 2l8 8-8 8'}"/></svg>`;
        b.addEventListener('click', () => {
            stop();
            // Eased by hand: a smooth scroll of the browser would fight the wrap-around.
            let left = dir * track.clientWidth * 0.6;
            const run = () => { const d = left * 0.18; if (Math.abs(left) < 0.5) return; track.scrollLeft += d; left -= d; coast = requestAnimationFrame(run); };
            coast = requestAnimationFrame(run);
        });
        return b;
    };
    wrap.append(arrow('l', -1), track, arrow('r', 1));
    // Touched: from now on it stands where the listener leaves it.
    for (const t of ['pointerdown', 'wheel', 'touchstart', 'click']) wrap.addEventListener(t, () => moved.add(key), { capture: true, passive: true });
    // A press does not focus the chip: a focused chip half under the faded
    // edge would make the browser scroll the strip to show it.
    track.addEventListener('mousedown', e => e.preventDefault());
    // Dragged with the mouse, and thrown: it runs on and slows down, as a
    // finger's swipe does (Anton 12.12). A drag is not a click.
    track.addEventListener('pointerdown', e => {
        if (e.pointerType !== 'mouse' || e.button !== 0) return;
        stop();
        drag = { x: e.clientX, last: e.clientX, t: performance.now(), v: 0, moved: false, id: e.pointerId };
    });
    track.addEventListener('pointermove', e => {
        if (!drag || e.pointerId !== drag.id) return;
        if (!drag.moved && Math.abs(e.clientX - drag.x) < 6) return;
        if (!drag.moved) { drag.moved = true; track.setPointerCapture(e.pointerId); track.classList.add('drag'); }
        const now = performance.now(), dx = e.clientX - drag.last;
        track.scrollLeft -= dx;
        drag.v = 0.7 * (-dx / Math.max(1, now - drag.t)) + 0.3 * drag.v;
        drag.last = e.clientX; drag.t = now;
    });
    const drop = e => {
        if (!drag || e.pointerId !== drag.id) return;
        const d = drag; drag = null;
        track.classList.remove('drag');
        if (!d.moved) return;
        swallowUntil = performance.now() + 250;
        let v = performance.now() - d.t > 80 ? 0 : d.v * 16;   // px a frame
        const run = () => { if (Math.abs(v) < 0.3) return; track.scrollLeft += v; v *= 0.94; coast = requestAnimationFrame(run); };
        coast = requestAnimationFrame(run);
    };
    track.addEventListener('pointerup', drop);
    track.addEventListener('pointercancel', drop);
    // The click that ends a drag does not press a genre.
    track.addEventListener('click', e => {
        if (performance.now() < swallowUntil) { e.stopPropagation(); e.preventDefault(); return; }
        stop();
        note();   // a genre pressed: where the strip stands now is where the redrawn one stands
    }, { capture: true });
    track.addEventListener('wheel', e => {
        const d = Math.abs(e.deltaX) > Math.abs(e.deltaY) ? e.deltaX : e.deltaY;
        if (!d) return;
        e.preventDefault();
        stop();
        track.scrollLeft += d;
    }, { passive: false });
    // Once laid out (before it is painted, so the strip never shows at a
    // wrong place for a frame): the chosen chip in the middle, again at each
    // new size, until the strip is touched; then where the listener left it.
    const on = [...track.children].slice(n, 2 * n).find(c => c.classList.contains('on'));
    let placed = false;
    const place = () => {
        if (!track.isConnected || !track.clientWidth) return;
        const mine = moved.has(key);
        if (placed && mine) return;
        placed = true;
        w = setW();
        if (mine && genrePhase != null && w) {
            const ph = ((genrePhase % w) + w) % w;
            track.scrollLeft = mid() + (ph > w / 2 ? ph - w : ph);
        } else {
            // None chosen: the strip from its start.
            track.scrollLeft = on ? chipCentre(at(on), on.offsetWidth, track.clientWidth) : mid();
        }
        ready = true;
        keep(track.scrollLeft - mid());
    };
    whenSized(track, on, place, () => placed && moved.has(key));
    wrap.place = place;   // the bar calls it once the strip is in the page
    return wrap;
}
