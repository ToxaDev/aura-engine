// ══════════════════════════════════════════════════════════════════════
// The library's menu: what can be done with an album or a track, by the
// right button or the row's "more" button. One at a time; a press outside,
// Escape, a scroll outside it or the window losing focus shuts it; a long
// menu scrolls in itself (Anton 13.12: the wheel used to shut it).
//
// Items: { text, tap, cls?, hint?, tip? } | { text, sub: [items] } (a row
// that opens its own menu beside it: the playlists) | { sep: true } |
// { group: 'words' }.
// ══════════════════════════════════════════════════════════════════════

let open = null;

export function closeMenu() {
    if (!open) return;
    const { box, off } = open;
    open = null;
    off();
    box.remove();
    closeSub();
}

let subBox = null;
function closeSub() {
    subBox?.box.remove();
    subBox?.row.classList.remove('open');
    if (subBox?.main) subBox.main.style.visibility = '';
    subBox = null;
}

/// A phone, or a window too narrow for two menus side by side: the
/// submenu takes the menu's place, a Back row on top (the remote).
const inPlace = () => window.innerWidth < 640 || !!window.matchMedia?.('(pointer: coarse)').matches;

/// Fills a menu box with its rows.
function fill(box, items) {
    for (const it of items) {
        if (!it) continue;
        if (it.sep) { box.append(Object.assign(document.createElement('div'), { className: 'ml-menu-sep' })); continue; }
        if (it.group != null) { box.append(Object.assign(document.createElement('div'), { className: 'ml-menu-group', textContent: it.group })); continue; }
        const b = document.createElement('button');
        b.type = 'button';
        b.className = `ml-menu-row ${it.sub ? 'has-sub' : ''} ${it.cls || ''}`.replace(/\s+/g, ' ').trim();
        b.setAttribute('role', 'menuitem');
        const t = document.createElement('span');
        t.textContent = it.text;
        b.append(t);
        if (it.hint) b.append(Object.assign(document.createElement('i'), { textContent: it.hint }));
        if (it.sub) b.append(Object.assign(document.createElement('b'), { className: 'ml-menu-arrow', textContent: '\u203A' }));
        if (it.tip) b.title = it.tip;
        if (it.sub) {
            const show = () => openSub(b, it.sub);
            b.addEventListener('click', e => { e.stopPropagation(); show(); });
            b.addEventListener('mouseenter', () => { if (!inPlace()) show(); });
        } else {
            // A plain row of the main menu shuts a submenu open beside it.
            b.addEventListener('mouseenter', () => { if (subBox && !subBox.main && box === open?.box) closeSub(); });
            b.addEventListener('click', e => { e.stopPropagation(); closeMenu(); it.tap?.(); });
        }
        box.append(b);
    }
}

/// The submenu of a row, beside it: right of the menu, or left where the
/// window ends; it scrolls in itself when long.
function openSub(row, items) {
    if (subBox?.row === row) return;
    closeSub();
    const box = document.createElement('div');
    box.className = 'ml-menu ml-submenu';
    box.setAttribute('role', 'menu');
    const main = row.closest('.ml-menu');
    const m = main.getBoundingClientRect();
    if (inPlace()) {
        const back = document.createElement('button');
        back.type = 'button';
        back.className = 'ml-menu-row dim ml-menu-back';
        back.textContent = `\u2039 ${row.querySelector('span')?.textContent || ''}`;
        back.addEventListener('click', e => { e.stopPropagation(); closeSub(); });
        box.append(back, Object.assign(document.createElement('div'), { className: 'ml-menu-sep' }));
        fill(box, items);
        document.body.append(box);
        box.style.minWidth = m.width + 'px';
        const p = menuPlace(m.left, m.top, box.offsetWidth, box.offsetHeight, window.innerWidth, window.innerHeight);
        box.style.left = p.left + 'px';
        box.style.top = p.top + 'px';
        main.style.visibility = 'hidden';
        row.classList.add('open');
        subBox = { box, row, main };
        return;
    }
    fill(box, items);
    document.body.append(box);
    const r = row.getBoundingClientRect();
    const w = box.offsetWidth, h = box.offsetHeight;
    let left = m.right + 2;
    if (left + w > window.innerWidth - 6) left = Math.max(6, m.left - w - 2);
    // Its top level with the row, moved up only as far as the window's
    // bottom asks: the row stays beside it, a straight move of the mouse
    // away (Anton 14.12: a long list went up above the row).
    const top = Math.round(Math.max(6, Math.min(r.top - 5, window.innerHeight - 6 - h)));
    box.style.left = left + 'px';
    box.style.top = top + 'px';
    row.classList.add('open');
    subBox = { box, row };
}

/// Where a box of w × h goes for the point (x, y) in a window of vw × vh:
/// down and right of the point, turned back where it would leave the window.
export function menuPlace(x, y, w, h, vw, vh, margin = 6) {
    let left = x, top = y;
    if (left + w > vw - margin) left = Math.max(margin, x - w);
    if (top + h > vh - margin) top = Math.max(margin, Math.min(y - h, vh - margin - h));
    if (top < margin) top = margin;
    return { left: Math.round(left), top: Math.round(top) };
}

/// Opens the menu at a point ({ x, y }) or under an element.
export function openMenu(at, items) {
    closeMenu();
    const box = document.createElement('div');
    box.className = 'ml-menu';
    box.setAttribute('role', 'menu');
    fill(box, items);
    document.body.append(box);
    let x, y;
    if (at instanceof Element) {
        const r = at.getBoundingClientRect();
        x = r.left; y = r.bottom + 4;
    } else { x = at.x; y = at.y; }
    const p = menuPlace(x, y, box.offsetWidth, box.offsetHeight, window.innerWidth, window.innerHeight);
    box.style.left = p.left + 'px';
    box.style.top = p.top + 'px';

    const inside = e => box.contains(e.target) || !!subBox?.box.contains(e.target);
    const down = e => { if (!inside(e)) closeMenu(); };
    const key = e => { if (e.key === 'Escape') { e.stopPropagation(); closeMenu(); } };
    const gone = () => closeMenu();
    const wheel = e => { if (!inside(e)) closeMenu(); };
    // After this press is over: the press that opens it is not one outside.
    const t = setTimeout(() => {
        document.addEventListener('mousedown', down, true);
        document.addEventListener('wheel', wheel, { capture: true, passive: true });
    }, 0);
    document.addEventListener('keydown', key, true);
    window.addEventListener('blur', gone);
    window.addEventListener('resize', gone);
    open = {
        box,
        off() {
            clearTimeout(t);
            document.removeEventListener('mousedown', down, true);
            document.removeEventListener('wheel', wheel, { capture: true });
            document.removeEventListener('keydown', key, true);
            window.removeEventListener('blur', gone);
            window.removeEventListener('resize', gone);
        },
    };
    return box;
}
