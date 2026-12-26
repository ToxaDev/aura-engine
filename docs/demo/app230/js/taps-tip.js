// Tooltip for the player's taps chip: the filter size and how the player
// upsamples with it — one polyphase convolution, or (status `upsampler`, the
// short chain) the filter at the source rate and a short exact interpolator.

import { t } from './i18n.js';
import { IDEAL_SLOT_LABEL, idealTip, isTrackSize } from './ideal-taps.js';

/// The taps chip's tooltip for the audible chain `aud` (status.audible).
export function buildTapsTip(aud) {
    const parts = [];
    const ideal = aud.taps === IDEAL_SLOT_LABEL || isTrackSize(aud.taps) ? idealTip() : null;
    if (ideal) parts.push(ideal);
    else if (aud.taps) parts.push(t('taps.size', { taps: aud.taps }));
    if (aud.upsampler) {
        parts.push(t('taps.multistage', { up: aud.upsampler }));
    } else {
        parts.push(t('taps.ratio'));
    }
    return parts.join(' ');
}
