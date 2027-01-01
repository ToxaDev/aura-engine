// The interface pack: which interface this run serves, and what the update
// dialog says about a newer one.
//
// The exe serves a signed pack of the interface for its own version when one
// lies beside it (ui_pack.rs). The version shown stays the bare number
// (Anton 24.11: nothing after it, an interface update included); the pack's
// number is kept for the update check and the logs only.

import { t as tr } from './i18n.js';

/// The version as shown: the bare number, whichever interface is served.
export function versionLabel(version, _patch) {
    return String(version || '');
}

/// The interface update an update_check result offers, or null: none when
/// an app update is available (that one always wins) or when it is not
/// newer than the interface this run serves.
export function uiOffer(result) {
    if (!result || !result.enabled || result.available) return null;
    const u = result.ui_pack;
    const current = Number(result.ui_current) || 0;
    if (!u || !Number.isInteger(u.patch) || u.patch <= current) return null;
    return { patch: u.patch, notes: String(u.notes || ''), version: String(result.current || '') };
}

/// What tr('update.uiSkip') remembers: this version's interface update N.
export function uiSkipKey(offer) {
    return `ui:v${offer.version}-p${offer.patch}`;
}

/// The dialog's and the badge's words for an interface update.
export function uiOfferTexts(offer) {
    const what = tr('update.uiWhat', { patch: offer.patch });
    return {
        badge: tr('update.uiBadge', { what, version: offer.version }),
        title: tr('update.uiTitle'),
        line: tr('update.uiLine', { what, version: offer.version }),
        skip: tr('update.uiSkip'),
    };
}

/// An interface update installs by itself (the menu's tick, on by default).
const AUTO_KEY = 'auraUiAuto';
export function autoUi() {
    try { return localStorage.getItem(AUTO_KEY) !== '0'; } catch (_) { return true; }
}
export function setAutoUi(on) {
    try { localStorage.setItem(AUTO_KEY, on ? '1' : '0'); } catch (_) {}
}

/// How an interface update goes in by itself (Anton 01.01):
///   nothing plays        → at once;
///   a song plays         → at its end, as the next one starts;
///   a broadcast or a mix → a dialog counts ASK_SECONDS down, and may be put
///                          off: it comes back after LATER_MS.
/// The sound goes on in every case; the wait is for the page, which loads
/// again. Under the listener's hands the countdown asks as well.
export const ASK_SECONDS = 15;
export const LATER_MS = 60 * 60_000;
/// Touched within this time, the window is in use.
export const IN_USE_MS = 60_000;
/// A track longer than this is not waited for.
export const LONG_TRACK_S = 20 * 60;

/// What is on the air, as far as it matters here: { kind, mark }. `mark`
/// changes as one song gives way to the next (the same one repeated too).
export function onAir(s, prev = null) {
    if (!s || s.state !== 'playing') return { kind: 'quiet', mark: null, at: 0, round: 0 };
    if ((s.radio && !s.radio.stopped) || s.input?.listening) return { kind: 'live', mark: null, at: 0, round: 0 };
    const at = Number(s.positionS) || 0;
    // Back at its start from its last seconds: played again (repeat one).
    const dur = Number(s.durationS) || 0;
    const again = prev?.id === s.trackId && dur > 0 && prev.at > dur - 10 && at < 10;
    const round = (prev?.round || 0) + (again ? 1 : 0);
    return { kind: dur > LONG_TRACK_S ? 'live' : 'song', id: s.trackId, at, round, mark: `${s.trackId}/${round}` };
}

/// 'now', 'ask' (the countdown) or 'wait'. `air`, `before`: onAir's answers
/// now and at the look before.
export function autoStep({ on, skipped, idleMs, converting, dialog, full, air, before }) {
    if (!on || skipped || converting || dialog || full) return 'wait';
    const inUse = idleMs < IN_USE_MS;
    if (air.kind === 'quiet') return inUse ? 'wait' : 'now';
    if (air.kind === 'live') return 'ask';
    if (before?.kind !== 'song' || before.mark === air.mark) return 'wait';
    return inUse ? 'ask' : 'now';
}

let _info = null;

/// { version, patch, sha256, commit, label } from the app (once), or null
/// in a page opened outside it.
export async function uiPackInfo() {
    if (_info) return _info;
    try {
        _info = await window.__TAURI__.core.invoke('ui_pack_info');
    } catch (_) {
        _info = null;
    }
    return _info;
}

/// The version as the app shows it: the bare number, also with an interface
/// update served.
export async function appVersionLabel() {
    const info = await uiPackInfo();
    if (info && info.version) return versionLabel(info.version, info.patch);
    try {
        return (await window.__TAURI__?.app?.getVersion?.()) || '';
    } catch (_) {
        return '';
    }
}
