// In-app update UI.
//
// Initialised from main.js after boot (~2 s delay). On a non-enabled build
// (no AURA_RELEASE_BUILD and no AURA_UPDATE_TEST_FEED) the check returns
// { enabled: false } and this module does nothing.
//
// Flow:
//   1. invoke('update_check')  → show badge + modal (if available, not skipped)
//   2. "Update now"            → invoke('update_install') + poll /update/status
//   3. App relaunches itself   → the modal is never seen again
//
// With no newer app, the check may offer an interface update for this one
// (result.ui_pack): the same badge and dialog in its own words, installed
// with invoke('ui_pack_install'). An app update always wins. It needs no
// restart: the page loads again from it and the music plays on. With the
// menu's tick on (the default) it goes in by itself (ui-pack.js autoStep);
// only the badge says so until then.
//
// The check is made again every few hours: a player left on for days learns
// of an update too.

import { state } from './state.js';
import { uiOffer, uiSkipKey, uiOfferTexts, autoUi, autoStep, onAir, ASK_SECONDS, LATER_MS } from './ui-pack.js';
import { auraUrl } from './aura-url.js';
import { t as tr } from './i18n.js';

const { invoke } = window.__TAURI__.core;
const { shell } = window.__TAURI__;

// ── state ─────────────────────────────────────────────────────────────────

let _checkResult  = null;   // the last update_check() response
let _ui           = null;   // the interface update offered (uiOffer), when no app update is
let _pollTimer    = null;   // setInterval for /update/status
let _busyTimer    = null;   // setInterval re-reading the conversion flag while the modal is open
let _installing   = false;  // from "Update now" until an error: the modal cannot be closed
let _shownKey     = null;   // the update the dialog came up for by itself
let _lastTouch    = Date.now();
let _autoAfter    = 0;      // not by itself before this (a try that failed)

const CHECK_EVERY_MS = 6 * 3600_000;
const AUTO_LOOK_MS   = 1000;

/// When this copy cannot replace itself (`install: false` — a folder it
/// cannot write, an app run from the disk image, a Linux build that is
/// neither an AppImage nor a .deb), the dialog offers the download page
/// instead of "Update now", and `install_note` says why.
function pageOnly(info) {
    return !_ui && !!info && info.install === false;
}

/// The streamer answers the same check for itself (product "streamer"):
/// its web remote shows this dialog, the server updates and comes back.
const isStreamer = (info) => info?.product === 'streamer';
const productName = (info) => (isStreamer(info) ? 'Aura Streamer' : 'Aura Engine');

/// The line under the title for an app update.
function versionLine(info) {
    if (pageOnly(info)) {
        const line = tr('update.available', { product: productName(info), version: info.version, current: info.current });
        return info.install_note ? `${line} ${info.install_note}` : line;
    }
    const line = tr('update.ready', { product: productName(info), version: info.version, current: info.current });
    // The streamer stops playing while it replaces itself and comes back.
    if (isStreamer(info)) return `${line} ${tr('update.playbackStops')}`;
    // A .deb is installed by the system, which asks for the password.
    return info.install_kind === 'deb' ? `${line} ${tr('update.askPassword')}` : line;
}

// ── public entry point ────────────────────────────────────────────────────

/// Called from main.js after boot with a ~2 s delay.
export async function initUpdateChecker() {
    setInterval(() => { check(true); }, CHECK_EVERY_MS);
    for (const ev of ['pointerdown', 'pointermove', 'wheel', 'keydown']) {
        window.addEventListener(ev, () => { _lastTouch = Date.now(); }, { capture: true, passive: true });
    }
    setInterval(autoInstall, AUTO_LOOK_MS);
    await check(false);
}

const dialogOpen = () => {
    const m = document.getElementById('upModal');
    return !!m && !m.classList.contains('up-hidden');
};
const fullScreen = () => document.body.classList.contains('fullview');

