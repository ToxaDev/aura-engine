// The Soundstage slide's live window: the app's own Library window, opened
// on its Soundstage page, over a silent player of its own (demo/sim.js). The
// track that plays is the demo's one taken apart by the engine (its measures
// in demo/data/stage-*.json): its instruments can be moved, the styles and
// sliders tried. The window keeps the app's landscape size and is scaled
// into the slide; the page that holds it says when it is seen.
import { createSim, createLibrary } from './sim.js?v=220-5';

const V = 'v=220-1';
const W = 1680, H = 1050;                      // the window, in its own pixels
const LIB_DATA = 'demo/remote/remote/';        // the invented library (as the first slide's demo)
const frame = document.getElementById('win');
const sayEl = document.getElementById('say');
let sim = null, seen = false, sayT = 0, stageId = null;

function fit() {
  const k = Math.min(innerWidth / W, innerHeight / H);
  Object.assign(frame.style, { width: W + 'px', height: H + 'px',
    left: ((innerWidth - W * k) / 2).toFixed(1) + 'px', top: ((innerHeight - H * k) / 2).toFixed(1) + 'px',
    transform: `scale(${k.toFixed(4)})` });
}
addEventListener('resize', fit);
fit();

function say(text) {
  sayEl.textContent = text; sayEl.classList.add('on');
  clearTimeout(sayT); sayT = setTimeout(() => sayEl.classList.remove('on'), 2400);
}
const tell = msg => { try { parent.postMessage({ auraStage: msg }, location.origin); } catch (_) { /* alone */ } };
const visible = () => seen && !document.hidden;
const setSeen = v => { seen = v; sim?.setVisible(visible()); };

// the slide says whether it is shown; alone in a tab it always is
addEventListener('message', e => {
  if (e.origin === location.origin && e.data && typeof e.data.auraStageSeen === 'boolean') setSeen(e.data.auraStageSeen);
});
if (parent === window) seen = true;
document.addEventListener('visibilitychange', () => sim?.setVisible(visible()));
// a hand on the window: the slides stop turning by themselves
for (const ev of ['pointerdown', 'wheel', 'keydown']) addEventListener(ev, () => tell('touched'), { capture: true, passive: true });

function makeSim(tracks) {
  let lib = null, entries = null;
  if (tracks) {
    lib = createLibrary(tracks, new URL(LIB_DATA + 'covers/', document.baseURI).href);
    // the same list the first slide's demo starts with (the two share the page's settings)
    const first = lib.invoke('lib_albums', {})[0];
    entries = lib.invoke('lib_album', { id: first.id }).list.map(t => ({ path: t.path, name: t.path.split('\\').pop(), convs: [] }));
  }
  sim = createSim({ tracks, entries, lib });
  // the first track of the list short enough for the measures is the one taken apart
  for (const e of entries || []) if ((stageId = sim.pinStage(e.path))) break;
  stageId = stageId || sim.idOfSlug(sim.stageSlug);
  // the track taken apart plays over and over: the page never leaves it
  const invoke = sim.invoke;
  sim.invoke = (cmd, a) => {
    const r = invoke(cmd, cmd === 'player_set_repeat' ? { ...a, mode: 'one' } : a);
    if (cmd === 'soundstage_status' || cmd === 'soundstage_open') r.then(st => { if (st && st.stage === 'ready') liven(st.path); }, () => {});
    return r;
  };
  sim.host = {
    say, glow() {}, front() {}, touched() { tell('touched'); },
    broken() { if (!frame.dataset.reloaded) { frame.dataset.reloaded = '1'; frame.src = frame.src; } },
    tool(id) { try { frame.contentWindow.__demoTool?.(id === 'analyzer-live' ? 'analyzer' : id); } catch (_) { /* not up */ } },
    mode() { say('The compact window is on the first slide'); },
  };
  window.__auraSim = sim;
  sim.setVisible(visible());
}

// Every track taken apart opens as a band on a stage, as the first one does: the Live
// style, the track through its scene (once a track: what the visitor sets then stays).
const livened = new Set();
function liven(path) {
  if (!path || livened.has(path)) return;
  livened.add(path);
  setTimeout(() => {
    const doc = frame.contentDocument;
    const live = doc && doc.querySelector('.ml-ss .ss-styles [data-style="live"]');
    if (!live) { livened.delete(path); return; }
    if (!live.classList.contains('on')) live.click();
    const sw = doc.querySelector('.ml-ss .ss-switch input');
    if (sw && !sw.checked) sw.click();
  }, 120);
}

const frames = n =>new Promise(r => { const f = () => (--n <= 0 ? r() : requestAnimationFrame(f)); requestAnimationFrame(f); });
async function opened() {
  try { await frame.contentDocument?.fonts?.ready; } catch (_) { /* none */ }
  await sim.invoke('player_set_repeat', { mode: 'one' });
  if (stageId) await sim.invoke('player_play', { id: stageId });
  // the Soundstage section of the window's side
  for (let i = 0; i < 40; i++) {
    let ok = false;
    try { ok = await frame.contentWindow.__demoTool?.('soundstage'); } catch (_) { /* not yet */ }
    if (ok) break;
    await new Promise(r => setTimeout(r, 150));
  }
  // it opens as a band on a stage: the Live style, the track through its scene
  const doc = frame.contentDocument;
  for (let i = 0; i < 40; i++) {
    const live = doc.querySelector('.ml-ss .ss-styles [data-style="live"]');
    if (live) {
      live.click();
      const sw = doc.querySelector('.ml-ss .ss-switch input');
      if (sw && !sw.checked) sw.click();
      break;
    }
    await new Promise(r => setTimeout(r, 150));
  }
  // the stage drawn: in it comes
  await new Promise(r => setTimeout(r, 700));
  await Promise.race([frames(2), new Promise(r => setTimeout(r, 400))]);
  frame.classList.add('on');
  tell('ready');
}

fetch(LIB_DATA + 'demo-lib.json').then(r => (r.ok ? r.json() : Promise.reject(new Error(r.status))))
  .then(makeSim, () => makeSim(null))
  .then(() => {
    frame.addEventListener('load', opened, { once: true });
    frame.src = 'demo/app220/index.html?lib&' + V;
  });
