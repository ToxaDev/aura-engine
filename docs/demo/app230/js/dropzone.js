
import { state } from './state.js';
import { startConversion } from './converter.js';
import { chainBadgesHtml, DSP_CHAIN } from './dsprack.js';
import { withStage, rackSig, entrySig, convertedFile, convertedWith, resolveStamps, FROM_CONTROLS, cueForcesLive, liveReason, initLibrary, pushConvRecord, refreshDropdown, getSavedConvsForPath, getSavedStaleForPath, playingPlaylist, switchPlaylist, getActivePl } from './library.js';
import { ICON_CONVERT, ICON_M } from './icons.js';
import {
    mKey, isMActive, getMSettings, toggleMEntry, setM, getM,
    snapToConvertOverride,
} from './memory.js';
import { batchReset, speedTag } from './batchstats.js';
import { convertAllView } from './convertall.js';
import { initConvFmt, renderConvFmt } from './convfmt-bar.js';
import { initListDrag } from './list-drag.js';
import { cameThrough, zoneClickBrowses } from './zone-click.js';
import { createFollow } from './medialib/follow.js';
import { glideMs, easeInOut } from './glide.js';
import { notePick } from './medialib/play-turn.js';
import { rowsAt, gapSlot, edgeAt, edgePacer, maxScroll, rowsInHeight, scrollAfterDrop, EDGE_BAND } from './list-geom.js';
import { confirmAt } from './confirm-pop.js';
import { t as tr } from './i18n.js';
import { splitAdds, resolveAdds, sourceCandidates } from './medialib/versions-core.js';
import { markedExternal, extTip, onRoots, EXT_TEXT } from './medialib/external.js';

const { invoke } = window.__TAURI__.core;

// ══════════════════════════════════════════════════════════════════════
// The list under the rack.
//
// One list for everything: a file dropped here is listened to, converted,
// or both, from its own row — ▶ plays it through the chain the rack shows,
// C writes it with that chain. Dropping only adds; nothing starts on its
// own, because a list that converts on drop cannot be used to listen.
//
// A row is an entry of `state.list`. Conversion keeps its own model — the
// batch the backend is running (`convFileQueue`, indexed like the backend's
// queue) and what waits for the next one (`convNextQueue`) — and each row is
// linked to the record that converts it, and stays linked after the batch
// ends, so the row keeps saying how it went.
//
// A finished conversion record lives on entry.convs. When a row's convs
// contain a record whose sig matches rackSig() (the current rack), the
// converted file is on disk: the row shows ✓ and the C button is gone —
// ▶ plays the file from disk with no processing (live while Cue Consistency,
// which no file holds, is on: library.js cueForcesLive).
//
// The player is not imported here: player.js fills in `listHooks`, so this
// file works (as a converter list) even if the player failed to start.
// ══════════════════════════════════════════════════════════════════════

const AUDIO_EXT = ['wav', 'flac', 'mp3', 'ogg', 'oga', 'opus', 'aac', 'm4a', 'dsf', 'dff'];
/// The audio files among dropped paths (anything else the list does not take).
const audioPaths = paths => (paths || []).filter(f => AUDIO_EXT.includes(String(f).split('.').pop().toLowerCase()));
const isSheet = f => /\.cue$/i.test(String(f));
/// A CUE sheet among the paths gives way to its tracks (each a piece of the
/// one file it cuts: a vinyl side, a whole CD).
export async function withSheets(paths) {
    if (!(paths || []).some(isSheet)) return paths || [];
    const out = [];
    for (const p of paths) {
        if (!isSheet(p)) { out.push(p); continue; }
        try { out.push(...(await invoke('player_cue_tracks', { path: p }) || [])); } catch (_) {}
    }
    return out;
}

export const listHooks = {
    /** entries were added to the list */
    added: null,
    /** entries were added to the playlist `id` that plays while another one
     *  is shown (library.js insertSaved): the player takes them */
    addedTo: null,
    /** an entry left the list */
    removed: null,
    /** the list is in a new order (a row was dragged): the whole list */
    moved: null,
    /** play this entry (or the first one, when null) */
    play: null,
    /** { id, state } of what the player holds right now */
    nowPlaying: () => ({ id: null, state: 'stopped' }),
    /** Array<{id, path|null}> — rendered map for player_set_settings */
    rendered: null,
    /** called when the rendered map changes */
    renderedChanged: null,
    /** M button toggled on this entry */
    memoryToggle: null,
};

const baseName = p => p.split('\\').pop().split('/').pop();
const esc = s => String(s).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');

export function syncEmptyState() {
    document.getElementById('dzEmpty')?.classList.toggle('hidden', state.list.length > 0);
    updateListHead();
}
window._dzSyncEmpty = syncEmptyState;

// ── conversion records ───────────────────────────────────────────────

const inQueues = c => !!c && (state.convFileQueue.includes(c) || state.convNextQueue.includes(c));

/** Is this record still going to change — waiting, or being converted? */
export function convLive(c) {
    if (!inQueues(c) || c.dismissed) return false;
    return c.batch === 'next' || c.status === 'pending' || c.status === 'active';
}

/// Tie every conversion record that has no row yet to the row of its file.
/// A batch is started from paths, so its records arrive without a link; the
/// row they belong to is the one with that path whose own record is no
/// longer live (a record of the next queue is not live once that queue has
/// become the batch).
function linkConversions() {
    for (const f of [...state.convFileQueue, ...state.convNextQueue]) {
        if (f.listId != null) continue;
        const e = state.list.find(x => x.path === f.path && x.conv !== f && !convLive(x.conv));
        if (e) { e.conv = f; f.listId = e.id; }
        // Capture the rack and signature in the same tick startConversion read them.
        // For M batches, startConversion pre-computed f.mSig from the override so
        // the rack DOM (intentionally unchanged for M3) is not captured as the sig.
        if (f.batch !== 'next' && !f.rack) {
            f.rack = DSP_CHAIN.filter(id => !!document.getElementById(id)?.checked);
            f.sig = withStage(f.mSig ?? rackSig(FROM_CONTROLS), f.path);
        }
    }
}

/// When a conversion record becomes done with an output path, push it into
/// the entry's convs list (via library.js) so it survives a restart.
/// _convPushed is set only after a successful push so that a record which
/// completes while the playlist is being switched can be retried on the next
/// render cycle (switchPlaylist calls _render before replacing state.list).
function processCompletedConversions() {
    for (const f of state.convFileQueue) {
        if (f.status === 'done' && f.outPath && f.listId != null && !f._convPushed) {
            const entry = state.list.find(e => e.id === f.listId);
            if (entry) {
                f._convPushed = true;
                pushConvRecord(entry, f);
            }
        }
    }
}

// ── adding, converting, removing ─────────────────────────────────────

/// Add audio files to the list. Only for user-initiated file additions (drops,
/// file-picker). The restore and playlist-switch paths go through library.js's
/// own _addFiles wrapper, not here.
export function addFiles(paths, at = null) {
    // The list holds originals: a converted file among the paths gives way
    // to its original (found behind, addOriginalsOf), and gets no row.
    const { plain, renders } = splitAdds(audioPaths(paths));
    if (renders.length) addOriginalsOf(renders, at);
    return addRows(plain, at);
}

/// Dropped paths as a playlist that is not shown takes them: a sheet's
/// tracks, audio files only, a converted file's original in its place.
export async function rowPaths(paths) {
    const { plain, renders } = splitAdds(audioPaths(await withSheets(paths)));
    if (!renders.length) return plain;
    const low = x => String(x).toLowerCase();
    const cands = renders.flatMap(sourceCandidates);
    let ex = [];
    try { ex = await invoke('player_paths_exist', { paths: cands }); } catch (_) {}
    const there = new Set(cands.filter((_, i) => ex?.[i] === true).map(low));
    return [...plain, ...resolveAdds(renders, c => there.has(low(c))).add];
}

/// The originals of converted files that were dropped or picked, added in
/// their place: each one's original where it is on disk and not in the list
/// yet; a version with no original (made elsewhere) is added as the file it
/// is. The note says what happened to the versions.
async function addOriginalsOf(renders, at) {
    const low = x => String(x).toLowerCase();
    const cands = renders.flatMap(sourceCandidates);
    let ex = [];
    try { ex = await invoke('player_paths_exist', { paths: cands }); } catch (_) {}
    const there = new Set(cands.filter((_, i) => ex?.[i] === true).map(low));
    const { add, swapped } = resolveAdds(renders, c => there.has(low(c)));
    const have = new Set(state.list.map(e => low(e.path)));
    const fresh = add.filter(x => !have.has(low(x)));
    if (fresh.length) addRows(fresh, at != null && at <= state.list.length ? at : null);
    if (swapped) {
        const text = tr('queue.swapped', { count: swapped });
        import('./medialib/api.js').then(m => m.emit({ type: 'toast', text })).catch(() => {});
    }
}

