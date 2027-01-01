// The DSP chain as data: the stages in the order the pipeline runs them,
// each with its token, its hue and its words. Imports only the words
// (i18n.js), so any page can read it (dsprack.js builds the rack from it, the analyzer orders and
// colours its chain strip by it) and no page keeps a copy of its own.

/// Strict pipeline order — prepare.rs, then process.rs. The zone layout and
/// the per-file chain in the queue both read from here.
import { t } from './i18n.js';

export const DSP_CHAIN = [
    'convLabDeclip', 'convLabIsp', 'convSubsonic', 'convLabHeadroom',
    'convAdaptiveApodizer', 'convFirResampling', 'convHybridPhase', 'convLabAlpha',
    'convLabAmbience', 'convLabCue', 'convLabXtc', 'convEq', 'convAlbumLevel',
];

export const FEAT = [
    { id: 'convLabDeclip', tok: 'DC', hue: 'dc', name: t('dsp.declip.name'),
      tip: t('dsp.declip.tip') },
    { id: 'convLabIsp', tok: 'ISP', hue: 'isp', name: t('dsp.isp.name'),
      tip: t('dsp.isp.tip') },
    // Runs here, after the repairs, rather than straight after DC blocking: a
    // high-pass in front of Declip or ISP would tilt the tops they read.
    { id: 'convSubsonic', tok: 'SUB', hue: 'sub', name: t('dsp.sub.name'),
      amount: { input: 'convSubsonicHz', steps: [20, 15, 10], def: 15, strict: true, unit: 'Hz', digits: 0,
                title: t('dsp.sub.corner') },
      tip: t('dsp.sub.tip') },
    { id: 'convLabHeadroom', tok: 'AHR', hue: 'ahr', name: t('dsp.ahr.name'),
      needsSelect: { id: 'convHeadroom', off: '0', label: t('strip.hr') },
      tip: t('dsp.ahr.tip') },

    { id: 'convAdaptiveApodizer', tok: 'AA', hue: 'aa', name: t('dsp.aa.name'),
      tip: t('dsp.aa.tip') },
    { id: 'convFirResampling', tok: 'PFR', hue: 'pfr', name: t('dsp.pfr.name'),
      tip: t('dsp.pfr.tip') },
    { id: 'convHybridPhase', tok: 'HP', hue: 'hp', name: t('dsp.hp.name'), cost: '2×',
      tip: t('dsp.hp.tip') },
    // No row of its own: the α switch on HP's unit (`unit`) turns it.
    { id: 'convLabAlpha', tok: 'αHP', hue: 'ahp', name: t('dsp.alpha.name'), needs: 'convHybridPhase', unit: 'convHybridPhase',
      tip: t('dsp.alpha.tip') },
    { id: 'convLabAmbience', tok: 'AMB', hue: 'amb', name: t('dsp.amb.name'),
      tip: t('dsp.amb.tip') },
    { id: 'convLabCue', tok: 'CUE', hue: 'cue', name: t('dsp.cue.name'), setup: true,
      tip: t('dsp.cue.tip') },
    { id: 'convLabXtc', tok: 'XTC', hue: 'xtc', name: t('dsp.xtc.name'), setup: true,
      tip: t('dsp.xtc.tip') },
    { id: 'convEq', tok: 'EQ', hue: 'eq', name: t('dsp.eq.name'), setup: true,
      tip: t('dsp.eq.tip') },
    // A batch decision, not a stage of one file's sound: the player does not
    // run it (`batchOnly`), so its strip never shows it waiting.
    { id: 'convAlbumLevel', tok: 'ALB', hue: 'alb', name: t('dsp.alb.name'), batchOnly: true,
      tip: t('dsp.alb.tip') },
];

export const FEAT_BY_ID = Object.fromEntries(FEAT.map(f => [f.id, f]));

/// The stages the player runs live: the chain less the batch decisions.
export const PLAYER_CHAIN = DSP_CHAIN.filter(id => !FEAT_BY_ID[id].batchOnly);

/// A token as a chain line names it, for matching: αHP is aHP, and SUB
/// carries its corner (SUB15), AMB its strength (AMB+1) — as arming.js normTok reads them.
const tokKey = t => String(t).replace('α', 'a').replace(/^SUB\d+$/, 'SUB').replace(/^AMB[+-]1$/, 'AMB').toUpperCase();
/// TFS left the rack on 26.12.2026; files converted with it still name it.
const RETIRED = [{ id: 'convHybridPhase', tok: 'TFS', hue: 'tfs', name: t('dsp.tfs.name') }];
const FEAT_BY_TOK = new Map([...FEAT, ...RETIRED].map(f => [tokKey(f.tok), f]));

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
