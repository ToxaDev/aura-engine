// ══════════════════════════════════════════════════════════════════════
// The foot's third line, the part with no page in it: what it says of the
// conversion of the track in the player, from that track's row (dropzone.js
// rowProps) and the batch that runs.
// ══════════════════════════════════════════════════════════════════════

import { t } from './i18n.js';
export const FOOT_TEXTS = {
    done: t('foot.done'),
    doneTip: t('foot.doneTip'),
    live: t('foot.live'),
    liveVolume: t('foot.liveVolume'),
    doneVolumeTip: t('foot.doneVolumeTip'),
    doneLiveTip: t('foot.doneLiveTip'),
    convert: t('foot.convert'),
    convertTip: t('foot.convertTip'),
    again: t('foot.again'),
    queued: t('foot.queued'),
    queuedTip: t('foot.queuedTip'),
    active: pct => t('foot.active', { pct: Math.round(pct) }),
    activeTip: t('foot.activeTip'),
    batch: pct => t('foot.batch', { pct: Math.round(pct) }),
    batchTip: t('foot.batchTip'),
    from: name => name,
    fromTip: name => t('foot.fromTip', { name }),
};

const pctOf = v => Math.min(100, Math.max(0, Number(v) || 0));

/// What the line says. `row`: the track's rowProps, or null (nothing in the
/// player, a stream, the input). `batch`: { converting, pct }.
/// → { kind: none|done|live|active|queued|convert, text, tip, pct, batch }
///   batch: the batch's text when it runs on other tracks, else null.
export function footConvView(row, batch = {}) {
    const running = !!batch.converting;
    const others = running ? FOOT_TEXTS.batch(pctOf(batch.pct)) : null;
    if (!row || row.readable === false) return { kind: 'none', text: '', tip: '', pct: 0, batch: others };
    const cls = ` ${row.cls || ''} `;
    if (row.isDisk) {
        // The file is there, yet the track plays live (Cue Consistency):
        // said so, and not in the green of a file that plays.
        if (row.fromDisk === false) {
            const vol = row.liveWhy === 'volume';
            return { kind: 'live', text: vol ? FOOT_TEXTS.liveVolume : FOOT_TEXTS.live, tip: vol ? FOOT_TEXTS.doneVolumeTip : FOOT_TEXTS.doneLiveTip, pct: 100, batch: others };
        }
        return { kind: 'done', text: FOOT_TEXTS.done, tip: FOOT_TEXTS.doneTip, pct: 100, batch: others };
    }
    if (cls.includes(' active ')) {
        const pct = pctOf(row.pct);
        return { kind: 'active', text: FOOT_TEXTS.active(pct), tip: FOOT_TEXTS.activeTip, pct, batch: null };
    }
    if (cls.includes(' queued ')) return { kind: 'queued', text: FOOT_TEXTS.queued, tip: FOOT_TEXTS.queuedTip, pct: 0, batch: others };
    if (row.convertable) {
        const failed = cls.includes(' error ') || cls.includes(' cancelled ');
        return {
            kind: 'convert', text: failed ? FOOT_TEXTS.again : FOOT_TEXTS.convert,
            tip: failed && row.title ? `${row.title} — ${FOOT_TEXTS.convertTip.toLowerCase()}` : FOOT_TEXTS.convertTip,
            pct: 0, batch: others,
        };
    }
    return { kind: 'none', text: '', tip: '', pct: 0, batch: others };
}
