/**
 * layers.js — Layer strip component for canvas panels.
 *
 * Renders a 28 px vertical strip on the left edge of each canvas panel:
 * one row per layer with a circular color dot and eye-icon toggle.
 *
 * Keyboard shortcuts: pressing the layer's `shortcut` key (single char) toggles it.
 * Shift+click two dots selects the Δ pair for that canvas.
 *
 * Public API:
 *   createLayerStrip(container, registry, bus, viewId)
 *     container  HTMLElement — the panel container, strip is prepended
 *     registry   LAYER_REGISTRY array (see FRONTEND-CONTRACT.md §5)
 *     bus        EventTarget for dispatching an:layer:toggle events
 *     viewId     string identifying the parent view
 *
 *   Returns: { setOn(id, on), setState(id, state), destroy() }
 */

// LAYER_REGISTRY entry shape:
// { id, label, colorToken, defaultOn, shortcut, provenanceAware, axisRole }

/**
 * @param {HTMLElement}   container
 * @param {object[]}      registry
 * @param {EventTarget}   bus
 * @param {string}        viewId
 */
// What each layer toggle shows and says. The toggle carries the short name
// (a pill in the layer colour, dim when the layer is off); the tooltip says
// what the layer is.
import { t as tx } from '../i18n.js';

const LAYER_INFO = {
  // spectrum
  s_psd:      ['S',     tx('an.layer.s_psd.tip')],
  b_psd:      ['B',     tx('an.layer.b_psd.tip')],
  o_psd:      ['O',     tx('an.layer.o_psd.tip')],
  h_mag:      ['|H|',   tx('an.layer.h_mag.tip')],
  delta_bs:   ['B−S',   tx('an.layer.delta_bs.tip')],
  delta_ob:   ['O−B',   tx('an.layer.delta_ob.tip')],
  max_hold:   ['Max',   tx('an.layer.max_hold.tip')],
  sel:        ['Sel',   tx('an.layer.sel.tip')],
  ultra:      ['>24k',  tx('an.layer.ultra.tip')],
  infra:      ['<20',   tx('an.layer.infra.tip')],
  // loudness history
  lufs_s_o:   ['O 3s',  tx('an.layer.lufs_s_o.tip')],
  lufs_s_s:   ['S 3s',  tx('an.layer.lufs_s_s.tip')],
  lufs_m_o:   ['O .4s', tx('an.layer.lufs_m_o.tip')],
  lufs_m_s:   ['S .4s', tx('an.layer.lufs_m_s.tip')],
  lufs_i_line:['I',     tx('an.layer.lufs_i_line.tip')],
  lra_band_s: ['LRA S', tx('an.layer.lra_band_s.tip')],
  lra_band_o: ['LRA O', tx('an.layer.lra_band_o.tip')],
  gate_ticks: [tx('an.layer.gate_ticks.short'),  tx('an.layer.gate_ticks.tip')],
  // spectrogram
  s_spec:     ['S',     tx('an.layer.s_spec.tip')],
  b_spec:     ['B',     tx('an.layer.b_spec.tip')],
  o_spec:     ['O',     tx('an.layer.o_spec.tip')],
  ultra_tint: ['>24k',  tx('an.layer.ultra_tint.tip')],
  infra_tint: ['<20',   tx('an.layer.infra_tint.tip')],
  // waveform
  s_mip:      ['S',     tx('an.layer.s_mip.tip')],
  s_rms:      [tx('an.layer.s_rms.short'), tx('an.layer.s_rms.tip')],
  o_mip:      ['O',     tx('an.layer.o_mip.tip')],
  clips:      [tx('an.layer.clips.short'),  tx('an.layer.clips.tip')],
  overs:      [tx('an.layer.overs.short'),  tx('an.layer.overs.tip')],
  dr_blocks:  ['DR',    tx('an.layer.dr_blocks.tip')],
  gate_spans: [tx('an.layer.gate_spans.short'),  tx('an.layer.gate_spans.tip')],
  // histogram
  loud_s:     ['S',     tx('an.layer.loud_s.tip')],
  loud_b:     ['B',     tx('an.layer.loud_b.tip')],
  loud_o:     ['O',     tx('an.layer.loud_o.tip')],
  amp_hist:   ['Amp',   tx('an.layer.amp_hist.tip')],
  // stereo
  vectorscope:['Vec',   tx('an.layer.vectorscope.tip')],
  corr_meter: [tx('an.layer.corr_meter.short'),  tx('an.layer.corr_meter.tip')],
};

