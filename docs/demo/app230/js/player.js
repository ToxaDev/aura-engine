
// ══════════════════════════════════════════════════════════════════════
// The player: the converter's chain, live.
//
// There is no player "mode". The rack above is the one rack; the list below
// is the one list. A row's ▶ plays the file through exactly the chain the
// rack shows — the same engine stages, and a convolver that matches the
// converter's CPU path bit for bit — and every badge, slider and select
// reaches the sound within about half a second. A row's C writes it with
// that chain. What you hear is what you convert, with the exceptions named
// in the status line (a custom filter, Polyphase FIR off: the player always
// plays the filter matrix through the polyphase path).
//
// This file owns the transport strip over the list, the output device, the
// volume, BIT-PERFECT, and the bridge from the rack to the backend. The rows
// themselves belong to dropzone.js, which calls back through `listHooks`.
// ══════════════════════════════════════════════════════════════════════

import { state } from './state.js';
import { t as tr } from './i18n.js';
import { mountHeadTitle } from './head-title.js';
import { startHeadSnow, headSnowSound } from './head-snow.js';
import { listHooks, refreshRows, showRowInSight, followRow } from './dropzone.js';
import { TAP_PRESETS, FS_PRESETS } from './inventory.js';
import { subsonicCornerHz, hpSensStep, FEAT_BY_ID, PLAYER_CHAIN, syncDspRack, cb, setPhaseLamps, lampIdleOf } from './dsprack.js';
import { hpViewStep, hpViewClear, hpViewHold, hpViewTrace, hpViewOnItsWay, hpViewWarm } from './hpview.js';
import { makeTrace, watchFrames } from './hptrace.js';
import { xtcGeometryPayload } from './xtc.js';
import { cueMode } from './cue.js';
import { ambienceNow, ambName, ambStep } from './ambience.js';
import { getEqState, notifyEqBitPerfect } from './eq-bridge.js';
import {
    OUTFMT_DSD48K, OUTFMT_RECHECK, buildOutFmtList, dsdBase, takesNativeDsd, dacMaxOf, dacMaxSet, dacModelOf, dacModelSet, isAsioDevice, capsCacheEntry, capsFromCache, dsdAsIsLine, dsdStripLabel, outFmtClosedLabel, outFmtItemTip,
    outFmtListLines, panelValueAtRate, outFmtTip, outFmtValue, outputFormatPayload, parseOutFmt, rateBase, rememberKindNames, resolveOutFmt, dsdWayLine, dsdWayTag,
} from './outfmt.js';
import { createOutFmtPanel } from './outfmt-panel.js';
import { knownDac, dacMakerOf, dacChoices, dacByName, deviceDac, tidyDeviceName } from './dac-db.js';
import { createPickList } from './pick-list.js';
import { isMissing, missingVerdict } from './device-missing.js';
import { seekWave } from './seek-wave.js';
import { wavesMenu } from './waves.js';
import { showNow } from './tooltip.js';
import { buildTapsTip } from './taps-tip.js';
import { setIdealTrack, setStreamSize, chainFs, shownTapsLabel, idealSlotLabel, isIdealSlot, engineTaps, IDEAL_SHIFT_SLOT, markShiftHtml, SHIFT_MARK } from './ideal-taps.js';
import { loweredTaps, radioPlays, setStripLowered, setStripPlaying, setStripRadio, stripPlaying } from './rackstrip.js';
import { radioReady, radioTaps } from './radio-filter.js';
import { ceilings } from './devceiling.js';
import {
    RADIO_TEXTS, initRadio, radioRender, radioLines, radioStateText,
    lastStream, rememberStream, isStreamAddress, growingMeta,
} from './radio.js';
import { turnNow, isTurn, noteTransport, noteSkip } from './medialib/play-turn.js';
import { growingOnAir, playGrowingFrom } from './medialib/stream-play.js';
import { fileTransport } from './transport.js';
import { initInput, inputRender, inputLines, inputStatus, inputTech } from './input.js';
import { addPopup } from './popups.js';
import { getActiveId, heldEntryOf, inPlaylists, playerMoved, volumeFull, recordedSig, unpinRow, unpinAll, playlistOfTrack, getPlaylists, switchPlaylist, playedFile } from './library.js';
import { pressNow, PRESS_EVENT, airStatus } from './medialib/press.js';
import { autoUi, setAutoUi } from './ui-pack.js';
import { pointOf, createKeeper, readPoint, resumeAtStart } from './resume-point.js';
import { pinnedOnAir, setVersionView, viewOf, versionViewNow, onVersionView } from './version-view.js';
import {
    normTok, stageStates, switchesLive, preparingBeforeSound, airOf, tapsLabel, fileTapsLabel, tapsChip, waitsOnAir, barStep, barView,
    bitPerfectLine, radioBar, badgeSource, rackUnitMarks, RACK_SENT_GRACE_MS, rackLive, rackLockStep, withLiveEq,
} from './arming.js';
import { eqActive } from './eq/state.js';
import {
    mKey, isMActive, getMSettings, setM, getM, readMSnapshot, applyMSnapshot,
    toggleMEntry, loadMemory, loadBaseRack,
    saveBaseRackIfAbsent, restoreAndClearBaseRack, getBaseRack,
} from './memory.js';
import { auraUrl } from './aura-url.js';
import { restingLoop } from './frame-loop.js';
import { initHpPrep, hpPrepArm, hpPrepStatus, hpPreparing } from './hpprep.js';
import { hpSwitchStatus } from './hpswitch.js';
import { latestOnly } from './status-poll.js';
import { stageFollow, stageOn } from './stage-store.js';

const invoke = (cmd, args) => window.__TAURI__.core.invoke(cmd, args);
const $ = id => document.getElementById(id);
// Escape for both attribute values and text content.
const esc = s => String(s)
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;');

const KEY_DEVICE    = 'auraPlayerDevice';
// The chosen device's name with its id: Windows gives a DAC a new id when its
// driver is put in again (Stefano 10.12, a Topping E50), and the name finds
// it under the new one.
const KEY_DEVICE_NAME = 'auraPlayerDeviceName';
const KEY_VOLUME    = 'auraPlayerVolume';
const KEY_BITPERFECT = 'auraPlayerBitPerfect';
const KEY_REPEAT    = 'auraPlayerRepeat';
const KEY_INSTANT   = 'auraPlayerInstantStart';
const KEY_PREPARE_AHEAD = 'auraPlayerPrepareAhead';
const KEY_OUTFMT    = 'auraPlayerOutputFormat';
const KEY_OUTFMT_TRY = 'auraPlayerOutputFormatTry';
const KEY_OUTFMT_DSD = 'auraPlayerOutputFormatDsd';
const KEY_OUTFMT_DACMAX = 'auraPlayerOutputFormatDacMax';
// The DAC model chosen from the list of known DACs, by device (dac-db.js).
const KEY_OUTFMT_DACMODEL = 'auraPlayerOutputFormatDacModel';
const KEY_DSDCAPS   = 'auraPlayerDsdCapabilities';
const KEY_DSD48K    = 'auraPlayerDsd48k';

// ── GPU chip texts (K6 — all in one place; {from}/{to} filled at render time) ──
// UI texts. Keep them here; do not scatter them.
const GPU_CHIP_TEXTS = {
    // GPU chip tooltip: active state.
    active: tr('player.gpuActive'),
    // GPU chip tooltip: failed state (chip stays, red style).
    failed: tr('player.gpuFailedTip'),
    // Taps chip tooltip while blinking: GPU failure caused the downgrade.
    tapGpuFailed: 'player.tapGpuFailed',
    // Taps chip tooltip while blinking: CPU too slow with no usable GPU.
    tapPower: 'player.tapPower',
    // Taps chip tooltip while blinking: no room on the graphics card and
    // the CPU short of margin at the rack's taps.
    tapVram: 'player.tapVram',
    // Taps chip tooltip while blinking: the rung is not made at a hi-res
    // source's factor (384 kHz at FS16 is ×2; the longest is made from ×8).
    tapFactor: 'player.tapFactor',
};

const load = (k, d) => { try { const v = localStorage.getItem(k); return v === null ? d : v; } catch (_) { return d; } };
const store = (k, v) => { try { localStorage.setItem(k, String(v)); } catch (_) {} };

// [listening mode] The one hook the big player needs (listening.js): called
// right after the title and sub lines are written — by render() and by the
// showcase swap — with the status they were written from, so the big player
// lays out the same data from the same pass.
export const playerViewHooks = { afterSub: null, bars: null, foot: null };

let now = { id: null, state: 'stopped' };   // the player's track id and state
let status = null;                           // last status poll
let bitPerfect = load(KEY_BITPERFECT, '0') === '1';
let repeatMode = load(KEY_REPEAT, 'off');    // 'off' | 'all' | 'one'
// The output format chosen: 'pcm', or a DoP rate and its modulator
// ('256:sdm7La'; a stored '256' is SDM5). Sent with the rack as what this PC
// can run of it (`outFmtPlays`); BIT-PERFECT always plays PCM.
let outFmt = outFmtValue(load(KEY_OUTFMT, 'pcm'));
// The choice too heavy for this PC that the listener picked to try anyway ('' if none).
let outFmtTry = String(load(KEY_OUTFMT_TRY, '') || '');
// The 48 kHz DSD switch: off (the default), a 48 kHz family track's DSD goes
// out at the 44.1 kHz family's rate, which every DSD DAC takes (issue #8).
let dsd48k = load(KEY_DSD48K, '0') === '1';
// The DSD choice before PCM was picked: what the panel's DSD tab goes back to.
let outFmtLastDsd = String(load(KEY_OUTFMT_DSD, '') || '');
// Which modulators this PC can run at which DoP rate
// (`player_dsd_capabilities`): the last answer, kept so the list is whole
// at once on the next start; null until one came.
let dsdCaps = null;
// The app's version, which keys the kept capabilities ('' if unknown: then
// nothing is kept).
const appVersion = Promise.resolve(window.__TAURI__?.app?.getVersion?.()).then(v => v || '', () => '');
// The menu's Instant start tick: on, the sound starts at once and the stages
// switch in as they are ready; off, the player prepares the whole chain first
// (the backend's `instant_start`). Sent with the rack.
let instantStart = load(KEY_INSTANT, '1') !== '0';
// A chain the CPU cannot keep up with always steps its taps down (the
// backend's `lower_taps`): the resolution is Auto. Sent with the rack.
const lowerTaps = true;
// The menu's "Prepare next track early" tick, off by default: off, nothing
// is made ahead but the next track's gapless hand-over near the end; on,
// the list is analysed ahead and the next track pre-staged (the backend's
// `prepare_ahead`). Sent with the rack.
let prepareAhead = load(KEY_PREPARE_AHEAD, '0') === '1';
// What ▶ starts when nothing plays: the list, or the stream last played
// (after a stream's Stop, or with nothing in the list to play).
let lastSource = 'list';

// Acknowledge key for the blinking taps chip after a step down (CPU too slow,
// or a GPU→CPU fallback): `tapWarnKey(aud.downgrade)`, set on the listener's
// click. Not per track: the same step down on the next track (the build
// policy's, under the same gen) stays acknowledged; a new one blinks.
let tapWarnAckKey = null;
const tapWarnKey = dg => `${dg.gen}:${dg.asked || dg.from}:${dg.to}`;

// ── showcase mode state ───────────────────────────────────────────────
// Showcase: playing + pointer off #plBar + focus out for 1.2 s. Returns in
// ~0.2 s on pointer enter, focus, Space, pause/stop, seek, device list, tooltip.
let showcaseMode = false;
let showcaseTimer = null;
let scPointerOver = false;   // pointer currently over #plBar
let scFocusInside = false;   // keyboard focus currently inside #plBar
let scRackActive  = false;   // pointer over or focus inside the rack (#labField)
let scPressed = false;       // a mouse button held (a drag): the showcase waits for its end

// ── track memory live tracking ────────────────────────────────────────
// mLiveId: the track id whose M snapshot is currently active (the rack is
// showing that track's settings). Rack changes while this is set go into
// the track's memory rather than the global base.
let mLiveId = null;

/// Whether the currently playing track is an M track.
function isNowMTrack() {
    if (!status || !status.trackId) return false;
    const e = entryOfTrack(status.trackId);
    if (!e) return false;
    return isMActive(e);
}
let uiError = null, uiErrorTimer = null;

// Timers used to remove the one-shot failure-flash class from rack badges.
const failedFlashTimers = new Map();

// ── showcase helpers ──────────────────────────────────────────────────

// While the newcomer's tour (tour.js) points at the player, the showcase
// would fade the very controls it points at: the tour holds them up.
let scTourHold = false;

/// The tour's hold on the player's controls: on, the showcase leaves and
/// does not come; off, it goes on as the pointer and the focus say.
export function holdPlayerControls(on) {
    scTourHold = !!on;
    if (scTourHold) { leaveShowcase(); return; }
    refreshShowcaseInputs();
    maybeScheduleShowcase();
}

function isShowcaseEligible() {
    if (status?.state !== 'playing') return false;
    if (scTourHold) return false;
    if (scPointerOver) return false;
    if (scFocusInside) return false;
    if (scRackActive)  return false;
    if (seeking)       return false;
    // Device list open (select has focus).
    if (document.activeElement === $('plDevice')) return false;
    // Any tooltip currently visible.
    if (document.getElementById('labTip')?.classList.contains('show')) return false;
    return true;
}

/// The pointer and the focus as they are, not as the last events left them.
/// The countdown was only tried on an event (a track starting, the pointer
/// leaving): a tooltip up at that moment, or an "over" left from a pointer
/// that never moved out (the window or the layout changed under it), kept
/// the controls up until the pointer went over the player and away (Anton
/// 27.09). Focus holds the controls only when it came by keyboard: one a
/// click left behind does not (the showcase follows the pointer).
function refreshShowcaseInputs() {
    const bar = $('plBar');
    if (!bar || scPressed) return;
    scPointerOver = bar.matches(':hover');
    const ae = document.activeElement;
    scFocusInside = !!ae && ae !== document.body && bar.contains(ae) && ae.matches(':focus-visible');
}

/// Start the 1.2 s countdown to showcase mode. No-ops if already running or
/// already in showcase, or if not eligible right now.
function maybeScheduleShowcase() {
    if (showcaseMode || showcaseTimer) return;
    if (!isShowcaseEligible()) return;
    showcaseTimer = setTimeout(() => {
        showcaseTimer = null;
        if (isShowcaseEligible()) setShowcase(true);
    }, 1200);
}

/// Enter or leave showcase mode and apply the CSS class + text updates.
function setShowcase(on) {
    if (showcaseMode === on) return;
    showcaseMode = on;
    const top = $('plTop');
    if (top) top.classList.toggle('pl-showcase', on);
    // Immediately swap the sub-line so the text is ready before the
    // transition starts (the transition takes 0.5 s, render() has 0.25 s lag).
    if (on) {
        const s = status;
        const e = s?.trackId != null ? entryOfTrack(s.trackId) : null;
        const info = e?.info;
        if (e) {
            const parts = [];
            if (info?.artist) parts.push(info.artist);
            if (info?.album)  parts.push(info.album);
            if (info?.year)   parts.push(String(info.year));
            const subEl = $('plSub');
            if (subEl) subEl.textContent = parts.length
                ? parts.join(' · ')
                : e.name.replace(/\.[^.]+$/, '');
        }
    }
    // When turning off, render() will restore the technical sub on the next
    // poll (within 250 ms), which is before the 0.2 s return transition ends.
    playerViewHooks.afterSub?.(status);   // [listening mode]
}

/// Cancel any pending showcase timer and leave showcase mode.
function leaveShowcase() {
    if (showcaseTimer) { clearTimeout(showcaseTimer); showcaseTimer = null; }
    setShowcase(false);
}

// ── album art ──────────────────────────────────────────────────────────

/// Load the cover art for the given track id into the art element.
/// Called when the playing track changes. The image is fetched over
/// aura.localhost so it is always in cache by the time showcase activates.
function updateArt(trackId, url = null) {
    const wrap = $('plArtWrap');
    const img  = $('plArt');
    const init = $('plArtInit');
    if (!img || !wrap) return;

    if (trackId == null && !url) {
        img.removeAttribute('src');
        img.style.display = 'none';
        if (init) { init.textContent = ''; init.style.display = 'none'; }
        wrap.classList.remove('pl-art-no-cover', 'pl-art-hidden');
        snapShowcaseSlide();
        return;
    }

    img.style.display = '';
    img.onload = () => {
        img.style.display = '';
        if (init) init.style.display = 'none';
        wrap.classList.remove('pl-art-no-cover', 'pl-art-hidden');
        snapShowcaseSlide();
    };
    img.onerror = () => {
        // No cover art: hide the art square entirely so the title can take
        // its place in showcase mode.
        img.style.display = 'none';
        if (init) { init.textContent = ''; init.style.display = 'none'; }
        wrap.classList.remove('pl-art-no-cover');
        wrap.classList.add('pl-art-hidden');
        snapShowcaseSlide();
    };
    img.src = url || auraUrl(`/player/cover?id=${trackId}`);
}

/// Compute the showcase slide offset (px) so the title appears right next to
/// the album art (or the left edge of the slot when there is no art).
/// Called once after layout, on resize, and when art presence changes.
function snapShowcaseSlide() {
    const slot = document.querySelector('.pl-left-slot');
    const top  = $('plTop');
    if (!slot || !top) return;
    const slotW = slot.getBoundingClientRect().width;
    // When art is present: title lands at (artW + gap) past the slot's left
    // edge. When absent (pl-art-hidden): slide the title to the slot start.
    const wrap = $('plArtWrap');
    const hasArt = wrap && !wrap.classList.contains('pl-art-hidden');
    const artW = hasArt ? 34 : 0;
    const gap  = hasArt ? 6  : 0;
    // Normal position of pl-now is (slotW + 8 px flex gap) from slot start.
    const slide = -Math.round(slotW - artW - gap);
    top.style.setProperty('--pl-showcase-slide', slide + 'px');
}

// The two frequent reads — the status four times a second, the spectrum up
// to sixty — go over the aura.localhost protocol. invoke is not for polling
// (a WebView leak once grew to 40 GB that way), so a failed fetch is not a
// switch for the rest of the session: the protocol is tried again after a
// growing pause (0.5 → 1 → 2 → 4 → 8 → 10 s) and the first success returns
// to it. Meanwhile the status comes through invoke at most once a second;
// the spectrum never does, it just waits the pause out.
const PROTO_PAUSE_MIN = 500, PROTO_PAUSE_MAX = 10000, INVOKE_STATUS_MS = 1000;
const proto = {
    status:   { down: false, pause: 0, retryAt: 0 },
    spectrum: { down: false, pause: 0, retryAt: 0 },
};
const protoDue = p => !p.down || performance.now() >= p.retryAt;
function protoFailed(p) {
    p.pause = p.pause ? Math.min(PROTO_PAUSE_MAX, p.pause * 2) : PROTO_PAUSE_MIN;
    p.retryAt = performance.now() + p.pause;
    p.down = true;
}
function protoOk(p) { p.down = false; p.pause = 0; p.retryAt = 0; }
let lastStatusInvoke = 0;
let radioArtGone = false;   // the cover was taken away for a stream
let radioArtUrl = null;     // the cover shown for a stream (a track playing as it downloads)

function showUiError(msg) {
    uiError = String(msg);
    console.warn('[player]', uiError);
    invoke('player_ui_log', { level: 'warn', message: uiError }).catch(() => {});
    if (uiErrorTimer) clearTimeout(uiErrorTimer);
    uiErrorTimer = setTimeout(() => { uiError = null; }, 15000);
}

// ── the rack, read the way the converter reads it ─────────────────────

/// What `player_set_settings` gets: the rack exactly as `startConversion`
/// reads it for `convert_files` (same controls, same parsing), in the
/// player's shape. The one field the rack does not have is `mode`.
export function collectPlayerSettings() {
    const pos = (id, n) => Math.min(parseInt($(id)?.value) || 0, n - 1);
    const on = id => !!$(id)?.checked;
    // αHP runs inside Hybrid-Phase; TFS takes the slot Hybrid-Phase would;
    // with none of the three the filter is the plain linear-phase one.
    const phase = on('convLabAlpha') ? 'alpha'
        : on('convHybridPhase') ? 'hybrid'
        : 'linear';
    return {
        mode: bitPerfect ? 'direct' : 'aura',
        fsMultiplier: FS_PRESETS[pos('convFsSlider', FS_PRESETS.length)],
        // Auto / Auto Shift: one tap count and the grid switch (ideal-taps.js).
        ...engineTaps(TAP_PRESETS[pos('convTapSlider', TAP_PRESETS.length)]),
        // What a station plays, which Auto cannot size (radio-filter.js).
        radioTaps: radioTaps(),
        phase,
        // Hybrid-Phase's sensitivity step (the slider in HP's unit); 0
        // without HP or αHP. Its change event reaches the player as any
        // rack control's does.
        hpSens: phase === 'hybrid' || phase === 'alpha' ? hpSensStep() : 0,
        apodizing: parseInt($('convApodizing')?.value || '0'),
        adaptiveApodizer: on('convAdaptiveApodizer'),
        headroomDb: parseFloat($('convHeadroom')?.value || '0'),
        iirDcBlocking: on('convIirDc'),
        subsonicHz: subsonicCornerHz(),
        declip: on('convLabDeclip'),
        isp: on('convLabIsp'),
        adaptiveHeadroom: on('convLabHeadroom'),
        // Original Ambience's strength, null while it is off: the slider of an
        // off stage rebuilds nothing.
        ambience: ambienceNow(),
        cue: on('convLabCue'),
        xtc: on('convLabXtc'),
        xtcGeometry: xtcGeometryPayload(),
        // EQ: always the full current state; on mirrors convEq checkbox.
        eq: { ...getEqState(), on: on('convEq') },
        // K7: the converter's GPU checkbox is the single GPU switch for the
        // whole app; the backend decides per-chain whether to use it.
        useGpu: on('convGpuCheck'),
        // The hidden upsampler switch, sent only when set.
        ...(state.upsampler ? { upsampler: state.upsampler } : {}),
        output: outputFormatPayload(outFmtPlays()),
        dsd48k,
    };
}

