// The faint pictures behind two units of the rack (dsprack.js), in the unit's
// own hue: Original Ambience has air, a soft haze with specks in it, and Cue
// Consistency a stage, columns on a floor that stand further apart towards the
// sides, as in its own window. Static SVG, a 440 × 40 row; dsprack.css says
// how strong they are and fades them out under the words.

/// The specks: x, y, radius, opacity.
const SPECKS = [
    [165, 34.3, 0.8, 0.4], [358.3, 21.1, 0.8, 0.7], [365.1, 21.5, 1.2, 0.6], [381.4, 11.2, 0.9, 0.6], [350, 4.8, 1.2, 0.5], [409.4, 30.5, 0.6, 0.5],
    [409.6, 26.4, 1.1, 0.6], [406.7, 33.9, 0.9, 0.4], [386.9, 14.3, 0.7, 0.4], [278.5, 13, 1.4, 0.6], [358.3, 32.8, 0.6, 0.4], [313.6, 20.3, 0.9, 0.4],
    [405.9, 4.9, 0.9, 0.4], [341.1, 34.4, 1, 0.3], [272.5, 12.6, 0.9, 0.5], [253.1, 21.1, 1.1, 0.4], [405.2, 18.6, 1.4, 0.6], [333.1, 20.6, 1, 0.6],
    [414, 16.5, 1.2, 0.4], [320.5, 14.9, 0.8, 0.5], [375.6, 32.8, 0.6, 0.7], [185.6, 16.8, 0.7, 0.3], [429, 10.5, 1.1, 0.3], [286.1, 23.2, 0.6, 0.8],
    [399.4, 33.3, 1.4, 0.7], [366.7, 12.4, 0.5, 0.4], [185.2, 3.1, 1.1, 0.4], [361.4, 19.6, 1.2, 0.4], [398.8, 11, 0.9, 0.7], [196.4, 19.6, 0.5, 0.8],
    [333.8, 34.4, 0.5, 0.7], [214.9, 35.9, 1.1, 0.6], [235.6, 10.6, 0.7, 0.6], [178.9, 29.2, 1.2, 0.6], [297, 4.1, 0.6, 0.8], [199.7, 26.4, 1.4, 0.3],
    [399, 32.3, 1.5, 0.8], [367.7, 17.3, 0.7, 0.7], [398.8, 16.5, 0.7, 0.5], [400.1, 22, 0.9, 0.6], [359.7, 14.4, 1.2, 0.5], [217.6, 13.6, 1.5, 0.8],
    [332.6, 32.7, 1.4, 0.4], [336, 7.6, 1, 0.6], [369.4, 35.2, 1, 0.4], [283.4, 8.6, 1.2, 0.5],
];
/// The columns: how far from the middle, how tall on the left and right, opacity.
/// The tallest ends well under the row's top edge, and the drawing is fitted
/// whole (`meet`), so none touches it in either window (Anton 1.01.2027).
const COLUMNS = [
    [4, 25, 21, .75], [13, 21, 23, .64], [25, 23, 17, .56], [39, 17, 19, .47],
    [56, 19, 13, .39], [76, 13, 14, .3], [99, 14, 8, .22], [124, 8, 11, .15],
];
const MID = 275.5, FLOOR = 33;

const svg = (fit, inner) => `<svg class="tx" viewBox="0 0 440 40" preserveAspectRatio="${fit}" aria-hidden="true">${inner}</svg>`;

export const airTexture = () => svg('xMidYMid slice',
    '<defs><radialGradient id="ambHaze"><stop offset="0" stop-color="currentColor" stop-opacity=".34"/>'
    + '<stop offset="1" stop-color="currentColor" stop-opacity="0"/></radialGradient></defs>'
    + '<ellipse cx="235" cy="30" rx="80" ry="26" fill="url(#ambHaze)"/><ellipse cx="345" cy="10" rx="95" ry="26" fill="url(#ambHaze)"/>'
    + `<g fill="currentColor">${SPECKS.map(([x, y, r, o]) => `<circle cx="${x}" cy="${y}" r="${r}" opacity="${o}"/>`).join('')}</g>`);

export const stageTexture = () => svg('xMidYMax meet',
    '<g fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round">'
    + COLUMNS.map(([d, left, right, o]) => [[-d, left], [d, right]].map(([x, tall]) =>
        `<path d="M${MID + x} ${FLOOR}v${-tall}" opacity="${o}"/>`
        + `<path d="M${MID + x} ${FLOOR}L${(MID + x * 1.35).toFixed(1)} 40" opacity="${(o / 2).toFixed(2)}"/>`).join('')).join('')
    + '</g>');
