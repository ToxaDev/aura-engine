// ══════════════════════════════════════════════════════════════════════
// The listening triangle: what makes one valid, and what it implies.
//
// Pure arithmetic, no DOM, no storage, no Tauri. It is imported by two
// separate windows — the converter's rack badge and the geometry window —
// and the whole reason it is its own file is that those two must never
// disagree about what counts as a triangle or where the thresholds sit.
//
// Every number below is derived, not chosen. Where a threshold comes from a
// wavelength, the wavelength is written down next to it.
// ══════════════════════════════════════════════════════════════════════

export const C_AIR = 343.0;      // m/s, dry air at 20 C — matches the Rust side
export const F_TOP = 8000.0;     // for the asymmetry thresholds below; the filter's own band ends lower (xtc.rs, band_top)

import { t as tr } from './i18n.js';

/// Sanity rails. Not taste — the range in which the triangle is a triangle and
/// the filter is a filter. Values outside are rejected rather than clamped,
/// because a clamped number would be reported back as if it had been measured.
export const LIMITS = {
    span:  { min: 200, max: 5000, def: 2000, label: tr('xtc.span'),  hint: tr('xtc.spanHint') },
    distL: { min: 300, max: 8000, def: 3000, label: tr('xtc.distL'),   hint: tr('xtc.headHint') },
    distR: { min: 300, max: 8000, def: 3000, label: tr('xtc.distR'),  hint: tr('xtc.headHint') },
    headW: { min: 120, max: 220,  def: 180,  label: tr('xtc.headW'),    hint: tr('xtc.headWHint') },
    // The same seat said the other way. People describe a room as "so wide by so
    // deep" far more readily than as two diagonals, so this is the way in that
    // matches how the setup is actually thought about.
    depth: { min: 150, max: 8000, def: 750,  label: tr('xtc.depth'),
             hint: tr('xtc.depthHint') },
};

export const FIELDS = ['span', 'distL', 'distR', 'headW'];

/// The two ways of saying where you are, and the fields each one asks for.
/// Both end up as the same stored triangle; only the way in differs.
export const MODES = {
    depth:  { fields: ['span', 'depth', 'headW'],
              title: tr('xtc.modeDepth'),
              blurb: tr('xtc.modeDepthBlurb') },
    direct: { fields: ['span', 'distL', 'distR', 'headW'],
              title: tr('xtc.modeDirect'),
              blurb: tr('xtc.modeDirectBlurb') },
};

/// Straight-line distance to one speaker, for someone sitting centred at `depth`.
/// Pythagoras on the half-span and the depth — and the whole reason the two
/// modes exist, because these two numbers are easy to mistake for each other.
export function directFromDepth(span, depth) {
    return Math.sqrt((span / 2) * (span / 2) + depth * depth);
}

/// The perpendicular depth implied by a pair of direct distances.
export function depthFromDirect(g) {
    const pos = headPosition(g);
    return pos ? pos.y : null;
}

/// Would these figures make sense if they were DEPTHS rather than diagonals?
///
/// This is the one mistake the form invites, and it fails in a recognisable way:
/// two distances that do not reach across the span are impossible as diagonals,
/// but perfectly ordinary as a depth. Rather than only refusing, say what the
/// figures would mean read the other way, so the person can see the difference
/// instead of being told they are wrong.
export function depthReading(g) {
    if (!(g.span > 0)) return null;
    const d = (Number.isFinite(g.distL) && Number.isFinite(g.distR))
        ? (g.distL + g.distR) / 2 : NaN;
    if (!Number.isFinite(d) || d <= 0) return null;
    if (g.distL + g.distR > g.span) return null;        // a valid triangle already
    const lim = LIMITS.depth;
    if (d < lim.min || d > lim.max) return null;
    return { depth: d, direct: directFromDepth(g.span, d) };
}

// A path difference of d millimetres is a timing error of d / 343 microseconds.
// The cancellation survives while that stays inside a quarter period of the
// highest frequency being cancelled:
//     quarter period at 8 kHz = 31.2 us -> 10.7 mm
//     quarter period at 2 kHz = 125  us -> 42.9 mm
export const ASYM_FULL = 10.7;
export const ASYM_SOFT = 42.9;

/// Full angle subtended by the two speakers at the head, in degrees.
/// Law of cosines, so an off-centre chair needs no special case.
export function spanAngleDeg(g) {
    const { span, distL, distR } = g;
    if (!(span > 0 && distL > 0 && distR > 0)) return null;
    const c = (distL * distL + distR * distR - span * span) / (2 * distL * distR);
    if (!(c >= -1 && c <= 1)) return null;          // not a triangle
    return Math.acos(c) * 180 / Math.PI;
}