/// Build a PlayerSettings object from an M snapshot, using the current rack
/// for non-M fields (FS, taps, phase where not overridden). The result is
/// what player_set_track_settings expects.
function buildPlayerSettingsFromSnap(snap) {
    const pos = (id, n) => Math.min(parseInt($(id)?.value) || 0, n - 1);
    // Phase precedence: α > HP > TFS > linear, using M snapshot values.
    const isAlpha = snap.labFeatures?.continuousAlpha || false;
    const isHp    = snap.convHybridPhase || false;
    const phase   = isAlpha ? 'alpha' : isHp ? 'hybrid' : 'linear';
    const sub = snap.convSubsonic ? (parseFloat(snap.convSubsonicHz) || 15) : 0;
    return {
        mode: 'aura',
        fsMultiplier: FS_PRESETS[pos('convFsSlider', FS_PRESETS.length)],
        ...engineTaps(TAP_PRESETS[pos('convTapSlider', TAP_PRESETS.length)]),
        radioTaps: radioTaps(),
        phase,
        // The step a track's memory carries (none: 0, as the converter takes it).
        hpSens:           (isAlpha || isHp) && Number.isInteger(snap.labFeatures?.hpSens)
                              ? Math.max(-3, Math.min(3, snap.labFeatures.hpSens)) : 0,
        apodizing:        parseInt(snap.convApodizing || '0'),
        adaptiveApodizer: snap.convAdaptiveApodizer,
        headroomDb:       parseFloat(snap.convHeadroom || '0'),
        iirDcBlocking:    !!$('convIirDc')?.checked,
        subsonicHz:       sub,
        declip:           snap.labFeatures?.declip           || false,
        isp:              snap.labFeatures?.isp              || false,
        adaptiveHeadroom: snap.labFeatures?.adaptiveHeadroom || false,
        // Original Ambience and Cue Consistency are the listener's, not the track's.
        ambience:         ambienceNow(),
        cue:              !!$('convLabCue')?.checked,
        xtc:              snap.labFeatures?.xtc              || false,
        xtcGeometry:      snap.xtcGeometry || xtcGeometryPayload(),
        // EQ is global (not per-track memory): always the current rack state.
        eq:               { ...getEqState(), on: !!$('convEq')?.checked },
        // K7: read from the rack, never from the M snapshot (the converter's
        // GPU setting is not a per-track preference).
        useGpu:           !!$('convGpuCheck')?.checked,
        ...(state.upsampler ? { upsampler: state.upsampler } : {}),
        // The output format is the player's, not the track's.
        output:           outputFormatPayload(outFmtPlays()),
        dsd48k,
    };
}

/// Where the player cannot sound like the converter would write, say so.
function approximations() {
    if (bitPerfect) return [];
    const out = [];
    if (state.convCustomFilterPath) out.push(tr('player.approxNpy'));
    if ($('convFirResampling') && !$('convFirResampling').checked) out.push(tr('player.approxPfr'));
    return out;
}

// ── settings + rendered map ───────────────────────────────────────────

/// A rack change goes to the player once the rack has been still this long:
/// a burst of clicks becomes one change, and only what differs from what
/// plays is built. Clicking a stage on and off again sends nothing at all.
/// Selected stages show as pending on the player strip meanwhile.
const RACK_SETTLE_MS = 1500;

let sendTimer = null, lastSent = '', lastRackKey = '', lastInstant = null, lastLowerTaps = null, lastAhead = null;
let sendInFlight = null;   // the last send, until the player has taken it (flushRack)
function scheduleSend() {
    if (sendTimer) clearTimeout(sendTimer);
    sendTimer = setTimeout(sendNow, RACK_SETTLE_MS);
}
/// The rack on the page is what the player already has (another device of the
/// streamer sent it): the next change is measured from it, nothing is resent.
export function rackTakenElsewhere() {
    lastSent = JSON.stringify([collectPlayerSettings(), listHooks.rendered?.() ?? null]);
    lastRackKey = rackKeyOf(collectPlayerSettings(), listHooks.rendered?.() ?? null);
}

/// The rack as the hold reads it: the EQ left out. The EQ plays live at the
/// output (player_set_eq), nothing is rebuilt for it (controller set_settings
/// takes it out before comparing), so a move of a point or the EQ switched
/// on held the rack for nothing, and for as long as a track was still made
/// ready (Anton 7.12).
const rackKeyOf = (s, r) => JSON.stringify([{ ...s, eq: null }, r]);

let rackRestored = false;

/// Returns a promise that settles once the backend has taken the settings
/// (at once when there was nothing new to send).
export function sendNow() {
    // Not before the rack is restored: a page loaded again while music plays
    // sent the page's defaults first (the list is often read before the
    // settings), and the track on the air was rebuilt for them and back.
    if (!rackRestored) return Promise.resolve();
    if (sendTimer) clearTimeout(sendTimer);
    sendTimer = null;
    const s = collectPlayerSettings();
    const r = listHooks.rendered?.() ?? null;
    // Include the rendered map in the dedup key: a conversion finishing
    // without any rack change must still reach the backend.
    const key = JSON.stringify([s, r]);
    if (key === lastSent && instantStart === lastInstant && lowerTaps === lastLowerTaps && prepareAhead === lastAhead) return Promise.resolve();
    // The Instant start tick goes along with the rack; only a change of the
    // rack holds it while the sound is rebuilt — not the EQ's (rackKeyOf).
    const rackKey = rackKeyOf(s, r);
    if (rackKey !== lastRackKey) {
        rackSentAt = performance.now();
        rackSentLive = rackLive(status);
        applyRackLock();
    }
    lastSent = key;
    lastRackKey = rackKey;
    lastInstant = instantStart;
    lastLowerTaps = lowerTaps;
    lastAhead = prepareAhead;
    const sent = invoke('player_set_settings', { settings: s, rendered: r, instantStart, lowerTaps, prepareAhead }).catch(e => {
        lastSent = '';
        lastRackKey = '';
        lastInstant = null;
        lastLowerTaps = null;
        lastAhead = null;
        showUiError(tr('player.errRack', { e }));
    });
    sendInFlight = sent;
    sent.finally(() => { if (sendInFlight === sent) sendInFlight = null; });
    return sent;
}

/// The menu's Instant start tick: kept for the next session, and sent to the
/// player at once.
function setInstantStart(on) {
    instantStart = on;
    store(KEY_INSTANT, on ? '1' : '0');
    sendNow();
}

/// The menu's "Prepare next track early" tick: kept for the next session,
/// and sent to the player at once.
function setPrepareAhead(on) {
    prepareAhead = on;
    store(KEY_PREPARE_AHEAD, on ? '1' : '0');
    sendNow();
}

/// The rack holds while the player rebuilds the sound for a change of it
/// (Anton 26.09; arming.js rackLockStep): from the moment a change goes out
/// until the status says the new sound is on the air — not for a track's own
/// start. Playing only; BIT-PERFECT and the transport never hold.
let rackSentAt = -1e9, rackSentLive = false, rackLock = null;
function applyRackLock() {
    rackLock = rackLockStep(rackLock, { s: status, sentAt: rackSentAt, sentLive: rackSentLive, now: performance.now(), bitPerfect });
    const on = rackLock.on;
    const field = $('labField');
    if (field && field.classList.contains('lab-locked') !== on) field.classList.toggle('lab-locked', on);
}

/// A rack change still settling goes out now: whatever starts playing
/// starts with the rack the page shows, not the one before the last click.
/// One already on its way is waited for too: a second action went past it.
function flushRack() {
    return sendTimer ? sendNow() : (sendInFlight ?? Promise.resolve());
}

/// The backend keeps its own copy of a remembered track's settings: it
/// starts the track (a direct play, the prefetch, the gapless hand-over)
/// from that copy, not from the rack. The copy is sent again whenever the
/// memory changes - a rack change while the track plays, the XTC triangle,
/// M on or off - so a replay starts with what the rack shows. Every row of
/// the same memory key gets it.
function pushTrackSettings(key) {
    const sends = [];
    for (const e of state.list) {
        if (e.trackId == null || mKey(e.name) !== key) continue;
        const snap = isMActive(e) ? getMSettings(e) : null;
        sends.push((snap
            ? invoke('player_set_track_settings', { id: e.trackId, settings: buildPlayerSettingsFromSnap(snap) })
            : invoke('player_clear_track_settings', { id: e.trackId })).catch(() => {}));
    }
    return Promise.all(sends);
}

// What the last press asked for. A press decides pause or play from the
// player's state; the status is polled four times a second, so a second
// press inside one poll read the same stale state and asked for the same
// thing twice. The intent of the last press stands in for the status until
// a status shows it (or a few seconds pass): two presses are pause, then play.
const INTENT_MS = 3000;
let intent = null;    // { state: 'playing' | 'paused', id, at }
// `from`: the state the player was in when the intent was made. A state that is
// neither that one, nor the intended one, nor on the way to it (preparing) means the
// player went elsewhere (stopped at the end of the list, or by another hand): the
// intent is dropped, or a Play right after would read it and pause instead.
function intend(state, id) {
    const before = shownNow().id;
    intent = { state, id: id ?? now.id, at: performance.now(), from: status?.state ?? null };
    // The list answers the press at once: the row pressed is lit (getting
    // ready), the one it leaves is not.
    refreshNowRows(before, intent.id);
}

// A press on another track's ▶: until the player plays that track, the list
// keeps the pressed row lit and every row's ▶ waits. The player reports the
// old track playing all the while the new one is prepared, and that report
// took the light back to the old row for a moment; presses meanwhile queued
// one switch behind another in the backend (Anton 27.09). Given up when the
// player turns elsewhere: Stop, Next/Prev, or another track playing with
// nothing being rebuilt for a second.
let switching = null;   // { id, at, away }
const SWITCH_MAX_MS = 30000;
const SWITCH_AWAY_MS = 1000;

function startSwitch(id) {
    switching = { id, at: performance.now(), away: null };
    refreshRows(new Set(state.list.map(e => e.id)));
}

function endSwitch() {
    if (!switching) return;
    switching = null;
    refreshRows(new Set(state.list.map(e => e.id)));
}

/// The status says where the switch stands: there (the track plays, or is
/// paused on), or turned elsewhere.
function checkSwitch(s) {
    if (!switching) return;
    const t = performance.now();
    if (s.trackId === switching.id && (s.state === 'playing' || s.state === 'paused')) return endSwitch();
    // The device refused the track (a rate it does not take): the switch is
    // over, the rows' ▶ answer again — not only after SWITCH_MAX_MS.
    if (s.trackId === switching.id && s.state === 'stopped' && s.error && !s.rebuilding && t - switching.at >= SWITCH_AWAY_MS) return endSwitch();
    const away = !s.rebuilding && s.state !== 'preparing' && s.trackId !== switching.id;
    switching.away = away ? (switching.away ?? t) : null;
    if ((switching.away != null && t - switching.away >= SWITCH_AWAY_MS) || t - switching.at >= SWITCH_MAX_MS) endSwitch();
}

/// What the list shows as playing: the track a ▶ switched to until it plays;
/// the listener's last press for as long as it is fresh (a new track
/// "preparing" until the player reports it); else what the player reports.
/// `locked`: the rows' ▶ wait. Not with Instant start off: a track then waits
/// for its whole chain on a thread of its own, and another ▶ takes its place
/// at once rather than queue behind it.
function shownNow() {
    if (switching) return { id: switching.id, state: 'preparing', locked: instantStart };
    if (intent && intent.id != null && performance.now() - intent.at < INTENT_MS) {
        const other = intent.id !== now.id;
        return { id: intent.id, state: other && intent.state === 'playing' ? 'preparing' : intent.state };
    }
    return now;
}

/// The colour of the playing row in every list (medialib.css's --air-*):
/// the live amplitude's cyan while the track shown as playing is worked out
/// live, green while a converted file plays (Anton 14.12). Decided from the
/// row's own records as soon as a press lights it, so a start never shows
/// the other colour first, and from the player's report otherwise.
const AE_NAME = /\[AE · [^\]]+\]\.[a-z0-9]+$/i;

/// Whether the row `e` is heard from a converted file (green) or live
/// (cyan). Once the player reports the sound of its track, the report
/// decides: a device that refused the render's rate (the track then plays
/// live) or a conversion that finished mid-track does not turn the row
/// green over live sound. Before that (a press, a track still getting
/// ready), the row's records say. BIT-PERFECT the same: the source heard.
function rowFromFile(e) {
    if (!e) return false;
    const aeName = AE_NAME.test(e.name || '');
    const s = status;
    if (s?.audible && e.trackId != null && s.trackId === e.trackId
        && s.state && s.state !== 'preparing' && s.state !== 'stopped' && !pressNow()) {
        return s.audible.source === 'file' || aeName;
    }
    return !!playedFile(e) || aeName;
}

function syncAirLive() {
    const sh = shownNow();
    let live = false;
    // A press in the library is the track shown from the press on.
    const pressed = pressNow();
    if (pressed) {
        const e = state.list.find(x => x.path === pressed);
        live = e ? !rowFromFile(e) : !AE_NAME.test(pressed);
    } else if (sh?.id != null && sh.state && sh.state !== 'stopped') {
        const e = entryOfTrack(sh.id);
        live = e ? !rowFromFile(e) : !(status && playsConverted(status));
    }
    document.documentElement.classList.toggle('air-live', live);
}

globalThis.addEventListener?.(PRESS_EVENT, () => syncAirLive());

/// Redraw the rows of these track ids.
let lastAirKey = '';
function refreshNowRows(...trackIds) {
    syncAirLive();
    const ids = new Set();
    for (const t of trackIds) {
        const e = t != null ? entryOfTrack(t) : null;
        if (e) ids.add(e.id);
    }
    if (ids.size) refreshRows(ids);
}
function current() {
    if (intent && performance.now() - intent.at < INTENT_MS) return { id: intent.id, state: intent.state };
    return { id: now.id, state: status?.state };
}

// ── the list ↔ the player's queue ─────────────────────────────────────

/// The row of a player track: in the list shown, else in the playlist that
/// plays while another one is shown (library.js).
const entryOfTrack = id => state.list.find(e => e.trackId === id) ?? heldEntryOf(id) ?? undefined;

