/**
 * format.js — Display formatting helpers for the analyzer window.
 *
 * Provides time formatting, Hz formatting, and metric row label strings.
 * These are pure functions with no side effects.
 */

import { t as tx } from '../i18n.js';

/**
 * Format a duration in seconds as m:ss.d (one decimal second).
 * e.g. 288.6 → "4:48.6"
 * @param {number} s  Seconds (may be fractional)
 * @returns {string}
 */
export function formatTime(s) {
  if (!isFinite(s) || s < 0) return '--:--';
  const m   = Math.floor(s / 60);
  const sec = s - m * 60;
  return `${m}:${sec < 10 ? '0' : ''}${sec.toFixed(1)}`;
}

/**
 * Format a duration in seconds as m:ss (integer seconds, no decimal).
 * @param {number} s
 * @returns {string}
 */
export function formatTimeInt(s) {
  if (!isFinite(s) || s < 0) return '--:--';
  const tot = Math.round(s);
  const m   = Math.floor(tot / 60);
  const sec = tot % 60;
  return `${m}:${sec < 10 ? '0' : ''}${sec}`;
}

/**
 * Format a frequency value for display.
 * < 1000 Hz → "123 Hz", >= 1000 Hz → "12.3 kHz"
 * @param {number} hz
 * @returns {string}
 */
export function formatHz(hz) {
  if (!isFinite(hz)) return '--';
  if (hz < 1000) return `${hz.toFixed(0)} Hz`;
  return `${(hz / 1000).toFixed(hz < 10000 ? 2 : 1)} kHz`;
}

/**
 * Display name for each metric (used in the row label column).
 * Indexed by METRIC_ID.
 * @type {string[]}
 */
export const METRIC_LABEL = [
  'LUFS-I',           // 0
  tx('an.metric.1'),    // 1
  tx('an.metric.2'),    // 2
  'LRA',              // 3
  'TP (BS.1770)',     // 4
  tx('an.metric.5'),   // 5
  'SP',               // 6
  tx('an.metric.7'),            // 7
  tx('an.metric.8'),       // 8
  tx('an.metric.9'),      // 9
  tx('an.metric.10'),    // 10
  tx('an.metric.11'),  // 11
  tx('an.metric.12'),     // 12
  tx('an.metric.13'),  // 13
  tx('an.metric.14'),  // 14
  tx('an.metric.15'),// 15
  tx('an.metric.16'),        // 16
  tx('an.metric.17'),  // 17
  tx('an.metric.18'),   // 18
  tx('an.metric.19'), // 19
  tx('an.metric.20'),   // 20
  tx('an.metric.21'),    // 21
  'PLR',              // 22
  tx('an.metric.23'),     // 23
  tx('an.metric.24'),   // 24
  tx('an.metric.25'),         // 25
];

/**
 * Tooltip texts for metric row labels (maps METRIC_ID to text).
 * User-visible texts.
 * @type {string[]}
 */
export const METRIC_TOOLTIP = [
  // 0 LUFS_I
  tx('an.mtip.0'),
  // 1 LUFS_S_LIVE
  tx('an.mtip.1'),
  // 2 LUFS_M_LIVE
  tx('an.mtip.2'),
  // 3 LRA
  tx('an.mtip.3'),
  // 4 TP_EBUR
  tx('an.mtip.4'),
  // 5 TP_ENGINE
  tx('an.mtip.5'),
  // 6 SP
  tx('an.mtip.6'),
  // 7 PEAK_AT
  tx('an.mtip.7'),
  // 8 DR
  tx('an.mtip.8'),
  // 9 RMS
  tx('an.mtip.9'),
  // 10 RMS_TOP20
  tx('an.mtip.10'),
  // 11 GAIN_18LUFS
  tx('an.mtip.11'),
  // 12 CLIPS_GE2
  tx('an.mtip.12'),
  // 13 CLIPS_GE17
  tx('an.mtip.13'),
  // 14 CLIPS_OUT_X1
  tx('an.mtip.14'),
  // 15 TP_OVER0_EVENTS
  tx('an.mtip.15'),
  // 16 DC_OFFSET
  tx('an.mtip.16'),
  // 17 ULTRA_PEAK
  tx('an.mtip.17'),
  // 18 ULTRA_RMS
  tx('an.mtip.18'),
  // 19 ULTRA_EVENTS
  tx('an.mtip.19'),
  // 20 INFRA_RMS
  tx('an.mtip.20'),
  // 21 SUB_REMOVED
  tx('an.mtip.21'),
  // 22 PLR
  tx('an.mtip.22'),
  // 23 STEREO_CORR
  tx('an.mtip.23'),
  // 24 EFF_BW
  tx('an.mtip.24'),
  // 25 COVERAGE_O
  tx('an.mtip.25'),
];

