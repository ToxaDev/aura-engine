// ══════════════════════════════════════════════════════════════════════
// Soundstage's memory (Anton 4.12): per track, whether it plays its scene
// and the scene itself, kept between runs. The Library's Soundstage page
// (medialib/soundstage.js) writes it; the player's status (player.js) has
// a track that starts playing take its scene again; the list's rows show
// STAGE on a track that has one; the converter bakes it (converter.js) and
// the row's signature names it (library.js entrySig), so a file converted
// without this scene does not play in its place.
//
// A record: { on, scene: { objects: { id: params }, global, style,
// drumsOpen }, engine: { objects: [...], global } (the parameters as the
// engine takes them, the drum group spread over its pieces), at }.
// ══════════════════════════════════════════════════════════════════════

const KEY = 'auraStage.v1';
const T = () => window.__TAURI__;
const invoke = (c, a) => T()?.core?.invoke ? T().core.invoke(c, a) : Promise.reject(new Error('no app'));

let _all = null;
function all() {
    if (_all) return _all;
    try { _all = JSON.parse(localStorage.getItem(KEY) || '{}') || {}; } catch (_) { _all = {}; }
    return _all;
}

let saveT = 0;
function save() {
    clearTimeout(saveT);
    saveT = setTimeout(() => {
        try { localStorage.setItem(KEY, JSON.stringify(all())); } catch (_) {}
    }, 250);
}

// Listeners of a track's STAGE going on or off, or its scene changing.
const subs = new Set();
let notifyT = 0;
const pendingPaths = new Set();
function notify(path, now = false) {
    pendingPaths.add(path);
    clearTimeout(notifyT);
    const run = () => {
        const paths = [...pendingPaths];
        pendingPaths.clear();
        for (const f of subs) { try { f(paths); } catch (_) {} }
    };
    if (now) run(); else notifyT = setTimeout(run, 400);
}

/// Called with the paths whose STAGE or scene changed (on/off at once, a
/// scene's edits gathered).
export function onStageChange(fn) { subs.add(fn); return () => subs.delete(fn); }

/// The record of `path`, or null.
export function stageRecord(path) {
    return path ? all()[path] || null : null;
}

/// Whether `path` plays its scene.
export const stageOn = path => !!stageRecord(path)?.on;

/// Keep `path`'s scene (the page's) and its engine parameters.
export function stageKeep(path, scene, engine) {
    if (!path) return;
    const r = all()[path] || { on: false };
    r.scene = scene;
    r.engine = engine;
    r.at = Date.now();
    all()[path] = r;
    save();
    if (r.on) notify(path);
}

/// `path` plays its scene or not. Its scene is kept either way: turned on
/// again, it comes back as it was left.
export function stageSwitch(path, on) {
    if (!path) return;
    const r = all()[path] || {};
    r.on = !!on;
    r.at = Date.now();
    all()[path] = r;
    save();
    notify(path, true);
    invoke('soundstage_enable', { path, on: !!on }).catch(() => {});
}

/// The part of a row's signature its scene makes: null when it plays none.
export function stageSig(path) {
    const r = stageRecord(path);
    if (!r?.on || !r.engine) return null;
    return hash(JSON.stringify(r.engine));
}

/// The scenes the converter bakes, for the files that play one:
/// { path: { params, sig } } — `sigOf(path)` the signature its row will look
/// for (the render is stamped with it).
export function stageScenesFor(paths, sigOf = () => '') {
    const out = {};
    for (const p of paths || []) {
        const r = stageRecord(p);
        if (r?.on && r.engine) out[p] = { params: { ...r.engine, global: { ...r.engine.global, bypass: false, monoCheck: false } }, sig: sigOf(p) || '' };
    }
    return out;
}

function hash(s) {
    let h = 0x811c9dc5;
    for (let i = 0; i < s.length; i++) { h ^= s.charCodeAt(i); h = Math.imul(h, 0x01000193); }
    return (h >>> 0).toString(16).padStart(8, '0');
}

// ── the track that plays ──────────────────────────────────────────────

let lastPath = null;
/// From each player status: a track that starts playing and has its scene
/// on takes it again (the engine is asked to take the track apart, its
/// parameters are given, and it is switched on).
export function stageFollow(status) {
    const path = status?.trackPath || null;
    if (path === lastPath) return;
    lastPath = path;
    const r = stageRecord(path);
    if (!r?.on) return;
    (async () => {
        try {
            await invoke('soundstage_open', { path });
            if (r.engine) await invoke('soundstage_set', { path, params: { ...r.engine, global: { ...r.engine.global, bypass: false, monoCheck: false } } });
            await invoke('soundstage_enable', { path, on: true });
        } catch (_) {}
    })();
}

/// The STAGE pill a row shows (empty when its track plays no scene).
export function stagePillHtml(path) {
    return stageOn(path)
        ? '<span class="pl-stage" title="Soundstage: this track plays its own scene (Library → Soundstage)">STAGE</span>'
        : '';
}