const samePath = (a, b) => !!a && !!b
    && a.replace(/\//g, '\\').toLowerCase() === b.replace(/\//g, '\\').toLowerCase();

/// The chain of a converted file played from disk, as [tok, state, why]:
/// the conversion's own record (this row's, else any row's — the file is one
/// thing on disk), else the converter's queue entry that wrote it (its chain
/// can reach the queue a poll after the record was taken), else the stages
/// the backend read off the file's name. A record wins only when it holds at
/// least every stage the name lists.
function diskChain(trackId, path, nameStages) {
    const fromName = Array.isArray(nameStages) ? nameStages : [];
    if (!path) return fromName;
    const entry = entryOfTrack(trackId);
    const recs = [...(entry?.convs || []), ...state.list.flatMap(e => e === entry ? [] : (e.convs || []))];
    const rec = recs.find(c => samePath(c.out, path));
    const q = [...(state.convFileQueue || [])].reverse().find(f => samePath(f.outPath, path));
    const fired = ch => (ch || []).filter(r => r[1] === 1).length;
    for (const ch of [rec?.labChain, q?.labChain]) {
        if (ch?.length && fired(ch) >= fromName.length) return ch;
    }
    return fromName;
}

async function onAdded(entries, list = getActiveId()) {
    let r;
    try {
        // The playlist they are in: what plays next never leaves it.
        r = await invoke('player_add', { paths: entries.map(e => e.path), list });
    } catch (e) {
        showUiError(tr('player.errRead', { e }));
        return;
    }
    const ids = new Set();
    for (const t of r.tracks || []) {
        const e = entries.find(x => x.path === t.path && x.trackId == null);
        if (!e) continue;
        e.trackId = t.id;
        e.info = t;
        // a CUE sheet's track ("<sheet>.cue\03.flac") goes by its title
        if (t.title && /\.cue[\\/][^\\/]+$/i.test(e.path)) e.name = t.title;
        ids.add(e.id);
    }
    // Rows let go while the player read them (another playlist shown
    // meanwhile): their tracks leave the player too.
    for (const e of entries) {
        if (e.trackId != null && !inPlaylists(e.trackId)) invoke('player_remove', { id: e.trackId }).catch(() => {});
    }
    // A file the player could not open would fail the conversion the same
    // way: the row says so instead of offering buttons that cannot work.
    for (const e of entries) {
        if (e.trackId != null) continue;
        e.unreadable = (r.errors || []).find(m => m.includes(e.path)) || tr('player.unreadable');
        ids.add(e.id);
    }
    refreshRows(ids);
    if (r.errors?.length) showUiError(r.errors.join('\n'));
    // Dropped into the middle of the list: the player's queue takes the
    // list's order (it appended them).
    const tail = state.list.slice(-entries.length);
    if (entries.some((e, i) => tail[i] !== e)) {
        invoke('player_reorder', { ids: state.list.map(e => e.trackId).filter(id => id != null) }).catch(showUiError);
    }

    // Register M settings for any M tracks we just added, so the prefetch
    // chain uses the right settings even if the global rack changes later.
    for (const e of entries) {
        if (e.trackId == null) continue;
        const snap = getMSettings(e);
        if (isMActive(e) && snap) {
            const s = buildPlayerSettingsFromSnap(snap);
            invoke('player_set_track_settings', { id: e.trackId, settings: s }).catch(() => {});
        }
    }
    // The rows have the player's ids now, so the map of which rows play a
    // converted file can name them. At start the list is restored before the
    // player answers: the map went out without these rows and nothing sent
    // it again — a converted row played live after a restart (Anton 28.09).
    sendNow();
}

function onRemoved(e) {
    if (e.trackId != null) {
        invoke('player_remove', { id: e.trackId }).catch(() => {});
        if (e.trackId === mLiveId) {
            mLiveId = null;
        }
    }
}

function onPlay(entry) {
    // Hybrid-Phase may analyse the track first: ▶ shows it filling.
    hpPrepArm();
    if (!entry) {
        // The transport's ▶/⏸: pause, resume, or start the list from the top.
        const cur = current();
        if (cur.state === 'playing') { intend('paused'); return invoke('player_pause').catch(showUiError); }
        if (cur.state === 'paused') { intend('playing'); return flushRack().then(() => invoke('player_play')).catch(showUiError); }
        // A track is getting ready (with Instant start off, its whole chain
        // first): ▶ waits for it rather than start the list from the top.
        if (cur.state === 'preparing') return;
        // The input played last (its ■): ▶ listens to it again.
        if (lastSource === 'input') { invoke('player_input_listen').catch(showUiError); return; }
        // After one ■ the track it stopped starts over; after two, the list's first.
        const again = stoppedId != null && lastSource === 'list' ? state.list.find(e => e.trackId === stoppedId) : null;
        stoppedId = null;
        const first = again || state.list.find(e => e.trackId != null);
        const stream = lastStream();
        if (stream && (lastSource === 'radio' || !first)) { playRadio(stream); return; }
        if (first) {
            lastSource = 'list';
            setHeld(true);
            intend('playing', first.trackId);
            startSwitch(first.trackId);
            flushRack().then(() => invoke('player_play', { id: first.trackId }))
                .catch(e => { endSwitch(); showUiError(e); });
        } else if (state.list.length) {
            showUiError(tr('player.nothingPlayable'));
        }
        return;
    }
    stoppedId = null;
    if (entry.trackId == null) {
        showUiError(tr('player.cannotRead', { name: entry.name }));
        return;
    }
    // Another track is getting ready: the rows' ▶ wait for it — with Instant
    // start off not (see shownNow).
    if (switching && instantStart) return;
    // ▶ on the row that is playing pauses it; on a paused one, resumes; on
    // the one still being prepared, waits for it rather than starting over.
    const cur = current();
    if (cur.id === entry.trackId && cur.state === 'preparing') return;
    if (cur.id === entry.trackId && cur.state === 'playing') { intend('paused', entry.trackId); return invoke('player_pause').catch(showUiError); }
    if (cur.id === entry.trackId && cur.state === 'paused') { intend('playing', entry.trackId); return flushRack().then(() => invoke('player_play')).catch(showUiError); }
    setHeld(true);

    // M track: apply its settings to the rack DOM before play so the
    // backend starts with the right chain from frame one. The play waits for
    // the backend to have taken them: sent in the same tick, the play ran
    // first, from the track's old copy, and the chain the memory asked for
    // only arrived with the re-render seconds later.
    let ready = null;
    if (!bitPerfect && isMActive(entry)) {
        const snap = getMSettings(entry);
        if (snap) {
            // Save the current rack as base before the first M track takes over.
            saveBaseRackIfAbsent();
            applyMSnapshot(snap);
            mLiveId = entry.trackId;
            ready = Promise.all([pushTrackSettings(mKey(entry.name)), sendNow()]);
        }
    } else {
        // Non-M track: restore the base rack if an M track was playing before.
        if (getBaseRack()) {
            restoreAndClearBaseRack();
            ready = sendNow();
        }
        mLiveId = null;
    }

    lastSource = 'list';
    intend('playing', entry.trackId);
    startSwitch(entry.trackId);
    Promise.all([ready, flushRack()])
        .then(() => invoke('player_play', { id: entry.trackId }))
        .catch(e => { endSwitch(); showUiError(e); });
}

/// What ▶ would start while nothing plays (onPlay), for the transport's row
/// (transport.js).
const transportContext = () => ({
    lastSource, stream: !!lastStream(), file: state.list.some(e => e.trackId != null),
});

/// Play a stream: the radio view's station or address, or ▶ after a
/// stream's Stop. Returns the words why it cannot, or null.
function playRadio(url) {
    const u = String(url || '').trim();
    if (!isStreamAddress(u)) return RADIO_TEXTS.address;
    const start = () => {
        lastSource = 'radio';
        rememberStream(u);
        intent = null;
        endSwitch();
        leaveShowcase();
        setHeld(true);
        flushRack().then(() => invoke('player_radio', { url: u })).catch(showUiError);
    };
    // The first station asks for its filter and waits for it to be made; what
    // plays goes on meanwhile, and Cancel leaves it so.
    const s = collectPlayerSettings();
    const max = ceilings.get($('plDevice')?.value)?.fs;
    radioReady(invoke, s, max ? Math.min(max, s.fsMultiplier) : s.fsMultiplier)
        .then(ok => { if (ok) start(); }).catch(showUiError);
    return null;
}

/// The track the transport's ■ stopped: ▶ plays it again from its start.
/// A second ■ (nothing playing) forgets it, and ▶ starts the list from the
/// top (Anton 08.12).
let stoppedId = null;

/// The transport's ■ as pressed: remembers or forgets the track for ▶.
function stopPressed() {
    const cur = current();
    const on = ['playing', 'paused', 'preparing'].includes(cur.state);
    stoppedId = on && cur.id != null && state.list.some(e => e.trackId === cur.id) ? cur.id : null;
    stopPlayer();
}

/// Stop: the transport's ■.
function stopPlayer() {
    intent = null;
    endSwitch();
    leaveShowcase();
    invoke('player_stop').catch(showUiError);
    setHeld(false);
}

/// Rows taken out of a playlist by hand (a row's x, Clear, the playlist
/// deleted): the track on the air, or on its way there, stops with its row —
/// it played on with "Nothing playing" in the foot (Anton 21.11).
function stopIfOn(entries) {
    const ids = new Set(entries.map(e => e.trackId).filter(t => t != null));
    if (!ids.size) return;
    const cur = current();
    const live = st => !!st && st !== 'stopped';
    if ((ids.has(now.id) && live(status?.state)) || (ids.has(cur.id) && live(cur.state))
        || (switching && ids.has(switching.id))) stopPlayer();
}

/// BIT-PERFECT turned off on a remembered track: the player plays its M
/// rack from now on (BIT-PERFECT is above M while it is on), so the rack
/// shows it too, as when that track starts. It went on showing the base
/// rack while the player played the remembered one.
function takeMemoryOfPlaying() {
    const cur = current();
    if (cur.id == null || !cur.state || cur.state === 'stopped') return;
    const entry = entryOfTrack(cur.id);
    const snap = entry && isMActive(entry) ? getMSettings(entry) : null;
    if (!snap) return;
    saveBaseRackIfAbsent();
    applyMSnapshot(snap);
    mLiveId = entry.trackId;
    pushTrackSettings(mKey(entry.name));
}

// ── what the player does not play: held while a track is on ────────────
// Three controls change the converted file and never the sound here: a
// custom .npy filter (the player plays the filter matrix), Polyphase FIR
// (the player always renders through it) and Album Level (one gain across
// a batch). While a track plays, is paused or is getting ready they hold —
// dimmed, with the not-allowed cursor, and a press on one says at once why
// — and Stop lets them go (Anton 1.10). PFR is switched on for the track,
// so the rack shows what plays, and back off on Stop if the listener had it
// off: the saved settings keep the listener's own (state.pfrBeforePlay).
// PFR is the one that plays, so it holds lit, not dimmed — dimmed it read
// as switched off (Anton 3.10). A
// filter loaded before ▶ stays loaded: the ≈ chip says the player plays the
// matrix instead.

// UI texts.
const HOLD_TEXTS = {
    npy: tr('player.holdNpy'),
    pfr: tr('player.holdPfr'),
    alb: tr('player.holdAlb'),
};
// The rack's badges are buttons with data-id; their checkboxes live apart,
// hidden (dsprack.js), and are what a held badge keeps as it was.
const HELD = [
    { sel: '#convLoadFilterBtn', tip: HOLD_TEXTS.npy },
    { sel: '#convClearFilterBtn', tip: HOLD_TEXTS.npy },
    { sel: '.lab-badge[data-id="convFirResampling"]', tip: HOLD_TEXTS.pfr, input: 'convFirResampling', lit: true },
    { sel: '.lab-badge[data-id="convAlbumLevel"]', tip: HOLD_TEXTS.alb, input: 'convAlbumLevel' },
];
let held = null;           // null, or { checkbox id → the value it holds }
let heldAt = 0;
// ▶, ⏮ and ⏭ hold at once, before the player says it plays; a press that
// starts nothing is let go when the player still says stopped after this.
const HOLD_GRACE_MS = 3000;

/// PFR's checkbox to `on`, as a click would leave it.
function setPfr(on) {
    const cb = $('convFirResampling');
    if (!cb || cb.checked === on) return;
    cb.checked = on;
    cb.dispatchEvent(new Event('change', { bubbles: true }));
    // Repaint the rack so the badge reflects the updated checkbox state.
    syncDspRack();
}

function setHeld(on) {
    if (on) heldAt = performance.now();
    if (!!held === on) return;
    if (on) {
        // Kept first: the change that switches PFR on saves the settings.
        state.pfrBeforePlay = !!$('convFirResampling')?.checked;
        setPfr(true);
        held = Object.fromEntries(HELD.filter(h => h.input).map(h => [h.input, !!$(h.input)?.checked]));
    } else {
        // Let go first: the guard would put PFR back on otherwise.
        held = null;
        const was = state.pfrBeforePlay;
        state.pfrBeforePlay = null;
        if (was === false) setPfr(false);
    }
    for (const h of HELD) {
        const el = document.querySelector(h.sel);
        if (!el) continue;
        el.classList.toggle('pl-held', on);
        el.classList.toggle('pl-held-lit', on && !!h.lit);
        // A badge's tooltip is built by dsprack.js, which adds this line;
        // a button's is its data-tip, put back as it was on Stop.
        if (el.classList.contains('lab-badge')) {
            if (on) el.dataset.holdTip = h.tip;
            else delete el.dataset.holdTip;
        } else if (on) {
            el.dataset.tipIdle = el.dataset.tip ?? '';
            el.dataset.tip = h.tip;
        } else {
            if (el.dataset.tipIdle) el.dataset.tip = el.dataset.tipIdle;
            else delete el.dataset.tip;
            delete el.dataset.tipIdle;
        }
    }
}

// ── transport SVG icons ───────────────────────────────────────────────
// Inline SVG instead of Unicode glyphs: these are geometrically centred in
// their viewbox and rendered consistently across every font renderer.
// The play triangle centroid is shifted ~1 px right (M6 vs M5) to compensate
// for the optical illusion that makes an equal-sided triangle look left-heavy.

const SVG_PREV = `<svg viewBox="0 0 16 16" fill="currentColor" aria-hidden="true"><rect x="2" y="2.5" width="2.5" height="11" rx="1"/><path d="M14 3.5 L6 8 L14 12.5Z"/></svg>`;
// The triangle's box sits one unit right of centre (4.5–13.5 of 16): centred
// by its box it looks pushed left, centred by its centroid it looks pushed
// right; one unit is where it reads as centred in the circle.
const SVG_PLAY = `<svg viewBox="0 0 16 16" fill="currentColor" aria-hidden="true"><path d="M4.5 2.5 L13.5 8 L4.5 13.5Z"/></svg>`;
// y=3 (integer) so the bars' top and bottom land on whole viewBox units;
// height 10 keeps the vertical centre at y=8. shape-rendering crispEdges
// ensures the rectangular bars render on whole device pixels.
const SVG_PAUSE = `<svg viewBox="0 0 16 16" fill="currentColor" aria-hidden="true" shape-rendering="crispEdges"><rect x="3" y="3" width="3.5" height="10" rx="1.2"/><rect x="9.5" y="3" width="3.5" height="10" rx="1.2"/></svg>`;
const SVG_STOP = `<svg viewBox="0 0 16 16" fill="currentColor" aria-hidden="true"><rect x="3" y="3" width="10" height="10" rx="1.5"/></svg>`;
// The output device: a loudspeaker cabinet in three-quarter view — its
// front with the woofer and the tweeter, its side receding to the right
// (Anton 27.09: a speaker you recognise at a glance).
const SVG_DEVICE = `<svg viewBox="0 0 20 20" fill="none" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">`
    + `<path d="M13 2.2 17.2 4.3V15.7L13 17.8" opacity=".7"/><rect x="3" y="2.2" width="10" height="15.6" rx="1.2"/>`
    + `<circle cx="8" cy="12.3" r="3.1"/><circle cx="8" cy="12.3" r="0.9" fill="currentColor" stroke="none"/><circle cx="8" cy="5.6" r="1.4"/></svg>`;
const SVG_NEXT = `<svg viewBox="0 0 16 16" fill="currentColor" aria-hidden="true"><path d="M2 3.5 L10 8 L2 12.5Z"/><rect x="11.5" y="2.5" width="2.5" height="11" rx="1"/></svg>`;
// One icon per repeat mode, so the button tells which one is on by itself.
// Off: a plain down arrow — the list plays once, top to bottom, and stops.
// Shifted down 0.25 units so the arrow's geometric centre lands at y=8 (the
// viewBox centre) and the icon reads as optically centred in its circle.
const SVG_REPEAT_OFF = `<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M8 2.75V13.25M4.2 9.45 8 13.25l3.8-3.8"/></svg>`;
// Whole list: two circular arrows chasing each other. stroke-width matches the
// down arrow so every repeat icon has the same on-screen stroke thickness.
const SVG_REPEAT_ALL = `<svg viewBox="-0.5 -0.5 17 17" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M2.8 5A6 6 0 0 1 14 8M12.5 6.5 14 8l1.5-1.5M13.2 11A6 6 0 0 1 2 8M0.5 9.5 2 8l1.5 1.5"/></svg>`;
// One track: thin "1 with flag and underline". stroke-width matches the down
// arrow (1.4) so every repeat icon paints the same on-screen stroke thickness.
const SVG_REPEAT_ONE = `<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M6 5.5 L8.5 3 L8.5 13"/><path d="M5.5 13 L11.5 13"/></svg>`;

// ── repeat-button state ───────────────────────────────────────────────

// The rack's tooltip (dsprack.js reads data-lab-*) rather than a title: a
// native tooltip keeps showing the old mode after a click, this one is
// redrawn on the spot.
const REPEAT_MODES = {
    off: { svg: SVG_REPEAT_OFF, name: tr('player.repeatOff'),
           why: tr('player.repeatOffWhy'),
           next: tr('player.repeatOffNext') },
    all: { svg: SVG_REPEAT_ALL, name: tr('player.repeatAll'),
           why: tr('player.repeatAllWhy'),
           next: tr('player.repeatAllNext') },
    one: { svg: SVG_REPEAT_ONE, name: tr('player.repeatOne'),
           why: tr('player.repeatOneWhy'),
           next: tr('player.repeatOneNext') },
};

function updateRepeatBtn() {
    const btn = $('plRepeat');
    if (!btn) return;
    const m = REPEAT_MODES[repeatMode] || REPEAT_MODES.off;
    btn.innerHTML = m.svg;
    btn.dataset.labTok = 'REPEAT';
    btn.dataset.labName = m.name;
    btn.dataset.labWhy = `${m.why}<span class="hint">${m.next}</span>`;
    btn.setAttribute('aria-label', tr('player.repeatAria', { name: m.name }));
    btn.classList.toggle('pl-repeat-on', repeatMode !== 'off');
    btn.classList.toggle('pl-repeat-one', repeatMode === 'one');
}

// ── the strip over the list ───────────────────────────────────────────

function buildBar() {
    const anchor = $('plListHead') || $('dropZone');
    if (!anchor || $('plBar')) return;
    const bar = document.createElement('div');
    bar.className = 'pl-bar';
    bar.id = 'plBar';
    bar.innerHTML = `
      <div class="pl-top" id="plTop">
        <div class="pl-spec-bg" aria-hidden="true">
          <canvas class="pl-spectrum" id="plSpectrum"></canvas>
        </div>
        <div class="pl-left-slot">
          <div class="pl-transport">
            <button type="button" id="plPrev" title="${esc(tr('player.prev'))}">${SVG_PREV}</button>
            <button type="button" id="plPlay" class="pl-main" title="${esc(tr('player.playPause'))}">${SVG_PLAY}</button>
            <button type="button" id="plStop" title="${esc(tr('player.stop'))}">${SVG_STOP}</button>
            <button type="button" id="plNext" title="${esc(tr('player.next'))}">${SVG_NEXT}</button>
            <button type="button" id="plRepeat" class="pl-repeat" aria-label="${esc(tr('player.repeatAria', { name: tr('player.repeatOff') }))}">${SVG_REPEAT_OFF}</button>
          </div>
          <div class="pl-art-wrap" id="plArtWrap" aria-hidden="true">
            <img class="pl-art" id="plArt" alt="">
            <span class="pl-art-init" id="plArtInit"></span>
          </div>
        </div>
        <div class="pl-now">
          <div class="pl-title" id="plTitle">${tr('player.nothingPlaying')}</div>
          <div class="pl-sub" id="plSub">&#9654; on a row plays it through the rack above</div>
        </div>
        <div class="pl-time-col">
          <span class="pl-time" id="plTime"></span>
          <span class="pl-time-a" id="plTimeA"></span>
          <span class="pl-time-b" id="plTimeB"></span>
          <span class="pl-buf" id="plBuf" style="display:none"></span>
        </div>
      </div>
      <div class="pl-seek" id="plSeek">
        <div class="pl-seek-fill" id="plSeekFill"></div>
        <div class="pl-seek-shimmer" id="plSeekShimmer"></div>
        <span class="pl-seek-thumb" id="plSeekThumb" style="display:none"></span>
        <span class="pl-seek-time-lbl" id="plSeekTimeLbl" style="display:none"></span>
        <span class="pl-seek-hover" id="plSeekHover" aria-hidden="true"><span class="pl-seek-hover-t" id="plSeekHoverT"></span></span>
      </div>
      <div class="pl-dev">
        <span class="pl-devfmt" id="plDevFmt"><span class="pl-dev-pick" id="plDevPick">${SVG_DEVICE}<select id="plDevice" aria-label="${esc(tr('player.device'))}"></select></span><button type="button" id="plOutFmt" class="pl-outfmt" aria-label="${esc(tr('player.outFmt'))}"><span class="pl-outfmt-text"><span id="plOutFmtText">PCM</span><span class="pl-outfmt-ghost" aria-hidden="true">DSD256</span></span><span class="pl-outfmt-caret" aria-hidden="true"></span></button></span>
        <button type="button" id="plBitPerfect" class="pl-bp"
          title="${esc(tr('player.bitPerfectTip'))}"><span class="pl-bp-t">BIT-PERFECT</span></button>
<span class="pl-vol-ic" aria-hidden="true"><svg viewBox="0 0 20 20" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><path d="M3 8v4h3l4 3.500v-11L6 8z"/><path d="M13 7.500a3.500 3.500 0 0 1 0 5M15 5a7 7 0 0 1 0 10"/></svg></span>
        <span class="pl-vol-wrap"><input type="range" id="plVol" min="-60" max="0" step="0.1" value="0" aria-label="${esc(tr('player.volume'))}"><span class="pl-vol-tip" id="plVolTip"></span></span>
        <span class="pl-vol-text" id="plVolText">0.0 dB</span>
      </div>
      <div class="pl-status" id="plStatus"><span id="plStatusBadges"></span><span id="plStatusMsg" class="pl-status-msg"></span><span class="pl-arm" id="plArm" aria-hidden="true"><span class="pl-arm-fill" id="plArmFill"></span></span></div>`;
    anchor.parentNode.insertBefore(bar, anchor);
    initSpectrum();
    requestAnimationFrame(() => { snapTransport(); snapShowcaseSlide(); });
    document.fonts?.ready.then(() => { snapTransport(); snapShowcaseSlide(); });
    window.addEventListener('resize', () => { snapTransport(); snapShowcaseSlide(); });
}

// The strip's height comes out of the text sizes above it, so its top
// usually falls between two device pixels, and the icons then land half a
// pixel apart: play/pause read higher than their neighbours. Shift the
// left slot (which contains the transport) by the fractional X and Y
// offsets so every button, and every icon in it, sits on whole device
// pixels. Targeting the slot rather than the transport preserves the CSS
// transform on the transport itself (used by the showcase scale). A resize
// also fires when the window moves to a display with another scaling.
function snapTransport() {
    const slot = document.querySelector('.pl-left-slot');
    if (!slot) return;
    slot.style.transform = '';
    const dpr = window.devicePixelRatio || 1;
    const rect = slot.getBoundingClientRect();
    const fy = rect.top  * dpr; const fracY = fy - Math.floor(fy);
    const fx = rect.left * dpr; const fracX = fx - Math.floor(fx);
    const dy = (fracY > 0.001 && fracY < 0.999) ? (1 - fracY) / dpr : 0;
    const dx = (fracX > 0.001 && fracX < 0.999) ? (1 - fracX) / dpr : 0;
    if (dy || dx) slot.style.transform = `translate(${dx}px,${dy}px)`;
}

function fmtTime(s) {
    if (!isFinite(s) || s < 0) return '0:00';
    return `${Math.floor(s / 60)}:${String(Math.floor(s % 60)).padStart(2, '0')}`;
}
const fmtRate = hz => { const k = hz / 1000; return (Number.isInteger(k) ? k.toFixed(0) : k.toFixed(1)) + ' kHz'; };
const fmtDb = db => (db === 0 ? '0 dB' : db.toFixed(1) + ' dB');
// The level beside the volume slider: one decimal always ("0.0 dB", "−5.5 dB",
// a true minus), right-aligned in a box as wide as "−60.0 dB" (player.css), so
// the last digits stay put as the level moves.
const fmtVolText = db => (db < 0 ? '−' : '') + Math.abs(db).toFixed(1) + ' dB';

// ── badge rendering ───────────────────────────────────────────────────
// The markup of dsprack.js cb(), the one badge of every place, so the global
// tooltip handler in dsprack.js picks up these spans and shows their tooltip.

/// The status line is rebuilt on every poll, which restarts any CSS animation
/// in it; a negative delay taken from the page clock keeps the phase running
/// across rebuilds (the pending pulse, the blinking taps chip).
const animPhase = periodMs => `animation-delay:-${(performance.now() % periodMs / 1000).toFixed(3)}s`;

function cbHtml(cls, tok, name, hue, why) {
    const style = cls.split(' ').includes('pending') ? animPhase(1500) : '';
    if (tok === 'CUE' && (cls === 'fired' || cls === 'pending')) {
        const { tip } = cueMode(isRackOn('convLabXtc'));
        return cb(cls, tok, name, hue, why ? `${tip} ${why}` : tip, style);
    }
    // On its way: the strength it will play at (what is heard says its own).
    if (tok === 'AMB' && cls === 'pending') return cb(cls, tok, name, hue, why || ambName(ambStep()), style);
    return cb(cls, tok, name, hue, why, style);
}

// Whether a DSP stage is currently on in the rack DOM.
const isRackOn = id => !!document.getElementById(id)?.checked;


/// The player's chain as arming.js reads it: each stage's rack id and token.
const chainStages = () => PLAYER_CHAIN.map(id => ({ id, tok: FEAT_BY_ID[id].tok }));

/// The rack's filter size (the converter's taps slider).
const rackTaps = () => TAP_PRESETS[Math.min(Math.max(0, parseInt($('convTapSlider')?.value || '0')), TAP_PRESETS.length - 1)];

/// Something of the rack is on its way to the air: a change not sent yet or
/// just sent, a rebuild, the player's arming at work (tapsChip's onItsWay).
const rackOnItsWay = s => sendTimer !== null || performance.now() - rackSentAt < RACK_SENT_GRACE_MS
    || !!s?.rebuilding || !!s?.arming?.busy;

/// The chain the status line, the rack's badges and the bar count with
/// (arming.js airOf): made ready before its first sound, a track plays
/// through the rack unless BIT-PERFECT or its converted file plays it.
function airNow(s) {
    const disk = !!s?.trackId && !!(listHooks.rendered?.() ?? []).find(r => r.id === s.trackId)?.path;
    // The EQ plays live at the output: heard as soon as it is on.
    return withLiveEq(airOf(s, !bitPerfect && !disk), isRackOn('convEq'), eqActive({ ...getEqState(), on: true }));
}

/// A converted file is what is heard: the track's converted copy, or a file
/// this app converted, played as it is (its name carries the [AE · …] stamp).
function playsConverted(s) {
    if (!s?.trackId) return false;
    if (airNow(s)?.source === 'file') return true;
    return /\[AE · [^\]]+\]\.[a-z0-9]+$/i.test(state.list.find(e => e.trackId === s.trackId)?.name || '');
}

/// Build the dimmed preview badges shown while the player is stopped.
/// Reflects what WILL play: every rack stage that is currently on in the
/// UI, plus the taps chip, quiet (`pl-preview`, player.css) with no pulse.
/// BIT-PERFECT mode shows nothing: no stage will play (its button says the mode).
function buildStoppedPreviewBadges() {
    if (bitPerfect) return '';
    const parts = [];
    for (const id of PLAYER_CHAIN) {
        if (!isRackOn(id)) continue;
        const feat = FEAT_BY_ID[id];
        const cue = id === 'convLabCue' ? cueMode(isRackOn('convLabXtc')) : null;
        parts.push(cb('pl-preview', feat.tok, feat.name, feat.hue, id === 'convLabAmbience' ? ambName(ambStep()) : cue?.tip ?? null));
    }
    // Taps chip — the slider's size, labelled as the playing chip is.
    const tapStr = isIdealSlot(rackTaps()) ? idealSlotLabel(rackTaps()) : tapsLabel(rackTaps());
    if (tapStr) {
        parts.push(`<span class="pl-tok pl-tap pl-preview">${markShiftHtml(esc(tapStr))}</span>`);
    }
    return parts.join('');
}

// UI text: HP's badge while it prepares the track.
const HP_PREPARING_WHY = tr('player.hpPreparing');
const HP_DEFERRED_WHY = tr('player.hpDeferred');

/// Build the status-line badge HTML for a live source.
///
/// Three badge states, tracked against what the output thread is actually
/// hearing right now (audible.stages) vs. what the rack says:
/// - fired/skipped/failed: in audible.stages and in the rack (normal).
/// - pending: in the rack but not yet audible (dim + subtle pulse).
/// - leaving: audible but no longer in the rack (lit, fading out).
function buildLiveBadges(aud) {
    const parts = [];

    // Soundstage, first: the track's own scene (no switch of the rack's).
    // Lit while the scene is heard (the chain adds it live, or a converted
    // file has it baked in); switching in while the track is still being
    // taken apart into its instruments.
    const stageHeard = (aud.stages || []).find(([t]) => normTok(t) === 'STAGE');
    if (status?.stagePlaying || stageHeard) {
        parts.push(cbHtml('fired', 'STAGE', tr('player.stage'), 'stage', stageHeard?.[2] || tr('player.stageHeard')));
    } else if (stageOn(status?.trackPath)) {
        parts.push(cbHtml('pending', 'STAGE', tr('player.stage'), 'stage', tr('player.stagePending')));
    }

    for (const { id, state: stageState, st, why } of stageStates(aud, chainStages(), isRackOn)) {
        const feat = FEAT_BY_ID[id];

        if (stageState === 'on') {
            const cls = st === 1 ? 'fired' : st === 3 ? 'failed' : 'skipped';
            const fallback = st === 1 ? tr('player.ranChanged')
                : st === 3 ? tr('player.ranFailed')
                : tr('player.ranNothing');
            parts.push(cbHtml(cls, feat.tok, feat.name, feat.hue, why || fallback));
        } else if (stageState === 'pending') {
            // On in the rack but not yet flowing through the output.
            const isHp = feat.tok === 'HP' || feat.tok === 'αHP';
            // Hybrid-Phase preparing the track before its sound: it works,
            // so it is on — lit, not switching in (Anton 30.10).
            if (isHp && hpPreparing(status?.trackId ?? null)) {
                parts.push(cbHtml('fired', feat.tok, feat.name, feat.hue, aud.hpDeferred ? HP_DEFERRED_WHY : HP_PREPARING_WHY));
                continue;
            }
            // Hybrid-Phase's own reason first: the first variant plays its
            // other stages already, and a pair on its way says why.
            const pendWhy = (aud.hpHeld && isHp)
                ? tr('player.hpHeld')
                : (aud.hpDeferred && isHp)
                ? HP_DEFERRED_WHY
                : aud.quick
                ? tr('player.quick')
                : tr('player.switchingIn');
            parts.push(cbHtml('pending', feat.tok, feat.name, feat.hue, pendWhy));
        } else {
            // Still audible from before the rack switch: leaving.
            // Keep the stage's own state class so a skipped stage stays grey
            // (never promoted to lit) and a fired stage stays lit.
            const ownCls = st === 1 ? 'fired' : st === 3 ? 'failed' : 'skipped';
            const fallback = st === 1 ? tr('player.ranChanged')
                : st === 3 ? tr('player.ranFailed')
                : tr('player.nothingToDo');
            const leavingWhy = (why || fallback) +
                ' · ' + tr('player.switchingOut');
            parts.push(cbHtml(ownCls + ' leaving', feat.tok, feat.name, feat.hue, leavingWhy));
        }
    }

    // Taps chip (e.g. "30M"): neutral white-outline chip, not a DSP stage.
    // Switching (arming.js tapsChip: the rack's size not heard yet): the
    // outline flows, the digits breathe, the size is the one on its way.
    // Gains pl-tap-warn while a downgrade is unacknowledged; tooltip switches
    // to the rich format explaining why the player switched automatically.
    const chip = tapsChip(aud, rackTaps(), rackOnItsWay(status));
    if (chip) chip.label = shownTapsLabel(chip.label);   // the ideal position: the track's size
    if (chip?.switching) {
        parts.push(
            `<span class="pl-tok pl-tap pl-tap-switch" style="${animPhase(1500)}"` +
            ` title="${esc(tr('player.tapSwitching', { label: chip.label }))}">${markShiftHtml(esc(chip.label))}</span>`
        );
    } else if (chip) {
        const isWarn = aud.downgrade != null && tapWarnAckKey !== tapWarnKey(aud.downgrade);
        const low = loweredTaps(status);
        if (isWarn) {
            const why = tapWarnText(aud.downgrade);
            parts.push(
                `<span class="pl-tok pl-tap pl-tap-warn" style="${animPhase(2400)}"` +
                ` data-lab-why="${esc(why)}"` +
                ` data-lab-tok="${esc(aud.taps)}"` +
                ` data-lab-name="${esc(tr('player.taps'))}"` +
                ` data-lab-hue="rgba(255,255,255,0.82)">${markShiftHtml(esc(shownTapsLabel(aud.taps)))} ↓</span>`
            );
        } else if (low) {
            // Acknowledged, still stepped down: marked steadily, as the
            // Resolution cell says it (500M → 10M).
            parts.push(
                `<span class="pl-tok pl-tap pl-tap-low" title="${esc(tapLowText(aud.downgrade))}">${markShiftHtml(esc(shownTapsLabel(aud.taps)))} ↓</span>`
            );
        } else {
            parts.push(
                `<span class="pl-tok pl-tap" title="${esc(buildTapsTip(aud))}">${markShiftHtml(esc(shownTapsLabel(aud.taps)))}</span>`
            );
        }
    }

    return parts.join('');
}

