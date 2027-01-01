// What each stage of the rack is doing on the air: heard, switching in or
// switching out. One answer for the three places that show it — the badges
// in the player's status line, the breathing of the rack's own badges, and
// the thin bar under the status line — so they never disagree.
//
// No DOM here: the page hands in what it knows (the audible chain from the
// player's status, the chain's stages, which of them are on in the rack).

/// Token as the player's chain reports it, matched to the rack's: α → a, and
/// the subsonic corners (SUB10, SUB15, SUB20) to the rack's one "SUB".
export const normTok = t => String(t).replace('α', 'a').replace(/^SUB\d+$/, 'SUB').replace(/^AMB[+-]1$/, 'AMB');

/// Whether the chain on the air (the status's `audible`) follows the rack. A
/// converted file ('file') and BIT-PERFECT ('direct') do not: what plays is
/// the file as it is, so no stage switches in or out there — and none while
/// nothing plays.
export const switchesLive = audible => !!audible && audible.source !== 'file' && audible.source !== 'direct';

/// The stages of `stages` ([{ id, tok }], in chain order) that are on in the
/// rack (`isOn(id)`) or heard in `audible`, each as `{ id, tok, state, st, why }`:
/// - 'on': heard and on in the rack (`st`, `why` as the chain reports them);
/// - 'pending': on in the rack, not heard yet — switching in;
/// - 'leaving': still heard, off in the rack — switching out.
/// Nothing when the air does not follow the rack (switchesLive).
export function stageStates(audible, stages, isOn) {
    if (!switchesLive(audible)) return [];
    const heard = new Map((audible.stages || []).map(([tok, st, why]) => [normTok(tok), [st, why]]));
    const out = [];
    for (const { id, tok } of stages) {
        const h = heard.get(normTok(tok));
        const on = !!isOn(id);
        if (!h && !on) continue;
        const state = h && on ? 'on' : on ? 'pending' : 'leaving';
        out.push({ id, tok, state, st: h ? h[0] : null, why: h ? h[1] : '' });
    }
    return out;
}

/// The rack's units from the stages' states (stageStates): a unit holds one
/// or more stages (`unitOf(id)`, e.g. αHP lives on Hybrid-Phase's unit). It
/// breathes (`arming`) while a stage of it switches in and none of it is heard
/// yet, dims (`leaving`) while one is still heard after being switched off,
/// and flashes once (`failed`) when a heard stage failed. Units in `working`
/// do their work before their sound (Hybrid-Phase preparing the track): they
/// are on, so they do not breathe.
export function rackUnitMarks(states, unitOf, working = new Set()) {
    const units = new Map();
    for (const x of states) {
        const u = unitOf(x.id);
        const m = units.get(u) || { on: false, pending: false, leaving: false, failed: false };
        if (x.state === 'on') { m.on = true; if (x.st === 3) m.failed = true; }
        else if (x.state === 'pending') m.pending = true;
        else m.leaving = true;
        units.set(u, m);
    }
    const out = new Map();
    for (const [u, m] of units) out.set(u, {
        arming: m.pending && !m.on && !working.has(u),
        leaving: m.leaving && !m.on && !m.pending,
        failed: m.failed,
    });
    return out;
}

/// Some stage is switching in or out.
export const anyWaiting = states => states.some(s => s.state === 'pending' || s.state === 'leaving');

/// The track is being made ready before its first sound (the player's
/// status): nothing of it is heard yet.
export const preparingBeforeSound = s =>
    !!s && (s.state === 'preparing' || (!!s.jump?.pending && s.pending != null));

/// Nothing heard yet, the rack's chain on its way: every stage the rack has
/// on is switching in, and so are its taps.
export const NOTHING_HEARD = Object.freeze({ source: 'live', stages: Object.freeze([]), quick: false, taps: null, downgrade: null });