/// The interface update goes in by itself (autoStep says when).
let _air = null, _looking = false;
async function autoInstall() {
    if (!_ui || _installing || _looking || !autoUi() || Date.now() < _autoAfter) { if (!_looking) _air = null; return; }
    _looking = true;
    try {
        const before = _air;
        _air = onAir(await invoke('player_status').catch(() => null), before);
        const step = autoStep({
            on: autoUi(), skipped: isSkipped(uiSkipKey(_ui)), idleMs: Date.now() - _lastTouch,
            converting: !!state.convIsConverting, dialog: dialogOpen(), full: fullScreen(), air: _air, before,
        });
        if (step === 'ask') { openModal(_checkResult); startCountdown(startInstall); }
        if (step !== 'now') return;
        // The page goes with it; still here much later, it did not work.
        _autoAfter = Date.now() + CHECK_EVERY_MS;
        await invoke('ui_pack_install', { quiet: true });
    } catch (_) {
        // Another window open, a filter being made: looked at again soon.
        _autoAfter = Date.now() + 60_000;
    } finally {
        _looking = false;
    }
}

// ── the countdown ─────────────────────────────────────────────────────────

/// The open dialog presses its own "Update now" when the seconds are over,
/// unless it is closed first ("Later", Esc): then it comes back in a while.
let _count = null;
function startCountdown(go) {
    let left = ASK_SECONDS;
    const show = () => {
        const b = document.getElementById('upBtnNow');
        if (b) b.textContent = `${tr('update.now')} (${left})`;
    };
    show();
    _count = setInterval(() => {
        if (--left > 0) { show(); return; }
        endCountdown();
        go();
    }, 1000);
}
function endCountdown() {
    if (!_count) return false;
    clearInterval(_count);
    _count = null;
    return true;
}

/// The remote's page, older than its streamer's interface: the same dialog
/// asks before it loads again (web/remote/remote.js). Resolves to whether to.
let _reloadAsk = null;
export function askReload() {
    if (dialogOpen()) return Promise.resolve(false);
    return new Promise(done => {
        _reloadAsk = done;
        buildModal();
        const set = (id, text) => { const e = document.getElementById(id); if (e) e.textContent = text; };
        set('upDialogTitle', tr('update.uiTitle'));
        set('upVersionLine', tr('update.pageReload'));
        set('upNotes', '');
        document.getElementById('upBtnSkip').style.display = 'none';
        document.getElementById('upMainBtns').style.display = '';
        document.getElementById('upBtnNow').disabled = false;
        document.getElementById('upModal').classList.remove('up-hidden');
        startCountdown(() => answerReload(true));
    });
}
function answerReload(yes) {
    const done = _reloadAsk;
    if (!done) return false;
    _reloadAsk = null;
    closeModal();
    const skip = document.getElementById('upBtnSkip');
    if (skip) skip.style.display = '';
    done(yes);
    return true;
}

/// Asks for updates; `again`: anew, not the answer of the last time.
async function check(again) {
    // The dialog works from the answer it was opened with.
    if (_installing || dialogOpen()) return;
    let result;
    try {
        result = await invoke('update_check', { refresh: again });
    } catch (e) {
        // Network errors are silent; do nothing.
        return;
    }

    if (!result || !result.enabled || _installing || dialogOpen()) return;
    _checkResult = result;
    _ui = uiOffer(result);
    if (!result.available && !_ui) return;

    // Show the update badge.
    showBadge(result);

    // The dialog comes up by itself once for each update, unless the user
    // skipped it; not over the full screen (the next check then), nor for an
    // interface update that goes in by itself.
    const key = skipKey(result);
    if (_shownKey !== key && !isSkipped(key) && !fullScreen() && !(_ui && autoUi())) {
        _shownKey = key;
        openModal(result);
    }
}

// ── badge ─────────────────────────────────────────────────────────────────

function showBadge(info) {
    const versionEl = document.getElementById('appVersion');
    if (!versionEl) return;

    // Remove any previous badge.
    const prev = document.getElementById('upBadge');
    if (prev) prev.remove();

    const badge = document.createElement('span');
    badge.id = 'upBadge';
    badge.title = _ui
        ? uiOfferTexts(_ui).badge
        : tr('update.badgeTap', { product: productName(info), version: info.version });
    badge.setAttribute('aria-label', badge.title);
    badge.setAttribute('role', 'button');
    badge.setAttribute('tabindex', '0');
    // Up-arrow SVG
    badge.innerHTML =
        '<svg width="8" height="9" viewBox="0 0 8 9" fill="none"' +
        ' xmlns="http://www.w3.org/2000/svg" aria-hidden="true">' +
        '<path d="M4 1v7M1 4l3-3 3 3" stroke="currentColor"' +
        ' stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>' +
        '</svg>';

    badge.addEventListener('click', () => openModal(_checkResult));
    badge.addEventListener('keydown', (e) => {
        if (e.key === 'Enter' || e.key === ' ') {
            e.preventDefault();
            openModal(_checkResult);
        }
    });

    // Inside the version line, right after the number: the line spans the
    // panel's width, so a badge placed after the line lands at the far right.
    versionEl.appendChild(badge);
}

