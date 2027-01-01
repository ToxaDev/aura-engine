// ══════════════════════════════════════════════════════════════════════
// The newcomer's tour — what it says, in what order, and where the tip
// goes.
//
// A tour is a list of steps. A step points at a part of the window (one
// element or a few), says in a sentence or two what it is for, and asks
// nothing of the listener: no file to drop, no button to press — Next,
// Back, Skip. Only the main tour's last step hands them one button, the
// big player's edge that folds it back (Done does the same). This file
// holds the steps and all their texts, when the tour offers itself, and
// the arithmetic that keeps the tip beside what it points at and inside
// the window. No DOM here: tests/tour.test.mjs runs it in node.
// tour-engine.js draws a tour; tour.js wires the main window's.
// ══════════════════════════════════════════════════════════════════════

import { t as tr } from './i18n.js';

/// Where the main window remembers the tour: absent on a fresh profile.
export const TOUR_KEY = 'auraTour';
/// The analyzer's own tour (its ? in the title bar); the windows share the
/// profile.
export const TOUR_KEY_ANALYZER = 'auraTourAnalyzer';
/// The EQ window's own tour. The main tour, started again, clears it: the
/// EQ's tour offers itself again the next time that window opens.
export const TOUR_KEY_EQ = 'auraTourEq';
/// The Cue Consistency window's own tour, cleared the same way.
export const TOUR_KEY_CUE = 'auraTourCue';
/// The COMPACT | LIBRARY switch's own short tour (tour-switch.js): shown
/// first, once, to a newcomer and to anyone updated from a version before
/// the window opened in Library.
export const TOUR_KEY_SWITCH = 'auraTourSwitch';

