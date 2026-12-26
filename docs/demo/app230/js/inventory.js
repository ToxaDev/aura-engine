// What this installation can actually convert with.
//
// The filter blobs are a separate, very large download, so no two machines
// running this app necessarily have the same ones. A slider position with no
// blob behind it is a dead end the user only discovers after picking files —
// so the app asks the backend once at startup what is on disk, starts on a
// combination that works, and marks the ones that do not.

// The tap counts and FS multipliers the sliders offer, in slider order.
// One definition, shared by the sliders, the specs line and the availability
// check. These used to be three separate copies, so a change to the filter
// matrix had to be made in all of them or they would quietly disagree.
//
// The backend answers with the same grid — see `TAP_LADDER` and `TARGET_RATES`
// in `converter/dsp/filter.rs`. A tap count here that is not a rung there gets
// no inventory entry and would read as unavailable.
//
// Settings store the tap count itself, not the slider position: positions
// shift whenever a rung is added, and 1.2.7 added one below the old bottom.
// On top: Auto and Auto Shift, a filter made by formula for each track, on
// one grid or the other (ideal-taps.js; the engine gets Auto + `autoShift`).
// The stored rungs above 30M of 2.0.0 and before are gone from the slider.
export const TAP_PRESETS = [5000, 1000000, 5000000, 10000000, 30000000, 2000000000, 2000000001];
export const FS_PRESETS = [2, 4, 8, 16, 32];

/// The lowest FS a tap count is offered at (filter.rs `min_fs`): every rung
/// and Auto from FS2. (The stored rungs above 30M of 2.0.0 started at FS4/FS8; the
/// pair of functions below stays for a ladder that has such a rung again.)
export function minFs(_taps) {
    return 2;
}

/// Is the pair a setting at all — whatever is installed?
export function offered(taps, fs) {
    return fs >= minFs(taps);
}

/// The FS to move to when the tap slider lands on a rung the FS does not
/// offer: the rung's lowest one. The slider just moved wins.
export function fsForTaps(taps, fs) {
    return offered(taps, fs) ? fs : minFs(taps);
}

/// The tap count to move to when the FS slider lands where the rung is not
/// offered: the longest rung offered there.
export function tapsForFs(taps, fs) {
    if (offered(taps, fs)) return taps;
    return [...TAP_PRESETS].reverse().find(t => t <= taps && offered(t, fs));
}

// What a saved tap-slider position meant before 1.2.7, when settings stored
// the position rather than the tap count. Position 0 was 1M then and is 5k now,
// so an old position read against the new ladder would quietly move every
// returning user one rung down.
const TAP_PRESETS_BEFORE_1_2_7 = [1000000, 5000000, 10000000, 30000000];

/// Slider position for a saved setting, or null when there is nothing usable.
export function tapIndexFromSaved(s) {
    const count = parseInt(s.convTapCount);
    if (TAP_PRESETS.includes(count)) return TAP_PRESETS.indexOf(count);
    // A stored rung above 30M (gone in 2.0.1): Auto Shift, the
    // track's own filter on the grid the stored rungs had.
    if (count > 30000000) return TAP_PRESETS.indexOf(2000000001);
    if (s.convTaps !== undefined && s.convTaps !== null) {
        const old = parseInt(s.convTaps);
        if (Number.isInteger(old)) {
            const taps = TAP_PRESETS_BEFORE_1_2_7[Math.min(Math.max(old, 0), 3)];
            return TAP_PRESETS.indexOf(taps);
        }
    }
    return null;
}

// The two source families. Output rate = family base x FS multiplier.
const FAMILY_BASES = [44100, 48000];

// What a working install should land on: FS8 is the design point the filter
// matrix is built around and what the ready-made bundles ship.
const PREFERRED_FS = 8;

export const inventory = {
    // False until the backend has answered. While false every combination
    // reads as available: see loadFilterInventory().
    known: false,
    // taps -> Map(outputRateHz -> { linear, minimum })
    cells: new Map(),
};

/// Ask the backend what is on disk. Safe to call more than once.
export async function loadFilterInventory() {
    try {
        // Resolved here rather than at module scope so the pure decision
        // functions below can be exercised outside a Tauri shell.
        const r = JSON.parse(await window.__TAURI__.core.invoke('filter_inventory'));
        inventory.cells.clear();
        for (const e of r.present || []) {
            if (!inventory.cells.has(e.taps)) inventory.cells.set(e.taps, new Map());
            inventory.cells.get(e.taps).set(e.rate, {
                linear: !!e.linear,
                minimum: !!e.minimum
            });
        }
        inventory.known = true;
    } catch (e) {
        // The probe failed. Leave `known` false, which makes every combination
        // read as available, and change nothing the user had selected.
        //
        // That direction is the safe one: a wrong "you have this" costs a
        // pre-flight error naming the exact file, which is the behaviour
        // without this module at all. A wrong "you don't" would hide filters
        // the user really has and silently move them off their own settings.
        inventory.known = false;
    }
    return inventory.known;
}

/// Does this installation have any filter at all?
export function anyFiltersInstalled() {
    return !inventory.known || inventory.cells.size > 0;
}

/// Can we convert at `taps` and this FS multiplier?
///
/// True when either source family is covered: a pack split by rate family (the
/// 30M ones) leaves the other family missing, and that is caught per-file by
/// the pre-flight check, which knows the actual source rates. Here we only
/// know the multiplier, so "some family works" is the strongest honest answer.
///
/// `needMinimum` demands the minimum-phase blob as well — Hybrid-Phase renders
/// both branches in full, so half a pair is not enough for it.
export function comboAvailable(taps, fs, needMinimum) {
    if (!offered(taps, fs)) return false;
    // Auto (the top position) plays a filter made by formula: no file to have.
    if (taps === 2000000000 || taps === 2000000001) return true;
    if (!inventory.known) return true;
    const rates = inventory.cells.get(taps);
    if (!rates) return false;
    return FAMILY_BASES.some(base => {
        const c = rates.get(base * fs);
        return !!c && c.linear && (!needMinimum || c.minimum);
    });
}

/// Is this tap count usable at any multiplier?
export function tapsAvailable(taps, needMinimum) {
    if (!inventory.known) return true;
    return FS_PRESETS.some(fs => comboAvailable(taps, fs, needMinimum));
}