/// The badges of a stream's chain: the stages it runs, as the chain says
/// (or as its tokens name them: the phase), and the stages of the rack it
/// cannot run, grey, with why. Nothing switches in or out on a stream: a
/// rack change tunes it in again. Before anything is heard, what will play.
function buildRadioBadges(aud, s) {
    if (!s?.audible) return buildStoppedPreviewBadges();
    const heard = new Map((aud.stages || []).map(([tok, st, why]) => [normTok(tok), [st, why]]));
    const tokens = new Set((s.chain || []).map(normTok));
    const parts = [];
    for (const { id, tok } of chainStages()) {
        const feat = FEAT_BY_ID[id];
        const h = heard.get(normTok(tok)) || (tokens.has(normTok(tok)) ? [1, ''] : null);
        if (h) {
            const [st, why] = h;
            const cls = st === 1 ? 'fired' : st === 3 ? 'failed' : 'skipped';
            parts.push(cbHtml(cls, feat.tok, feat.name, feat.hue, why || 'Ran and changed the audio.'));
        } else if (isRackOn(id)) {
            parts.push(cbHtml('skipped', feat.tok, feat.name, feat.hue, RADIO_TEXTS.notLive));
        }
    }
    if (aud.taps) parts.push(`<span class="pl-tok pl-tap" title="${esc(buildTapsTip(aud))}">${markShiftHtml(esc(shownTapsLabel(aud.taps)))}</span>`);
    return parts.join('');
}

/// The steady lowered chip's tooltip: the blinking one's, without the
/// dismiss.
function tapLowText(downgrade) {
    if (!downgrade) return '';
    const key = downgrade.reason === 'gpu-failed' ? GPU_CHIP_TEXTS.tapGpuFailed
        : downgrade.reason === 'factor' ? GPU_CHIP_TEXTS.tapFactor
        : downgrade.reason === 'vram' ? GPU_CHIP_TEXTS.tapVram
        : GPU_CHIP_TEXTS.tapPower;
    return tr(key, { from: downgrade.from, to: downgrade.to });
}

/// Expand the {from}/{to} placeholders in the taps-warn tooltip text.
function tapWarnText(downgrade) {
    if (!downgrade) return '';
    return tapLowText(downgrade) + ' ' + tr('player.tapDismiss');
}

/// HTML for the GPU chip in the status line.
/// Present when aud.gpu is 'on' or 'failed'; absent when null.
/// Never removed mid-track after a failure — switches to pl-gpu-failed style.
function buildGpuChipHtml(aud) {
    const gpu = aud?.gpu;
    if (!gpu) return '';
    const failed = gpu === 'failed';
    const cls    = failed ? 'pl-tok pl-gpu pl-gpu-failed' : 'pl-tok pl-gpu';
    const tok    = 'GPU';
    const name   = failed ? tr('player.gpuFailedName') : tr('player.gpuRenderer');
    const hue    = failed ? 'rgba(239,68,68,0.9)' : '#38bdf8';
    const why    = failed ? GPU_CHIP_TEXTS.failed : GPU_CHIP_TEXTS.active;
    return `<span class="${cls}" data-lab-why="${esc(why)}"` +
        ` data-lab-tok="${esc(tok)}" data-lab-name="${esc(name)}"` +
        ` data-lab-hue="${esc(hue)}">${esc(tok)}</span>`;
}

/// Compact metrics chips on the right side: level change and overs warning.
/// The buffer figure is shown separately in the time column (item H).
function buildMetrics(s) {
    if (!s) return '';
    const parts = [];
    const aud = s.audible;

    // Level change: the true-peak gain the chain applied (negative = quieter).
    if (aud && aud.source === 'live' && aud.gainDb < -0.05) {
        const tp = aud.tpDb != null ? aud.tpDb.toFixed(1) : null;
        const ceil = aud.ceilingDb != null ? aud.ceilingDb.toFixed(1) : null;
        let tip = '';
        if (tp != null && ceil != null) {
            tip = tr('player.levelTip', { tp, ceil });
        }
        parts.push(`<span class="pl-metric pl-metric-level" title="${esc(tip)}"><span class="pl-metric-k">${esc(tr('player.level'))} </span>${aud.gainDb.toFixed(1).replace('-', '−')} dB</span>`);
    }

    // Overs warning in BIT-PERFECT mode: the DAC path clips these, the rack
    // would have lowered the level to bring them in range instead.
    if (bitPerfect && s.srcOverPct > 0) {
        const peak = s.srcPeakDb != null ? '+' + s.srcPeakDb.toFixed(1) : '?';
        const tip = tr('player.oversTip');
        parts.push(`<span class="pl-metric pl-metric-warn" title="${esc(tip)}">⚠ ${esc(tr('player.overs'))} ${peak} dBFS</span>`);
    }

    return parts.length ? `<span class="pl-metrics">${parts.join('')}</span>` : '';
}

/// Compact amber ≈ chip when the player cannot match the converter exactly.
/// One chip replaces the old full-sentence note so it never eats the status line.
function approxChipHtml() {
    const approx = approximations();
    if (!approx.length) return '';
    return `<span class="pl-approx-chip" title="${esc(approx.join('\n'))}">≈</span>`;
}

// ── rack arming / disarming (item C) ─────────────────────────────────
// When a DSP stage is switched on during playback but is not audible yet,
// the rack badge's coloured bar breathes (class pl-arming). When a stage is
// still audible after being switched off it dims (class pl-leaving). Both are
// removed once the stage transitions to its new steady state. The strip's
// pending badges pulse in the same rhythm via .cb.pending in player.css.
// A converted file or BIT-PERFECT switches nothing in (arming.js): the rack
// then rests, as when nothing plays. A disk file's name leaves out the
// stages its conversion declined, and their badges used to breathe for the
// whole track.

// A unit is found by its own data-id: the stages' checkboxes live in a hidden
// holder, outside the units, so they never led to one. αHP lives on
// Hybrid-Phase's unit.
const unitOf = id => FEAT_BY_ID[id]?.unit || id;

function updateRackArmingState(s) {
    const air = airNow(s);
    // A stream's chain does not follow the rack stage by stage: nothing breathes.
    const live = s?.state !== 'stopped' && !s?.radio && switchesLive(air);
    // Hybrid-Phase preparing the track works already: its unit is on, not
    // switching in (Anton 30.10).
    const working = new Set(hpPreparing(s?.trackId ?? null) ? ['convHybridPhase'] : []);
    const marks = live ? rackUnitMarks(stageStates(air, chainStages(), isRackOn), unitOf, working) : new Map();

    for (const id of new Set(PLAYER_CHAIN.map(unitOf))) {
        const badge = document.querySelector(`.lab-badge[data-id="${id}"]`);
        if (!badge) continue;

        if (!live) {
            badge.classList.remove('pl-arming', 'pl-leaving', 'pl-armed-fail');
            const t = failedFlashTimers.get(id);
            if (t) { clearTimeout(t); failedFlashTimers.delete(id); }
            continue;
        }

        const x = marks.get(id);
        badge.classList.toggle('pl-arming', !!x?.arming);
        badge.classList.toggle('pl-leaving', !!x?.leaving);

        // One-shot red flash when a stage just appeared as failed.
        if (x?.failed
            && !badge.classList.contains('pl-armed-fail')
            && !failedFlashTimers.has(id)) {
            badge.classList.add('pl-armed-fail');
            failedFlashTimers.set(id, setTimeout(() => {
                badge.classList.remove('pl-armed-fail');
                failedFlashTimers.delete(id);
            }, 800));
        }
    }
}

// ── seeking state ─────────────────────────────────────────────────────

let seeking = false, seekPct = null;
let seekingPending = false;    // after release: waiting for the jump to resolve
let seekSending = null;        // { at, until }: a seek sent after a rack change, not yet the player's
let seekTargetS = null;        // seconds we sought to (for the "near enough" check)
let seekShimmerTimer = null;   // fallback clear in case the backend never confirms
let lastPosS = 0, lastDurS = 0;
let wave = null;               // the seek line as the track's amplitude (seek-wave.js)
// A Discovery track playing as it downloads, with its length known (Anton 12.12):
// { url, posS, durS, share } — timed and seekable within what is in, not LIVE.
let growNow = null;

function updateSeekDrag(pct) {
    const fill = $('plSeekFill');
    const thumb = $('plSeekThumb');
    const lbl = $('plSeekTimeLbl');
    if (fill) fill.style.width = pct * 100 + '%';
    if (thumb) { thumb.style.left = pct * 100 + '%'; thumb.style.display = ''; }
    if (lbl) {
        lbl.textContent = fmtTime(pct * lastDurS);
        // Pin to left edge a little so the label never overhangs the right.
        lbl.style.left = Math.max(0, Math.min(pct * 100, 88)) + '%';
        lbl.style.display = '';
    }
    wave?.drag(pct);
}

function hideSeekDragExtras() {
    const thumb = $('plSeekThumb'), lbl = $('plSeekTimeLbl');
    if (thumb) thumb.style.display = 'none';
    if (lbl) lbl.style.display = 'none';
    wave?.drag(null);
}

// ── render ────────────────────────────────────────────────────────────

/// The status line is written on every poll; it is rebuilt only when what it
/// says changes. A rebuild under a pressed pointer loses the click (the taps
/// chip is clickable), and nodes that stay keep their animations running on
/// their own. The animation phases (animPhase) differ on every poll and are
/// left out of the comparison: they only matter when the nodes are new.
function setBadges(el, html) {
    const key = html.replace(/animation-delay:-[\d.]+s/g, '');
    if (el._badgesKey === key) return;
    el._badgesKey = key;
    el.innerHTML = html;
}

// ── the arming bar ────────────────────────────────────────────────────
// A 2 px line under the badges: how far the player is with bringing the
// rack onto the air (status.arming, arming.rs); when it shows and goes is
// arming.js's. From poll to poll only its style changes.

let armBar = null;

function renderArmBar(s) {
    const bar = $('plArm'), fill = $('plArmFill');
    if (!bar || !fill) return;
    const live = !!s && s.state !== 'stopped' && !bitPerfect;
    let waiting, arming;
    const r = live ? s.radio : null;
    if (r) {
        // A stream tuning in fills the bar with the stream its chain waits
        // for; its own filter or a rack change's new chain being made runs it
        // (no share known). It goes when the stream plays as asked (radioBar).
        arming = radioBar(r);
        waiting = !!arming;
    } else {
        // A stage or the taps on their way — with nothing heard yet, all of them
        // (airNow) — or the next track being made ready while the one before is
        // still heard.
        const air = live ? airNow(s) : null;
        waiting = live && (preparingBeforeSound(s)
            || waitsOnAir(stageStates(air, chainStages(), isRackOn), tapsChip(air, rackTaps(), rackOnItsWay(s))));
        arming = live ? s.arming : null;
        // A rack change waits RACK_SETTLE_MS before it goes out, and the status
        // takes a moment to show it: meanwhile the change is on its way, nothing
        // of it done yet.
        const queued = sendTimer !== null || performance.now() - rackSentAt < RACK_SENT_GRACE_MS;
        if (live && queued && !arming?.busy) {
            arming = { seq: `rack@${Math.round(rackSentAt)}`, frac: 0, busy: true, queued: true };
        }
    }
    armBar = barStep(armBar, { waiting, arming, now: performance.now() });
    const v = barView(armBar);
    if (!v.present) {
        if (bar.classList.contains('breathe')) {
            bar.classList.remove('on', 'breathe');
            fill.classList.add('jump');
            fill.style.transform = 'scaleX(0)';
            fill._f = '0.000';
        }
        return;
    }
    // Under the line's chips, the first to the last (the GPU chip left out:
    // it comes with the chain, and the bar's end must not move then); the
    // whole line while it has none.
    const chips = [...$('plStatusBadges').children].filter(e => e.matches('.cb, .pl-tok') && !e.matches('.pl-gpu'));
    const first = chips[0], last = chips[chips.length - 1];
    const left = first ? first.offsetLeft : 0;
    const width = first ? last.offsetLeft + last.offsetWidth - left : bar.parentElement.clientWidth;
    if (bar._geom !== `${left}:${width}`) {
        bar._geom = `${left}:${width}`;
        bar.style.left = left + 'px';
        bar.style.width = width + 'px';
    }
    if (!bar.classList.contains('breathe')) {
        // Breathing in step with the pending badges (animPhase).
        bar.style.setProperty('--arm-phase', `-${(performance.now() % 1500 / 1000).toFixed(3)}s`);
        bar.classList.add('breathe');
    }
    bar.classList.toggle('on', v.on);
    // No share known: the fill runs along the bar instead of growing.
    bar.classList.toggle('run', !!arming?.run && waiting);
    // A new arming starts where it is, not with a glide back.
    fill.classList.toggle('jump', v.reset);
    const f = v.frac.toFixed(3);
    if (fill._f !== f) {
        fill._f = f;
        fill.style.transform = `scaleX(${f})`;
    }
}


// UI text: a time there is none of (nothing loaded).
const NO_TIME = '–:––';

/// The track on the air at the last status (a version's row loses it when another plays).
let pinTrack = null;