// ── modal ─────────────────────────────────────────────────────────────────

function buildModal() {
    if (document.getElementById('upModal')) return;

    const overlay = document.createElement('div');
    overlay.id = 'upModal';
    overlay.className = 'up-hidden';
    // Block drag-to-move so the frameless title bar doesn't respond.
    overlay.style.webkitAppRegion = 'no-drag';

    overlay.innerHTML =
        '<div id="upDialog" role="dialog" aria-modal="true"' +
        ' aria-labelledby="upDialogTitle">' +
        '  <p class="up-title" id="upDialogTitle">' + tr('update.title') + '</p>' +
        '  <p class="up-versions" id="upVersionLine"></p>' +
        '  <div id="upNotes" class="up-notes"></div>' +
        '  <div id="upProgress" style="display:none">' +
        '    <div id="upProgressBar"><div id="upProgressFill"></div></div>' +
        '    <div id="upProgressLabel"></div>' +
        '  </div>' +
        '  <div id="upErrorArea" style="display:none">' +
        '    <p class="up-title" id="upDialogTitle2">' + tr('update.failedTitle') + '</p>' +
        '    <div id="upErrorMsg"></div>' +
        '    <div class="up-btns">' +
        '      <button id="upBtnOpenPage">' + tr('update.openPage') + '</button>' +
        '      <button id="upBtnClose">' + tr('update.close') + '</button>' +
        '    </div>' +
        '  </div>' +
        '  <div class="up-btns" id="upMainBtns">' +
        '    <button id="upBtnSkip">' + tr('update.skip') + '</button>' +
        '    <button id="upBtnLater">' + tr('update.later') + '</button>' +
        '    <button id="upBtnNow">' + tr('update.now') + '</button>' +
        '  </div>' +
        '</div>';

    document.body.appendChild(overlay);

    document.getElementById('upBtnLater').addEventListener('click', closeModal);
    document.getElementById('upBtnSkip').addEventListener('click', () => {
        if (_checkResult) {
            try {
                localStorage.setItem('auraUpdateSkip', skipKey(_checkResult));
            } catch (_) {}
        }
        closeModal();
    });
    document.getElementById('upBtnNow').addEventListener('click', startInstall);
    document.getElementById('upBtnClose').addEventListener('click', closeModal);
    document.getElementById('upBtnOpenPage').addEventListener('click', () => {
        if (_checkResult && _checkResult.url) {
            try { shell.open(_checkResult.url); } catch (_) {}
        }
    });

    // Esc = Later
    overlay.addEventListener('keydown', (e) => {
        if (e.key === 'Escape') { e.stopPropagation(); closeModal(); }
    });
    // Clicks on the overlay backdrop (not the dialog) = Later
    overlay.addEventListener('click', (e) => {
        if (e.target === overlay) closeModal();
    });
}

function openModal(info) {
    if (!info || !(info.available || _ui)) return;
    buildModal();
    resetModalToInfo(info);
    const modal = document.getElementById('upModal');
    modal.classList.remove('up-hidden');
    // A conversion can start or finish while the dialog is open: keep the
    // button in step (a JS flag read, no backend call).
    if (!_busyTimer) _busyTimer = setInterval(refreshInstallButtonState, 500);
    // Focus the dialog for keyboard navigation.
    const btnNow = document.getElementById('upBtnNow');
    if (btnNow) btnNow.focus();
}

function closeModal() {
    // Mid-install the app is about to restart: Esc, the backdrop and every
    // other way out are refused, so nothing can be started behind the dialog.
    if (_installing) return;
    if (endCountdown()) _autoAfter = Date.now() + LATER_MS;
    if (answerReload(false)) return;
    stopPoll();
    if (_busyTimer) { clearInterval(_busyTimer); _busyTimer = null; }
    const modal = document.getElementById('upModal');
    if (modal) modal.classList.add('up-hidden');
}

