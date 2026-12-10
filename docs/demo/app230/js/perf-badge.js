// The load badge beside the version: this app's share of the processor and of
// the video card over the last 3 seconds, and the memory it holds now, as perf.rs
// measures them each second.
// Faint like the version beside it; a click opens the load window (perf.html).

import { PERF_TIPS, loadText, ramText, netText } from './perf-core.js';
import { t } from './i18n.js';

const T = () => window.__TAURI__;

// Seconds the badge's processor and card numbers are averaged over.
export const BADGE_AVG_S = 3;

// The mean of `key` over `samples` (0 for none).
export function mean(samples, key) {
    if (!samples.length) return 0;
    return samples.reduce((a, s) => a + (Number(s[key]) || 0), 0) / samples.length;
}

/// The head's quiet strip (Anton 23.11): the load badge, then the ? (tour.js)
/// and the bug (crash-report.js) in one capsule, so none of them moves about
/// on its own. Made by whichever of the three comes first; inside the version
/// line, right after the number, before the update badge (update.js appends
/// it). Their order is the stylesheet's (perf.css), not the order they come in.
export function headCap() {
    let cap = document.getElementById('headCap');
    if (cap) return cap;
    const host = document.getElementById('appVersion');
    if (!host) return null;
    cap = document.createElement('span');
    cap.id = 'headCap';
    cap.className = 'hd-cap';
    const sep = document.createElement('i');
    sep.className = 'hd-sep';
    sep.setAttribute('aria-hidden', 'true');
    cap.appendChild(sep);
    const text = host.firstChild && host.firstChild.nodeType === 3 ? host.firstChild : null;
    host.insertBefore(cap, text ? text.nextSibling : host.firstChild);
    return cap;
}

export function initPerfBadge() {
    const host = headCap();
    if (!host || document.getElementById('perfBadge')) return;
    const b = document.createElement('button');
    b.type = 'button';
    b.id = 'perfBadge';
    b.className = 'perf-badge';
    b.setAttribute('aria-label', t('perf.badge'));
    b.innerHTML =
        `<span class="pb-part" data-tip="${PERF_TIPS.cpu}"><span class="pb-k">CPU</span><span class="pb-v" id="perfCpu">–</span></span>` +
        '<span class="pb-sep" aria-hidden="true"></span>' +
        `<span class="pb-part" data-tip="${PERF_TIPS.gpu}"><span class="pb-k">GPU</span><span class="pb-v" id="perfGpu">–</span></span>` +
        '<span class="pb-sep" aria-hidden="true"></span>' +
        `<span class="pb-part" data-tip="${PERF_TIPS.ram}"><span class="pb-k">RAM</span><span class="pb-v" id="perfRam">–</span></span>`;
    host.insertBefore(b, host.firstChild);

    b.addEventListener('click', e => {
        if (e.detail > 0) b.blur();   // Space stays the player's
        T()?.core?.invoke('perf_open').catch(() => {});
    });

    const cpu = b.querySelector('#perfCpu');
    const gpu = b.querySelector('#perfGpu');
    const ram = b.querySelector('#perfRam');
    // The processor and the card over the last few seconds, not the last one:
    // background work comes in bursts, and a per-second number jumped about
    // too fast to read. The graphs in the load window keep every second.
    const recent = [];
    const show = s => {
        if (!s) return;
        recent.push(s);
        if (recent.length > BADGE_AVG_S) recent.shift();
        cpu.textContent = loadText(mean(recent, 'cpu'));
        gpu.textContent = loadText(mean(recent, 'gpu'));
        ram.textContent = ramText(s.ram);
    };
    T()?.core?.invoke('perf_history').then(h => (h?.samples || []).slice(-BADGE_AVG_S).forEach(show)).catch(() => {});
    T()?.event?.listen('perf:tick', e => show(e.payload)).catch?.(() => {});

    // Soulseek, once it is in use: the speed and the peers sending.
    T()?.event?.listen('courier:net', e => showNet(b, e.payload)).catch?.(() => {});
}

/// The badge's NET part: made on Soulseek's first tick, then kept up.
export function showNet(b, tick) {
    let v = b.querySelector('#perfNet');
    if (!v) {
        b.insertAdjacentHTML('beforeend',
            '<span class="pb-sep" aria-hidden="true"></span>' +
            `<span class="pb-part pb-net" data-tip="${PERF_TIPS.net}"><span class="pb-k">NET</span><span class="pb-v" id="perfNet">–</span></span>`);
        v = b.querySelector('#perfNet');
    }
    const s = tick?.sample || {};
    const peers = Number(s.peers) || 0;
    v.textContent = peers ? `${netText(s.speed)} · ${peers}` : netText(0);
    v.parentElement.classList.toggle('on', (Number(s.speed) || 0) > 0);
}
