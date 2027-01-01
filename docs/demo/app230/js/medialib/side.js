// ══════════════════════════════════════════════════════════════════════
// The landscape window's left column for the library: the sections (Albums,
// Artists, Genres, Folders, Playlists, with their counts) and the music
// folders — each with the scan's state, Add folder, read them again. A
// section chosen here is told to the wide browser (api.js 'select'); the
// browser's own changes light the section here ('section').
// ══════════════════════════════════════════════════════════════════════

import { t as tr } from '../i18n.js';
import { lib, emit, onMediaLibrary, watchStatus, addFolder, rescan } from './api.js';
import { SECTIONS, TOOLS, plural, scanShown, libNews } from './model.js';
import { playlists } from './play.js';
import { LIB_TEXTS } from './view.js';
import { fetchQueue } from './restore.js';

// Drawn on the 16 px grid they are shown at (css/medialib.css .ml-si svg):
// straight strokes run through pixel centres (.5), so a line is one sharp
// line at 100 % and stays even at 125 % and 150 %. A 24-unit drawing shown
// at 16 px put every line between pixels: soft, uneven, a moire from afar.
const ICONS = {
    discovery: '<svg viewBox="0 0 16 16"><circle cx="8" cy="8" r="6.5"/><path d="M10.5 5.5 9.2 9.2 5.5 10.5 6.8 6.8z"/></svg>',
    albums: '<svg viewBox="0 0 16 16"><circle cx="8" cy="8" r="6.5"/><circle cx="8" cy="8" r="2"/></svg>',
    artists: '<svg viewBox="0 0 16 16"><circle cx="8" cy="5" r="2.5"/><path d="M2.5 14.5c.5-3 2.7-4.5 5.5-4.5s5 1.5 5.5 4.5"/></svg>',
    genres: '<svg viewBox="0 0 16 16"><path d="M5.5 12V3.5l8-1.5v8.5"/><circle cx="3.5" cy="12" r="2"/><circle cx="11.5" cy="10.5" r="2"/></svg>',
    folders: '<svg viewBox="0 0 16 16"><path d="M1.5 3.5h4.5l1.5 1.5h7v8.5h-13z"/></svg>',
    playlists: '<svg viewBox="0 0 16 16"><path d="M2.5 4.5h8M2.5 8h8M2.5 11.5h4.5"/><path d="M10.5 9.5v5l4-2.5z"/></svg>',
    conversions: '<svg viewBox="0 0 16 16"><path d="M2.5 5.5h11l-3-3M13.5 10.5h-11l3 3"/></svg>',
    dupes: '<svg viewBox="0 0 16 16"><rect x="5.5" y="5.5" width="9" height="9" rx="1.5"/><path d="M10.5 5.5v-3a1 1 0 0 0-1-1h-7a1 1 0 0 0-1 1v7a1 1 0 0 0 1 1h3"/></svg>',
    top: '<svg viewBox="0 0 16 16"><path d="M3.5 13.5v-5M6.5 13.5v-11M9.5 13.5v-4M12.5 13.5v-7.5"/></svg>',
    recent: '<svg viewBox="0 0 16 16"><circle cx="8" cy="8" r="6.5"/><path d="M8 4.5V8l2.5 1.5"/></svg>',
    organizer: '<svg viewBox="0 0 16 16"><path d="M1.5 3.5h4.5l1.5 1.5h7v8.5h-13z"/><path d="M5 8.5h6M5 10.5h3.5"/></svg>',
    analyzer: '<svg viewBox="0 0 16 16"><path d="M1.5 11 4 5l2 4 2-2.5 2 3.5 1.5-6 2.5 5"/><path d="M1.5 14.5h13"/></svg>',
    soundstage: '<svg viewBox="0 0 16 16"><circle cx="8" cy="8" r="2"/><circle cx="3.5" cy="4.5" r="1.5"/><circle cx="12.5" cy="4.5" r="1.5"/><path d="M1.5 13.5c1.8-1.7 4-2.5 6.5-2.5s4.7.8 6.5 2.5"/></svg>',
    visualizer: '<svg viewBox="0 0 16 16"><path d="M1.5 8c1.6-5 3-5 4.3 0s2.8 5 4.4 0 2.7-5 4.3 0"/></svg>',
};

const el = (tag, cls, text) => {
    const e = document.createElement(tag);
    if (cls) e.className = cls;
    if (text != null) e.textContent = text;
    return e;
};

/// "311 albums · 978 tracks · 37 copies hidden": the unique ones counted.
function totalLine(s) {
    const c = s.copies || 0;
    const albums = (s.albums || 0) - (s.albumCopies || 0);
    return `${plural(albums, 'album')} · ${plural((s.tracks || 0) - c, 'track')}${c ? ' · ' + tr('lib.copiesHidden', { count: c }) : ''}`;
}