function addRows(files, at = null) {
    if (files.length === 0) return [];
    const entries = files.map(p => ({
        id: state.listSeq++, path: p, name: baseName(p),
        trackId: null, info: null, conv: null,
        // Carry over any saved conversion records for this path so the row
        // shows ✓ immediately when the file was already converted before.
        convs: getSavedConvsForPath(p),
        // Older renders of it (no ✓; the row says why).
        stale: getSavedStaleForPath(p),
        unreadable: null,
        fresh: true, // cleared after the highlight animation
    }));
    // Dropped over the list: where the pointer was (the player's queue takes
    // the list's order once the files are in it, player.js onAdded).
    if (at != null && at >= 0 && at < state.list.length) state.list.splice(at, 0, ...entries);
    else state.list.push(...entries);
    renderFileQueue();
    listHooks.added?.(entries);
    // Dropped where the pointer put them: they fill the gap they were dropped
    // into and the rows above it stay, so the view stays too (Anton 1.10: the
    // file is where it was dropped). Added any other way: at the end, shown.
    if (at != null) revolverHold(state.list.indexOf(entries[0]), entries.length);
    else scrollToNewEntries(entries);
    return entries;
}

/// In the session's log, what a Convert press found for its row: whether a
/// render with these settings was already recorded (and why it did not
/// count), so a track converted again can be told apart (Anton 14.12).
function noteConvertPress(entry) {
    const sig = entrySig(entry);
    const convs = entry.convs || [];
    const match = convs.findLast(c => c.sig === sig);
    const stale = (entry.stale || []).find(c => c.sig === sig);
    const message = `pressed for ${entry.name || entry.path}: ${convs.length} render(s) recorded, `
        + (match ? `one with these settings (${String(match.out).split(/[\\/]/).pop()})`
            : stale ? `the one with these settings is not current (${stale.tip || 'stale'})`
            : 'none with these settings') + (isMActive(entry) ? ', M on' : '')
        + `; settings ${sig}` + (convs.length ? `; recorded ${convs.map(c => c.sig).join(' | ')}` : '');
    window.__TAURI__?.core?.invoke('player_ui_log', { level: 'convert', message }).catch(() => {});
}

/// Rows whose Convert is being started (the stamps asked, the batch's
/// checks): a second press meanwhile makes nothing (it would convert twice).
const pressing = new Set();
/// A row that may be converted now: no conversion of it runs, waits or starts.
const idle = e => !convLive(e.conv) && !pressing.has(e.id);
/// The rows' ids marked as starting while `run` goes.
async function whileStarting(rows, run) {
    for (const e of rows) pressing.add(e.id);
    try { return await run(); } finally { for (const e of rows) pressing.delete(e.id); }
}

/// A row's own C (and the foot's Convert): an M entry converts with its
/// remembered settings (M3), any other with the rack. A row converted with
/// these settings already (a version the engine knows by its stamp, not
/// asked yet) is not made again.
export async function convertEntry(entry) {
    if (!idle(entry)) return;
    noteConvertPress(entry);
    let made = false;
    await whileStarting([entry], async () => {
        await resolveStamps([entry]);
        made = !!convertedWith(entry, entrySig(entry));
    });
    if (made) { renderFileQueue(); return; }
    if (isMActive(entry) && getMSettings(entry)) return convertEntryM(entry);
    return convertEntries([entry]);
}

/// Convert these rows with what the rack says now. While a batch runs they
/// wait for the next one, as files dropped mid-batch always have.
let starting = false;

export async function convertEntries(entries) {
    const todo = entries.filter(idle);
    if (todo.length === 0) return;
    if (state.convIsConverting || starting) {
        for (const e of todo) {
            const f = { path: e.path, name: e.name, status: 'queued', batch: 'next', listId: e.id };
            state.convNextQueue.push(f);
            e.conv = f;
        }
        renderFileQueue();
        return;
    }
    batchReset();
    starting = true;
    try {
        await whileStarting(todo, () => startConversion(todo.map(e => e.path)));
    } finally {
        starting = false;
    }
    if (!state.convIsConverting && state.convNextQueue.length) state.convNextQueue = [];
    renderFileQueue();
}

/// Convert one entry using its M settings (or the current rack if no M
/// settings). Never touches the rack DOM (M3 rule).
async function convertEntryM(entry) {
    const snap = getMSettings(entry);
    const mOverride = snap ? snapToConvertOverride(snap) : null;
    const todo = [entry].filter(idle);
    if (todo.length === 0) return;
    if (state.convIsConverting || starting) {
        // Already running — queue for next batch WITH this track's own M
        // settings (mOverride carried on the record so resetConverterUI can
        // group the next-queue by sig and pass the correct override).
        for (const e of todo) {
            const f = { path: e.path, name: e.name, status: 'queued', batch: 'next', listId: e.id, mOverride };
            state.convNextQueue.push(f);
            e.conv = f;
        }
        renderFileQueue();
        return;
    }
    batchReset();
    starting = true;
    try {
        await whileStarting(todo, () => startConversion(todo.map(e => e.path), mOverride));
    } finally {
        starting = false;
    }
    if (!state.convIsConverting && state.convNextQueue.length) state.convNextQueue = [];
    renderFileQueue();
}

/// Convert all entries, grouping M tracks by their settings signature so each
/// group uses its own remembered settings (M3). The rack DOM never changes.
/// While a batch runs they wait for the next one. (The Library's Convert
/// takes this too: a track with its memory on is made with its own
/// settings, the ones its ✓ asks for.)
export const convertRows = todo => convertAllM(todo.filter(idle));
async function convertAllM(todo) {
    if (todo.length === 0) return;

    // Partition into non-M entries and M groups (keyed by settings sig).
    const nonM = [];
    const mGroups = new Map();   // sig → { entries: [], snap: snapshot }

    for (const e of todo) {
        if (!isMActive(e)) {
            nonM.push(e);
            continue;
        }
        const snap = getMSettings(e);
        if (!snap) { nonM.push(e); continue; }
        const sig = JSON.stringify(snap);
        if (!mGroups.has(sig)) mGroups.set(sig, { entries: [], snap });
        mGroups.get(sig).entries.push(e);
    }

    // Build the execution list: non-M first, then each M group.
    const groups = [];
    if (nonM.length > 0) groups.push({ entries: nonM, mOverride: null });
    for (const { entries, snap } of mGroups.values()) {
        groups.push({ entries, mOverride: snapToConvertOverride(snap) });
    }

    if (groups.length === 0) return;

    // The first group starts immediately; remaining groups feed convMPendingGroups
    // so resetConverterUI runs them sequentially after the batch ends.
    const liveTodo = groups[0].entries.filter(idle);
    if (liveTodo.length === 0 && groups.length === 1) return;

    // Queue remaining groups before starting the first so they are ready when
    // the batch's resetConverterUI fires.
    for (let i = 1; i < groups.length; i++) {
        const g = groups[i];
        const livePaths = g.entries.filter(idle).map(e => e.path);
        if (livePaths.length > 0) {
            state.convMPendingGroups.push({ paths: livePaths, mOverride: g.mOverride });
        }
    }

    if (liveTodo.length === 0) return;

    if (state.convIsConverting || starting) {
        // A batch is already running — queue the first group as next.
        // Store the group's mOverride on each record so resetConverterUI can
        // pass it to startConversion (Fix: was previously lost, causing M tracks
        // in the first group to convert with rack settings instead of M settings).
        for (const e of liveTodo) {
            const f = {
                path: e.path, name: e.name, status: 'queued', batch: 'next',
                listId: e.id, mOverride: groups[0].mOverride,
            };
            state.convNextQueue.push(f);
            e.conv = f;
        }
        renderFileQueue();
        return;
    }
    batchReset();
    starting = true;
    try {
        await whileStarting(liveTodo, () => startConversion(liveTodo.map(e => e.path), groups[0].mOverride));
    } finally {
        starting = false;
    }
    if (!state.convIsConverting && state.convNextQueue.length) state.convNextQueue = [];
    renderFileQueue();
}

/// Cancel the running batch and what waits for the next one (the Hold to
/// Cancel strip, the Convert all button's hold). Its rows say so at once;
/// the backend finishes the stage it is in and stops, and until it has
/// (the poll sees its batch thread end) the page stays converting: a C
/// pressed meanwhile waits as "→ next" and starts right after.
export async function cancelBatch() {
    if (!state.convIsConverting) return;
    state.convCancelRequested = true;
    state.dzClickSuppressed = true;
    setTimeout(() => { state.dzClickSuppressed = false; }, 600);
    state.convNextQueue = [];
    state.convMPendingGroups = [];
    state.convFileQueue.forEach(f => {
        if (!f.dismissed && f.status !== 'done' && f.status !== 'error') {
            f.status = 'cancelled'; f.dismissed = true;
            f.filePct = 0; // no progress left on a cancelled row
        }
    });
    renderFileQueue();
    const strip = document.getElementById('dzCancelBtn');
    if (strip) strip.style.display = 'none';
    try { await invoke('cancel_conversion'); } catch (_) {}
}

/// Cancels the conversion of the source `path` (the library's Conversions
/// page, Anton 14.12): one waiting leaves the queue, one running stops and
/// its unfinished file goes. False when none runs or waits.
export async function cancelConversionOf(path) {
    const k = String(path || '').toLowerCase();
    const same = c => convLive(c) && !c.dismissed && String(c.path || '').toLowerCase() === k;
    const n = state.convNextQueue.findIndex(same);
    if (n >= 0) {
        state.convNextQueue.splice(n, 1);
        renderFileQueue();
        return true;
    }
    const i = state.convFileQueue.findIndex(same);
    if (i < 0) return false;
    const c = state.convFileQueue[i];
    c.dismissed = true;
    c.status = 'cancelled';
    c.filePct = 0;
    renderFileQueue();
    try { await invoke('cancel_file', { idx: i }); } catch (_) {}
    return true;
}

