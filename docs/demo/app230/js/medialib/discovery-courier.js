// ══════════════════════════════════════════════════════════════════════
// Aura Courier as Discovery's source (discovery-sources.js): a track that
// is not in the library is fetched from the Soulseek network through the
// local slskd service the module runs (docs/20-aura-courier.md; commands
// courier_* in src-tauri/src/courier.rs), put into a music folder of the
// library and played.
// ══════════════════════════════════════════════════════════════════════

import { registerSource } from './discovery-sources.js';
import { t as tr } from '../i18n.js';

export const SHARE_DEFAULT = true;
export const SHARE_CAN_TURN_OFF = true;

export const COURIER_TEXTS = {
    name: 'Soulseek',
    get: tr('courier.get'),
    title: 'SOULSEEK',
    what: tr('courier.what'),
    into: tr('courier.into'),
    noRoots: tr('courier.noRoots'),
    login: tr('courier.login'), pass: tr('courier.pass'),
    connect: tr('courier.connect'),
    quick: tr('courier.quick'),
    quickHint: tr('courier.quickHint'),
    own: tr('courier.own'),
    connecting: tr('courier.connecting'),
    firstName: tr('courier.firstName'),
    as: n => tr('courier.as', { n }),
    signOut: tr('courier.signOut'),
    other: tr('courier.other'),
    folder: tr('courier.folder'),
    choose: tr('courier.choose'),
    reset: tr('courier.reset'),
    need: tr('courier.need'),
    share: tr('courier.share'),
    shareWhat: tr('courier.shareWhat'),
    shareOff: tr('courier.shareOff'),
    notFound: tr('courier.notFound'),
    unavailable: n => tr('courier.unavailable', { count: n }),
    failed: e => (e ? tr('courier.failedWhy', { e }) : tr('courier.failed')),
    needsApp: tr('courier.needsApp'),
    pickTitle: tr('courier.pickTitle'),
    welcome: {
        title: tr('courier.welcome.title'),
        what: tr('courier.welcome.what'),
        create: tr('courier.welcome.create'),
        own: tr('courier.welcome.own'),
        close: tr('courier.welcome.close'),
        made: n => tr('courier.welcome.made', { n }),
    },
    banner: tr('courier.banner'),
    bannerCreate: tr('courier.bannerCreate'),
    bannerSettings: tr('courier.bannerSettings'),
};

const LOGIN_STORE = 'auraDiscoverCourierLogin';
export const ROOT_STORE = 'auraDiscoverCourierRoot';
export const SHARE_STORE = 'auraDiscoverCourierShare';
const SHARED_STORE = 'auraDiscoverCourierShared';
const defaultStore = {
    get: k => { try { return localStorage.getItem(k); } catch (_) { return null; } },
    set: (k, v) => { try { localStorage.setItem(k, v); } catch (_) {} },
};

export function extOf(path) {
    const m = /\.([A-Za-z0-9]{2,5})$/.exec(String(path || ''));
    return m ? m[1].toLowerCase() : '';
}

const LOWER = 'abcdefghijklmnopqrstuvwxyz0123456789';
const PASS = 'ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789';

export function randomOf(alphabet, n, bytes = b => globalThis.crypto.getRandomValues(b)) {
    const limit = 256 - (256 % alphabet.length);
    let out = '';
    while (out.length < n) {
        for (const x of bytes(new Uint8Array(n * 2))) {
            if (x < limit) out += alphabet[x % alphabet.length];
            if (out.length === n) break;
        }
    }
    return out;
}
export const randomName = bytes => `aura_${randomOf(LOWER, 8, bytes)}`;
export const randomPassword = bytes => randomOf(PASS, 20, bytes);

const tauri = () => (typeof window !== 'undefined' ? window.__TAURI__ : null) || null;

// ── Интеллектуальный поиск, очистка и обход фильтров ───────────────────

const FOLDER_NAMES_TO_IGNORE = new Set([
    'music', 'audio', 'downloads', 'tracks', 'download', 'sound', 'mp3', 'flac', 'songs'
]);

const ARTIST_STOP_WORDS = new Set([
    'the', 'a', 'an', 'dj', 'mc', 'mr', 'mrs', 'ms', 'lil', 'big', 'and', 'of', 'feat', 'ft'
]);

