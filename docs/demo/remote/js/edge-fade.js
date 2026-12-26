// Lists of tracks fade at an edge with more to scroll to (Anton 12.12),
// as the genre strip does at its sides: a row is not cut off hard at the
// bottom (or the top once scrolled), and none fades at the list's own end.
// One place for the app and the remote: every list matching LISTS, now or
// later, gets .edge-fade and the classes fade-top / fade-bot as it scrolls.

// The top lists (Recently added, Most played), Duplicates, Conversions and Organizer too (Anton 12.12).
const LISTS = '.ml-scroll, .ml-ds-list, .ml-fq-rows, .ml-tp-list, .ml-dp-list, .ml-og-list, .ml-cv-list';
const seen = new WeakSet();

function mark(el) {
    const more = el.scrollHeight - el.clientHeight;
    el.classList.toggle('fade-top', more > 1 && el.scrollTop > 1);
    el.classList.toggle('fade-bot', more > 1 && el.scrollTop < more - 1);
}

const sized = typeof ResizeObserver === 'function' ? new ResizeObserver(es => { for (const e of es) mark(e.target); }) : null;
// Rows added or taken away change the height without a resize of the list.
const filled = new MutationObserver(ms => { for (const m of ms) if (seen.has(m.target)) mark(m.target); });

export function edgeFade(el) {
    if (!el || seen.has(el)) return;
    seen.add(el);
    el.classList.add('edge-fade');
    el.addEventListener('scroll', () => mark(el), { passive: true });
    sized?.observe(el);
    filled.observe(el, { childList: true });
    requestAnimationFrame(() => mark(el));
}

function scan(root) {
    if (root.matches?.(LISTS)) edgeFade(root);
    root.querySelectorAll?.(LISTS).forEach(edgeFade);
}

if (typeof document !== 'undefined' && document.body) {
    scan(document.body);
    new MutationObserver(ms => {
        for (const m of ms) for (const n of m.addedNodes) if (n.nodeType === 1) scan(n);
    }).observe(document.body, { childList: true, subtree: true });
}