/// Take a row off the list. A conversion it is part of is cancelled.
export async function removeEntry(id) {
    const i = state.list.findIndex(e => e.id === id);
    if (i < 0) return;
    const e = state.list[i];
    const c = e.conv;
    if (convLive(c)) {
        if (c.batch === 'next') {
            state.convNextQueue.splice(state.convNextQueue.indexOf(c), 1);
        } else {
            c.dismissed = true;
            try { await invoke('cancel_file', { idx: state.convFileQueue.indexOf(c) }); } catch (_) {}
        }
    }
    state.list.splice(i, 1);
    listHooks.removed?.(e);
    renderFileQueue();
}

/// A row dragged to `toIndex`: the list in its new order, the player's queue
/// and the playlist after it.
export function moveEntry(id, toIndex) {
    const from = state.list.findIndex(e => e.id === id);
    if (from < 0) return;
    const to = Math.max(0, Math.min(state.list.length - 1, toIndex));
    if (to === from) return;
    const [e] = state.list.splice(from, 1);
    state.list.splice(to, 0, e);
    renderFileQueue();
    listHooks.moved?.(state.list);
}

/// Empty the list, except rows whose conversion is still running or waiting.
export function clearList() {
    const gone = state.list.filter(e => !convLive(e.conv));
    state.list = state.list.filter(e => convLive(e.conv));
    gone.forEach(e => listHooks.removed?.(e));
    // Pending M groups refer to entries that are now gone; clear them so
    // resetConverterUI does not start a batch for a list the user already cleared.
    state.convMPendingGroups = [];
    renderFileQueue();
}

/// The drop gap's own slot at the list's end while files from outside hover
/// (dropGap): the list scrolls that one slot further.
let dropTail = 0;

/// Other places that take files from outside (the Library's open playlist,
/// medialib/playlist-drag.js): { over(pt), hover(pt, now, still), leave(),
/// drop(paths) }. Returns what takes it away again.
const dropTargets = new Set();
export function addDropTarget(t) {
    dropTargets.add(t);
    return () => { t.leave(); dropTargets.delete(t); };
}

/// Whether `path` is a folder (the folder picker's own command lists one,
/// and fails on a file).
const isFolder = path => invoke('lib_call', { cmd: 'lib_pick', args: { path } }).then(() => true, () => false);

/// The gap in the list for files dragged in from outside. While they hover,
/// the rows part in the slot under the pointer — asked of the backend once a
/// frame: the page sees no pointer events then — and at the list's top or
/// bottom edge the list scrolls (list-geom.js), with one slot more at its end
/// so the gap can open under the last row (Anton 1.10). `stop(true)` returns
/// the row index the drop goes to (null: not over the list) and leaves the
/// rows parted for the new rows to fill; `stop(false)` closes the gap;
/// `finish()` puts back whatever is left once the files are in.
function dropGap() {
    const list = () => document.getElementById('fileQueue');
    const ASK_EVERY_MS = 30;       // the pointer asked this often; the gap is placed every frame
    const POINTER_GRACE_MS = 400;  // a drop or a cancel on its way comes within this
    let on = false, raf = 0, asking = null, askedAt = 0, pt = null, at = null;
    let pace = null, geo = null, tail = null, graceTimer = 0;
    // Folders alone: only the targets take them, the list does not.
    let queueToo = true;
    /// The target under the pointer; the gaps of the others close.
    const aim = (now, still = false) => {
        let hit = null;
        for (const t of dropTargets) {
            if (!hit && pt && t.over(pt)) { hit = t; t.hover(pt, now, still); } else t.leave();
        }
        return hit;
    };

    // The pointer in the page (__auraPinCursor: a point the rw checks pin —
    // they cannot drag from Explorer, nor move the real pointer). One question
    // at a time; the next one goes once the answer is in.
    const ask = () => {
        if (!asking) {
            asking = (async () => {
                try { pt = window.__auraPinCursor || await invoke('ui_cursor_client'); }
                catch (_) { pt = null; }   // an older backend: the drop goes to the end
            })().finally(() => { asking = null; });
        }
        return asking;
    };

    /// Over the list, or over its head just above it or the window's edge under
    /// it, where a hand going for the top or the end overshoots: there the gap
    /// keeps to the view's edge. Anywhere else the drop goes to the end — and
    /// so under whatever lies over the list (the full screen view, a dialog):
    /// what is under the pointer must be the list, its head or the bare panel.
    const over = ([x, y]) => {
        const zone = document.getElementById('dropZone');
        const head = document.getElementById('plListHead');
        const zr = zone?.getBoundingClientRect();
        if (!zr || x < zr.left || x > zr.right) return false;
        const top = Math.min(zr.top, head?.getBoundingClientRect().top ?? zr.top);
        if (y < top || y > Math.max(zr.bottom, window.innerHeight)) return false;
        const hit = document.elementFromPoint(x, Math.min(y, window.innerHeight - 1));
        return !!hit && (zone.contains(hit) || !!head?.contains(hit) || hit === zone.parentElement
            || hit === document.body || hit === document.documentElement);
    };

    /// The gap's slot for the pointer now (for the list scrolled to `top`);
    /// with `scroll`, a row further when the pointer waits at an edge.
    const target = (el, now, scroll, top = el.scrollTop) => {
        if (!pt || !queueToo || !over(pt)) { pace(now, 0); return null; }
        const h = el.clientHeight;
        const y = pt[1] - el.getBoundingClientRect().top - el.clientTop;
        if (scroll) {
            const edge = edgeAt(y, h, EDGE_BAND * geo.step);
            const dir = pace(now, edge.dir, edge.depth);
            if (dir) revolverStep(el, dir, dropTail);
        }
        // Over the head or under the list: the view's first or last slot.
        const inView = Math.max(geo.pad, Math.min(h - geo.pad - 1, y));
        return gapSlot(rowsAt(inView, top, geo), at, el.querySelectorAll('.pl-item').length);
    };

    /// The rows from the gap on a slot down.
    const paint = (el) => {
        el.querySelectorAll('.pl-item').forEach((row, i) => {
            row.classList.add('pl-drag-shift');
            const t = at != null && i >= at ? `translateY(${geo.step}px)` : '';
            if (row.style.transform !== t) row.style.transform = t;
        });
    };

    const frame = (now) => {
        if (!on) return;
        if (now - askedAt >= ASK_EVERY_MS) { askedAt = now; ask(); }
        // One place is lit: the page under the files, else the list.
        const page = aim(now);
        document.getElementById('dropZone')?.classList.toggle('drag-over', queueToo && !page);
        const el = list();
        if (el) {
            const idx = target(el, now, true);
            if (idx !== at) { at = idx; paint(el); }
        }
        raf = requestAnimationFrame(frame);
    };

    const start = (withQueue = true) => {
        const el = list();
        if (on || !el) return;
        queueToo = withQueue;
        on = true; at = null; pt = null;
        pace = edgePacer(); geo = revolverGeo();
        if (queueToo) document.getElementById('dropZone')?.classList.add('drag-over');
        // Rows are not rebuilt under the files (renderFileQueue waits).
        state.listDragging = true;
        revolverSync(el);
        // No snapping while rows move: it would follow the first row down
        // and turn the list under the pointer (the jumping at the top).
        el.classList.add('pl-drag-active');
        tail?.remove();
        tail = document.createElement('div');
        tail.className = 'pl-drop-tail';
        el.appendChild(tail);
        dropTail = 1;
        raf = requestAnimationFrame(frame);
    };

    const stop = async (dropping) => {
        clearTimeout(graceTimer);
        graceTimer = 0;
        if (!on) return null;
        on = false;
        cancelAnimationFrame(raf);
        document.getElementById('dropZone')?.classList.remove('drag-over');
        state.listDragging = false;
        const el = list();
        if (el && dropping) {
            // The list stops on the row nearest to what is seen (a fast edge
            // scroll runs a row or two ahead of it) and the gap is placed for
            // that view: the files land where they were let go.
            const top = revolverStop(el);
            dropTail = 0;
            await ask();
            const idx = target(el, performance.now(), false, top);
            if (idx !== at) { at = idx; paint(el); }
            return at;
        }
        dropTail = 0;
        at = null;
        if (el) paint(el);
        for (const t of dropTargets) t.leave();
        return null;
    };
    /// The target the files were let go over, when the list was not it
    /// (after stop(true), which asked for the pointer once more).
    const landed = () => aim(performance.now(), true);

    const finish = () => {
        for (const t of dropTargets) t.leave();
        const el = list();
        at = null;
        if (!el) return;
        // Rows no render has replaced (nothing was added, or the drop was
        // cancelled) glide back.
        el.querySelectorAll('.pl-item').forEach(row => { if (row.style.transform) row.style.transform = ''; });
        setTimeout(() => el.querySelectorAll('.pl-item').forEach(row => row.classList.remove('pl-drag-shift')), 200);
        if (state.listRenderPending) { state.listRenderPending = false; renderFileQueue(); }
        // Back within the list's own end, then the extra slot goes and the
        // snapping comes back — on a whole row, so it has nothing to move.
        revolverClamp(el);
        revolverIdle().then(() => {
            // Files over the list again, or a row taken since: theirs now.
            if (on || state.listDragging) return;
            tail?.remove();
            tail = null;
            el.classList.remove('pl-drag-active');
        });
    };

    // The page hears no pointer while files hover, so a real one — a press,
    // or a move that moves (not the still one the browser makes up after a
    // scroll) — means the system drag is over. A drop or a cancel on its way
    // still comes first; if none does (a drag the backend never closed), the
    // gap closes and the list is itself again.
    const sawPointer = (e) => {
        if (!on || graceTimer) return;
        if (e.type === 'pointermove' && !e.movementX && !e.movementY) return;
        graceTimer = setTimeout(() => {
            graceTimer = 0;
            if (on) stop(false).then(finish);
        }, POINTER_GRACE_MS);
    };
    window.addEventListener('pointermove', sawPointer, true);
    window.addEventListener('pointerdown', sawPointer, true);

    return { start, stop, finish, landed, isOn: () => on };
}