/// The chain the badges, the rack's own badges and the bar count with: the
/// one heard (the status's `audible`) — or NOTHING_HEARD while the track is
/// being made ready before its first sound and will play through the rack
/// (`throughRack`: not BIT-PERFECT, not a converted file). Its badges used
/// to be missing until the sound, then came all at once, and the bar that
/// had run under the whole line ended again under them (Anton 1.10).
export function airOf(s, throughRack) {
    if (s?.audible) return s.audible;
    return throughRack && preparingBeforeSound(s) ? NOTHING_HEARD : null;
}

/// The air with the listener's EQ in it when the rack has it on (`eqOn`).
/// The EQ is no stage of the chain: the output plays it live from the next
/// period, so the chain never reports it and its unit breathed for good
/// (Anton 1.11). Heard as soon as it is on; a flat curve too — it is on and
/// passes the sound as it is (`eqActive` false only words the why).
/// A converted file and BIT-PERFECT do not follow the rack (switchesLive).
export function withLiveEq(audible, eqOn, eqActive) {
    if (!eqOn || !switchesLive(audible)) return audible;
    if ((audible.stages || []).some(([tok]) => tok === 'EQ')) return audible;
    const why = eqActive ? 'Equalizer: plays live at the output.' : 'Equalizer on, curve flat: the sound passes as it is.';
    return { ...audible, stages: [...(audible.stages || []), ['EQ', 1, why]] };
}

/// The bar under a stream's status line (the status's `radio`): while it
/// tunes in, the stream its chain waits for, filled as it comes (inS of
/// needS); while the stream's own filter (`preparing`) or a new chain for a
/// rack change on the air (`switching`) is being made, no share is known —
/// the same bar with a fill that runs. Null when nothing is on its way.
export function radioBar(r) {
    if (!r) return null;
    const tuning = r.phase === 'connecting' || r.phase === 'waiting';
    const making = !!r.preparing || r.switching != null;
    if (!tuning && !making) return null;
    const need = r.info?.needS || 0;
    const known = tuning && need > 0 && !r.preparing;
    return {
        seq: `radio@${r.info?.url ?? ''}@${r.info?.tPlannedMs ?? ''}@${r.switching ?? ''}`,
        frac: known ? Math.min(1, (r.inS || 0) / need) : 0,
        busy: true,
        run: !known,
    };
}

/// Where the status line's stage badges come from (Anton 19.10: they never
/// leave the line while a track is on — off when idle, lit when they play):
/// 'chain' — the chain on the air (`aud`, airOf) says them; 'preview' — the
/// rack's stages that are on, off, as while stopped: stopped, or a track
/// being made ready that no chain stands for yet (its converted file, before
/// its first sound — its "Preparing …" stands beside them, not in their
/// place); 'none' — BIT-PERFECT with nothing on the air: no stage will play
/// (the mode's button says it).
export function badgeSource(s, aud, bitPerfect) {
    if (s && s.state !== 'stopped' && aud) return 'chain';
    return bitPerfect ? 'none' : 'preview';
}

/// What the status line says in the badges' place while BIT-PERFECT is on
/// the air (`aud`, airOf): a quiet line while it plays — nothing while it
/// does not, nor while a warning (`warned`) stands: it says more.
export const BIT_PERFECT_LINE = 'Bit-perfect: samples reach the DAC unaltered';
export const bitPerfectLine = (s, aud, warned) =>
    (s?.state === 'playing' && aud?.source === 'direct' && !warned ? BIT_PERFECT_LINE : '');

// ── The rack's hold ─────────────────────────────────────────────────────

/// The status's first word after a rack change is sent (ms).
export const RACK_SENT_GRACE_MS = 600;

/// A track is on its way or on the air: a rack change rebuilds its sound.
export const rackLive = s => !!s && (s.state === 'playing' || s.state === 'paused' || s.state === 'preparing');

