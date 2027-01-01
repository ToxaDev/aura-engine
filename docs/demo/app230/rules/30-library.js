// 30-library.js: the music library's rules (crates/aura-core/src/library).
// Rust scans the folders, reads the tags and keeps the index; these decide
// which files are one album, which tracks are copies of one and which copy
// is the main one, when a name found by sound is shown, what counts as a
// play and how My Top is ranked. Rust calls them once per grouping or page
// with arrays, never once per file.

(() => {
    const lib = {};

    // ── Albums (index.rs) ───────────────────────────────────────────────

    // "CD1", "Disc 2", "disk 3": one disc of an album whose folder is the one up.
    lib.discFolder = (name) => {
        const n = String(name).toLowerCase();
        const p = ['cd', 'disc', 'disk'].find((x) => n.startsWith(x));
        if (p === undefined) return false;
        const r = n.slice(p.length).replace(/^[ _\-.]+/, '');
        return r.length > 0 && /^[0-9]+$/.test(r);
    };

    // Album: its folder (the one above a "CD1") and its album tag. Each track
    // gives its folder (`dir`), that folder's name (`name`), the folder up
    // (`up`, null at the top) and its album tag; the answer is each track's
    // album key and whether its album's folder is the one up.
    rules.library_album_keys = ({ t }) => {
        const keys = new Array(t.length);
        const up = new Array(t.length);
        for (let i = 0; i < t.length; i++) {
            const x = t[i];
            const u = x.up != null && lib.discFolder(x.name);
            const dir = u ? x.up : x.dir;
            keys[i] = dir.toLowerCase() + '\0' + String(x.album || '').toLowerCase();
            up[i] = u;
        }
        return { keys, up };
    };

    // An album card's title, artist and year from its tracks (in disc and
    // track order): the album tag, else the folder's name; the album artist,
    // else the one artist of all its tracks, else "Various Artists"; the
    // first year.
    rules.library_album_names = ({ albums }) =>
        albums.map(({ folder, t }) => {
            const first = t[0] || {};
            const title = first.album ? first.album : folder;
            const pick = (k) => {
                const x = t.find((y) => y[k]);
                return x ? x[k] : null;
            };
            let artist = pick('aa');
            if (artist === null) {
                const a = [...new Set(t.map((y) => y.ar).filter((s) => s))];
                artist = a.length === 0 ? '' : a.length === 1 ? a[0] : 'Various Artists';
            }
            return { title, artist, year: pick('year') || '' };
        });

    // The words of a search: every one must be somewhere in what is searched.
    rules.library_search_words = ({ q }) =>
        String(q || '').toLowerCase().split(/\s+/).filter((w) => w.length > 0);

    // ── Copies (dupes.rs) ───────────────────────────────────────────────
    //
    // 1. An exact copy: the same name (artist and title from the tags, else
    //    the file's name without its track number), the same kind of file,
    //    rate, bits and channels, the same size to the byte, and a length
    //    within half a second.
    // 2. The same audio with other tags: FLAC files whose STREAMINFO MD5 of
    //    the audio is the same (and the format), but whose sizes differ.
    // 3. Another version: the same name, a length within two seconds, another
    //    kind of file or rate. Not a copy: never hidden, only told on the
    //    Duplicates page.
    //
    // A track's facts: s (the file's name without extension), ti, ar (title
    // and artist tags), e (extension, lower case), r, b, c (rate, bits,
    // channels), z (size), d (length, s), m (FLAC MD5, "" without one).

    // Lengths within this are the same track (an exact copy).
    const SAME_S = 0.5;
    // Lengths within this are the same song (another version).
    const VERSION_S = 2.0;

    const norm = (s) => String(s || '').split(/\s+/).filter((w) => w).join(' ').toLowerCase();

    // "01 - Numb", "01. Numb", "13 Numb" → "Numb". A name that is only a
    // number, or one starting with a year ("1979 …"), stays as it is.
    lib.stripNumber = (s) => {
        const digits = (/^[0-9]*/.exec(s) || [''])[0].length;
        if (digits === 0 || digits > 3) return s;
        const rest = s.slice(digits);
        if (!/^[ \-._]/.test(rest)) return s;
        const r = rest.replace(/^[ \-._]+/, '');
        return r === '' ? s : r;
    };

    // Artist and title as the library names a song: from the tags, else the
    // file's name without its number. The folder is not in it.
    lib.nameKey = (x) => {
        const title = !x.ti || x.ti === x.s ? lib.stripNumber(x.s || '') : x.ti;
        return norm(x.ar) + '\0' + norm(title);
    };

    // Everything an exact copy shares but the length.
    lib.exactKey = (x) => [lib.nameKey(x), x.e, x.r, x.b, x.c, x.z].join('\0');

    const md5Of = (x) => (x.m && /[^0]/.test(x.m) ? x.m : null);

    // Runs of `idx` (sorted by length) whose neighbours are within `within` s.
    const byLength = (t, idx, within) => {
        const s = idx.slice().sort((a, b) => t[a].d - t[b].d);
        const out = [];
        for (const i of s) {
            const run = out[out.length - 1];
            if (run && t[i].d - t[run[run.length - 1]].d <= within) run.push(i);
            else out.push([i]);
        }
        return out;
    };

    const groupBy = (n, keyOf) => {
        const m = new Map();
        for (let i = 0; i < n; i++) {
            const k = keyOf(i);
            if (k === null) continue;
            let v = m.get(k);
            if (!v) m.set(k, (v = []));
            v.push(i);
        }
        return m;
    };

    // The sets of copies (steps 1 and 2): each track's facts in, the sets
    // (two tracks or more, in track order, by their first) out, and each
    // track's exact class (tracks of one class and a length within 0.5 s are
    // exact copies).
    rules.library_dupe_sets = ({ t }) => {
        const n = t.length;
        const parent = Array.from({ length: n }, (_, i) => i);
        const find = (i) => {
            let r = i;
            while (parent[r] !== r) r = parent[r];
            while (parent[i] !== r) {
                const nx = parent[i];
                parent[i] = r;
                i = nx;
            }
            return r;
        };
        const join = (a, b) => {
            a = find(a);
            b = find(b);
            if (a !== b) parent[b] = a;
        };
        // 1. Exact copies.
        const ek = new Array(n);
        const byExact = groupBy(n, (i) => lib.exactKey(t[i]));
        for (const idx of byExact.values()) {
            for (const i of idx) ek[i] = idx[0];
            if (idx.length < 2) continue;
            for (const run of byLength(t, idx, SAME_S)) for (let k = 1; k < run.length; k++) join(run[k - 1], run[k]);
        }
        // 2. The same audio (FLAC MD5), the same format.
        const byMd5 = groupBy(n, (i) => {
            const m = md5Of(t[i]);
            return m === null ? null : [m, t[i].r, t[i].b, t[i].c].join('\0');
        });
        for (const idx of byMd5.values()) for (let k = 1; k < idx.length; k++) join(idx[k - 1], idx[k]);
        const sets = [...groupBy(n, (i) => find(i)).values()].filter((v) => v.length > 1);
        sets.sort((a, b) => a[0] - b[0]);
        return { sets, ek };
    };

    // Of each set the main copy (shown, played and kept), the albums folded
    // into another's card, and the other versions (step 3).
    //
    // In: t (each track's facts as above, and: dsd, added, path, pl (the
    // path's length), pref (in the preferred folder), conv (our conversions
    // beside it), al (its album)), ek and sets (library_dupe_sets), albums
    // (n (tracks), cover, added, fl (the folder's length), pref).
    // Out: groups [{ m (members), main, exact }], twins [{ main, copies,
    // exact }], versions [[tracks]].
    rules.library_dupes = ({ t, ek, sets, albums }) => {
        const exact = (a, b) => ek[a] === ek[b] && Math.abs(t[a].d - t[b].d) <= SAME_S;
        const cmp = (x, y) => (x === y ? 0 : x < y ? -1 : 1);
        // Which copy stays: ① has our conversions beside it, ② in the
        // preferred folder, ③ its album is fuller / has a cover, ④ came
        // earlier, ⑤ the shorter path. > 0: `a` is the better one.
        const better = (a, b) => {
            const A = t[a], B = t[b];
            return (
                cmp(A.conv > 0, B.conv > 0) ||
                cmp(!!A.pref, !!B.pref) ||
                cmp(albums[A.al].n, albums[B.al].n) ||
                cmp(!!albums[A.al].cover, !!albums[B.al].cover) ||
                cmp(B.added, A.added) ||
                cmp(B.pl, A.pl) ||
                cmp(B.path, A.path)
            );
        };
        const groups = sets.map((m) => {
            let main = m[0];
            for (const x of m.slice(1)) if (better(x, main) >= 0) main = x;
            return { m, main, exact: m.every((x) => exact(x, m[0])) };
        });
        const groupOf = new Map();
        groups.forEach((g, k) => g.m.forEach((x) => groupOf.set(x, k)));

        // Albums whose every track is a copy of another album's: the fuller
        // (then the better) album first takes in the ones it covers.
        const tracksOf = albums.map(() => []);
        t.forEach((x, i) => tracksOf[x.al].push(i));
        const rank = (a) => {
            const al = albums[a];
            return [al.n, tracksOf[a].some((i) => t[i].conv > 0), !!al.pref, !!al.cover, -al.added, -al.fl];
        };
        const ranks = albums.map((_, a) => rank(a));
        const order = albums.map((_, a) => a);
        order.sort((x, y) => {
            const X = ranks[x], Y = ranks[y];
            for (let k = 0; k < X.length; k++) {
                const c = cmp(Y[k], X[k]);
                if (c) return c;
            }
            return 0;
        });
        const twins = [];
        const albumTwin = new Map();
        const done = new Set();
        for (const v of order) {
            if (albumTwin.has(v)) continue;
            done.add(v);
            const covered = new Map();
            for (const i of tracksOf[v]) {
                const g = groupOf.get(i);
                if (g === undefined) continue;
                for (const m of groups[g].m) {
                    const a = t[m].al;
                    if (a === v) continue;
                    let s = covered.get(a);
                    if (!s) covered.set(a, (s = new Set()));
                    s.add(m);
                }
            }
            const copies = [...covered]
                .filter(([a, s]) => !done.has(a) && !albumTwin.has(a) && s.size === albums[a].n)
                .map(([a]) => a)
                .sort((a, b) => a - b);
            if (copies.length === 0) continue;
            let exactAll = true;
            for (const a of copies) {
                for (const i of tracksOf[a]) {
                    const g = groups[groupOf.get(i)];
                    // The main copy is the one in the album shown.
                    const mate = g.m.find((m) => t[m].al === v);
                    if (mate !== undefined) {
                        g.main = mate;
                        exactAll = exactAll && exact(i, mate);
                    }
                }
            }
            const k = twins.length;
            albumTwin.set(v, k);
            for (const a of copies) {
                albumTwin.set(a, k);
                done.add(a);
            }
            twins.push({ main: v, copies, exact: exactAll });
        }

        const hidden = new Array(t.length).fill(false);
        for (const g of groups) for (const m of g.m) hidden[m] = m !== g.main;

        // 3. Other versions: one song in other formats (the main copies only).
        const byName = groupBy(t.length, (i) => {
            if (hidden[i]) return null;
            const k = lib.nameKey(t[i]);
            return k.endsWith('\0') ? null : k;
        });
        const fmt = (i) => [t[i].e, t[i].r, t[i].b, t[i].dsd || ''].join('\0');
        const versions = [];
        for (const v of byName.values()) {
            if (v.length < 2) continue;
            for (const run of byLength(t, v, VERSION_S)) {
                if (run.length > 1 && run.some((i) => fmt(i) !== fmt(run[0]))) versions.push(run);
            }
        }
        versions.sort((a, b) => a[0] - b[0]);
        return { groups, twins, versions };
    };

    // For the Rust tests of the name rules.
    rules.library_name_key = (x) => lib.nameKey(x);
    rules.library_strip_number = ({ s }) => lib.stripNumber(s);

    // ── Names found by sound (names.rs) ─────────────────────────────────

    // Below this sureness a match is not shown.
    const SURE = 0.8;
    rules.library_names_sure = () => SURE;

    // Words of a name, lower case, for comparing.
    const words = (s) =>
        String(s || '')
            .split(/[^\p{Alphabetic}\p{N}]+/u)
            .filter((w) => w)
            .map((w) => w.toLowerCase());

    // Whether names found for a track agree with its own tags: when the tags
    // look like proper tags (not a file's name, not "Unknown Artist") the
    // names must share a word with the tags' artist. A match by sound can be
    // wrong (Anton 24.12: Closer by The Chainsmokers named "Yeah 3×" by
    // Chris Brown, at 0.81).
    lib.fits = (n, title, artist) => {
        title = String(title || '');
        artist = String(artist || '');
        const a = artist.toLowerCase();
        const proper =
            title.trim() !== '' &&
            a.trim() !== '' &&
            !title.includes('_') &&
            !artist.includes('_') &&
            !a.includes('unknown') &&
            !a.includes('various');
        if (!proper) return true;
        const mine = words(artist);
        return words(n.artist).some((w) => mine.includes(w));
    };

    // The title to show: MusicBrainz's, without a version in brackets the
    // file's own title does not name ("Ayo Technology (radio edit)" for a file
    // called "Ayo Technology": the sound matched several takes of the song,
    // the version is not known).
    lib.shownTitle = (mb, file) => {
        mb = String(mb || '');
        const low = String(file || '').toLowerCase();
        let out = '';
        let rest = mb;
        for (;;) {
            const i = rest.search(/[([]/);
            if (i < 0) break;
            const close = rest[i] === '(' ? ')' : ']';
            const j = rest.indexOf(close, i);
            if (j < 0) break;
            const inner = rest.slice(i + 1, j).trim().toLowerCase();
            out += rest.slice(0, i);
            if (inner !== '' && low.includes(inner)) out += rest.slice(i, j + 1);
            rest = rest.slice(j + 1);
        }
        out += rest;
        const t = out.split(/\s+/).filter((w) => w).join(' ');
        return t === '' ? mb : t;
    };

    rules.library_names_fits = ({ n, title, artist }) => lib.fits(n, title, artist);
    rules.library_names_title = ({ mb, file }) => lib.shownTitle(mb, file);

    // The names to show for tracks: each item the names found (title,
    // artist, sure) and the file's own title and artist; the answer per item
    // the title to show, or null when the names are not shown.
    // Asked for the whole library at each search: the answers are kept.
    const shown = new Map();
    rules.library_names_shown = ({ items }) =>
        items.map(({ n, title, artist }) => {
            if (!n || !(n.sure >= SURE)) return null;
            const k = `${n.title}\u0001${n.artist}\u0001${title}\u0001${artist}`;
            let v = shown.get(k);
            if (v === undefined) {
                v = lib.fits(n, title, artist) ? lib.shownTitle(n.title, title) : null;
                if (shown.size >= 20000) shown.clear();
                shown.set(k, v);
            }
            return v;
        });

    // ── Plays (plays.rs) ────────────────────────────────────────────────

    // Seconds of sound that make a play (Anton 08.12).
    const PLAY_S = 30.0;
    const DAY = 86400;

    // One look at what is heard, `dt` seconds after the last: a play is a
    // track heard for 30 s of its sound (pauses and jumps do not count, a
    // repeat from the start is a new play), a skip is one left before that.
    // In: the listening so far (cur [track, path] or null, pos, heard,
    // counted) and now ([track, path, second, state 0 = playing] or null).
    // Out: the listening after, ev ([["play" | "skip", path]]) and gained
    // (seconds of sound heard since the last look).
    rules.library_plays_tick = ({ cur, pos, heard, counted, now, dt }) => {
        const st = { cur, pos, heard, counted };
        const ev = [];
        const end = () => {
            if (st.cur) {
                if (!st.counted && st.heard >= 1.0) ev.push(['skip', st.cur[1]]);
                st.cur = null;
            }
            st.heard = 0;
            st.counted = false;
        };
        if (!now) {
            end();
            return { ...st, ev, gained: 0 };
        }
        const [track, path, p, state] = now;
        const same = !!st.cur && st.cur[0] === track && st.cur[1] === path;
        // Back to the start of the same track (a repeat): a new listening.
        const again = same && p + 5.0 < st.pos && p < 3.0;
        if (!same || again) {
            end();
            return { cur: [track, path], pos: p, heard: 0, counted: false, ev, gained: 0 };
        }
        let gained = 0;
        const d = p - st.pos;
        st.pos = p;
        if (state === 0 && d > 0 && d <= dt * 2.0 + 0.5) {
            st.heard += d;
            gained = d;
        }
        if (!st.counted && st.heard >= PLAY_S) {
            st.counted = true;
            ev.push(['play', path]);
        }
        return { ...st, ev, gained };
    };

    // The chart for a period of `period` seconds ending `now` (null: all
    // time): each track's plays and its place in the period before (all time:
    // a week ago), for the arrows. `tracks`: [{ p (path), plays, skips,
    // last, times }].
    rules.library_plays_top = ({ now, period, limit, tracks }) => {
        const last = new Map(tracks.map((t) => [t.p, t.last]));
        const inWin = (t, a, b) => t.times.filter((x) => x >= a && x < b).length;
        const counts = (win) =>
            tracks
                .map((t) => [t.p, win ? inWin(t, win[0], win[1]) : t.plays])
                .filter((x) => x[1] > 0)
                .sort((a, b) => b[1] - a[1] || last.get(b[0]) - last.get(a[0]));
        let cur, prev;
        if (period != null) {
            const p = Math.min(period, now);
            cur = counts([now - p, now + 1]);
            prev = counts([Math.max(0, now - 2 * period), now - p]);
        } else {
            const week = Math.max(0, now - 7 * DAY);
            prev = tracks
                .map((t) => [t.p, t.plays - Math.min(t.times.filter((x) => x >= week).length, t.plays)])
                .filter((x) => x[1] > 0)
                .sort((a, b) => b[1] - a[1]);
            cur = counts(null);
        }
        const was = new Map(prev.map(([p], i) => [p, i + 1]));
        const by = new Map(tracks.map((t) => [t.p, t]));
        return cur.slice(0, limit).map(([p, n], i) => {
            const r = by.get(p);
            return { path: p, plays: n, all: r.plays, skips: r.skips, last: r.last, rank: i + 1, was: was.has(p) ? was.get(p) : null };
        });
    };

    rules._.library = lib;
})();