// ── rendering ─────────────────────────────────────────────────────────

function fmtTime(s) {
    if (!isFinite(s) || s <= 0) return '';
    const m = Math.floor(s / 60);
    return `${m}:${String(Math.floor(s % 60)).padStart(2, '0')}`;
}

/// A file this app converted, played as it is: its name carries the stamp.
const AE_NAME = /\[AE · [^\]]+\]\.[a-z0-9]+$/i;

/// What a row shows, from its conversion record, disk records, and the player.
export function rowProps(e, now) {
    const f = e.conv;
    let icon = '○', cls = '', title = tr('row.notConverted'), badgeHtml = '', pct = 0;
    let convertable = true;
    // How fast the conversion the ✓ stands for went, when it is known.
    let speedX = null;

    // Check if a conversion matching this row's settings exists on disk: the
    // track's own (M on) or the rack's.
    const mem = isMActive(e);
    const sig = entrySig(e);
    // Its record; else a file the engine found by its stamp (no record: the
    // app was closed while it was made) — converted all the same. A version
    // pinned by hand is not: C makes the one of these settings (the pin
    // plays all the same, below).
    const recMatch = (e.convs || []).findLast(c => c.sig === sig);
    const made = recMatch ? null : convertedWith(e, sig);
    const diskMatch = recMatch ?? (made ? { out: made } : null);
    const latestConv = (e.convs || []).length > 0 ? e.convs[e.convs.length - 1] : null;
    // A conversion of the row under way says so, over a file of its name
    // (it is being made again).
    const fLive = !!f && convLive(f);
    const isDisk = !!diskMatch && !fLive;
    // What the row plays: its version (pinned, or of these settings) or live.
    const played = convertedFile(e);
    const liveWhy = played ? liveReason(e) : null;
    const fromDisk = !!played && !liveWhy;
    // A record finished with other settings than the row's now is no ✓:
    // the row reads as its disk records say (Anton 14.12).
    const fShow = f && !(f.status === 'done' && !f.dismissed && f.sig && f.sig !== sig) ? f : null;

    if (isDisk) {
        // Already converted with these settings — play from disk, no C button.
        icon = '✓'; cls = 'done';
        title = (mem ? tr('row.convOwn') : tr('row.convRack'))
            + ' · ' + (fromDisk ? tr('row.fromDisk') : liveWhy === 'volume'
                ? tr('row.liveVolume')
                : tr('row.liveCue'));
        // Pass status:'done' so chainBadgesHtml shows the VERIFIED badge as lit.
        badgeHtml = chainBadgesHtml({ ...diskMatch, status: 'done' });
        convertable = false;
        speedX = diskMatch.speedX;
    } else if (fShow) {
        if (f.dismissed) {
            icon = f.status === 'active' ? '⏳' : '–';
            cls = f.status === 'active' ? 'dismissing' : 'cancelled';
            title = tr('row.cancelled');
        } else if (f.batch === 'next' && inQueues(f)) {
            icon = '⏳'; cls = 'queued'; title = tr('row.waitNext'); convertable = false;
        } else if (f.status === 'done') {
            icon = '✓'; cls = 'done'; title = tr('row.converted'); speedX = f.speedX;
        } else if (f.status === 'cancelled') {
            icon = '–'; cls = 'cancelled'; title = tr('row.cancelled');
        } else if (f.status === 'active') {
            icon = '▶'; cls = 'active'; title = tr('row.converting'); convertable = false;
        } else if (f.status === 'error') {
            icon = '✗'; cls = 'error';
            title = f.errorMsg || tr('row.error');
        } else if (f.status === 'pending') {
            icon = '⏳'; cls = 'queued'; title = tr('row.inBatch'); convertable = false;
        }
        if (f.badge === 1) { icon = '✗'; cls = 'error'; }
        else if (f.badge === 2) { icon = '–'; cls = 'cancelled'; }
        else if (f.badge === 3) { icon = '⚠'; }

        badgeHtml = f.batch === 'next' && inQueues(f)
            ? `<span class="cb" data-lab-why="${esc(tr('row.nextWhy'))}" `
              + `data-lab-tok="NEXT" data-lab-name="${esc(tr('row.nextName'))}">&rarr; ${esc(tr('row.nextTok'))}</span>`
            : chainBadgesHtml(f);

        // If there are older disk records that don't match the rack, show them
        // dimmed with a tooltip explaining they used different settings.
        if (!isDisk && latestConv) {
            const dimBadges = chainBadgesHtml({ ...latestConv, status: 'done' });
            if (dimBadges && !badgeHtml) {
                badgeHtml = `<span class="pl-old-conv" title="${esc(tr('row.oldConv'))}">${dimBadges}</span>`;
            }
        }

        pct = f.filePct != null ? f.filePct
            : (cls === 'active' ? state.convCurrentFilePct : (cls === 'done' ? 100 : 0));
    } else if (latestConv) {
        // Has a disk record but not matching the current rack: show C, dim old badges.
        const dimBadges = chainBadgesHtml({ ...latestConv, status: 'done' });
        if (dimBadges) {
            badgeHtml = `<span class="pl-old-conv" title="${esc(tr('row.oldConvC'))}">${dimBadges}</span>`;
        }
    }
    // A render of this row made by an older version (library.js
    // checkConvRecords) does not count: the row converts again and says why.
    if (!isDisk && !fShow) {
        const old = (e.stale || []).find(c => c.sig === sig) ?? (latestConv ? null : (e.stale || []).at(-1));
        if (old) title = old.tip;
    }

    // Its Convert pressed and being started (the batch's checks).
    if (!isDisk && !fLive && pressing.has(e.id)) {
        icon = '⏳'; cls = 'queued'; title = tr('row.inBatch'); convertable = false;
    }
    const readable = !e.unreadable;
    if (!readable && !f) {
        icon = '✗'; cls = 'error'; title = e.unreadable; convertable = false;
    }
    // "×N" beside the ✓; it stays while the row plays (♪ in the ✓'s place).
    const speed = icon === '✓' ? speedTag(speedX) : null;
    const playing = now.id != null && now.id === e.trackId && now.state !== 'stopped';
    const preparing = playing && now.state === 'preparing';
    if (playing) {
        icon = now.state === 'paused' ? '❚❚' : '♪';
        title = (now.state === 'paused' ? tr('row.paused') : preparing ? tr('row.preparing') : tr('row.playing')) + (f ? ' · ' + title : '');
        if (preparing) cls += ' pl-prep';
    }
    const i = e.info;
    const meta = i ? [fmtTime(i.durationS), i.format || (i.sampleRate ? (i.sampleRate / 1000) + (i.bits ? '/' + i.bits : '') : '')]
        .filter(Boolean).join(' · ') : '';
    // The row's ▶ is ⏸ while it plays (or gets ready to), ▶ when paused.
    const pausable = playing && now.state !== 'paused';
    // A track pressed is getting ready: every row's ▶ waits for it.
    const locked = !!now.locked;
    // The playing row's colour: green while a converted file is heard, the
    // live cyan otherwise - what the player reports, when it does
    // (player.js rowFromFile), else what the row's records say.
    const airFile = playing && (now.fromFile ? !!now.fromFile(e) : (fromDisk || AE_NAME.test(e.name || '')));
    return { icon, cls, title, badgeHtml, pct, playing, pausable, locked, convertable, readable, meta, isDisk, fromDisk, liveWhy, speed, airFile };
}

// Inline SVG play triangle, its box 0.4 right of the svg's centre (2.4–8.4 of
// 10) so it reads as centred: measured on the painted pixels, a full unit
// put the triangle ~0.9 px right of the button's centre. 10×9 inside the
// button's 18×15 leaves whole-pixel margins.
const playSvg = `<svg width="10" height="9" viewBox="0 0 10 9" aria-hidden="true"><polygon points="2.4,0.5 8.4,4.5 2.4,8.5" fill="currentColor"/></svg>`;
// The same box: two bars.
const pauseSvg = `<svg width="10" height="9" viewBox="0 0 10 9" aria-hidden="true"><rect x="2" y="0.5" width="2.3" height="8" rx="0.4" fill="currentColor"/><rect x="5.7" y="0.5" width="2.3" height="8" rx="0.4" fill="currentColor"/></svg>`;

