// The streamer demo's Discovery, downloads and Organizer (demo/remote-host.js):
// what the open catalogues answer comes from the site's own file
// (demo/data/disc230.json, loaded when Discovery is first asked for), a
// download from Soulseek is played out here, and the Organizer works over a
// folder of invented files (demo/org-sim.js). Nothing leaves the page.

const NET_DATA = 'demo/data/disc230.json?v=243-2';
const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const hash = (s) => { let h = 2166136261; for (const c of String(s)) { h ^= c.codePointAt(0); h = Math.imul(h, 16777619); } return h >>> 0; };
const hex = (s) => hash(s).toString(16).padStart(8, '0') + hash(s + '#').toString(16).padStart(8, '0');

// A cover the demo draws for a catalogue's release or a track fetched: two
// colours and a soft light, the same for the same address.
const arts = new Map();
export function art(key) {
  if (arts.has(key)) return arts.get(key);
  const h = hash(key), a = h % 360, b = (a + 40 + (h >> 9) % 140) % 360, x = 20 + (h >> 3) % 60, y = 20 + (h >> 13) % 60;
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="1">`
    + `<stop offset="0" stop-color="hsl(${a},55%,38%)"/><stop offset="1" stop-color="hsl(${b},60%,16%)"/></linearGradient>`
    + `<radialGradient id="r" cx="${x}%" cy="${y}%" r="55%"><stop offset="0" stop-color="hsla(${(a + 180) % 360},80%,75%,.55)"/>`
    + `<stop offset="1" stop-color="hsla(0,0%,0%,0)"/></radialGradient></defs><rect width="100" height="100" fill="url(#g)"/>`
    + `<rect width="100" height="100" fill="url(#r)"/><circle cx="${100 - x}" cy="${100 - y}" r="${8 + Math.abs(h) % 14}" fill="none" stroke="hsla(0,0%,100%,.18)" stroke-width="1.5"/></svg>`;
  const v = 'data:image/svg+xml,' + encodeURIComponent(svg);
  arts.set(key, v);
  return v;
}

const QUALITIES = [['FLAC 16/44.1', 16, 44100, 1], ['FLAC 24/44.1', 24, 44100, 1.5], ['FLAC 24/96', 24, 96000, 3.3], ['FLAC 16/44.1', 16, 44100, 1]];

/// `emit(event, payload)` tells every page; `root` is the music folder;
/// `has(path)` whether the library holds it, `add(track)` puts one there.
export function createDiscovery({ emit, root, has, add, say }) {
  // ── the catalogues ──
  let net = null;
  async function fetchAsk({ url = '', body } = {}) {
    // Apple's charts and Spotify's pages are not in the demo: the page goes on without them
    if (!/^https:\/\/([a-z.]*\.)?(musicbrainz\.org|listenbrainz\.org)\//.test(url)) return { status: 404, body: '' };
    net = net || fetch(NET_DATA).then((r) => (r.ok ? r.json() : {}), () => ({}));
    const hit = (await net)[url + (body ? '\n' + body : '')];
    await pause(120 + hash(url) % 260);          // a catalogue takes a moment
    return hit ? { status: hit.s, body: hit.b } : { status: 404, body: '{"error":"Not in this demo"}' };
  }

  // ── Soulseek, played out: found, a copy from a peer, the file in the library ──
  const jobs = new Map();
  let seq = 0;
  function start(query) {
    const q = String(query || ''), [quality, bits, rate, k] = QUALITIES[hash(q) % QUALITIES.length];
    const durationS = 180 + hash(q + 'd') % 120, id = 'demo-' + (++seq);
    const size = Math.round(durationS * rate * bits * 2 / 8 * 0.58 * (k > 1 ? 1.02 : 1));
    jobs.set(id, { q, quality, bits, rate, size, durationS, done: false, cancelled: false });
    return { status: 'Started', id, quality, size, found: 3 + hash(q + 'f') % 19 };
  }
  async function wait(id) {
    const j = jobs.get(id);
    if (!j) return { state: 'Failed', error: 'Not in this demo' };
    const total = 5200 + hash(j.q) % 3800;
    await pause(700);                             // the peer answers
    const t0 = performance.now();
    for (;;) {
      if (j.cancelled) return { state: 'Failed', error: 'Cancelled' };
      const f = Math.min(1, (performance.now() - t0) / total);
      emit('courier-progress', { id, state: f < 1 ? 'InProgress' : 'Succeeded', percent: Math.round(f * 100),
        speed: f < 1 ? Math.round(j.size / (total / 1000) * (0.85 + Math.random() * 0.3)) : 0 });
      if (f >= 1) break;
      await pause(220);
    }
    j.done = true;
    return { state: 'Succeeded', path: `D:\\Downloads\\${j.q}.flac` };
  }
  function take(ask) {
    const j = [...jobs.values()].find((x) => x.done && !x.taken && String(ask.audioPath).includes(x.q)) || { bits: 16, rate: 44100, durationS: 210 };
    j.taken = true;
    const safe = (s) => String(s || '').replace(/[\\/:*?"<>|]/g, '_').trim();
    const file = `${ask.track ? String(ask.track).padStart(2, '0') + '. ' : ''}${safe(ask.title)}.${ask.ext || 'flac'}`;
    const path = `${ask.root || root}\\${safe(ask.artist)}\\${safe(ask.album)}\\${file}`;
    if (has(path)) return { path, existed: true };
    const albumId = hex(`${ask.artist}|${ask.album}`);
    add({ path, added: Math.floor(Date.now() / 1000), title: ask.title, artist: ask.artist, album: ask.album || 'Singles', albumArtist: ask.artist,
      composer: '', genre: '', year: '', trackNo: Number(ask.track) || 0, discNo: 0, durationS: j.durationS, sampleRate: j.rate, bits: j.bits,
      channels: 2, dsd: '', art: true, albumId, cover: art('album:' + albumId) });
    return { path, existed: false };
  }

  // ── the Organizer, made when it is first opened ──
  let org = null;
  const organizer = () => (org = org || import('./org-sim.js?v=243-2').then((m) => m.createOrganizer({ root, emit, art })));

  const ACCOUNT = { installed: true, signedIn: true, username: 'demo-listener', downloadsDir: null };
  return {
    /// The command's answer (a promise), or undefined when it is not one of these.
    invoke(cmd, a = {}) {
      if (/^lib_org_/.test(cmd)) return organizer().then((o) => o.invoke(cmd, a));
      switch (cmd) {
        case 'brainz_fetch': return fetchAsk(a.ask);
        case 'brainz_token_get': return Promise.resolve({ set: false });
        case 'brainz_token_set': case 'brainz_token_check': return Promise.reject('Accounts are not in this demo');
        case 'courier_info': case 'courier_init': case 'courier_sign_in':
        case 'courier_set_downloads_dir': case 'courier_set_shared': return Promise.resolve(ACCOUNT);
        case 'courier_sign_out': say('This works on the streamer itself'); return Promise.resolve(ACCOUNT);
        case 'courier_fetch': return Promise.resolve(start(a.query));
        case 'courier_wait': return wait(a.id);
        case 'courier_cancel': { const j = jobs.get(a.id); if (j) j.cancelled = true; return Promise.resolve(null); }
        case 'lib_import_track': return Promise.resolve(take(a.ask || {}));
        case 'lib_replace_track': return Promise.reject('Files are not changed in this demo');
        default: return /^(courier|brainz|dlq)_/.test(cmd) ? Promise.resolve(null) : undefined;
      }
    },
  };
}
