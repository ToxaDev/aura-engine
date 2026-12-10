// The DSP chain as data: the stages in the order the pipeline runs them,
// each with its token, its hue and its words. Imports nothing, so any page
// can read it (dsprack.js builds the rack from it, the analyzer orders and
// colours its chain strip by it) and no page keeps a copy of its own.

/// Strict pipeline order — prepare.rs, then process.rs. The zone layout and
/// the per-file chain in the queue both read from here. TFS and HP never run
/// together (one phase path per file), so their order is the rack's choice:
/// TFS first, leaving HP's two-row unit at the bottom of its zone.
export const DSP_CHAIN = [
    'convLabDeclip', 'convLabIsp', 'convSubsonic', 'convLabHeadroom',
    'convAdaptiveApodizer', 'convFirResampling', 'convLabTfs', 'convHybridPhase', 'convLabAlpha',
    'convLabCue', 'convLabXtc', 'convEq', 'convAlbumLevel',
];

export const FEAT = [
    { id: 'convLabDeclip', tok: 'DC', hue: 'dc', name: 'Declip',
      tip: 'Rebuilds peaks the master flattened at full scale. Constrained AR interpolation: the rail is a lower bound, not a value.' },
    { id: 'convLabIsp', tok: 'ISP', hue: 'isp', name: 'Intersample Peak Correction',
      tip: 'Finds true-peak overs above 0 dBTP with a 4x Lanczos scan and applies the smallest correction that clears them. Skips spans Declip rebuilt.' },
    // Runs here, after the repairs, rather than straight after DC blocking: a
    // high-pass in front of Declip or ISP would tilt the tops they read.
    { id: 'convSubsonic', tok: 'SUB', hue: 'sub', name: 'Subsonic Filter',
      amount: { input: 'convSubsonicHz', steps: [20, 15, 10], def: 15, strict: true, unit: 'Hz', digits: 0,
                title: 'Corner frequency — click to change' },
      tip: 'Linear-phase high-pass below the corner on the chip — 20, 15 or 10 Hz. Flat from the corner up, so nothing above it changes in level or in timing; at least 100 dB down from half the corner to DC. For the infrasonic content and slow drift a disc can carry, which removing the DC offset does not touch. Protection for the speakers, not a sound improvement. Runs again on the finished render, after the output limiter, whose gain dips would otherwise put infrasonic products back.' },
    { id: 'convLabHeadroom', tok: 'AHR', hue: 'ahr', name: 'Adaptive Headroom',
      needsSelect: { id: 'convHeadroom', off: '0', label: 'Headroom' },
      tip: 'Keeps the shipped ceiling instead of the one the Headroom control asks for, when lowering it would cost level for nothing: the source peak already sits below the target, or ENOB says this is a pristine high-bit-depth master. It decides whether to apply that cut, so it needs Headroom set to something other than Off.' },

    { id: 'convAdaptiveApodizer', tok: 'AA', hue: 'aa', name: 'Adaptive Apodizer',
      tip: 'Per-file forensics on the source: finds ADC or resampler pre-ringing, measures its frequency, and sets the cutoff from that. Leaves clean and minimum-phase sources alone.' },
    { id: 'convFirResampling', tok: 'PFR', hue: 'pfr', name: 'Polyphase FIR Resampling',
      tip: 'The FIR is the resampler — no second resampler in the chain. One exact convolution against the designed filter. Integer ratios only.' },
    { id: 'convHybridPhase', tok: 'HP', hue: 'hp', name: 'Hybrid-Phase Blending', cost: '2×',
      tip: 'Linear phase through sustained passages, minimum phase across attacks, switched at a zero crossing with a short fade. Doubles processing time.' },
    // No row of its own: the α switch on HP's unit (`unit`) turns it.
    { id: 'convLabAlpha', tok: 'αHP', hue: 'ahp', name: 'Continuous Alpha', needs: 'convHybridPhase', unit: 'convHybridPhase',
      tip: 'Drops the hard switch in Hybrid-Phase for a per-sample crossfade driven by the HPSS envelope. Needs Hybrid-Phase.' },
    { id: 'convLabTfs', tok: 'TFS', hue: 'tfs', name: 'TFS Phase', conflicts: 'convHybridPhase',
      tip: 'Linear phase below 1.5 kHz, minimum phase above 4 kHz, blended between. Needs both filter blobs on disk. Replaces Hybrid-Phase for the file.' },

    { id: 'convLabCue', tok: 'CUE', hue: 'cue', name: 'Cue Consistency', setup: true,
      tip: 'Completes the time and level differences of a panned source for the angle the mix already gives it, in front of XTC or for headphones. Passes a mono or an already natural recording bit for bit. Written into converted files with its SET values. SET: parameters, A/B.' },
    { id: 'convLabXtc', tok: 'XTC', hue: 'xtc', name: 'Crosstalk Cancellation', setup: true,
      tip: 'Cancels the sound each speaker sends to the wrong ear, so the stereo image is no longer bounded by the speakers. Built from the triangle you measure — correct only for that seat, and only while your head stays in it. For speakers, never headphones.' },
    { id: 'convEq', tok: 'EQ', hue: 'eq', name: 'Equalizer', setup: true,
      tip: 'Parametric EQ for headphone or room correction. Loads AutoEq, Equalizer APO and REW profiles. Off: the output is bit-identical.' },
    // A batch decision, not a stage of one file's sound: the player does not
    // run it (`batchOnly`), so its strip never shows it waiting.
    { id: 'convAlbumLevel', tok: 'ALB', hue: 'alb', name: 'Album Level', batchOnly: true,
      tip: 'Tracks of one album — same folder, same Album tag — get one gain: the deepest cut any of them needs, applied to all, so the album keeps the balance it was mastered with. Files without an Album tag, and an album\'s only track in the queue, keep their own.' },
];

export const FEAT_BY_ID = Object.fromEntries(FEAT.map(f => [f.id, f]));

/// The stages the player runs live: the chain less the batch decisions.
export const PLAYER_CHAIN = DSP_CHAIN.filter(id => !FEAT_BY_ID[id].batchOnly);

/// A token as a chain line names it, for matching: αHP is aHP, and SUB
/// carries its corner (SUB15) — as arming.js normTok reads them.
const tokKey = t => String(t).replace('α', 'a').replace(/^SUB\d+$/, 'SUB').toUpperCase();
const FEAT_BY_TOK = new Map(FEAT.map(f => [tokKey(f.tok), f]));

/// A chain line ("FILE·30M·DC·ISP·HP", the analyzer's) as the player shows
/// its badges: the stages in chain order, each with its hue; then the filter
/// size and anything else that is not a stage, neutral, as the player's taps
/// chip; FILE last, as the player's DISK chip.
export function chainChips(line) {
    const stages = [], other = [], file = [];
    for (const text of String(line || '').split('·').map(t => t.trim()).filter(Boolean)) {
        const f = FEAT_BY_TOK.get(tokKey(text));
        if (f) stages.push({ text, hue: f.hue, name: f.name, at: DSP_CHAIN.indexOf(f.id) });
        else (text === 'FILE' ? file : other).push({ text, hue: null });
    }
    stages.sort((a, b) => a.at - b.at);
    return [...stages, ...other, ...file].map(({ at, ...c }) => c);
}