function render() {
    const s = status;
    // The Resolution cell says the taps the player really plays, as the
    // taps chip does.
    setStripLowered(loweredTaps(s));
    radioRender(s);
    inputRender(s);
    setStripRadio(growingMeta(s) ? null : radioPlays(s));
    const st = s?.state || 'stopped';
    const e = s?.trackId != null ? entryOfTrack(s.trackId) : null;
    // A version picked on the Conversions page plays from disk: Sound shows
    // how it was made until it stops (version-view.js).
    // A version is for its listening on the Conversions page: once another
    // track takes the air, the row it was on plays by its settings again
    // (Anton 22.11: the original after an A/B played the version still).
    if (s?.trackId != null && s.trackId !== pinTrack) {
        const was = pinTrack != null ? entryOfTrack(pinTrack) : null;
        if (was?.pin) unpinRow(was);
        pinTrack = s.trackId;
        // Another track on the air, no version on it: the listener's output.
        if (!entryOfTrack(s.trackId)?.pin) outputAfterVersions();
    }
    const pin = pinnedOnAir(s, e, fileOnAir());
    setVersionView(pin ? viewOf(pin.v || { path: pin.out }, recordedSig(pin.out)) : null);
    const info = e?.info;
    // A stream (radio.js): its lines instead of a track's. The input
    // (input.js): the player that plays into it, INPUT, what comes in.
    const il = inputLines(s);
    const rl = il ? { title: il.title, station: il.badge, album: '', tech: inputTech(s) }
        : s?.radio ? radioLines(s) : null;

    // Play/pause icon — swap SVG content in place so focus and hover state
    // on the button itself are not disturbed.
    const plPlay = $('plPlay');
    if (plPlay) {
        const playing = st === 'playing';
        // The name's echo breathes only while music plays (head-title.css).
        document.body.classList.toggle('ht-play', playing);
        // Only when the state changes: rebuilding the icon on every poll put
        // a new <svg> under a pointer that was pressed on the old one, and
        // the click never came.
        if (plPlay.dataset.playing !== String(playing)) {
            plPlay.dataset.playing = String(playing);
            plPlay.innerHTML = playing ? SVG_PAUSE : SVG_PLAY;
            plPlay.title = playing ? tr('player.pause') : tr('player.play');
        }
    }

    $('plTitle').textContent = rl ? rl.title : e ? (info?.title || e.name) : tr('player.nothingPlaying');
    let sub = '';
    if (rl) {
        // A stream: the station and what it plays at; the showcase, the
        // station and the album line its own list gives.
        sub = showcaseMode && st !== 'stopped'
            ? [rl.station, rl.album].filter(Boolean).join(' · ')
            : [rl.station, rl.tech].filter(Boolean).join(' · ');
        if (!showcaseMode && s.device && st !== 'stopped') sub = `${sub} · ${deviceShort(s.device)}`;
    } else if (showcaseMode && e && st !== 'stopped') {
        // Showcase sub: "Artist · Album · Year" from tags, file name as fallback.
        const parts = [];
        if (info?.artist) parts.push(info.artist);
        if (info?.album)  parts.push(info.album);
        if (info?.year)   parts.push(String(info.year));
        sub = parts.length ? parts.join(' · ') : e.name.replace(/\.[^.]+$/, '');
    } else if (e && s.outRate > 0 && st !== 'stopped') {
        // A DSD file: as it is over DoP under BIT-PERFECT, else as the PCM
        // it decodes to (or DoP from the chain).
        const src = s.srcFormat || `${fmtRate(s.srcRate)}${s.bits ? '/' + s.bits : ''}`;
        sub = dsdAsIsLine(s) || (bitPerfect && !s.srcFormat
            ? `bit-perfect · ${src} · ${s.exclusive ? 'exclusive' : 'shared'} ${s.format || ''}`
            : s.dsd
            ? `${src} → ${dsdStripLabel(s.dsd)} · ${dsdWayLine($('plDevice')?.value, s.format)}`
            : `${src} → ${fmtRate(s.outRate)} · ${s.exclusive ? 'exclusive' : 'shared'} ${s.format || ''}`);
        // The device it plays on (Anton 26.09): the short name here, the
        // strip is narrow; the whole one in the tooltip and the big player.
        if (s.device) sub = `${sub.trim()} · ${deviceShort(s.device)}`;
    } else if (e) {
        sub = [info?.artist, info?.album].filter(Boolean).join(' · ');
    } else {
        sub = tr('player.rowHint');
    }
    const subEl = $('plSub');
    subEl.textContent = sub;
    const subTip = s?.device && (e || rl) && st !== 'stopped' && !showcaseMode ? tr('player.playingOn', { device: s.device }) : '';
    // (tooltip.js turns titles into data-tip; written there directly)
    if ((subEl.dataset.tip || '') !== subTip) {
        if (subTip) subEl.dataset.tip = subTip; else delete subEl.dataset.tip;
    }
    playerViewHooks.afterSub?.(s);   // [listening mode]
    playerViewHooks.foot?.(s);       // [the foot's third line: footline.js]

    lastPosS = s?.positionS || 0;
    lastDurS = s?.durationS || info?.durationS || 0;
    {
        const g = growingOnAir(s);
        const gi = g ? wave?.growInfo?.() : null;
        growNow = g && gi ? { url: g.url, path: g.path, posS: g.posS, durS: gi.durS, share: gi.share } : null;
        if (growNow) { lastPosS = growNow.posS; lastDurS = growNow.durS; }
    }
    // The ideal filter's size follows the file that plays (ideal-taps.js),
    // at the FS the chain runs: a DSD output sets its own (chainFs).
    // A file that plays sizes it whether or not a row holds it. Stopped,
    // the rack says its setting by name — "Auto S", not a size (Anton 21.11).
    {
        const rackFs = FS_PRESETS[Math.min(Math.max(0, parseInt($('convFsSlider')?.value || '0')), FS_PRESETS.length - 1)];
        const fs = chainFs(rackFs, bitPerfect ? 0 : parseOutFmt(outFmtPlays())?.multiple || 0);
        const shifted = rackTaps() === IDEAL_SHIFT_SLOT;
        if (!rl && st !== 'stopped' && s?.trackId != null) setIdealTrack(lastDurS, s?.srcRate || 0, fs, shifted);
        else setIdealTrack(0, 0);
        // A stream plays a stored rung: its size, read off the chain that plays.
        setStreamSize(rl && st !== 'stopped' && isIdealSlot(rackTaps()) ? s?.audible?.taps : null);
    }
    refreshStripPlaying(s);
    // A stream has no length: the time it has been heard.
    const rlTimed = rl && !growNow;
    $('plTime').textContent = growNow ? `${fmtTime(lastPosS)} / ${fmtTime(lastDurS)}` : rl ? (st === 'playing' || st === 'paused' ? fmtTime(lastPosS) : '')
        : e ? `${fmtTime(lastPosS)} / ${fmtTime(lastDurS)}` : '';
    // The landscape foot: the time heard before the seek line, the length
    // after it.
    const live = st === 'playing' || st === 'paused';
    const ta = growNow ? fmtTime(lastPosS) : rl ? (live ? fmtTime(lastPosS) : NO_TIME) : e ? fmtTime(lastPosS) : NO_TIME;
    const tb = growNow ? fmtTime(lastDurS) : rlTimed ? (live ? 'LIVE' : NO_TIME) : e && lastDurS > 0 ? fmtTime(lastDurS) : NO_TIME;
    if ($('plTimeA').textContent !== ta) $('plTimeA').textContent = ta;
    if ($('plTimeB').textContent !== tb) $('plTimeB').textContent = tb;

    // Buffer figure: small dim readout under the time counter (item H).
    // Format: "buf 1.2s" — no space before 's', no '· auto'.
    const bufEl = $('plBuf');
    if (bufEl) {
        if (s?.bufferS != null && (st === 'playing' || st === 'paused')) {
            const underText = s.underrunFrames ? ' · ' + tr('player.underruns', { count: s.underrunFrames }) : '';
            const targetText = s.bufferTargetS != null ? ' ' + tr('player.bufTarget', { s: s.bufferTargetS.toFixed(1) }) : '';
            bufEl.title = tr('player.bufTip', { target: targetText, under: underText });
            bufEl.textContent = `buf ${s.bufferS.toFixed(1)}s`;
            bufEl.style.display = '';
        } else {
            bufEl.textContent = '';
            bufEl.style.display = 'none';
        }
    }

    if (!seeking) {
        const pct = lastDurS > 0 ? Math.min(1, lastPosS / lastDurS) : 0;
        $('plSeekFill').style.width = pct * 100 + '%';
    }
    // Nothing to seek in a stream: the bar rests.
    $('plSeek').classList.toggle('pl-seek-live', !!rlTimed);
    // A Discovery track playing as it downloads: what is in so far (seek-wave.js).
    wave?.sync(s?.trackId ?? null, lastDurS > 0 ? lastPosS / lastDurS : 0, lastDurS, !!rl || !e, growingOnAir(s));

    // Jump target marker: while status.jump.pending the playhead (fill) shows
    // the audible position (positionS, still advancing) and the shimmer shows
    // the target being loaded. A newer click moves the target.
    // F4: skip shimmer update while paused — a paused seek is applied at once
    // so hold=true only lasts ~100 ms (chain build), during which targetS
    // would show the old position (not the click target), moving the shimmer
    // away from where the user clicked.
    // Only a seek the listener made has a target to mark: a track start or
    // switch is pending too (target = the current position), and its marker
    // used to stay lit at the start of the bar for the whole track.
    // A seek sent after a rack change (finishSeek) is the player's once the
    // status shows it — pending at its target, or the track there (a seek
    // while paused is made at once). Until then the rack change's own work
    // is what the status says: the band stays where the listener clicked,
    // neither gone nor on the playhead.
    if (seekSending && (performance.now() > seekSending.until
        || (s?.jump?.pending && Math.abs((s.jump.targetS ?? NaN) - seekSending.at) < 0.05)
        || Math.abs((s?.positionS ?? NaN) - seekSending.at) < 0.3)) {
        seekSending = null;
    }
    if (seekingPending && s?.jump?.pending && lastDurS > 0 && s?.state !== 'paused') {
        const tgt = seekSending ? seekSending.at : s.jump.targetS;
        if (tgt != null) placeSeekBand(lastPosS / lastDurS, tgt / lastDurS);
    } else if (!s?.jump?.pending && !seekSending) {
        // Jump resolved (or none) — clear the marker.
        if (seekingPending) {
            seekingPending = false;
            seekTargetS = null;
            if (seekShimmerTimer) { clearTimeout(seekShimmerTimer); seekShimmerTimer = null; }
        }
        $('plSeekShimmer')?.classList.remove('active');
    }

    $('plBitPerfect').classList.toggle('on', bitPerfect);
    renderOutFmt(s);
    $('plVol').disabled = bitPerfect;
    $('plVolText').textContent = bitPerfect ? '—' : fmtVolText(volDb());

    // Update arming/leaving animations on the rack badges every poll.
    updateRackArmingState(s);
    applyRackLock();

    // ── status line ───────────────────────────────────────────────────
    // The line is a flex row with two spans: plStatusBadges (the DSP badges,
    // taps chip, metrics and approx chip) and plStatusMsg (error / busy text
    // to the right of the badges).  The badge span is never cleared while the
    // player is running — only BIT-PERFECT, with no stage, says a quiet line
    // in its place while it plays (bitPerfectLine; a warning says more).
    // Error and busy messages appear in the message span, not in place of badges.

    const line = $('plStatus');
    const badgesEl = $('plStatusBadges');
    const msgEl = $('plStatusMsg');
    line.className = 'pl-status';

    // Message span: error or busy text goes here, to the right of the badges.
    // A stream's state and failures, in the page's words (radio.js); the
    // input's (input.js).
    const rs = s?.input?.listening ? inputStatus(s) : radioStateText(s);
    if (s?.error && s.error.includes('0x80070490')) forgetGoneDevice(s);
    // The chosen device is not there: its name and the way to the list,
    // never the system's id (device-missing.js).
    const gone = missingVerdict(s?.error, $('plDevice')?.value, listedDevices, missingSaid);
    if (gone === 'missing') missingSaid = s.error;
    const devErr = gone === 'missing' ? missingText() : gone === 'settled' ? '' : s?.error;
    const toList = gone === 'missing' && rs?.kind !== 'error';
    const err = [rs?.kind === 'error' ? rs.text : devErr, uiError].filter(Boolean).join(' · ');
    if (msgEl) {
        if (toList) { msgEl.setAttribute('role', 'button'); msgEl.tabIndex = 0; }
        else { msgEl.removeAttribute('role'); msgEl.removeAttribute('tabindex'); }
    }
    if (err) {
        if (msgEl) { msgEl.className = 'pl-status-msg is-error' + (toList ? ' is-pick' : ''); msgEl.textContent = '⚠ ' + err; msgEl.title = err; }
    } else if (rs?.kind === 'busy') {
        if (msgEl) { msgEl.className = 'pl-status-msg is-busy'; msgEl.textContent = '⟳ ' + rs.text; msgEl.title = rs.text; }
    } else if (rs?.kind === 'note') {
        if (msgEl) { msgEl.className = 'pl-status-msg'; msgEl.textContent = rs.text; msgEl.title = rs.text; }
    } else if (s?.pending && st !== 'stopped') {
        if (msgEl) { msgEl.className = 'pl-status-msg is-busy'; msgEl.textContent = '⟳ ' + s.pending.what; msgEl.title = s.pending.what; }
    } else if (s?.renderNote && !bitPerfect && st !== 'stopped') {
        // Already one of our renders: a quiet word, nothing changes for it.
        if (msgEl) { msgEl.className = 'pl-status-msg'; msgEl.textContent = s.renderNote; msgEl.title = s.renderNote; }
    } else {
        if (msgEl) { msgEl.className = 'pl-status-msg'; msgEl.textContent = ''; msgEl.title = ''; }
    }

    // A converted file plays (the track's own, or one played as it is): the
    // seek line and the volume wear the converted colour.
    const fromFile = !!s && st !== 'stopped' && playsConverted(s);
    $('plBar')?.classList.toggle('pl-from-file', fromFile);
    syncAirLive();

    if (st === 'stopped' || !s) {
        // Stopped: show a dimmed preview of what WILL play so the strip height
        // never changes, plus the approx chip when relevant.
        const preview = buildStoppedPreviewBadges();
        const chip = approxChipHtml();
        if (chip) line.classList.add('is-approx');
        if (badgesEl) setBadges(badgesEl, preview + chip);
        renderArmBar(s);
        return;
    }

    // Playing or paused — build badges + metrics. Made ready before its first
    // sound, the track shows the rack's badges switching in (airNow).
    let html = '';
    const aud = airNow(s);

    if (badgeSource(s, aud, bitPerfect) === 'preview') {
        // Made ready off the rack (its converted file), nothing heard yet:
        // the badges stay, off, as while stopped — the "Preparing …" message
        // stands beside them, never in their place (Anton 19.10).
        html += buildStoppedPreviewBadges();
    } else if (aud) {
        if (aud.source === 'direct') {
            // BIT-PERFECT: no stage plays — the quiet line below says so.
        } else if (aud.source === 'file') {
            // Playing a converted file from disk: aud.file is the file the
            // chain on the air plays (the page's rendered map moves with the
            // rack at once, the chain a moment later — the map is only the
            // fallback).
            const resolvedPath = aud.file
                ?? (listHooks.rendered?.() ?? []).find(r => r.id === s.trackId)?.path ?? null;
            for (const [tok, stBadge, why] of diskChain(s.trackId, resolvedPath, aud.stages)) {
                const feat = Object.values(FEAT_BY_ID).find(f => normTok(f.tok) === normTok(tok));
                if (feat) {
                    const cls = stBadge === 1 ? 'fired' : stBadge === 3 ? 'failed' : 'skipped';
                    html += cbHtml(cls, feat.tok, feat.name, feat.hue, why || '');
                }
            }
            const fileName = resolvedPath ? resolvedPath.split(/[/\\]/).pop() : '';
            // The filter size the file was made with, as the live chain's
            // taps chip shows it (Anton 14.12).
            const fileTaps = fileTapsLabel(fileName);
            if (fileTaps) {
                html += `<span class="pl-tok pl-tap" title="${esc(tr('taps.size', { taps: fileTaps.replace(SHIFT_MARK, '') }))}">${markShiftHtml(esc(fileTaps))}</span>`;
            }
            // Neutral DISK chip: no DSP-stage hue, just a label.
            const diskTip = tr('player.diskTip')
                + (fileName ? ' ' + tr('player.diskFile', { name: fileName }) : '');
            html += `<span class="pl-tok pl-disk" data-lab-why="${esc(diskTip)}"` +
                ` data-lab-tok="DISK" data-lab-name="${esc(tr('player.diskName'))}">DISK</span>`;
        } else if (rl) {
            // A stream's chain: what it runs, and what it cannot.
            html += buildRadioBadges(aud, s);
            html += buildGpuChipHtml(aud);
        } else {
            // Live: badges from audible.stages with pending/leaving transitions.
            html += buildLiveBadges(aud);
            // GPU chip: between taps and metrics (absent when aud.gpu is null).
            html += buildGpuChipHtml(aud);
        }
    }

    // M chip: shown when an M track is playing live (not BIT-PERFECT, not DISK).
    // Suppressed when source === 'direct' (handled by the BIT-PERFECT branch above).
    const mTrackNow = isNowMTrack();
    if (mTrackNow && aud && aud.source !== 'direct' && aud.source !== 'file') {
        html = `<span class="pl-tok pl-mem-chip" data-lab-why="${esc(tr('player.memWhy'))}" data-lab-tok="M" data-lab-name="${esc(tr('player.memName'))}">M</span>` + html;
    }

    const metrics = buildMetrics(s);
    const bpLine = bitPerfectLine(s, aud, !!err || metrics.includes('pl-metric-warn'));
    if (bpLine) html += `<span class="pl-bp-line" title="${esc(bpLine)}">${esc(bpLine)}</span>`;
    html += metrics;
    html += approxChipHtml();
    if (badgesEl) setBadges(badgesEl, html);
    else line.innerHTML = html;
    renderArmBar(s);

    // Rack tint: warm border on labField while an M track plays live.
    $('labField')?.classList.toggle('lab-m-live', mTrackNow && aud?.source !== 'direct');
}

// ── spectrum ──────────────────────────────────────────────────────────
// A canvas laid behind the .pl-top area (title, time, transport buttons)
// draws smooth spectrum bars in real time. The bars are deliberately low-
// contrast so they never compete with the text sitting above them.

const SPEC_BANDS = 48;
const SPEC_FRAME_MS = 1000 / 60;   // 60 Hz fetch cadence — halves gate jitter

let specBands = new Float32Array(SPEC_BANDS);
const SPEC_PEAK_DECAY = 0.955;   // half-life ≈ 15 frames = 0.5 s at 30 Hz
let specPeak = new Float32Array(SPEC_BANDS);
let specLoop = null;       // restingLoop: rests once the bars are down and nothing moves
let specDirty = false;     // the bands changed since they were last drawn
let specBlank = true;      // the canvas is already clear
let specFetchPending = false;
let specLastFrameMs = 0;
let oceanT0 = null;        // when the idle swell began (listening mode, nothing playing)

/// The bars' levels as drawn (0…1 per band; the idle sea while nothing
/// plays in listening mode): the big player's waves ride on them.
export const spectrumLevels = () => specBands;
export const playerPlaying = () => status?.state === 'playing';
export const playerState = () => status?.state ?? 'stopped';
export const playerStatus = () => status;
export const playerRepeat = () => repeatMode;   // 'off' | 'all' | 'one'
/// The listener's own delay for this device (the bars' delay setting), ms.
export const spectrumDelay = () => specDelayMs();

function initSpectrum() {
    const canvas = $('plSpectrum');
    const top = $('plTop');
    if (!canvas || !top) return;

    // Size the canvas once the layout has settled, then track resizes.
    const sizeCanvas = () => {
        canvas.width = top.clientWidth || 420;
        canvas.height = top.clientHeight || 40;
    };
    requestAnimationFrame(sizeCanvas);
    try { new ResizeObserver(sizeCanvas).observe(top); } catch (_) { /* older engine */ }

    // The rack's HP/αHP lamp says what is heard, not a motion: it stays.
    lampLoop = restingLoop(lampStep);

    // prefers-reduced-motion: leave the canvas blank, do not animate.
    if (window.matchMedia('(prefers-reduced-motion: reduce)').matches) return;

    specLoop = restingLoop(specStep);
}

/// The status says it plays: a resting spectrum loop starts at once.
const wakeSpectrum = () => { specLoop?.wake(); lampLoop?.wake(); };

/// The rack's lamps on HP and αHP, every screen frame while HP is on and
/// something plays: the peak over the time since the last look, at the
/// frame the bars show, so a flash shorter than a frame still lights one.
/// One request at a time; dark when nothing plays or HP is off. A converted
/// file lights from the timeline worked out from its source (the route's
/// third byte says whether it is there); BIT-PERFECT blends nothing: dark,
/// and the lamp says why.
let lampLoop = null;
let lampPending = false;
let lampLastMs = 0;
let lampLit = false;
let lampIdle = null;
/// HP as Sound shows it: a version on the air's own (it was made with HP or
/// not, whatever the rack says now), the rack's otherwise.
const hpShown = () => { const v = versionViewNow(); return v ? v.on.has('convHybridPhase') : !!$('convHybridPhase')?.checked; };
onVersionView(() => lampLoop?.wake());
function lampStep(ts) {
    const playing = status?.state === 'playing' && !document.hidden && hpShown();
    const on = playing && protoDue(proto.spectrum);
    const src = on ? status.audible?.source : null;
    const idle = src === 'direct' ? src : null;
    if (!on || idle) {
        if (lampLit || idle !== lampIdle) { setPhaseLamps(0, 0, idle); lampLit = false; lampIdle = idle; }
        lampLastMs = 0;
        // The protocol pausing after a failed fetch while it plays: the
        // background goes on on its own clock, asking nothing (held, it
        // stood up to half a second and then jumped on).
        if (playing && status.audible?.source !== 'direct') { hpViewStep(ts, null); return true; }
        // The unit's background stays as it was on a pause, its clock
        // stopped; it goes with HP.
        if (idle || !hpShown()) hpViewClear();
        else hpViewHold();
        return false;
    }
    // BIT-PERFECT's word goes once something blends again; a converted
    // file's comes and goes with the route's answer.
    if (lampIdle === 'direct') { setPhaseLamps(0, 0); lampIdle = null; }
    // The background under HP's unit: the last two seconds around the frame heard.
    hpViewStep(ts, q => fetch(auraUrl(`/player/phase_view?ahead_ms=${20 - specDelayMs()}`
        + `&from_ms=${q.fromMs.toFixed(1)}&to_ms=${q.toMs.toFixed(1)}&n=${q.n}`))
        .then(r => { if (!r.ok) throw new Error('HTTP ' + r.status); return r.arrayBuffer(); }));
    if (lampPending) return true;
    const backMs = lampLastMs ? Math.min(50, Math.max(8, ts - lampLastMs)) : 16;
    lampLastMs = ts;
    lampPending = true;
    fetch(auraUrl(`/player/phase_lamp?ahead_ms=${20 - specDelayMs()}&back_ms=${backMs.toFixed(1)}`))
        .then(r => { if (!r.ok) throw new Error('HTTP ' + r.status); return r.arrayBuffer(); })
        .then(buf => {
            lampPending = false;
            const b = new Uint8Array(buf);
            const why = lampIdleOf(b[2] || 0, status?.audible?.source === 'file');
            const hp = why ? 0 : (b[0] || 0) / 255, alpha = why ? 0 : (b[1] || 0) / 255;
            setPhaseLamps(hp, alpha, why);
            lampLit = hp > 0 || alpha > 0;
            lampIdle = why;
        })
        .catch(() => { lampPending = false; });
    return true;
}

/// The big player's bars switched off (listening.js): nothing to ask for or draw.
const barsOff = () => document.body.classList.contains('mode-listening') && !!$('plBar')?.classList.contains('lm-bars-off');

/// One frame of the bars. False: nothing moves and the canvas is clear, so
/// the loop may rest (frame-loop.js).
function specStep(ts) {
    if (barsOff()) {
        setSea(false);
        oceanT0 = null;
        seaRise = 0;
        if (specBands.some(v => v > 0) || specPeak.some(v => v > 0)) { specBands.fill(0); specPeak.fill(0); clearSpectrum(); }
        return false;
    }

    const playing = status?.state === 'playing';
    const sea = !playing && !document.hidden && document.body.classList.contains('mode-listening');
    setSea(sea);

    // Nothing plays in listening mode: the bars breathe like a sea (Anton
    // 26.09) — they settle first, then the swell rises slowly over ~4 s and
    // rolls on in three waves of their own length and speed, its height
    // itself drifting; crests rounded over the neighbouring bands. The peak
    // caps fall away and are not raised again. The studio's small player
    // does not breathe (Anton 26.09); a hidden window draws nothing.
    if (sea) {
        if (ts - specLastFrameMs < 33) return true;   // 30 frames a second is plenty for a swell
        specLastFrameMs = ts;
        if (oceanT0 == null) oceanT0 = ts;
        const t = ts / 1000;
        const u = Math.max(0, Math.min(1, ((ts - oceanT0) / 1000 - 0.8) / 4));
        const rise = u * u * (3 - 2 * u);                       // smoothstep
        const drift = 0.82 + 0.18 * Math.sin(2 * Math.PI * t / 17);
        const n = specBands.length;
        const wave = new Float32Array(n);
        for (let i = 0; i < n; i++) {
            const x = i / Math.max(1, n - 1);
            const w1 = Math.sin(2 * Math.PI * (x * 0.9 - t / 9));      // the long swell
            const w2 = Math.sin(2 * Math.PI * (x * 1.7 + t / 13));     // a slower counter-swell
            const w3 = Math.sin(2 * Math.PI * (x * 3.3 - t / 5.5));    // a little chop
            wave[i] = 0.5 + 0.5 * (0.55 * w1 + 0.3 * w2 + 0.15 * w3);
        }
        for (let i = 0; i < n; i++) {
            const a = wave[Math.max(0, i - 1)], b = wave[i], c = wave[Math.min(n - 1, i + 1)];
            const h = (a + 2 * b + c) / 4;                          // rounded crests
            const target = 0.06 + rise * drift * (0.06 + 0.34 * h);
            specBands[i] = specBands[i] * 0.93 + target * 0.07;
            specPeak[i] *= SPEC_PEAK_DECAY;
        }
        seaRise = rise;
        drawSpectrum();
        return true;
    }
    oceanT0 = null;
    seaRise = 0;
    // Hidden while not playing: decay toward silence and stop drawing once quiet.
    if (!playing || document.hidden) {
        let any = false;
        for (let i = 0; i < specBands.length; i++) {
            specBands[i] *= 0.87;
            specPeak[i] *= SPEC_PEAK_DECAY;
            if (specBands[i] > 0.003) any = true;
        }
        if (any) { drawSpectrum(); return true; }
        if (!specBlank) clearSpectrum();
        return false;
    }

    // The protocol is down and its pause is not over: the bars fall, and
    // nothing is asked until the pause ends (see proto above).
    if (!protoDue(proto.spectrum)) {
        for (let i = 0; i < specBands.length; i++) {
            specBands[i] *= 0.87;
            specPeak[i] *= SPEC_PEAK_DECAY;
        }
        specDirty = true;
    }

    // Fetch new band data at ≤30 Hz without stacking up pending requests.
    if (ts - specLastFrameMs >= SPEC_FRAME_MS && !specFetchPending && protoDue(proto.spectrum)) {
        specLastFrameMs = ts;
        specFetchPending = true;
        // ahead_ms: JS pipeline lead (rAF + IPC round-trip, ~20 ms), less
        // the listener's delay for this device. The backend spectrum()
        // already subtracts the measured device latency from the read
        // position; adding latencyMs here would double-count it.
        const aheadMs = 20 - specDelayMs();
        fetch(auraUrl(`/player/spectrum?bands=${SPEC_BANDS}&ahead_ms=${aheadMs}`))
            .then(r => {
                if (!r.ok) throw new Error('HTTP ' + r.status);
                protoOk(proto.spectrum);
                return r.arrayBuffer();
            })
            .then(buf => {
                specFetchPending = false;
                specDirty = true;
                const raw = buf && buf.byteLength > 0 ? new Uint8Array(buf) : null;
                if (!raw) {
                    // Empty body means nothing is sounding right now: decay.
                    for (let i = 0; i < specBands.length; i++) {
                        specBands[i] *= 0.87;
                        specPeak[i] *= SPEC_PEAK_DECAY;
                    }
                    return;
                }
                // Fast attack (~3 frames), faster release (~2 frames) so transients
                // read clearly without bars smearing across beats.
                for (let i = 0; i < Math.min(raw.length, specBands.length); i++) {
                    const v = raw[i] / 255;
                    // Instant attack (bars snap to peaks on the first frame after
                    // the transient arrives), slow release only.
                    specBands[i] = v > specBands[i]
                        ? v
                        : specBands[i] * 0.72 + v * 0.28;
                    if (specBands[i] > specPeak[i]) specPeak[i] = specBands[i];
                    else specPeak[i] *= SPEC_PEAK_DECAY;
                }
                // the bass shakes the holiday head's snow (head-snow.js)
                headSnowSound(raw);
            })
            .catch(() => { specFetchPending = false; protoFailed(proto.spectrum); });
    }

    // The bands move only when an answer comes (or while the protocol is
    // down): between answers the same picture would be drawn again.
    if (specDirty) { specDirty = false; drawSpectrum(); }
    return true;
}

/// The sea is drawn as faintly as the music's bars, but the band under it
/// is at full strength while it rolls (listening mode, nothing playing):
/// under the controls' 0.35 it was a few per cent of a colour on the dark
/// ground, and Anton saw no sea at all (26.09).
let seaOn = false;
let seaRise = 0;            // how far the swell has come up (0…1): its colour floor
function setSea(on) {
    if (on === seaOn) return;
    seaOn = on;
    $('plTop')?.classList.toggle('pl-sea', on);
}

function clearSpectrum() {
    const canvas = $('plSpectrum');
    if (!canvas) return;
    canvas.getContext('2d').clearRect(0, 0, canvas.width, canvas.height);
    specBlank = true;
}

function drawSpectrum() {
    const canvas = $('plSpectrum');
    if (!canvas || !canvas.width || !canvas.height) return;
    const ctx = canvas.getContext('2d');
    const W = canvas.width, H = canvas.height;
    ctx.clearRect(0, 0, W, H);
    specBlank = false;

    const n = specBands.length;
    const barW = W / n;

    for (let i = 0; i < n; i++) {
        const v = specBands[i];
        if (v < 0.003) continue;
        // Colour ramp: violet (left) → cyan (right).
        const t = i / (n - 1);
        const r = Math.round(124 + t * (56 - 124));
        const g = Math.round(58 + t * (189 - 58));
        const b = Math.round(237 + t * (248 - 237));
        // Vertical gradient: fade to 35% of base opacity at the top so the
        // title text above stays readable even on loud passages.
        // Base alpha is 0.85 so CSS wrapper opacity (0.35 control / 1.0 showcase)
        // yields effective alpha ≈ v*0.30 in control mode and v*0.85 in showcase.
        // The sea gains a floor of colour as it rises, so a low swell still
        // reads on the dark ground (the music's bars are not touched).
        const alpha = Math.min(0.8, v * 0.85 + seaRise * (0.22 + 0.1 * v));
        const barTop = H - v * H;
        const grad = ctx.createLinearGradient(0, barTop, 0, H);
        grad.addColorStop(0, `rgba(${r},${g},${b},${(alpha * 0.35).toFixed(3)})`);
        grad.addColorStop(1, `rgba(${r},${g},${b},${alpha.toFixed(3)})`);
        ctx.fillStyle = grad;
        ctx.fillRect(i * barW, barTop, Math.max(1, barW - 1), v * H);

        // Peak cap: 2 px bright line that holds for ~0.5 s then falls.
        if (specPeak[i] > 0.04) {
            ctx.fillStyle = `rgba(${r},${g},${b},0.88)`;
            const py = Math.round(H - specPeak[i] * H);
            ctx.fillRect(i * barW, py, Math.max(1, barW - 1), 2);
        }
    }
}