const removeSvg = `<svg width="10" height="10" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round"><line x1="18" y1="6" x2="6" y2="18"></line><line x1="6" y1="6" x2="18" y2="18"></line></svg>`;
// The same box: a tick, the second press that removes.
const removeSureSvg = `<svg width="10" height="10" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="3" stroke-linecap="round" stroke-linejoin="round"><polyline points="4,13 9,18 20,6"></polyline></svg>`;

// ── × asks again ──────────────────────────────────────────────────────

export const REMOVE_ARM_MS = 2000;
let _armed = null;      // { id, timer }
const removeArmed = id => _armed?.id === id;

/// The row's × after a press: true when this press removes (the second one
/// in time), false when it only armed the × (its tick shows, and goes back
/// to × after REMOVE_ARM_MS).
export function pressRemove(id, redraw = ids => refreshRows(ids)) {
    if (removeArmed(id)) { clearTimeout(_armed.timer); _armed = null; return true; }
    const was = _armed?.id;
    if (_armed) clearTimeout(_armed.timer);
    _armed = { id, timer: setTimeout(() => { if (_armed?.id === id) { _armed = null; redraw(new Set([id])); } }, REMOVE_ARM_MS) };
    redraw(new Set(was != null && was !== id ? [was, id] : [id]));
    return false;
}

function rowHtml(e, now) {
    const p = rowProps(e, now);
    // When a conversion matches the current rack, the C button is gone and ▶
    // moves into its slot (styled green like the convert button).
    const icon = p.pausable ? pauseSvg : playSvg;
    const playTitle = esc(p.locked ? tr('row.wait')
        : p.pausable ? tr('row.pause') : p.playing ? tr('row.resume')
        : p.fromDisk ? tr('row.playDisk') : tr('row.listen'));
    const wait = p.locked ? ' pl-wait' : '';
    const playBtn = p.readable
        ? (p.fromDisk
            ? `<button class="pl-btn pl-disk-play${wait}" data-act="play" title="${playTitle}" tabindex="-1">${icon}</button>`
            : `<button class="pl-btn pl-play${wait}" data-act="play" title="${playTitle}" tabindex="-1">${icon}</button>`)
        : '';
    // Converted with the rack as it is: the compact window drops the C (▶
    // takes its slot, list.css); the Library's queue keeps it in its place,
    // quiet (queue-rows.css), so the row's keys do not move.
    const convBtn = p.convertable && p.readable
        ? (p.isDisk
            ? `<button class="pl-btn pl-conv pl-conv-done" data-act="convert" title="${esc(tr('row.convDone'))}" tabindex="-1">${ICON_CONVERT}</button>`
            : `<button class="pl-btn pl-conv" data-act="convert" title="${esc(tr('row.convert'))}" tabindex="-1">${ICON_CONVERT}</button>`)
        : '';
    // × asks once more in its own place (Anton 22.11): a first press arms
    // it for REMOVE_ARM_MS, a second one in that time removes the row.
    const armed = removeArmed(e.id);
    const closeIcon = armed ? removeSureSvg : removeSvg;
    const closeTip = esc(armed ? tr('row.removeSure')
        : e.conv && convLive(e.conv) ? tr('row.removeCancels') : tr('row.remove'));
    // M belongs to the track, not to its conversion state: shown on every
    // readable row, converted or not, so it can always be switched off.
    const mOn = p.readable && isMActive(e);
    const memBtn = p.readable
        ? `<button class="pl-btn pl-mem${mOn ? ' pl-mem-on' : ''}" data-act="memory"` +
          ` title="${esc(mOn ? tr('row.memOn') : tr('row.memOff'))}"` +
          ` tabindex="-1">${ICON_M}</button>`
        : '';
    return `<div class="file-item pl-item ${p.cls}${p.playing ? ' pl-now' + (p.airFile ? '' : ' pl-live') : ''}${e.fresh ? ' pl-fresh' : ''}" data-id="${e.id}">
        <div class="file-item-progress" style="width:${p.pct.toFixed(1)}%"></div>
        <div class="fi-head">
            <span class="file-item-icon" title="${esc(p.title)}">${p.icon}</span>
            ${p.speed ? `<span class="pl-speed" title="${esc(p.speed.title)}">${esc(p.speed.text)}</span>` : ''}
            <span class="file-item-name" title="${esc(e.path)}">${esc(e.name)}</span>
            <span class="pl-meta">${esc(p.meta)}</span>
            ${p.readable && markedExternal(e.path) ? `<span class="pl-ext" title="${esc(extTip(e.path))}">${EXT_TEXT}</span>` : ''}
            ${playBtn}
            ${convBtn}
            ${memBtn}
            <button class="file-item-close${armed ? ' pl-x-armed' : ''}" data-act="remove" title="${closeTip}" tabindex="-1">${closeIcon}</button>
        </div>
        <div class="badge-container">${p.badgeHtml}</div>
    </div>`;
}

/// Redraw the list. `changedIdxs` (from the conversion poll) are indices into
/// the backend batch; only the rows linked to them are redrawn then, so a
/// long queue polled several times a second touches a handful of nodes.
export function renderFileQueue(changedIdxs = null) {
    if (state.listDragging) { state.listRenderPending = true; return; }
    linkConversions();
    processCompletedConversions();
    const container = document.getElementById('fileQueue');
    if (!container) return;
    const now = listHooks.nowPlaying();
    const rows = container.querySelectorAll('.pl-item');
    // The same rows in the same order: each is brought up to date where it
    // stands. Only an added, removed or moved row rebuilds the list — a
    // rebuild under a pressed button loses its click.
    const sameRows = rows.length === state.list.length && state.list.length > 0
        && state.list.every((e, i) => rows[i].dataset.id === String(e.id));
    if (changedIdxs && sameRows) {
        const ids = new Set();
        changedIdxs.forEach(i => { const f = state.convFileQueue[i]; if (f && f.listId != null) ids.add(f.listId); });
        refreshRows(ids);
    } else if (sameRows) {
        refreshRows(new Set(state.list.map(e => e.id)));
    } else {
        container.innerHTML = state.list.map(e => rowHtml(e, now)).join('');
        // Wire fresh-highlight removal: once the animation ends, strip the class.
        container.querySelectorAll('.pl-fresh').forEach(el => {
            el.addEventListener('animationend', () => {
                el.classList.remove('pl-fresh');
                const id = parseInt(el.dataset.id);
                const entry = state.list.find(x => x.id === id);
                if (entry) entry.fresh = false;
            }, { once: true });
        });
        // Rows are new nodes: whoever decorates them (the analyser's button)
        // hears about each one and about the whole list.
        const ids = [];
        container.querySelectorAll('.pl-item').forEach(el => { ids.push(parseInt(el.dataset.id)); announceRow(el); });
        container.dispatchEvent(new CustomEvent('aura:list-rendered', { detail: { ids } }));
    }
    syncEmptyState();
}

/// A row that is a new node in the list: `aura:row-rendered` on it, bubbling.
function announceRow(el) {
    el.dispatchEvent(new CustomEvent('aura:row-rendered', { bubbles: true, detail: { id: parseInt(el.dataset.id) } }));
}

// A title the tooltip system has already moved to data-tip (tooltip.js).
const tipOf = n => n.getAttribute('title') ?? n.dataset.tip ?? '';
function setTip(n, v) { if (tipOf(n) !== v) n.title = v; }

/// Bring a row up to date where it stands: classes, texts, tooltips, the
/// progress bar, the badges. False when its buttons are not the same set
/// any more, or its speed or its EXT came or went — then it has to be replaced.
function patchRow(el, fresh) {
    const acts = n => [...n.querySelectorAll('[data-act]')];
    const a = acts(el), b = acts(fresh);
    if (a.length !== b.length || a.some((x, i) => x.dataset.act !== b[i].dataset.act)) return false;
    if (['.pl-speed', '.pl-ext'].some(s => !el.querySelector(s) !== !fresh.querySelector(s))) return false;
    if (el.className !== fresh.className) el.className = fresh.className;
    a.forEach((x, i) => {
        if (x.className !== b[i].className) x.className = b[i].className;
        setTip(x, b[i].getAttribute('title') || '');
        if (x.innerHTML !== b[i].innerHTML) x.innerHTML = b[i].innerHTML;
    });
    const pair = sel => [el.querySelector(sel), fresh.querySelector(sel)];
    const [pg, pg2] = pair('.file-item-progress');
    if (pg && pg2 && pg.style.width !== pg2.style.width) pg.style.width = pg2.style.width;
    for (const sel of ['.file-item-icon', '.pl-speed', '.file-item-name', '.pl-meta', '.pl-ext']) {
        const [x, y] = pair(sel);
        if (!x || !y) continue;
        if (x.textContent !== y.textContent) x.textContent = y.textContent;
        if (y.hasAttribute('title')) setTip(x, y.getAttribute('title'));
    }
    const [bc, bc2] = pair('.badge-container');
    if (bc && bc2 && bc._key !== bc2.innerHTML) { bc._key = bc2.innerHTML; bc.innerHTML = bc2.innerHTML; }
    return true;
}