const KNOWN_ALIASES = {
    'linkin park': ['lp', 'link p'],
    'michael jackson': ['mj'],
    'red hot chili peppers': ['rhcp'],
    'system of a down': ['soad'],
    'twenty one pilots': ['top'],
    'queens of the stone age': ['qotsa'],
    'rage against the machine': ['ratm'],
    'bring me the horizon': ['bmth'],
    'my chemical romance': ['mcr'],
    'guns n roses': ['gnr'],
    'guns n\' roses': ['gnr'],
    'daft punk': ['dp'],
    'ac/dc': ['acdc'],
    'ac dc': ['acdc'],
    'black eyed peas': ['bep'],
    'green day': ['gd'],
    'the prodigy': ['prodigy'],
    'limp bizkit': ['lb'],
    'marilyn manson': ['mm'],
    'depeche mode': ['dm'],
    'foo fighters': ['ff'],
    'nine inch nails': ['nin'],
};

const ARTIST_TRANSLIT = {
    'morgenshtern': 'моргенштерн',
    'моргенштерн': 'morgenshtern',
    'oxxxymiron': 'оксимирон',
    'оксимирон': 'oxxxymiron',
    'skryptonite': 'скриптонит',
    'скриптонит': 'skryptonite',
    'miyagi': 'мияги',
    'мияги': 'miyagi',
    'kino': 'кино',
    'кино': 'kino',
    'basta': 'баста',
    'баста': 'basta',
    'zemfira': 'земфира',
    'земфира': 'zemfira',
    'korol i shut': 'король и шут',
    'король и шут': 'korol i shut',
    'bi 2': 'би 2',
    'би 2': 'bi 2',
    'splin': 'сплин',
    'сплин': 'splin',
    'slava marlow': 'слава марлоу',
    'macan': 'макан',
    'instasamka': 'инстасамка',
};

const KNOWN_TYPOS = {
    'мерен': 'мерин',
};

function fixTypos(text) {
    if (!text) return '';
    return text.split(/\s+/).map(w => {
        const lower = w.toLowerCase();
        return KNOWN_TYPOS[lower] || w;
    }).join(' ');
}

function hasExplicitVersion(str) {
    return /\b(remix|mix|live|acoustic|instrumental|vip|dub|bootleg|mashup)\b/i.test(String(str || ''));
}

/// Чистит строку: убирает любые мусорные скобки в цикле, символы, ID и сайты
function cleanTerm(str, { stripAllTrailingBrackets = true } = {}) {
    let s = String(str || '')
        // 1. Убираем ведущий номер трека вида "01_..." или "03. ..." или "03 - ..."
        .replace(/^\d{1,3}(?:\s*[.\-_]\s*|\s+-\s+)/, '')
        // 2. Убираем сайты-загрузчики (до замены точек)
        .replace(/\b(klickaud|slider\.kz|mp3party|zaycev|hitmo|soundcloud|youtube|youtu\.be|vk\.com)\b/gi, ' ')
        // 3. СРАЗУ меняем подчеркивания, точки, слэши и кавычки на пробелы
        .replace(/[_."'`’|/\\]/g, ' ')
        // 4. Убираем длинные числовые ID (5 и более цифр подряд, напр. 62566205)
        .replace(/\b\d{5,}\b/g, ' ');

    if (stripAllTrailingBrackets) {
        // Вырезаем в цикле ЛЮБЫЕ и сколько угодно скобок после текста:
        // "I need speed (OCT ...)" -> "I need speed", "Track (feat. A) (OST)" -> "Track"
        let prev;
        do {
            prev = s;
            s = s.replace(/(\S)\s*[\(\[][^)\]]*[\)\]]/g, '$1 ');
        } while (s !== prev);
        // Вырезаем и незакрытые скобки в хвосте (если имя файла было обрезано)
        s = s.replace(/(\S)\s*[\(\[][^)\]]*$/g, '$1 ');
    }

    // Удаляем все оставшиеся символы скобок, тире и дефисов
    return s
        .replace(/[\(\)\[\]\{\}]/g, ' ')
        .replace(/[\u2010-\u2015\u2212\uFE58\uFE63\uFF0D—–\-]/g, ' ')
        .replace(/[ёЁ]/g, 'е')
        .replace(/\s+/g, ' ')
        .trim();
}

