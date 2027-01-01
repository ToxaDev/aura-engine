// 40-brainz.js: Discovery's rules beside the network, and the radio
// catalog's.
//
// - import_*: how a track brought into the library is named
//   (`<Artist>/<Album>/<NN - ><Title>.<ext>`), crates/aura-discovery/src/import.rs.
//   Rust still checks that every part it is given is a safe name and writes
//   only inside the library's music folders.
// - radio_*: which Radio Browser stations are listed and how (a forbidden
//   service's are not, nor TV channels; what the player plays), how a search
//   is asked of the catalog and how its lists are sorted,
//   desktop-app/src-tauri/src/radio_catalog. The network stays in Rust.
//
// MusicBrainz and ListenBrainz: the page builds its asks and reads the
// answers itself (js/medialib/discovery-brainz.js); Rust only sends them,
// to its few allowed hosts, at the services' pace. No rule of theirs here.
(() => {
  // ── shared bits ─────────────────────────────────────────────────────

  const asciiUpper = (s) => s.replace(/[a-z]+/g, (c) => c.toUpperCase());
  const asciiLower = (s) => s.replace(/[A-Z]+/g, (c) => c.toLowerCase());
  const chars = (s) => Array.from(s);
  // Strings compared by code point, as Rust compares them.
  const cmp = (a, b) => {
    const x = chars(a), y = chars(b);
    for (let i = 0; i < Math.min(x.length, y.length); i++) {
      const d = x[i].codePointAt(0) - y[i].codePointAt(0);
      if (d) return d < 0 ? -1 : 1;
    }
    return x.length === y.length ? 0 : x.length < y.length ? -1 : 1;
  };
  const utf8Len = (s) => {
    let n = 0;
    for (const c of s) {
      const p = c.codePointAt(0);
      n += p < 0x80 ? 1 : p < 0x800 ? 2 : p < 0x10000 ? 3 : 4;
    }
    return n;
  };
  // Only neighbours alike are dropped (a sorted list's repeats).
  const dedup = (list, key) => list.filter((x, i) => i === 0 || key(list[i - 1]) !== key(x));

  // ── import: a track's place in the library ──────────────────────────

  const BAD = '<>:"/\\|?*';

  // One part of a path from a name: what Windows cannot have in a name made
  // `_`, no leading or trailing dots and spaces, no device names (CON, NUL,
  // COM1…), at most 120 characters; `fallback` for nothing left.
  const cleanName = (s, fallback) => {
    let out = chars(String(s ?? '')).map((c) => (/\p{Cc}/u.test(c) || BAD.includes(c) ? '_' : c)).join('');
    out = out.split(/\s+/u).filter(Boolean).join(' ');
    out = out.replace(/^[. ]+|[. ]+$/g, '');
    out = chars(out).slice(0, 120).join('').replace(/[. ]+$/, '');
    if (!out || /^_+$/.test(out)) return fallback;
    const stem = asciiUpper(out.split('.')[0]);
    const device = ['CON', 'PRN', 'AUX', 'NUL'].includes(stem)
      || ((stem.startsWith('COM') || stem.startsWith('LPT')) && stem.length === 4 && /[0-9]/.test(stem[3]));
    return device ? out + '_' : out;
  };

  rules.import_clean_name = ({ s, fallback }) => cleanName(s, fallback);

  // Where a track goes: `<Artist>/<Album>/<NN - ><Title>.<ext>` (ext as Rust
  // checked it). `{ artist, album, name }`: the two folders and the file.
  rules.import_target = ({ artist, album, title, track, ext }) => {
    const t = cleanName(title, 'Unknown Track');
    const n = Number.isInteger(track) && track > 0 ? String(track).padStart(2, '0') + ' - ' : '';
    return {
      artist: cleanName(artist, 'Unknown Artist'),
      album: cleanName(album, 'Unknown Album'),
      name: `${n}${t}.${ext}`,
    };
  };

  // Whether a file titled `tag` is another take than the track `asked`: one
  // of the two says remix, live, edit… and the other does not (the words
  // Discovery's own match goes by, discovery-match.js takeOf).
  const TAKE = /\b(live|edit|mix|remix|mixed|radio|demo|acoustic|instrumental|extended|version|atmos|dolby|cover|unplugged|session|rehearsal|karaoke|sped|slowed|reverb|nightcore)\b/g;
  const takeOf = (t) => {
    const s = String(t ?? '');
    const parts = [...s.matchAll(/[([]([^)\]]*)[)\]]/g)].map((m) => m[1]);
    const tail = s.match(/\s+[-–—]\s+([^-–—]*)$/);
    if (tail) parts.push(tail[1]);
    return [...new Set(parts.flatMap((p) => p.toLowerCase().match(TAKE) || []))].sort().join(' ');
  };
  rules.import_other_take = ({ asked, tag }) => !!String(tag ?? '').trim() && takeOf(asked) !== takeOf(tag);

  // ── radio: what the catalog lists ───────────────────────────────────

  // The services whose terms forbid third-party clients outright: their
  // stations are not listed (an address the listener pastes still plays).
  // Anton 2.10: where a third-party client is explicitly forbidden. SomaFM,
  // terms of 04.09.2026: no permission for third-party clients, even
  // noncommercial ones.
  const BLOCKED = [{ domain: 'somafm.com', names: ['somafm', 'soma fm', 'soma.fm'] }];

  // What the player decodes, by Radio Browser's codec name (upper case). A
  // format the player learns is one row here; bump FORMATS_REV with it, so a
  // station remembered as failing on its format is tried again.
  // OGG plays as Vorbis or Opus (Radio Browser files Opus under OGG too);
  // AAC+ (HE-AAC) through the FDK AAC decoder, Opus through libopus.
  // UNKNOWN (and no name at all) is tried: most are MP3.
  const FORMATS = { MP3: 'plays', AAC: 'plays', FLAC: 'plays', OGG: 'plays', UNKNOWN: 'plays', 'AAC+': 'plays', OPUS: 'plays' };
  // HLS: a playlist of segments, not a stream; it plays as far as the codec
  // inside it does.
  const HLS = 'plays';
  const FORMATS_REV = 3;
  const VIDEO = ['H.264', 'H.265', 'HEVC', 'FLV', 'VP8', 'VP9', 'THEORA', 'MPEG-TS'];

  rules.radio_formats_rev = () => FORMATS_REV;

  // Whether a station listed with `codec` (names, comma separated) and `hls`
  // plays here: "plays", "notyet" (listed, marked not supported yet) or
  // "video" (not listed). A codec not in the table is "not yet".
  const support = (codec, hls) => {
    const parts = String(codec ?? '').split(',').map((c) => asciiUpper(c.trim())).filter(Boolean);
    if (parts.some((c) => VIDEO.includes(c))) return 'video';
    if (hls && HLS !== 'plays') return HLS;
    const name = parts[0] ?? 'UNKNOWN';
    return Object.prototype.hasOwnProperty.call(FORMATS, name) ? FORMATS[name] : 'notyet';
  };
  rules.radio_support = ({ codec, hls }) => support(codec, !!hls);

  // The host of an http(s) address, lower case; null when none.
  const host = (url) => {
    const s = String(url ?? '').trim();
    const at = s.indexOf('://');
    if (at < 0) return null;
    const auth = s.slice(at + 3).split(/[/?#]/)[0];
    let h = auth.split('@').pop();
    if (h.startsWith('[')) h = h.slice(1).split(']')[0];
    else h = h.split(':')[0];
    return h ? asciiLower(h.replace(/\.+$/, '')) : null;
  };
  rules.radio_host = (url) => host(url);

  // Whether a station is one of a service that forbids third-party clients:
  // by any of its addresses (stream, resolved stream, home page, icon) or
  // its name.
  const blocked = (name, addresses) => {
    const n = String(name ?? '').toLowerCase();
    return BLOCKED.some((b) => b.names.some((x) => n.includes(x))
      || (addresses || []).map(host).some((h) => h !== null && (h === b.domain || h.endsWith('.' + b.domain))));
  };
  rules.radio_blocked = ({ name, addresses }) => blocked(name, addresses);

  const text = (v, key) => (v && typeof v === 'object' && !Array.isArray(v) && typeof v[key] === 'string' ? v[key].trim() : '');
  // A number Radio Browser may send as a number or as text.
  const num = (v, key) => {
    const x = v && typeof v === 'object' && !Array.isArray(v) ? v[key] : undefined;
    if (typeof x === 'number') return x;
    if (typeof x === 'boolean') return x ? 1 : 0;
    if (typeof x === 'string') {
      const s = x.trim();
      if (/^[+-]?(inf|infinity)$/i.test(s)) return s.startsWith('-') ? -Infinity : Infinity;
      return /^[+-]?(\d+\.?\d*|\.\d+)([eE][+-]?\d+)?$/.test(s) ? Number(s) : 0;
    }
    return 0;
  };
  // A whole number not below 0, as Rust's `as` makes one (NaN: 0).
  const whole = (x, max) => (x > 0 ? Math.min(Math.trunc(x), max) : 0);
  const U32 = 4294967295;
  const U64 = Number.MAX_SAFE_INTEGER;
  const http = (u) => {
    const l = asciiLower(u);
    return (l.startsWith('http://') || l.startsWith('https://')) && !/\s/u.test(u) ? u : '';
  };

  // A station as the panel shows it, from Radio Browser's record; null for
  // one not listed here (no name or address, a forbidden service's, video).
  const station = (v) => {
    const name = text(v, 'name');
    const url = [text(v, 'url_resolved'), text(v, 'url')].map(http).find((u) => u);
    if (!url || !name) return null;
    const homepage = http(text(v, 'homepage'));
    const favicon = http(text(v, 'favicon'));
    if (blocked(name, [url, text(v, 'url'), homepage, favicon])) return null;
    const codec = asciiUpper(text(v, 'codec'));
    const hls = num(v, 'hls') > 0;
    const s = support(codec, hls);
    if (s === 'video') return null;
    const tags = [];
    for (const t of text(v, 'tags').split(',').map((t) => t.trim().toLowerCase()).filter(Boolean)) {
      if (tags.length < 5 && !tags.includes(t)) tags.push(t);
    }
    return {
      uuid: text(v, 'stationuuid'),
      name,
      url,
      homepage,
      favicon,
      tags,
      country: text(v, 'country'),
      countrycode: asciiUpper(text(v, 'countrycode')),
      language: text(v, 'language'),
      codec: codec === 'UNKNOWN' ? '' : codec,
      bitrate: whole(num(v, 'bitrate'), U32),
      hls,
      votes: whole(num(v, 'votes'), U64),
      clickcount: whole(num(v, 'clickcount'), U64),
      plays: s === 'plays',
    };
  };
  rules.radio_station = (v) => station(v);

  // One page of a search (the catalog's records) as the panel lists it; how
  // many the catalog gave (the next page's offset counts the ones not listed
  // here too), and whether a next page may have more: a full page of `page`.
  rules.radio_page = ({ list, page }) => {
    const l = Array.isArray(list) ? list : [];
    return { stations: l.map(station).filter(Boolean), count: l.length, more: l.length >= page, formatsRev: FORMATS_REV };
  };

  // One page of a search out of the pages of its asks (all at one offset):
  // their stations once each, in turn; the catalog's count the largest of
  // theirs (they step on together), more while any may have more.
  rules.radio_merge = (pages) => {
    const seen = new Set();
    const stations = [];
    let count = 0, more = false;
    for (const p of pages || []) {
      count = Math.max(count, Number.isInteger(p?.count) && p.count >= 0 ? p.count : 0);
      more = more || p?.more === true;
      for (const st of Array.isArray(p?.stations) ? p.stations : []) {
        const key = typeof st?.uuid === 'string' && st.uuid ? st.uuid : 'url:' + (typeof st?.url === 'string' ? st.url : '');
        if (!seen.has(key)) {
          seen.add(key);
          stations.push(st);
        }
      }
    }
    return { stations, count, more, formatsRev: FORMATS_REV };
  };

  // ── radio: how a search is asked ────────────────────────────────────

  // Stations per page of a search; by name every match at once, as a rule,
  // so that the page can put the closest names first (a page of the most
  // voted would hold only some of them).
  const PAGE = 50;
  const NAME_PAGE = 500;
  // The codec a lossless station is listed with — only a handful are: a
  // lossless stream in an Ogg container (FLAC in Ogg: Radio Paradise's FLAC
  // mixes, at 1441 kbps) is listed as Ogg, told from a lossy one by its
  // bitrate (Vorbis and Opus stay under 510 kbps).
  const LOSSLESS = 'FLAC';
  const OGG = 'OGG';
  const OGG_LOSSLESS_KBPS = 600;

  const str = (x) => (typeof x === 'string' ? x : '');
  const pageOf = (q) => (str(q.name).trim() ? NAME_PAGE : PAGE);
  rules.radio_page_size = (q) => pageOf(q || {});

  // The search's parameters, broken stations left out, in the order the
  // page lists them: by name, the most voted or played first, the highest
  // bitrate first. Empty fields do not narrow it. `[[key, value], …]`.
  const params = (q) => {
    const [order, reverse] = { votes: ['votes', true], clickcount: ['clickcount', true], quality: ['bitrate', true] }[str(q.order)] || ['name', false];
    const p = [
      ['hidebroken', 'true'],
      ['order', order],
      ['reverse', String(reverse)],
      ['limit', String(pageOf(q))],
      ['offset', String(Number.isInteger(q.offset) && q.offset >= 0 ? q.offset : 0)],
    ];
    const put = (k, v) => {
      v = v.trim();
      if (v) p.push([k, chars(v).slice(0, 100).join('')]);
    };
    put('name', str(q.name));
    put('tag', str(q.tag));
    put('countrycode', asciiUpper(str(q.country)));
    put('language', str(q.language));
    put('codec', str(q.codec));
    if (str(q.tag).trim()) p.push(['tagExact', 'true']);
    if (str(q.language).trim()) p.push(['languageExact', 'true']);
    return p;
  };
  rules.radio_params = (q) => params(q || {});

  // What the quality asks for: "lossless", or the kbps the stations reach at
  // least ("320", "256", …): a lossless station passes any, one of unknown
  // bitrate none. Anything else: any quality.
  const quality = (q) => {
    const s = str(q.quality).trim();
    if (asciiLower(s) === 'lossless') return { lossless: true };
    if (/^\+?\d+$/.test(s)) {
      const k = Number(s.replace('+', ''));
      if (k > 0 && k <= U32) return { atLeast: k };
    }
    return {};
  };

  // The catalog's asks for a search: one, or a few that make one page (the
  // catalog cannot ask "this bitrate or FLAC" at once): lossless is FLAC,
  // and Ogg past OGG_LOSSLESS_KBPS; a bitrate asks the lossless stations
  // beside it. None when the format chosen cannot be lossless. Each filters
  // on the catalog's side, so nothing past a page is lost.
  rules.radio_asks = (q) => {
    q = q || {};
    const codec = str(q.codec).trim();
    const is = (c) => asciiUpper(codec) === c;
    const ask = (c, min) => {
      const p = c == null ? params(q) : params({ ...q, codec: c });
      if (min != null) p.push(['bitrateMin', String(min)]);
      return p;
    };
    const asks = [];
    const qu = quality(q);
    if (qu.lossless) {
      if (!codec || is(LOSSLESS)) asks.push(ask(LOSSLESS));
      if (!codec || is(OGG)) asks.push(ask(OGG, OGG_LOSSLESS_KBPS));
    } else if (qu.atLeast) {
      const k = qu.atLeast;
      if (is(LOSSLESS)) asks.push(ask(LOSSLESS));
      else {
        asks.push(ask(null, k));
        if (!codec) asks.push(ask(LOSSLESS));
        // A lossless Ogg stream is past any bitrate offered; past a higher
        // one asked, it is asked on its own.
        if ((!codec || is(OGG)) && k > OGG_LOSSLESS_KBPS) asks.push(ask(OGG, OGG_LOSSLESS_KBPS));
      }
    } else if (str(q.order) === 'quality' && !codec) {
      // Best quality first: the FLAC stations asked beside, as their bitrate
      // is often not known (0) and would come last.
      asks.push(ask(null));
      asks.push(ask(LOSSLESS));
    } else {
      asks.push(ask(null));
    }
    return asks;
  };

  // ── radio: the lists to choose from ─────────────────────────────────

  // Genres kept in the list (the most stations first).
  const TAGS_KEEP = 200;

  // The genres, countries and languages to choose from, from Radio
  // Browser's three lists: genres and languages by how many stations they
  // have, countries by name.
  rules.radio_lists = ({ tags, countries, languages }) => {
    const arr = (x) => (Array.isArray(x) ? x : []);
    const counted = (list, keep) => {
      const v = arr(list)
        .map((x) => [text(x, 'name').toLowerCase(), whole(num(x, 'stationcount'), U64)])
        .filter(([n, c]) => n && c > 0);
      v.sort((a, b) => b[1] - a[1] || cmp(a[0], b[0]));
      return dedup(v, (x) => x[0]).slice(0, keep).map(([name, count]) => ({ name, count }));
    };
    const cs = arr(countries)
      .map((x) => [asciiUpper(text(x, 'iso_3166_1')), text(x, 'name'), whole(num(x, 'stationcount'), U64)])
      .filter(([code, name, c]) => utf8Len(code) === 2 && name && c > 0);
    cs.sort((a, b) => cmp(a[1].toLowerCase(), b[1].toLowerCase()));
    return {
      tags: counted(tags, TAGS_KEEP),
      countries: dedup(cs, (x) => x[0]).map(([code, name, count]) => ({ code, name, count })),
      languages: counted(languages, Infinity),
    };
  };
})();