// UI texts, all in one place. A step's text is a string, or two — `empty`
// and `rows` — when it reads differently with nothing on the list. A button
// is named by its sign in braces, "the {?} button": the sign is drawn as a
// small key (textParts), never left alone in the line.
export const TOUR_TEXTS = {
    help: {
        aria: tr('head.tour'),
        tip: tr('head.tourTip'),
    },
    offer: {
        title: tr('tour.offer.title'),
        body: tr('tour.offer.body'),
        start: tr('tour.offer.start'),
        skip: tr('tour.offer.skip'),
    },
    again: {
        title: tr('tour.again.title'),
        body: tr('tour.again.body'),
        start: tr('tour.again.start'),
        cancel: tr('tour.again.cancel'),
    },
    nav: {
        next: tr('tour.nav.next'),
        back: tr('tour.nav.back'),
        done: tr('tour.nav.done'),
        skip: tr('tour.nav.skip'),
        count: (i, n) => `${i} / ${n}`,
    },
    // In the order of MAIN_STEPS: the main window from the top down — the
    // settings, the rack, the list's head and the list — then the player
    // last, it grows to the whole window, and its edge folds it back.
    main: {
        settings: {
            title: tr('tour.main.settings.title'),
            text: tr('tour.main.settings.text'),
        },
        fs: {
            title: tr('tour.main.fs.title'),
            text: tr('tour.main.fs.text'),
        },
        taps: {
            title: tr('tour.main.taps.title'),
            text: tr('tour.main.taps.text'),
        },
        gpu: {
            title: tr('tour.main.gpu.title'),
            text: tr('tour.main.gpu.text'),
        },
        apodizing: {
            title: tr('tour.main.apodizing.title'),
            text: tr('tour.main.apodizing.text'),
        },
        headroom: {
            title: tr('tour.main.headroom.title'),
            text: tr('tour.main.headroom.text'),
        },
        rack: {
            title: tr('tour.main.rack.title'),
            text: tr('tour.main.rack.text'),
        },
        eq: {
            title: tr('tour.main.eq.title'),
            text: tr('tour.main.eq.text'),
        },
        view: {
            title: tr('tour.main.view.title'),
            text: tr('tour.main.view.text'),
        },
        radio: {
            title: tr('tour.main.radio.title'),
            text: tr('tour.main.radio.text'),
        },
        playlist: {
            title: tr('tour.main.playlist.title'),
            text: tr('tour.main.playlist.text'),
        },
        convertAll: {
            title: tr('tour.main.convertAll.title'),
            text: tr('tour.main.convertAll.text'),
        },
        drop: {
            title: tr('tour.main.drop.title'),
            empty: tr('tour.main.drop.empty'),
            rows: tr('tour.main.drop.rows'),
        },
        row: {
            title: tr('tour.main.row.title'),
            empty: tr('tour.main.row.empty'),
            rows: tr('tour.main.row.rows'),
            keys: [
                ['play', tr('tour.rowKeys.play')],
                ['convert', tr('tour.rowKeys.convert')],
                ['memory', tr('tour.rowKeys.memory')],
                ['remove', tr('tour.rowKeys.remove')],
            ],
        },
        player: {
            title: tr('tour.main.player.title'),
            text: tr('tour.main.player.text'),
        },
        badges: {
            title: tr('tour.main.badges.title'),
            text: tr('tour.main.badges.text'),
        },
        output: {
            title: tr('tour.main.output.title'),
            text: tr('tour.main.output.text'),
        },
        analyzer: {
            title: tr('tour.main.analyzer.title'),
            text: tr('tour.main.analyzer.text'),
        },
        transport: {
            title: tr('tour.main.transport.title'),
            text: tr('tour.main.transport.text'),
        },
        menu: {
            title: tr('tour.main.menu.title'),
            text: tr('tour.main.menu.text'),
        },
        instant: {
            title: tr('tour.main.instant.title'),
            text: tr('tour.main.instant.text'),
        },
        listening: {
            title: tr('tour.main.listening.title'),
            text: tr('tour.main.listening.text'),
        },
        picture: {
            title: tr('tour.main.picture.title'),
            text: tr('tour.main.picture.text'),
        },
        studio: {
            title: tr('tour.main.studio.title'),
            text: tr('tour.main.studio.text'),
        },
        fold: {
            title: tr('tour.main.fold.title'),
            text: tr('tour.main.fold.text'),
        },
    },
    // The analyzer window's own tour: what each part of it shows.
    analyzer: {
        help: {
            aria: tr('tour.analyzer.help.aria'),
            tip: tr('tour.analyzer.help.tip'),
        },
        // The first time the window opens.
        offer: {
            title: tr('tour.analyzer.offer.title'),
            body: tr('tour.analyzer.offer.body'),
            start: tr('tour.analyzer.offer.start'),
            skip: tr('tour.analyzer.offer.skip'),
        },
        again: {
            title: tr('tour.analyzer.again.title'),
            body: tr('tour.analyzer.again.body'),
            start: tr('tour.analyzer.again.start'),
            cancel: tr('tour.analyzer.again.cancel'),
        },
        chain: {
            title: tr('tour.analyzer.chain.title'),
            text: tr('tour.analyzer.chain.text'),
        },
        metrics: {
            title: tr('tour.analyzer.metrics.title'),
            text: tr('tour.analyzer.metrics.text'),
        },
        graphs: {
            title: tr('tour.analyzer.graphs.title'),
            text: tr('tour.analyzer.graphs.text'),
        },
        spectrum: {
            title: tr('tour.analyzer.spectrum.title'),
            text: tr('tour.analyzer.spectrum.text'),
        },
        loudness: {
            title: tr('tour.analyzer.loudness.title'),
            text: tr('tour.analyzer.loudness.text'),
        },
        spectrogram: {
            title: tr('tour.analyzer.spectrogram.title'),
            text: tr('tour.analyzer.spectrogram.text'),
        },
        waveform: {
            title: tr('tour.analyzer.waveform.title'),
            text: tr('tour.analyzer.waveform.text'),
        },
        histogram: {
            title: tr('tour.analyzer.histogram.title'),
            text: tr('tour.analyzer.histogram.text'),
        },
        stereo: {
            title: tr('tour.analyzer.stereo.title'),
            text: tr('tour.analyzer.stereo.text'),
        },
        tools: {
            title: tr('tour.analyzer.tools.title'),
            text: tr('tour.analyzer.tools.text'),
        },
        reports: {
            title: tr('tour.analyzer.reports.title'),
            text: tr('tour.analyzer.reports.text'),
        },
        end: {
            title: tr('tour.analyzer.end.title'),
            text: tr('tour.analyzer.end.text'),
        },
    },
    // The EQ window's own tour: the curve and its tools, then the speakers.
    eq: {
        help: {
            aria: tr('tour.eq.help.aria'),
            tip: tr('tour.eq.help.tip'),
        },
        offer: {
            title: tr('tour.eq.offer.title'),
            body: tr('tour.eq.offer.body'),
            start: tr('tour.eq.offer.start'),
            skip: tr('tour.eq.offer.skip'),
        },
        again: {
            title: tr('tour.eq.again.title'),
            body: tr('tour.eq.again.body'),
            start: tr('tour.eq.again.start'),
            cancel: tr('tour.eq.again.cancel'),
        },
        graph: {
            title: tr('tour.eq.graph.title'),
            empty: tr('tour.eq.graph.empty'),
            rows: tr('tour.eq.graph.rows'),
        },
        bands: {
            title: tr('tour.eq.bands.title'),
            text: tr('tour.eq.bands.text'),
        },
        tools: {
            title: tr('tour.eq.tools.title'),
            text: tr('tour.eq.tools.text'),
        },
        files: {
            title: tr('tour.eq.files.title'),
            text: tr('tour.eq.files.text'),
        },
        presets: {
            title: tr('tour.eq.presets.title'),
            text: tr('tour.eq.presets.text'),
        },
        output: {
            title: tr('tour.eq.output.title'),
            text: tr('tour.eq.output.text'),
        },
        speakers: {
            title: tr('tour.eq.speakers.title'),
            text: tr('tour.eq.speakers.text'),
        },
        balance: {
            title: tr('tour.eq.balance.title'),
            text: tr('tour.eq.balance.text'),
        },
        delay: {
            title: tr('tour.eq.delay.title'),
            text: tr('tour.eq.delay.text'),
        },
        distances: {
            title: tr('tour.eq.distances.title'),
            text: tr('tour.eq.distances.text'),
        },
        keep: {
            title: tr('tour.eq.keep.title'),
            text: tr('tour.eq.keep.text'),
        },
        end: {
            title: tr('tour.eq.end.title'),
            text: tr('tour.eq.end.text'),
        },
    },
    // The Cue Consistency window's own tour: the switches, the stage, then
    // the controls under it.
    cue: {
        help: {
            aria: tr('tour.cue.help.aria'),
            tip: tr('tour.cue.help.tip'),
        },
        offer: {
            title: tr('tour.cue.offer.title'),
            body: tr('tour.cue.offer.body'),
            start: tr('tour.cue.offer.start'),
            skip: tr('tour.cue.offer.skip'),
        },
        again: {
            title: tr('tour.cue.again.title'),
            body: tr('tour.cue.again.body'),
            start: tr('tour.cue.again.start'),
            cancel: tr('tour.cue.again.cancel'),
        },
        ab: {
            title: tr('tour.cue.ab.title'),
            text: tr('tour.cue.ab.text'),
        },
        delivery: {
            title: tr('tour.cue.delivery.title'),
            text: tr('tour.cue.delivery.text'),
        },
        confidence: {
            title: tr('tour.cue.confidence.title'),
            text: tr('tour.cue.confidence.text'),
        },
        stage: {
            title: tr('tour.cue.stage.title'),
            text: tr('tour.cue.stage.text'),
        },
        width: {
            title: tr('tour.cue.width.title'),
            text: tr('tour.cue.width.text'),
        },
        cues: {
            title: tr('tour.cue.cues.title'),
            text: tr('tour.cue.cues.text'),
        },
        shadow: {
            title: tr('tour.cue.shadow.title'),
            text: tr('tour.cue.shadow.text'),
        },
        read: {
            title: tr('tour.cue.read.title'),
            text: tr('tour.cue.read.text'),
        },
        bands: {
            title: tr('tour.cue.bands.title'),
            text: tr('tour.cue.bands.text'),
        },
        end: {
            title: tr('tour.cue.end.title'),
            text: tr('tour.cue.end.text'),
        },
    },
    // The COMPACT | LIBRARY switch in the head, shown before anything else
    // (tour-switch.js). Its card is never offered: the step comes at once.
    switch: {
        offer: {
            title: tr('tour.switch.offer.title'),
            body: tr('tour.switch.offer.body'),
            start: tr('tour.switch.offer.start'),
            skip: tr('tour.switch.offer.skip'),
        },
        again: {
            title: tr('tour.switch.again.title'),
            body: tr('tour.switch.again.body'),
            start: tr('tour.switch.again.start'),
            cancel: tr('tour.switch.again.cancel'),
        },
        library: {
            title: tr('tour.switch.library.title'),
            text: tr('tour.switch.library.text'),
        },
        remember: {
            title: tr('tour.switch.remember.title'),
            text: tr('tour.switch.remember.text'),
        },
    },
};