// ── polling ───────────────────────────────────────────────────────────

/// The status, one request at a time, never an older answer over a newer
/// one (status-poll.js).
const poll = latestOnly(readStatus, takeStatus, { now: () => performance.now() });

async function readStatus() {
    let next = null;
    if (protoDue(proto.status)) {
        try {
            const r = await fetch(auraUrl('/player/status'));
            if (!r.ok) throw new Error('HTTP ' + r.status);
            next = await r.json();
            protoOk(proto.status);
        } catch (_) {
            protoFailed(proto.status);
        }
    }
    if (!next) {
        // The protocol is down: the status through invoke, once a second at
        // most, until the protocol answers again.
        const t = performance.now();
        if (t - lastStatusInvoke < INVOKE_STATUS_MS) return null;
        lastStatusInvoke = t;
        try { next = await invoke('player_status'); } catch (_) { return null; }
    }
    return next;
}

// Where the listening stopped, for the next start (resume-point.js).
const resumeStore = { get: k => load(k, ''), set: (k, v) => store(k, v) };
const keepPoint = createKeeper(resumeStore);
function keepResume(s) {
    try {
        const id = s?.trackId ?? null;
        if (id == null) return;
        keepPoint(pointOf(s, entryOfTrack(id), playlistOfTrack(id)?.id ?? null), s.state);
    } catch (_) {}
}

/// The last session's track: its row in view and, whole on disk, ready on
/// pause where it stopped. Once, at the start.
function resumeLastSession() {
    resumeAtStart({
        point: readPoint(resumeStore),
        clock: () => Date.now(),
        wait: ms => new Promise(r => setTimeout(r, ms)),
        ready: () => getPlaylists().length > 0 && getActiveId() !== 0,
        activeId: getActiveId,
        hasList: id => getPlaylists().some(p => p.id === id),
        switchTo: id => switchPlaylist(id),
        list: () => state.list,
        status: () => status,
        exists: path => invoke('player_paths_exist', { paths: [path] }).then(r => r?.[0] === true),
        cue: (id, at) => invoke('player_cue_at', { id, seconds: at }),
        // In sight later (another tab open): the row of what plays by then.
        show: id => requestAnimationFrame(() => showRowInSight(() => entryOfTrack(status?.trackId)?.id ?? id)),
    }).then(r => { if (r !== 'none') invoke('player_ui_log', { level: 'info', message: `resume last session: ${r}` }).catch(() => {}); })
      .catch(() => {});
}

let hpTraceOn = false, hpFramesOff = null;
function takeStatus(next) {
    status = next;
    keepResume(next);
    // What plays changed: every list moves its green row now, all at once.
    airStatus(next);
    followRow(next.trackId != null && next.state !== 'stopped' ? entryOfTrack(next.trackId)?.id ?? null : null);
    // AURA_HP_TRACE=1: HP's background says what could jerk it, in the session's log,
    // and the page's long frames say whose work held them.
    if (!!next.hpTrace !== hpTraceOn) {
        hpTraceOn = !!next.hpTrace;
        const log = (m) => invoke('player_ui_log', { level: 'hptrace', message: m }).catch(() => {});
        hpViewTrace(hpTraceOn ? makeTrace(log) : null);
        hpFramesOff?.();
        hpFramesOff = hpTraceOn ? watchFrames(log) : null;
    }
    hpPrepStatus(status);
    hpSwitchStatus(status);
    stageFollow(status);
    hpViewOnItsWay(!!status.arming?.busy && !!status.arming?.hpAhead);
    hpViewWarm();
    if (status.state === 'playing') wakeSpectrum();
    // The input listened to (its Listen, or its player starting): ▶ after
    // its ■ listens again.
    if (status.input?.listening) lastSource = 'input';
    // A stream: ▶ and ■ only, here, in the big player and on the full
    // screen (player.css body.pl-stream); a file: all five; stopped, as
    // what ▶ would start.
    document.body.classList.toggle('pl-stream', !fileTransport(status, transportContext()));
    checkSwitch(status);
    // A stream has no cover (and no trackId): the track's before it goes.
    // A Discovery track playing as it downloads has its album's (radio.js growingMeta).
    const streamCover = status.radio ? (growingMeta(status)?.cover || null) : null;
    if (status.radio && (!radioArtGone || streamCover !== radioArtUrl)) {
        if (streamCover) updateArt(null, streamCover); else updateArt(null);
        radioArtUrl = streamCover;
    }
    radioArtGone = !!status.radio;
    if (!status.radio) radioArtUrl = null;
    // Reset the intent once the backend confirms it, or after it expires.
    // If we intended to pause but the backend is still playing (it ignored the
    // pause because the track was preparing), resend while the intent is fresh.
    // Confirmed means the same track too: the old one plays on while the new
    // one is prepared.
    if (intent) {
        const elsewhere = status.state !== intent.from && status.state !== 'preparing' && status.state !== intent.state;
        const confirmed = status.state === intent.state && (intent.id == null || status.trackId === intent.id);
        if (confirmed || performance.now() - intent.at >= INTENT_MS || elsewhere) {
            const lapsed = intent;
            intent = null;
            refreshNowRows(lapsed.id, now.id, status.trackId ?? null);
        } else if (intent.state === 'paused' && status.state === 'playing') {
            invoke('player_pause').catch(showUiError);
        }
    }
    syncDeviceSelect(status);
    // The source heard changed under the same track (the device refused the
    // render's rate, a conversion finished mid-track): its row's colour
    // follows (rowFromFile).
    const airKey = `${status.trackId ?? ''}|${status.audible?.source ?? ''}`;
    if (airKey !== lastAirKey) { lastAirKey = airKey; refreshNowRows(status.trackId ?? null); }
    const cur = { id: status.trackId ?? null, state: status.state || 'stopped' };
    // A press that held the controls and started nothing lets them go.
    if (held && cur.state === 'stopped' && now.state === 'stopped'
        && performance.now() - heldAt > HOLD_GRACE_MS) setHeld(false);
    if (cur.id !== now.id || cur.state !== now.state) {
        // A file of another playlist on: the one held while it was shown
        // and played (library.js) is let go.
        playerMoved(cur);
        const ids = new Set();
        const was = now.id != null ? entryOfTrack(now.id) : null;
        const is = cur.id != null ? entryOfTrack(cur.id) : null;
        // The held controls follow the state, including after a page reload
        // where the backend is already playing (nothing is held at first,
        // so the first poll that sees a track on must hold them).
        if (cur.state === 'stopped') {
            setHeld(false);
            // Track stopped: restore base rack if one is held.
            if (getBaseRack()) {
                restoreAndClearBaseRack();
                sendNow();
            }
            mLiveId = null;
            leaveShowcase();
        } else if (cur.state === 'paused') {
            setHeld(true);
            leaveShowcase();
        } else if (cur.state === 'playing' || cur.state === 'preparing') {
            setHeld(true);
            // A new 'playing' state or a new track: (re-)schedule showcase.
            if (now.state !== 'playing' || cur.id !== now.id) maybeScheduleShowcase();
        }
        // Track changed (gapless advance or manual switch to another track).
        if (cur.id !== now.id && cur.id != null) {
            updateArt(cur.id);
            const newEntry = entryOfTrack(cur.id);
            if (newEntry && !bitPerfect && isMActive(newEntry)) {
                // Gapless advance to an M track: apply its settings to DOM.
                const snap = getMSettings(newEntry);
                if (snap) {
                    saveBaseRackIfAbsent();
                    applyMSnapshot(snap);
                    // At the junction the player made its own copy of this
                    // memory its rack: the copy goes again, and the rack
                    // goes even when the page sent the same before — else an
                    // older copy could play on under the rack shown, its
                    // taps chip switching for good (review n6).
                    pushTrackSettings(mKey(newEntry.name));
                    lastSent = '';
                    lastRackKey = '';
                    sendNow();
                    mLiveId = cur.id;
                }
            } else if (cur.id !== mLiveId) {
                // Gapless advance to a non-M track: restore base rack.
                if (getBaseRack()) {
                    restoreAndClearBaseRack();
                    sendNow();
                }
                mLiveId = null;
            }
        }
        now = cur;
        if (was) ids.add(was.id);
        if (is) ids.add(is.id);
        refreshRows(ids);
    }
    // Playing and the controls up with no countdown: look again, every poll
    // — whatever held them (a tooltip, a stale "over") may be gone now.
    if (status.state === 'playing' && !showcaseMode && !showcaseTimer && !scPressed) {
        refreshShowcaseInputs();
        maybeScheduleShowcase();
    }
    render();
}

// ── device ────────────────────────────────────────────────────────────
// Chosen here and remembered by id. "System default" is an entry of its own
// that names the device it stands for right now: Windows moves the default on
// its own (a monitor waking up takes it over), and a list that only
// pre-selected the default showed one device while the player opened another.

let deviceWired = false;
/// The first listing of the devices, for the first start's pick.
let devicesReady = Promise.resolve();

/// The first start's output (first-output.js): what it ranks the outputs by,
/// and the pick made as the listener would make it in the list. Nothing is
/// picked over a device somebody chose in the meantime.
export const outputChosen = () => !!load(KEY_DEVICE, '');
export async function firstOutputInfo() {
    await devicesReady;
    const outs = await invoke('player_scan_outputs');
    return outs.map(o => ({ ...o, label: deviceDac(o.id, o.name, [], usbAudio)?.name || '', maker: dacMakerOf('asio:' + o.name) || '' }));
}
export function pickOutput(id) {
    const sel = $('plDevice');
    if (!sel || outputChosen() || ![...sel.options].some(o => o.value === id)) return false;
    sel.value = id;
    sel.dispatchEvent(new Event('change'));
    return true;
}
let devicesLogged = '';
// Rebuild the device option list.  On startup (initial=true) the stored
// preference is also applied to the backend; on focus re-entry it is not:
// the backend's device is already set (by the user's last explicit choice or
// by a prior startup), and re-sending the select value would overwrite a
// device the backend is using that the select has not yet reflected.
/// [{ usb: 'vvvv:pppp', product }]: the USB audio devices, read with the devices.
let usbAudio = [];
/// The device list as the page draws it, and that list (made once).
let deviceItems = [];
let deviceList = null;
/// The devices as last listed ({ id, name, isDefault }).
let listedDevices = [];
/// The error last told as "<device> is not connected" (device-missing.js).
let missingSaid = null;
/// The name the chosen device had when it was last seen, as its row says it;
/// '' when it never was seen with one.
const chosenDeviceName = () => tidyDeviceName(load(KEY_DEVICE_NAME, ''));
/// What the status line says while the chosen device is not there.
function missingText() {
    const name = chosenDeviceName();
    return name ? tr('player.deviceMissing', { name }) : tr('player.deviceMissingNoName');
}
/// The remembered devices Windows said it does not know (one turn each).
const goneDevices = new Set();
/// Play failed with "Element not found" (0x80070490) on a device that is not
/// listed: Windows no longer knows its id at all (its driver was put in
/// again, or it was removed) — it will not come back by being plugged in, and
/// nothing plays until another is chosen (Stefano 10.12: silence on every
/// Play, the list still ticking "Not connected"). The choice goes to the
/// system default, the page says so, and the track is played again there.
async function forgetGoneDevice(s) {
    const sel = $('plDevice');
    const id = sel?.value;
    if (!id || isAsioDevice(id) || goneDevices.has(id) || !listedDevices.length) return;
    if (listedDevices.some(d => d.id === id)) return;
    goneDevices.add(id);
    invoke('player_ui_log', { level: 'warn', message: `device: ${id} is not known to Windows any more; the system default plays` }).catch(() => {});
    store(KEY_DEVICE, '');
    store(KEY_DEVICE_NAME, '');
    sel.value = '';
    await invoke('player_set_device', { id: null }).catch(() => {});
    await loadDevices(false);
    showUiError(tr('player.deviceGone'));
    if (s?.trackId != null) invoke('player_play', { id: s.trackId }).catch(showUiError);
}
async function loadDevices(initial = false) {
    const sel = $('plDevice');
    let devs;
    try {
        devs = await invoke('player_devices');
    } catch (e) {
        showUiError('Output devices could not be listed: ' + e);
        return;
    }
    devicesSeen = deviceKey(devs);
    listedDevices = devs;
    let want = sel.options.length ? sel.value : load(KEY_DEVICE, '');
    // The remembered device under a new id (its driver put in again): the
    // one device of the remembered name is the same DAC. Its name is kept
    // whenever it is seen, so a choice made before names were kept gets it.
    let moved = false;
    if (want && !isAsioDevice(want)) {
        const seen = devs.find(d => d.id === want);
        if (seen) store(KEY_DEVICE_NAME, seen.name);
        else {
            const same = devs.filter(d => d.name === load(KEY_DEVICE_NAME, ''));
            if (same.length === 1) {
                invoke('player_ui_log', { level: 'info', message: `device: "${same[0].name}" is back under a new id` }).catch(() => {});
                want = same[0].id;
                store(KEY_DEVICE, want);
                moved = true;
            }
        }
    }
    const def = devs.find(d => d.isDefault);
    defaultDeviceId = def?.id || '';
    // The USB audio devices plugged in, as they name themselves: a DAC whose
    // driver names no model is told by them (dac-db.js). An older backend
    // has no such command: none.
    usbAudio = await invoke('player_usb_audio').catch(() => []) || [];
    sel.innerHTML = '';
    const sys = document.createElement('option');
    sys.value = '';
    sys.textContent = tr('player.systemDefault') + (def ? ` — ${def.name}` : '');
    sel.appendChild(sys);
    // The list as drawn (pick-list.js): the system's devices, then the ASIO
    // drivers under a heading of their own, so no row says "ASIO:"; a row
    // whose DAC is known starts with its model, lit (Anton 20.11).
    const items = [{ value: '', text: sys.textContent }];
    const names = devs.map(d => d.name);
    const row = (d) => {
        const dac = deviceDac(d.id, d.name, names, usbAudio);
        return { value: d.id, head: dac?.name || '', text: tidyDeviceName(d.name), tip: d.name };
    };
    const asioDevs = devs.filter(d => isAsioDevice(d.id));
    for (const d of devs.filter(d => !isAsioDevice(d.id))) {
        const o = document.createElement('option');
        o.value = d.id;
        o.textContent = d.name;
        sel.appendChild(o);
        items.push(row(d));
    }
    if (asioDevs.length) {
        const g = document.createElement('optgroup');
        g.label = 'ASIO';
        for (const d of asioDevs) {
            const o = document.createElement('option');
            o.value = d.id;
            o.textContent = d.name;
            g.appendChild(o);
        }
        sel.appendChild(g);
        items.push({ group: 'ASIO' }, ...asioDevs.map(row));
    }
    // A remembered device that is not plugged in stays listed, marked, so the
    // choice is not silently swapped for another device.
    if (want && !devs.some(d => d.id === want)) {
        const o = document.createElement('option');
        o.value = want;
        const name = chosenDeviceName();
        o.textContent = name ? tr('player.notConnectedName', { name }) : tr('player.notConnected');
        sel.appendChild(o);
        items.push({ sep: true }, { value: want, text: o.textContent });
    }
    sel.value = want;
    setDeviceTip(sel);
    deviceItems = items;
    deviceList?.setItems(items, sel.value);
    // The names as listed, once per change, for the log: a DAC is told by
    // them (dac-db.js).
    const listed = devs.map(d => d.name).join(' | ');
    if (listed !== devicesLogged) {
        devicesLogged = listed;
        invoke('player_ui_log', { level: 'info', message: 'devices: ' + listed }).catch(() => {});
    }
    // Apply the stored preference to the backend only on startup.  Focus
    // re-entries must not resend it: the select may lag behind the backend
    // (status polling catches up shortly), so resending would overwrite the
    // device the backend is actually using.
    if (initial || moved) {
        await invoke('player_set_device', { id: want || null }).catch(e => showUiError(tr('player.deviceTip', { name: e })));
    }

    if (deviceWired) return;
    deviceWired = true;
    // The page draws the list (pick-list.js), not the system: a system list
    // can light no part of a row. The <select> stays, unseen over the icon,
    // the one place the choice is kept; its own list is never opened.
    deviceList = createPickList(sel, {
        className: 'pl-dev-list',
        // The status poll moves the select to the device in use with no
        // "change": the tick follows it on every opening.
        canOpen: () => { deviceList.setItems(deviceItems, sel.value); return true; },
        onPick: (v) => {
            if (v === sel.value) return;
            sel.value = v;
            sel.dispatchEvent(new Event('change'));
        },
    });
    deviceList.setItems(deviceItems, sel.value);
    sel.addEventListener('mousedown', (e) => { e.preventDefault(); sel.focus(); });
    sel.addEventListener('change', () => {
        deviceList.setItems(deviceItems, sel.value);
        store(KEY_DEVICE, sel.value);
        store(KEY_DEVICE_NAME, listedDevices.find(d => d.id === sel.value)?.name || '');
        setDeviceTip(sel);
        invoke('player_set_device', { id: sel.value || null }).catch(e => showUiError(tr('player.deviceTip', { name: e })));
    });
    // Devices come and go while the window is open; re-read on return.
    window.addEventListener('focus', () => { if (document.activeElement !== sel) loadDevices(false); });
    watchDevices();
}

/// The devices as listed, for telling a change: ids, names and the default.
const deviceKey = (devs) => JSON.stringify(devs.map(d => [d.id, d.name, !!d.isDefault]));
let devicesSeen = '';
/// A DAC plugged in or pulled out, a device switched on or off, the system
/// default moved: the list follows within a moment, open or not (Anton 6.12).
/// The system's list is read every few seconds (every second while the list
/// is open) and the rows are drawn again only when it changed.
function watchDevices() {
    let busy = false;
    const tick = async () => {
        if (!busy && !document.hidden) {
            busy = true;
            try {
                const devs = await invoke('player_devices');
                if (deviceKey(devs) !== devicesSeen) await loadDevices(false);
            } catch (_) { /* the next tick tries again */ } finally { busy = false; }
        }
        setTimeout(tick, deviceList?.isOpen() ? 1000 : 2500);
    };
    setTimeout(tick, 2500);
}

/// What plays of the chosen output format on this PC: the choice, or the
/// best modulator this PC can run at its rate (`resolveOutFmt`), for the
/// family of the loaded track (44.1 kHz before one).
function outFmtResolved() {
    return resolveOutFmt(outFmt, dsdCaps, dsdBase(status?.srcRate, dsd48k), outFmtTry);
}
function outFmtPlays() { return outFmtResolved().value; }

/// The output put on a version's own kind, for the Conversions page's Play:
/// PCM (`dsd` 0), or the DSD rate `dsd` — the modulator kept where that rate
/// has it (the file goes out as it is, the modulator is for the tracks
/// after it). BIT-PERFECT, which plays originals only, goes off. True when
/// the output now plays that kind; false when this PC or device has no such
/// rate (nothing is changed then).
export function outputForVersion(dsd) {
    const want = dsd ? panelValueAtRate(outFmtItems, outFmt, dsd) : 'pcm';
    if (!want) return false;
    if (dsd) {
        const got = parseOutFmt(resolveOutFmt(want, dsdCaps, dsdBase(status?.srcRate, dsd48k), '').value);
        if (got?.multiple !== dsd) return false;
    }
    // The listener's own output, kept for when the versions are done.
    if (!outBeforeVersion) outBeforeVersion = { fmt: outFmt, bitPerfect };
    versionPicking = true;
    try {
        if (bitPerfect) $('plBitPerfect')?.click();
        const now = parseOutFmt(outFmtPlays());
        if ((now?.multiple || 0) !== dsd) pickOutFmt(want);
    } finally { versionPicking = false; }
    renderOutFmt(status);
    return (parseOutFmt(outFmtPlays())?.multiple || 0) === dsd;
}

// The output before the Conversions page's first Play put it on a
// version's kind, and whether that page is changing it now (a change by
// the listener in the meantime is theirs: it stays).
let outBeforeVersion = null;
let versionPicking = false;

/// The listener's own output again once the versions are done (Anton 22.11:
/// the original after the A/B played on the DSD output a version had set):
/// a row played anywhere but the Conversions page, another track on the
/// air. Nothing when no version changed it.
export function outputAfterVersions() {
    const was = outBeforeVersion;
    if (!was) return;
    outBeforeVersion = null;
    versionPicking = true;
    try {
        if (outFmt !== was.fmt) pickOutFmt(was.fmt);
        if (was.bitPerfect && !bitPerfect) $('plBitPerfect')?.click();
    } finally { versionPicking = false; }
}

/// The transport's ▶/⏸ (a library row's Play on the track that plays:
/// pause, or go on).
export function togglePlayback() {
    noteTransport();
    return onPlay(null);
}

/// A downloaded file played from `at` s (a seek in its stream once it was
/// whole). Another Play or seek asked for meanwhile: that one's alone is
/// made (two of them jumped one after the other, Anton 21.12).
export async function playFileAt(path, at) {
    const { playPaths, playingPath } = await import('./medialib/play.js');
    const ready = playPaths([path]).catch(() => false);
    const t = turnNow();
    if (!(await ready)) return;
    const same = p => String(p || '').toLowerCase() === String(path).toLowerCase();
    for (const end = Date.now() + 60000; Date.now() < end;) {
        const s = await invoke('player_status').catch(() => null);
        if (!isTurn(t)) return;
        if (s?.state === 'playing' && same(playingPath(s))) { if (at >= 1) seekPlayer(at).catch(() => {}); return; }
        await new Promise(r => setTimeout(r, 200));
    }
}

/// A jump to `seconds` of what plays (the Conversions page's A/B of two
/// versions: the other file goes on from the same second). A rack change
/// still settling goes out first, as for the seek bar.
export function seekPlayer(seconds) {
    const at = Math.max(0, Number(seconds) || 0);
    return flushRack().then(() => invoke('player_seek', { seconds: at }));
}

/// The file the chain on the air plays from disk (the status's own word),
/// or null: a live chain, or nothing.
export function fileOnAir() {
    const aud = status?.audible;
    return aud?.source === 'file' ? (aud.file ?? null) : null;
}

// The list's items as last written into the selector, and its key.
let outFmtItems = [];
let outFmtKey = '';
let outFmtSent = null;
// The selector's panel (outfmt-panel.js), made in init.
let outFmtList = null;
// A re-check of this PC is under way: its item says so.
let dsdChecking = false;
/// The system default device's id ("System default" in the list is '').
let defaultDeviceId = '';
// How long after the start this PC's check of the modulators runs, when a
// list kept from the last start is shown meanwhile.
const DSD_CHECK_DELAY_MS = 10000;

