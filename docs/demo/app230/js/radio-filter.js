// The radio's filter (Anton 26.12.2026). A station has no end, so Auto cannot
// size a filter for it: it plays a 10M or a 30M one, which the program makes
// on this computer, once, with no download. The first start of the radio asks
// which, shows the making, and then the station plays. Tracks stay on Auto.

import { t } from './i18n.js';
import { inventory, loadFilterInventory, FS_PRESETS } from './inventory.js';
import { isIdealSlot } from './ideal-taps.js';
import { auraUrl } from './aura-url.js';

/// The length chosen, kept: '10000000' or '30000000'.
export const RADIO_TAPS_KEY = 'auraRadioTaps';
export const RADIO_TAPS = [10000000, 30000000];

/// The length chosen for the radio; 0 when never asked.
export function radioTaps() {
    let n = 0;
    try { n = Number(localStorage.getItem(RADIO_TAPS_KEY)); } catch (_) {}
    return RADIO_TAPS.includes(n) ? n : 0;
}

/// What a start of the radio does: 'play', 'ask', or 'make' the length chosen
/// (another FS than it was made for). `has(taps)`: its files are here.
export function radioStep({ chosen, auto, bitPerfect, known, has }) {
    if (bitPerfect || !auto || !known) return 'play';
    if (chosen) return has(chosen) ? 'play' : 'make';
    return RADIO_TAPS.some(has) ? 'play' : 'ask';
}

/// Both phases of `taps` at ×`fs` for both families of rates.
export function pairHere(cells, taps, fs) {
    const rates = cells.get(taps);
    return [44100, 48000].every(f => { const c = rates?.get(f * fs); return !!c && c.linear && c.minimum; });
}

/// What the filters of `taps` take on the disk, as the listener reads it:
/// three files for each family of rates, 8 bytes a tap.
export const diskText = taps => { const mb = taps * 48 / 1e6; return mb >= 1000 ? `${(mb / 1000).toFixed(1)} GB` : `${mb} MB`; };

const el = (tag, cls, text) => {
    const e = document.createElement(tag);
    if (cls) e.className = cls;
    if (text !== undefined) e.textContent = text;
    return e;
};
const button = (text, cls, fn) => {
    const b = el('button', cls, text);
    b.type = 'button';
    b.addEventListener('click', fn);
    return b;
};
const sleep = ms => new Promise(r => setTimeout(r, ms));
const short = n => `${n / 1e6}M`;

let open = null;   // the answer the open window owes

/// Before the radio starts: true when it may play now. `s`: the rack as the
/// player gets it (`collectPlayerSettings`), `fs`: the FS the device plays.
export function radioReady(call, s, fs = s.fsMultiplier) {
    if (open) return open;
    const has = taps => pairHere(inventory.cells, taps, fs);
    const step = radioStep({
        chosen: radioTaps(), auto: isIdealSlot(s.taps), bitPerfect: s.mode === 'direct',
        known: inventory.known && FS_PRESETS.includes(fs), has,
    });
    if (step === 'play') return Promise.resolve(true);
    open = ask(call, s, fs, step === 'make' ? radioTaps() : 0).finally(() => { open = null; });
    return open;
}

function ask(call, s, fs, now) {
    return new Promise(resolve => {
        const shade = el('div', 'crp-shade');
        const win = el('div', 'crp-win rf-win');
        win.setAttribute('role', 'dialog');
        win.setAttribute('aria-modal', 'true');
        shade.appendChild(win);
        let making = false, ended = false;
        const end = ok => {
            if (ended) return;
            ended = true;
            document.removeEventListener('keydown', key, true);
            shade.remove();
            resolve(ok);
        };
        const cancel = () => {
            if (making) call('filters_cancel', {}).catch(() => {});
            end(false);
        };
        function key(e) {
            if (e.key !== 'Escape') return;
            e.preventDefault();
            e.stopPropagation();
            cancel();
        }
        document.addEventListener('keydown', key, true);

        const question = error => {
            making = false;
            win.textContent = '';
            win.appendChild(el('h3', 'crp-title', t('radioFilter.title')));
            win.appendChild(el('p', 'rf-text', t('radioFilter.why')));
            if (error) win.appendChild(el('p', 'rf-error', `${t('radioFilter.failed')} ${error}`));
            let taps = radioTaps() || 30000000;
            const box = el('div', 'rf-choices');
            for (const n of RADIO_TAPS) {
                const row = el('label', 'rf-choice');
                const r = el('input');
                r.type = 'radio';
                r.name = 'rf-taps';
                r.checked = n === taps;
                r.addEventListener('change', () => { taps = n; });
                row.append(r, el('b', '', t('radioFilter.taps', { taps: short(n) })), el('span', '', t('radioFilter.disk', { size: diskText(n) })));
                box.appendChild(row);
            }
            win.appendChild(box);
            win.appendChild(el('p', 'rf-only', t('radioFilter.only')));
            const row = el('div', 'crp-row');
            const go = button(t('radioFilter.make'), 'crp-btn crp-primary', () => make(taps));
            row.append(button(t('radioFilter.cancel'), 'crp-btn', cancel), go);
            win.appendChild(row);
            go.focus?.();
        };

        const make = async taps => {
            making = true;
            win.textContent = '';
            win.appendChild(el('h3', 'crp-title', t('radioFilter.making', { taps: short(taps) })));
            const bar = el('div', 'rf-bar');
            const fill = el('i');
            bar.appendChild(fill);
            const pct = el('p', 'rf-text', '0 %');
            const row = el('div', 'crp-row');
            row.appendChild(button(t('radioFilter.cancel'), 'crp-btn', cancel));
            win.append(bar, pct, row);
            try {
                await call('filters_make', { taps, fs, odd: !s.autoShift });
                for (;;) {
                    if (ended) return;
                    const st = await (await fetch(auraUrl('/filters/status'), { cache: 'no-store' })).json();
                    if (st.phase === 'done') break;
                    if (st.phase === 'cancelled') return end(false);
                    if (st.phase === 'error') throw new Error(st.error || '');
                    const p = st.total ? Math.min(100, Math.round(100 * st.done / st.total)) : 0;
                    fill.style.width = `${p}%`;
                    pct.textContent = `${p} %`;
                    await sleep(250);
                }
            } catch (e) {
                if (!ended) question(String(e?.message || e));
                return;
            }
            try { localStorage.setItem(RADIO_TAPS_KEY, String(taps)); } catch (_) {}
            await loadFilterInventory();
            end(true);
        };

        document.body.appendChild(shade);
        if (now) make(now); else question();
    });
}
