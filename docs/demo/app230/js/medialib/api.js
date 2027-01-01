// ══════════════════════════════════════════════════════════════════════
// The media library's backend and its news: one command (`lib_call`) takes
// the library's own command names, as the streamer's remote sends them; the
// scan's status is asked here once for every view on the page, and what one
// view changes (the section, the music folders) is told to the others, so
// the landscape's side and centre stay in step.
// ══════════════════════════════════════════════════════════════════════

/// A library command: `lib_albums`, `lib_album {id}`, `lib_browse {path}`…
import { t as tr } from '../i18n.js';

export function lib(cmd, args = {}) {
    const invoke = window.__TAURI__?.core?.invoke;
    if (!invoke) return Promise.reject(new Error(tr('lib2.api.needsApp')));
    return invoke('lib_call', { cmd, args });
}

const subs = new Set();

/// Fires `fn(event)` on the library's news: { type: 'section', section,
/// layout } when a view changes its section, { type: 'status', status } on
/// each scan status, { type: 'roots' } when the music folders change,
/// { type: 'album', id } when an album page opens. Returns the unsubscribe.
export function onMediaLibrary(fn) {
    subs.add(fn);
    return () => subs.delete(fn);
}

/// Tells every listener.
export function emit(ev) {
    for (const fn of [...subs]) {
        try { fn(ev); } catch (e) { console.warn('media library listener', e); }
    }
}

// ── the scan's status, asked for all ────────────────────────────────────
let status = null;
let watchers = 0;
let timer = 0;
let asking = false;

export const libStatus = () => status;

async function tick() {
    clearTimeout(timer);
    timer = 0;
    if (!watchers || asking) return;
    asking = true;
    // Idle, still asked often enough that a track come in shows in the
    // lists within seconds (a download, from the app or the remote).
    let next = 8000;
    try {
        const was = status;
        status = await lib('lib_status');
        emit({ type: 'status', status, was });
        if (status.scanning) next = 1500;
    } catch (_) {
        next = 5000;
    } finally {
        asking = false;
    }
    if (watchers && !timer) timer = setTimeout(tick, next);
}

/// Keeps the status coming while a view is on the page; the returned
/// function lets it go.
export function watchStatus() {
    watchers++;
    if (watchers === 1) tick();
    else if (status) queueMicrotask(() => emit({ type: 'status', status, was: status }));
    return () => {
        watchers = Math.max(0, watchers - 1);
        if (!watchers) { clearTimeout(timer); timer = 0; }
    };
}

/// The status asked again now: after a folder is added or removed, a rescan.
export function statusNow() {
    if (watchers) tick();
}

// ── the music folders ───────────────────────────────────────────────────

/// The system's folder picker, then the folder joins the library (its scan
/// starts). Resolves to the path, or null when nothing was chosen.
export async function addFolder() {
    // The streamer's remote: no system picker; the browser walks the
    // streamer's folders by name instead (view.js pickView).
    if (window.__AURA_REMOTE__) { emit({ type: 'pick' }); return null; }
    const open = window.__TAURI__?.dialog?.open;
    if (!open) throw new Error(tr('lib2.api.noPicker'));
    const picked = await open({ directory: true, multiple: false, title: tr('lib2.api.addFolder') });
    const path = Array.isArray(picked) ? picked[0] : picked;
    if (!path) return null;
    await lib('lib_add_root', { path });
    emit({ type: 'roots' });
    statusNow();
    return path;
}

/// A music folder leaves the library (its files stay where they are).
export async function removeFolder(path) {
    await lib('lib_remove_root', { path });
    emit({ type: 'roots' });
    statusNow();
}

/// The music folders read again.
export async function rescan() {
    await lib('lib_rescan');
    statusNow();
}

/// The folders read again for files just come in (a download): once the
/// scan is over, every view shows what is new — { type: 'changed' } — not
/// waiting on a count to change (Anton 12.12: Recently Added stayed as it was).
export async function rescanFor(waitMs = 60000) {
    await lib('lib_rescan');
    const end = Date.now() + waitMs;
    await new Promise(r => setTimeout(r, 300));
    while (Date.now() < end) {
        let s = null;
        try { s = await lib('lib_status'); } catch (_) { break; }
        if (!s?.scanning) break;
        await new Promise(r => setTimeout(r, 700));
    }
    statusNow();
    emit({ type: 'changed' });
}