/// Gives the selector's panel its list (`buildOutFmtList`) when it changed,
/// or what plays did, or the device's kind, the track's family or the DSD
/// choice kept from before PCM. The panel redraws in place while open.
function fillOutFmt(value) {
    const dev = $('plDevice');
    const asio = isAsioDevice(dev?.value);
    // ASIO, or a Linux device that may take DSD in its own format: the
    // native rates (DSD512, DSD1024) are listed too.
    const nativeDev = takesNativeDsd($('plDevice')?.value, defaultDeviceId);
    // The DSD rate's family: 44.1 kHz unless the 48 kHz DSD switch is on.
    const base = dsdBase(status?.srcRate, dsd48k);
    const items = buildOutFmtList(dsdCaps, base, outFmt, dsdChecking ? 'checking' : true, nativeDev, dsd48k);
    // The highest rate this device's DAC plays: the listener's word, else
    // what is known of the DAC by its name (0: neither).
    const said = dacMaxOf(load(KEY_OUTFMT_DACMAX, ''), dev?.value);
    const found = knownDac(dev?.value, [...(dev?.options || [])].map((o) => o.textContent), undefined, usbAudio);
    const picked = dacByName(dacModelOf(load(KEY_OUTFMT_DACMODEL, ''), dev?.value));
    const known = picked || found;
    const maker = dacMakerOf(dev?.value);
    // `dacSaid` and `dacKnown` apart for the panel's "Your DAC" (its
    // Auto names the known DAC); `dacMax` is the limit in force. `way`: how
    // DSD goes out (ASIO, native on Linux, DoP).
    const ctx = {
        asio: nativeDev, way: dsdWayTag(dev?.value, status?.format), base, lastDsd: outFmtLastDsd,
        dacMax: said || known?.max || 0, dacName: said ? '' : known?.name || '',
        dacSaid: said, dacKnown: known, dacAuto: found, dacPicked: picked, dacMaker: maker,
        dacChoices: asio ? dacChoices(maker) : [], dsd48k,
    };
    const key = JSON.stringify([items, value, ctx]);
    if (!outFmtList || key === outFmtKey) return;
    outFmtKey = key;
    outFmtItems = items;
    outFmtList.setItems(items, value, ctx);
}

/// A row chosen: the re-check measures again (what plays stays), anything
/// else is stored and sent.
function pickOutFmt(v) {
    if (!versionPicking && v !== OUTFMT_RECHECK) outBeforeVersion = null;
    if (v === OUTFMT_RECHECK) {
        loadDsdCaps(true);
        return;
    }
    // The 48 kHz DSD switch: ticked or not, what is chosen stays.
    if (v === OUTFMT_DSD48K) {
        dsd48k = !dsd48k;
        store(KEY_DSD48K, dsd48k ? '1' : '0');
        sendNow();
        renderOutFmt(status);
        return;
    }
    outFmtTry = outFmtItems.find((i) => i.value === v)?.state === 'tooHeavy' ? v : '';
    store(KEY_OUTFMT_TRY, outFmtTry);
    outFmt = v;
    // A version's kind is for its listening: what is kept for the next
    // start is the listener's own choice.
    if (!versionPicking) store(KEY_OUTFMT, outFmt);
    if (v !== 'pcm') {
        outFmtLastDsd = v;
        store(KEY_OUTFMT_DSD, v);
    }
    outFmtSent = outFmtPlays();
    // The rows' versions ask what plays now (library.js pinHolds): a pin
    // to the new kind must hold in the very send that changes the output.
    publishOutFmt(outFmtSent);
    sendNow();
    render();
}

/// Asks which modulators this PC can run (measured on the first ask, off
/// the UI thread; `remeasure` measures again, its item saying so meanwhile),
/// then rewrites the list in place and sends what plays if that changed. The
/// answer is kept for the next start, under the app's version.
function loadDsdCaps(remeasure) {
    if (remeasure) {
        if (dsdChecking) return;
        dsdChecking = true;
        renderOutFmt(status);
    }
    invoke('player_dsd_capabilities', { remeasure }).then((caps) => {
        if (!caps || !Array.isArray(caps.kinds)) return;
        dsdCaps = caps;
        rememberKindNames(caps);
        appVersion.then(v => { if (v) store(KEY_DSDCAPS, capsCacheEntry(caps, v)); });
    }).catch(e => { if (remeasure) showUiError(tr('player.recheck', { e })); })
        .finally(() => {
            if (remeasure) dsdChecking = false;
            renderOutFmt(status);
        });
}

/// The output format's selector: disabled under BIT-PERFECT (it plays PCM),
/// lit while DSD is chosen; its tip says what it does, and while DSD plays
/// the modulator's overloads, or why PCM (or a lighter modulator) plays
/// instead (`dsdNote`), what this PC cannot run of the choice, the chosen
/// modulator's load when heavy and what is too heavy. A change of what
/// plays (the track's family, a new measurement) is sent.
function renderOutFmt(s) {
    const sel = $('plOutFmt');
    if (!sel) return;
    // DSD this device cannot take: the output goes back to PCM, and says
    // why (Anton 12.12: DSD stayed lit on an AirPulse A100 while PCM played).
    if (s?.dsdRefused && outFmt !== 'pcm' && !bitPerfect) {
        outFmtNote(String(s.dsdRefused));
        queueMicrotask(() => pickOutFmt('pcm'));
    }
    const { value, note } = outFmtResolved();
    fillOutFmt(value);
    // Closed, the rate alone ("DSD256"); the modulator is in the list.
    const text = $('plOutFmtText');
    const label = outFmtClosedLabel(value);
    if (text && text.textContent !== label) text.textContent = label;
    // No ASIO / DoP tag on the closed button (Anton 20.11): the panel's DSD tab says it.
    // Not `disabled`: a disabled control gets no hover, and its tip says
    // why it is off. Opening it is refused instead (the list's canOpen).
    sel.classList.toggle('off', bitPerfect);
    sel.setAttribute('aria-disabled', bitPerfect ? 'true' : 'false');
    sel.classList.toggle('on', outFmt !== 'pcm' && !bitPerfect);
    const lines = outFmtListLines(outFmtItems, value);
    const { tip, note: marked } = outFmtTip(s, bitPerfect, { note: bitPerfect ? '' : note, lines });
    sel.classList.toggle('note', marked);
    sel.dataset.tip = tip;
    if (outFmtSent !== null && outFmtSent !== value) sendNow();
    outFmtSent = value;
    publishOutFmt(value);
}

/// A short note over the player (the output put back on PCM), gone by itself.
let outNoteTimer = 0;
function outFmtNote(text) {
    let box = document.getElementById('plOutNote');
    if (!box) {
        box = document.createElement('div');
        box.id = 'plOutNote';
        box.className = 'pl-out-note';
        box.setAttribute('role', 'status');
        document.body.append(box);
    }
    box.textContent = text;
    box.hidden = false;
    clearTimeout(outNoteTimer);
    outNoteTimer = setTimeout(() => { box.hidden = true; }, 6000);
}

let volWasFull = true;

/// Convert writes the format the player plays (converter.js follows the
/// event): FLAC for PCM, a DSF of the DSD rate and modulator on the air —
/// the file that then plays as it is.
function publishOutFmt(value) {
    const v = value === 'pcm' ? 'flac' : value;
    if (state.playerOutFmt === v) return;
    state.playerOutFmt = v;
    window.dispatchEvent(new CustomEvent('aura-player-outfmt', { detail: v }));
}

/// In listening mode the strip's FS and Output cells and the heading say
/// what plays (rackstrip.js stripPlaying): the chain's FS — a DSD output's
/// own — and the output, DSD natively or as DoP, or PCM; the rack again
/// otherwise. From each status, and on a change of mode (listening.js).
export function refreshStripPlaying(s = status) {
    const rackFs = FS_PRESETS[Math.min(Math.max(0, parseInt($('convFsSlider')?.value || '0')), FS_PRESETS.length - 1)];
    // The device's ceiling, from a stream held below the rack's FS
    // (devceiling.js): the FS marks and the strip say it.
    ceilings.learn(s, { rackFs, deviceId: $('plDevice')?.value, bitPerfect });
    setStripPlaying(stripPlaying(s, {
        listening: document.body.classList.contains('mode-listening'),
        bitPerfect, rackFs, deviceId: $('plDevice')?.value,
    }));
}

/// The device button shows no text (Anton 26.09): what it plays on is in
/// its tooltip. (tooltip.js turns titles into data-tip; written directly.)
function setDeviceTip(sel) {
    const name = sel.selectedOptions[0]?.textContent || tr('player.systemDefault');
    sel.dataset.tip = tr('player.deviceTip', { name });
    // Amber while the chosen device is not there.
    $('plDevPick')?.classList.toggle('is-missing', isMissing(sel.value, listedDevices));
}

/// A Windows endpoint is named "<endpoint> (<adapter>)" — "Наушники
/// (Realtek USB2.0 Audio)", "Динамики (Mojo 2)": the adapter tells the
/// devices apart, the endpoint word rarely does. Anything else as it is.
export function deviceShort(name) {
    const m = /^.*?\((.+)\)\s*$/.exec(name || '');
    return m ? m[1] : (name || '');
}

// Keep the device select in sync with the device the backend is actually
// using (from the status poll).  Only updates the DOM — never calls
// player_set_device.  Skipped while the user has the select open.
function syncDeviceSelect(st) {
    if (!st || !st.device) return;
    const sel = $('plDevice');
    if (!sel || !sel.options.length) return;
    if (document.activeElement === sel) return;
    // If the currently selected option already names this device, leave it.
    const cur = sel.selectedOptions[0];
    if (cur && cur.textContent.includes(st.device)) return;
    // Otherwise find the explicit option whose text matches the backend device.
    for (const opt of sel.options) {
        if (opt.value && opt.textContent === st.device) {
            sel.value = opt.value;
            setDeviceTip(sel);
            return;
        }
    }
}

// ── wiring ────────────────────────────────────────────────────────────

function wire() {
    // ── showcase: pointer + focus tracking on the whole strip ─────────
    const plBar = $('plBar');
    // The showcase only fades the controls; they keep taking the pointer. A
    // press anywhere on the player ends the showcase at once and goes through
    // to what it landed on. Coming back to the window with the pointer
    // already over the player sends no mouseenter until it moves: without
    // this the first press there (Play, after Alt+Tab) was lost.
    plBar.addEventListener('pointerdown', () => {
        scPointerOver = true;
        leaveShowcase();
    }, true);
    window.addEventListener('pointerdown', () => { scPressed = true; }, true);
    for (const t of ['pointerup', 'pointercancel', 'blur']) window.addEventListener(t, () => { scPressed = false; }, true);
    window.addEventListener('focus', () => {
        if (!plBar.matches(':hover')) return;
        scPointerOver = true;
        leaveShowcase();
    });
    plBar.addEventListener('mouseenter', () => {
        scPointerOver = true;
        leaveShowcase();
    });
    plBar.addEventListener('mouseleave', () => {
        scPointerOver = false;
        // Pointer leaving is sufficient to start the showcase countdown.
        // Resetting scFocusInside here means a button that was clicked (and
        // gained focus) no longer blocks the timer after the mouse has left —
        // the showcase trigger is pointer-based, not focus-based.
        scFocusInside = false;
        // Also blur the focused element to remove its visual focus indicator
        // and prevent it from keeping scFocusInside true on a future focusin.
        // Exemptions: the device select (may have an open dropdown) and an
        // active seek drag (pointer capture still in progress).
        const ae = document.activeElement;
        if (ae && plBar.contains(ae) && ae !== $('plDevice') && !seeking) {
            ae.blur();
        }
        maybeScheduleShowcase();
    });
    plBar.addEventListener('focusin', () => {
        scFocusInside = true;
        leaveShowcase();
    });
    plBar.addEventListener('focusout', ev => {
        if (!plBar.contains(ev.relatedTarget)) {
            scFocusInside = false;
            maybeScheduleShowcase();
        }
    });
    // Rack: pointer over or focus inside blocks showcase (user is mid-interaction).
    const labField = $('labField');
    if (labField) {
        labField.addEventListener('mouseenter', () => {
            scRackActive = true;
            leaveShowcase();
        });
        labField.addEventListener('mouseleave', () => {
            scRackActive = false;
            maybeScheduleShowcase();
        });
        labField.addEventListener('focusin', () => {
            scRackActive = true;
            leaveShowcase();
        });
        labField.addEventListener('focusout', ev => {
            if (!labField.contains(ev.relatedTarget)) {
                scRackActive = false;
                maybeScheduleShowcase();
            }
        });
    }
    // Device select: open = block showcase; close = re-check.
    $('plDevice').addEventListener('focus', () => leaveShowcase());
    // "<device> is not connected": a press opens the device list.
    const toDevices = (e) => {
        if (!$('plStatusMsg').classList.contains('is-pick')) return;
        if (e.type === 'keydown' && e.key !== 'Enter' && e.key !== ' ') return;
        e.preventDefault();
        e.stopPropagation();
        $('plDevice').focus();
        deviceList?.open();
    };
    $('plStatusMsg').addEventListener('click', toDevices);
    $('plStatusMsg').addEventListener('keydown', toDevices);
    $('plDevice').addEventListener('blur',  () => maybeScheduleShowcase());

    // Taps-warn click: acknowledge the blinking taps chip after a GPU→CPU downgrade.
    // The handler is on plStatusBadges (display:contents) — delegation reaches the chip.
    // stopPropagation is NOT used; the tooltip's global click→hide handler fires normally.
    // On pointerdown, not click: the chip sits in a line the poll may rebuild
    // between press and release.
    $('plStatusBadges').addEventListener('pointerdown', ev => {
        if (ev.button !== 0) return;
        const chip = ev.target.closest('.pl-tap.pl-tap-warn');
        if (!chip || !status?.trackId) return;
        const aud = status?.audible;
        if (aud?.downgrade?.gen != null) {
            tapWarnAckKey = tapWarnKey(aud.downgrade);
            // Visual feedback before the next poll redraws the badge.
            chip.classList.remove('pl-tap-warn');
            chip.classList.add('pl-tap-low');
        }
    });

    initHpPrep(auraUrl('/player/hp_prepare'), { hidden: hpViewClear });
    $('plPlay').addEventListener('click', () => { noteTransport(); leaveShowcase(); onPlay(null); });
    // ■ ends a version's listening too: ▶ after it plays the original
    // with the listener's rack and output (Anton 22.11).
    $('plStop').addEventListener('click', () => { noteTransport(); stopPressed(); unpinAll(); outputAfterVersions(); });
    $('plPrev').addEventListener('click', () => {
        // A stream has no list to step through (the button is not shown;
        // the full screen's ⏮ presses it all the same).
        noteTransport();
        if (!fileTransport(status, transportContext())) return;
        noteSkip();
        endSwitch();
        leaveShowcase();
        setHeld(true);
        flushRack().then(() => invoke('player_prev')).catch(showUiError);
    });
    $('plNext').addEventListener('click', () => {
        noteTransport();
        if (!fileTransport(status, transportContext())) return;
        noteSkip();
        endSwitch();
        leaveShowcase();
        setHeld(true);
        flushRack().then(() => invoke('player_next')).catch(showUiError);
    });

    // Repeat button: cycles off → all → one → off and persists the choice.
    $('plRepeat').addEventListener('click', (e) => {
        // The files' repeat: a stream leaves it as it was.
        if (!fileTransport(status, transportContext())) return;
        repeatMode = repeatMode === 'off' ? 'all' : repeatMode === 'all' ? 'one' : 'off';
        store(KEY_REPEAT, repeatMode);
        updateRepeatBtn();
        // The pointer is still on the button: redraw the tooltip for the new
        // mode through the same handler that drew it.
        if (e.currentTarget.matches(':hover')) {
            e.currentTarget.dispatchEvent(new MouseEvent('mouseover',
                { bubbles: true, clientX: e.clientX, clientY: e.clientY }));
        }
        invoke('player_set_repeat', { mode: repeatMode }).catch(e => showUiError('Repeat: ' + e));
    });

    // Seeking: pointer events with capture so the drag works even when the
    // pointer leaves the bar. While dragging the fill and thumb follow the
    // pointer; on release a shimmer at the target position stays until the
    // backend confirms the jump is audible (item 9 / J2).
    const bar = $('plSeek');
    wave = seekWave(bar, invoke, fmtTime);
    const pctAt = ev => {
        const r = bar.getBoundingClientRect();
        return Math.max(0, Math.min(1, (ev.clientX - r.left) / r.width));
    };
    // Hover: the time a click would go to, over the pointer (the same pctAt
    // as the click). Only a transform moves, once a frame.
    const hover = $('plSeekHover'), hoverT = $('plSeekHoverT');
    // hoverPct: the pointer's share of the bar as pctAt measures it (on the
    // screen: listening mode scales the bar); the offsets below are in the
    // bar's own pixels.
    let hoverPct = null, hoverRaf = 0, hoverText = '', hoverHalf = 0;
    const drawHover = () => {
        hoverRaf = 0;
        if (hoverPct == null || seeking || lastDurS <= 0) { hover.style.display = 'none'; return; }
        const w = bar.clientWidth;
        const pct = hoverPct;
        const t = fmtTime(pct * lastDurS);
        hover.style.display = 'block';
        if (t !== hoverText) { hoverT.textContent = t; hoverText = t; hoverHalf = hoverT.offsetWidth / 2; }
        const x = pct * w;
        // The label stays over the bar at its ends; the hairline stays at the pointer.
        const dx = Math.max(hoverHalf, Math.min(w - hoverHalf, x)) - x;
        hover.style.transform = `translateX(${x}px)`;
        hoverT.style.transform = `translateX(calc(-50% + ${dx}px))`;
    };
    const moveHover = ev => {
        hoverPct = pctAt(ev);
        if (!hoverRaf) hoverRaf = requestAnimationFrame(drawHover);
    };
    bar.addEventListener('pointerenter', moveHover);
    bar.addEventListener('pointerleave', () => { hoverPct = null; if (!hoverRaf) hoverRaf = requestAnimationFrame(drawHover); });
    bar.addEventListener('pointerdown', ev => {
        if (lastDurS <= 0 || ev.button !== 0) return;
        leaveShowcase();
        bar.setPointerCapture(ev.pointerId);
        seeking = true;
        seekPct = pctAt(ev);
        updateSeekDrag(seekPct);
        hover.style.display = 'none';
    });
    bar.addEventListener('pointermove', ev => {
        if (!seeking) { moveHover(ev); return; }
        seekPct = pctAt(ev);
        updateSeekDrag(seekPct);
    });
    const finishSeek = () => {
        if (!seeking) return;
        seeking = false;
        hideSeekDragExtras();
        maybeScheduleShowcase();
        if (seekPct != null && lastDurS > 0 && growNow) {
            // A track playing as it downloads (Anton 12.12): played on from
            // there, within what is in; the stream starts again from that point.
            // Whole by now: the file, from that point, as soon as the library
            // has it; the band breathes at the target till then.
            const room = growNow.share >= 1 ? growNow.durS : Math.max(0, growNow.share * growNow.durS - 3);
            const to = Math.max(0, seekPct * growNow.durS);
            placeSeekBand(growNow.posS / growNow.durS, seekPct);
            seekPct = null;
            const mine = seekSending = { at: to, until: performance.now() + 60000 };
            playGrowingFrom(growNow.url, to, { invoke, playFile: playFileAt, room })
                .catch(showUiError)
                .finally(() => { if (seekSending === mine) seekSending = null; });
            return;
        }
        if (seekPct != null && lastDurS > 0) {
            seekTargetS = seekPct * lastDurS;
            seekingPending = true;
            // The fill stays at positionS (still audible from old place) — do not
            // snap it to the target. render() advances positionS each poll.
            // Show the target marker at the clicked position; render() will track
            // status.jump.targetS while pending (newer clicks move the marker).
            placeSeekBand(lastPosS / lastDurS, seekPct);
            // Safety timeout: clear the marker after 5 s if the backend never
            // confirms the jump.
            if (seekShimmerTimer) clearTimeout(seekShimmerTimer);
            seekShimmerTimer = setTimeout(() => {
                seekingPending = false;
                seekTargetS = null;
                seekShimmerTimer = null;
                $('plSeekShimmer')?.classList.remove('active');
            }, 5000);
            // A rack change still settling goes out first, as for Play and
            // ⏭: the seek is made with the rack the page shows, and the new
            // chain is heard from the seek's point. Sent after the seek, it
            // went on from where the track had been (Anton 1.10: new taps and
            // a quick seek back — the old taps played on).
            // Its band holds until the player shows the seek (render()).
            const at = seekTargetS;
            seekSending = { at, until: performance.now() + 5000 };
            flushRack()
                .then(() => invoke('player_seek', { seconds: at }))
                .catch(e => { seekSending = null; showUiError(e); });
        }
        seekPct = null;
    };
    bar.addEventListener('pointerup', finishSeek);
    bar.addEventListener('pointercancel', finishSeek);

    const vol = $('plVol');
    vol.value = String(volPos(parseFloat(load(KEY_VOLUME, '0')) || 0));
    volWasFull = volumeFull();
    vol.addEventListener('input', () => {
        const db = volDb();
        $('plVolText').textContent = fmtVolText(db);
        store(KEY_VOLUME, db);
        showVolTip(true);
        invoke('player_set_volume', { db }).catch(() => {});
        // A converted DSF plays as it is at full volume only (library.js
        // playedFile): crossing the top changes what the rows play.
        const full = volumeFull();
        if (full !== volWasFull) {
            volWasFull = full;
            listHooks.renderedChanged?.();
        }
    });
    // The level shows over the thumb while it is held or moved (the big
    // player has no dB text beside the slider).
    vol.addEventListener('pointerdown', () => { volHeld = true; showVolTip(true); });
    const letGo = () => { volHeld = false; showVolTip(false); };
    vol.addEventListener('pointerup', letGo);
    vol.addEventListener('pointercancel', letGo);
    vol.addEventListener('blur', letGo);

    outFmtList = createOutFmtPanel($('plOutFmt'), {
        tipOf: outFmtItemTip,
        onDacMax: (multiple) => store(KEY_OUTFMT_DACMAX, dacMaxSet(load(KEY_OUTFMT_DACMAX, ''), $('plDevice')?.value, multiple)),
        onDacModel: (name) => store(KEY_OUTFMT_DACMODEL, dacModelSet(load(KEY_OUTFMT_DACMODEL, ''), $('plDevice')?.value, name)),
        // Under BIT-PERFECT it plays PCM: it stays shut, its tip says why.
        canOpen: () => !bitPerfect,
        onPick: pickOutFmt,
        onToggle: (open) => { if (!open) renderOutFmt(status); },
    });
    renderOutFmt(status);
    // The list this version kept at its last start, at once; then this PC's
    // answer (the first ask measures). The measurement waits until the start
    // is over (DSD_CHECK_DELAY_MS): the app's own start-up work would make
    // every modulator read heavier than it is. Without a kept list it is
    // asked at once.
    appVersion.then(v => {
        if (dsdCaps) return;
        dsdCaps = capsFromCache(load(KEY_DSDCAPS, ''), v);
        rememberKindNames(dsdCaps);
        renderOutFmt(status);
    }).finally(() => setTimeout(() => loadDsdCaps(false), dsdCaps ? DSD_CHECK_DELAY_MS : 0));

    $('plBitPerfect').addEventListener('click', () => {
        if (!versionPicking) outBeforeVersion = null;
        bitPerfect = !bitPerfect;
        if (!versionPicking) store(KEY_BITPERFECT, bitPerfect ? '1' : '0');
        if (!bitPerfect) takeMemoryOfPlaying();
        notifyEqBitPerfect(bitPerfect);
        sendNow();
        render();
    });

    // Every control of the rack and the sliders above it reaches the player.
    const panel = $('converterPanel');
    const fromRack = ev => !ev.target.closest('#plBar, #plListHead, #fileQueue');
    const CONV_OUTPUT_IDS = new Set(['convOutFormat', 'convDsdRate', 'convDsdModulator']);
    panel.addEventListener('change', ev => {
        if (!fromRack(ev)) return;
        // EQ changes are live only (player_set_eq via eq-bridge.js) and must
        // not trigger a set_settings rebuild or alter per-track M memory.
        if (ev.target.id === 'convEq') return;
        // The converter's Output format is the converter's (a Convert as
        // holds it on its format for a batch): the player plays its own.
        if (CONV_OUTPUT_IDS.has(ev.target.id)) return;
        // While an M track plays, intercept rack changes: save the new state
        // into that track's M snapshot rather than the base rack.
        if (mLiveId != null) {
            const e = entryOfTrack(mLiveId);
            if (e && isMActive(e)) {
                const k = mKey(e.name);
                const rec = getM(k) || { on: true, settings: null };
                rec.settings = readMSnapshot();
                setM(k, rec);
                pushTrackSettings(k);
            }
        }
        scheduleSend();
    }, true);
    panel.addEventListener('input', ev => { if (fromRack(ev)) scheduleSend(); }, true);
    // The XTC triangle comes back from its own window as an event; xtc.js
    // stores it first (its listener was registered earlier), then this sends.
    window.__TAURI__.event?.listen('xtc:geometry', () => {
        if (mLiveId != null) {
            const e = entryOfTrack(mLiveId);
            if (e && isMActive(e)) {
                const k = mKey(e.name);
                const rec = getM(k) || { on: true, settings: null };
                rec.settings = readMSnapshot();
                setM(k, rec);
                pushTrackSettings(k);
            }
        }
        setTimeout(scheduleSend, 0);
    }).catch(() => {});

    // The held controls take no click and open no menu: caught on the way
    // down, before their own handlers. A key that presses a button arrives
    // as a click too. The press is answered at once with the tooltip that
    // says why. A held checkbox that changes another way — "Only this one"
    // on another stage of the rack — is put back.
    for (const type of ['click', 'dblclick', 'contextmenu']) {
        document.addEventListener(type, ev => {
            const el = held && ev.target.closest?.('.pl-held');
            if (!el) return;
            ev.preventDefault();
            ev.stopPropagation();
            // A key's click has no pointer: the tooltip goes under the control.
            if (ev.detail > 0 || type === 'contextmenu') showNow(el, ev.clientX, ev.clientY);
            else showNow(el);
        }, true);
    }
    document.addEventListener('change', ev => {
        if (!held || !Object.hasOwn(held, ev.target.id) || ev.target.checked === held[ev.target.id]) return;
        ev.target.checked = held[ev.target.id];
        ev.stopImmediatePropagation();
    }, true);

    document.addEventListener('keydown', ev => {
        // An open list's row is in its select (select.css: the list is the page's).
        if (ev.key !== ' ' || ev.target.closest('input, select, textarea, button')) return;
        ev.preventDefault();
        leaveShowcase();
        onPlay(null);
    });
    // The analyser's ▶/⏸ and its Space (analytics/window.js): the live
    // window's is this transport's; a track window's is that row's ▶.
    window.__TAURI__.event?.listen('player-transport', ev => {
        // The analyser's seek: a rack change still settling goes out first,
        // as for this window's own seek bar.
        if (ev.payload?.action === 'seek') {
            const at = Number(ev.payload.seconds);
            if (Number.isFinite(at)) flushRack().then(() => invoke('player_seek', { seconds: at })).catch(showUiError);
            return;
        }
        if (ev.payload?.action !== 'toggle') return;
        const id = ev.payload.trackId;
        const entry = id != null ? entryOfTrack(id) : null;
        if (id != null && !entry) return;   // the row is gone from the list
        onPlay(entry);
    }).catch(() => {});
}