/// The EQ window's steps: the curve first, the tools round it, the level,
/// then the speakers' box under it, and the ? last. What each one points
/// at is tour-eq.js's.
export const EQ_STEPS = [
    { id: 'graph',     side: ['bottom', 'top'], pad: 2 },
    { id: 'bands',     side: ['top', 'bottom'], pad: 3 },
    { id: 'tools',     side: ['bottom', 'top'], pad: 3 },
    { id: 'files',     side: ['bottom', 'top'], pad: 3 },
    { id: 'presets',   side: ['bottom', 'top'], pad: 3 },
    { id: 'output',    side: ['top', 'bottom'], pad: 3 },
    { id: 'speakers',  side: ['top', 'bottom'], pad: 3 },
    { id: 'balance',   side: ['top', 'bottom'], pad: 3 },
    { id: 'delay',     side: ['top', 'bottom'], pad: 3 },
    { id: 'distances', side: ['top', 'bottom'], pad: 3 },
    { id: 'keep',      side: ['top', 'bottom'], pad: 3 },
    { id: 'end',       side: ['bottom', 'right'], pad: 4 },
];

/// The Cue window's steps: its two switches and the meter on top, the stage,
/// then the controls under it, and the ? last. What each one points at is
/// tour-cue.js's.
export const CUE_STEPS = [
    { id: 'ab',         side: ['bottom', 'top'], pad: 3 },
    { id: 'delivery',   side: ['bottom', 'top'], pad: 3 },
    { id: 'confidence', side: ['bottom', 'top'], pad: 3 },
    { id: 'stage',      side: ['bottom', 'top'], pad: 2 },
    { id: 'width',      side: ['top', 'bottom'], pad: 3 },
    { id: 'cues',       side: ['top', 'bottom'], pad: 3 },
    { id: 'shadow',     side: ['top', 'bottom'], pad: 3 },
    { id: 'read',       side: ['top', 'bottom'], pad: 3 },
    { id: 'bands',      side: ['top', 'bottom'], pad: 3 },
    { id: 'end',        side: ['bottom', 'right'], pad: 4 },
];

