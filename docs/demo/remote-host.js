// The live remote on the site's Aura Streamer slide: the streamer's own web
// remote (demo/remote/, the real pages) runs in frames of this page, and what
// the streamer would answer comes from here — the simulated player of the
// app's demo (sim.js), silent, and a small library of invented albums
// (demo/remote/demo-lib.json, generated covers). Every frame on the page is a
// device on the same streamer: they share the player, the lists and the rack.

import { createSim } from './sim.js?v=247-1';
import { createDiscovery, art } from './remote-disc.js?v=243-1';

// What the pages keep (their settings and lists), for this visit only: in
// memory, shared by the frames, never in the browser's own storage (the app
// demo on the same page keeps its own there).
function memStore() {
  const data = Object.create(null);
  const api = {
    getItem: (k) => (k in data ? data[k] : null),
    setItem: (k, v) => {
      const was = data[k];
      data[k] = String(v);
      // which look a device has goes by its screen (remote.js): one that takes the Library look must not bring it to a phone
      if (k === 'auraWindowMode') data[k] = data[k].replace('"mode":"landscape"', '"mode":"compact"');
      // the language chosen on one device: the others follow (demo-shim.js)
      if (k === 'auraLang' && was !== data[k]) window.dispatchEvent(new CustomEvent('aura-remote-lang', { detail: data[k] }));
    },
    removeItem: (k) => { delete data[k]; },
    clear: () => { for (const k of Object.keys(data)) delete data[k]; },
    key: (i) => Object.keys(data)[i] ?? null,
  };
  return new Proxy(data, {
    get: (t, k) => (k === 'length' ? Object.keys(t).length : k in api ? api[k] : t[k]),
    set: (t, k, v) => { api.setItem(k, v); return true; },
    deleteProperty: (t, k) => { delete t[k]; return true; },
  });
}

const ROOT = 'M:\\Music';
const words = (q) => String(q || '').toLowerCase().split(/\s+/).filter(Boolean);
const has = (hay, w) => w.every((x) => hay.includes(x));
const fmtTag = (t) => {
  if (t.dsd) return t.dsd;
  const k = t.sampleRate / 1000;
  return `${t.bits}/${Number.isInteger(k) ? k : k.toFixed(1)}`;
};
const hiRes = (t) => !!t.dsd || (t.bits > 16 && t.sampleRate >= 44100) || (t.bits >= 16 && t.sampleRate > 48000);

