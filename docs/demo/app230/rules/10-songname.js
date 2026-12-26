// 10-songname.js: any line of text (a file name, a YouTube title, a share
// text, a hand-typed query, a tag full of site names) to a song's artist and
// title, the junk taken off. Moved from crates/aura-songname (Anton 25.12):
// the crate keeps its API and asks these rules.
//
// Each bracketed or tacked-on piece is sorted: junk (sites, "Official
// Video", bit rates) goes; a featured artist, a version ("Live", "Remix"),
// a remaster note and a year go into their own fields; anything else (a
// title's own brackets, "(I Can't Get No) Satisfaction") stays.
//
// The lists of words gather our own cleaners (the organizer's junk.rs,
// Discovery's cleanTerm and songKey) and the kinds of junk Web Scrobbler's
// metadata-filter handles for YouTube and streaming titles (written anew,
// no code taken).
//
// The patterns were Rust regexes: there \b, \d, \s and \w are Unicode, in
// JavaScript they are ASCII, so R() below writes them as Unicode classes.
//
// Rules:
//   songname_parse({ lines, artists, context }) -> [Parsed]
//   songname_clean(line) -> Cleaned
//   songname_fold([text]) -> [folded]
//   songname_similarity({ a, b }) -> 0..1
//   songname_knows({ artists, name }) -> bool
//   songname_hints_empty(artists) -> bool
//   songname_is_placeholder(title) -> bool
//   songname_classify(text) -> [kind, value]
//   songname_pick({ artist, title, free, candidates }) -> { index, score, title } | null
(function () {
    'use strict';
    const f32 = Math.fround;

    // ---- Characters as Rust sees them ----
    const WS = /\p{White_Space}/u;
    const ALNUM = /[\p{Alphabetic}\p{N}]/u;
    const ALPHA = /\p{Alphabetic}/u;
    const CC = /\p{Cc}/u;
    const isWs = (c) => WS.test(c);
    const isAlnum = (c) => ALNUM.test(c);
    const isAlpha = (c) => ALPHA.test(c);
    const isDigit = (c) => c >= '0' && c <= '9';
    const chars = (s) => Array.from(s);
    const words = (s) => s.split(/\p{White_Space}+/u).filter((w) => w !== '');
    const normWs = (s) => words(s).join(' ');
    const lower = (s) => s.toLowerCase();
    const asciiLower = (s) => s.replace(/[A-Z]/g, (c) => c.toLowerCase());
    const count = (s, sub) => s.split(sub).length - 1;
    function trimMatches(s, pred) {
        const a = chars(s);
        let i = 0, j = a.length;
        while (i < j && pred(a[i])) i++;
        while (j > i && pred(a[j - 1])) j--;
        return a.slice(i, j).join('');
    }
    function trimEndMatches(s, pred) {
        const a = chars(s);
        let j = a.length;
        while (j > 0 && pred(a[j - 1])) j--;
        return a.slice(0, j).join('');
    }
    const trim = (s) => trimMatches(s, isWs);
    const trimEnd = (s) => trimEndMatches(s, isWs);
    function u8len(s) {
        let n = 0;
        for (const c of s) {
            const p = c.codePointAt(0);
            n += p < 0x80 ? 1 : p < 0x800 ? 2 : p < 0x10000 ? 3 : 4;
        }
        return n;
    }
    // A number as Rust's u32 parse reads it: ASCII digits only.
    function toU32(s) {
        if (s == null || !/^[0-9]+$/.test(s)) return null;
        const n = Number(s);
        return n <= 4294967295 ? n : null;
    }

    // ---- Patterns ----
    const W = String.raw`[\p{Alphabetic}\p{M}\p{Nd}\p{Pc}\u200C\u200D]`;
    const B = `(?:(?<=${W})(?!${W})|(?<!${W})(?=${W}))`;
    // A Rust pattern as a JavaScript one: Unicode \b \d \s \S; `x` drops the
    // layout spaces (Rust's verbose mode).
    function R(src, flags, x) {
        if (x) src = src.replace(/\s+/g, '');
        src = src
            .replace(/\\b/g, B)
            .replace(/\\d/g, String.raw`\p{Nd}`)
            .replace(/\\s/g, String.raw`\p{White_Space}`)
            .replace(/\\S/g, String.raw`\P{White_Space}`);
        return new RegExp(src, 'u' + (flags || ''));
    }
    const G = (re) => new RegExp(re.source, re.flags + 'g');

    // Top-level domains that mark a site name (organizer's junk.rs, plus a few).
    const TLDS = 'ru|com|net|org|info|me|fm|biz|ws|cc|to|tv|su|ua|by|kz|io|pro|club|online|xyz|site|uz|am|live|music|top|be';

    const URL = R(String.raw`(?:https?://|www\.)\S+`, 'i');
    const URL_G = G(URL);
    // Group 1 the edge before, group 2 the domain.
    const DOMAIN = R(String.raw`(^|[\s(\[{|,])([\p{L}\p{N}][\p{L}\p{N}\-]*\.(?:` + TLDS + String.raw`))(?:/\S*)?(?:$|[\s)\]}|,])`, 'i');
    const DOMAIN_G = G(DOMAIN);
    const HASHTAG_G = G(R(String.raw`(?:^|\s)[#@][\p{L}_][\p{L}\p{N}_]*`));
    const LONG_ID_G = G(R(String.raw`\b\d{5,}\b`));
    const EXT = R(String.raw`\.(?:mp3|flac|m4a|aac|ogg|oga|opus|wav|wv|ape|dsf|dff|alac|aiff?|wma|mp4|webm|mkv|mka|tta)$`, 'i');
    const FEAT_HEAD = R(String.raw`^(?:feat\.?|ft\.?|featuring|with|при\s+уч(?:\.|астии)|уч\.|при\s+участии)\s+(.+)$`, 'i');
    // "Title feat. X" / "Artist ft. X", the credit to the end.
    const FEAT_TAIL = R(String.raw`\s+(?:feat\.?|ft\.|featuring|при\s+уч(?:\.|астии))\s+(.+)$|\s+(?:feat|ft)\s+(\p{Lu}.*)$`, 'i');
    const PROD = R(String.raw`^(?:prod(?:\.|uced)?(?:\s+by)?|произв\.?)\s`, 'i');
    const PROD_TAIL = R(String.raw`\s+\(?(?:prod\.\s*|produced\s+|prod\s+)(?:by\s+)?[^()\[\]]*\)?$`, 'i');
    const YEAR = R(String.raw`^\s*((?:19|20)\d{2})\s*$`);

    // Words that make a piece a version: another recording, kept apart.
    const VERSION = R(String.raw`\b(?:
        live|remix(?:ed)?|rmx|mix|edit|re-?edit|extended|club|dub|acoustic|unplugged|instrumental|
        karaoke|cover|version|ver\.|demo|reprise|sped\s*up|speed\s*up|slowed|reverb|nightcore|bootleg|
        mash-?up|vip|rework|flip|orchestral|piano|a\s*cappella|acapella|sessions?|stripped|
        ремикс|ремейк|кавер|акустика|акустическая|акустическая\s+версия|live-версия|концерт|
        живое\s+исполнение|минус(?:овка)?|инструментал|версия|караоке|ускоренная|замедленная
    )\b`, 'i', true);
    const VERSION_G = G(VERSION);
    // A remaster's note: same recording, said again.
    const REMASTER = R(String.raw`\b(?:remaster(?:ed)?|re-?master(?:ed)?|ремастер(?:инг)?|remastered\s+version|
        (?:19|20)\d{2}\s+(?:re)?mix|mono|stereo|deluxe|anniversary|expanded|bonus\s+track|digitally|
        hd\s+remaster|single\s+version|album\s+version|original\s+mix|original\s+version)\b`, 'i', true);
    const REMASTER_G = G(REMASTER);
    // What only junk says.
    const JUNK = R(String.raw`(?:^|\b)(?:
        official|officiel|oficial|video|videoclip|clip|audio|lyrics?|lyric|visuali[sz]er|
        hd|hq|uhd|4k|8k|1080p?|720p?|480p|mv|m/v|pv|teaser|trailer|premiere|exclusive|explicit|clean|
        out\s+now|new\s+(?:song|single|track|hit)|full\s+(?:song|track|version\s+hd)|free\s+download|
        download|tiktok|shorts|bass\s*boost(?:ed)?|8d|\d{2,3}\s*(?:kbps|kbit(?:/s)?|kb/s)|kbps|kbit|vbr|cbr|320k?|256k?|192k?|128k?|flac|mp3|wav|
        skachat|besplatno|muzofon|zaycev|hitmo|klickaud|mp3party|soundcloud|youtube|vevo|upgrade|restored|remastered\s+in\s+4k|eurovision|евровидение|sanremo|
        клип|видео|видеоклип|премьера(?:\s+(?:клипа|песни|трека))?|текст(?:\s+песни)?|слова|караоке\s+онлайн|
        скачать|бесплатно|слушать(?:\s+онлайн)?|новинка|хит|хиты|лучшие\s+песни|аудио|official\s+music|
        ost|o\.s\.t\.?|soundtrack|саундтрек|из\s+(?:к/?ф|фильма|сериала)|from\s+the|from\s+[\x22\u{201C}«]|
        prod(?:\.|uced)?(?:\s+by)?|cover\s+art|album|альбом|ep|lp|single|сингл|\d{4}\s+hits?
    )(?:\b|$)`, 'i', true);
    const JUNK_G = G(JUNK);
    // A film or game the song is from: "(Inception OST)", "(From "Interstellar")".
    const SOURCE = R(String.raw`(?:^|\b)(?:ost|o\.s\.t\.?|soundtrack|саундтрек|из\s+(?:к/?ф|м/?ф|т/?с|фильма|сериала|мультфильма|игры)|from\s+(?:the\s+)?(?:["\u{201C}«]|motion\s+picture|film|movie|game|series|netflix))(?:\b|$)`, 'i', true);
    const NAMES_SPLIT = R(String.raw`\s*(?:,|&|\band\b|\s+и\s+|\s+x\s+|\s+×\s+|/|;)\s*`, 'i');
    const DASHES_G = G(R(String.raw`\s+[-~]+(?:\s+-+)*\s+|\s+-{2,}|-{2,}\s+`));
    // Junk words standing loose at the ends: "... Official Video HD", "скачать бесплатно ...".
    const LOOSE_G = G(R(String.raw`\b(?:скачать(?:\s+бесплатно)?(?:\s+mp3)?|бесплатно|слушать\s+онлайн|текст\s+песни|free\s+download|
        \d{3}\s*kbps|kbps|\bmp3\b|official\s+(?:music\s+)?(?:video|audio|clip|lyric\s+video|visuali[sz]er)|
        lyric\s+video|lyrics\s+video|music\s+video|audio\s+officiel|клип\s+\d{4}|премьера\s+(?:клипа|песни|трека)|
        новинка\s+\d{4}|хит\s+\d{4})\b`, 'i', true));
    const TRACK = R(String.raw`^(?:(?:\d{1,2}-)?(\d{1,3})\s*(?:[.)]\s*-?|\s+-|_)\s*|(?:\d-)?(0\d)\s+|(?:\d-)(\d{2})\s+|[A-D](\d{1,2})[.)]\s*)(\S)`);
    const LEAD_YEAR = R(String.raw`^((?:19|20)\d{2})\s*(?:-|\.)\s+(\S)`);
    // " | ", " // ", " • ": what follows is about the video, not the song.
    const BAR = R(String.raw`\s*(?:\||//|•|·|\\\\)\s*`);
    const EDGE_WORD = R(String.raw`^(?:official|officiel|oficial|video|audio|lyrics?|visuali[sz]er|hd|hq|uhd|4k|8k|1080p?|720p?|mv|m/v|pv|clip|клип|премьера|new|новинка|upgrade|explicit|текст|full|exclusive|эксклюзив|teaser|remaster(?:ed)?|ремастер)$`, 'i', true);
    const BARE_TAIL = R(String.raw`\s+((?:\S+\s+)?(?:remix|rmx|radio\s+edit|extended\s+mix|club\s+mix|acoustic\s+version|instrumental|sped\s+up|slowed(?:\s*\+\s*reverb)?|nightcore|ремикс|минус(?:овка)?))$`, 'i');
    const EMPTY_G = G(R(String.raw`[(\[{]\s*[,;.]?\s*[)\]}]`));

    // ---- Fold: text for comparing ----
    // A Latin letter with a mark, as the plain letter(s).
    const PLAIN = {};
    for (const [from, to] of [
        ['àáâãäåāăą', 'a'], ['æ', 'ae'], ['çćč', 'c'], ['ďđ', 'd'], ['èéêëēėęě', 'e'], ['ğ', 'g'],
        ['ìíîïīįı', 'i'], ['ł', 'l'], ['ñńň', 'n'], ['òóôõöøōő', 'o'], ['œ', 'oe'], ['ř', 'r'],
        ['śšş', 's'], ['ß', 'ss'], ['ťţ', 't'], ['ùúûüūůű', 'u'], ['ýÿ', 'y'], ['źżž', 'z'],
    ]) for (const c of from) PLAIN[c] = to;

    // Lower case, ё as е, Latin accents off, punctuation as spaces, "&" as
    // "and": "Beyoncé & JAY-Z" -> "beyonce and jay z". Never shown.
    function fold(s) {
        let out = '';
        for (const ch of s) {
            for (const c of ch.toLowerCase()) {
                if (c === 'ё') out += 'е';
                else if (c === 'й') out += 'и';
                else if (c === '&' || c === '+') out += ' and ';
                else if (isAlnum(c)) out += PLAIN[c] || c;
                // An apostrophe joins: "don't" -> "dont".
                else if (c === "'" || c === '’' || c === '`' || c === 'ʼ') { /* nothing */ }
                else out += ' ';
            }
        }
        return normWs(out);
    }
    const foldWords = (s) => fold(s).split(' ').filter((w) => w !== '');

    // One edit (a letter added, dropped or changed, or two swapped) apart.
    function near(a, b) {
        a = chars(a); b = chars(b);
        const n = a.length, m = b.length;
        if (Math.abs(n - m) > 1 || m < 4) return false;
        const eq = (x, y) => x.length === y.length && x.every((c, i) => c === y[i]);
        let i = 0;
        while (i < Math.min(n, m) && a[i] === b[i]) i++;
        if (i === Math.min(n, m)) return true;
        if (n === m) {
            return eq(a.slice(i + 1), b.slice(i + 1)) || (i + 1 < n && a[i] === b[i + 1] && a[i + 1] === b[i] && eq(a.slice(i + 2), b.slice(i + 2)));
        }
        return n > m ? eq(a.slice(i + 1), b.slice(i)) : eq(a.slice(i), b.slice(i + 1));
    }

    // How alike two texts are, 0..1, by their folded words (Dice over word
    // sets; a word of 4+ letters one letter away counts: typos).
    function similarity(a, b) {
        const wa = foldWords(a), wb = foldWords(b);
        if (wa.length === 0 || wb.length === 0) return wa.length === 0 && wb.length === 0 ? 1 : 0;
        if (wa.length === wb.length && wa.every((w, i) => w === wb[i])) return 1;
        // Written together or apart: "Ice Cube" and "IceCube".
        if (wa.join('') === wb.join('')) return f32(0.97);
        const found = (w, other) => other.some((o) => o === w || (chars(w).length >= 4 && near(w, o)));
        const hits = wa.filter((w) => found(w, wb)).length + wb.filter((w) => found(w, wa)).length;
        return f32(f32(hits) / f32(wa.length + wb.length));
    }

    // ---- Hints: the library's artists ----
    function hints(artists, context) {
        const set = new Set();
        let longest = 0;
        for (const a of artists || []) {
            const f = fold(String(a));
            if (chars(f).length >= 2) {
                longest = Math.max(longest, f.split(' ').length);
                set.add(f);
            }
        }
        const knows = (name) => {
            const f = fold(name);
            return f !== '' && (set.has(f) || (f.startsWith('the ') && set.has(f.slice(4))) || set.has('the ' + f));
        };
        // The longest known artist the line starts (ends) with, and the rest.
        const prefix = (line) => {
            const w = words(line);
            for (let k = Math.min(w.length, longest + 1) - 1; k >= 1; k--) {
                if (knows(w.slice(0, k).join(' '))) return [w.slice(0, k).join(' '), w.slice(k).join(' ')];
            }
            return null;
        };
        const suffix = (line) => {
            const w = words(line), n = w.length;
            for (let k = Math.min(n, longest + 1) - 1; k >= 1; k--) {
                if (knows(w.slice(n - k).join(' '))) return [w.slice(n - k).join(' '), w.slice(0, n - k).join(' ')];
            }
            return null;
        };
        return { isEmpty: set.size === 0, knows, prefix, suffix, context: context == null ? null : String(context) };
    }

    // ---- Clean: the junk off a line ----
    function isSite(t) {
        t = trim(t);
        URL.lastIndex = 0;
        const m = URL.exec(t);
        if (m && m.index === 0 && m[0].length === t.length) return true;
        const d = DOMAIN.exec(t);
        return !!d && u8len(d[2]) + 2 >= u8len(t);
    }

    // Junk all through: every word of `t` is a junk word, a site, a year or
    // a number ("Official Music Video HD 2019", "320 kbps", "zaycev.net").
    const STOP = new Set(['and', 'the', 'of', 'in', 'with', 'by', 'и', 'в', 'на', 'с', 'x', 'full', 'new', 'version', 'music', 'song', 'track', 'песня', 'трек', 'музыка', 'official']);
    function isJunk(t) {
        const rest = t.replace(JUNK_G, ' ').replace(URL_G, ' ').replace(DOMAIN_G, ' ');
        const left = rest
            .split(/[^\p{Alphabetic}\p{N}]/u)
            .filter((w) => w !== '' && !chars(w).every(isDigit))
            .filter((w) => !STOP.has(lower(w)));
        return (left.length === 0 && JUNK.test(t)) || isSite(t);
    }

    // A version word other than a bare "Version" ("Long Version" has one).
    function hasVersion(t) {
        for (const m of t.matchAll(VERSION_G)) {
            const w = lower(m[0]);
            if (w !== 'version' && w !== 'версия' && w !== 'ver.') return true;
        }
        if (VERSION.test(t)) {
            const rest = t.replace(VERSION_G, ' ');
            return chars(rest).some(isAlpha) && !isJunk(rest);
        }
        return false;
    }

    // "A, B & C" -> [A, B, C].
    function names(s) {
        return trimEndMatches(trim(s), (c) => c === '.' || c === ')')
            .split(NAMES_SPLIT)
            .map(trim)
            .filter((n) => n !== '');
    }

    // What a piece of text (a bracket's inside, a tail after " - ") is:
    // ['junk'] | ['feat', [names]] | ['version', v] | ['remaster', r] | ['year', y] | ['keep'].
    function classify(inner) {
        const t = trimMatches(inner, (c) => isWs(c) || '-|:~*/'.includes(c));
        if (t === '') return ['junk'];
        const y = YEAR.exec(t);
        if (y) return ['year', toU32(y[1]) ?? 0];
        if (isSite(t) || PROD.test(t)) return ['junk'];
        const f = FEAT_HEAD.exec(t);
        if (f) return ['feat', names(f[1])];
        if (SOURCE.test(t)) return ['junk'];
        // "Official Remix" is a remix; "Original Mix" says nothing.
        if (REMASTER.test(t) && !hasVersion(t.replace(REMASTER_G, ''))) return ['remaster', t];
        if (hasVersion(t)) {
            // "Sped Up / TikTok Version" is sped up; a bare "Version" alone says nothing.
            let v = normWs(t.replace(JUNK_G, ' '));
            v = trimMatches(v, (c) => !isAlnum(c) && c !== ')' && c !== '.');
            const lv = lower(v);
            if (v !== '' && lv !== 'version' && lv !== 'версия') return ['version', v];
            return ['junk'];
        }
        if (isJunk(t)) return ['junk'];
        return ['keep'];
    }

    function take(kind, piece, c) {
        switch (kind[0]) {
            case 'junk': c.dropped.push(trim(piece)); break;
            case 'feat': c.featuring.push(...kind[1]); break;
            case 'version': c.version.push(kind[1]); break;
            case 'remaster': c.remaster = kind[1]; break;
            case 'year': c.year = kind[1]; break;
            default: return false;
        }
        return true;
    }

    // Strict UTF-8 (as Rust's String::from_utf8): null when not valid.
    function utf8Decode(b) {
        let out = '', i = 0;
        const cont = (k) => k < b.length && (b[k] & 0xc0) === 0x80;
        while (i < b.length) {
            const x = b[i];
            let cp, n;
            if (x < 0x80) { cp = x; n = 1; }
            else if (x >= 0xc2 && x <= 0xdf) { if (!cont(i + 1)) return null; cp = ((x & 0x1f) << 6) | (b[i + 1] & 0x3f); n = 2; }
            else if (x >= 0xe0 && x <= 0xef) {
                if (!cont(i + 1) || !cont(i + 2)) return null;
                const y = b[i + 1];
                if ((x === 0xe0 && y < 0xa0) || (x === 0xed && y > 0x9f)) return null;
                cp = ((x & 0x0f) << 12) | ((y & 0x3f) << 6) | (b[i + 2] & 0x3f); n = 3;
            } else if (x >= 0xf0 && x <= 0xf4) {
                if (!cont(i + 1) || !cont(i + 2) || !cont(i + 3)) return null;
                const y = b[i + 1];
                if ((x === 0xf0 && y < 0x90) || (x === 0xf4 && y > 0x8f)) return null;
                cp = ((x & 0x07) << 18) | ((y & 0x3f) << 12) | ((b[i + 2] & 0x3f) << 6) | (b[i + 3] & 0x3f); n = 4;
            } else return null;
            out += String.fromCodePoint(cp);
            i += n;
        }
        return out;
    }
    function utf8Encode(s) {
        const b = [];
        for (const c of s) {
            const p = c.codePointAt(0);
            if (p < 0x80) b.push(p);
            else if (p < 0x800) b.push(0xc0 | (p >> 6), 0x80 | (p & 0x3f));
            else if (p < 0x10000) b.push(0xe0 | (p >> 12), 0x80 | ((p >> 6) & 0x3f), 0x80 | (p & 0x3f));
            else b.push(0xf0 | (p >> 18), 0x80 | ((p >> 12) & 0x3f), 0x80 | ((p >> 6) & 0x3f), 0x80 | (p & 0x3f));
        }
        return b;
    }
    function percentDecode(s) {
        const b = utf8Encode(s);
        const out = [];
        const hex = (c) => (c >= 48 && c <= 57 ? c - 48 : c >= 97 && c <= 102 ? c - 87 : c >= 65 && c <= 70 ? c - 55 : null);
        let i = 0;
        while (i < b.length) {
            if (b[i] === 37 && i + 2 < b.length) {
                const h = hex(b[i + 1]), l = hex(b[i + 2]);
                if (h !== null && l !== null) { out.push(h * 16 + l); i += 3; continue; }
            }
            out.push(b[i] === 43 ? 32 : b[i]);
            i += 1;
        }
        const d = utf8Decode(out);
        return d === null ? s : d;
    }

    // Characters and spellings that only get in the way: zero widths, emoji,
    // typographic dashes and quotes, HTML entities, %20, underscores or dots
    // used for spaces, a file extension.
    const ENTITIES = [['&amp;', '&'], ['&quot;', '"'], ['&#39;', "'"], ['&#039;', "'"], ['&apos;', "'"], ['&lt;', '<'], ['&gt;', '>'], ['&nbsp;', ' ']];
    function prepChar(c) {
        const p = c.codePointAt(0);
        const inr = (a, z) => p >= a && p <= z;
        if (inr(0x200b, 0x200f) || p === 0x2060 || p === 0xfeff || p === 0xfe0e || p === 0xfe0f || p === 0x20e3) return '';
        if (p === 0xa0 || inr(0x2000, 0x200a) || p === 0x202f || p === 0x3000 || c === '\t' || c === '\n' || c === '\r') return ' ';
        if (inr(0x2010, 0x2015) || p === 0x2212 || p === 0xfe58 || p === 0xfe63 || p === 0xff0d) return '-';
        if (p === 0x2018 || p === 0x2019 || p === 0x201a || p === 0x2032 || p === 0xb4 || c === '`') return "'";
        if (p === 0x3010 || p === 0x300c || p === 0x300e || p === 0xff08) return '[';
        if (p === 0x3011 || p === 0x300d || p === 0x300f || p === 0xff09) return ']';
        if (p === 0xff5c || p === 0xa6) return '|';
        // Emoji, music notes, stars, arrows, boxes.
        if (inr(0x1f000, 0x1faff) || inr(0x2600, 0x27bf) || inr(0x2b00, 0x2bff) || inr(0x2190, 0x21ff) || inr(0x25a0, 0x25ff) || inr(0xe000, 0xf8ff)) return ' ';
        if (CC.test(c)) return '';
        return c;
    }
    function prep(s) {
        if (s.includes('%') && s.includes('%20')) s = percentDecode(s);
        for (const [e, c] of ENTITIES) s = s.split(e).join(c);
        s = trim(s).replace(EXT, '');
        let out = '';
        for (const c of s) out += prepChar(c);
        // Underscores for spaces: "kino_-_gruppa_krovi", "Whip _ Nae Nae" (a
        // slash Windows does not allow in a file name).
        if (out.includes('_')) {
            out = out.split(' _ ').join(' / ');
            if (out.includes('_-_') || count(out, '_') >= count(out, ' ')) out = out.split('_').join(' ');
        }
        // Dots for spaces: "Pink.Floyd.-.Time" (no spaces at all, 3+ dots).
        if (!out.includes(' ') && count(out, '.') >= 3) out = out.split('.').join(' ');
        // A dash between spaces, however many: " -- ", " - - ".
        return normWs(out.replace(DASHES_G, ' - '));
    }

    // Sites, hashtags, long IDs and junk words lying loose in the line.
    function looseJunk(s, c) {
        s = s.replace(URL_G, ' ');
        for (;;) {
            const m = DOMAIN.exec(s);
            if (!m) break;
            c.dropped.push(m[2]);
            const at = m.index + m[1].length;
            s = s.slice(0, at) + ' ' + s.slice(at + m[2].length);
        }
        s = s.replace(HASHTAG_G, ' ').replace(LONG_ID_G, ' ');
        return normWs(s.replace(LOOSE_G, ' '));
    }

    // Brackets sorted: what is not the title's own goes to its field. An
    // unclosed bracket at the end (a cut file name) is read the same.
    const CLOSE = { '(': ')', '[': ']', '{': '}', '*': '*' };
    function brackets(s, c) {
        const ch = chars(s);
        let out = '';
        let i = 0;
        while (i < ch.length) {
            const close = CLOSE[ch[i]];
            if (close) {
                let end = -1;
                for (let j = i + 1; j < ch.length; j++) if (ch[j] === close) { end = j; break; }
                const inner = ch.slice(i + 1, end < 0 ? ch.length : end).join('');
                // An unclosed bracket only if it runs to the end and is not the title's own.
                if (end >= 0 || !(inner.includes('(') || inner.includes('['))) {
                    // "*OFFICIAL ANTHEM*" is decoration; "(Кино - Группа крови)" the name again.
                    let kind = classify(inner);
                    if (kind[0] === 'keep' && (close === '*' || inner.includes(' - '))) kind = ['junk'];
                    const keep = kind[0] === 'keep';
                    if (!keep || (end < 0 && isJunk(inner))) {
                        take(kind, inner, c);
                        i = end < 0 ? ch.length : end + 1;
                        out += ' ';
                        continue;
                    }
                }
            }
            out += ch[i];
            i += 1;
        }
        return normWs(out).split('( ').join('(').split(' )').join(')');
    }

    // A leading track number ("01 ", "03. ", "2-09. ", "A1. ") or year
    // ("2026 - "). A bare number before a word stays when it is not padded:
    // "99 Luftballons", "1979".
    function leadingNumber(s, c) {
        s = trim(s);
        const y = LEAD_YEAR.exec(s);
        if (y) {
            if (c.year == null) c.year = toU32(y[1]);
            s = s.slice(y.index + y[0].length - y[2].length);
        }
        const m = TRACK.exec(s);
        if (m) {
            const g = [m[1], m[2], m[3], m[4]].find((x) => x !== undefined);
            const n = toU32(g);
            // "1. " is a track; "1979. " is not (the year rule took it).
            if (n !== null) {
                c.track = n;
                s = s.slice(m.index + m[0].length - m[5].length);
            }
        }
        return s;
    }

    // Pieces after " - " or " | " that are junk, a version, a remaster or a
    // featured artist: "Song - Remastered 2011", "Artist - Song | Official
    // Video", "Song - Live at Wembley". A piece that is a plain name stays.
    function tails(s, c) {
        // After " | ": about the video, not the song, unless it is the only
        // other piece and says something ("Kazka | Плакала").
        const parts = s.split(BAR).map(trim).filter((p) => p !== '');
        let head = parts.length ? parts.shift() : '';
        let keptBar = null;
        for (const p of parts) {
            const kind = classify(p);
            if (kind[0] === 'keep') {
                if (keptBar === null && !head.includes(' - ')) keptBar = p;
                else c.dropped.push(p);
            } else take(kind, p, c);
        }
        if (keptBar !== null) head = `${head} - ${keptBar}`;
        // " - " tails, from the end, while they are not names.
        const pieces = head.split(' - ');
        while (pieces.length > 1) {
            const last = pieces[pieces.length - 1];
            const kind = classify(last);
            // A tail goes when it is a note ("Live at Wembley", "2011 Remaster"),
            // not a title that has a version word in it ("Wind Of Change Remix").
            let note;
            if (kind[0] === 'keep') note = false;
            // "Prince - 1999" is a title; "Sade - Smooth Operator - 1984" a note.
            else if (kind[0] === 'year') note = pieces.length > 2;
            else if (kind[0] === 'version' || kind[0] === 'remaster') {
                const v = VERSION.exec(last), r = REMASTER.exec(last);
                note = words(last).length <= 2 || (!!v && v.index === 0) || (!!r && u8len(last.slice(0, r.index)) <= 5);
            } else note = true;
            if (!note) break;
            take(kind, last, c);
            pieces.pop();
        }
        // Junk heads ("zaycev.net - Artist - Song", "Премьера клипа! - ...").
        while (pieces.length > 1 && classify(pieces[0])[0] === 'junk') c.dropped.push(pieces.shift());
        return pieces.join(' - ');
    }

    // Junk words at either end, one by one: "NEW!!! ...", "... Official MV",
    // "... (Remaster) Lyrics", "... 4K Remaster", "... 1080p".
    function edgeJunk(s, c) {
        const strip = (w) => trimMatches(w, (ch) => !isAlnum(ch));
        const w = words(s);
        let changed = true;
        while (changed && w.length > 1) {
            changed = false;
            for (const end of [true, false]) {
                const i = end ? w.length - 1 : 0;
                if (w.length < 2 || /[()[\]]/.test(w[i])) continue;
                const t = strip(w[i]);
                if (EDGE_WORD.test(t)) {
                    if (lower(t).startsWith('remaster') || lower(t) === 'ремастер') {
                        // "2017 Remaster": the year goes with it.
                        if (end && i >= 2 && YEAR.test(w[i - 1])) {
                            if (c.remaster == null) c.remaster = `${w[i - 1]} ${t}`;
                            w.splice(i - 1, 2);
                            changed = true;
                            continue;
                        }
                        if (c.remaster == null) c.remaster = t;
                    } else c.dropped.push(w[i]);
                    w.splice(i, 1);
                    changed = true;
                }
            }
        }
        return w.join(' ');
    }

    // A version said without brackets at the end of the line: "Song Live",
    // "Song Remix", "Song Acoustic Version": only these clear words, never a
    // word a title often ends with.
    function bareVersion(s, c) {
        const m = BARE_TAIL.exec(s);
        if (!m || m.index === 0) return s;
        const v = trim(m[1]);
        // "Song Club Mix" -> "Club Mix"; "Song Remix" -> "Remix".
        const first = words(v)[0] || '';
        const fl = asciiLower(first);
        if (VERSION.test(first) || fl === 'radio' || fl === 'extended' || fl === 'club' || fl === 'acoustic') {
            c.version.push(v);
            return trim(s.slice(0, m.index));
        }
        // The word before belongs to the title ("Wake Me Up Remix" -> "Wake Me Up", "Remix").
        c.version.push(trim(v.slice(first.length)));
        return trim(`${s.slice(0, m.index)} ${first}`);
    }

    // Ends without dangling separators, quotes around the whole, double spaces.
    const TIDY_EDGE = '-|:~*,;/\\•_+=><!';
    const PAIRS = [['"', '"'], ['«', '»'], ['\u201C', '\u201D'], ['\u201E', '\u201C'], ["'", "'"], ['(', ')'], ['[', ']']];
    function tidy(s) {
        let t = normWs(s.replace(EMPTY_G, ' '));
        for (;;) {
            const before = t.length;
            t = trimMatches(t, (c) => isWs(c) || TIDY_EDGE.includes(c));
            for (const [a, b] of PAIRS) {
                if (t.startsWith(a) && t.endsWith(b) && chars(t).length > 2) {
                    const inner = t.slice(a.length, t.length - b.length);
                    if (!inner.includes(a) && !inner.includes(b)) t = trim(inner);
                }
            }
            if (t.length === before) break;
        }
        // A bracket left open at the end, or closed without an opening.
        if (count(t, '(') < count(t, ')') && t.endsWith(')')) t = t.slice(0, -1);
        if (count(t, '(') > count(t, ')')) {
            const i = t.lastIndexOf('(');
            if (i >= 0) t = trimEnd(t.slice(0, i));
        }
        return t;
    }

    // A line's junk off. Leaves "artist - title" (or a title) in `text`.
    function clean(line) {
        const c = { text: '', featuring: [], version: [], remaster: null, year: null, track: null, dropped: [] };
        let s = prep(line);
        s = brackets(s, c);
        s = looseJunk(s, c);
        s = edgeJunk(s, c);
        s = leadingNumber(s, c);
        s = tails(s, c);
        s = edgeJunk(s, c);
        s = bareVersion(s, c);
        s = s.replace(PROD_TAIL, '');
        // A track number glued to the front of what is left ("01 - Artist - Song" after tails).
        s = leadingNumber(s, c);
        c.text = tidy(s);
        return c;
    }

    // ---- Split: artist and title ----
    // Page titles and share texts: [pattern, artist group, title group].
    const TEMPLATES = [
        // "Blinding Lights - song and lyrics by The Weeknd | Spotify"
        [R(String.raw`^(.+?) - song(?: and lyrics)? by (.+?)(?: \| Spotify)?$`, 'i'), 2, 1],
        // "I used Shazam to discover Blinding Lights by The Weeknd."
        [R(String.raw`^(?:i used shazam to discover|i found|check out|listen to|слушай|я нашел(?:\(ла\))?|я нашла)\s+(.+?) by (.+?)(?:\s+on shazam| on spotify| on apple music)?[.!]?$`, 'i'), 2, 1],
        // "Blinding Lights by The Weeknd on Apple Music"
        [R(String.raw`^(.+?) by (.+?) on (?:apple music|spotify|deezer|tidal|soundcloud|youtube music)$`, 'i'), 2, 1],
        // "Плакала — KAZKA. Слушать онлайн на Яндекс Музыке"
        [R(String.raw`^(.+?) - (.+?)\.? (?:Слушать|Listen)\b.*(?:Яндекс|Yandex).*$`, 'i'), 2, 1],
    ];
    function template(line) {
        const t = trim(line);
        for (const [re, a, ti] of TEMPLATES) {
            const m = re.exec(t);
            if (m) return [m[a], m[ti]];
        }
        return null;
    }

    // "A feat. B" -> ["A", ["B"]].
    function stripFeat(s) {
        const m = FEAT_TAIL.exec(s);
        if (!m) return [s, []];
        const who = m[1] !== undefined ? m[1] : m[2] !== undefined ? m[2] : '';
        return [trim(s.slice(0, m.index)), names(who)];
    }

    function finish(artist, title, method) {
        const featuring = [];
        if (artist != null) {
            const [a, f] = stripFeat(tidy(artist));
            featuring.push(...f);
            artist = a;
        }
        const [t, f] = stripFeat(tidy(title));
        featuring.push(...f);
        if (artist === '') artist = null;
        return { artist, title: tidy(t), featuring, method };
    }

    const WHOLE = R(String.raw`^["«“„'][^"»”“']+["»”“']$`);
    const QUOTED = R(String.raw`^(.*?)\s*(?:["«“„]([^"»”“]+)["»”“]|(?:^|\s)'([^'\s][^']*[^'\s])'(?:\s|$))\s*(.*)$`);
    // Words that only say what follows is a song.
    const FILLER = R(String.raw`^(?:песня|песню|трек|композиция|song|track|the song|сингл|single)$`, 'i');
    const QBY = R(String.raw`^(?:by|от|-)\s+(.+)$`, 'i');
    const BY = R(String.raw`^(.+) by (.+)$`, 'i');
    const COLON = R(String.raw`^([^:]{2,40}):\s+(.{2,})$`);
    const BY_OWN = new Set(['me', 'you', 'death', 'night', 'day', 'your side', 'my side']);

    // " - " parts: artist, then title. Other separators normalized earlier.
    function split(text, h) {
        text = trim(text);
        const parts = text.split(' - ').map(trim).filter((p) => p !== '');

        // The library's artists: one part is one of them.
        if (!h.isEmpty && parts.length >= 2) {
            const i = parts.findIndex((p) => h.knows(p) || h.knows(stripFeat(p)[0]));
            if (i >= 0) return finish(parts[i], parts.filter((_, j) => j !== i).join(' - '), 'library');
        }
        // ... or the line starts or ends with one, no separator ("Pink Floyd Time").
        if (!h.isEmpty && parts.length === 1) {
            const r = h.prefix(text) || h.suffix(text);
            if (r && trim(r[1]) !== '') return finish(r[0], r[1], 'library');
        }

        // `"Yesterday" - The Beatles`: the quoted half is the title.
        if (parts.length === 2 && WHOLE.test(parts[0]) && !WHOLE.test(parts[1])) {
            return finish(parts[1], parts[0], 'quotes');
        }

        if (parts.length >= 2) {
            // "Artist - Album - Title": the middle goes only when it is a number.
            const last = parts.length - 1;
            const title = parts
                .slice(1)
                .filter((p, i) => i + 1 === last || !chars(p).every((c) => isDigit(c) || c === '.'))
                .join(' - ');
            return finish(parts[0], title, 'separator');
        }

        // `Кино "Группа крови"`, `Кино «Группа крови»`, `"Song" by Artist`.
        const m = QUOTED.exec(text);
        if (m) {
            const title = trim(m[2] !== undefined ? m[2] : m[3] !== undefined ? m[3] : '');
            let before = trim(m[1]);
            const after = trim(m[4]);
            if (FILLER.test(before)) before = '';
            if (before === '' && after !== '' && !after.startsWith('(') && !lower(after).startsWith('by ') && words(after).length <= 4) {
                return finish(after, title, 'quotes');
            }
            if (before === '') {
                const b = QBY.exec(after);
                if (b) return finish(b[1], title, 'quotes');
                if (after === '') return finish(null, title, 'titleOnly');
            } else if (after === '' || after.startsWith('(')) {
                return finish(trimEndMatches(before, (c) => c === ':' || c === '-' || c === ','), `${title} ${after}`, 'quotes');
            }
        }

        // "Title by Artist": the last " by ", when the artist side is short.
        const b = BY.exec(text);
        if (b) {
            const artist = trim(b[2]);
            // "Stand by Me", "Killed by Death": a title's own "by" has a short word after it.
            if (words(artist).length <= 4 && chars(artist).length > 2 && !BY_OWN.has(fold(artist))) {
                return finish(artist, b[1], 'by');
            }
        }

        // "Artist: Title"; "Artist-Title" with no spaces is left alone: "Jay-Z", "A-ha".
        const co = COLON.exec(text);
        if (co && words(co[1]).length <= 4) return finish(co[1], co[2], 'separator');

        return finish(null, text, 'titleOnly');
    }

    // ---- Parse ----
    // "Track 01", "Audio Track", "Unknown", digits: a title that says nothing
    // (organizer's junk.rs).
    const PLACEHOLDERS = new Set(['track', 'audio track', 'audiotrack', 'unknown', 'untitled', 'трек', 'дорожка', 'неизвестен', 'без названия', 'unknown title', 'new recording', 'аудио', 'audio']);
    function isPlaceholder(title) {
        const t = lower(trim(title));
        if (t === '' || chars(t).every((c) => isDigit(c) || isWs(c) || c === '-' || c === '.')) {
            return (t !== '' && u8len(t) < 4) || t === '';
        }
        const stripped = trimEndMatches(t, (c) => isDigit(c) || isWs(c) || c === '#' || c === '.');
        return PLACEHOLDERS.has(stripped);
    }

    const METHOD_SURE = { template: 0.95, catalog: 0.95, library: 0.9, separator: 0.8, quotes: 0.75, by: 0.65 };
    function confidence(p, h) {
        if (p.placeholder || p.title === '') return 0;
        let c = f32(METHOD_SURE[p.method] ?? 0.4);
        if (p.artist != null) {
            if (h.knows(p.artist)) c = Math.max(c, f32(0.9));
            // An "artist" of many words is more likely a title or a sentence.
            if (words(p.artist).length > 5) c = f32(c - f32(0.25));
        }
        if (words(p.title).length > 12) c = f32(c - f32(0.25));
        // Junk that got through: digits only, a lone letter.
        if (chars(p.title).filter(isAlpha).length < 2 && !/[0-9]/.test(p.title)) c = f32(c - f32(0.3));
        return Math.min(1, Math.max(0, c));
    }

    function parseWith(line, h) {
        let c, s;
        // A page title or share text is read before its junk goes: its shape is the hint.
        const t = template(prep(line));
        if (t) {
            c = clean(t[1]);
            const a = clean(t[0]).text;
            s = finish(a, c.text, 'template');
        } else {
            c = clean(line);
            s = split(c.text, h);
        }
        const p = {
            artist: s.artist, title: s.title, featuring: c.featuring, version: c.version, remaster: c.remaster,
            year: c.year, track: c.track, method: s.method, confidence: 0, placeholder: false, dropped: c.dropped, id: null,
        };
        for (const f of s.featuring) if (!p.featuring.some((g) => fold(g) === fold(f))) p.featuring.push(f);
        // The artist said again at the end: "Linkin Park - Numb - Linkin Park".
        if (p.artist != null) {
            const i = p.title.lastIndexOf(' - ');
            if (i >= 0 && fold(p.title.slice(i + 3)) === fold(p.artist)) p.title = trim(p.title.slice(0, i));
        }
        // "Artist - Artist - Title" or the title holding only the artist again.
        if (p.title === '' && p.artist != null) {
            p.title = p.artist;
            p.artist = null;
            p.method = 'titleOnly';
        }
        // The library says the halves are the other way round.
        if (p.artist != null && p.method === 'separator' && !h.isEmpty && !h.knows(p.artist) && h.knows(p.title)) {
            [p.artist, p.title] = [p.title, p.artist];
            p.method = 'library';
        }
        if (p.artist == null && h.context != null) {
            p.artist = h.context;
            p.method = 'library';
        }
        p.placeholder = isPlaceholder(p.title);
        p.confidence = confidence(p, h);
        return p;
    }

    // ---- Catalog: the best of a catalog's songs ----
    // How well a catalog's song fits the line, every reading tried: as read,
    // halves swapped, or all of the line as one.
    function score(p, cand, line) {
        const ca = clean(cand.artist).text, ct = clean(cand.title).text;
        let best = 0;
        if (p.artist != null) {
            best = Math.max(best, f32(f32(0.45) * similarity(p.artist, ca) + f32(0.55) * similarity(p.title, ct)));
            best = Math.max(best, f32(f32(0.45) * similarity(p.title, ca) + f32(0.55) * similarity(p.artist, ct) - f32(0.03)));
        } else {
            // Only a title: it must fit well alone.
            best = Math.max(best, f32(similarity(p.title, ct) * f32(0.8)));
        }
        // All of the line: every word of the candidate's artist and title found in it.
        const cw = foldWords(`${ca} ${ct}`);
        if (cw.length && line.length) {
            const hit = f32(cw.filter((w) => line.includes(w)).length / cw.length);
            const cover = f32(line.filter((w) => cw.includes(w)).length / line.length);
            best = Math.max(best, f32(f32(0.6) * hit + f32(0.4) * cover - f32(0.02)));
        }
        return best;
    }
    // Below this a catalog's song is not taken.
    const ENOUGH = f32(0.72);

    // ---- The rules ----
    rules.songname_parse = ({ lines, artists, context }) => {
        const h = hints(artists, context);
        return (lines || []).map((l) => parseWith(String(l), h));
    };
    rules.songname_clean = (line) => clean(String(line));
    rules.songname_fold = (list) => (list || []).map((s) => fold(String(s)));
    rules.songname_similarity = ({ a, b }) => similarity(String(a), String(b));
    rules.songname_knows = ({ artists, name }) => hints(artists).knows(String(name));
    rules.songname_hints_empty = (artists) => hints(artists).isEmpty;
    rules.songname_is_placeholder = (title) => isPlaceholder(String(title));
    rules.songname_classify = (text) => classify(String(text));
    // { artist, title, free, candidates: [{ artist, title }] }: the best
    // candidate when it is close enough (the last of equals), its score and
    // its title with the version taken off, else null.
    rules.songname_pick = ({ artist, title, free, candidates }) => {
        const p = { artist: artist == null ? null : String(artist), title: String(title) };
        const line = foldWords(String(free || ''));
        let best = null;
        (candidates || []).forEach((c, i) => {
            const s = f32(score(p, { artist: String(c.artist), title: String(c.title) }, line) - f32(i * 0.005));
            if (best === null || s >= best.s) best = { i, s };
        });
        if (best === null || best.s < ENOUGH) return null;
        // The catalog's title may carry the version the rules took off.
        const ct = String(candidates[best.i].title);
        const t = clean(ct).text;
        return { index: best.i, score: Math.min(best.s, f32(0.99)), title: t !== '' ? t : ct };
    };

    // For the other rules files.
    rules._.songname = { fold, similarity, clean, parse: (line, artists, context) => parseWith(String(line), hints(artists, context)), isPlaceholder };
})();
