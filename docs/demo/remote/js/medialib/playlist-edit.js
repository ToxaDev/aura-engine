// ══════════════════════════════════════════════════════════════════════
// playlist-edit.js — a playlist's rows changed by place: one taken out, one
// moved, some put in. Each works on the array it is given and says whether
// it changed anything. No DOM and no player here (tests/playlist-edit.test.mjs).
// ══════════════════════════════════════════════════════════════════════

/// Whether the row at `at` is still the file `path`: a page drawn before the
/// list changed must not take out or move another row.
export const isAt = (list, at, path) => Number.isInteger(at) && at >= 0 && at < list.length
    && (path == null || list[at].path === path);

/// The row at `at` out of the list; returns it (null: no such row).
export function takeOut(list, at) {
    return isAt(list, at) ? list.splice(at, 1)[0] : null;
}

/// The row at `from` goes to the slot `to` of the new order (past an end: the
/// end). False when it is there already.
export function moveTo(list, from, to) {
    if (!isAt(list, from)) return false;
    const slot = Math.max(0, Math.min(list.length - 1, to));
    if (slot === from) return false;
    list.splice(slot, 0, ...list.splice(from, 1));
    return true;
}

/// `rows` put in before the row at `at` (null, or past the end: at the end);
/// returns the first one's place.
export function putIn(list, at, rows) {
    const slot = at == null ? list.length : Math.max(0, Math.min(list.length, at));
    list.splice(slot, 0, ...rows);
    return slot;
}

/// The audio files of dropped folders, each folder's own files before its
/// subfolders', in the order the library lists them. `browse(path)` answers
/// { dirs: [{ path }], files: [{ path }] } or throws.
export async function filesUnder(path, browse, depth = 0) {
    if (depth > 24) return [];
    const v = await browse(path);
    const out = (v?.files || []).map(f => f.path);
    for (const d of v?.dirs || []) out.push(...await filesUnder(d.path, browse, depth + 1).catch(() => []));
    return out;
}