// The streamer's library index (library_index.rs), over the demo's tracks.
function library(tracks, base) {
  const byId = new Map();
  for (const t of tracks) {
    let a = byId.get(t.albumId);
    if (!a) byId.set(t.albumId, a = { id: t.albumId, list: [] });
    a.list.push(t);
  }
  const albums = [...byId.values()].map((a) => {
    a.list.sort((x, y) => x.discNo - y.discNo || x.trackNo - y.trackNo || x.path.localeCompare(y.path));
    const first = a.list[0];
    const best = a.list.reduce((m, t) => (t.sampleRate * 100 + t.bits > m.sampleRate * 100 + m.bits ? t : m));
    const genres = [];
    for (const t of a.list) for (const g of String(t.genre).split(/[;\0]/).map((s) => s.trim()).filter(Boolean)) {
      if (!genres.some((x) => x.toLowerCase() === g.toLowerCase())) genres.push(g);
    }
    const folder = first.path.slice(0, first.path.lastIndexOf('\\'));
    const out = {
      id: a.id, title: first.album, artist: first.albumArtist || first.artist, year: first.year, genres,
      tracks: a.list.length, durationS: a.list.reduce((s, t) => s + t.durationS, 0), tag: fmtTag(best), hiRes: hiRes(best),
      dsd: !!best.dsd, added: Math.max(...a.list.map((t) => t.added)), cover: first.cover || `${base}covers/${a.id}.jpg`, folder,
    };
    a.json = out;
    a.hay = `${out.title} ${out.artist} ${out.year} ${genres.join(' ')} ${a.list.map((t) => `${t.title} ${t.artist} ${t.composer}`).join(' ')}`.toLowerCase();
    return a;
  });
  const trackJson = (t) => ({
    path: t.path, title: t.title, artist: t.artist, album: t.album, trackNo: t.trackNo, discNo: t.discNo,
    durationS: t.durationS, tag: fmtTag(t), hiRes: hiRes(t), kbps: 0, mode: '', rate: t.sampleRate,
  });
  // a track with its album, as the pages of single tracks have it
  const fullJson = (t) => {
    const a = byId.get(t.albumId).json;
    return { ...trackJson(t), albumId: a.id, albumArtist: a.artist, cover: a.cover, year: a.year, added: t.added };
  };
  // My Top and the mixes: a history of plays made up from the titles, the same at every visit
  const DAY = 86400, now = Math.floor(Date.now() / 1000);
  const num = (s) => { let h = 7; for (const c of s) h = (h * 31 + c.charCodeAt(0)) >>> 0; return h; };
  const SPAN = { week: 1, month: 3, year: 14, all: 19 };
  const playsOf = (t, period) => { const h = num(t.path) % 97; return h < 30 ? 0 : Math.round((h - 28) ** 1.5 / 60 * (SPAN[period] || 3)); };
  const heard = (t, period) => ({ ...fullJson(t), plays: playsOf(t, period), allPlays: playsOf(t, 'all'), skips: 0,
    last: now - (num(t.title) % (period === 'week' ? 6 : 24)) * DAY - 3600 });
  function top(period) {
    const list = tracks.map((t) => heard(t, period)).filter((t) => t.plays).sort((a, b) => b.plays - a.plays || cmp(a.title, b.title));
    list.forEach((t, i) => { t.rank = i + 1; const d = num(t.title) % 7; t.was = d === 6 ? null : Math.max(1, i + 1 + (d - 3)); });
    return { period, now, heardS: list.reduce((s, t) => s + t.plays * t.durationS, 0), plays: list.reduce((s, t) => s + t.plays, 0),
      allPlays: list.reduce((s, t) => s + t.allPlays, 0), tracks: list };
  }
  function mixes() {
    const all = tracks.map((t) => heard(t, 'month')), never = all.filter((t) => !t.allPlays);
    const by = (k) => (a, b) => b[k] - a[k] || cmp(a.title, b.title);
    return { onRepeat: all.filter((t) => t.plays > 5).sort(by('plays')).slice(0, 25), never, neverCount: never.length,
      forgotten: all.filter((t) => t.allPlays > 20 && t.plays < 20).map((t) => ({ ...t, last: now - 120 * DAY })).sort(by('allPlays')).slice(0, 25),
      skipped: all.filter((t) => num(t.title) % 11 === 0).map((t) => ({ ...t, skips: 2 + num(t.path) % 4 })).sort(by('skips')) };
  }
  const key = (s) => String(s).toLowerCase();
  const cmp = (a, b) => (a < b ? -1 : a > b ? 1 : 0);
  function artists(q) {
    const w = words(q), by = new Map();
    for (const a of albums) {
      const n = a.json.artist;
      if (!n || !has(key(n), w)) continue;
      const e = by.get(key(n)) || { name: n, albums: 0, tracks: 0, cover: null };
      e.albums++; e.tracks += a.json.tracks; e.cover = e.cover || a.json.cover;
      by.set(key(n), e);
    }
    return [...by.entries()].sort((x, y) => cmp(x[0], y[0])).map((x) => x[1]);
  }
  const roots = [{ name: 'Music', path: ROOT }];
  return {
    albumOf: (path) => albums.find((a) => a.list.some((t) => t.path === path)),
    invoke(cmd, args = {}) {
      switch (cmd) {
        case 'lib_status': return { scanning: false, done: tracks.length, total: tracks.length, scanned: true, error: null,
          tracks: tracks.length, albums: albums.length, roots: roots.map((r) => r.path) };
        case 'lib_albums': {
          const w = words(args.q);
          const list = albums.filter((a) => has(a.hay, w))
            .filter((a) => !args.genre || a.json.genres.some((g) => key(g) === key(args.genre)))
            .filter((a) => !args.artist || key(a.json.artist) === key(args.artist))
            .filter((a) => !args.hiRes || a.json.hiRes).filter((a) => !args.dsd || a.json.dsd)
            .map((a) => a.json);
          const s = args.sort || 'added';
          list.sort(s === 'title' ? (a, b) => cmp(key(a.title), key(b.title))
            : s === 'artist' ? (a, b) => cmp(key(a.artist), key(b.artist)) || cmp(a.year, b.year) || cmp(key(a.title), key(b.title))
            : s === 'year' ? (a, b) => cmp(b.year, a.year) || cmp(key(a.title), key(b.title))
            : (a, b) => b.added - a.added || cmp(key(a.title), key(b.title)));
          return list;
        }
        case 'lib_album': {
          const a = byId.get(args.id);
          if (!a) throw 'No such album';
          return { ...a.json, list: a.list.map(trackJson) };
        }
        case 'lib_artists': return artists(args.q);
        case 'lib_genres': {
          const by = new Map();
          for (const a of albums) for (const g of a.json.genres) {
            const e = by.get(key(g)) || { name: g, albums: 0, tracks: 0, cover: null };
            e.albums++; e.tracks += a.json.tracks; e.cover = e.cover || a.json.cover;
            by.set(key(g), e);
          }
          return [...by.values()].sort((x, y) => y.albums - x.albums || cmp(key(x.name), key(y.name)));
        }
        case 'lib_search': {
          const w = words(args.q);
          if (!w.length) return { albums: [], artists: [], tracks: [] };
          return {
            albums: albums.filter((a) => has(a.hay, w)).slice(0, 48).map((a) => a.json),
            artists: artists(args.q),
            tracks: tracks.filter((t) => has(`${t.title} ${t.artist} ${t.album} ${t.composer}`.toLowerCase(), w)).slice(0, 100).map(trackJson),
          };
        }
        // the folders: the music folder, its albums, their files
        case 'lib_browse': {
          const p = args.path;
          if (p == null) return { path: null, parent: null, dirs: roots, files: [] };
          if (p === roots[0].path) {
            return { path: p, parent: null, atRoot: true, files: [],
              dirs: albums.map((a) => ({ name: a.json.folder.split('\\').pop(), path: a.json.folder }))
                .sort((x, y) => cmp(key(x.name), key(y.name))) };
          }
          const a = albums.find((x) => x.json.folder === p);
          if (!a) throw 'No such folder';
          return { path: p, parent: roots[0].path, atRoot: false, dirs: [],
            files: a.list.map((t) => ({ name: t.path.split('\\').pop(), path: t.path, size: Math.round(t.durationS * 44100 * 2.1) })) };
        }
        case 'lib_pick': case 'lib_add_root': case 'lib_remove_root':
          throw 'Music folders are chosen on the streamer itself — not in this demo';
        case 'lib_rescan': return null;
        case 'lib_roots': return roots.map((r) => r.path);
        case 'lib_tracks': return (args.paths || []).map((p) => { const t = tracks.find((x) => x.path === p); return t ? fullJson(t) : null; });
        case 'lib_recent': {
          const list = tracks.filter((t) => t.added >= now - (args.days || 30) * DAY).sort((a, b) => b.added - a.added || cmp(a.path, b.path));
          return { days: args.days || 30, count: list.length, tracks: list.slice(0, 500).map(fullJson) };
        }
        case 'lib_top': return top(args.period || 'month');
        case 'lib_mixes': return mixes();
        case 'lib_names': return { on: true, named: tracks.length, looked: tracks.length };
        case 'lib_moves': return { moves: [], seq: 0 };
        case 'lib_moved': return 0;
        case 'lib_ids_of': return (args.paths || []).map(() => null);
        case 'lib_same_recording': return { same: null, score: null };
        // The demo library has no copies: the Duplicates page says so.
        case 'lib_dupes': return { groups: [], twins: [], versions: [], roots: roots.map((r) => r.path) };
        case 'lib_trash': return { moved: 0, failed: [] };
        default: return null;
      }
    },
  };
}