function resetModalToInfo(info) {
    const titleEl = document.getElementById('upDialogTitle');
    const vl = document.getElementById('upVersionLine');
    const notes = document.getElementById('upNotes');
    const mainBtns = document.getElementById('upMainBtns');
    const progressArea = document.getElementById('upProgress');
    const errorArea = document.getElementById('upErrorArea');

    const ui = _ui ? uiOfferTexts(_ui) : null;
    const skip = document.getElementById('upBtnSkip');
    if (skip) skip.textContent = ui ? ui.skip : tr('update.skip');

    // Restore visibility of elements that showError() may have hidden.
    if (titleEl)    { titleEl.textContent = ui ? ui.title : tr('update.title'); titleEl.style.display = ''; }
    if (vl)         {
        vl.textContent = ui
            ? ui.line
            : versionLine(info);
        vl.style.display = '';
    }
    if (notes)      { if (ui) renderUiNotes(_ui.notes, notes); else renderNotes(info, notes); }
    if (mainBtns)   mainBtns.style.display = '';
    if (progressArea) progressArea.style.display = 'none';
    if (errorArea)  errorArea.style.display = 'none';
    if (notes)      notes.style.display = '';
    const now = document.getElementById('upBtnNow');
    if (now)        now.textContent = pageOnly(info) ? tr('update.openPage') : tr('update.now');

    // While a conversion runs, disable "Update now" with a reason.
    refreshInstallButtonState();
}

/// If a conversion is running, disable "Update now".
function refreshInstallButtonState() {
    const btn = document.getElementById('upBtnNow');
    if (!btn) return;
    // converter.js keeps state.convIsConverting for the whole batch. (The
    // backend refuses an install during a conversion anyway; this makes the
    // button say so before the click.)
    const busy = !!state.convIsConverting;
    btn.disabled = busy;
    btn.title = busy
        ? tr('update.busyConv')
        : '';
}

// ── install flow ──────────────────────────────────────────────────────────

async function startInstall() {
    endCountdown();
    if (answerReload(true)) return;
    if (pageOnly(_checkResult)) {
        try { shell.open(_checkResult.url); } catch (_) {}
        closeModal();
        return;
    }
    refreshInstallButtonState();
    const btn = document.getElementById('upBtnNow');
    if (btn && btn.disabled) return;

    _installing = true;
    showProgressUI(tr('update.connecting'), 0, 0);

    try {
        await invoke(_ui ? 'ui_pack_install' : 'update_install');
    } catch (e) {
        _installing = false;
        showError(String(e));
        return;
    }

    // The backend returned OK; the worker is running. Start polling.
    startPoll();
}

function startPoll() {
    stopPoll();
    _pollTimer = setInterval(pollStatus, 250);
}

function stopPoll() {
    if (_pollTimer !== null) {
        clearInterval(_pollTimer);
        _pollTimer = null;
    }
}

async function pollStatus() {
    let status;
    try {
        const resp = await fetch(auraUrl('/update/status'));
        if (!resp.ok) return;
        status = await resp.json();
    } catch (_) {
        // The streamer gone mid-install: it is restarting.
        if (isStreamer(_checkResult) && _sawWork) waitForStreamer();
        return;
    }
    if (status.phase && status.phase !== 'idle') _sawWork = true;
    if (status.phase === 'restarting' && isStreamer(_checkResult)) { waitForStreamer(); return; }

    const { phase, done, total, error } = status;

    switch (phase) {
        case 'checking':
            setProgressLabel(tr('update.checking'), 0, 0);
            break;
        case 'downloading':
            setProgressLabel(formatDownload(done, total), done, total);
            break;
        case 'verifying':
            setProgressLabel(tr('update.checkingSig'), 0, 0);
            break;
        case 'installing':
            setProgressLabel(tr('update.installing'), 0, 0);
            break;
        case 'restarting':
            setProgressLabel(tr('update.restarting'), 0, 0);
            break;
        case 'error':
            stopPoll();
            _installing = false;
            showError(error || tr('update.unknownError'));
            break;
        default:
            break;
    }
}