/// Mounts the side into `host`. Returns { setSection(name), destroy() }.
export function mountLibrarySide(host) {
    const root = el('div', 'ml-side');
    root.innerHTML = `<div class="ml-sh">${tr('lib.sideLibrary')}</div><div class="ml-sitems"></div>
      <div class="ml-sh">${tr('lib.sideFolders')}<button type="button" class="ml-sadd" data-tip="${LIB_TEXTS.addFolderShort}">+</button></div>
      <div class="ml-sfolders"></div>
      <div class="ml-sacts"><button type="button" class="ml-lk ml-srescan">${LIB_TEXTS.rescan}</button><button type="button" class="ml-lk ml-smanage">⚙ ${LIB_TEXTS.manage}</button></div>`;
    const items = root.querySelector('.ml-sitems');
    const folders = root.querySelector('.ml-sfolders');
    const counts = {};
    let current = 'albums';
    try { current = JSON.parse(localStorage.getItem('auraMediaLib.wide') || '{}').tab || 'albums'; } catch (_) {}

    // Discovery heads the LIBRARY list (Anton 8.12), the other tools under
    // TOOLS.
    const order = ['discovery', ...SECTIONS, ...TOOLS.filter(t => t !== 'discovery')];
    for (const s of order) {
        if (s === TOOLS.find(t => t !== 'discovery')) items.append(el('div', 'ml-sh ml-sh-in', LIB_TEXTS.tools));
        const b = el('button', 'ml-si');
        b.type = 'button';
        b.dataset.sec = s;
        b.innerHTML = ICONS[s];
        b.append(el('span', 'ml-sl', LIB_TEXTS.tabs[s]), el('span', 'ml-sn'));
        b.addEventListener('click', e => {
            if (e.detail > 0) b.blur();
            setSection(s);
            emit({ type: 'select', section: s });
        });
        items.append(b);
        counts[s] = b.querySelector('.ml-sn');
    }

    // Discovery's count: the downloads under way (running or waiting), in a
    // circle; nothing when there are none (Anton 13.12: no empty bar).
    const paintDownloads = () => {
        const n = (fetchQueue?.list?.() || []).filter(j => j.state === 'running' || j.state === 'waiting').length;
        // A round badge with the count (Anton 13.12), turning while one runs.
        counts.discovery.textContent = n ? String(n) : '';
        counts.discovery.classList.toggle('ml-dlc', n > 0);
        counts.discovery.title = n ? tr('lib.sideDownloads', { count: n }) : '';
    };
    fetchQueue?.onChange?.(paintDownloads);
    paintDownloads();

    function setSection(name) {
        current = name;
        for (const b of items.children) b.classList.toggle('on', b.dataset.sec === name);
    }

    async function loadCounts(s) {
        counts.albums.textContent = s?.albums ?? '';
        counts.playlists.textContent = playlists().length;
        counts.organizer.textContent = s?.copies || '';
        try { counts.artists.textContent = (await lib('lib_artists', {})).length; } catch (_) {}
        try { counts.genres.textContent = (await lib('lib_genres')).length; } catch (_) {}
    }

    function paintFolders(s) {
        folders.replaceChildren();
        const roots = s?.roots || [];
        if (!roots.length) {
            folders.append(el('div', 'ml-fold-none', LIB_TEXTS.noFolder));
        }
        for (const r of roots) {
            const f = el('div', 'ml-fold');
            f.title = r;
            // The folder's own name first; where it is, under it.
            const name = String(r).replace(/[\\/]+$/, '').split(/[\\/]/).pop() || r;
            f.append(el('div', 'ml-fp', name));
            if (name !== r) f.append(el('div', 'ml-fpath', r));
            const busy = scanShown(s);
            const m = busy
                ? (s.total ? tr('lib.readingOf', { done: s.done, total: s.total }) : tr('lib.looking'))
                : totalLine(s);
            if (busy || roots.length === 1) f.append(el('div', 'ml-fmeta', m));
            if (busy && s.total) {
                const bar = el('div', 'ml-fbar');
                const i = el('i');
                i.style.width = `${Math.round((100 * (s.done || 0)) / s.total)}%`;
                bar.append(i);
                f.append(bar);
            }
            f.addEventListener('click', () => { setSection('folders'); emit({ type: 'select', section: 'folders', folder: r }); });
            folders.append(f);
        }
        if (roots.length > 1 && !scanShown(s)) {
            folders.append(el('div', 'ml-fmeta ml-ftot', totalLine(s)));
        }
    }

    root.querySelector('.ml-sadd').addEventListener('click', async e => {
        if (e.detail > 0) e.currentTarget.blur();
        try { await addFolder(); } catch (err) { console.warn(err); }
    });
    root.querySelector('.ml-srescan').addEventListener('click', () => rescan().catch(() => {}));
    root.querySelector('.ml-smanage').addEventListener('click', () => { setSection('folders'); emit({ type: 'select', section: 'folders', root: true }); });

    let last = null;
    const off = onMediaLibrary(ev => {
        if (ev.type === 'status') {
            const s = ev.status;
            paintFolders(s);
            if (!last || last.albums !== s.albums || last.copies !== s.copies || libNews(s, ev.was).lists) loadCounts(s);
            last = s;
        } else if (ev.type === 'section' && ev.layout === 'wide') {
            setSection(ev.section);
            counts.playlists.textContent = playlists().length;   // one made or deleted
        }
    });
    const offStatus = watchStatus();
    host.append(root);
    setSection(current);

    return {
        setSection,
        destroy() { off(); offStatus(); root.remove(); },
    };
}