/// The rack holds (dimmed, no clicks) while the player rebuilds the sound for
/// a change of it (Anton 26.09): from the send (`sentAt`, made while a track
/// was live: `sentLive`) until the status (`s`) says the rebuild is over. A
/// track's own start rebuilds too — its prepare, the quick variant's swap to
/// the full one — but the rack was not touched: it dimmed every unit for
/// seconds on the longest filter, lit → dim → lit (Anton 31.10). `prev`: the last step's
/// state (null at first); returns { owned (the send still waited for, or
/// null), on (hold the rack) }.
export function rackLockStep(prev, { s, sentAt, sentLive, now, bitPerfect }) {
    let owned = prev?.owned ?? null;
    if (sentLive && sentAt !== (prev?.seen ?? null) && now - sentAt < RACK_SENT_GRACE_MS) owned = sentAt;
    const grace = owned != null && now - owned < RACK_SENT_GRACE_MS;
    if (owned != null && !grace && (!rackLive(s) || s.rebuilding !== true)) owned = null;
    const on = owned != null && rackLive(s) && !bitPerfect && (grace || s.rebuilding === true);
    return { owned, seen: sentAt, on };
}

import { isIdealSlot, autoBuilt } from './ideal-taps.js';

// ── The taps chip ───────────────────────────────────────────────────────

/// A filter size as the player labels it (filter.rs taps_label): 5k, 1M,
/// 5M, 10M, 30M and the stored rungs above; null below the smallest.
export function tapsLabel(n) {
    if (!(n >= 2500)) return null;
    return n >= 1.5e9 ? 'Auto' : n >= 750e6 ? '1G' : n >= 400e6 ? '500M' : n >= 240e6 ? '300M' : n >= 140e6 ? '180M'
        : n >= 65e6 ? '100M' : n >= 25e6 ? '30M' : n >= 7.5e6 ? '10M' : n >= 2.5e6 ? '5M'
        : n >= 5e5 ? '1M' : '5k';
}

/// The filter size a converted file was made with, read off its name
/// (encode.rs: "[AE · 44.1k→176.4k · AutoShift 67Mˢ · f64 · …]"): "67Mˢ",
/// "30M"; null where the name says none. The DISK chip shows it as the
/// live chain's taps chip does.
export function fileTapsLabel(name) {
    const inside = /\[AE · ([^\]]*)\]/.exec(String(name || ''))?.[1];
    if (!inside) return null;
    for (const part of inside.split(' · ')) {
        const m = /^(?:AutoShift|Auto|Kaiser|AURA) (\d+(?:\.\d+)?[kMG]ˢ?)$/.exec(part.trim());
        if (m) return m[1];
    }
    return null;
}

/// The taps chip for the chain `air` (airOf) and the rack's taps:
/// { label, switching }, null when none shows (nothing that follows the
/// rack, or a chain of no known size). Switching while the chain heard is
/// not built for the rack's taps: the new filter's swap not heard yet, or
/// nothing heard yet — its label is then the rack's, the size on its way.
/// A step down the player made (power, GPU: `downgrade`) is the rack's
/// chain at fewer taps: it counts as the size the rack asked for (`asked`:
/// the first step's `from`, a second step's being the size heard), and
/// switches only when the rack asks for another. `onItsWay`: something of
/// the rack is still on its way (a change to send, a rebuild, the player's
/// arming at work); with nothing coming (the new chain's build failed) the
/// chip is the plain one of the size heard, not a switch that never ends.
export function tapsChip(air, rackTaps, onItsWay = true) {
    if (!switchesLive(air)) return null;
    const want = tapsLabel(rackTaps);
    if (air.taps == null) return air === NOTHING_HEARD && want ? { label: want, switching: onItsWay } : null;
    const builtFor = air.downgrade ? (air.downgrade.asked ?? air.downgrade.from) : air.taps;
    // A rack on Auto: the chain names the track's own size, no rung's label.
    const asked = isIdealSlot(rackTaps) ? autoBuilt(builtFor) : builtFor === want;
    const switching = want != null && !asked && onItsWay;
    return { label: switching ? want : air.taps, switching };
}

