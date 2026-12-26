// The Discovery and Organizer slides' live window: the app's own Library
// window (demo/app230), opened on one of its pages, over the silent player
// of the demo (demo/sim.js) and a library of its own. ?tool=discovery opens
// Discovery: the open catalogues' answers are the demo's own, kept with the
// site (demo/data/disc230.json), and a download from Soulseek is played out
// here, then the track is in the library and plays. ?tool=organizer opens
// the Organizer over a folder of badly named files (demo/org-sim.js): it
// listens, looks up, plans, moves and undoes, all in this page.
import { createSim, createLibrary } from './sim.js?v=247-1';
import { createOrganizer } from './org-sim.js?v=247-1';

const V = 'v=247-1';
const Q = new URLSearchParams(location.search);
const TOOL = Q.get('tool') === 'organizer' ? 'organizer' : 'discovery';
const REC = Q.has('rec');                       // recording the catalogues' answers (site upkeep only)
const LIB_DATA = 'demo/remote/remote/';          // the invented library (as the first slide's demo)
const NET_DATA = 'demo/data/disc230.json';
const ROOT = 'M:\\Music';
const frame = document.getElementById('win');
const sayEl = document.getElementById('say');
let sim = null, seen = true, sayT = 0;

// The window keeps the app's landscape size and is scaled into the slide
// (on a phone too: the Library window has no narrower look).
let W = 1680, H = 1050;
function fit() {
  W = 1680; H = 1050;
  if (Q.get('w')) { W = +Q.get('w'); H = +Q.get('h') || H; }     // a window of a given size (the site's pictures)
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
const tell = msg => { try { parent.postMessage({ auraLib: msg, tool: TOOL }, location.origin); } catch (_) { /* alone */ } };
const visible = () => seen && !document.hidden;
addEventListener('message', e => {
  if (e.origin === location.origin && e.data && typeof e.data.auraLibSeen === 'boolean') { seen = e.data.auraLibSeen; sim?.setVisible(visible()); }
});
document.addEventListener('visibilitychange', () => sim?.setVisible(visible()));
for (const ev of ['pointerdown', 'wheel', 'keydown']) addEventListener(ev, () => tell('touched'), { capture: true, passive: true });

// ── a small hash, for the demo's choices that must stay the same ────────
const hash = s => { let h = 2166136261; for (const c of String(s)) { h ^= c.codePointAt(0); h = Math.imul(h, 16777619); } return h >>> 0; };
const hex = s => hash(s).toString(16).padStart(8, '0') + hash(s + '#').toString(16).padStart(8, '0');

// A cover the demo draws for a catalogue's release or a track fetched: two
// colours and a soft light, the same for the same address.
const arts = new Map();
function art(key) {
  if (arts.has(key)) return arts.get(key);
  const h = hash(key), a = h % 360, b = (a + 40 + (h >> 9) % 140) % 360, x = 20 + (h >> 3) % 60, y = 20 + (h >> 13) % 60;
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="1">`
    + `<stop offset="0" stop-color="hsl(${a},55%,38%)"/><stop offset="1" stop-color="hsl(${b},60%,16%)"/></linearGradient>`
    + `<radialGradient id="r" cx="${x}%" cy="${y}%" r="55%"><stop offset="0" stop-color="hsla(${(a + 180) % 360},80%,75%,.55)"/>`
    + `<stop offset="1" stop-color="hsla(0,0%,0%,0)"/></radialGradient></defs><rect width="100" height="100" fill="url(#g)"/>`
    + `<rect width="100" height="100" fill="url(#r)"/><circle cx="${100 - x}" cy="${100 - y}" r="${8 + h % 14}" fill="none" stroke="hsla(0,0%,100%,.18)" stroke-width="1.5"/></svg>`;
  const v = 'data:image/svg+xml,' + encodeURIComponent(svg);
  arts.set(key, v);
  return v;
}

// ── the library: the invented albums, Modern Talking's hits (the demo's
// own player plays them, as on the first slide) and what Discovery fetches
const MT = [
  ["You're My Heart, You're My Soul", 199], ['30th Anniversary Megamix', 2107], ['Lonely Tears In Chinatown', 211],
  ['Princess Of The Night', 234], ['Diamonds Never Made A Lady', 245],
];
const MT_ID = 'c0ffee2015a11e5d';
const mtTracks = MT.map(([title, s], i) => ({
  path: `${ROOT}\\Modern Talking\\2015 - Special Hit Edition\\${String(i + 1).padStart(2, '0')}. ${title}.flac`,
  added: 1796000000 + i, title, artist: 'Modern Talking', album: 'Special Hit Edition', albumArtist: 'Modern Talking',
  composer: 'Dieter Bohlen', genre: 'Pop', year: '2015', trackNo: i + 1, discNo: 0, durationS: s, sampleRate: 44100, bits: 16,
  channels: 2, dsd: '', art: true, albumId: MT_ID,
}));
let owned = [];
const extraAlbums = new Set([MT_ID]);
let coverBase = '';
function library() {
  const l = createLibrary(owned, coverBase);
  const inner = l.invoke.bind(l);
  const fix = v => {
    if (Array.isArray(v)) return v.map(fix);
    if (v && typeof v === 'object') {
      const o = {};
      for (const [k, x] of Object.entries(v)) o[k] = fix(x);
      if (typeof o.cover === 'string' && o.id && extraAlbums.has(o.id)) o.cover = art('album:' + o.id);
      else if (typeof o.cover === 'string') for (const id of extraAlbums) if (o.cover.endsWith(id + '.jpg')) o.cover = art('album:' + id);
      return o;
    }
    return v;
  };
  l.invoke = (cmd, a = {}) => {
    switch (cmd) {
      case 'lib_roots': return [ROOT];
      case 'lib_status': return { ...inner(cmd, a), roots: [ROOT] };
      case 'lib_top': return { period: a.period || 'all', tracks: [], albums: [], artists: [] };
      case 'lib_mixes': return {};
      case 'lib_recent': return { tracks: owned.slice().sort((x, y) => y.added - x.added).slice(0, 40)
        .map(t => ({ path: t.path, title: t.title, artist: t.artist, album: t.album, trackNo: t.trackNo, discNo: t.discNo,
          durationS: t.durationS, tag: `${t.bits}/${t.sampleRate / 1000}`, hiRes: t.bits > 16, added: t.added })) };
      default: {
        if (/^lib_org_/.test(cmd) && org) return org.invoke(cmd, a);
        return fix(inner(cmd, a));
      }
    }
  };
  // the album a track is on, with the cover the window shows
  const albumOf = l.albumOf;
  l.albumOf = path => {
    const a = albumOf(path);
    return a && extraAlbums.has(a.id) ? { ...a, json: { ...a.json, cover: art('album:' + a.id) } } : a;
  };
  return l;
}
let org = null;

// ── the catalogues' answers ──────────────────────────────────────────────
let net = null;
const keyOf = (url, init) => url + (init && init.body ? '\n' + init.body : '');
const pause = ms => new Promise(r => setTimeout(r, ms));
async function answer(url, init) {
  if (REC) {
    // recording: the real catalogue (the recorder's browser lets it through)
    const r = await fetch(url, init);
    return { status: r.status, body: await r.text() };
  }
  net = net || fetch(NET_DATA + '?' + V).then(r => (r.ok ? r.json() : {}), () => ({}));
  const all = await net;
  const hit = all[keyOf(url, init)];
  await pause(120 + (hash(url) % 260));          // a catalogue takes a moment
  if (hit) return { status: hit.s, body: hit.b };
  // not kept: the catalogue has nothing more in the demo
  return { status: 404, body: '{"error":"Not in this demo"}' };
}

// ── Soulseek, played out: found, a copy from a peer, the file in the library
const QUALITIES = [['FLAC 16/44.1', 16, 44100, 1], ['FLAC 24/44.1', 24, 44100, 1.5], ['FLAC 24/96', 24, 96000, 3.3], ['FLAC 16/44.1', 16, 44100, 1]];
const jobs = new Map();
let jobSeq = 0;
function courier(cmd, a) {
  const info = { installed: true, signedIn: true, username: 'demo-listener', downloadsDir: null };
  switch (cmd) {
    case 'courier_info': case 'courier_init': case 'courier_sign_in': return info;
    case 'courier_sign_out': say('This function works in the full app'); return info;
    case 'courier_set_downloads_dir': case 'courier_set_shared': return info;
    case 'courier_fetch': {
      const q = String(a.query || '');
      const [quality, bits, rate, k] = QUALITIES[hash(q) % QUALITIES.length];
      const durationS = 180 + hash(q + 'd') % 120;
      const size = Math.round(durationS * rate * bits * 2 / 8 * 0.58 * (k > 1 ? 1.02 : 1));
      const id = 'demo-' + (++jobSeq);
      jobs.set(id, { q, quality, bits, rate, size, durationS, done: false, cancelled: false });
      return { status: 'Started', id, quality, size, found: 3 + hash(q + 'f') % 19 };
    }
    case 'courier_cancel': { const j = jobs.get(a.id); if (j) j.cancelled = true; return null; }
    case 'courier_wait': return wait(a.id);
    default: return null;
  }
}
async function wait(id) {
  const j = jobs.get(id);
  if (!j) return { state: 'Failed', error: 'Not in this demo' };
  const total = 5200 + hash(j.q) % 3800, t0 = performance.now();
  await pause(700);                                         // the peer answers
  for (;;) {
    if (j.cancelled) return { state: 'Failed', error: 'Cancelled' };
    const f = Math.min(1, (performance.now() - t0 - 700) / total);
    sim.emit('courier-progress', { id, state: 'InProgress', percent: Math.round(f * 100), speed: Math.round(j.size / (total / 1000) * (0.85 + Math.random() * 0.3)) });
    if (f >= 1) break;
    await pause(220);
  }
  sim.emit('courier-progress', { id, state: 'Succeeded', percent: 100, speed: 0 });
  j.done = true;
  return { state: 'Succeeded', path: `C:\\Users\\demo\\Downloads\\soulseek\\${j.q}.flac` };
}
function importTrack(ask) {
  const j = [...jobs.values()].find(x => x.done && !x.taken && ask.audioPath.includes(x.q)) || { bits: 16, rate: 44100, durationS: 210 };
  j.taken = true;
  const safe = s => String(s || '').replace(/[\\/:*?"<>|]/g, '_').trim();
  const albumId = hex(`${ask.artist}|${ask.album}`);
  const file = `${ask.track ? String(ask.track).padStart(2, '0') + '. ' : ''}${safe(ask.title)}.${ask.ext || 'flac'}`;
  const path = `${ask.root || ROOT}\\${safe(ask.artist)}\\${safe(ask.album)}\\${file}`;
  if (owned.some(t => t.path === path)) return { path, existed: true };
  const t = { path, added: Math.floor(Date.now() / 1000), title: ask.title, artist: ask.artist, album: ask.album || 'Singles',
    albumArtist: ask.artist, composer: '', genre: '', year: '', trackNo: Number(ask.track) || 0, discNo: 0, durationS: j.durationS,
    sampleRate: j.rate, bits: j.bits, channels: 2, dsd: '', art: true, albumId };
  extraAlbums.add(albumId);
  owned = [...owned, t];
  sim.addTrack(t);
  sim.lib = library();
  return { path, existed: false };
}

function makeSim(tracks) {
  coverBase = new URL(LIB_DATA + 'covers/', document.baseURI).href;
  owned = [...mtTracks, ...(tracks || [])];
  // the player knows every track of the library (and those fetched later)
  sim = createSim({ tracks: owned, entries: mtTracks.map(t => ({ path: t.path, name: t.path.split('\\').pop(), convs: [] })), lib: null });
  sim.lib = library();
  if (TOOL === 'organizer') org = createOrganizer({ root: ROOT, emit: (n, p) => sim.emit(n, p), art });
  sim.net = answer;
  sim.art = url => art(url);
  const invoke = sim.invoke;
  sim.invoke = async (cmd, a = {}) => {
    if (/^courier_/.test(cmd)) return courier(cmd, a);
    if (cmd === 'lib_import_track') return importTrack(a.ask || {});
    // the open catalogues, asked through the app: the demo's own answers
    if (cmd === 'brainz_fetch') {
      const ask = a.ask || {};
      // Apple's charts are not in the demo: the page falls back to
      // ListenBrainz's, at once
      if (!/^https:\/\/([a-z.]*\.)?(musicbrainz\.org|listenbrainz\.org)\//.test(ask.url || '')) return { status: 404, body: '' };
      return answer(ask.url, ask.body == null ? undefined : { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: ask.body });
    }
    if (cmd === 'brainz_token_get') return { set: false };
    if (cmd === 'lib_call' && /^lib_org_/.test(a.cmd || '') && org) return org.invoke(a.cmd, a.args || {});
    return invoke(cmd, a);
  };
  sim.host = {
    say, glow() {}, front() {}, touched() { tell('touched'); },
    broken() { if (!frame.dataset.reloaded) { frame.dataset.reloaded = '1'; frame.src = frame.src; } },
    tool(id) { try { frame.contentWindow.__demoTool?.(id); } catch (_) { /* not up */ } },
    mode() { say('The compact window is on the first slide'); },
  };
  window.__auraSim = sim;
  sim.setVisible(visible());
}

const frames = n => new Promise(r => { const f = () => (--n <= 0 ? r() : requestAnimationFrame(f)); requestAnimationFrame(f); });
async function opened() {
  try { await frame.contentDocument?.fonts?.ready; } catch (_) { /* none */ }
  // the demo's own questions are answered yes here (move, undo, fetch):
  // nothing real is touched
  try { frame.contentWindow.confirm = () => true; } catch (_) { /* not up */ }
  for (let i = 0; i < 40; i++) {
    let ok = false;
    try { ok = await frame.contentWindow.__demoTool?.(TOOL); } catch (_) { /* not yet */ }
    if (ok) break;
    await pause(150);
  }
  await pause(500);
  await Promise.race([frames(2), pause(400)]);
  frame.classList.add('on');
  tell('ready');
}

// what the pages keep in the browser between visits is the demo's own: a
// Discovery cache of an earlier visit, the Organizer's last choices
for (const k of Object.keys(localStorage)) if (/^auraDiscover|^auraOrg|^auraFetchQueue/.test(k)) localStorage.removeItem(k);

fetch(LIB_DATA + 'demo-lib.json').then(r => (r.ok ? r.json() : Promise.reject(new Error(r.status))))
  .then(makeSim, () => makeSim(null))
  .then(() => {
    frame.addEventListener('load', opened, { once: true });
    frame.src = 'demo/app230/index.html?lib&' + V;
  });