/// The switch's steps: what the two looks are, then that the one left is
/// the one that opens. Both point at the switch (tour-switch.js).
export const SWITCH_STEPS = [
    { id: 'library',  side: ['bottom', 'left', 'top'], pad: 4 },
    { id: 'remember', side: ['bottom', 'left', 'top'], pad: 4 },
];

/// The analyzer's steps. `tab`: the graph a step shows (the tour picks its
/// tab, and puts back the one that was chosen).
export const ANALYZER_STEPS = [
    { id: 'chain',       side: ['bottom', 'top'], pad: 3 },
    { id: 'metrics',     side: ['right', 'bottom', 'top'], pad: 3 },
    { id: 'graphs',      side: ['bottom', 'top'], pad: 3 },
    { id: 'spectrum',    side: ['left', 'bottom', 'top'], pad: 2, tab: 'anSpectrumSection' },
    { id: 'loudness',    side: ['left', 'bottom', 'top'], pad: 2, tab: 'anLoudnessSection' },
    { id: 'spectrogram', side: ['left', 'bottom', 'top'], pad: 2, tab: 'anSpectrogramSection' },
    { id: 'waveform',    side: ['left', 'bottom', 'top'], pad: 2, tab: 'anWaveformSection' },
    { id: 'histogram',   side: ['left', 'bottom', 'top'], pad: 2, tab: 'anHistogramSection' },
    { id: 'stereo',      side: ['left', 'bottom', 'top'], pad: 2, tab: 'anStereoSection' },
    { id: 'tools',       side: ['bottom', 'top'], pad: 3 },
    { id: 'reports',     side: ['top', 'bottom'], pad: 3 },
    { id: 'end',         side: ['bottom', 'left'], pad: 4 },
];