/// The streamer restarting: ask who is there until the new version answers,
/// then load the page afresh from it. Three minutes without it is an error.
let _sawWork = false, _waitTimer = null;
function waitForStreamer() {
    if (_waitTimer) return;
    stopPoll();
    setProgressLabel(tr('update.restarting'), 0, 0);
    const want = _checkResult?.version, was = _checkResult?.current, t0 = Date.now();
    _waitTimer = setInterval(async () => {
        try {
            const r = await fetch('/api/whoami', { cache: 'no-store' });
            const v = r.ok ? (await r.json()).version : null;
            if (v && (v === want || (was && v !== was))) {
                clearInterval(_waitTimer); _waitTimer = null;
                setProgressLabel(tr('update.updatedReloading'), 0, 0);
                setTimeout(() => location.reload(), 400);
                return;
            }
        } catch (_) { /* not up yet */ }
        if (Date.now() - t0 > 180000) {
            clearInterval(_waitTimer); _waitTimer = null;
            _installing = false;
            showError(tr('update.streamerGone'));
        }
    }, 1000);
}

function formatDownload(done, total) {
    const mb = (n) => (n / (1024 * 1024)).toFixed(1);
    if (total > 0) {
        return tr('update.downloadingOf', { done: mb(done), total: mb(total) });
    }
    return tr('update.downloading', { size: done > 0 ? mb(done) + ' MB' : '' });
}

function showProgressUI(label, done, total) {
    const mainBtns = document.getElementById('upMainBtns');
    const notes = document.getElementById('upNotes');
    const progressArea = document.getElementById('upProgress');
    const errorArea = document.getElementById('upErrorArea');

    if (mainBtns) mainBtns.style.display = 'none';
    if (notes)    notes.style.display = 'none';
    if (errorArea) errorArea.style.display = 'none';
    if (progressArea) {
        progressArea.style.display = '';
        // Why the dialog does not close now (see closeModal).
        let note = document.getElementById('upProgressNote');
        if (!note) {
            note = document.createElement('div');
            note.id = 'upProgressNote';
            note.style.cssText = 'margin-top:8px;font-size:0.8em;opacity:0.7';
            progressArea.appendChild(note);
        }
        note.textContent = isStreamer(_checkResult)
            ? tr('update.installStreamer')
            : tr(_ui ? 'update.uiInstalling' : 'update.installApp');
    }

    setProgressLabel(label, done, total);
}

function setProgressLabel(label, done, total) {
    const fill = document.getElementById('upProgressFill');
    const lbl  = document.getElementById('upProgressLabel');

    if (lbl) lbl.textContent = label;

    if (fill) {
        if (total > 0) {
            fill.classList.remove('up-indeterminate');
            fill.style.width = Math.round((done / total) * 100) + '%';
        } else {
            fill.classList.add('up-indeterminate');
            fill.style.width = '';
        }
    }
}

function showError(msg) {
    const mainBtns = document.getElementById('upMainBtns');
    const notes = document.getElementById('upNotes');
    const progressArea = document.getElementById('upProgress');
    const errorArea = document.getElementById('upErrorArea');
    const errorMsg = document.getElementById('upErrorMsg');
    const titleEl = document.getElementById('upDialogTitle');
    const vl = document.getElementById('upVersionLine');

    // Strip the trailing technical suffix (e.g. ': signature mismatch') and
    // capitalise so the message reads naturally. Only strip if the tail after
    // the last ': ' is short enough to be a one-phrase technical tag.
    msg = msg.trim();
    const ci = msg.lastIndexOf(': ');
    if (ci > 0 && msg.length - ci < 40) msg = msg.slice(0, ci).trim();
    if (msg.length > 0) msg = msg[0].toUpperCase() + msg.slice(1);
    if (msg && msg[msg.length - 1] !== '.') msg += '.';

    if (mainBtns)    mainBtns.style.display = 'none';
    if (notes)       notes.style.display = 'none';
    if (progressArea) progressArea.style.display = 'none';
    // The tr('update.title') title and version line belong to the ready state.
    if (titleEl)     titleEl.style.display = 'none';
    if (vl)          vl.style.display = 'none';
    if (errorArea)   errorArea.style.display = '';
    if (errorMsg)    errorMsg.textContent = msg;
}