/// A stage or the taps are switching in or out: the bar has something to
/// show.
export const waitsOnAir = (states, chip) => anyWaiting(states) || !!chip?.switching;

// ── The bar under the badges ────────────────────────────────────────────
// Shown while a stage or the taps are switching in or out (all of them
// while the track is made ready before its first sound: NOTHING_HEARD, the
// badges already under the bar) and the player still has work on its way
// (the status's `arming`, arming.rs). It fills with that work; when no stage
// waits any more it runs to full and goes. When the player has nothing more
// on its way but a stage still waits (Hybrid-Phase held for the next track,
// a stage the player cannot run), it goes as it stands: nothing is coming.

/// The last stretch to full once the last stage is on (ms).
export const BAR_FILL_MS = 350;
/// The fade out (ms; player.css's transition on .pl-arm).
export const BAR_FADE_MS = 500;
/// A stage waits with nothing on its way this long before the bar goes.
export const BAR_IDLE_MS = 1500;

const HIDDEN = Object.freeze({ phase: 'hidden', seq: null, frac: 0, at: 0, idle: null, reset: false, q: false });

/// The bar's next state, one poll on from `prev` (null at first): `waiting`,
/// a stage or the taps switch in or out (waitsOnAir), or a track is being
/// made ready before its first sound; `arming`, the
/// status's arming ({ seq, frac, busy }) or null — or, while a rack change
/// has not gone to the player yet, one the page makes up ({ queued: true,
/// frac 0 }); `now` in milliseconds.
/// State: { phase: 'hidden' | 'shown' | 'finishing' | 'fading', seq, frac,
/// at (when the phase began), idle (since when nothing is on its way while a
/// stage waits), reset (the fill jumps rather than glides: a new arming),
/// q (a queued change: nothing done yet) }.
export function barStep(prev, { waiting, arming, now }) {
    const s = prev || HIDDEN;
    const busy = !!arming && !!arming.busy && waiting;
    const fresh = () => ({ phase: 'shown', seq: arming.seq, frac: arming.frac, at: now, idle: null, reset: true, q: !!arming.queued });
    switch (s.phase) {
    case 'shown':
        if (!arming) return { ...s, phase: 'fading', at: now, idle: null, reset: false };
        // No stage waits: done — or, for a change that never went out (a
        // stage clicked back), nothing to fill.
        if (!waiting) return s.q
            ? { ...s, phase: 'fading', at: now, idle: null, reset: false }
            : { ...s, phase: 'finishing', frac: 1, at: now, idle: null, reset: false };
        if (arming.seq !== s.seq && arming.busy) return fresh();
        if (!arming.busy) {
            const idle = s.idle ?? now;
            return now - idle >= BAR_IDLE_MS
                ? { ...s, phase: 'fading', at: now, idle: null, reset: false }
                : { ...s, idle, reset: false };
        }
        return { ...s, frac: Math.max(s.frac, arming.frac), idle: null, reset: false };
    case 'finishing':
        if (busy && arming.seq !== s.seq) return fresh();
        return now - s.at >= BAR_FILL_MS ? { ...s, phase: 'fading', at: now, reset: false } : { ...s, reset: false };
    case 'fading':
        if (busy) return arming.seq === s.seq && s.frac < 1
            ? { ...s, phase: 'shown', frac: Math.max(s.frac, arming.frac), at: now, idle: null, reset: false }
            : fresh();
        return now - s.at >= BAR_FADE_MS ? HIDDEN : { ...s, reset: false };
    default:
        return busy ? fresh() : HIDDEN;
    }
}

/// What the page draws for a bar state: seen or fading out, and the fill.
export const barView = s => ({
    on: s.phase === 'shown' || s.phase === 'finishing',
    present: s.phase !== 'hidden',
    frac: s.phase === 'hidden' ? 0 : s.frac,
    reset: !!s.reset,
});