/**
 * Which taps are valid for each metric.
 * Each element is a bitmask: bit 0 = S, bit 1 = B, bit 2 = O.
 * @type {number[]}
 */
export const METRIC_TAPS = [
  0b111, // 0  LUFS_I         S B O
  0b111, // 1  LUFS_S_LIVE    S B O
  0b111, // 2  LUFS_M_LIVE    S B O
  0b111, // 3  LRA            S B O
  0b111, // 4  TP_EBUR        S B O
  0b111, // 5  TP_ENGINE      S B O
  0b111, // 6  SP             S B O
  0b111, // 7  PEAK_AT        S B O
  0b111, // 8  DR             S B O
  0b111, // 9  RMS            S B O
  0b111, // 10 RMS_TOP20      S B O
  0b111, // 11 GAIN_18LUFS    S B O
  0b011, // 12 CLIPS_GE2      S B (source clips; O has CLIPS_OUT_X1)
  0b011, // 13 CLIPS_GE17     S B
  0b100, // 14 CLIPS_OUT_X1   O
  0b100, // 15 TP_OVER0       O
  0b011, // 16 DC_OFFSET      S B
  0b111, // 17 ULTRA_PEAK     S B O
  0b111, // 18 ULTRA_RMS      S B O
  0b100, // 19 ULTRA_EVENTS   O
  0b111, // 20 INFRA_RMS      S B O
  0b010, // 21 SUB_REMOVED    B
  0b111, // 22 PLR            S B O
  0b111, // 23 STEREO_CORR    S B O
  0b111, // 24 EFF_BW         S B O
  0b100, // 25 COVERAGE_O     O: the O pass's progress (not a table row)
];

/**
 * Log-frequency axis helpers.
 */

/**
 * Map normalized x in [0,1] to Hz on a log scale between f0 and f1.
 * @param {number} x  Normalized position in [0,1]
 * @param {number} f0  Low bound Hz
 * @param {number} f1  High bound Hz
 * @returns {number}
 */
export function logFreqFromNorm(x, f0, f1) {
  return f0 * Math.pow(f1 / f0, x);
}

/**
 * Map Hz to normalized x in [0,1] on a log scale between f0 and f1.
 * @param {number} hz
 * @param {number} f0
 * @param {number} f1
 * @returns {number}
 */
export function normFromLogFreq(hz, f0, f1) {
  return Math.log(hz / f0) / Math.log(f1 / f0);
}

/**
 * Generate log-frequency axis tick marks for [f0, f1].
 * @param {number} f0
 * @param {number} f1
 * @param {number} [maxTicks=12]
 * @returns {{hz: number, label: string}[]}
 */
export function logFreqTicks(f0, f1, maxTicks = 12) {
  const decades = [1, 2, 5, 10, 20, 50, 100, 200, 500, 1000, 2000, 5000, 10000, 20000, 50000, 100000];
  const result = [];
  for (const hz of decades) {
    if (hz >= f0 && hz <= f1) {
      const label = hz < 1000 ? `${hz}` : `${hz / 1000}k`;
      result.push({ hz, label });
      if (result.length >= maxTicks) break;
    }
  }
  return result;
}

/**
 * Generate dB axis tick values for a linear dB axis.
 * @param {number} floor   dBFS floor (negative)
 * @param {number} range   Total range in dB (positive)
 * @param {number} [maxTicks=10]
 * @returns {number[]}
 */
export function dbAxisTicks(floor, range, maxTicks = 10) {
  const candidates = [1, 2, 3, 5, 6, 10, 12, 20, 24, 30, 40, 60, 100];
  let step = 10;
  for (const c of candidates) {
    if (range / c <= maxTicks) { step = c; break; }
  }
  const ticks = [];
  const top   = floor + range;
  let   v     = Math.ceil(floor / step) * step;
  while (v <= top) {
    ticks.push(v);
    v += step;
  }
  return ticks;
}

/**
 * Set up a canvas for DPR-correct rendering.
 * Call on every resize; then call ctx.scale(scale, scale) after.
 * @param {HTMLCanvasElement} canvas
 * @returns {{ scale: number }}
 */
export function setupCanvas(canvas) {
  const dpr = window.devicePixelRatio || 1;
  const w   = canvas.clientWidth;
  const h   = canvas.clientHeight;
  canvas.width  = Math.round(w * dpr);
  canvas.height = Math.round(h * dpr);
  canvas.style.width  = w + 'px';
  canvas.style.height = h + 'px';
  const ctx = canvas.getContext('2d');
  if (ctx) ctx.scale(dpr, dpr);
  return { scale: dpr };
}