/** Redraw just these rows (by entry id). */
export function refreshRows(ids) {
    if (state.listDragging) { state.listRenderPending = true; return; }
    const container = document.getElementById('fileQueue');
    if (!container || ids.size === 0) return;
    const now = listHooks.nowPlaying();
    for (const id of ids) {
        const el = container.querySelector(`.pl-item[data-id="${id}"]`);
        const e = state.list.find(x => x.id === id);
        if (!el || !e) continue;
        const tmp = document.createElement('div');
        tmp.innerHTML = rowHtml(e, now);
        const newEl = tmp.firstElementChild;
        if (patchRow(el, newEl)) continue;
        el.replaceWith(newEl);
        announceRow(newEl);
        // Wire the fresh-highlight removal on the new element. The old element
        // is detached before animationend fires on it, so e.fresh would stay
        // true forever without this, restarting the animation every poll cycle.
        if (e.fresh) {
            newEl.addEventListener('animationend', () => {
                e.fresh = false;
                newEl.classList.remove('pl-fresh');
            }, { once: true });
        }
    }
    updateListHead();
}

// ── the list's own header: playlist, play, convert all, clear ─────────

/// How many entries need converting with the current rack?
function unconvertedCount() {
    return state.list.filter(e => !e.unreadable && idle(e) && !convertedWith(e, entrySig(e))).length;
}

function updateListHead() {
    const ctrl = document.getElementById('plPlaylistCtrl');
    if (ctrl) refreshDropdown();

    const n = state.list.length;
    const uc = unconvertedCount();

    // Clear the post-batch result when the list has something new to convert
    // (a new file, or a rack change that made rows stale) or when it is empty.
    if (state.convAllResult && (uc > 0 || n === 0)) {
        state.convAllResult = null;
    }

    const btn = document.getElementById('plConvertAll');
    if (btn) {
        // Converting (progress, hold to cancel), a result (no click, its tip
        // shows), or idle — convertall.js.
        const v = convertAllView({ converting: state.convIsConverting, pct: state.convOverallPct,
            result: state.convAllResult, left: uc });
        const fill = document.getElementById('plCaProgress');
        const holdFill = document.getElementById('plCaHold');
        const text = document.getElementById('plCaText');
        btn.disabled = v.disabled;
        if (v.ariaDisabled) btn.setAttribute('aria-disabled', 'true');
        else btn.removeAttribute('aria-disabled');
        btn.classList.toggle('pl-ca-busy', v.busy);
        btn.classList.toggle('pl-ca-done', v.done);
        setTip(btn, v.title);
        if (fill) fill.style.width = v.fill.toFixed(1) + '%';
        if (!v.busy && holdFill) holdFill.style.width = '0%';
        if (text) text.textContent = v.text;
        // The format part: shut while a batch runs (its files are set).
        const fmt = document.getElementById('plCaFmt');
        if (fmt) {
            fmt.classList.toggle('busy', v.busy);
            fmt.setAttribute('aria-disabled', v.busy ? 'true' : 'false');
        }
        renderConvFmt();
    }

    const clear = document.getElementById('plClear');
    if (clear) clear.disabled = n === 0;
}

function buildListHead(dropZone) {
    if (document.getElementById('plListHead')) return;
    const head = document.createElement('div');
    head.className = 'pl-list-head';
    head.id = 'plListHead';
    // The playlist control replaces the old "N files · M converted" count.
    // library.js fills it in once the playlists are restored.
    // #plConvertAll has inner fill + text so it can show a progress bar.
    head.innerHTML = `<span class="pl-playlist-ctrl" id="plPlaylistCtrl"><span class="pl-dd-trigger"><span class="pl-dd-name">${esc(tr('queue.playlist1'))}</span><span class="pl-dd-count">0</span></span></span>
        <span class="pl-ca-split" id="plCaSplit"><button type="button" class="pl-head-btn" id="plConvertAll" title="${esc(tr('queue.convertAllTip'))}"><div class="pl-ca-progress" id="plCaProgress"></div><div class="pl-ca-hold" id="plCaHold"></div><span class="pl-ca-text" id="plCaText">${esc(tr('queue.convertAll'))}</span></button><button type="button" class="pl-ca-fmt" id="plCaFmt" aria-label="${esc(tr('queue.outFmt'))}"><span class="pl-ca-fmt-text"><span id="plCaFmtText">FLAC</span><span class="pl-ca-fmt-ghost" aria-hidden="true">DSD1024</span></span><span class="pl-ca-fmt-caret" aria-hidden="true"></span></button></span>
        <button type="button" class="pl-head-btn pl-head-clear" id="plClear" title="${esc(tr('queue.clearTip'))}">${esc(tr('queue.clear'))}</button>`;
    dropZone.parentNode.insertBefore(head, dropZone);
    initConvFmt();

    const caBtn = head.querySelector('#plConvertAll');
    // The release that ends a hold which already cancelled is not a click on Convert all.
    let caSwallowClick = false;
    let caResolving = false;
    caBtn.addEventListener('mousedown', () => { caSwallowClick = false; }, true);
    caBtn.addEventListener('click', () => {
        if (caSwallowClick) { caSwallowClick = false; return; }
        // While a batch is running the button is a hold-to-cancel; clicks do nothing.
        if (state.convIsConverting) return;
        // While it shows a result it takes no click (aria-disabled, not
        // disabled, so the result's tip still shows).
        if (state.convAllResult) return;
        // Idle: convert every row not done with its settings (the rack's,
        // or its memory's): its record, or a version the engine knows by its
        // stamp (asked first and waited for).
        if (caResolving) return;
        caResolving = true;
        const cands = state.list.filter(e => !e.unreadable && idle(e));
        resolveStamps(cands)
            .then(() => convertAllM(cands.filter(e => idle(e) && !convertedWith(e, entrySig(e)))))
            .finally(() => { caResolving = false; renderFileQueue(); });
    });

    // ── Hold to cancel the whole batch on the Convert all button ──────────
    // 2000 ms hold (same timing as the separate Hold to Cancel strip).
    let caHoldStart = null, caRafId = null;

    function caStartHold(e) {
        if (!state.convIsConverting) return;
        e.preventDefault(); e.stopPropagation();
        caHoldStart = performance.now();
        const holdFill = document.getElementById('plCaHold');
        if (holdFill) { holdFill.style.transition = 'none'; holdFill.style.width = '0%'; }
        caAnimTick();
    }
    function caAnimTick() {
        if (!caHoldStart) return;
        const pct = Math.min(100, (performance.now() - caHoldStart) / 20);
        const holdFill = document.getElementById('plCaHold');
        if (holdFill) holdFill.style.width = pct + '%';
        if (pct >= 100) { caCommitCancel(); return; }
        caRafId = requestAnimationFrame(caAnimTick);
    }
    function caStopHold(e) {
        if (e) { e.preventDefault(); e.stopPropagation(); }
        if (!caHoldStart) return;
        caHoldStart = null;
        if (caRafId) { cancelAnimationFrame(caRafId); caRafId = null; }
        const holdFill = document.getElementById('plCaHold');
        if (holdFill) { holdFill.style.transition = 'width 0.3s ease'; holdFill.style.width = '0%'; }
    }
    async function caCommitCancel() {
        caHoldStart = null;
        caSwallowClick = true;
        if (caRafId) { cancelAnimationFrame(caRafId); caRafId = null; }
        // Reset the red hold-fill immediately so it does not stay at 100%
        // on the now-idle button after the cancel commits.
        const _holdFill = document.getElementById('plCaHold');
        if (_holdFill) { _holdFill.style.transition = 'none'; _holdFill.style.width = '0%'; }
        await cancelBatch();
    }

    caBtn.addEventListener('mousedown', caStartHold);
    caBtn.addEventListener('mouseup', caStopHold);
    caBtn.addEventListener('mouseleave', caStopHold);

    // Asks first, right under the button (Anton 8.11).
    const clearBtn = head.querySelector('#plClear');
    clearBtn.addEventListener('click', async () => {
        const n = state.list.filter(e => !convLive(e.conv)).length;
        if (!n) return;
        const ok = await confirmAt(clearBtn, {
            text: n === 1 ? tr('queue.clearOne') : tr('queue.clearAll', { count: n }),
            yes: tr('queue.clear'), no: tr('queue.cancel'),
        });
        if (!ok) return;
        // The track on the air goes with its row: it stops, rather than
        // play on with nothing to show for it (Anton 21.11).
        listHooks.stopIfOn?.(state.list.filter(e => !convLive(e.conv)));
        clearList();
    });
}

// ── revolver scroll ───────────────────────────────────────────────────

// The list shows exactly visibleRows() whole rows. The wheel moves one row
// at a time with a smooth ease-out animation; fast flicks accumulate.
//
// [listening mode] The count is the CSS variable the list's height is made of
// (--pl-visible-rows: 10 in the studio, as many whole rows as fit in listening
// mode), so the scroll limits and the height can never disagree.
//
// Where the list's height is not made of that count — the Library window's
// queue takes what its pane leaves under the add row (landscape.css), the
// remote's on a phone what the screen leaves — the rows that fit its own
// height count: with the count it shows one row fewer than it says, and its
// last rows could never be wheeled into view (Anton 27.11).
function visibleRows() {
    const list = document.getElementById('fileQueue');
    if (!list) return 6;
    const n = parseInt(getComputedStyle(list).getPropertyValue('--pl-visible-rows'));
    const fit = rowsInHeight(list.clientHeight, revolverGeo());
    if (fit > 0) return fit;
    return n > 0 ? n : 6;
}

