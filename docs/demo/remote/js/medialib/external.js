// ══════════════════════════════════════════════════════════════════════
// external.js — a playlist's file that lies outside the library's music
// folders is marked "EXT" on its row, in the Library's playlist page and in
// the queue on the right. The music folders are the library's own
// (`lib_roots`), asked once and again when they change; with none known, or
// none set, no row is marked.
// ══════════════════════════════════════════════════════════════════════

import { lib, onMediaLibrary } from './api.js';

export const EXT_TEXT = 'EXT';
const EXT_TIP = 'External file — not in your library';

/// A path as it is compared: one kind of separator, no \\?\ in front, no
/// "." and ".." steps, no separator at the end, one letter case. A network
/// path keeps its two leading separators.
export function plainPath(path) {
    let p = String(path ?? '').trim().normalize('NFC').replace(/\\/g, '/').toLowerCase();
    p = p.replace(/^\/\/[?.]\/unc\//, '//').replace(/^\/\/[?.]\//, '');
    const lead = /^\/\/[^/]/.test(p) ? '//' : p.startsWith('/') ? '/' : '';
    const out = [];
    for (const s of p.split('/')) {
        if (!s || s === '.') continue;
        if (s === '..') { if (out.length && !/^[a-z]:$/.test(out.at(-1))) out.pop(); continue; }
        out.push(s);
    }
    return lead + out.join('/');
}

/// Whether the file `path` lies in none of the folders `roots`. False when
/// there is nothing to tell by: no folders, no path, an address of a stream.
export function isExternal(path, roots) {
    if (!path || !roots?.length || /^[a-z][a-z0-9+.-]+:\/\//i.test(path)) return false;
    const p = plainPath(path);
    return !roots.some(r => {
        const root = plainPath(r);
        return !!root && (p === root || p.startsWith(root.endsWith('/') ? root : `${root}/`));
    });
}

/// The folder a file is in, as written; a CUE sheet's track is in its sheet's.
export function folderOf(path) {
    const file = String(path).replace(/(\.cue)[\\/][^\\/]+$/i, '$1');
    const dir = file.replace(/[\\/][^\\/]*$/, '');
    return /^[a-z]:$/i.test(dir) ? `${dir}\\` : dir || file.slice(0, 1);
}

export const extTip = path => `${EXT_TIP}\n${folderOf(path)}`;

// ── the music folders ───────────────────────────────────────────────────
let roots = null;
let started = false;
const subs = new Set();

function take(list) {
    if (!Array.isArray(list) || JSON.stringify(list) === JSON.stringify(roots)) return;
    roots = list;
    for (const fn of [...subs]) fn();
}
const ask = () => lib('lib_roots').then(take, () => {});

/// Follows the music folders from now on (once); `fn` hears of each change.
export function onRoots(fn) {
    subs.add(fn);
    if (!started) {
        started = true;
        onMediaLibrary(ev => {
            if (ev.type === 'roots') ask();
            else if (ev.type === 'status') take(ev.status?.roots);
        });
        ask();
    }
    return () => subs.delete(fn);
}

/// Whether `path` is marked now.
export const markedExternal = path => isExternal(path, roots);