/// The main window's steps, in order (Anton 1.10): the main window first,
/// zone by zone from the top down — the settings, the rack, the list's head
/// and the list — the eye never going back to a zone it has left; then the
/// player last, one short step up from the list, its lowest row first; then
/// it grows to the whole window (the listening mode) and what is in it is
/// shown; and last its edge, which the listener presses to fold it back.
/// `mode`: the layout the step is shown in (the tour switches to it; Skip
/// puts the listener's back);
/// `side`: where the tip would rather stand; `pad`: the room around what it
/// points at; `rings: 'first'`: only the first thing shown is lit (a menu
/// row, the menu seen round it); `live`: what it points at is the
/// listener's to press (tour-engine.js). What each one points at is
/// tour.js's (the DOM's); the texts are TOUR_TEXTS.main.
export const MAIN_STEPS = [
    // The settings at the top: what every file is rendered with.
    { id: 'settings',   mode: 'studio',    side: ['bottom', 'top'], pad: 2 },
    { id: 'fs',         mode: 'studio',    side: ['bottom', 'top'], pad: 3 },
    { id: 'taps',       mode: 'studio',    side: ['bottom', 'top'], pad: 3 },
    { id: 'gpu',        mode: 'studio',    side: ['bottom', 'top'], pad: 3 },
    { id: 'apodizing',  mode: 'studio',    side: ['bottom', 'top'], pad: 3 },
    { id: 'headroom',   mode: 'studio',    side: ['bottom', 'top'], pad: 3 },
    // The rack under them.
    { id: 'rack',       mode: 'studio',    side: ['top', 'bottom'], pad: 4 },
    // Its EQ badge: where the EQ window opens.
    { id: 'eq',         mode: 'studio',    side: ['top', 'bottom'], pad: 4 },
    // Past the player, the list's head and the list: F/R first, the radio it
    // shows in the list's place, then the files' own (`view`: the list's view
    // the step is shown in; the tour switches to it and puts the listener's
    // back).
    { id: 'view',       mode: 'studio',    side: ['bottom', 'top'], pad: 4 },
    { id: 'radio',      mode: 'studio',    side: ['top', 'bottom'], pad: 4, view: 'radio' },
    { id: 'playlist',   mode: 'studio',    side: ['bottom', 'top'], pad: 4, view: 'files' },
    { id: 'convertAll', mode: 'studio',    side: ['bottom', 'top'], pad: 4, view: 'files' },
    { id: 'drop',       mode: 'studio',    side: ['top', 'bottom'], pad: 4, view: 'files' },
    { id: 'row',        mode: 'studio',    side: ['top', 'bottom'], pad: 3, view: 'files' },
    // Last, the player over the list, from its lowest row up.
    { id: 'player',     mode: 'studio',    side: ['bottom', 'top'], pad: 3 },
    { id: 'badges',     mode: 'studio',    side: ['bottom', 'top'], pad: 4 },
    { id: 'output',     mode: 'studio',    side: ['bottom', 'top'], pad: 3 },
    { id: 'analyzer',   mode: 'studio',    side: ['bottom', 'top'], pad: 4 },
    { id: 'transport',  mode: 'studio',    side: ['bottom', 'top'], pad: 4 },
    { id: 'menu',       mode: 'studio',    side: ['bottom', 'top'], pad: 4 },
    { id: 'instant',    mode: 'studio',    side: ['bottom', 'top'], pad: 2, rings: 'first' },
    // It grows to the whole window.
    { id: 'listening',  mode: 'listening', side: ['bottom', 'top'], pad: 3 },
    { id: 'picture',    mode: 'listening', side: ['bottom', 'top'], pad: 4 },
    { id: 'studio',     mode: 'listening', side: ['bottom', 'top'], pad: 2, rings: 'first' },
    { id: 'fold',       mode: 'listening', side: ['bottom', 'top'], pad: 3, live: true },
];

export const STEP_MODES = ['studio', 'listening'];

/// The text a step shows: the plain one, or the one for an empty or a
/// filled list.
export function stepText(t, rows) {
    if (!t) return '';
    if (typeof t.text === 'string') return t.text;
    return rows ? (t.rows ?? t.empty ?? '') : (t.empty ?? t.rows ?? '');
}