let _revolverTarget = 0;   // target scrollTop in pixels
let _revolverRaf = null;   // active animation frame id
let _revolverFrom = 0;     // scrollTop at animation start
let _revolverStart = 0;    // performance.now() at animation start
const ANIM_MS = 180;
let _revolverMs = ANIM_MS; // how long this turn takes
let _revolverSoft = false; // it starts softly too: the list goes to the song

/// No snapping while the drum turns (list.css): with it the browser puts
/// every frame on a whole row, and the list jumps row by row. It stops on a
/// whole row, so the snapping has nothing to move as it comes back.
function revolverTurning(list, on) {
    list.classList.toggle('pl-turning', on);
}

/// The list's numbers (list.css): a row's height, the space between rows,
/// the list's padding, and the step — one row plus the space under it.
///
/// Read on the list itself: the Library window sets its own row height on
/// the body (queue-rows.css), and a step of the root's row made the wheel
/// stand still every few ticks, stop short of the end, and a dragged row run
/// away from the pointer the lower it was taken (Anton 27.11).
function revolverGeo() {
    const style = getComputedStyle(document.getElementById('fileQueue') || document.documentElement);
    const rowH = parseInt(style.getPropertyValue('--pl-row-h').trim()) || 43;
    const gap = parseInt(style.getPropertyValue('--pl-row-gap').trim()) || 0;
    const pad = parseInt(style.getPropertyValue('--pl-list-pad').trim()) || 0;
    return { rowH, gap, pad, step: rowH + gap };
}

function revolverRowH() {
    // The scroll step is one row height plus the gap between rows so the
    // revolver advances by exactly one row per wheel tick.
    return revolverGeo().step;
}

function revolverScrollTo(list, target, soft = false) {
    _revolverFrom = list.scrollTop;
    _revolverTarget = target;
    _revolverSoft = soft;
    _revolverMs = soft ? glideMs(target - _revolverFrom) : ANIM_MS;
    revolverTurning(list, true);
    _revolverStart = performance.now();
    if (!_revolverRaf) _revolverRaf = requestAnimationFrame(ts => revolverTick(list, ts));
}

function revolverTick(list, ts) {
    const elapsed = ts - _revolverStart;
    const t = Math.max(0, Math.min(1, elapsed / _revolverMs));
    // The wheel: ease-out cubic.
    const ease = _revolverSoft ? easeInOut(t) : 1 - Math.pow(1 - t, 3);
    list.scrollTop = _revolverFrom + (_revolverTarget - _revolverFrom) * ease;
    if (t < 1) {
        _revolverRaf = requestAnimationFrame(ts2 => revolverTick(list, ts2));
    } else {
        list.scrollTop = _revolverTarget;
        _revolverRaf = null;
        revolverTurning(list, false);
    }
}

function initRevolver(list) {
    list.addEventListener('wheel', (e) => {
        e.preventDefault();
        e.stopPropagation();
        // Accumulate from the current animation target (not current scrollTop)
        // so fast flicks build up rows rather than re-starting from the same spot.
        revolverStep(list, e.deltaY > 0 ? 1 : -1, dropTail);
    }, { passive: false });
}

/// A row further up (-1) or down (1). `extra` slots past the last row: the
/// gap's own slot while files from outside are over the list.
function revolverStep(list, dir, extra = 0) {
    const rh = revolverRowH();
    const maxTop = maxScroll(state.list.length + extra, visibleRows(), rh);
    _revolverTarget = Math.max(0, Math.min(maxTop, _revolverTarget + dir * rh));
    revolverScrollTo(list, _revolverTarget);
}

/// Where the drum stands, when it is not turning: a drag scrolls on from
/// there, not from where the last wheel tick meant it to be.
function revolverSync(list) {
    if (_revolverRaf) return;
    const rh = revolverRowH();
    _revolverTarget = Math.round(list.scrollTop / rh) * rh;
}

/// Resolves once the drum has stopped turning.
function revolverIdle() {
    return new Promise(res => {
        const wait = () => (_revolverRaf ? requestAnimationFrame(wait) : res());
        wait();
    });
}

/// Back within the list's own end (after the drop gap's extra slot).
function revolverClamp(list) {
    const maxTop = maxScroll(state.list.length, visibleRows(), revolverRowH());
    if (_revolverTarget > maxTop) revolverScrollTo(list, maxTop);
}

/// `count` files dropped into the gap at row `at`: the view stays where it
/// shows now, on the nearest whole row (list-geom.js scrollAfterDrop).
function revolverHold(at, count) {
    const list = document.getElementById('fileQueue');
    if (!list) return;
    revolverScrollTo(list, scrollAfterDrop(list.scrollTop, state.list.length, visibleRows(), revolverRowH(), at, count));
}

/// A drag let go: the drum stops on the row nearest to what is seen — a fast
/// edge scroll has its target a row or two ahead. Returns where it stops.
function revolverStop(list) {
    revolverScrollTo(list, scrollAfterDrop(list.scrollTop, state.list.length + dropTail, visibleRows(), revolverRowH()));
    return _revolverTarget;
}

/// The row of the entry `id` brought into view (in the middle when the list
/// is longer than what shows), and lit a moment as a new row is.
export function showRow(id) {
    const list = document.getElementById('fileQueue');
    const idx = state.list.findIndex(e => e.id === id);
    if (!list || idx < 0) return;
    const rh = revolverRowH(), vis = visibleRows();
    const maxTop = Math.max(0, (state.list.length - vis) * rh);
    revolverScrollTo(list, Math.min(maxTop, Math.max(0, (idx - Math.floor((vis - 1) / 2)) * rh)));
    const el = list.querySelector(`.pl-item[data-id="${id}"]`);
    if (el) {
        el.classList.remove('pl-fresh');
        void el.offsetWidth;
        el.classList.add('pl-fresh');
        el.addEventListener('animationend', () => el.classList.remove('pl-fresh'), { once: true });
    }
}

/// `showRow` for a list that may be out of sight (the Library's Sound tab
/// is open at the start): then as soon as it comes into sight, once. `idOf()`
/// gives the row at that moment.
export function showRowInSight(idOf) {
    const list = document.getElementById('fileQueue');
    if (!list) return;
    if (list.clientHeight > 0 || typeof ResizeObserver === 'undefined') { showRow(idOf()); return; }
    const ro = new ResizeObserver(() => {
        if (!list.clientHeight) return;
        ro.disconnect();
        showRow(idOf());
    });
    ro.observe(list);
}

/// The song `id` plays: the list goes on with it, two songs after it in
/// sight (medialib/follow.js). In a glide, to a whole row. Out of
/// sight (the Sound tab open), it does so as it comes into sight.
let queueFollow = null, queueSong = null;
export function followRow(id) {
    const list = document.getElementById('fileQueue');
    if (!list || document.body.classList.contains('pl-list-dragging')) return;
    if (!queueFollow) {
        queueFollow = createFollow(list, {
            rowsOf: k => list.querySelectorAll(`.pl-item[data-id="${k}"]`),
            isRow: e => e.classList.contains('pl-item'),
            edge: 0,   // whole rows, no faded edge: two songs more are two rows
            to: top => {
                const rh = revolverRowH(), up = top < list.scrollTop;
                const at = (up ? Math.floor(top / rh) : Math.ceil(top / rh)) * rh;
                revolverScrollTo(list, Math.max(0, Math.min(maxScroll(state.list.length, visibleRows(), rh), at)), true);
            },
        });
        if (typeof ResizeObserver !== 'undefined') new ResizeObserver(() => { if (list.clientHeight) queueFollow.song(queueSong); }).observe(list);
    }
    queueSong = id;
    if (list.clientHeight) queueFollow.song(id);
}

/// After adding entries, scroll fast to the last new row.
function scrollToNewEntries(newEntries) {
    const list = document.getElementById('fileQueue');
    if (!list) return;
    const rh = revolverRowH();
    const lastIdx = state.list.length - 1;
    const maxTop = Math.max(0, (state.list.length - visibleRows()) * rh);
    // Jump to a position that makes the new rows visible, fast (shorter duration).
    _revolverFrom = list.scrollTop;
    _revolverTarget = Math.min(maxTop, Math.max(0, (lastIdx - visibleRows() + 1) * rh));
    _revolverSoft = false;
    _revolverMs = ANIM_MS;
    revolverTurning(list, true);
    _revolverStart = performance.now() - (ANIM_MS * 0.5); // start mid-animation = faster
    if (!_revolverRaf) _revolverRaf = requestAnimationFrame(ts => revolverTick(list, ts));
}

/// [listening mode] After the number of visible rows changes: keep the first
/// visible row where it is when it still fits, otherwise the last whole page,
/// always on a row boundary.
export function revolverResync() {
    const list = document.getElementById('fileQueue');
    if (!list) return;
    const rh = revolverRowH();
    const maxTop = Math.max(0, (state.list.length - visibleRows()) * rh);
    // On its way to a row that is still a whole one: it goes on.
    if (_revolverRaf && _revolverTarget <= maxTop && _revolverTarget % rh === 0) return;
    if (_revolverRaf) { cancelAnimationFrame(_revolverRaf); _revolverRaf = null; revolverTurning(list, false); }
    _revolverTarget = Math.min(maxTop, Math.round(list.scrollTop / rh) * rh);
    list.scrollTop = _revolverTarget;
}