function stripTailCredits(str) {
    return String(str || '')
        .replace(/\s+\b(prod|produced|feat|ft|featuring)\b.*$/i, '')
        .trim();
}

function stripKeywordsOnly(str) {
    return String(str || '')
        .replace(/\b(prod|produced|feat|ft|featuring|by)\b/gi, ' ')
        .replace(/\s+x\s+/gi, ' ')
        .replace(/\s+/g, ' ')
        .trim();
}

function getInitials(name) {
    const words = String(name || '').split(/\s+/).filter(w => w.length > 1);
    return words.length > 1 ? words.map(w => w[0]).join('') : null;
}

function getDistinctArtistWord(artist) {
    const allWords = String(artist || '').trim().split(/\s+/);
    if (allWords.length < 2) return null;
    const candidates = allWords.filter(w => w.length >= 4 && !ARTIST_STOP_WORDS.has(w.toLowerCase()));
    if (!candidates.length) return null;
    const best = candidates.reduce((b, cur) => (cur.length >= b.length ? cur : b), candidates[0]);
    return best.toLowerCase() !== artist.toLowerCase() ? best : null;
}

const hasCyrillic = s => /[а-я]/i.test(s);

function parseTrackDetails(track) {
    let rawArtist = String(track?.artist?.name ?? track?.artist ?? '').trim();
    let rawTitle = String(track?.name ?? track?.title ?? '').trim();
    const rawAlbum = String(track?.album?.title ?? track?.album ?? '').trim();

    const wasFolderArtist = FOLDER_NAMES_TO_IGNORE.has(rawArtist.toLowerCase());
    if (wasFolderArtist) {
        rawArtist = '';
    }

    if (!rawArtist && rawTitle) {
        const spaced = rawTitle.replace(/_/g, ' ');
        const parts = spaced.split(/\s+[-—–]\s+/);
        if (parts.length >= 2) {
            rawArtist = parts[0];
            rawTitle = parts.slice(1).join(' ');
        }
    }

    const artistClean = cleanTerm(rawArtist);
    const titleClean = cleanTerm(rawTitle, { stripAllTrailingBrackets: true });
    const titleWithVersion = hasExplicitVersion(rawTitle)
        ? cleanTerm(rawTitle, { stripAllTrailingBrackets: false })
        : '';
    const albumClean = cleanTerm(rawAlbum);

    const hasGarbage = /[_]|klickaud|\d{5,}|\((?:oct|ост|ost|из игры|музыка из)/i.test(String(track?.name ?? track?.title ?? ''));

    return {
        wasDirty: wasFolderArtist || hasGarbage,
        rawArtist,
        rawTitle,
        rawAlbum,
        artist: fixTypos(artistClean),
        album: /^(singles?|unknown(\s+album)?)$/i.test(albumClean) ? '' : fixTypos(albumClean),
        titleClean: fixTypos(titleClean),
        titleCore: fixTypos(stripTailCredits(titleClean)),
        titleWithVersion: fixTypos(stripTailCredits(titleWithVersion)),
        titleNoKw: fixTypos(stripKeywordsOnly(titleClean)),
        rawTitleClean: titleClean,
    };
}

export function queryVariantsOf(track) {
    const { artist, album, titleClean, titleCore, titleWithVersion, titleNoKw, rawTitleClean } = parseTrackDetails(track);

    const variants = [];
    const add = q => {
        const trimmed = String(q || '').replace(/\s+/g, ' ').trim();
        if (trimmed && trimmed.length >= 3 && !variants.includes(trimmed)) {
            variants.push(trimmed);
        }
    };

    // 0. Если в названии явно был Remix/Live — сначала ищем именно его
    if (titleWithVersion && titleWithVersion !== titleCore) {
        add(artist ? `${artist} ${titleWithVersion}` : titleWithVersion);
    }

    // 1. Основной чистый запрос: "Capone I need speed", "Chingy I do"
    if (artist && titleCore) {
        add(`${artist} ${titleCore}`);
    }

    // 2. Если артист отсутствует (напр. файл без " - "), ищем без слов feat/prod
    if (!artist && titleNoKw) {
        add(titleNoKw);
    }

    // 3. Транслитерация и словарь известных сокращений
    const lowerArtist = artist.toLowerCase();
    if (ARTIST_TRANSLIT[lowerArtist] && titleCore) {
        add(`${ARTIST_TRANSLIT[lowerArtist]} ${titleCore}`);
    }
    if (KNOWN_ALIASES[lowerArtist] && titleCore) {
        for (const alias of KNOWN_ALIASES[lowerArtist]) {
            add(`${alias} ${titleCore}`);
        }
    }

    // 4. Обход фильтра полного имени: ключевое слово артиста (фамилия) + Трек
    const distinctWord = getDistinctArtistWord(artist);
    if (distinctWord && titleCore) {
        add(`${distinctWord} ${titleCore}`);
    }

    // 5. Обход полного бана артиста: Трек + Альбом вообще без артиста
    if (album && titleCore && album.toLowerCase() !== titleCore.toLowerCase()) {
        add(`${titleCore} ${album}`);
    }

    // 6. Артист + полное название без служебных слов
    if (artist && titleNoKw && titleNoKw !== titleCore) {
        add(`${artist} ${titleNoKw}`);
    }

    // 7. Изолированный поиск ТОЛЬКО по ядру названия (для кириллицы >= 5 букв или длинных фраз >= 10 символов)
    if (titleCore && ((hasCyrillic(titleCore) && titleCore.length >= 5) || (titleCore.includes(' ') && titleCore.length >= 10))) {
        add(titleCore);
    }

    // 8. Аббревиатура по заглавным буквам
    const initials = getInitials(artist);
    if (initials && initials.length >= 2 && titleCore) {
        add(`${initials} ${titleCore}`);
    }

    // 9. Исходное название (если была опечатка как у пира)
    if (rawTitleClean && rawTitleClean !== titleCore) {
        if (hasCyrillic(rawTitleClean) || rawTitleClean.includes(' ')) add(rawTitleClean);
        if (artist) add(`${artist} ${rawTitleClean}`);
    }

    if (variants.length === 0 && titleClean) {
        add(titleClean);
    }

    return variants.slice(0, 6);
}

export function queryOf(track) {
    return queryVariantsOf(track)[0] || '';
}

export function fetchError(res) {
    const s = String(res?.status || '');
    if (s === 'Started' && res.id) return null;
    if (s === 'NotFound') return COURIER_TEXTS.notFound;
    if (s === 'Unavailable') return COURIER_TEXTS.unavailable(Number(res.found) || 0);
    return COURIER_TEXTS.failed(s);
}

export function createCourierSource({
    invoke = (c, a) => tauri()?.core?.invoke(c, a) ?? Promise.reject(new Error(COURIER_TEXTS.needsApp)),
    listen = (ev, fn) => tauri()?.event?.listen(ev, fn) ?? Promise.resolve(() => {}),
    roots = async () => (await invoke('lib_call', { cmd: 'lib_roots', args: {} })) || [],
    store = defaultStore,
    bytes,
} = {}) {
    let info = { installed: false, signedIn: false, username: null, downloadsDir: null };
    let known = false;

    const rootFor = async () => {
        const all = ((await roots()) || []).map(String);
        if (!all.length) throw new Error(COURIER_TEXTS.noRoots);
        const kept = store.get(ROOT_STORE);
        return all.includes(kept) ? kept : all[0];
    };
    const subs = new Set();
    const set = (i) => { if (i) { info = i; known = true; } for (const fn of [...subs]) { try { fn(info); } catch (_) {} } return info; };

    const src = {
        id: 'courier',
        name: COURIER_TEXTS.name,
        ready: () => !!info.signedIn,
        info: () => info,
        known: () => known,
        onInfo(fn) { subs.add(fn); return () => subs.delete(fn); },

        async refresh() {
            set(await invoke('courier_info'));
            if (info.installed && !info.signedIn && info.username) set(await invoke('courier_init', { install: false }));
            if (info.signedIn) await src.applySharing().catch(() => {});
            return info;
        },
        async signIn(name, pass) {
            set(await invoke('courier_sign_in', { name, pass }));
            await src.applySharing().catch(() => {});
            return info;
        },
        async quickStart() {
            let last = null;
            for (let i = 0; i < 3; i++) {
                try { return await src.signIn(randomName(bytes), randomPassword(bytes)); } catch (e) {
                    last = e;
                    if (!/reject|password|taken|exist/i.test(String(e?.message || e))) break;
                }
            }
            throw last;
        },
        async cancel(id) { if (id) await invoke('courier_cancel', { id }); },
        async signOut() { return set(await invoke('courier_sign_out')); },
        async setFolder(dir) { return set(await invoke('courier_set_downloads_dir', { dir: dir || null })); },

        sharing: () => store.get(SHARE_STORE) === '1',
        sharingAsked: () => store.get(SHARE_STORE) != null,
        async setSharing(on) {
            store.set(SHARE_STORE, on ? '1' : '0');
            return src.applySharing();
        },
        async applySharing() {
            if (!info.installed || !src.sharingAsked()) return;
            const dirs = src.sharing() ? ((await roots()) || []).map(String) : [];
            const key = JSON.stringify(dirs);
            if (store.get(SHARED_STORE) === key) return;
            await invoke('courier_set_shared', { dirs });
            store.set(SHARED_STORE, key);
        },

        async find(track) {
            if (!info.signedIn || !queryOf(track)) return null;
            return { label: COURIER_TEXTS.get, track };
        },

        async get(offer, { onProgress, onStart, track } = {}) {
            const t = track || offer?.track || offer || {};
            const into = await rootFor();
            const queries = queryVariantsOf(t);

            let res = null;
            let lastBad = null;

            for (let i = 0; i < queries.length; i++) {
                const q = queries[i];
                try {
                    res = await invoke('courier_fetch', { query: q });
                    if (res?.status === 'Started' && res.id) {
                        break;
                    }
                    if (res?.status === 'Unavailable') {
                        break;
                    }
                } catch (e) {
                    lastBad = String(e?.message || e);
                }
            }

            const bad = fetchError(res);
            if (bad) throw new Error(lastBad || bad);
            onStart?.(res.id);

            const what = { quality: res.quality || '', size: Number(res.size) || 0, found: Number(res.found) || 0 };
            onProgress?.(0, { state: 'Started', ...what });
            const off = await listen('courier-progress', (ev) => {
                const p = ev?.payload;
                if (p?.id === res.id) onProgress?.(Math.max(0, Math.min(1, (Number(p.percent) || 0) / 100)), { ...what, ...p });
            });
            let end;
            try {
                end = await invoke('courier_wait', { id: res.id });
            } finally {
                try { off?.(); } catch (_) {}
            }
            if (end?.state !== 'Succeeded' || !end.path) throw new Error(COURIER_TEXTS.failed(end?.error));
            const ext = extOf(end.path);

            const parsed = parseTrackDetails(t);
            const saveArtist = parsed.wasDirty
                ? (parsed.artist || 'Unknown Artist')
                : (parsed.rawArtist || parsed.artist || 'Unknown Artist');
            const saveTitle = parsed.wasDirty
                ? (parsed.titleCore || parsed.titleClean || parsed.rawTitle)
                : (parsed.rawTitle || parsed.titleClean);

            const r = await invoke('lib_import_track', {
                ask: {
                    root: into,
                    artist: saveArtist,
                    album: parsed.rawAlbum || 'Singles',
                    track: Number(t.trackNumber || t.track) || null,
                    title: saveTitle,
                    ext,
                    audioPath: end.path,
                    coverUrl: t.coverXl || t.image || null,
                },
            });
            return { path: r?.path || end.path, existed: !!r?.existed, quality: res.quality, tag: ext.toUpperCase() };
        },
    };
    return src;
}

export const needsWelcome = i => !!i && !i.signedIn && !i.username;

// ── pieces of the page ─────────────────────────────────────────────────

function ownAccount(src, el, button, say, done) {
    const box = el('div', 'ml-ds-own');
    const field = (label, type, value) => {
        const row = el('div', 'ml-ds-krow');
        const inp = el('input', 'ml-ds-kin');
        inp.type = type;
        inp.autocomplete = 'off';
        inp.spellcheck = false;
        inp.value = value || '';
        row.append(el('span', 'ml-dp-lbl', label.toUpperCase()), inp);
        box.append(row);
        return inp;
    };
    const name = field(COURIER_TEXTS.login, 'text', defaultStore.get(LOGIN_STORE));
    const pass = field(COURIER_TEXTS.pass, 'password', '');
    const go = button('ml-btn pri ml-ds-connect', COURIER_TEXTS.connect);
    const doGo = async () => {
        const n = name.value.trim();
        if (!n || !pass.value) { say(COURIER_TEXTS.need, 'err'); return; }
        defaultStore.set(LOGIN_STORE, n);
        go.disabled = true;
        say(COURIER_TEXTS.connecting);
        try { await src.signIn(n, pass.value); pass.value = ''; say(''); done?.(); } catch (e) { say(String(e?.message || e), 'err'); } finally { go.disabled = false; }
    };
    go.addEventListener('click', doGo);
    pass.addEventListener('keydown', e => { if (e.key === 'Enter') doGo(); });
    const foot = el('div', 'ml-ds-kfoot');
    foot.append(go, el('span', 'ml-ds-khint', COURIER_TEXTS.firstName));
    box.append(foot);
    return box;
}

function shareBox(el, checked, onChange, { disabled = false, hintOff = true } = {}) {
    const box = el('label', 'ml-ds-share');
    const cb = el('input');
    cb.type = 'checkbox';
    cb.checked = checked;
    cb.disabled = disabled;
    cb.addEventListener('change', () => onChange?.(cb.checked));
    const txt = el('div');
    txt.append(el('b', null, COURIER_TEXTS.share), el('div', 'ml-ds-khint', COURIER_TEXTS.shareWhat));
    if (hintOff) txt.append(el('div', 'ml-ds-khint', COURIER_TEXTS.shareOff));
    box.append(cb, txt);
    box.isOn = () => cb.checked;
    return box;
}

export function welcomeDialog(src, el, button, { onDone, onClose } = {}) {
    const T = COURIER_TEXTS.welcome;
    const veil = el('div', 'ml-ds-modal');
    const card = el('div', 'ml-ds-mcard');
    card.setAttribute('role', 'dialog');
    card.setAttribute('aria-modal', 'true');
    const sayEl = el('div', 'ml-ds-ksay');
    const say = (t, cls = '') => { sayEl.textContent = t; sayEl.className = `ml-ds-ksay ${cls}`; };
    const share = shareBox(el, src.sharingAsked() ? src.sharing() : SHARE_DEFAULT);
    const finish = async () => {
        await src.setSharing(share.isOn()).catch(() => {});
        veil.remove();
        onDone?.();
    };
    const create = button('ml-btn pri', T.create);
    const own = button('ml-btn', T.own);
    const close = button('ml-btn ml-ds-mclose', T.close);
    const btns = el('div', 'ml-ds-mbtns');
    btns.append(create, own, el('span', 'ml-grow'), close);
    const ownBox = el('div');
    create.addEventListener('click', async () => {
        create.disabled = own.disabled = true;
        say(COURIER_TEXTS.connecting);
        try { await src.quickStart(); say(T.made(src.info().username || ''), 'ok'); await finish(); } catch (e) {
            say(String(e?.message || e), 'err');
            create.disabled = own.disabled = false;
        }
    });
    own.addEventListener('click', () => {
        own.disabled = true;
        ownBox.append(ownAccount(src, el, button, say, finish));
        ownBox.querySelector('input')?.focus();
    });
    close.addEventListener('click', () => { veil.remove(); onClose?.(); });
    veil.addEventListener('keydown', e => { if (e.key === 'Escape') { veil.remove(); onClose?.(); } });
    card.append(el('div', 'ml-dp-title', T.title.toUpperCase()), el('div', 'ml-ds-khint', T.what), share, btns, ownBox, sayEl);
    veil.append(card);
    return veil;
}

export function connectBanner(src, el, button, { onSettings, onAsk } = {}) {
    const b = el('div', 'ml-ds-banner');
    const create = button('ml-btn pri', COURIER_TEXTS.bannerCreate);
    const set = button('ml-btn', COURIER_TEXTS.bannerSettings);
    const msg = el('span', null, COURIER_TEXTS.banner);
    b.append(msg, el('span', 'ml-grow'), create, set);
    create.addEventListener('click', async () => {
        if (!src.sharingAsked()) { onAsk?.(); return; }
        create.disabled = true;
        msg.textContent = COURIER_TEXTS.connecting;
        try { await src.quickStart(); } catch (e) { msg.textContent = String(e?.message || e); create.disabled = false; }
    });
    set.addEventListener('click', () => onSettings?.());
    const paint = () => { b.hidden = !src.known() || src.ready(); };
    const off = src.onInfo(paint);
    paint();
    b.destroy = off;
    return b;
}

export function courierCard(src, el, button) {
    const c = el('div', 'ml-ds-cour');
    c.append(el('div', 'ml-ds-khint', COURIER_TEXTS.what));
    const sayEl = el('div', 'ml-ds-ksay');
    const say = (t, cls = '') => { sayEl.textContent = t; sayEl.className = `ml-ds-ksay ${cls}`; };
    const body = el('div', 'ml-ds-cbody');
    c.append(body, sayEl);
    const err = e => say(String(e?.message || e), 'err');
    let another = false;

    const paint = () => {
        const i = src.info();
        body.replaceChildren();
        if (i.signedIn && !another) {
            const row = el('div', 'ml-ds-krow');
            const other = button('ml-lk', COURIER_TEXTS.other);
            other.addEventListener('click', () => { another = true; paint(); });
            const out = button('ml-lk dim', COURIER_TEXTS.signOut);
            out.addEventListener('click', () => src.signOut().then(paint, err));
            row.append(el('span', 'ml-ds-inlib', COURIER_TEXTS.as(i.username || '')), el('span', 'ml-grow'), other, out);
            body.append(row);
        } else {
            const quick = button('ml-btn pri', COURIER_TEXTS.quick);
            quick.addEventListener('click', async () => {
                quick.disabled = true;
                say(COURIER_TEXTS.connecting);
                try { await src.quickStart(); another = false; say(''); paint(); } catch (e) { err(e); quick.disabled = false; }
            });
            body.append(quick, el('div', 'ml-ds-khint', COURIER_TEXTS.quickHint), el('div', 'ml-dp-lbl', COURIER_TEXTS.own.toUpperCase()),
                ownAccount(src, el, button, say, () => { another = false; paint(); }));
        }
        if (SHARE_CAN_TURN_OFF) {
            body.append(shareBox(el, src.sharing(), on => src.setSharing(on).then(() => say(''), err), { hintOff: false }));
        }
        const into = el('div', 'ml-ds-krow');
        const sel = el('select', 'ml-dp-sel');
        into.append(el('span', 'ml-dp-lbl', COURIER_TEXTS.into), sel);
        body.append(into);
        Promise.resolve(tauri()?.core?.invoke('lib_call', { cmd: 'lib_roots', args: {} })).then(roots => {
            const all = (roots || []).map(String);
            for (const r of all) { const o = el('option', null, r); o.value = r; sel.append(o); }
            const kept = defaultStore.get(ROOT_STORE);
            if (all.includes(kept)) sel.value = kept;
            if (!all.length) say(COURIER_TEXTS.noRoots, 'err');
        }).catch(() => {});
        sel.addEventListener('change', () => defaultStore.set(ROOT_STORE, sel.value));
        if (i.installed && i.downloadsDir) {
            const row = el('div', 'ml-ds-krow');
            const pick = button('ml-btn', COURIER_TEXTS.choose);
            pick.addEventListener('click', async () => {
                const open = tauri()?.dialog?.open;
                if (!open) return;
                const dir = await open({ directory: true, multiple: false, title: COURIER_TEXTS.pickTitle });
                if (dir) src.setFolder(String(dir)).then(paint, err);
            });
            const def = button('ml-lk dim', COURIER_TEXTS.reset);
            def.addEventListener('click', () => src.setFolder(null).then(paint, err));
            row.append(el('span', 'ml-dp-lbl', COURIER_TEXTS.folder), el('span', 'ml-ds-cdir', i.downloadsDir), pick, def);
            body.append(row);
        }
    };
    paint();
    src.refresh().then(paint, () => {});
    return c;
}

export const courier = createCourierSource();
export let courierReady = Promise.resolve(null);
if (tauri()?.core?.invoke) {
    registerSource(courier);
    let was = false;
    courier.onInfo((i) => { if (!!i.signedIn !== was) { was = !!i.signedIn; registerSource(courier); } });
    courierReady = courier.refresh().catch(() => null);
}