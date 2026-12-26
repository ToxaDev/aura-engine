// Anonymous usage counts in the page: the minute clock, the sends, the one
// notice, and the switch (in the report window, crash-report.js). What is
// sent and when: usage-stats-core.js.

import { createUsageMeter, osOf, SEND_EVERY_MIN, playKeys, convKeys, windowKey, keyPart, KEY_RE } from './usage-stats-core.js';
import { uiPackInfo } from './ui-pack.js';
import { playerPlaying, playerStatus, collectPlayerSettings } from './player.js';
import { growingMeta } from './radio.js';
import { radioPlays } from './rackstrip.js';
import { t } from './i18n.js';

const PRIVACY_URL = 'https://aura-engine.app/privacy.html';
/// The notice waits this long after the start, behind the tours and the
/// report offer.
const NOTICE_AFTER_MS = 30_000;

async function post(url, text) {
    // text/plain: a plain request, no CORS question before it.
    const r = await fetch(url, { method: 'POST', headers: { 'content-type': 'text/plain' }, body: text, keepalive: true });
    return r.ok;
}

async function about() {
    const info = await uiPackInfo();
    let version = info?.version;
    if (!version) version = await window.__TAURI__?.app?.getVersion?.().catch(() => '');
    return { version: version || '', patch: info?.patch || 0, os: osOf(navigator.userAgent) };
}

let meter = null;
function getMeter() {
    if (!meter) meter = createUsageMeter({ storage: localStorage, post, about });
    return meter;
}

export const usageEnabled = () => getMeter().enabled();

export function setUsageEnabled(on) {
    const m = getMeter();
    m.setEnabled(on);
    // In the remote the streamer itself sends (apps/streamer/src/usage.rs),
    // from the same store: the phone's browser sends nothing.
    if (on && !window.__AURA_REMOTE__) m.send();
}

function el(tag, cls, text) {
    const e = document.createElement(tag);
    if (cls) e.className = cls;
    if (text !== undefined) e.textContent = text;
    return e;
}

/// What was in use this minute: the chain while music plays, the window's
/// look, the library section on screen, the app's other windows open.
async function minuteKeys(playing) {
    const keys = [];
    try { if (playing) keys.push(...playKeys(collectPlayerSettings(), !!radioPlays(playerStatus()) && !growingMeta(playerStatus()))); } catch (_) {}
    // The Library look (landscape.js puts this class on the body).
    keys.push(document.body.classList.contains('win-landscape') ? 'w:library' : 'w:compact');
    if (!document.hidden) {
        for (const ml of document.querySelectorAll('.ml[data-tab]')) {
            if (!ml.getClientRects().length) continue;
            const k = `s:${keyPart(ml.dataset.tab)}`;
            if (KEY_RE.test(k) && !keys.includes(k)) keys.push(k);
        }
    }
    try {
        const all = (await window.__TAURI__?.window?.getAllWindows?.()) || [];
        for (const w of all) {
            const k = windowKey(w.label);
            if (k && !keys.includes(k)) keys.push(k);
        }
    } catch (_) {}
    return keys;
}

function showNotice(m) {
    if (m.noticed() || !m.enabled()) return;
    // Not over the report offer: after it.
    if ([...document.querySelectorAll('.crp-bar')].some(b => !b.hidden)) {
        setTimeout(() => showNotice(m), 10_000);
        return;
    }
    const bar = el('div', 'crp-bar usg-bar');
    bar.setAttribute('role', 'status');
    const text = el('span', 'crp-bar-text', t('usage.notice'));
    const privacy = el('a', 'usg-link', t('usage.privacy'));
    privacy.href = PRIVACY_URL;
    privacy.target = '_blank';
    privacy.rel = 'noopener';
    privacy.addEventListener('click', e => {
        const shell = window.__TAURI__?.shell;
        if (!shell) return;   // the remote: the browser opens it
        e.preventDefault();
        shell.open(PRIVACY_URL);
    });
    const done = () => { m.setNoticed(); bar.remove(); };
    const ok = el('button', 'crp-btn crp-primary', t('usage.ok'));
    ok.type = 'button';
    ok.addEventListener('click', done);
    const off = el('button', 'crp-btn', t('usage.off'));
    off.type = 'button';
    off.addEventListener('click', () => {
        setUsageEnabled(false);
        m.setNoticed();
        text.textContent = t('usage.offDone');
        const close = el('button', 'crp-btn', t('usage.close'));
        close.type = 'button';
        close.addEventListener('click', () => bar.remove());
        privacy.remove();
        off.remove();
        ok.replaceWith(close);
    });
    bar.append(text, privacy, off, ok);
    document.body.appendChild(bar);
}

export function initUsageStats() {
    const m = getMeter();
    // The remote (a phone's browser, web/remote/shim.js): the streamer counts
    // and sends (apps/streamer/src/usage.rs); the page only shows the one
    // notice, its store being the streamer's.
    if (window.__AURA_REMOTE__) {
        setTimeout(() => showNotice(m), NOTICE_AFTER_MS);
        return;
    }
    m.send();
    let minutes = 0;
    setInterval(async () => {
        const playing = playerPlaying();
        m.minute(playing, await minuteKeys(playing));
        if (++minutes % SEND_EVERY_MIN === 0) m.send();
    }, 60_000);
    // A conversion batch started (converter.js): counted, not timed.
    window.__auraUsage = {
        conversion(c) {
            try {
                m.add(convKeys(c));
                const files = Math.max(0, Math.floor(Number(c?.files) || 0));
                if (files) m.add(['c:files'], files);
            } catch (_) {}
        },
    };
    setTimeout(() => showNotice(m), NOTICE_AFTER_MS);
}
