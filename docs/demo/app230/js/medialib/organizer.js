// ══════════════════════════════════════════════════════════════════════
// The library's Organizer page (Anton's design, local/tmp/organizer/
// organizer-mock.html): three tabs. Sort library: which folder, Analyze,
// the progress, then the plan: each album with its files' old and new
// places and tags, by how sure the match is. Once the user says so (asked
// once), each album found for sure goes to its place in the music folder as
// it is found, tagged and with its cover; the work goes on by itself at the
// app's next start, and ends with a report (Anton 08.12). An older run's NEW
// LIBRARY is offered to be moved in, and the old folders with no music left
// to go to the Recycle Bin. Duplicates: the Duplicates page as it was, now a
// tab here. History: the albums moved, each with Undo.
// ══════════════════════════════════════════════════════════════════════

import { lib, libStatus, onMediaLibrary } from './api.js';
import { dupesPage, SCOPE_KEY } from './dupes.js';
import {
    albumsOf, filterAlbums, tagChanges, etaText, jobLine, jobBars, percent, confClass, albumMeta, isRunning, STATE_TEXT, reportItems, rootTracks, scopeChoice,
    readyToMove, albumMovable, sizeText, leftoversSum, leftoverLine,
} from './organizer-model.js';
import { t as tr } from '../i18n.js';

/// The user's one answer: sort albums found for sure into the music folder ('1'), or only plan ('0').
const MOVE_STORE = 'auraOrgMove';

const TAB_KEY = 'auraOrgTab';
const SCOPE_STORE = 'auraOrgScope';
/// Set elsewhere (Folders): the Organizer opens on its Duplicates tab.
export const DUPES_TAB = 'dupes';
const CHUNK = 40;

// The tag names tagChanges() gives, as shown.
const TAG_FIELDS = { title: tr('org.fTitle'), artist: tr('org.fArtist'), album: tr('org.fAlbum'), 'album artist': tr('org.fAlbumArtist'), year: tr('org.fYear'), track: tr('org.fTrack') };

const TEXTS = {
    tabs: { sort: tr('org.tabSort'), dupes: tr('org.tabDupes'), history: tr('org.tabHistory') },
    what: tr('org.what'), folder: tr('org.folder'),
    analyze: tr('org.analyze'), again: tr('org.again'), stop: tr('org.stop'),
    layout: tr('org.layout'),
    noPlan: tr('org.noPlan'),
    noRoots: tr('org.noRoots'),
    noScope: tr('org.noScope'),
    noMusic: f => tr('org.noMusic', { folder: f }),
    goTip: tr('org.goTip'),
    move: tr('org.move'),
    moveTip: tr('org.moveTip'),
    ask: tr('org.ask'),
    askYes: tr('org.askYes'), askNo: tr('org.askNo'),
    pending: tr('org.pending'), goOn: tr('org.goOn'),
    kpi: { ready: tr('org.kpiReady'), check: tr('org.kpiCheck'), unknown: tr('org.kpiUnknown'), duplicate: tr('org.kpiDuplicate'), inPlace: tr('org.kpiInPlace') },
    chips: { all: tr('org.chipAll'), moved: tr('org.chipMoved'), ready: tr('org.chipReady'), check: tr('org.chipCheck'), duplicate: tr('org.chipDuplicate'), unknown: tr('org.chipUnknown'), problems: tr('org.chipProblems') },
    report: tr('org.report'), reportOn: tr('org.reportOn'),
    movedTo: tr('org.movedTo'), problem: w => tr('org.problem', { why: w }),
    search: tr('org.search'),
    unknownHead: n => tr('org.unknownHead', { count: n }),
    unknownSub: tr('org.unknownSub'),
    via: { sound: tr('org.viaSound'), tags: tr('org.viaTags'), search: tr('org.viaSearch') },
    same: p => tr('org.same', { name: p }),
    stays: tr('org.stays'),
    more: n => tr('org.more', { n }),
    footMoving: tr('org.footMoving'),
    footPlan: tr('org.footPlan'),
    moveAll: (n, f) => tr('org.moveAll', { count: n }),
    moveAllTip: tr('org.moveAllTip'),
    moveAllAsk: (n, f) => tr('org.moveAllAsk', { count: n, files: tr('org.files', { count: f }) }),
    moveOne: tr('org.moveOne'),
    moveOneTip: tr('org.moveOneTip'),
    moveLocked: tr('org.moveLocked'),
    history: tr('org.history'),
    undo: tr('org.undo'), undoAll: tr('org.undoAll'), undone: tr('org.undone'), undoAsk: n => tr('org.undoAsk', { count: n }),
    undoDone: (n, f) => tr('org.undoDone', { count: n }) + (f ? tr('org.undoFailed', { n: f }) : ''),
    histFiles: n => tr('org.files', { count: n }),
    others: tr('org.others'),
    madeAt: t => tr('org.madeAt', { when: new Date(t * 1000).toLocaleString() }),
    merge: (n, root) => tr('org.merge', { count: n, root }),
    mergeBtn: (n, root) => tr('org.mergeBtn', { root, files: tr('org.files', { count: n }) }),
    mergeAsk: (n, root) => tr('org.mergeAsk', { count: n, root }),
    mergeDone: (n, s) => tr('org.mergeDone', { count: n }) + (s ? tr('org.mergeStayed', { n: s }) : ''),
    left: (n, size) => tr('org.left', { count: n, size }),
    leftBtn: tr('org.leftBtn'),
    leftShow: tr('org.leftShow'), leftHide: tr('org.leftHide'),
    leftAsk: (n, size) => tr('org.leftAsk', { count: n, size }),
    leftDone: (n, size, s) => tr('org.leftDone', { count: n, size }) + (s ? tr('org.leftKept', { n: s }) : ''),
};