/// A text cut into its words and the buttons it names by their sign in
/// braces: "the {?} button" → [{ text: 'the ' }, { key: '?' }, { text: ' button' }].
/// tour-engine.js draws a key as a small square, like the button itself.
export function textParts(s) {
    const out = [];
    String(s ?? '').split(/\{([^{}\s]{1,3})\}/).forEach((p, k) => {
        if (k % 2) out.push({ key: p });
        else if (p) out.push({ text: p });
    });
    return out;
}

// ── when the tour offers itself ───────────────────────────────────────

/// What a start of the window does about its tour. `stored` is what the
/// profile holds under TOUR_KEY, or TOUR_KEY_ANALYZER for the analyzer's
/// window (null when nothing). Everyone the tour has
/// not been offered to gets the offer once: a newcomer, and someone coming
/// from an earlier version alike (Anton 1.10). A profile marked only
/// 'hinted' (an earlier build lit the ? for an upgrader instead) has not
/// been offered it either. Anyone the tour has met is left alone.
export function shouldOffer({ stored }) {
    if (stored == null) return 'offer';
    try { if (JSON.parse(stored)?.state === 'hinted') return 'offer'; } catch (_) { /* not ours */ }
    return null;
}

/// The main tour is the compact window's: in the Library look its first
/// offer waits ('wait') until the listener opens the compact window
/// themselves (Anton 1.1.2027), and never takes them there.
export function offerNow({ stored, library }) {
    if (shouldOffer({ stored }) !== 'offer') return null;
    return library ? 'wait' : 'offer';
}

/// Sent on the document by landscape.js when the listener's own switch (the
/// button, Ctrl+L) has opened the compact window.
export const COMPACT_OPENED = 'aura:compact-opened';

/// The record kept under TOUR_KEY.
export function tourRecord(state, at = new Date().toISOString()) {
    return JSON.stringify({ v: 1, state, at });
}

// ── the walk through the steps ────────────────────────────────────────

/// The next step to show from `i` in direction `dir` (+1 / -1), passing
/// over the ones `ok` turns down (their element is not in this window).
/// -1 or n: out of the list.
export function nextIndex(n, i, dir, ok = () => true) {
    let j = i + dir;
    while (j >= 0 && j < n && !ok(j)) j += dir;
    return j;
}

/// "3 / 12": the place among the steps that will be shown.
export function stepCount(n, i, ok = () => true) {
    let total = 0, at = 0;
    for (let k = 0; k < n; k++) {
        if (!ok(k)) continue;
        total++;
        if (k <= i) at = total;
    }
    return { at, total };
}

// ── rectangles ────────────────────────────────────────────────────────

export const rect = (x, y, w, h) => ({ x, y, w, h });

export function padRect(r, p) {
    return { x: r.x - p, y: r.y - p, w: r.w + 2 * p, h: r.h + 2 * p };
}

export function unionRect(rs) {
    const list = (rs || []).filter(r => r && r.w > 0 && r.h > 0);
    if (!list.length) return null;
    const x0 = Math.min(...list.map(r => r.x)), y0 = Math.min(...list.map(r => r.y));
    const x1 = Math.max(...list.map(r => r.x + r.w)), y1 = Math.max(...list.map(r => r.y + r.h));
    return { x: x0, y: y0, w: x1 - x0, h: y1 - y0 };
}

/// The part of a rectangle inside the window (a hole that runs past the
/// edge is drawn to the edge; the tip is placed against what is seen).
export function clipRect(r, view) {
    const x0 = Math.max(0, r.x), y0 = Math.max(0, r.y);
    const x1 = Math.min(view.w, r.x + r.w), y1 = Math.min(view.h, r.y + r.h);
    return { x: x0, y: y0, w: Math.max(0, x1 - x0), h: Math.max(0, y1 - y0) };
}

export function lerpRect(a, b, t) {
    const l = (p, q) => p + (q - p) * t;
    return { x: l(a.x, b.x), y: l(a.y, b.y), w: l(a.w, b.w), h: l(a.h, b.h) };
}

export const easeOutCubic = t => 1 - Math.pow(1 - Math.min(1, Math.max(0, t)), 3);

// ── the tip beside what it points at ──────────────────────────────────