/// What the span angle says about the setup.
///
/// It is DESCRIPTIVE, not a grade, and that is a correction. The first version
/// graded it — narrow good, wide bad — on the received wisdom that crosstalk
/// cancellation wants a 20–30° pair and does little at 60°. What a geometry
/// gives is the conversion report's to say, measured for that geometry (`xtc.rs`,
/// `XtcReport`). Head movement is what limits it — see MOVEMENT_NOTE.
///
/// So this now only helps you check you measured the right room: a number far
/// from what you pictured means the tape went somewhere unintended.
export function angleVerdict(deg) {
    if (deg == null) return { key: 'bad', text: tr('xtc.vBad') };
    if (deg < 20)   return { key: 'info', text: tr('xtc.vNarrow') };
    if (deg <= 70)  return { key: 'info', text: tr('xtc.vNormal') };
    if (deg <= 120) return { key: 'info', text: tr('xtc.vWide') };
    return { key: 'info', text: tr('xtc.vVeryWide') };
}

/// The constraint that measurement does support, stated once so both windows
/// quote the same thing. The real filter at ±47°, 150 Hz – 4.5 kHz, the gain over
/// no filter (the audit's t8), KEMAR and then the sphere where both were measured:
///
///     centred    8.6 dB
///     +20 mm     9.5 dB, 6.5 dB on the sphere (13.9 centred)
///     +50 mm     1.9 dB, worse than no filter at 41 % of the band
///
/// Since the band ends lower for a wide pair (`band_top`), worked out again from the
/// model: 8.5 dB centred on KEMAR; on the sphere 6.5 dB at +20 mm, 2.0 at +50, worse
/// than no filter at 30 % of the band. The window's rounded figures hold.
///
/// That is the real sweet spot, and it is small.
export const MOVEMENT_NOTE =
    tr('xtc.movement');

export function asymmetryMm(g) { return Math.abs(g.distL - g.distR); }

export function asymmetryVerdict(mm) {
    const us = (mm / C_AIR) * 1000;                  // mm / (m/s) -> microseconds
    if (mm <= ASYM_FULL) {
        return { key: 'good', text: tr('xtc.symmetric', { mm: mm.toFixed(0), us: us.toFixed(0) }) };
    }
    if (mm <= ASYM_SOFT) {
        return {
            key: 'marginal',
            text: tr('xtc.offSoft', { mm: mm.toFixed(0), us: us.toFixed(0) }),
        };
    }
    return {
        key: 'poor',
        text: tr('xtc.offPoor', { mm: mm.toFixed(0), us: us.toFixed(0) }),
    };
}

/// Hard validity, kept separate from advice: advice colours the readout, this
/// decides whether Save is allowed at all.
export function isGeometryValid(g) {
    for (const k of FIELDS) {
        const lim = LIMITS[k];
        const v = g[k];
        if (!Number.isFinite(v)) return { ok: false, why: tr('xtc.empty', { label: lim.label }) };
        if (v < lim.min || v > lim.max) {
            return { ok: false, why: tr('xtc.range', { label: lim.label, min: lim.min, max: lim.max }) };
        }
    }
    if (g.distL + g.distR <= g.span) {
        return {
            ok: false,
            why: tr('xtc.cannotMeet', { l: g.distL, r: g.distR, span: g.span }),
        };
    }
    if (Math.abs(g.distL - g.distR) >= g.span) {
        return { ok: false, why: tr('xtc.exceeds') };
    }
    if (spanAngleDeg(g) == null) return { ok: false, why: tr('xtc.noTriangle') };
    // The model needs a perpendicular depth to the ear plane; a head level with
    // the speakers collapses its right triangle. Mirrors XtcGeometry::is_usable.
    const pos = headPosition(g);
    if (!pos || pos.y <= 50) {
        return {
            ok: false,
            why: tr('xtc.level'),
        };
    }
    return { ok: true, why: '' };
}

/// Turn a depth-mode entry into the stored triangle. Left and right are equal by
/// construction: this mode cannot express an off-centre seat, and says so.
export function triangleFromDepth(span, depth, headW) {
    const d = directFromDepth(span, depth);
    return { span, distL: d, distR: d, headW };
}

/// Where the head sits relative to the speaker baseline, by trilateration.
/// Returns null when the numbers do not close. Shared so the plan drawing and
/// any future measurement agree on where the listener actually is.
export function headPosition(g) {
    const xL = -g.span / 2;
    const x = (g.distL * g.distL - g.distR * g.distR) / (2 * g.span);
    const ySq = g.distL * g.distL - (x - xL) * (x - xL);
    if (!(ySq > 0)) return null;
    return { x, y: Math.sqrt(ySq) };
}
