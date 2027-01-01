// The filter's resolution is always Auto (Anton 26.12.2026): each track plays
// the longest filter it can use, and the player lowers it by itself when the
// computer cannot keep up. The listener picks only the grid: Auto S (the
// default) or Auto. The stored rungs (5k .. 30M) are the player's, to step
// down to; a custom .npy filter stays.
//
// The hidden slider #convTapSlider still holds the setting, as a position of
// the ladder (inventory.js TAP_PRESETS): everything reads it there.

import { TAP_PRESETS } from './inventory.js';
import { IDEAL_SLOT, IDEAL_SHIFT_SLOT, idealName, isIdealSlot } from './ideal-taps.js';
import { t } from './i18n.js';

/// The one move to Auto S was made.
export const MOVED_KEY = 'auraAutoTaps';

export const AUTO = TAP_PRESETS.indexOf(IDEAL_SLOT);
export const AUTO_S = TAP_PRESETS.indexOf(IDEAL_SHIFT_SLOT);

/// What a start does with the restored position: { to, tell }. Everyone goes
/// to Auto S once, plain Auto too; after that Auto and Auto S stay as chosen
/// and a stored rung (an old settings file put back) is Auto S again. `tell`:
/// the filter that played changed, so the listener is told.
export function settle({ index, moved, custom, saved }) {
    const auto = index === AUTO || index === AUTO_S;
    const to = moved && auto ? index : AUTO_S;
    return { to, tell: !!saved && !custom && to !== index };
}

const nameOf = index => {
    const n = TAP_PRESETS[index];
    return isIdealSlot(n) ? idealName(n) : n >= 1e6 ? `${n / 1e6}M` : `${n / 1000}k`;
};

function notice(from) {
    const bar = document.createElement('div');
    bar.className = 'crp-bar usg-bar';
    bar.setAttribute('role', 'status');
    const text = document.createElement('span');
    text.className = 'crp-bar-text';
    text.textContent = t('autoTaps.moved', { from: nameOf(from) });
    const ok = document.createElement('button');
    ok.type = 'button';
    ok.className = 'crp-btn crp-primary';
    ok.textContent = t('usage.ok');
    ok.addEventListener('click', () => bar.remove());
    bar.append(text, ok);
    document.body.appendChild(bar);
}

/// At the start, once the settings are back and before the player gets the
/// rack. `saved`: there were settings to restore; `save` keeps the move.
export function initAutoTaps({ custom, saved, save }) {
    const slider = document.getElementById('convTapSlider');
    if (!slider) return;
    const index = Math.min(Math.max(0, parseInt(slider.value) || 0), TAP_PRESETS.length - 1);
    let moved = false;
    try { moved = localStorage.getItem(MOVED_KEY) === '1'; } catch (_) {}
    const { to, tell } = settle({ index, moved, custom, saved });
    if (to !== index) { slider.value = String(to); save(); }
    try { localStorage.setItem(MOVED_KEY, '1'); } catch (_) {}
    if (tell) notice(index);
}