// ── helpers ───────────────────────────────────────────────────────────────

function isSkipped(tag) {
    try {
        return localStorage.getItem('auraUpdateSkip') === tag;
    } catch (_) {
        return false;
    }
}

/// What "Skip" remembers: the app release's tag, or this interface update.
function skipKey(result) {
    return _ui ? uiSkipKey(_ui) : result.tag;
}

/// An interface update's notes (its `.md` on the release, cut by the app):
/// plain text only, never markup.
function renderUiNotes(text, el) {
    while (el.firstChild) el.removeChild(el.firstChild);
    el.className = 'up-notes up-notes--plain';
    el.textContent = stripMarkdown(text) || tr('update.noNotes');
}

// ── structured notes rendering ─────────────────────────────────────────────

// Maximum bullets shown per group before the "and N more" link. With both
// groups present each one gets fewer, so the fixes are on screen without
// scrolling the notes.
const NOTES_MAX_PER_GROUP = 6;
const NOTES_MAX_PER_GROUP_BOTH = 4;

/// Render structured release notes into `el`.
/// Uses `info.release_notes` (array of {version, notes}) when available;
/// falls back to plain-text rendering of `info.notes`.
function renderNotes(info, el) {
    // Clear previous content safely.
    while (el.firstChild) el.removeChild(el.firstChild);
    el.className = 'up-notes';

    const rn = info.release_notes;
    if (Array.isArray(rn) && rn.length > 0) {
        renderStructured(rn, el, info.url || '');
    } else {
        renderPlain(info.notes || '', el, info.url || '');
    }
}

