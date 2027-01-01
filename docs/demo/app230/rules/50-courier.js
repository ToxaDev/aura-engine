// Courier (Soulseek) rules: which of the copies a search found are the
// song, in which order they are tried, which are better than the file there
// is (Upgrade, Download again), and whether a finished file's own tags name
// another recording. Rust searches, downloads and reads the files; it asks
// these rules what to take. Was crates/aura-discovery/src/courier.rs.
//
// A copy, as Rust gives it: { filename, lossless, hires, kbps, rate, secs,
// match, wait, speed } — `wait` is its place in the peers' order of who
// sends soonest (a free slot, then the queue's length class), `speed` the
// peer's upload speed, `secs` its length when the peer says it.
(() => {
  const C = {};

  /** Words that mean another version of a song. */
  C.OTHER_VERSION = [
    'remix', 'rmx', 'live', 'karaoke', 'instrumental', 'acapella', 'acappella', 'cappella', 'acc', 'acap', 'inst', 'instr', 'cover', 'nightcore', 'slowed',
    'sped up', 'edit', 'extended', 'acoustic', 'demo', 'mix', 'dub', 'rework', 'bootleg', 'mashup', 'intro', 'outro', 'redrum', 'transition', 'flip', 'vip',
  ];

  /** Words that mean the file is not the song as it is heard at all (a vocal
   * or a backing track alone, a sped-up or slowed copy): such a file is never
   * taken unless the track asks for it (Anton 22.12: "Let Me Forget You" came
   * as a DJ pool's "(Acc) (Extended) 130", an a cappella, the only copy the
   * search found). Better not found than another thing played. */
  C.NOT_THE_SONG = [
    'karaoke', 'instrumental', 'acapella', 'acappella', 'cappella', 'acc', 'acap', 'inst', 'instr', 'nightcore', 'slowed', 'sped up', 'minus', 'минус', 'караоке',
  ];

  /** Sample rates a copy may have (Anton 10.12): the CD's and video's
   * families and their multiples, DSD's of both; nothing under 44.1 kHz and
   * no odd rate (22.05, 32, 37.8, 50 kHz, a resample gone wrong). A copy
   * whose rate the peer does not say (most MP3s) is kept. */
  C.RATES = [
    44100, 48000, 88200, 96000, 176400, 192000, 352800, 384000, 705600, 768000,
    2822400, 3072000, 5644800, 6144000, 11289600, 12288000, 22579200, 24576000,
  ];

  /** Words in a tag title's brackets that make it a DJ's own thing, not the
   * recording (Anton 25.12: "I'm Good (Blue)" came as "I'm Good (Blue)
   * (Fatman Scoop - NYE 2023 Countdown)[Clean]"). */
  C.DJ_THING = ['countdown', 'medley', 'megamix', 'mashup', 'blend', 'transition', 'redrum', 'bootleg', 'segue'];

  /** Artist words not looked for in a path. */
  C.ARTIST_FILLER = ['the', 'and', 'feat', 'ft', 'featuring', 'vs', 'with', 'x', 'presents', 'pres'];

  /** How many of an album's folders a track is tried from before a search of its own. */
  C.ALBUM_FOLDERS_TRIED = 3;

  const ALNUM = /[\p{Alphabetic}\p{N}]/u;
  const NOT_ALNUM = /[^\p{Alphabetic}\p{N}]+/u;

  /** The text as its words, padded: " daft punk get lucky edit ". */
  const words = (s) => ` ${String(s).toLowerCase().split(NOT_ALNUM).filter(Boolean).join(' ')} `;
  const hasWord = (ws, w) => ws.includes(` ${w} `);
  const fileName = (f) => { const p = String(f).split(/[\\/]/); return p[p.length - 1]; };
  const stemOf = (name) => { const i = name.lastIndexOf('.'); return i < 0 ? name : name.slice(0, i); };

  /** What is outside brackets: "Song (Remastered 2011)" → "Song " (untrimmed). */
  const outside = (t) => {
    let out = '';
    let depth = 0;
    for (const ch of String(t)) {
      if (ch === '(' || ch === '[' || ch === '{') depth += 1;
      else if (ch === ')' || ch === ']' || ch === '}') depth = Math.max(depth - 1, 0);
      else if (depth === 0) out += ch;
    }
    return out;
  };
  /** A title without what is in brackets: "Song (Remastered 2011)" → "Song". */
  const bareTitle = (t) => outside(t).trim();

  /** The first artist of a credit: "A feat. B", "A & B", "A, B", "A x B" → "A". */
  const mainArtist = (a) => {
    a = String(a);
    const low = a.toLowerCase();
    let end = a.length;
    for (const sep of [' feat', ' ft.', ' ft ', ' featuring ', ' & ', ', ', ' x ', ' vs', ' with ', ' and ']) {
      const i = low.indexOf(sep);
      if (i >= 0) end = Math.min(end, i);
    }
    return a.slice(0, end).trim();
  };

  /** Whether the file is a vocal or backing track alone, or a sped/slowed copy, the query did not ask for. */
  const notTheSong = (query, filename) => {
    const q = words(query);
    const f = words(fileName(filename));
    return C.NOT_THE_SONG.some((w) => hasWord(f, w) && !hasWord(q, w));
  };

  /** Whether the file is another version the query did not ask for. */
  const otherVersion = (query, filename) => {
    const q = words(query);
    const f = words(fileName(filename));
    return C.OTHER_VERSION.some((w) => hasWord(f, w) && !hasWord(q, w));
  };

  /** Whether the query asks for a version (an edit, a remix, live…) the file
   * does not say it is (Anton 12.12: "Hanging On (edit)" came as the album version). */
  const versionMissing = (query, filename) => {
    const q = words(query);
    const f = words(fileName(filename));
    return C.OTHER_VERSION.some((w) => hasWord(q, w) && !hasWord(f, w));
  };

  /** Whether the file's own title (its name without the track number, the
   * artist before " - " and what is in brackets) is `title`, word for word. */
  const titleIs = (title, filename) => {
    const bare = outside(stemOf(fileName(filename)));
    const parts = bare.split(' - ');
    const last = parts[parts.length - 1];
    const w = (s) => words(s).trim();
    const mine = w(last).replace(/^[0-9 ]+/, '');
    return mine !== '' && mine === w(title);
  };

  /** Whether the file's own name holds the title: each of its words, or its
   * letters run together ("T.N.T." in "05 - TNT.flac", "Don't" in "Dont
   * Stop.mp3", "Rock and Roll" in "Rock & Roll.flac"). What is in brackets
   * in the title does not count. An empty title: any name. */
  const nameHoldsTitle = (title, filename) => {
    const norm = (s) => String(s).toLowerCase().replaceAll('ё', 'е').replaceAll('&', ' and ');
    const t0 = norm(bareTitle(title));
    const stem = norm(stemOf(fileName(filename)));
    const t = words(t0);
    if (t.trim() === '') return true;
    const n = words(stem);
    if (t.trim().split(' ').every((w) => hasWord(n, w))) return true;
    const run = (s) => [...s].filter((c) => ALNUM.test(c)).join('');
    const rt = run(t0);
    return rt !== '' && run(stem).includes(rt);
  };

  /** 3 hi-res lossless, 2 lossless, 1 lossy at 256 kbps and up, 0 the rest. */
  const tier = (q) => (q.hires ? 3 : q.lossless ? 2 : (q.kbps || 0) >= 256 ? 1 : 0);
  /** A lossy copy's bitrate in 32 kbps steps (320 > 256 > a 245 VBR…); 0 for lossless. */
  const lossyKbps = (q) => (q.lossless ? 0 : Math.floor((q.kbps || 0) / 32));
  /** A lossy copy's rate: 44.1 kHz first (ripped from a CD or a shop), then
   * 48 (often a video's sound, already lossy once), then one not said. */
  const lossyRate = (q) => (q.lossless || q.rate === 44100 ? 0 : q.rate === 48000 ? 1 : 2);
  /** A copy's place in the quality order (higher is better): the class, a
   * lossy copy's bitrate step, then 44.1 kHz before 48. */
  const qualityKey = (q) => [tier(q), lossyKbps(q), -lossyRate(q)];
  const standardRate = (q) => q.rate == null || C.RATES.includes(q.rate);

  const cmp = (a, b) => {
    for (let i = 0; i < a.length; i += 1) {
      const x = typeof a[i] === 'boolean' ? +a[i] : a[i];
      const y = typeof b[i] === 'boolean' ? +b[i] : b[i];
      if (x !== y) return x < y ? -1 : 1;
    }
    return 0;
  };

  /** The length most copies have (the median of the known ones), when at least two copies tell it. */
  const usualLength = (all) => {
    const d = all.map((c) => c.secs).filter((x) => x != null && x > 0).sort((a, b) => a - b);
    return d.length < 2 ? null : d[Math.floor(d.length / 2)];
  };
  /** Whether a length is not the usual one: more than 8 s and 5 % away. */
  const offLength = (d, usual) => Math.abs(d - usual) > Math.max(8, usual * 0.05);

  /** The copies in the order they are tried: quality class first, then the
   * asked version, a close name, a free slot, a short queue, a fast peer.
   * A copy at an odd or low sample rate is not offered at all. */
  const rank = (query, all) => {
    all = all.filter(standardRate);
    // A copy far longer or shorter than most copies is another song under
    // the same name (Anton 12.12: "Linkin Park/Hybrid Theory/Papercut.flac"
    // that held the 2:33 mash-up "Big Pimpin'/Papercut", not the 3:05 song).
    // With three or more copies agreeing on the length, it is not offered.
    const usual = usualLength(all);
    if (usual != null) {
      const agree = all.filter((c) => c.secs != null && !offLength(c.secs, usual)).length;
      if (agree >= 3) all = all.filter((c) => c.secs == null || !offLength(c.secs, usual));
    }
    const key = (c) => [
      // Of an unsure length (too few copies agree): a copy that differs goes last.
      usual != null && c.secs != null && offLength(c.secs, usual),
      // The asked version first, when a copy says it is that version.
      versionMissing(query, c.filename),
      // Another version (a remix, a mix, live…) is another song: the asked
      // one in MP3 before it in FLAC (13.12: "Cosmic Girl (Quasar Mix)").
      otherVersion(query, c.filename),
      -tier(c),
      // Lossy (MP3, AAC…): the higher bitrate first, then 44.1 kHz (a CD's rate) before 48 (Anton 13.12).
      -lossyKbps(c),
      lossyRate(c),
      (c.match ?? 1) < 0.8,
      // A free slot, then the queue's length class, then a line that is not slow.
      c.wait ?? 0,
      -(c.speed ?? 0),
    ];
    return all.map((c) => [key(c), c]).sort((a, b) => cmp(a[0], b[0])).map((p) => p[1]);
  };

  /** Whether the file is the track the file there is (Upgrade): its own
   * title word for word (what is in brackets aside), and the main artist's
   * every word in its path. */
  const sameTrack = (now, filename) => {
    const title = bareTitle(now.title || '');
    if (title !== '' && !titleIs(title, filename)) return false;
    const path = words(filename);
    return words(mainArtist(now.artist || '')).trim().split(' ')
      .filter((w) => w !== '' && [...w].length >= 2 && !C.ARTIST_FILLER.includes(w))
      .every((w) => hasWord(path, w));
  };
  /** Whether a copy's length (when known) is the file's. */
  const sameLength = (now, c) => (now.secs > 0 && c.secs != null ? !offLength(c.secs, now.secs) : true);

  /** The copies strictly better than the file a track has now, in their
   * order; Download again (`now.again`: the file there is broken, what it
   * claims is no floor) takes any copy of the recording. */
  const betterOnly = (query, ranked, now) => {
    const have = qualityKey(now);
    return ranked.filter((c) => !otherVersion(query, c.filename) && !versionMissing(query, c.filename)
      && sameTrack(now, c.filename) && sameLength(now, c) && (now.again || cmp(qualityKey(c), have) > 0));
  };

  /** A title as compared for the recording: lower case words, what is in
   * brackets and a credit ("feat. B") or a version after " - " aside. */
  const titleWords = (t) => {
    let s = bareTitle(t).toLowerCase();
    for (const sep of [' feat', ' ft.', ' ft ', ' featuring ', ' - ']) {
      const i = s.indexOf(sep);
      if (i >= 0) s = s.slice(0, i);
    }
    return s.split(NOT_ALNUM).filter(Boolean);
  };

  /** Whether a file's tag title names another recording than `asked`: it
   * holds the asked title and more ("A / B", a mash-up or a medley), or, both
   * in Latin letters, shares no word with it. A title only spelt otherwise
   * (another script, a typo) is not called another. */
  /** The groups in brackets: "A (B) [C]" → ["B", "C"]. */
  const bracketed = (t) => [...String(t).matchAll(/[([{]([^)\]}]*)[)\]}]/g)].map((m) => m[1]);

  const otherRecording = (asked, tag) => {
    // A bracket of the tag's the asked title does not have, naming a DJ's own thing.
    const askedWords = words(asked);
    if (bracketed(tag).some((g) => {
      const w = words(g);
      return C.DJ_THING.some((d) => hasWord(w, d) && !hasWord(askedWords, d));
    })) return true;
    const a = titleWords(asked);
    // A track number in the tag ("01 Song") says nothing of the recording.
    const t = titleWords(tag).filter((w) => !/^[0-9]+$/.test(w) || a.includes(w));
    if (a.length === 0 || t.length === 0 || a.join(' ') === t.join(' ')) return false;
    // The title again on both sides of a bracket ("Song (Maxi-Version) Song")
    // is the song, not a medley (Anton 1.1.2027: a right copy was thrown away
    // and a second one fetched). A title only repeated is another song ("New
    // York, New York"), and so is one whose bracket names a remix not asked for.
    const sides = String(tag).split(/[([{][^)\]}]*[)\]}]/).map(titleWords).filter((w) => w.length);
    if (sides.length > 1 && sides.every((w) => w.join(' ') === a.join(' '))) {
      return bracketed(tag).some((g) => C.OTHER_VERSION.some((v) => hasWord(words(g), v) && !hasWord(askedWords, v)));
    }
    if (a.every((w) => t.includes(w))) return t.length > a.length;
    const latin = (v) => v.every((w) => /^[\x00-\x7f]*$/.test(w));
    return latin(a) && latin(t) && !a.some((w) => t.includes(w));
  };

  const indexed = (list) => (list || []).map((c, i) => ({ ...c, i }));

  /** The copies a search found, as the indexes of those to try in their
   * order (`ranked`), and of those better than the file there is when it is
   * an Upgrade or Download again (`better`, else null).
   * `whole`: the title searched without a word (or alone) — the file's own
   * title must be it; else `title`: the file's name must hold it. */
  rules.courier_choose = ({ query, title, whole, now, list }) => {
    let all = indexed(list);
    if (whole != null) all = all.filter((c) => titleIs(whole, c.filename));
    // The title's words anywhere in the path are not enough either (Anton
    // 20.12: "AC/DC Highway to Hell" came as "Beating Around the Bush", a
    // 24/192 copy in a folder of the album "Highway to Hell"): the file's name holds the title.
    else if (title) all = all.filter((c) => nameHoldsTitle(title, c.filename));
    all = all.filter((c) => !notTheSong(query, c.filename));
    const ranked = rank(query, all);
    const better = now ? betterOnly(query, ranked, now) : null;
    return { ranked: ranked.map((c) => c.i), better: better && better.map((c) => c.i) };
  };

  /** An album folder's copies of a track: the indexes of those tried (a standard rate, the first few). */
  rules.courier_album = ({ list }) => indexed(list).filter(standardRate).slice(0, C.ALBUM_FOLDERS_TRIED).map((c) => c.i);

  rules.courier_other_recording = ({ asked, tag }) => otherRecording(asked, tag);

  // Single rules, for Rust's tests of them.
  rules.courier_title_is = ({ title, filename }) => titleIs(title, filename);
  rules.courier_name_holds_title = ({ title, filename }) => nameHoldsTitle(title, filename);
  rules.courier_not_the_song = ({ query, filename }) => notTheSong(query, filename);
  rules.courier_other_version = ({ query, filename }) => otherVersion(query, filename);
  rules.courier_same_track = ({ now, filename }) => sameTrack(now, filename);
  rules.courier_quality = (q) => ({ tier: tier(q), lossyKbps: lossyKbps(q), lossyRate: lossyRate(q), standard: standardRate(q) });

  rules._.courier = { words, hasWord, bareTitle, mainArtist, titleIs, nameHoldsTitle, otherVersion, versionMissing, rank, constants: C };
})();