// ── wiring ────────────────────────────────────────────────────────────

export function initDropZone() {
    const dropZone = document.getElementById('dropZone');
    buildListHead(dropZone);
    const hint = document.querySelector('#dzEmpty .dz-empty-hint');
    if (hint) hint.textContent = tr('queue.emptyHint');

    // The landscape window's queue: a last row to add files with (landscape.css
    // shows it there only). The empty space under the rows opens nothing there
    // (Anton 21.11: a stray click kept opening the file picker).
    const addRow = document.createElement('button');
    addRow.type = 'button';
    addRow.className = 'ls-add-row';
    addRow.innerHTML = `<span class="ls-add-plus" aria-hidden="true">+</span><span>${esc(tr('queue.addFiles'))}</span><span class="ls-add-hint">${esc(tr('queue.addHint'))}</span>`;
    dropZone.appendChild(addRow);

    dropZone.addEventListener('click', async (e) => {
        // The radio's view lives in the zone too (radio.js): a click there
        // is the radio's, not a browse for files — though the station it
        // landed on is out of the page by now (zone-click.js).
        if (!zoneClickBrowses(e, state.dzClickSuppressed)) return;
        if (document.body.classList.contains('win-landscape') && !cameThrough(e, '.ls-add-row')) return;
        try {
            const { open } = window.__TAURI__.dialog;
            const selected = await open({
                multiple: true,
                title: tr('queue.pickTitle'),
                filters: [{ name: tr('queue.pickFilter'), extensions: [...AUDIO_EXT, 'cue'] }]
            });
            if (!selected) return;
            addFiles(await withSheets(Array.isArray(selected) ? selected : [selected]));
        } catch (_) {}
    });

    // Files dropped on this window only (the webview's own drag-drop events).
    const webview = window.__TAURI__.webview?.getCurrentWebview?.();
    if (webview) {
        // While files from outside hover, the rows part where the pointer
        // is; the drop lands there (anywhere else: at the end, as before).
        const gap = dropGap();
        let entered = 0;   // a folder still being looked at when its drag ended opens nothing
        webview.onDragDropEvent(async (event) => {
            const p = event.payload || {};
            if (p.type === 'drop') {
                entered++;
                const hovering = gap.isOn();
                const at = await gap.stop(true);
                // Let go over the Library's open playlist: that one takes them.
                const page = hovering && at == null ? gap.landed() : null;
                if (page) {
                    try { await page.drop(p.paths || []); } finally { gap.finish(); }
                    return;
                }
                // The landscape window, dropped anywhere but on the queue's
                // rows (the library, a tool's page): the files go to the end
                // of the playlist that plays, and a note says which.
                const wide = document.body.classList.contains('win-landscape');
                if (wide && at == null) {
                    const pl = playingPlaylist();
                    if (pl && !pl.shown) switchPlaylist(pl.id);
                }
                // The new rows take the gap's place in the same redraw.
                let added = [];
                try { added = addFiles(await withSheets(p.paths || []), at); }
                finally { gap.finish(); }
                if (wide && added.length) {
                    const name = getActivePl()?.name;
                    const text = tr('queue.added', { count: added.length, name });
                    if (name) import('./medialib/api.js').then(m => m.emit({ type: 'toast', text })).catch(() => {});
                }
            } else if (p.type === 'enter') {
                // The backend announces whatever is dragged over the window —
                // a link or a picture from a browser comes with no paths:
                // only audio files, which the list takes, open the gap.
                if (audioPaths(p.paths).length || (p.paths || []).some(isSheet)) { gap.start(); return; }
                // Folders alone, for a page that takes them (dropTargets).
                const mine = ++entered;
                if (!dropTargets.size) return;
                for (const path of (p.paths || []).slice(0, 20)) {
                    if (!(await isFolder(path))) continue;
                    if (mine === entered) gap.start(false);
                    return;
                }
            } else if (p.type === 'leave') {
                entered++;
                await gap.stop(false);
                gap.finish();
            }
        });
    }

    // Row buttons, and a double-click on a row to play it.
    // A row other than the one on the air is a choice by hand (its own ▶/⏸ is
    // not): Discovery's list played down ends there (discovery-run.js).
    const playRow = entry => {
        if (entry.trackId == null || listHooks.nowPlaying?.()?.id !== entry.trackId) notePick();
        listHooks.play?.(entry);
    };
    const list = document.getElementById('fileQueue');
    list.addEventListener('click', (e) => {
        const btn = e.target.closest('[data-act]');
        const row = e.target.closest('.pl-item');
        if (!btn || !row) return;
        e.stopPropagation();
        const id = parseInt(row.dataset.id);
        const entry = state.list.find(x => x.id === id);
        if (!entry) return;
        if (btn.dataset.act === 'play') playRow(entry);
        else if (btn.dataset.act === 'convert') {
            if (!btn.classList.contains('pl-conv-done')) convertEntry(entry);
        }
        else if (btn.dataset.act === 'remove') {
            if (!pressRemove(id)) return;
            if (entry) listHooks.stopIfOn?.([entry]);
            removeEntry(id);
        }
        else if (btn.dataset.act === 'memory') {
            // Toggle M for this entry; capture the current rack as its initial
            // snapshot when turning on.
            listHooks.memoryToggle?.(entry);
        }
    });
    list.addEventListener('dblclick', (e) => {
        if (e.target.closest('[data-act]')) return;
        const row = e.target.closest('.pl-item');
        const entry = row && state.list.find(x => x.id === parseInt(row.dataset.id));
        if (entry) playRow(entry);
    });

    // The music folders known, or changed: the rows' EXT follows.
    onRoots(() => renderFileQueue());

    // Revolver wheel behaviour.
    initRevolver(list);

    // Rows dragged into a new order; at an edge the drum turns a row at a time.
    initListDrag(list, {
        geo: revolverGeo,
        scrollRows: dir => revolverStep(list, dir),
        stopScroll: () => revolverStop(list),
        scrollIdle: revolverIdle,
        onStart: () => { state.listDragging = true; revolverSync(list); },
        onEnd: () => {
            state.listDragging = false;
            if (state.listRenderPending) { state.listRenderPending = false; renderFileQueue(); }
        },
        onDrop: moveEntry,
    });

    // Hold to Cancel all
    const btn = document.getElementById('dzCancelBtn');
    const fill = document.getElementById('dzCancelFill');
    if (!btn) return;
    let holdStart = null, rafId = null;

    function startHold(e) {
        e.preventDefault(); e.stopPropagation();
        holdStart = performance.now(); fill.style.transition = 'none'; tick();
    }
    function tick() {
        if (!holdStart) return;
        const pct = Math.min(100, (performance.now() - holdStart) / 20);
        fill.style.width = pct + '%';
        if (pct >= 100) commitCancel(); else rafId = requestAnimationFrame(tick);
    }
    function stopHold(e) {
        if (e) { e.preventDefault(); e.stopPropagation(); }
        if (!holdStart) return; holdStart = null;
        if (rafId) { cancelAnimationFrame(rafId); rafId = null; }
        fill.style.transition = 'width 0.3s ease'; fill.style.width = '0%';
    }
    async function commitCancel() {
        holdStart = null; if (rafId) cancelAnimationFrame(rafId);
        fill.style.transition = 'none'; fill.style.width = '0%';
        await cancelBatch();
    }
    btn.addEventListener('mousedown', startHold);
    btn.addEventListener('mouseup', stopHold);
    btn.addEventListener('mouseleave', stopHold);
    btn.addEventListener('click', e => e.stopPropagation());

    // Re-render the list whenever the user changes a rack setting so each row's
    // C / disk-play button reflects the new sig against that entry's convs.
    const _panel = document.getElementById('converterPanel');
    if (_panel) {
        let _rackRenderTimer = null;
        _panel.addEventListener('change', (ev) => {
            // The rack decides what the rows show; the player's own controls
            // (volume, device) and the list's do not.
            if (cameThrough(ev, '#plBar, #plListHead, #fileQueue, #rdView, #inView')) return;
            clearTimeout(_rackRenderTimer);
            _rackRenderTimer = setTimeout(renderFileQueue, 60);
        });
        // EQ edits come from the EQ window, not as a change in the rack, and
        // reach the player live; but they are part of the rack's signature,
        // so on a settled edit the rows and the player's rendered map follow.
        document.addEventListener('aura:eq-sig', () => {
            clearTimeout(_rackRenderTimer);
            _rackRenderTimer = setTimeout(renderFileQueue, 60);
            listHooks.renderedChanged?.();
        });
    }

    // Schedule library init as a microtask. It fires when init() awaits
    // loadFilterInventory() — BEFORE loadSettings() runs. The rack-correct
    // render is deferred inside restore() with requestAnimationFrame, which
    // fires after init() resumes and calls loadSettings().
    Promise.resolve().then(() => initLibrary({
        listHooks,
        renderFileQueue,
        convLive,
        addFiles: (paths, existing) => {
            // When restoring, add the paths to player via listHooks.added.
            // We only want the player to get the paths; the entries already
            // exist in state.list (put there by library.js's restore()).
            listHooks.added?.(existing || []);
        },
    }));
}