/// Parse a Markdown release body into { added: string[], fixed: string[] }.
/// Recognised headings (case-insensitive):
///   Added / New / Features  → added
///   Changed / Improved      → added  (improvements treated as new capabilities)
///   Fixed / Fixes / Bug fixes → fixed
/// Bullet formats: "- text", "* text", "1. text" (leading whitespace allowed).
function parseReleaseSections(md) {
    const added = [];
    const fixed = [];
    let current = null; // 'added' | 'fixed' | null

    for (const raw of md.split(/\r?\n/)) {
        const line = raw.trim();
        const heading = line.match(/^#{1,4}\s+(.+)$/);
        if (heading) {
            const title = heading[1].trim().toLowerCase();
            if (/^(added|new|features?)/.test(title) || /^(changed|improved)/.test(title)) {
                current = 'added';
            } else if (/^(fixed|fixes|bug\s*fixes?)/.test(title)) {
                current = 'fixed';
            } else {
                current = null;
            }
            continue;
        }
        if (current === null) continue;
        const bullet = line.match(/^(?:[-*+]|\d+\.)\s+(.+)$/);
        if (bullet) {
            const text = stripInlineMarkdown(bullet[1].trim());
            if (text) {
                if (current === 'added') added.push(text);
                else fixed.push(text);
            }
        }
    }
    return { added, fixed };
}

/// Remove HTML from release-note text: script and style blocks with their
/// content, comments, and every tag, keeping the text between them. A tag
/// must start with a letter (or "/" and a letter), so a plain "a < b" stays.
/// The result only ever goes into textContent.
function stripHtml(text) {
    return text
        .replace(/<(script|style)\b[^>]*>[\s\S]*?<\/\1\s*>/gi, '')
        .replace(/<!--[\s\S]*?-->/g, '')
        .replace(/<\/?[a-zA-Z][^<>]*>/g, '')
        .replace(/&lt;/g, '<').replace(/&gt;/g, '>').replace(/&quot;/g, '"')
        .replace(/&#39;/g, "'").replace(/&nbsp;/g, ' ').replace(/&amp;/g, '&');
}

/// Strip inline Markdown (links, bold, italic, code) and HTML from a string.
function stripInlineMarkdown(text) {
    return stripHtml(text)
        .replace(/\[([^\]]+)\]\([^)]+\)/g, '$1')
        .replace(/\*\*(.+?)\*\*/g, '$1')
        .replace(/\*(.+?)\*/g, '$1')
        .replace(/`([^`]+)`/g, '$1')
        .trim();
}

/// Build and append structured Added / Fixed sections to `el`.
function renderStructured(releases, el, releaseUrl) {
    const allAdded = [];
    const allFixed = [];

    for (const rel of releases) {
        const { added, fixed } = parseReleaseSections(rel.notes || '');
        for (const item of added) allAdded.push({ version: rel.version, text: item });
        for (const item of fixed) allFixed.push({ version: rel.version, text: item });
    }

    // If no headings matched at all, fall back to plain text of the first release.
    if (allAdded.length === 0 && allFixed.length === 0) {
        renderPlain(releases[0].notes || '', el, releaseUrl);
        return;
    }

    // Version tags only say something when the items come from more than one
    // release; for a single release they would repeat the same number.
    const tagged = new Set([...allAdded, ...allFixed].map(i => i.version)).size > 1;
    const max = allAdded.length > 0 && allFixed.length > 0
        ? NOTES_MAX_PER_GROUP_BOTH : NOTES_MAX_PER_GROUP;

    if (allAdded.length > 0) {
        el.appendChild(buildSection(tr('update.whatsNew'), allAdded, releaseUrl, false, max, tagged));
    }
    if (allFixed.length > 0) {
        el.appendChild(buildSection(tr('update.fixes'), allFixed, releaseUrl, true, max, tagged));
    }
}

/// Build a section DOM node: title + bullet rows + optional "and N more" link.
/// `isLight` applies the dimmed style used for the Fixes group; `max` is how
/// many bullets are shown; `tagged` puts the release version before each one.
function buildSection(title, items, releaseUrl, isLight, max, tagged) {
    const section = document.createElement('div');
    section.className = 'up-notes-section' + (isLight ? ' up-notes-section--fixes' : '');

    const titleEl = document.createElement('div');
    titleEl.className = 'up-notes-section-title';
    titleEl.textContent = title;
    section.appendChild(titleEl);

    const shown = items.slice(0, max);
    const rest = items.length - shown.length;

    for (const item of shown) {
        const row = document.createElement('div');
        row.className = 'up-notes-item';

        let ver = null;
        if (tagged) {
            ver = document.createElement('span');
            ver.className = 'up-notes-version';
            ver.textContent = item.version;
        }

        const txt = document.createTextNode((ver ? ' ' : '') + item.text);

        if (ver) row.appendChild(ver);
        row.appendChild(txt);
        section.appendChild(row);
    }

    if (rest > 0) {
        const more = document.createElement('div');
        more.className = 'up-notes-more';

        if (releaseUrl) {
            const link = document.createElement('a');
            link.href = '#';
            link.textContent = tr('update.andMore', { count: rest });
            link.addEventListener('click', (e) => {
                e.preventDefault();
                try { shell.open(releaseUrl); } catch (_) {}
            });
            more.appendChild(link);
        } else {
            more.textContent = tr('update.andMore', { count: rest });
        }
        section.appendChild(more);
    }

    return section;
}

/// Render plain-text fallback (no recognised headings in the body).
/// Shows the stripped text in a scrollable block with a link to full notes.
function renderPlain(md, el, releaseUrl) {
    el.classList.add('up-notes--plain');
    const text = stripMarkdown(md);
    el.textContent = text || tr('update.noReleaseNotes');

    if (releaseUrl && text) {
        const link = document.createElement('a');
        link.href = '#';
        link.className = 'up-notes-full-link';
        link.textContent = tr('update.fullNotes');
        link.addEventListener('click', (e) => {
            e.preventDefault();
            try { shell.open(releaseUrl); } catch (_) {}
        });
        el.appendChild(link);
    }
}

/// Convert a GitHub release body (Markdown) to readable plain text.
/// Only does the most common transforms; the result is shown in a div.
function stripMarkdown(md) {
    return stripHtml(md)
        .replace(/^#{1,6}\s+/gm, '')           // headings
        .replace(/\*\*(.+?)\*\*/g, '$1')        // bold
        .replace(/\*(.+?)\*/g, '$1')            // italic
        .replace(/`([^`]+)`/g, '$1')            // inline code
        .replace(/\[([^\]]+)\]\([^)]+\)/g, '$1') // links
        .replace(/^\s*[-*+]\s+/gm, '• ')        // bullet lists
        .replace(/\r\n/g, '\n')
        .trim();
}