/// Where the tip goes. `view` {w, h}: the window; `target` {x, y, w, h}:
/// what the step points at (holes and their padding included), or null
/// for a tip in the middle; `tip` {w, h}: its measured size; `prefer`:
/// sides in order of preference. The first side with room wins; with room
/// nowhere the tip lies over the target's lower part, inside the window.
///
/// Returns { x, y, side, ax, ay }: the tip's top-left corner, the side of
/// the target it stands on ('bottom' = under it), and where its arrow
/// points out of it, in the tip's own coordinates (null: no arrow).
/// `opt.aim`: the part of the target the arrow points at (a step that
/// shows several things points at the first); the tip still keeps off the
/// whole target.
export function placeTip(view, target, tip, prefer = ['bottom', 'top'], opt = {}) {
    const m = opt.margin ?? 8;         // from the window's edge
    const gap = opt.gap ?? 12;         // between the target and the tip (the arrow lives here)
    const inset = opt.inset ?? 16;     // the arrow keeps this far from the tip's corners
    const clamp = (v, lo, hi) => (hi < lo ? lo : Math.max(lo, Math.min(hi, v)));
    const W = view.w, H = view.h;
    if (!target) {
        return {
            x: Math.round(clamp((W - tip.w) / 2, m, W - m - tip.w)),
            y: Math.round(clamp((H - tip.h) * 0.42, m, H - m - tip.h)),
            side: 'center', ax: null, ay: null,
        };
    }
    const t = clipRect(target, view);
    // Centred on what the arrow points at, so the arrow is right at it;
    // above, below or beside the whole target.
    const a = opt.aim ? clipRect(opt.aim, view) : t;
    const cx = a.x + a.w / 2, cy = a.y + a.h / 2;
    const hx = () => clamp(cx - tip.w / 2, m, W - m - tip.w);
    const vy = () => clamp(cy - tip.h / 2, m, H - m - tip.h);
    const sides = {
        bottom: () => ({ x: hx(), y: t.y + t.h + gap, fits: t.y + t.h + gap + tip.h <= H - m }),
        top: () => ({ x: hx(), y: t.y - gap - tip.h, fits: t.y - gap - tip.h >= m }),
        right: () => ({ x: t.x + t.w + gap, y: vy(), fits: t.x + t.w + gap + tip.w <= W - m }),
        left: () => ({ x: t.x - gap - tip.w, y: vy(), fits: t.x - gap - tip.w >= m }),
    };
    const order = [...prefer, 'bottom', 'top', 'right', 'left'].filter((s, k, a) => sides[s] && a.indexOf(s) === k);
    for (const side of order) {
        const p = sides[side]();
        if (!p.fits) continue;
        const x = Math.round(p.x), y = Math.round(p.y);
        if (side === 'bottom' || side === 'top') {
            return { x, y, side, ax: Math.round(clamp(cx - x, inset, tip.w - inset)), ay: side === 'bottom' ? 0 : tip.h };
        }
        return { x, y, side, ax: side === 'right' ? 0 : tip.w, ay: Math.round(clamp(cy - y, inset, tip.h - inset)) };
    }
    // No room beside it: over its lower part, in the window.
    return {
        x: Math.round(hx()),
        y: Math.round(clamp(t.y + t.h - tip.h - m, m, H - m - tip.h)),
        side: 'inside', ax: null, ay: null,
    };
}

// ── into the ? ────────────────────────────────────────────────────────

/// The move that takes a box (the tip) into another (the ? button): the
/// centre to the centre, one scale for both sides so it shrinks without
/// squashing. For a transform with its origin in the box's centre.
export function flyTransform(from, to) {
    const dx = (to.x + to.w / 2) - (from.x + from.w / 2);
    const dy = (to.y + to.h / 2) - (from.y + from.h / 2);
    const s = from.w > 0 ? Math.max(0.03, Math.min(1, to.w / from.w)) : 1;
    return { dx, dy, s };
}

/// How long the tip takes to fly into the ?: 400–700 ms, a little longer
/// the farther it goes.
export function flyDuration(from, to) {
    const f = flyTransform(from, to);
    const d = Math.hypot(f.dx, f.dy);
    return Math.round(Math.max(400, Math.min(700, 420 + d * 0.35)));
}