export function createLayerStrip(container, registry, bus, viewId) {
  const state = new Map(); // id → { on: boolean, row: HTMLElement, dot: HTMLElement, eye: HTMLElement }

  // Build the strip element
  const strip = document.createElement('div');
  strip.className = 'layer-strip';
  strip.setAttribute('role', 'group');
  strip.setAttribute('aria-label', tx('an.layers.aria'));

  let shiftFirst = null; // first shift-clicked layer id

  for (const entry of registry) {
    const on = entry.defaultOn !== false;

    const row = document.createElement('div');
    row.className  = 'layer-row';
    row.dataset.id = entry.id;

    const dot = document.createElement('button');
    dot.className = 'layer-dot';
    dot.setAttribute('aria-pressed', on ? 'true' : 'false');
    const [short, what] = LAYER_INFO[entry.id] || [entry.label, entry.label];
    dot.setAttribute('aria-label', tx('an.layers.layer', { label: entry.label }));
    const key = entry.shortcut ? tx('an.layers.key', { key: entry.shortcut.toUpperCase() }) : '';
    dot.setAttribute('data-tip', tx('an.layers.tip', { what, key }));
    dot.style.setProperty('--layer-color', `var(${entry.colorToken})`);
    if (!on) dot.classList.add('layer-dot--off');

    dot.textContent = short;

    if (entry.provenanceAware) {
      dot.classList.add('layer-dot--prov-aware');
    }

    dot.addEventListener('click', (ev) => {
      if (ev.shiftKey) {
        // Δ pair selection
        if (shiftFirst === null) {
          shiftFirst = entry.id;
          dot.classList.add('layer-dot--shift-sel');
        } else if (shiftFirst !== entry.id) {
          bus.dispatchEvent(new CustomEvent('an:layer:toggle', {
            detail: { layerId: shiftFirst, pairedWith: entry.id, viewId, delta: true },
          }));
          // clear selection
          const prev = strip.querySelector('.layer-dot--shift-sel');
          if (prev) prev.classList.remove('layer-dot--shift-sel');
          shiftFirst = null;
        }
        return;
      }
      // Normal toggle
      shiftFirst = null;
      const prev = strip.querySelector('.layer-dot--shift-sel');
      if (prev) prev.classList.remove('layer-dot--shift-sel');

      const cur = state.get(entry.id);
      const newOn = !cur.on;
      _applyOn(entry.id, newOn);
      bus.dispatchEvent(new CustomEvent('an:layer:toggle', {
        detail: { layerId: entry.id, on: newOn, viewId },
      }));
    });

    row.appendChild(dot);
    strip.appendChild(row);
    state.set(entry.id, { on, row, dot, entry });
  }

  // Keyboard shortcuts — registered on the document while the strip is alive.
  // Only the strip of the graph shown answers (every graph has a strip, and
  // several use the same keys: 1 and 3, c, p...), and the key is matched by
  // its place, so a Russian layout or Caps Lock does not change it.
  // A digit is its key in the row or on the keypad.
  const codesOf = (k) => (/^[0-9]$/.test(k) ? [`Digit${k}`, `Numpad${k}`] : [`Key${k.toUpperCase()}`]);
  function _onKeyDown(ev) {
    if (ev.target.tagName === 'INPUT' || ev.target.tagName === 'TEXTAREA' || ev.target.tagName === 'SELECT') return;
    if (ev.ctrlKey || ev.altKey || ev.metaKey) return;
    if (strip.offsetParent === null) return;   // another graph's tab is up
    for (const entry of registry) {
      if (entry.shortcut && codesOf(entry.shortcut).includes(ev.code)) {
        ev.preventDefault();
        const cur = state.get(entry.id);
        const newOn = !cur.on;
        _applyOn(entry.id, newOn);
        bus.dispatchEvent(new CustomEvent('an:layer:toggle', {
          detail: { layerId: entry.id, on: newOn, viewId, keyboard: true },
        }));
        return;
      }
    }
  }
  document.addEventListener('keydown', _onKeyDown);

  function _applyOn(id, on) {
    const s = state.get(id);
    if (!s) return;
    s.on = on;
    s.dot.setAttribute('aria-pressed', on ? 'true' : 'false');
    // The pill stays; layer-dot--off dims it.
    if (on) {
      s.dot.classList.remove('layer-dot--off');
    } else {
      s.dot.classList.add('layer-dot--off');
    }
  }

  // Insert strip before the canvas content in container
  // (expects container to be the panel wrapper with position:relative)
  container.prepend(strip);

  return {
    /** Programmatically set a layer on/off (does not fire bus event). */
    setOn(id, on) {
      _applyOn(id, on);
    },
    /**
     * Set additional visual state (e.g. HP_PENDING amber border on a prov-aware dot).
     * @param {string} id
     * @param {'normal'|'hp-pending'} s
     */
    setState(id, s) {
      const e = state.get(id);
      if (!e) return;
      if (e.entry.provenanceAware) {
        if (s === 'hp-pending') {
          e.dot.classList.add('layer-dot--hp');
        } else {
          e.dot.classList.remove('layer-dot--hp');
        }
      }
    },
    destroy() {
      document.removeEventListener('keydown', _onKeyDown);
      strip.remove();
    },
  };
}