let host = null;

/** Readies the shared streamer once (its library comes over the network). */
export function remoteHost() {
  if (host) return host;
  const base = new URL('demo/remote/', location.href).href;
  const store = memStore();
  host = {
    store, base, ready: null, sim: null, lib: null,
    // a word from the demo (a function it leaves to the full streamer)
    say: (text) => window.dispatchEvent(new CustomEvent('aura-remote-say', { detail: text })),
    // a hand on a device (`win`: its page, or a page over it)
    touched: (win) => window.dispatchEvent(new CustomEvent('aura-remote-touched', { detail: win })),
  };
  host.ready = fetch(base + 'remote/demo-lib.json').then((r) => r.json()).then((tracks) => {
    // the library as of today: its newest album came in yesterday
    const shift = Math.floor(Date.now() / 1000) - 86400 - Math.max(...tracks.map((t) => t.added));
    for (const t of tracks) t.added += shift;
    let lib = library(tracks, base + "remote/");
    // the list it starts with: one album, the newest
    const first = lib.invoke('lib_albums', {})[0];
    const start = lib.invoke('lib_album', { id: first.id }).list;
    const entries = start.map((t) => ({ path: t.path, name: t.path.split('\\').pop(), convs: [] }));
    const sim = createSim({ tracks: tracks.slice(), store, entries, lib });
    // the site speaks English: so do the devices, until another language is picked on one
    store.setItem('auraLang', 'en');
    // the demo is nobody's use of the streamer: it counts nothing and asks nothing
    store.setItem('auraUsageOff', '1');
    // and the devices open on the albums (the app itself would open on Discovery), the queue beside them
    store.setItem('auraMediaLib.wide', JSON.stringify({ tab: 'albums', tile: 148 }));
    store.setItem('auraMediaLib.compact', JSON.stringify({ tab: 'albums' }));
    store.setItem('auraWindowMode', JSON.stringify({ tab: 'queue' }));
    host.sim = sim; host.lib = lib;
    const disc = createDiscovery({
      emit: (name, payload) => sim.emit(name, payload), root: ROOT, say: host.say,
      has: (path) => tracks.some((t) => t.path === path),
      add: (t) => { tracks.push(t); sim.addTrack(t); lib = host.lib = sim.lib = library(tracks, base + "remote/"); },
    });
    let batch = [];                     // the files of the last conversion
    host.invoke = async (cmd, args = {}) => {
      const d = disc.invoke(cmd, args);
      if (d !== undefined) return d;
      if (/^lib_/.test(cmd)) return lib.invoke(cmd, args);
      if (cmd === 'update_check') return { enabled: true, available: false, current: '2.4.7', version: '', tag: '', notes: '', url: '', error: null };
      if (cmd === 'convert_files') batch = args.paths || [];
      if (cmd === 'conv_batch') {
        const q = JSON.parse(await sim.invoke('get_queue_status', { knownRev: 0 }));
        return (q.files || []).filter((f) => batch[f.idx]).map((f) => ({ path: batch[f.idx], filePct: (f.pct || 0) / 10, badge: 0, errorMsg: '',
          status: f.stage === 4 ? 'done' : f.stage === 6 ? 'cancelled' : f.stage > 0 ? 'active' : 'pending' }));
      }
      return sim.invoke(cmd, args);
    };
    host.art = art;
    // the cover of a track in the list (the player's own route)
    host.coverOf = (id) => {
      const t = sim.infos[id - 1], a = t && lib.albumOf(t.path);
      return a ? a.json.cover : null;
    };
    sim.host = { say: host.say, glow() {}, front() {}, broken() {} };
    return host;
  });
  window.__auraRemoteHost = host;
  return host;
}
