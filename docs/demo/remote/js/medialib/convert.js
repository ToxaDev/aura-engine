// ══════════════════════════════════════════════════════════════════════
// The album's Convert, driven through the app's converter: the album joins
// the library's playlist (F's rows are what the converter converts), the
// converter's Output is set to the format asked for while the batch starts,
// and the listener's own Output is put back once it has started (the batch
// keeps the settings it started with).
// ══════════════════════════════════════════════════════════════════════

import { state } from '../state.js';
import { convertRows } from '../dropzone.js';
import { entrySig, convertedWith, resolveStamps } from '../library.js';
import { holdConvOutput, releaseConvOutput } from '../converter.js';
import { convFmtValue } from '../dsdexport.js';
import { FS_PRESETS } from '../inventory.js';
import { playerStatus } from '../player.js';
import { convertPlan } from './convert-format.js';
import { queuePaths } from './play.js';
import { rateOfTag } from './model.js';

const $ = id => document.getElementById(id);
const load = k => { try { return localStorage.getItem(k); } catch (_) { return null; } };

/// The rack's FS now (the slider the player and the converter share).
export function rackFs() {
    const i = parseInt($('convFsSlider')?.value) || 0;
    return FS_PRESETS[Math.min(Math.max(0, i), FS_PRESETS.length - 1)];
}

/// The converter's Output as it is now ('flac' or '<multiple>:<kind>').
export const convOutputNow = () => convFmtValue($('convOutFormat')?.value, $('convDsdRate')?.value, $('convDsdModulator')?.value);

/// The Convert of the album `a` (its tag gives the rate family) as the
/// player is now; `chosen` is a format picked from the menu, or null.
/// The format Convert makes when none is picked for this once (Anton
/// 13.12): picked once from "Convert as", kept; none = what the player plays.
export const CONVERT_AS_KEY = 'auraConvertAs';
export const convertAs = () => load(CONVERT_AS_KEY) || null;
export function setConvertAs(value, heard) {
    try {
        if (!value || value === heard) localStorage.removeItem(CONVERT_AS_KEY);
        else localStorage.setItem(CONVERT_AS_KEY, value);
    } catch (_) {}
}

export function planFor(a, chosen = null) {
    // The C converts to what the player plays; another format only when
    // asked for (Convert as, an album's pick), never kept (Anton 14.12).
    return convertPlan({
        status: playerStatus(),
        outFmt: load('auraPlayerOutputFormat') || 'pcm',
        bitPerfect: load('auraPlayerBitPerfect') === '1',
        fs: rackFs(),
        srcRate: rateOfTag(a?.tag),
        chosen,
    });
}

/// The engine's modulators for each DSD rate, asked once.
let mods = null;
/// The modulators if asked already (a menu drawn at once), else null.
export const knownModulators = () => mods;
export async function converterModulators() {
    if (mods) return mods;
    const invoke = window.__TAURI__?.core?.invoke;
    const rates = [64, 128, 256, 512, 1024];
    const lists = await Promise.all(rates.map(m => invoke?.('dsd_export_modulators', { multiple: m }).catch(() => []) ?? []));
    mods = Object.fromEntries(rates.map((m, i) => [m, lists[i] || []]));
    return mods;
}

/// Converts `paths` to `value`. Resolves to { started, busy, count,
/// unsupported, done }: done, how many were converted with these settings
/// already and are left as they are; started also when they wait for the
/// batch that runs (as the queue's C); busy when a batch runs and another
/// format than its own was asked for (nothing is changed then);
/// unsupported when the converter has no such modulator.
export async function convertPaths(paths, value) {
    const swapNow = () => !!value && value !== convOutputNow();
    if (state.convIsConverting && swapNow()) return { started: false, busy: true, count: 0 };
    queuePaths(paths);
    const want = new Set(paths);
    const entries = state.list.filter(e => want.has(e.path));
    if (!entries.length) return { started: false, busy: false, count: 0 };
    // A track converted already with these settings (its memory's, when M
    // is on; the format asked for included) plays from its file: not made
    // again (Anton 14.12: the Library's Convert made the same track over and
    // over). Its record or a file the engine knows by its stamp (a
    // conversion the app was closed under, the streamer's), asked now and
    // waited for. A version pinned by hand does not count.
    const fmt = value || undefined;
    const sigOf = e => entrySig(e, fmt);
    await resolveStamps(entries, sigOf);
    const todo = entries.filter(e => !convertedWith(e, sigOf(e), fmt));
    if (!todo.length) return { started: false, busy: false, count: 0, done: entries.length };
    const done = entries.length - todo.length;
    const swap = swapNow();
    // A batch runs: they wait for the next one, made then as the player is.
    if (state.convIsConverting) {
        if (swap) return { started: false, busy: true, count: 0 };
        await convertRows(todo);
        return { started: true, busy: false, count: todo.length, done };
    }
    try {
        if (swap) {
            await holdConvOutput(value);
            // A modulator the converter does not have would make it FLAC.
            if (convOutputNow() !== value) return { started: false, busy: false, count: 0, unsupported: true };
        }
        // Each row with its own settings: M on, its memory's (the ✓ asks
        // for that signature), else the rack's.
        await convertRows(todo);
        return { started: true, busy: false, count: todo.length, done };
    } finally {
        if (swap) await releaseConvOutput();
    }
}