/// The heading names the whole app now. Only its text changes: the markup
/// keeps `<h2>Aura Converter</h2>` (other builds patch against that string),
/// and anything else inside the heading is left where it is.
function renameHeading() {
    const h2 = document.querySelector('#converterPanel h2');
    const text = h2 && [...h2.childNodes].find(n => n.nodeType === Node.TEXT_NODE && n.textContent.trim());
    if (text) text.textContent = text.textContent.replace('Aura Converter', 'Aura Engine');
    // The name's lens intro and its echo (head-title.js).
    mountHeadTitle(h2);
    // The holiday head, 21 Dec - 1 Jan: garland and snow (head-snow.js).
    startHeadSnow();
}

/// Handle the M button toggle on a list entry.
function onMemoryToggle(entry) {
    if (!entry) return;
    const wasOn = isMActive(entry);
    const k = mKey(entry.name);

    if (!wasOn) {
        // Turning on: capture the current rack as the initial M snapshot.
        const snap = readMSnapshot();
        setM(k, { on: true, settings: snap });
        // If this track is currently playing, switch to M mode live.
        if (now.id === entry.trackId && !bitPerfect) {
            saveBaseRackIfAbsent();
            mLiveId = entry.trackId;
        }
    } else {
        // Turning off.
        const rec = getM(k);
        if (rec) { rec.on = false; setM(k, rec); }
        // The rack shows this memory when the M-live track is one of its
        // rows - not "now.id is this row": now lags the poll, so during a
        // switch to this track (▶ already applied its memory, the status
        // still names the old track) the base was never restored, and the
        // poll, seeing mLiveId already on the track, skipped it too.
        const live = mLiveId != null ? entryOfTrack(mLiveId) : null;
        if (live && mKey(live.name) === k) {
            // The rack shows this memory — restore base rack immediately.
            mLiveId = null;
            if (getBaseRack()) {
                restoreAndClearBaseRack();
                sendNow();
            }
        }
    }
    // The backend's copy for every row of this memory: set when on, cleared
    // when off (the prefetch and the hand-over read it).
    pushTrackSettings(k);

    // Redraw the row to show the new M button state.
    const ids = new Set([entry.id]);
    // Also redraw any other rows sharing the same mKey (M1: name-only key).
    for (const e of state.list) {
        if (e !== entry && mKey(e.name) === k) ids.add(e.id);
    }
    refreshRows(ids);
    // Which converted file is this track's sound depends on M now (entrySig
    // in library.js): the player needs the new rendered map.
    sendNow();
}

/// The seek band: from where the sound is now (`from`) to the target
/// (`to`), both shares of the track, breathing until the jump is heard.
function placeSeekBand(from, to) {
    const band = $('plSeekShimmer');
    if (!band) return;
    const clamp = v => Math.max(0, Math.min(1, v || 0));
    const a = clamp(from), b = clamp(to);
    band.style.left = Math.min(a, b) * 100 + '%';
    band.style.width = Math.max(0.4, Math.abs(b - a) * 100) + '%';
    band.classList.toggle('pl-seek-shimmer--back', b < a);
    band.classList.add('active');
}

// ── the player's right-click menu ─────────────────────────────────────
// A menu, not a panel (Anton 29.09): a row for each thing. A row with more
// to it (›) opens its page in the same box — the window is narrow, so the
// page takes the menu's place instead of standing beside it — with a back
// row on top; Esc goes back a page, then closes. The big player: Visualization
// › (the scenes, Off, the studio), Spectrum bars (ticked while they show;
// off, the picture fills the whole player), Full screen; then Picture delay ›.
// The studio's small player: Listening mode, then Picture delay ›. Both end
// with Instant start (ticked: sound at once; not: the whole chain first).
//
// The picture delay is set per device. The backend measures the delay
// Windows knows of (up to the driver); a DAC's own filter or active
// speakers add time nobody reports, and the listener sets that part once
// per device. It holds the bars and the scenes back alike.

const SPEC_DELAY_KEY = 'auraSpecDelay:';
// UI texts.
const DELAY_TEXTS = {
    why: tr('player.delayWhy'),
    measured: ms => tr('player.delayMeasured', { ms }),
    reset: tr('player.reset'),
};
const MENU_TEXTS = {
    vis: tr('menu.vis'),
    bars: tr('menu.bars'),
    barsTip: tr('menu.barsTip'),
    full: tr('menu.full'),
    fullTip: tr('menu.fullTip'),
    delay: tr('menu.delay'),
    delayTip: tr('menu.delayTip'),
    listen: tr('menu.listen'),
    listenTip: tr('menu.listenTip'),
    back: tr('menu.back'),
    off: tr('menu.off'),
    offTip: tr('menu.offTip'),
    studio: tr('menu.studio'),
    studioTip: tr('menu.studioTip'),
    instant: tr('menu.instant'),
    instantTip: tr('menu.instantTip'),
    ahead: tr('menu.ahead'),
    aheadTip: tr('menu.aheadTip'),
    autoUi: tr('menu.autoUi'),
    autoUiTip: tr('menu.autoUiTip'),
};

function specDelayMs() {
    try { return Number(localStorage.getItem(SPEC_DELAY_KEY + (status?.device || ''))) || 0; } catch (_) { return 0; }
}

function setSpecDelayMs(ms) {
    try { localStorage.setItem(SPEC_DELAY_KEY + (status?.device || ''), String(ms)); } catch (_) {}
}

const delayText = v => (v > 0 ? '+' : '') + v + ' ms';

let plMenu = null;
let menuAt = { x: 0, y: 0 };

function closePlayerMenu() {
    if (!plMenu) return;
    plMenu.remove();
    plMenu = null;
}

/// Esc: a page goes back to the first one, the first one puts the menu away.
function menuEscape() {
    if (plMenu?.dataset.page !== 'main') showMenuPage('main');
    else closePlayerMenu();
}

/// A row: a tick column, the name, and at the right a key or a value and,
/// for a page, its ›.
function menuRow(parent, { text, tip, on, right, page, id, act }) {
    const b = document.createElement('button');
    b.type = 'button';
    b.className = 'pl-vis-item' + (on ? ' on' : '') + (page ? ' pl-menu-sub' : '');
    b.setAttribute('role', 'menuitem');
    if (id) b.id = id;
    b.innerHTML = '<span class="pl-vis-tick"></span><span class="pl-vis-nm"></span>';
    b.querySelector('.pl-vis-nm').textContent = text;
    if (right) {
        const r = document.createElement('span');
        r.className = 'pl-menu-right';
        r.textContent = right;
        b.appendChild(r);
    }
    if (page) b.insertAdjacentHTML('beforeend', '<span class="pl-vis-arrow">›</span>');
    if (tip) b.dataset.tip = tip;
    b.addEventListener('click', () => {
        if (page) { showMenuPage(page); return; }
        closePlayerMenu();
        act();
    });
    parent.appendChild(b);
    return b;
}

function menuSep(parent) {
    const d = document.createElement('div');
    d.className = 'pl-vis-sep';
    parent.appendChild(d);
}

/// The top of a page: back to the menu's first page.
function menuBack(parent, title) {
    const b = document.createElement('button');
    b.type = 'button';
    b.className = 'pl-vis-item pl-menu-back';
    b.setAttribute('aria-label', MENU_TEXTS.back);
    b.innerHTML = '<span class="pl-vis-tick">‹</span><span class="pl-vis-nm"></span>';
    b.querySelector('.pl-vis-nm').textContent = title;
    b.addEventListener('click', () => showMenuPage('main'));
    parent.appendChild(b);
    menuSep(parent);
}

/// The name of the look the big player shows, for the Visualization row.
function lookName(api) {
    const cur = api.current();
    if (cur === 'off') return MENU_TEXTS.off;
    return api.looks().find(l => l.id === cur)?.name || '';
}

const MENU_PAGES = {
    main(page) {
        if (document.body.classList.contains('mode-listening')) {
            const api = wavesMenu();
            if (api) menuRow(page, { text: MENU_TEXTS.vis, right: lookName(api), page: 'vis', id: 'plVisMenuBtn' });
            const bars = playerViewHooks.bars;
            if (bars) menuRow(page, { text: MENU_TEXTS.bars, tip: MENU_TEXTS.barsTip, on: bars.shown(), id: 'plMenuBars',
                act: () => bars.set(!bars.shown()) });
            const full = $('plFullBtn');
            if (full) menuRow(page, { text: MENU_TEXTS.full, tip: MENU_TEXTS.fullTip, id: 'plMenuFull', act: () => full.click() });
        } else {
            const strip = $('plModeStrip');
            if (strip) menuRow(page, { text: MENU_TEXTS.listen, tip: MENU_TEXTS.listenTip, right: 'L', id: 'plMenuListen',
                act: () => strip.click() });
        }
        if (page.firstChild) menuSep(page);
        menuRow(page, { text: MENU_TEXTS.delay, tip: MENU_TEXTS.delayTip, right: delayText(specDelayMs()), page: 'delay',
            id: 'plMenuDelay' });
        menuSep(page);
        menuRow(page, { text: MENU_TEXTS.instant, tip: MENU_TEXTS.instantTip, on: instantStart, id: 'plMenuInstant',
            act: () => setInstantStart(!instantStart) });
        menuRow(page, { text: MENU_TEXTS.ahead, tip: MENU_TEXTS.aheadTip, on: prepareAhead, id: 'plMenuAhead',
            act: () => setPrepareAhead(!prepareAhead) });
        // The streamer takes its interface updates by itself, always.
        if (!window.__AURA_REMOTE__) menuRow(page, { text: MENU_TEXTS.autoUi, tip: MENU_TEXTS.autoUiTip, on: autoUi(), id: 'plMenuAutoUi',
            act: () => setAutoUi(!autoUi()) });
    },

    /// Visualization ›: the looks (the one chosen ticked), Off, the studio.
    vis(page) {
        const api = wavesMenu();
        if (!api) return;
        page.id = 'plVisMenu';
        menuBack(page, MENU_TEXTS.vis);
        const cur = api.current();
        const item = (text, tip, on, act, id) => menuRow(page, { text, tip, on, id, act });
        // A live stream's instruments are found on a graphics card: without
        // one (or its memory) the scenes that draw them show the mix, and say so.
        const stream = !!status?.radio && !status.radio.stopped;
        const off = stream ? RADIO_TEXTS.instrumentsOff[status.radio.instruments] : null;
        for (const l of api.looks()) {
            const b = item(l.name, l.spatial && off ? off : l.why, l.id === cur, () => api.set(l.id));
            b.dataset.look = l.id;
            if (api.failed(l.id)) b.classList.add('failed');
        }
        menuSep(page);
        item(MENU_TEXTS.off, MENU_TEXTS.offTip, cur === 'off', () => api.set('off')).dataset.look = 'off';
        menuSep(page);
        item(MENU_TEXTS.studio, MENU_TEXTS.studioTip, false, () => {
            const shown = api.current();
            try { if (/^vis:/.test(shown)) localStorage.setItem('auraVisStudioScene', shown.slice(4)); } catch (_) {}
            invoke('vis_studio_open').catch(showUiError);
            window.__TAURI__?.event.emit('vis:studio-select', { id: /^vis:/.test(shown) ? shown.slice(4) : null }).catch(() => {});
        }, 'plVisStudio');
    },

    /// Picture delay ›: the slider for this device, its reset, what it is for.
    delay(page) {
        page.id = 'plDelayMenu';
        menuBack(page, MENU_TEXTS.delay);
        const box = document.createElement('div');
        box.className = 'pl-delay-box';
        const line = document.createElement('div');
        line.className = 'pl-delay-row';
        const range = document.createElement('input');
        range.type = 'range'; range.min = '-100'; range.max = '400'; range.step = '10';
        range.value = String(specDelayMs());
        const val = document.createElement('span');
        val.className = 'pl-delay-val';
        const reset = document.createElement('button');
        reset.type = 'button';
        reset.className = 'pl-delay-reset';
        reset.textContent = DELAY_TEXTS.reset;
        line.append(range, val, reset);
        const why = document.createElement('div');
        why.className = 'pl-delay-why';
        why.textContent = DELAY_TEXTS.why;
        const meas = document.createElement('div');
        meas.className = 'pl-delay-meas';
        const lat = Math.round(status?.latencyMs || 0);
        meas.textContent = lat > 0 ? DELAY_TEXTS.measured(lat) : '';
        box.append(line, why, meas);
        page.appendChild(box);
        const show = () => { val.textContent = delayText(Number(range.value) || 0); };
        range.addEventListener('input', () => { setSpecDelayMs(Number(range.value) || 0); show(); });
        reset.addEventListener('click', () => { range.value = '0'; setSpecDelayMs(0); show(); });
        show();
    },
};

/// A page of the menu in its box, and the box kept inside the window from
/// where it was opened.
function showMenuPage(name) {
    if (!plMenu) return;
    const page = document.createElement('div');
    page.className = 'pl-menu-page';
    MENU_PAGES[name](page);
    plMenu.dataset.page = name;
    plMenu.replaceChildren(page);
    const r = plMenu.getBoundingClientRect();
    plMenu.style.left = Math.max(8, Math.min(menuAt.x, window.innerWidth - r.width - 8)) + 'px';
    plMenu.style.top = Math.max(8, Math.min(menuAt.y, window.innerHeight - r.height - 8)) + 'px';
}

function openPlayerMenu(x, y) {
    closePlayerMenu();
    const menu = document.createElement('div');
    menu.className = 'pl-menu';
    menu.id = 'plMenu';
    menu.setAttribute('role', 'menu');
    document.body.appendChild(menu);
    plMenu = menu;
    menuAt = { x, y };
    showMenuPage('main');
    // The window losing the focus leaves it open: only a press outside, Esc
    // or its own command puts it away (popups.js, Anton 20.11).
}

/// The menu's first page as a right-click would open it now, for the tour
/// to show in place: not opened, not wired to the pointer or the keys (the
/// tour holds them); the caller places it and takes it away.
export function playerMenuPreview() {
    const menu = document.createElement('div');
    menu.className = 'pl-menu';
    menu.dataset.page = 'main';
    const page = document.createElement('div');
    page.className = 'pl-menu-page';
    MENU_PAGES.main(page);
    menu.appendChild(page);
    return menu;
}

function wirePlayerMenu() {
    $('plBar')?.addEventListener('contextmenu', e => {
        if (e.target.closest('button, select, input, a')) return;
        e.preventDefault();
        openPlayerMenu(e.clientX, e.clientY);
    });
    // A press outside the menu — the right button's too — only puts it
    // away (popups.js).
    addPopup({ isOpen: () => !!plMenu, inside: t => !!plMenu?.contains(t), close: closePlayerMenu, escape: menuEscape });
}

export function initPlayer() {
    buildBar();
    renameHeading();
    listHooks.added = entries => onAdded(entries);
    listHooks.addedTo = onAdded;
    listHooks.removed = onRemoved;
    listHooks.stopIfOn = stopIfOn;
    // A row dragged: the player's queue takes the list's order (next, previous
    // and the gapless next follow it).
    listHooks.moved = (list) => {
        const ids = list.map(e => e.trackId).filter(id => id != null);
        invoke('player_reorder', { ids }).catch(showUiError);
    };
    // A row played anywhere but the Conversions page (its Play passes
    // `version`) plays by its settings: the original, or its own record.
    listHooks.play = (entry, o) => {
        if (entry && !o?.version) { unpinRow(entry); outputAfterVersions(); }
        // The transport's ▶ from a stop starts afresh: no version.
        if (!entry && !['playing', 'paused', 'preparing'].includes(current().state)) { unpinAll(); outputAfterVersions(); }
        return onPlay(entry);
    };
    listHooks.nowPlaying = () => ({ ...shownNow(), fromFile: rowFromFile });
    listHooks.memoryToggle = onMemoryToggle;
    // When a conversion finishes, a playlist switches, or rows are removed,
    // FE-Q calls this to re-send the rendered map immediately rather than
    // waiting for the next rack-change debounce.
    listHooks.renderedChanged = () => sendNow();

    // Load track memory from localStorage before any row renders.
    loadMemory();
    loadBaseRack();

    wire();
    wirePlayerMenu();
    initRadio({
        play: playRadio,
        call: invoke,
        // The rack as it would be sent now, for the stream's filter the view
        // has made ahead (radio_stream_wait).
        settings: collectPlayerSettings,
    });
    // The input's view (I in F / R / I): its card, its commands.
    initInput({ call: invoke });

    // Initialise the repeat button visual from the persisted state and inform
    // the backend of the restored mode.
    updateRepeatBtn();
    invoke('player_set_repeat', { mode: repeatMode }).catch(() => {});

    // What the strip shows is what the backend has, from the first moment:
    // device, volume and the chain are sent now, not on first touch.
    devicesReady = loadDevices(true);
    const db = volDb();
    $('plVolText').textContent = fmtVolText(db);
    invoke('player_set_volume', { db }).catch(() => {});
    render();
    setInterval(poll, 250);
    // The playlist goes on where the last session stopped: ready, not playing.
    resumeLastSession();
}

// ── volume ────────────────────────────────────────────────────────────
// The slider is not in dB (Anton 27.09): its value is a position from −60
// (the bottom) to 0 (the top), and the level falls with its square — the
// first stretch below the top takes off tenths of a dB, the middle −15,
// the bottom −60 — so a little quieter is easy to find. dB = −60·(1 − p)²,
// p = (value + 60) / 60. The ends are the same numbers in both scales, so
// value −60 still means −60 dB (our test tool sets it that way).
const VOL_FLOOR_DB = -60;
function volDb() {
    const v = parseFloat($('plVol')?.value);
    const p = Math.max(0, Math.min(1, ((Number.isFinite(v) ? v : 0) - VOL_FLOOR_DB) / -VOL_FLOOR_DB));
    return Math.round(VOL_FLOOR_DB * (1 - p) * (1 - p) * 10) / 10;
}
function volPos(db) {
    const q = Math.max(0, Math.min(1, db / VOL_FLOOR_DB));
    return Math.round((VOL_FLOOR_DB + -VOL_FLOOR_DB * (1 - Math.sqrt(q))) * 10) / 10;
}
let volHeld = false, volTipTimer = null;
function showVolTip(on) {
    const tip = $('plVolTip'), vol = $('plVol');
    if (!tip || !vol) return;
    clearTimeout(volTipTimer);
    if (on) {
        const p = (parseFloat(vol.value) - VOL_FLOOR_DB) / -VOL_FLOOR_DB;
        const thumb = 16;
        tip.textContent = fmtDb(volDb());
        tip.style.left = `${thumb / 2 + p * Math.max(0, vol.clientWidth - thumb)}px`;
        tip.classList.add('show');
    }
    if (!volHeld) volTipTimer = setTimeout(() => tip.classList.remove('show'), on ? 900 : 500);
}

/// Called once the rack has been restored from the saved settings.
export function playerSettingsReady() {
    rackRestored = true;
    sendNow();
}
