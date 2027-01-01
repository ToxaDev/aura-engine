// The Organizer of the live demo: a folder of badly named files (Modern
// Talking's hits, as the demo's player plays them, and the invented albums
// of the demo's library), heard, looked up and planned the way the app's
// Organizer does it (aura-organizer), answering the page's commands
// (lib_org_*) with the shapes the app's backend gives. Nothing is real:
// the moves, the history and the Recycle Bin live in this page.

const NOW = () => Math.floor(Date.now() / 1000);

// release: [album artist, album, year, kind, tracks, confidence, others]
const RELEASES = {
  'mt-she': ['Modern Talking', 'Special Hit Edition', 2015, 'Compilation', 5, 0.97, []],
  'mv-gh': ['Mara Velle', 'Glass Harbour', 2019, 'Album', 6, 0.94, []],
  'kt-nt': ['Kasimir Trio', 'Night Train', 2020, 'Album', 5, 0.78, [
    { release: 'kt-nt-live', releaseGroup: 'kt-nt-live-g', album: 'Night Train (Live at the Blue Room)', kind: 'Live', date: '2021-03-12', fits: true },
    { release: 'kt-nt-dlx', releaseGroup: 'kt-nt-dlx-g', album: 'Night Train (Deluxe Edition)', kind: 'Album', date: '2020-11-06', fits: true },
  ]],
  'na-ac': ['Neon Atlas', 'Afterglow City', 2024, 'Album', 5, 0.99, []],
};

// [from (in the music folder), release, track, title, what the tags said, how it was found, ext]
const FILES = [
  ['Incoming/MT/01 youre my heart youre my soul.flac', 'mt-she', 1, "You're My Heart, You're My Soul",
    { title: 'youre my heart youre my soul', artist: 'Modern Talking' }, 'sound'],
  ['Incoming/MT/track02.flac', 'mt-she', 2, '30th Anniversary Megamix', {}, 'sound'],
  ['Incoming/modern talking - lonely tears in chinatown.flac', 'mt-she', 3, 'Lonely Tears In Chinatown',
    { title: 'lonely tears in chinatown', artist: 'modern talking' }, 'sound'],
  ['Incoming/MT/04-princess_of_the_night.flac', 'mt-she', 4, 'Princess Of The Night', { title: '04-princess_of_the_night' }, 'sound'],
  ['Incoming/MT/Diamonds Never Made A Lady (Remastered).flac', 'mt-she', 5, 'Diamonds Never Made A Lady',
    { title: 'Diamonds Never Made A Lady (Remastered)', artist: 'Modern Talking', album: 'Hits', year: '2001' }, 'sound'],
  ['Incoming/old phone/Lonely Tears In Chinatown.mp3', 'mt-she', 3, 'Lonely Tears In Chinatown',
    { title: 'Lonely Tears In Chinatown', artist: 'Modern Talking' }, 'sound', 'dup'],
  ...['Glass Harbour', 'Salt on the Strings', 'Lantern Bay', 'Undertow', 'Blue Hour', 'Home by the Water'].map((t, i) => [
    `Incoming/Mara Velle - Glass Harbor [FLAC]/${String(i + 1).padStart(2, '0')} - ${t}.flac`, 'mv-gh', i + 1, t,
    { title: t, artist: 'mara velle', album: 'Glass Harbor', track: String(i + 1) }, 'tags']),
  ...['Night Train', 'Platform Nine', 'Sleeper Car', 'Border Lights', 'Morning Station'].map((t, i) => [
    `Incoming/jazz/kasimir/${i + 1}.flac`, 'kt-nt', i + 1, t, i === 0 ? { title: 'Night Train (live?)' } : {}, i < 2 ? 'search' : 'sound']),
  ...['Afterglow City', 'Midnight Freeway', 'Chrome Rain', 'Arcade Heart', 'Skyline'].map((t, i) => [
    `Neon Atlas/2024 - Afterglow City/${String(i + 1).padStart(2, '0')}. ${t}.flac`, 'na-ac', i + 1, t,
    { title: t, artist: 'Neon Atlas', album: 'Afterglow City', albumArtist: 'Neon Atlas', year: '2024', track: String(i + 1) }, 'tags', 'here']),
  ['Incoming/rec_2019_11_02.wav', null, 0, '', {}, null],
  ['Incoming/untitled 7.flac', null, 0, '', { title: 'untitled 7' }, null],
];

