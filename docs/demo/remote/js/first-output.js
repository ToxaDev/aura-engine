// The first start's output (Anton 1.01.2027): the outputs plugged in are
// looked over, the best one is picked and the FS set to the highest it takes.
// Once, on a start with no saved settings; the listener's own choice is
// never touched.
//
// Rates alone do not tell the best: a monitor or a virtual cable may claim
// more than a DAC, and nobody listens through them. So by what it is first:
//   1. a DAC the list of DACs knows (dac-db.js), or of a maker it knows;
//   2. another USB output that takes at least as much as the default does,
//      and more than 48 kHz (a headset does not win);
//   3. else the system default stays, whatever it is.
// Among several the highest rate, then the default, then the system's order.

import { FS_PRESETS } from './inventory.js';
import { tidyDeviceName } from './dac-db.js';
import { t } from './i18n.js';

/// The highest FS the first start sets: ×32 is for DSD, and no FLAC holds it.
const TOP_FS = 16;
/// How long the outputs may take to answer.
const SCAN_MS = 8000;

const top = o => Math.max(0, ...(o?.rates || []));

/// The output to play through: one of `outs`, or null with none at all.
export function bestOutput(outs) {
    const def = outs.find(o => o.isDefault) || null;
    const never = o => ['display', 'bluetooth', 'virtual'].includes(o.kind);
    const rank = o => {
        if (never(o)) return 0;
        // A maker's name on the motherboard's own sound says no DAC.
        if (o.label || (o.maker && o.kind !== 'builtin')) return 2;
        return o.kind === 'usb' && top(o) > 48000 && top(o) >= top(def) ? 1 : 0;
    };
    const ranked = outs.filter(o => rank(o) > 0)
        .sort((a, b) => rank(b) - rank(a) || top(b) - top(a) || Number(!!b.isDefault) - Number(!!a.isDefault));
    return ranked[0] || def;
}

/// The highest FS `o` takes in either family, or 0 when its rates are not
/// known (the FS stays as shipped). An output of 48 kHz at most: the lowest.
export function fsFor(o) {
    const rates = o?.rates || [];
    if (!rates.length) return 0;
    const fit = FS_PRESETS.filter(fs => fs <= TOP_FS && (rates.includes(44100 * fs) || rates.includes(48000 * fs)));
    return fit.length ? Math.max(...fit) : FS_PRESETS[0];
}

/// Says what was picked, once no other notice stands in the same place.
function notice(text) {
    const show = () => {
        if ([...document.querySelectorAll('.crp-bar')].some(b => !b.hidden)) { setTimeout(show, 1000); return; }
        const bar = document.createElement('div');
        bar.className = 'crp-bar usg-bar';
        bar.setAttribute('role', 'status');
        const p = document.createElement('span');
        p.className = 'crp-bar-text';
        p.textContent = text;
        const ok = document.createElement('button');
        ok.type = 'button';
        ok.className = 'crp-btn crp-primary';
        ok.textContent = t('usage.ok');
        ok.addEventListener('click', () => bar.remove());
        bar.append(p, ok);
        document.body.appendChild(bar);
    };
    setTimeout(show, 3000);
}

/// `player`: { firstOutputInfo, outputChosen, pickOutput } of player.js.
export async function firstOutput({ firstOutputInfo, outputChosen, pickOutput }) {
    try {
        const slider = document.getElementById('convFsSlider');
        if (!slider || outputChosen()) return;
        const shipped = slider.value;
        const late = new Promise((_, no) => setTimeout(() => no(new Error('no answer')), SCAN_MS));
        const outs = await Promise.race([firstOutputInfo(), late]);
        const o = bestOutput(outs);
        // Set by hand while the outputs answered: that stays.
        if (!o || outputChosen() || slider.value !== shipped) return;
        // The default is followed, not pinned: the system may move it.
        if (!o.isDefault && !pickOutput(o.id)) return;
        const fs = fsFor(o);
        if (fs) {
            slider.value = String(FS_PRESETS.indexOf(fs));
            for (const e of ['input', 'change']) slider.dispatchEvent(new Event(e, { bubbles: true }));
        }
        notice(t('firstOutput.picked', { name: o.label || tidyDeviceName(o.name), fs: fs || FS_PRESETS[Number(shipped)] }));
    } catch (e) {
        console.warn('[first output] the shipped settings stay:', e);
    }
}
