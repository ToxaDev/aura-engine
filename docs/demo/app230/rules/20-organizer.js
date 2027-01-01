// 20-organizer.js: the library Organizer's rules (crates/aura-organizer and
// aura-core's library/organizer.rs, apply.rs call them): where a file goes
// (folder layout, file name templates, what a name may hold), what junk years
// of downloads leave in names and tags, which release a file belongs to, the
// sort plan, and what counts as music in a folder left behind.
// The network, the fingerprints, moving files and the Recycle Bin stay in Rust.
(() => {
    'use strict';

    // ---- text helpers (as Rust's char rules have them) ----

    // Rust's White_Space (split_whitespace, trim).
    const WS = '\\t\\n\\v\\f\\r \\u0085\\u00a0\\u1680\\u2000-\\u200a\\u2028\\u2029\\u202f\\u205f\\u3000';
    const WS_RE = new RegExp('[' + WS + ']+', 'u');
    const WS_ONE = new RegExp('^[' + WS + ']$', 'u');
    const isWs = (c) => WS_ONE.test(c);
    const isAlpha = (c) => /^\p{Alphabetic}$/u.test(c);
    const isAlnum = (c) => /^[\p{Alphabetic}\p{N}]$/u.test(c);
    const isDigit = (c) => c >= '0' && c <= '9';
    const isControl = (c) => /^\p{Cc}$/u.test(c);
    const words = (s) => s.split(WS_RE).filter((w) => w !== '');
    const trimWs = (s) => trimWith(s, isWs);
    const trimStartWith = (s, f) => {
        const a = Array.from(s);
        let i = 0;
        while (i < a.length && f(a[i])) i++;
        return a.slice(i).join('');
    };
    const trimEndWith = (s, f) => {
        const a = Array.from(s);
        let j = a.length;
        while (j > 0 && f(a[j - 1])) j--;
        return a.slice(0, j).join('');
    };
    const trimWith = (s, f) => trimEndWith(trimStartWith(s, f), f);
    // Rust's str::trim_end_matches with a string: every copy at the end.
    const trimEndStr = (s, t) => {
        while (t && s.endsWith(t)) s = s.slice(0, -t.length);
        return s;
    };
    // Rust's u32 parse: digits, an optional "+".
    const parseU32 = (s) => (/^\+?[0-9]+$/.test(s) ? Number(s.replace('+', '')) : null);
    // Rust's String order (UTF-8 bytes = code points).
    const cmpStr = (a, b) => {
        const x = Array.from(a), y = Array.from(b);
        for (let i = 0; i < Math.min(x.length, y.length); i++) {
            const d = x[i].codePointAt(0) - y[i].codePointAt(0);
            if (d) return d < 0 ? -1 : 1;
        }
        return x.length - y.length < 0 ? -1 : x.length > y.length ? 1 : 0;
    };
    // f64::total_cmp for the numbers we have (no NaN).
    const cmpNum = (a, b) => (a < b ? -1 : a > b ? 1 : 0);
    const pad2 = (n) => String(n).padStart(2, '0');

    // ---- names: folder and file names from tags ----

    /** How a release is laid out under the music folder (`/` between folders). */
    const LAYOUT = {
        album: '{albumartist}/{year} - {album}/{track}. {title}',
        single: '{albumartist}/Singles/{year} - {title}',
        compilation: 'Various Artists/{year} - {album}/{track}. {artist} - {title}',
    };
    const RESERVED = ['CON', 'PRN', 'AUX', 'NUL', 'COM1', 'COM2', 'COM3', 'COM4', 'COM5', 'COM6', 'COM7', 'COM8', 'COM9',
        'LPT1', 'LPT2', 'LPT3', 'LPT4', 'LPT5', 'LPT6', 'LPT7', 'LPT8', 'LPT9'];
    // A name part's longest form, in characters (paths stay well under every
    // system's long-path limits).
    const MAX = 120;

    // One folder or file name: no < > : " / \ | ? * or control characters,
    // no dot or space at the end, not a device name. Cyrillic, accents and
    // other scripts stay as they are.
    function safe(part) {
        let s = '';
        for (const c of String(part)) {
            switch (c) {
                case ':': s += ' -'; break;
                case '/': case '\\': case '|': s += '-'; break;
                case '"': case '\u201C': case '\u201D': case '\u201E': s += "'"; break;
                // MusicBrainz writes typographic dashes and quotes; names keep plain ones.
                case '\u2010': case '\u2011': case '\u2012': case '\u2013': case '\u2014': case '\u2015': case '\u2212': s += '-'; break;
                case '\u2018': case '\u2019': case '\u201A': case '\u2032': s += "'"; break;
                case '\u2026': s += '...'; break;
                case '\u00A0': case '\u2007': case '\u202F': s += ' '; break;
                case '<': case '>': case '?': case '*': break;
                default: if (!isControl(c)) s += c;
            }
        }
        s = words(s).join(' ');
        if (Array.from(s).length > MAX) s = Array.from(s).slice(0, MAX).join('');
        s = trimStartWith(trimEndWith(s, (c) => c === '.' || c === ' '), isWs);
        const stem = s.split('.')[0].toUpperCase();
        if (RESERVED.includes(stem)) return s + '_';
        return s === '' ? '_' : s;
    }

    // The relative path (folders and file, `/` between) for `f` by `template`,
    // with `ext` added. A missing year takes its " - " along.
    function render(template, f, ext) {
        const track = !f.track ? '' : f.discs ? `${Math.max(f.disc || 0, 1)}-${pad2(f.track)}` : pad2(f.track);
        const year = f.year == null ? '' : String(f.year);
        const parts = String(template).split('/').map((p) => {
            if (year === '') p = p.replaceAll('{year} - ', '').replaceAll(' - {year}', '').replaceAll('({year})', '');
            if (track === '') p = p.replaceAll('{track}. ', '').replaceAll('{track} - ', '').replaceAll('{track} ', '');
            p = p
                .replaceAll('{albumartist}', f.albumArtist ? f.albumArtist : f.artist)
                .replaceAll('{artist}', f.artist)
                .replaceAll('{album}', f.album)
                .replaceAll('{title}', f.title)
                .replaceAll('{year}', year)
                .replaceAll('{track}', track)
                .replaceAll('{disc}', String(f.disc || 0));
            return safe(p);
        });
        const e = trimStartWith(String(ext), (c) => c === '.').toLowerCase();
        return `${parts.join('/')}.${e}`;
    }

    // A layout with the rules' own template for each part left empty.
    const layoutOf = (l) => ({
        album: (l && l.album) || LAYOUT.album,
        single: (l && l.single) || LAYOUT.single,
        compilation: (l && l.compilation) || LAYOUT.compilation,
    });

    // ---- junk: site names, bit rates, "Track 01", underscores ----

    // Top-level domains that mark a site name ("zaycev.net", "www.mp3-site.ru").
    const TLDS = ['ru', 'com', 'net', 'org', 'info', 'me', 'fm', 'biz', 'ws', 'cc', 'to', 'tv', 'su', 'ua', 'by', 'kz', 'io', 'pro',
        'club', 'online', 'xyz', 'site'];
    // Words that only junk carries.
    const JUNK_WORDS = ['www', 'http', 'kbps', 'kbit', 'vbr', 'cbr', '320k', 'skachat', 'скачать', 'free download', 'download', 'mp3',
        'muzofon', 'zaycev'];

    function hasDomain(s) {
        const low = String(s).toLowerCase();
        return low.split(new RegExp('[' + WS + '()\\[\\]{},|/]', 'u')).some((w0) => {
            const w = trimWith(w0, (c) => !isAlnum(c));
            const i = w.lastIndexOf('.');
            if (i < 0) return false;
            const name = w.slice(0, i), tld = w.slice(i + 1);
            return name !== '' && Array.from(name).some(isAlpha) && TLDS.includes(tld);
        });
    }

    // Junk inside a bracket, or a bare piece of text.
    function isJunk(s) {
        const low = String(s).toLowerCase();
        if (hasDomain(low) || JUNK_WORDS.some((w) => low.includes(w))) return true;
        const n = parseU32(trimWs(trimEndStr(trimWs(low), 'kbps')));
        return n === 128 || n === 192 || n === 256 || n === 320;
    }

    // The text without junk: bracketed site names and bit rates, a trailing
    // "- www.site.ru", underscores used for spaces, doubled spaces.
    function clean(s) {
        const chars = Array.from(String(s));
        let out = '';
        let i = 0;
        while (i < chars.length) {
            const c = chars[i];
            const close = c === '(' ? ')' : c === '[' ? ']' : c === '{' ? '}' : null;
            if (close) {
                const j = chars.slice(i + 1).indexOf(close);
                if (j >= 0 && isJunk(chars.slice(i + 1, i + 1 + j).join(''))) {
                    i += j + 2;
                    continue;
                }
            }
            out += c;
            i++;
        }
        // Underscores stand for spaces when the text has none of its own.
        if (out.includes('_') && out.split(' ').length - 1 < out.split('_').length - 1) out = out.replaceAll('_', ' ');
        // A bare site name at either end, after a dash or alone.
        const parts = out.split(' - ');
        out = parts.filter((p) => !isJunk(p) || parts.length === 1).join(' - ');
        out = words(out).filter((w) => !hasDomain(w)).join(' ');
        return trimWith(out, (c) => isWs(c) || c === '-' || c === '_' || c === ',' || c === '|');
    }

    const PLACEHOLDERS = ['track', 'audio track', 'audiotrack', 'unknown', 'untitled', 'трек', 'дорожка', 'неизвестен', 'без названия',
        'unknown title', 'new recording'];

    // "Track 01", "Audio Track", "Unknown", digits: a title that says nothing.
    function isPlaceholder(title) {
        const t = trimWs(String(title)).toLowerCase();
        if (Array.from(t).every((c) => isDigit(c) || isWs(c) || c === '-' || c === '.')) return true;
        const stripped = trimEndWith(t, (c) => isDigit(c) || isWs(c) || c === '#' || c === '.');
        return PLACEHOLDERS.includes(stripped);
    }

    // A file name's own guess: "(01. )Artist - Title" -> [artist, title], the
    // number and junk taken off.
    function splitName(stem) {
        const t = trimStartWith(clean(stem), isWs);
        // A leading track number: "01 ", "01. ", "01 - ", "1-01 ".
        let digits = 0;
        while (digits < t.length && (isDigit(t[digits]) || t[digits] === '-')) digits++;
        const rest = digits > 0 && digits <= 5 && /[0-9]/.test(t.slice(0, digits))
            ? trimStartWith(t.slice(digits), (c) => c === '.' || c === ' ' || c === '-' || c === ')' || c === '_')
            : t;
        const k = rest.indexOf(' - ');
        if (k >= 0) {
            const a = trimWs(rest.slice(0, k)), b = trimWs(rest.slice(k + 3));
            if (a !== '' && b !== '') return [a, b];
        }
        return [null, trimWs(rest)];
    }

    // What is wrong with a file before any lookup.
    function problems(a) {
        const v = [];
        const stem = a.stem || '', title = a.title || '', artist = a.artist || '', album = a.album || '';
        if (clean(stem) !== trimWs(stem)) v.push('junkInName');
        if ([title, artist, album].some((t) => clean(t) !== trimWs(t)) || (a.comment && isJunk(a.comment))) v.push('junkInTags');
        if (isPlaceholder(title)) v.push('noTitle');
        if (trimWs(artist) === '' || isPlaceholder(artist)) v.push('noArtist');
        if (trimWs(album) === '') v.push('noAlbum');
        if (trimWs(a.year || '') === '') v.push('noYear');
        if (!a.hasCover) v.push('noCover');
        return v;
    }

    // ---- MusicBrainz answers (as Rust reads them: "release-group" etc.) ----

    // "Daft Punk feat. Pharrell Williams & Nile Rodgers".
    const creditText = (c) => trimWs((c || []).map((x) => `${x.name || ''}${x.joinphrase || ''}`).join(''));
    // "2013-05-17" / "2013-05" / "2013" -> its year.
    function year(d) {
        if (d == null || d.length < 4) return null;
        const y = parseU32(d.slice(0, 4));
        return y != null && y > 1800 ? y : null;
    }
    // Dates compare as text once padded ("2013-05" is before "2013-05-17").
    const dateKey = (d) => (d ? d.padEnd(10, ' ') : '9999');

    // ---- matcher: which release a file belongs to ----
    // A recording is on many releases: the album, the single, a remaster,
    // twenty compilations. The original studio album first, then the single or
    // EP; a compilation, live record or soundtrack only when the file's
    // folder-mates are on it too. The track's length on the release must fit
    // the file (a radio edit is not the album cut). The year written is the
    // release group's first one.

    // Seconds a track on a release may differ from the file and still be it.
    const FITS = 10.0;
    const CLOSE = 3.0;
    // Sure enough to apply without asking; below MAYBE: unknown, left alone.
    const SURE = 0.90;
    const MAYBE = 0.60;

    const groupOf = (r) => r['release-group'] || null;
    const pick = (m, k) => (k != null && Object.prototype.hasOwnProperty.call(m, k) ? m[k] : 0);
    const tracksOf = (r) => (r.media || []).flatMap((m) => m.tracks || []);

    function kind(r) {
        const g = groupOf(r);
        const sec = (g && g['secondary-types']) || [];
        if (sec.length) return sec[0];
        return (g && g['primary-type']) || 'Other';
    }

    // The track's length on a release, seconds.
    function lengthOn(r, rec) {
        const t = tracksOf(r).find((t) => t.length != null);
        const ms = t ? t.length : rec.length;
        return ms == null ? null : ms / 1000;
    }

    function fits(r, rec, fileS) {
        const l = lengthOn(r, rec);
        return fileS == null || l == null || Math.abs(fileS - l) <= FITS;
    }

    // The release groups a file could be on (for the folder's votes).
    function groups(rec, fileS) {
        const v = [];
        for (const r of rec.releases || []) {
            const g = groupOf(r);
            if (g && fits(r, rec, fileS) && !v.includes(g.id)) v.push(g.id);
        }
        return v.sort(cmpStr);
    }

    // A release's worth for a file; `votes` = the share of the file's
    // folder-mates that could be on each release group.
    function worth(r, rec, fileS, votes) {
        if (!fits(r, rec, fileS)) return -Infinity;
        let w = 0;
        w += pick({ Official: 2, Promotion: -2, Bootleg: -4, 'Pseudo-Release': -3 }, r.status);
        const g = groupOf(r);
        w += pick({ Album: 3, EP: 2, Single: 1.5 }, g && g['primary-type']);
        for (const s of (g && g['secondary-types']) || []) {
            w -= s === 'Compilation' || s === 'DJ-mix' ? 3 : s === 'Live' || s === 'Soundtrack' || s === 'Remix' || s === 'Demo' ? 2 : 1;
        }
        if (creditText(r['artist-credit']) === 'Various Artists') w -= 1;
        const l = lengthOn(r, rec);
        if (fileS != null && l != null && Math.abs(fileS - l) > CLOSE) w -= 1.5;
        // A CD or a file is numbered 1..N; a record's sides (A1, C2) are not.
        if (tracksOf(r).every((t) => /^[0-9]*$/.test(t.number || ''))) w += 0.3;
        if (g && votes && Object.prototype.hasOwnProperty.call(votes, g.id)) w += 6 * votes[g.id];
        return w;
    }

    // The best release for a file heard as `rec` with `sound` sureness
    // (AcoustID score, or less for a match by tags). null when no release
    // fits its length.
    function choose(rec, fileS, sound, votes) {
        const releases = rec.releases || [];
        const firstDate = (r) => { const g = groupOf(r); return g ? g['first-release-date'] : null; };
        const scored = releases.map((r) => [worth(r, rec, fileS, votes), r]).filter(([w]) => Number.isFinite(w));
        // Best worth; then the earliest group; then the earliest release of it.
        scored.sort(([wa, a], [wb, b]) => cmpNum(wb, wa) || cmpStr(dateKey(firstDate(a)), dateKey(firstDate(b))) || cmpStr(dateKey(a.date), dateKey(b.date)));
        if (!scored.length) return null;
        const [bestW, r] = scored[0];
        const g = groupOf(r);
        const rg = g ? g.id : '';

        // One line per other group, its best release.
        const others = [];
        let runnerUp = -Infinity;
        const seen = [rg];
        const all = releases.map((o) => [worth(o, rec, fileS, votes), o]);
        all.sort(([a], [b]) => cmpNum(b, a));
        for (const [w, o] of all) {
            const og = groupOf(o);
            const ogId = og ? og.id : '';
            if (seen.includes(ogId)) continue;
            seen.push(ogId);
            if (Number.isFinite(w) && runnerUp === -Infinity) runnerUp = w;
            others.push({
                release: o.id,
                releaseGroup: ogId,
                album: og ? og.title || '' : o.title || '',
                kind: kind(o),
                date: (og && og['first-release-date'] != null ? og['first-release-date'] : o.date) || '',
                length: lengthOn(o, rec),
                fits: Number.isFinite(w),
            });
        }

        const medium = (r.media || []).find((m) => (m.tracks || []).length > 0) || null;
        const track = medium ? medium.tracks[0] : null;

        let confidence = sound;
        const l = lengthOn(r, rec);
        if (fileS != null && l != null && Math.abs(fileS - l) > CLOSE) confidence *= 0.85;
        // Another group nearly as good: worth a look by the user.
        if (bestW - runnerUp < 1) confidence *= 0.85;
        const artist = creditText(rec['artist-credit']);
        const albumArtist = creditText(r['artist-credit']) || artist;
        const y = year(g ? g['first-release-date'] : null);
        return {
            recording: rec.id,
            release: r.id,
            releaseGroup: rg,
            kind: kind(r),
            title: (track && track.title) || rec.title || '',
            artist,
            album: (g && g.title) || r.title || '',
            albumArtist,
            year: y != null ? y : year(r.date),
            track: track ? track.position || 0 : 0,
            tracks: medium ? medium['track-count'] || 0 : 0,
            disc: medium ? medium.position || 0 : 1,
            confidence: Math.min(Math.max(confidence, 0), 1),
            others,
        };
    }

    // The best choice over a file's candidate recordings ([recording, sure]).
    function chooseBest(cands, duration, votes) {
        let best = null;
        for (const [r, sure] of cands) {
            const c = choose(r, duration, sure, votes);
            if (c && (!best || c.confidence > best.confidence)) best = c;
        }
        // Two recordings far apart both sound right: ask.
        if (best) {
            const b = best;
            const rivals = cands.filter(([r, s]) => {
                if (r.id === b.recording || !(s >= b.confidence - 0.05)) return false;
                const c = choose(r, duration, s, votes);
                return c && c.album !== b.album;
            }).length;
            if (rivals > 0) best.confidence = Math.min(best.confidence, 0.85);
        }
        return best;
    }

    // ---- identify: how a file is looked up ----

    // Sureness given to a match by the MusicBrainz id in the tags.
    const TAG_SURE = 0.99;
    // Sureness given to a match by search: never enough to apply unasked.
    const SEARCH = 0.75;
    // AcoustID hits below this are ignored; search answers below SEARCH_SCORE too.
    const MIN_HIT = 0.5;
    const SEARCH_SCORE = 90;
    // Recordings looked up per file (the best hits).
    const HITS = 3;

    // ---- plan: for each file its new place and tags, or why it stays ----
    // Paths are relative to the music folder, `/` between parts.

    const extOf = (p) => { const i = p.lastIndexOf('.'); return i < 0 ? '' : p.slice(i + 1); };
    const folderOf = (p) => { const i = p.lastIndexOf('/'); return i < 0 ? '' : p.slice(0, i); };

    // A release group's share of a folder's files: what each file's choice
    // weighs. `gs` = the groups each file could be on.
    function votes(gs) {
        const v = {};
        const n = gs.length;
        if (n < 2) return v;
        for (const g of gs) for (const id of g) v[id] = (v[id] || 0) + 1 / n;
        return v;
    }

    // The plan. `taken` = every path that exists under the folder now (any
    // case): a new place on one of them that is not itself moving away is a
    // duplicate, never overwritten.
    function build(items, layout0, taken0) {
        const layout = layoutOf(layout0);
        const taken = new Set(taken0 || []);
        const low = (s) => s.toLowerCase();
        // Releases with more than one disc among the files.
        const discs = new Map();
        for (const it of items) {
            const c = it.choice;
            if (c) discs.set(c.release, Math.max(discs.get(c.release) || 0, c.disc));
        }
        const moving = new Set(items.filter((i) => i.choice && i.choice.confidence >= MAYBE).map((i) => low(i.path)));
        const claimed = new Map();
        const out = [];
        // Surest first, so a doubtful copy never pushes out a sure one.
        const conf = (i) => (i.choice ? i.choice.confidence : 0);
        const order = items.slice().sort((a, b) => cmpNum(conf(b), conf(a)) || cmpStr(a.path, b.path));
        for (const it of order) {
            const c = it.choice;
            if (!c || !(c.confidence >= MAYBE)) {
                out.push({ from: it.path, to: null, state: 'unknown', choice: c || null });
                continue;
            }
            const template = c.kind === 'Single' ? layout.single : c.kind === 'Compilation' || c.kind === 'DJ-mix' ? layout.compilation : layout.album;
            const f = {
                artist: c.artist, albumArtist: c.albumArtist, album: c.album, title: c.title, year: c.year,
                track: c.track, disc: c.disc, discs: (discs.has(c.release) ? discs.get(c.release) : 1) > 1,
            };
            const to = render(template, f, extOf(it.path));
            const key = low(to);
            let state = c.confidence >= SURE ? 'ready' : 'check';
            let sameAs = null;
            if (key === low(it.path)) {
                state = 'inPlace';
            } else if (claimed.has(key)) {
                state = 'duplicate';
                sameAs = claimed.get(key);
            } else if (taken.has(key) && !moving.has(key)) {
                state = 'duplicate';
                sameAs = to;
            }
            if (state !== 'duplicate') claimed.set(key, it.path);
            const e = { from: it.path, to, state, choice: c };
            if (sameAs != null) e.sameAs = sameAs;
            out.push(e);
        }
        out.sort((a, b) => cmpStr(a.from, b.from));
        return out;
    }

    // ---- what a folder left behind holds ----

    // Files that may be music or a film the library does not play: a folder
    // with one is never offered for the Recycle Bin.
    const MEDIA_EXT = ['iso', 'mka', 'mkv', 'mp4', 'm4b', 'm4v', 'avi', 'mov', 'webm', 'vob', 'tak', 'tta', 'ofr', 'shn', 'ac3', 'dts',
        'wma', 'ra', 'rm', 'mid', 'midi', 'dff', 'dsf', 'sacd', 'zip', 'rar', '7z'];

    // ---- the rules ----

    rules.organizer_layout_default = () => ({ ...LAYOUT });
    rules.organizer_safe = (s) => safe(s);
    rules.organizer_render = ({ template, fields, ext }) => render(template, fields, ext);
    rules.organizer_is_junk = (s) => isJunk(s);
    rules.organizer_junk_many = (list) => list.map((s) => trimWs(String(s)) !== '' && isJunk(s));
    rules.organizer_clean = (s) => clean(s);
    rules.organizer_is_placeholder = (s) => isPlaceholder(s);
    rules.organizer_split_name = (s) => splitName(s);
    rules.organizer_problems = (a) => problems(a);
    rules.organizer_groups = ({ rec, fileS }) => groups(rec, fileS);
    rules.organizer_choose = ({ rec, fileS, sound, votes }) => choose(rec, fileS, sound, votes || {});
    rules.organizer_choose_best = ({ cands, duration, votes }) => chooseBest(cands, duration, votes || {});
    rules.organizer_votes = (gs) => votes(gs);
    rules.organizer_plan = ({ items, layout, taken }) => build(items, layout, taken);
    // One folder at once: each file's groups, the folder's votes, each file's
    // choice, the plan. files: [{ path, duration, cands: [[recording, sure]] }].
    rules.organizer_settle = ({ files, layout, taken }) => {
        const gs = files.map((f) => {
            const g = [];
            for (const [r] of f.cands) for (const id of groups(r, f.duration)) if (!g.includes(id)) g.push(id);
            return g.sort(cmpStr);
        });
        const v = votes(gs);
        const items = files.map((f) => ({ path: f.path, duration: f.duration, choice: chooseBest(f.cands, f.duration, v) }));
        return build(items, layout, taken);
    };
    // Folders a plan leaves with no music: [folder, files going] (Rust then
    // compares with what the folder holds).
    rules.organizer_emptied = (entries) => {
        const gone = new Map();
        for (const e of entries) {
            if (e.to == null || e.state !== 'ready') continue;
            const d = folderOf(e.from);
            gone.set(d, (gone.get(d) || 0) + 1);
        }
        return [...gone].filter(([d]) => d !== '');
    };
    // A MusicBrainz id from the tags: how sure a match by it is (null: not an id).
    rules.organizer_tag_sure = (id) => (typeof id === 'string' && id.length === 36 ? TAG_SURE : null);
    // AcoustID hits worth a lookup: [{ recording, sure }].
    rules.organizer_sound_hits = (hits) => hits.filter((h) => h.score >= MIN_HIT).slice(0, HITS).map((h) => ({ recording: h.recording, sure: h.score }));
    // What to search MusicBrainz by: the tags when they say something, else
    // the file's name; null when neither does.
    rules.organizer_search_terms = ({ artist, title, stem }) => {
        if (trimWs(artist || '') !== '' && !isPlaceholder(title || '')) return { artist: clean(artist), title: clean(title || '') };
        const [a, t] = splitName(stem || '');
        return a == null ? null : { artist: a, title: t };
    };
    // Search answers worth a lookup: [{ id, sure }].
    rules.organizer_search_hits = (found) => found.filter((r) => (r.score || 0) >= SEARCH_SCORE).slice(0, HITS).map((r) => ({ id: r.id, sure: SEARCH }));
    // The tags a choice writes (the names apply.rs maps to each format's keys).
    rules.organizer_tag_values = (c) => {
        const v = [
            ['title', c.title], ['artist', c.artist], ['album', c.album], ['albumArtist', c.albumArtist], ['track', String(c.track)],
            ['mbRecording', c.recording], ['mbRelease', c.release], ['mbReleaseGroup', c.releaseGroup],
        ];
        if (c.year != null) v.push(['date', String(c.year)]);
        if (c.tracks > 0) v.push(['tracks', String(c.tracks)]);
        if (c.disc > 0) v.push(['disc', String(c.disc)]);
        return v.filter(([, s]) => s !== '' && s !== '0' && s != null);
    };
    rules.organizer_media_ext = () => MEDIA_EXT.slice();
    rules.organizer_thresholds = () => ({ sure: SURE, maybe: MAYBE });
})();