const pad = n => String(n).padStart(2, '0');
const safe = s => String(s).replace(/[\\/:*?"<>|]/g, '_');
const placeOf = (rel, track, title, ext) => {
  const [aa, album, year] = RELEASES[rel];
  return `${safe(aa)}/${year} - ${safe(album)}/${pad(track)}. ${safe(title)}.${ext}`;
};

function entries() {
  return FILES.map(([from, rel, track, title, was, via, mark]) => {
    const ext = from.split('.').pop();
    if (!rel) return { from, to: null, state: 'unknown', choice: null, was: { title: was.title || '', artist: '', album: '', albumArtist: '', year: '', track: 0, art: false } };
    const [aa, album, year, kind, tracks, conf, others] = RELEASES[rel];
    const choice = { recording: `${rel}-r${track}`, release: rel, releaseGroup: rel + '-g', kind, title, artist: aa, album, albumArtist: aa,
      year, track, tracks, disc: 1, confidence: mark === 'dup' ? 0.95 : conf - (track % 3) * 0.004, others };
    const to = placeOf(rel, track, title, ext);
    const e = { from, to, state: conf < 0.85 ? 'check' : 'ready', choice, via,
      was: { title: was.title || '', artist: was.artist || '', album: was.album || '', albumArtist: was.albumArtist || '', year: was.year || '', track: Number(was.track) || 0, art: false } };
    if (mark === 'dup') { e.state = 'duplicate'; e.sameAs = placeOf(rel, track, title, 'flac'); e.to = null; }
    if (mark === 'here') e.state = 'inPlace';
    return e;
  });
}

export function createOrganizer({ root, emit }) {
  const all = entries();
  let job = { phase: 'done', scope: root, moving: false, files: all.length, printed: all.length, looked: all.length,
    found: all.filter(e => e.choice).length, moved: 0, albums: 0, coversFound: 0, coversMissing: 0, problems: 0,
    started: NOW() - 3600, workS: 94 };
  let plan = null, history = [], hseq = 0, cleaned = false, timer = 0;

  function counts(list) {
    const c = s => list.filter(e => e.state === s && !e.applied).length;
    return { ready: c('ready'), check: c('check'), unknown: c('unknown'), duplicate: c('duplicate'), inPlace: c('inPlace'), moved: job.moved };
  }
  function makePlan(list, final) {
    const albums = new Set(list.filter(e => e.applied).map(e => e.choice.release)).size;
    plan = {
      root, scope: job.scope, made: NOW(), final, moving: job.moving || list.some(e => e.applied), target: root,
      report: { files: job.files, found: job.found, notFound: Math.max(0, job.looked - job.found), started: job.started, workS: job.workS,
        moved: job.moved, albums, coversFound: albums, coversMissing: 0, problems: 0 },
      problems: [], entries: list, counts: counts(list),
    };
  }
  makePlan(all, true);

  const tell = () => emit && emit('library-org', { phase: job.phase });

  // a run: heard and looked up folder by folder, each file a moment
  function scan(scope, moving) {
    clearTimeout(timer);
    for (const e of all) { delete e.applied; }
    job = { phase: 'looking', scope, moving: !!moving, files: all.length, printed: 0, looked: 0, found: 0, moved: 0, albums: 0,
      coversFound: 0, coversMissing: 0, problems: 0, started: NOW(), workS: 0, etaS: 20 };
    plan = null;
    const t0 = Date.now();
    const step = () => {
      const s = (Date.now() - t0) / 1000;
      job.workS = Math.round(s);
      job.printed = Math.min(all.length, Math.floor(s * 2.4));
      job.looked = Math.min(job.printed, Math.floor(Math.max(0, s - 0.8) * 1.9));
      const seen = all.slice(0, job.looked);
      job.found = seen.filter(e => e.choice).length;
      job.etaS = Math.max(1, Math.round((all.length - job.looked) / 1.9));
      // moving as found: an album found for sure goes in place once its last file is looked up
      if (job.moving) for (const rel of Object.keys(RELEASES)) {
        const files = all.filter(e => e.choice?.release === rel && e.state === 'ready');
        if (files.length && files.every(e => seen.includes(e)) && !files[0].applied) {
          for (const e of files) e.applied = true;
          job.moved += files.length; job.albums++; job.coversFound++;
          history.unshift({ id: ++hseq, at: NOW(), title: `${RELEASES[rel][0]} — ${RELEASES[rel][1]}`, files: files.length, state: 'done', to: root + '\\' + files[0].to.replace(/\/[^/]*$/, '').replace(/\//g, '\\'), rel });
        }
      }
      makePlan(seen, false);
      if (job.looked >= all.length) {
        job.phase = 'done'; delete job.etaS;
        makePlan(all, true);
        tell();
        return;
      }
      timer = setTimeout(step, 400);
    };
    timer = setTimeout(step, 300);
    return { ...job };
  }

  // moving a finished plan: album by album
  function apply(releases) {
    const rels = (releases && releases.length ? releases : Object.keys(RELEASES))
      .filter(rel => all.some(e => e.choice?.release === rel && !e.applied && (e.state === 'ready' || (releases && e.state === 'check'))));
    if (!rels.length) return { ...job };
    clearTimeout(timer);
    const todo = rels.map(rel => all.filter(e => e.choice?.release === rel && !e.applied && (e.state === 'ready' || e.state === 'check')));
    const n = todo.reduce((s, l) => s + l.length, 0);
    job = { ...job, phase: 'moving', files: n, looked: 0, printed: 0 };
    let k = 0;
    const step = () => {
      const files = todo[k++];
      for (const e of files) e.applied = true;
      job.looked += files.length; job.printed = job.looked;
      job.moved += files.length; job.albums++; job.coversFound++;
      const rel = files[0].choice.release;
      history.unshift({ id: ++hseq, at: NOW(), title: `${RELEASES[rel][0]} — ${RELEASES[rel][1]}`, files: files.length, state: 'done',
        to: root + '\\' + files[0].to.replace(/\/[^/]*$/, '').replace(/\//g, '\\'), rel });
      cleaned = false;
      if (k >= todo.length) { job.phase = 'moved'; makePlan(all, true); tell(); return; }
      makePlan(all, true);
      timer = setTimeout(step, 900);
    };
    timer = setTimeout(step, 700);
    return { ...job };
  }

  function undo(ids) {
    let back = 0;
    for (const h of history) {
      if (h.state === 'undone' || (ids && !ids.includes(h.id))) continue;
      h.state = 'undone';
      for (const e of all) if (e.choice?.release === h.rel && e.applied) { delete e.applied; back++; }
    }
    job.moved = all.filter(e => e.applied).length;
    job.albums = new Set(all.filter(e => e.applied).map(e => e.choice.release)).size;
    if (job.phase === 'moved' && !job.moved) job.phase = 'done';
    makePlan(all, true);
    return { back, failed: [] };
  }

  const leftovers = () => (cleaned || !all.some(e => e.applied) ? [] : [
    { path: `${root}\\Incoming\\MT`, bytes: 412_311, files: 3, examples: ['folder.jpg', 'desktop.ini', 'MT.m3u'] },
    { path: `${root}\\Incoming\\Mara Velle - Glass Harbor [FLAC]`, bytes: 1_204_118, files: 2, examples: ['scan01.jpg', 'Glass Harbor.log'] },
    { path: `${root}\\Incoming\\jazz\\kasimir`, bytes: 0, files: 0, examples: [] },
  ].filter(f => (f.path.includes('kasimir') ? all.filter(e => e.choice?.release === 'kt-nt').every(e => e.applied)
    : f.path.includes('Mara') ? all.filter(e => e.choice?.release === 'mv-gh').every(e => e.applied)
      : all.filter(e => e.choice?.release === 'mt-she' && e.state === 'ready').every(e => e.applied))));

  return {
    invoke(cmd, a = {}) {
      switch (cmd) {
        case 'lib_org_status': return { ...job };
        case 'lib_org_plan': return plan ? JSON.parse(JSON.stringify(plan)) : null;
        case 'lib_org_scan': return scan(a.scope || root, a.moving);
        case 'lib_org_cancel': clearTimeout(timer); if (job.phase === 'looking' || job.phase === 'moving') { job.phase = 'cancelled'; delete job.etaS; } return null;
        case 'lib_org_apply': return apply(a.releases);
        case 'lib_org_history': return history.map(({ rel, ...h }) => h);
        case 'lib_org_undo': return undo(a.ids);
        case 'lib_org_newlib': return { files: 0, root };
        case 'lib_org_merge': return { moved: 0, stayed: [] };
        case 'lib_org_leftovers': return leftovers();
        case 'lib_org_clean': {
          const l = leftovers(); cleaned = true;
          return { moved: l.length, bytes: l.reduce((s, f) => s + f.bytes, 0), skipped: [] };
        }
        default: return null;
      }
    },
  };
}