function el(tag, cls, text) {
    const n = document.createElement(tag);
    if (cls) n.className = cls;
    if (text != null) n.textContent = text;
    return n;
}
const button = (cls, text) => { const b = el('button', cls, text); b.type = 'button'; return b; };
const store = {
    get: k => { try { return localStorage.getItem(k); } catch (_) { return null; } },
    set: (k, v) => { try { localStorage.setItem(k, v); } catch (_) {} },
};

export function organizerPage(ctx) {
    const node = el('div', 'ml-orgp');
    const tabs = el('div', 'ml-og-tabs');
    const body = el('div', 'ml-og-body');
    // No title of its own: the library's head names the page (Anton 08.12).
    node.append(tabs, body);

    let fromFolders = false;
    try { fromFolders = !!sessionStorage.getItem(SCOPE_KEY); } catch (_) {}
    let tab = fromFolders ? 'dupes' : store.get(TAB_KEY) || 'sort';
    if (!TEXTS.tabs[tab]) tab = 'sort';
    let inner = null;

    function paintTabs() {
        tabs.replaceChildren(...Object.entries(TEXTS.tabs).map(([k, t]) => {
            const b = button('ml-og-tab' + (k === tab ? ' on' : ''), t);
            if (k === 'dupes' && libStatus()?.copies) b.append(el('i', null, String(libStatus().copies)));
            b.addEventListener('click', () => { if (k !== tab) show(k); });
            return b;
        }));
    }

    async function show(k) {
        tab = k;
        store.set(TAB_KEY, k);
        paintTabs();
        inner?.__leave?.();
        inner = k === 'dupes' ? dupesPage(ctx) : k === 'history' ? historyTab() : sortTab();
        body.replaceChildren(inner);
        inner.__after?.();
    }

    // ── History: empty until Apply exists ───────────────────────────────
    function historyTab() {
        const n = el('div', 'ml-og-hist');
        async function load() {
            let rows = [];
            try { rows = await lib('lib_org_history'); } catch (_) {}
            if (!rows.length) { n.replaceChildren(el('div', 'ml-og-note', TEXTS.history)); return; }
            const live = rows.filter(r => r.state !== 'undone');
            const head = el('div', 'ml-og-row');
            const all = button('ml-btn ml-og-stop', TEXTS.undoAll);
            all.hidden = !live.length;
            all.addEventListener('click', () => undo(null, live.length));
            head.append(el('span', 'ml-og-made', `${live.length} / ${rows.length}`), el('span', 'ml-grow'), all);
            n.replaceChildren(head, ...rows.map(r => {
                const row = el('div', 'ml-og-hr' + (r.state === 'undone' ? ' off' : ''));
                const info = el('div', 'ml-og-ai');
                info.append(el('div', 't', r.title), el('div', 's', [new Date(r.at * 1000).toLocaleString(), TEXTS.histFiles(r.files), r.to].filter(Boolean).join(' · ')));
                row.append(info);
                if (r.state === 'undone') row.append(el('span', 'ml-og-made', TEXTS.undone));
                else {
                    const b = button('ml-btn ml-og-stop', TEXTS.undo);
                    b.addEventListener('click', () => undo([r.id], 1));
                    row.append(b);
                }
                return row;
            }));
        }
        async function undo(ids, count) {
            if (!window.confirm(TEXTS.undoAsk(count))) return;
            try {
                const r = await lib('lib_org_undo', ids ? { ids } : {});
                ctx.toast(TEXTS.undoDone(r.back || 0, (r.failed || []).length));
            } catch (e) { ctx.toast(String(e?.message || e)); }
            load();
        }
        n.__after = load;
        n.__refresh = load;
        return n;
    }

    // ── Sort library ────────────────────────────────────────────────────
    function sortTab() {
        const root = el('div', 'ml-og-sort');
        const form = el('div', 'ml-og-form');
        const job = el('div', 'ml-og-job');
        const plan = el('div', 'ml-og-plan');
        // An older run's NEW LIBRARY to move in; the old folders with no music left.
        const tidy = el('div', 'ml-og-tidy');
        root.append(form, job, tidy, plan);
        const S = { job: null, plan: null, chip: 'all', q: '', shown: CHUNK, timer: 0, open: new Set() };

        const sel = el('select', 'ml-dp-sel ml-og-sel');
        const go = button('ml-btn ml-og-go', TEXTS.analyze);
        const stop = button('ml-btn ml-og-stop', TEXTS.stop);
        const lab = el('label', 'ml-dp-scope');
        lab.append(el('span', 'ml-dp-lbl', TEXTS.folder), sel);
        const row = el('div', 'ml-og-row');
        const mv = el('label', 'ml-og-move');
        const mvBox = el('input');
        mvBox.type = 'checkbox';
        mvBox.checked = store.get(MOVE_STORE) === '1';
        mv.append(mvBox, el('span', null, TEXTS.move));
        mv.dataset.tip = TEXTS.moveTip;
        mvBox.addEventListener('change', () => store.set(MOVE_STORE, mvBox.checked ? '1' : '0'));
        row.append(lab, mv, el('span', 'ml-grow'), stop, go);
        // Only the folder and the buttons: the words come with the data
        // (the layout over the plan, the rest in the empty page; Anton 08.12).
        go.dataset.tip = TEXTS.goTip;
        const ask = el('div', 'ml-og-ask');
        ask.hidden = true;
        // Why Analyze cannot start, or found nothing: said, never a silent press.
        const hint = el('div', 'ml-og-hint');
        hint.hidden = true;
        const say = t => { hint.textContent = t || ''; hint.hidden = !t; };
        form.append(row, hint, ask);

        /// The one question (asked the first time only): move as found?
        function asked() {
            if (store.get(MOVE_STORE) != null) return Promise.resolve(store.get(MOVE_STORE) === '1');
            return new Promise(done => {
                const yes = button('ml-btn pri', TEXTS.askYes);
                const no = button('ml-btn', TEXTS.askNo);
                const pick = v => { store.set(MOVE_STORE, v ? '1' : '0'); mvBox.checked = v; ask.hidden = true; done(v); };
                yes.addEventListener('click', () => pick(true));
                no.addEventListener('click', () => pick(false));
                const btns = el('div', 'ml-og-row');
                btns.append(el('span', 'ml-grow'), no, yes);
                ask.replaceChildren(el('div', 'ml-og-asktxt', TEXTS.ask), btns);
                ask.hidden = false;
            });
        }

        /// The folder list follows the library's status: built when the page
        /// is, it was empty for good when the first status (read from the
        /// disk at the app's start) came after it, and Analyze did nothing.
        let counts = null;
        let counting = null;
        let shownRoots = '';
        async function paintScope() {
            const roots = libStatus()?.roots || [];
            if (roots.length && !counts && !store.get(SCOPE_STORE)) {
                // The tracks in each music folder: the one with music is the default.
                counting ||= lib('lib_albums', { dupes: true }).then(a => rootTracks(roots, a), () => new Map());
                counts = await counting;
            }
            const { opts, value } = scopeChoice(roots, store.get(SCOPE_STORE), counts);
            const key = opts.join('|');
            if (key !== shownRoots) {
                shownRoots = key;
                const was = sel.value;
                sel.replaceChildren(...opts.map(r => { const o = el('option', null, r); o.value = r; return o; }));
                sel.value = was && opts.includes(was) ? was : value;
            }
            paintGo();
        }
        sel.addEventListener('change', () => { store.set(SCOPE_STORE, sel.value); say(''); });
        const unwatch = onMediaLibrary(ev => { if (ev.type === 'status' || ev.type === 'roots') paintScope(); });

        async function startOn(scope) {
            const moving = await asked();
            say('');
            try {
                S.job = await lib('lib_org_scan', { scope, moving });
                if (!S.job?.files) say(TEXTS.noMusic(scope));
                S.plan = null;
                paintJob();
                paintPlan();
                poll();
            } catch (e) { ctx.toast(String(e?.message || e)); }
        }
        go.addEventListener('click', () => {
            if (sel.value) startOn(sel.value);
            else say(sel.options.length ? TEXTS.noScope : TEXTS.noRoots);
        });
        stop.addEventListener('click', () => lib('lib_org_cancel').catch(() => {}));

        /// Analyze: not while it works, nor with no music folder at all.
        function paintGo() {
            const off = isRunning(S.job) || !sel.options.length;
            if (go.disabled !== off) go.disabled = off;
            // No word before the library's first status: it is still reading.
            if (!sel.options.length && libStatus()) say(TEXTS.noRoots);
            else if (hint.textContent === TEXTS.noRoots) say('');
        }

        function paintJob() {
            const j = S.job;
            const running = isRunning(j);
            // Written only when it changes: the poll's repaint once a second
            // put a new word under a press on its way.
            const word = S.plan ? TEXTS.again : TEXTS.analyze;
            if (go.textContent !== word) go.textContent = word;
            paintGo();
            stop.hidden = !running;
            // Read once, at Analyze: while the work goes on it cannot change (Anton 08.12).
            if (mvBox.disabled !== running) {
                mvBox.disabled = running;
                mv.classList.toggle('off', running);
                mv.dataset.tip = running ? TEXTS.moveLocked : TEXTS.moveTip;
            }
            if (!j || (j.phase === 'idle' && !j.pending)) { job.hidden = true; return; }
            job.hidden = false;
            if (!running && j.pending && j.phase !== 'error') {
                const on = button('ml-btn ml-og-stop', TEXTS.goOn);
                on.addEventListener('click', () => startOn(j.pending));
                const line = el('div', 'ml-og-jl', `${TEXTS.pending} ${j.pending}`);
                line.append(el('span', 'ml-grow'), on);
                job.replaceChildren(line);
                job.classList.remove('err');
                return;
            }
            const b = jobBars(j);
            const bar = v => { const o = el('div', 'ml-og-bar'); const i = el('i'); i.style.width = `${Math.round(v * 100)}%`; o.append(i); return o; };
            const line = el('div', 'ml-og-jl', jobLine(j));
            const eta = running ? el('span', 'ml-og-eta', etaText(j.etaS)) : null;
            if (eta) line.append(eta);
            job.replaceChildren(line, bar(b.listen), bar(b.look));
            job.classList.toggle('err', j.phase === 'error');
        }

        async function poll() {
            clearTimeout(S.timer);
            try { S.job = await lib('lib_org_status'); } catch (_) {}
            paintJob();
            if (isRunning(S.job)) {
                // The plan grows folder by folder: fresh every 10 s.
                if (!S.planAt || Date.now() - S.planAt > 10_000) { S.planAt = Date.now(); loadPlan(); }
                S.timer = setTimeout(poll, 1000);
                return;
            }
            if (['done', 'cancelled', 'moved', 'error'].includes(S.job?.phase)) { await loadPlan(); paintTidy(); }
        }

        /// The music folder the plan (or the folder chosen) is in.
        function rootNow() {
            const p = String(S.plan?.root || sel.value || '').toLowerCase();
            return (libStatus()?.roots || []).find(r => p.startsWith(String(r).toLowerCase())) || S.plan?.root || '';
        }

        /// The cards under the progress: NEW LIBRARY to move in (when an
        /// older run left one), then the old folders with no music left
        /// (once something was sorted). Not while the work goes on.
        let tidyBusy = false;
        let leftOpen = false;
        async function paintTidy() {
            if (tidyBusy) return;
            if (isRunning(S.job)) { tidy.replaceChildren(); return; }
            const cards = [];
            let nl = null;
            try { nl = await lib('lib_org_newlib'); } catch (_) {}
            if (nl?.files) {
                const b = button('ml-btn pri', TEXTS.mergeBtn(nl.files, nl.root));
                b.addEventListener('click', async () => {
                    if (!window.confirm(TEXTS.mergeAsk(nl.files, nl.root))) return;
                    tidyBusy = true;
                    b.disabled = true;
                    try {
                        const r = await lib('lib_org_merge');
                        ctx.toast(TEXTS.mergeDone(r.moved || 0, (r.stayed || []).length));
                        S.merged = true;
                    } catch (e) { ctx.toast(String(e?.message || e)); }
                    tidyBusy = false;
                    paintTidy();
                });
                cards.push(card(TEXTS.merge(nl.files, nl.root), [b]));
            }
            const r = rootNow();
            const sorted = (S.plan?.report?.moved || 0) > 0 || S.merged;
            let left = [];
            if (r && sorted && !nl?.files) {
                try { left = await lib('lib_org_leftovers', { root: r }); } catch (_) {}
            }
            const sum = leftoversSum(left);
            if (sum.count) {
                const size = sizeText(sum.bytes);
                const list = el('div', 'ml-og-left');
                list.hidden = !leftOpen;
                list.append(...left.map(f => el('div', null, leftoverLine(f, r))));
                const show = button('ml-lk', leftOpen ? TEXTS.leftHide : TEXTS.leftShow);
                show.addEventListener('click', () => { leftOpen = !leftOpen; list.hidden = !leftOpen; show.textContent = leftOpen ? TEXTS.leftHide : TEXTS.leftShow; });
                const go = button('ml-btn', TEXTS.leftBtn);
                go.addEventListener('click', async () => {
                    if (!window.confirm(TEXTS.leftAsk(sum.count, size))) return;
                    tidyBusy = true;
                    go.disabled = true;
                    try {
                        const x = await lib('lib_org_clean', { dirs: left.map(f => f.path) });
                        ctx.toast(TEXTS.leftDone(x.moved || 0, sizeText(x.bytes || 0), (x.skipped || []).length));
                    } catch (e) { ctx.toast(String(e?.message || e)); }
                    tidyBusy = false;
                    paintTidy();
                });
                cards.push(card(TEXTS.left(sum.count, size), [show, go], list));
            }
            tidy.replaceChildren(...cards);
        }
        function card(text, btns, extra) {
            const c = el('div', 'ml-og-ask');
            const row = el('div', 'ml-og-row');
            row.append(el('span', 'ml-grow'), ...btns);
            c.append(el('div', 'ml-og-asktxt', text), ...(extra ? [extra] : []), row);
            return c;
        }

        async function loadPlan() {
            try { S.plan = await lib('lib_org_plan'); } catch (_) { S.plan = null; }
            S.albums = S.plan ? albumsOf(S.plan.entries) : [];
            S.shown = CHUNK;
            paintJob();
            paintPlan();
        }

        function kpis() {
            if (S.plan.report) return report();
            const c = S.plan.counts || {};
            const k = el('div', 'ml-og-kpis');
            for (const [key, cls] of [['ready', 'ok'], ['check', 'chk'], ['duplicate', 'chk'], ['unknown', 'unk'], ['inPlace', '']]) {
                if (!c[key] && (key === 'duplicate' || key === 'inPlace')) continue;
                const d = el('div', 'ml-og-kpi ' + cls);
                d.append(el('b', null, String(c[key] || 0)), el('span', null, TEXTS.kpi[key]));
                k.append(d);
            }
            return k;
        }

        /// The report (so far, while the work goes on): each number opens its list.
        function report() {
            const box = el('div', 'ml-og-rep');
            box.append(el('div', 'ml-og-made', S.plan.final ? TEXTS.report : TEXTS.reportOn));
            const k = el('div', 'ml-og-kpis');
            for (const it of reportItems(S.plan.report)) {
                if (!S.plan.moving && ['moved', 'albums', 'coversFound', 'coversMissing'].includes(it.key)) continue;
                const d = button('ml-og-kpi ' + it.cls + (it.chip && S.chip === it.chip && it.chip !== 'all' ? ' on' : ''), null);
                d.append(el('b', null, String(it.value ?? 0)), el('span', null, it.label));
                if (it.chip) d.addEventListener('click', () => { S.chip = it.chip; S.shown = CHUNK; paintPlan(); });
                else d.disabled = true;
                k.append(d);
            }
            box.append(k);
            return box;
        }

        function chips() {
            const line = el('div', 'ml-og-chips');
            for (const [k, t] of Object.entries(TEXTS.chips)) {
                const b = button('ml-chip' + (S.chip === k ? ' on' : ''), t);
                b.addEventListener('click', () => { S.chip = k; S.shown = CHUNK; paintPlan(); });
                line.append(b);
            }
            const q = el('input', 'ml-og-q');
            q.placeholder = TEXTS.search;
            q.value = S.q;
            q.addEventListener('input', () => { S.q = q.value; S.shown = CHUNK; paintList(); });
            line.append(q);
            return line;
        }

        /// Moves what the finished plan found: all sure albums, or the ones given.
        async function applyPlan(releases) {
            try {
                S.job = await lib('lib_org_apply', releases ? { releases } : {});
                paintJob();
                paintPlan();
                poll();
            } catch (e) { ctx.toast(String(e?.message || e)); }
        }

        function moveAllRow() {
            const r = readyToMove(S.plan.entries);
            if (!r.albums || isRunning(S.job)) return '';
            const b = button('ml-btn pri ml-og-moveall', TEXTS.moveAll(r.albums, r.files));
            b.dataset.tip = TEXTS.moveAllTip;
            b.addEventListener('click', () => { if (window.confirm(TEXTS.moveAllAsk(r.albums, r.files))) applyPlan(null); });
            const line = el('div', 'ml-og-row ml-og-moverow');
            line.append(el('span', 'ml-grow'), b);
            return line;
        }

        const list = el('div', 'ml-og-list');
        function paintPlan() {
            if (!S.plan) {
                plan.replaceChildren(isRunning(S.job) ? '' : el('div', 'ml-og-note', TEXTS.noPlan));
                return;
            }
            plan.replaceChildren(el('div', 'ml-og-made', TEXTS.madeAt(S.plan.made)), el('div', 'ml-og-hint', TEXTS.layout), kpis(), moveAllRow(), chips(), list, el('div', 'ml-og-foot', S.plan.moving ? TEXTS.footMoving : TEXTS.footPlan));
            paintList();
        }

        function fileRow(e) {
            const r = el('div', 'ml-og-mv');
            r.append(el('span', 'o', e.from), el('span', 'ar', '→'));
            const n = el('span', 'n');
            if (e.problem) r.classList.add('bad');
            if (e.applied) r.classList.add('done');
            if (e.state === 'duplicate') n.textContent = TEXTS.same(e.sameAs || '');
            else if (!e.to) n.textContent = TEXTS.stays;
            else {
                const dir = e.to.replace(/[^/]*$/, '');
                n.append(dir, el('em', null, e.to.slice(dir.length)));
            }
            n.title = e.to || '';
            r.append(n);
            if (e.applied) r.append(el('span', 'st ok', TEXTS.movedTo));
            else if (e.problem) r.append(el('span', 'st bad', TEXTS.problem(e.problem)));
            const frag = [r];
            const t = tagChanges(e.was, e.choice).filter(x => e.state !== 'unknown');
            if (t.length) {
                const tg = el('div', 'ml-og-tg');
                for (const x of t) {
                    const s = el('span');
                    s.append(el('b', null, (TAG_FIELDS[x.field] || x.field) + ' '));
                    if (x.was) s.append(el('s', null, x.was), ' → ');
                    s.append(el('span', 'nw', x.becomes));
                    tg.append(s);
                }
                if (e.via) tg.append(el('span', 'via', TEXTS.via[e.via] || ''));
                frag.push(tg);
            }
            return frag;
        }

        function albumCard(a) {
            const card = el('div', 'ml-og-alb ' + a.state);
            const h = el('div', 'ml-og-ah');
            const info = el('div', 'ml-og-ai');
            if (a.choice) {
                info.append(el('div', 't', `${a.choice.albumArtist} — ${a.choice.album}`), el('div', 's', albumMeta(a)));
            } else {
                info.append(el('div', 't', TEXTS.unknownHead(a.entries.length)), el('div', 's', TEXTS.unknownSub));
            }
            const conf = el('span', 'ml-og-conf ' + confClass(a.state), a.choice ? percent(a.conf) : '—');
            conf.title = STATE_TEXT[a.state] || '';
            h.append(info);
            if (albumMovable(a) && !isRunning(S.job)) {
                const m = button('ml-btn ml-og-stop ml-og-moveone', TEXTS.moveOne);
                m.dataset.tip = TEXTS.moveOneTip;
                m.addEventListener('click', () => applyPlan([a.choice.release]));
                h.append(m);
            }
            h.append(conf);
            card.append(h);
            const open = S.open.has(a.key) || a.entries.length <= 4 || a.state === 'check';
            const rows = open ? a.entries : a.entries.slice(0, 3);
            for (const e of rows) card.append(...fileRow(e));
            if (!open) {
                const m = button('ml-lk ml-og-more', TEXTS.more(a.entries.length - 3));
                m.addEventListener('click', () => { S.open.add(a.key); paintList(); });
                card.append(m);
            }
            const others = a.choice?.others?.filter(o => o.fits) || [];
            if (a.state === 'check' && others.length) {
                const o = el('div', 'ml-og-others');
                o.append(el('span', 'lbl', TEXTS.others + ': '), others.slice(0, 4).map(x => `${x.album} (${x.kind}${x.date ? ', ' + x.date.slice(0, 4) : ''})`).join(' · '));
                card.append(o);
            }
            return card;
        }

        function paintList() {
            const albums = filterAlbums(S.albums || [], S.chip, S.q);
            const shown = albums.slice(0, S.shown);
            list.replaceChildren(...shown.map(albumCard));
            if (albums.length > shown.length) {
                const m = button('ml-lk ml-og-more', TEXTS.more(albums.length - shown.length));
                m.addEventListener('click', () => { S.shown += CHUNK; paintList(); });
                list.append(m);
            }
        }

        root.__after = async () => {
            paintScope();
            try { S.job = await lib('lib_org_status'); } catch (_) {}
            try { S.plan = await lib('lib_org_plan'); } catch (_) {}
            S.albums = S.plan ? albumsOf(S.plan.entries) : [];
            paintJob();
            paintPlan();
            paintTidy();
            if (isRunning(S.job)) poll();
        };
        root.__leave = () => { clearTimeout(S.timer); unwatch(); };
        root.__refresh = () => paintScope();
        return root;
    }

    node.__after = () => show(tab);
    node.__refresh = () => { paintTabs(); inner?.__refresh?.(); };
    node.__leave = () => inner?.__leave?.();
    return node;
}
