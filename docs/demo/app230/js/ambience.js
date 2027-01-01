// Original Ambience, page side: the strength its slider holds (the unit in the
// rack, dsprack.js) and what of it goes to the player, the converter and a
// record's signature. The engine side is player/ambience.rs.
//
// Global, as Cue Consistency: the listener's, not a track's memory.
import { t } from './i18n.js';

/// The slider's steps: −1 Minimal, 0 Normal (approved by ear), +1 Strong.
export const AMB_MIN = -1, AMB_MAX = 1;

/// A whole step; anything else (missing, a hand edit) is Normal.
export function ambStepOf(v) {
    const n = Number(v ?? 0);
    return Number.isInteger(n) && n >= AMB_MIN && n <= AMB_MAX ? n : 0;
}

/// The step the slider stands at, on or off.
export const ambStep = () => ambStepOf(document.getElementById('convAmbStrength')?.value);

/// The step's name, in the interface's language.
export const ambName = (step) => t(['dsp.amb.minimal', 'dsp.amb.normal', 'dsp.amb.strong'][ambStepOf(step) + 1]);

/// What the player and the converter take: the step, null with the stage off.
export const ambienceNow = () => (document.getElementById('convLabAmbience')?.checked ? ambStep() : null);

/// The stage's part of a signature: only while it is on, so records made
/// before it still match.
export function ambienceSig() {
    const n = ambienceNow();
    return n === null ? {} : { ambience: n };
}
