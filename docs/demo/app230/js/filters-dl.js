// The filter download on the page: the one-line bar above the rack (in place
// of the old yellow panel), the ⓘ popover with the packs to get by hand, and
// the dialog — Download (what to fetch, progress, pause, done) and Storage
// (what the filters take, the files this version does not use).
//
// The backend (src-tauri/src/filters_dl) does the work: filters_plan says
// which files a setting misses, filters_download fetches them in the
// background (progress at aura.localhost/filters/status), filters_storage and
// filters_trash serve the Storage tab. The decisions are in
// filters-dl-core.js.

import { t } from './i18n.js';
import { loadFilterInventory, inventory } from './inventory.js';
import {
    fmtBytes, driveOf, fsText, phasesText, groupSizes, selection, viewOf, rateOf,
    etaText, percent, barModel, barLabel, storageModel, READY_BAR_MS
} from './filters-dl-core.js';
import { auraUrl } from './aura-url.js';
import { addPopup } from './popups.js';

const invoke = (cmd, args) => window.__TAURI__.core.invoke(cmd, args);
const esc = s => String(s ?? '').replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));

const POLL_MS = 500;
const PLAN_TTL_MS = 10 * 60 * 1000;

let ctx = null;            // the bar's setting: see renderFilterBar
let box = null;            // #convFilterAvail
let barShown = false;
let popOpen = false;
const plans = new Map();   // plan key -> { at, plan } | { at, error } | { pending: Promise }
let job = null;            // the download under way or just finished
let hidden = false;        // the dialog put away while the download runs
let pollTimer = null;
let samples = [];
let onChanged = () => {};  // re-reads the marks and the bar (ui.js)
let dlg = null;            // the dialog's own state while it is open
let readyTimer = null;     // takes "filters ready" off the bar

/// ui.js hands over how to redraw the marks once the files changed.
export function setFiltersChangedHook(fn) { onChanged = fn || (() => {}); }

const planKey = c => `${c.taps}|${c.fs}|${c.phases.join('+')}`;

/// Plan with every group, so the dialog can tick them apart; cached a while
/// (the backend caches the signed list for the same time).
function loadPlan(c, fresh = false) {
    const k = planKey(c);
    const hit = plans.get(k);
    if (hit?.pending) return hit.pending;
    if (hit && !fresh && Date.now() - hit.at < PLAN_TTL_MS) return Promise.resolve(hit);
    const pending = invoke('filters_plan', {
        taps: c.taps, fs: c.fs, phases: c.phases, families: ['44k', '48k'], hires: true,
    }).then(plan => ({ at: Date.now(), plan }), e => ({ at: Date.now(), error: String(e) }))
        .then(r => { plans.set(k, r); return r; });
    plans.set(k, { pending });
    return pending;
}

const DEFAULT_PICK = () => new Set(['44k', '48k']);

/// The files on disk changed: forget the plans and fetch the bar's again.
function replan() {
    plans.clear();
    if (ctx?.missing) loadPlan(ctx).then(() => drawBar());
}

// ── the bar ────────────────────────────────────────────────────────────────

/// Draw the bar for the setting chosen. `c` = { missing, empty, taps,
/// tapsLabel, fs, phases, packs }; called by ui.js markAvailability on every
/// change of the sliders, Hybrid-Phase or the inventory.
export function renderFilterBar(el, c) {
    box = el;
    wireOutside();
    ctx = c ? { ...c, key: `${c.taps}|${c.fs}`, label: barLabel(c.tapsLabel, c.fs, c.phases) } : null;
    // A finished download says so for a moment (endReady), less if the
    // setting moves on.
    if (job && job.view === 'done' && (!ctx || job.key !== ctx.key)) job = null;
    if (ctx?.missing && !plans.get(planKey(ctx))) loadPlan(ctx).then(() => drawBar());
    drawBar();
}

function drawBar() {
    if (!box) return;
    const hit = ctx?.missing ? plans.get(planKey(ctx)) : null;
    const plan = hit?.plan;
    const size = plan ? selection(plan, DEFAULT_PICK(), null).bytes : undefined;
    const notOffered = !!plan && plan.files.length === 0 && plan.not_offered.length > 0;
    const m = barModel({
        missing: !!ctx?.missing, empty: !!ctx?.empty, label: ctx?.label || '', key: ctx?.key,
        size, notOffered, job, hidden,
    });
    box.textContent = '';
    if (!m) {
        box.className = 'filter-avail';
        box.style.display = 'none';
        popOpen = false;
        shownChanged(false);
        return;
    }
    box.className = 'filter-avail fa-compact'
        + (m.kind === 'dl' ? ' is-dl' : m.kind === 'ok' ? ' is-ok' : m.empty ? ' is-empty' : '');
    const text = document.createElement('span');
    text.className = 'fa-text';
    text.textContent = m.text + (m.sub ? ' ' : '');
    if (m.sub) {
        const s = document.createElement('span');
        s.className = 'fa-size';
        s.textContent = m.sub;
        text.appendChild(s);
    }
    box.appendChild(text);
    if (m.kind === 'dl') {
        box.appendChild(button('fa-btn ghost', t('fdl.show'), () => { hidden = false; openDialog(); }));
        const line = document.createElement('span');
        line.className = 'fa-line';
        line.innerHTML = `<i style="width:${m.pct}%"></i>`;
        box.appendChild(line);
    } else if (m.kind === 'missing') {
        if (m.download) box.appendChild(button('fa-btn', t('fdl.download'), () => openDialog('dl')));
        const info = button('fa-info' + (popOpen ? ' open' : ''), 'i', e => { e.stopPropagation(); togglePop(); });
        info.title = t('fdl.byHand');
        box.appendChild(info);
        if (popOpen) box.appendChild(popover(plan));
    }
    box.style.display = 'flex';
    shownChanged(true);
}

/// "Filters ready" stays on the bar a moment once the dialog is out of view,
/// then the bar goes (and the window gives its line back). Started once: a
/// dialog opened again meanwhile does not bring the line back.
function endReady() {
    if (!job || job.view !== 'done' || dlg || job.readyUntil != null) return;
    const done = job;
    done.readyUntil = Date.now() + READY_BAR_MS;
    clearTimeout(readyTimer);
    readyTimer = setTimeout(() => {
        readyTimer = null;
        if (job === done) job = null;
        drawBar();
    }, READY_BAR_MS);
}

/// The window fits its content: the bar coming or going changes the height.
function shownChanged(shown) {
    if (shown === barShown) return;
    barShown = shown;
    window.fitWindowToContent?.();
}

function button(cls, label, onClick) {
    const b = document.createElement('button');
    b.type = 'button';
    b.className = cls;
    b.textContent = label;
    b.addEventListener('click', onClick);
    return b;
}

function togglePop(force) {
    popOpen = force ?? !popOpen;
    drawBar();
}

let outsideWired = false;

/// A press anywhere else only puts the popover away: nothing under the
/// pointer is pressed (popups.js). Wired on first use: the module is also
/// loaded by tests without a page.
function wireOutside() {
    if (outsideWired) return;
    outsideWired = true;
    addPopup({
        isOpen: () => popOpen && !!box?.querySelector('.fa-pop'),
        inside: t => !!(box?.querySelector('.fa-pop')?.contains(t) || box?.querySelector('.fa-info')?.contains(t)),
        close: () => togglePop(false),
    });
}

/// The packs to get in the browser, and the real folder to extract them into.
function popover(plan) {
    const pop = document.createElement('div');
    pop.className = 'fa-pop';
    pop.addEventListener('click', e => e.stopPropagation());
    const packs = ctx?.packs || [];
    pop.innerHTML = `<div class="p-title">${t('fdl.byHand')}</div>`
        + (packs.length
            ? `<div class="p-note">${t('fdl.getPack')}</div>`
            : `<div class="p-note">${t('fdl.noPack')}</div>`);
    for (const p of packs) {
        const a = document.createElement('a');
        a.textContent = p.name;
        a.title = p.url;
        a.addEventListener('click', () => { try { window.__TAURI__.shell.open(p.url); } catch (_) {} });
        pop.appendChild(a);
    }
    const dest = plan?.dest || inventory.dest;
    if (dest) {
        const d = document.createElement('div');
        d.className = 'p-path';
        d.innerHTML = `${t('fdl.folderColon')} <code></code>`;
        d.querySelector('code').textContent = dest;
        pop.appendChild(d);
    }
    return pop;
}

// ── the dialog ─────────────────────────────────────────────────────────────

function modal() {
    let m = document.getElementById('fdModal');
    if (!m) {
        m = document.createElement('div');
        m.id = 'fdModal';
        m.innerHTML = '<div id="fdDialog" role="dialog" aria-modal="true"></div>';
        m.addEventListener('click', e => { if (e.target === m && closable()) closeDialog(); });
        document.body.appendChild(m);
        document.addEventListener('keydown', e => {
            if (e.key === 'Escape' && m.style.display === 'flex' && closable()) closeDialog();
        });
    }
    return m;
}

const closable = () => !job || !['dl'].includes(job.view);

/// Open on `tab` ('dl' or 'st'); a download under way shows itself instead.
export function openDialog(tab = 'dl') {
    if (!ctx && !job && tab === 'dl') return;
    popOpen = false;
    hidden = false;
    dlg = { tab, picked: DEFAULT_PICK(), showFiles: true, storage: null, trashNote: '' };
    modal().style.display = 'flex';
    if (job && job.view !== 'done') render();
    else if (tab === 'st') showStorage();
    else showPlan();
    drawBar();
}

function closeDialog() {
    const m = document.getElementById('fdModal');
    if (m) m.style.display = 'none';
    dlg = null;
    if (job && job.view === 'done') job.closed = true;
    else if (job && job.view !== 'dl') job = null;
    endReady();
    drawBar();
}

function hideDialog() {
    hidden = true;
    const m = document.getElementById('fdModal');
    if (m) m.style.display = 'none';
    dlg = null;
    drawBar();
}

async function showPlan(fresh = false) {
    dlg.tab = 'dl';
    dlg.loading = true;
    render();
    const r = await loadPlan(ctx, fresh);
    if (!dlg) return;
    dlg.loading = false;
    dlg.plan = r.plan || null;
    dlg.planError = r.error || '';
    render();
}

async function showStorage() {
    dlg.tab = 'st';
    dlg.storage = null;
    render();
    let s;
    try {
        s = await invoke('filters_storage');
    } catch (e) {
        s = { error: String(e) };
    }
    if (!dlg) return;
    dlg.storage = s;
    render();
}

function subLine() {
    const c = job || ctx;
    return `<div class="up-sub">${esc(c.tapsLabel)} taps · ${esc(fsText(c.fs))} · ${esc(phasesText(c.phases))}</div>`;
}

const tabs = on => `<div class="fd-tabs"><span data-tab="dl" class="${on === 'dl' ? 'on' : ''}">${t('fdl.tabDownload')}</span>`
    + `<span data-tab="st" class="${on === 'st' ? 'on' : ''}">${t('fdl.tabStorage')}</span></div>`;

const GROUPS = [
    ['44k', t('fdl.g44'), t('fdl.g44hint')],
    ['48k', t('fdl.g48'), t('fdl.g48hint')],
    ['hires', t('fdl.gHires'), t('fdl.gHiresHint')],
];

function render() {
    const d = document.getElementById('fdDialog');
    if (!d) return;
    if (job && job.view !== 'done' && job.view !== 'cancelled' && dlg?.tab !== 'st') {
        paint(d, jobView());
    } else if (job && job.view === 'done' && !job.closed && dlg?.tab !== 'st') {
        paint(d, doneView());
    } else if (dlg?.tab === 'st') {
        paint(d, storageView());
    } else {
        paint(d, readyView());
    }
    wire(d);
}

/// The poll repaints the dialog four times a second; a button replaced between
/// press and release loses its click. So when the buttons come out the same,
/// the old ones stay and only the rest is swapped.
function paint(d, html) {
    const t = document.createElement('div');
    t.innerHTML = html;
    const oldB = d.querySelector('.fd-btns');
    const newB = t.querySelector('.fd-btns');
    if (oldB && newB && oldB.outerHTML === newB.outerHTML) {
        newB.replaceWith(oldB);
        d.replaceChildren(...t.childNodes);
    } else {
        d.innerHTML = html;
    }
}

function readyView() {
    const head = `<p class="up-title">${t('fdl.dlTitle')}</p>` + subLine() + tabs('dl');
    if (dlg.loading) return head + `<div class="fd-msg"><span class="dim">${t('fdl.checking')}</span></div>`
        + `<div class="fd-btns"><button class="sec" data-act="close">${t('fdl.cancel')}</button></div>`;
    if (dlg.planError || !dlg.plan) {
        return `<p class="up-title">${t('fdl.dlTitle')}</p>` + subLine() + tabs('dl')
            + `<div class="fd-msg err">${t('fdl.unreachable')}<br><span class="dim">${esc(dlg.planError)}</span></div>`
            + `<div class="fd-btns"><button class="txt" data-act="hand">${t('fdl.byHand')}</button><span class="sp"></span>`
            + `<button class="sec" data-act="close">${t('fdl.close')}</button><button class="pri" data-act="replan">${t('fdl.tryAgain')}</button></div>`;
    }
    const plan = dlg.plan;
    const sizes = groupSizes(plan);
    const sel = selection(plan, dlg.picked, plan.free);
    const short = !sel.enough || dlg.spaceError;
    const rows = GROUPS.map(([g, name, hint]) => {
        const has = plan.files.some(f => f.group === g);
        const on = dlg.picked.has(g) && has;
        return `<div class="fd-row${on ? '' : ' off'}${has ? ' pick' : ''}" data-group="${g}" role="checkbox" aria-checked="${on}">`
            + `<span class="fd-chk${on ? ' on' : ''}">${on ? '✓' : ''}</span>`
            + `<span class="l">${name}<span class="hint">${has ? hint : t('fdl.nothingMissing')}</span></span>`
            + `<span class="r">${has ? fmtBytes(sizes[g]) : '—'}</span></div>`;
    }).join('');
    const total = `<div class="fd-row total"><span class="l">${t('fdl.toDownload', { files: t('fdl.files', { count: sel.files.length }) })}</span>`
        + `<span class="r">${fmtBytes(sel.bytes)}</span></div>`;
    const drive = driveOf(plan.dest);
    const free = plan.free == null ? '' : `<div class="fd-free"><span>${t('fdl.freeOn', { drive })}</span>`
        + `<b class="${short ? 'bad' : ''}">${fmtBytes(plan.free)}</b></div>`;
    let msg = `<div class="fd-msg"><span class="dim">${t('fdl.fromRelease')}</span></div>`;
    if (!plan.writable) {
        msg = `<div class="fd-msg err">${t('fdl.notWritable')}<br><span class="dim">${esc(plan.dest)}</span></div>`;
    } else if (short) {
        msg = `<div class="fd-msg err">${plan.free == null ? t('fdl.need', { size: fmtBytes(sel.need), drive }) : t('fdl.needFree', { size: fmtBytes(sel.need), drive, free: fmtBytes(plan.free) })}<br>`
            + `<span class="dim">${t('fdl.freeSome')}</span></div>`;
    } else if (plan.files.length === 0) {
        msg = plan.not_offered.length
            ? `<div class="fd-msg warn">${t('fdl.noFiles')}</div>`
            : `<div class="fd-msg ok">${t('fdl.nothingToDl')}</div>`;
    }
    if (plan.shadowed?.length) {
        msg += `<div class="fd-msg warn">${t('fdl.damaged')}<br>`
            + `<span class="dim">${plan.shadowed.map(esc).join('<br>')}</span></div>`;
    }
    const can = plan.writable && sel.files.length > 0 && !short;
    const title = short ? t('fdl.noSpace') : t('fdl.dlTitle');
    return `<p class="up-title">${title}</p>` + subLine() + tabs('dl')
        + `<div class="fd-box"><div class="fd-cap">${t('fdl.forSources')}</div>${rows}${total}</div>` + free + msg
        + '<div class="fd-btns">' + (short ? `<button class="sec" data-act="storage">${t('fdl.tabStorage')}</button><span class="sp"></span>` : '')
        + `<button class="${short ? 'txt' : 'sec'}" data-act="close">${t('fdl.cancel')}</button>`
        + `<button class="pri" data-act="start"${can ? '' : ' disabled'}>${t('fdl.download')}</button></div>`;
}

function progressBlock(barCls, right, nums) {
    const pct = percent(job.done, job.total);
    return '<div class="fd-prog">'
        + `<div class="top"><span>${t('fdl.fileOf', { n: job.file || 1, total: job.files || job.names.length })}</span><span>${right ?? pct + '%'}</span></div>`
        + `<div class="file">${esc(job.name || job.names[0] || '')}</div>`
        + `<div class="fd-bar ${barCls}"><i style="width:${pct}%"></i></div>`
        + (nums ? `<div class="nums"><span>${Math.round(job.done / 1e6)} / ${Math.round(job.total / 1e6)} MB</span><span>${nums}</span></div>` : '')
        + '</div>';
}

function jobView() {
    if (job.view === 'paused') {
        return `<p class="up-title">${t('fdl.paused')}</p>` + subLine() + progressBlock('paused', null, t('fdl.connLost'))
            + `<div class="fd-msg warn">${t('fdl.pausedNote')}`
            + (job.error ? `<br><span class="dim">${esc(job.error)}</span>` : '') + '</div>'
            + `<div class="fd-btns"><button class="txt" data-act="drop">${t('fdl.cancel')}</button><span class="sp"></span>`
            + `<button class="sec" data-act="hide">${t('fdl.hide')}</button><button class="pri" data-act="resume">${t('fdl.resume')}</button></div>`;
    }
    if (job.view === 'failed' || job.view === 'nospace') {
        const kept = Math.max(0, (job.file || 1) - 1);
        const checksum = /checksum|damaged|larger than the list/i.test(job.error || '');
        const what = checksum
            ? t('fdl.checksum')
            : esc(job.error || t('fdl.stopped'));
        const keptLine = kept ? t('fdl.kept', { count: kept }) + ' ' : '';
        return `<p class="up-title">${job.view === 'nospace' ? t('fdl.noSpace') : t('fdl.failed')}</p>` + subLine()
            + progressBlock('failed', t('fdl.stoppedShort'), '')
            + `<div class="fd-msg err">${what}<br><span class="dim">${keptLine}${t('fdl.tryOrHand')}</span></div>`
            + `<div class="fd-btns"><button class="txt" data-act="hand">${t('fdl.byHand')}</button><span class="sp"></span>`
            + (job.view === 'nospace' ? `<button class="sec" data-act="storage">${t('fdl.tabStorage')}</button>` : `<button class="sec" data-act="drop">${t('fdl.close')}</button>`)
            + `<button class="pri" data-act="resume">${t('fdl.tryAgain')}</button></div>`;
    }
    const rate = rateOf(samples, Date.now());
    const nums = rate > 0 ? `${Math.round(rate / 1e6)} MB/s${job.eta ? ' · ' + job.eta : ''}` : (job.view === 'dl' && job.phase === 'checking' ? t('fdl.checkingShort') : '');
    return `<p class="up-title">${t('fdl.downloading')}</p>` + subLine() + progressBlock('', null, nums)
        + `<div class="fd-msg"><span class="dim">${t('fdl.hideKeeps')}</span></div>`
        + `<div class="fd-btns"><button class="txt" data-act="cancel">${t('fdl.cancel')}</button><span class="sp"></span>`
        + `<button class="sec" data-act="hide">${t('fdl.hide')}</button></div>`;
}

function doneView() {
    const total = job.files_list.reduce((a, f) => a + f.size, 0);
    const list = job.files_list.map(f => `<div><span>✓ ${esc(f.name)}</span><span>${fmtBytes(f.size)}</span></div>`).join('');
    return `<p class="up-title">${t('fdl.ready')}</p>` + subLine()
        + '<div class="fd-bar done"><i style="width:100%"></i></div>'
        + `<div class="fd-msg ok">${t('fdl.readyNote')}</div>`
        + `<div class="fd-box"><div class="fd-cap">${t('fdl.files', { count: job.files_list.length })} · ${fmtBytes(total)} · ${t('fdl.sigOk')}</div>`
        + `<div class="fd-list">${list}</div></div>`
        + `<div class="fd-btns"><button class="pri" data-act="close">${t('fdl.close')}</button></div>`;
}

function storageView() {
    const s = dlg.storage;
    const head = `<p class="up-title">${t('fdl.filters')}</p>`
        + `<div class="up-sub">${s?.dest ? t('fdl.folder', { path: esc(s.dest) }) : '&nbsp;'}</div>` + (ctx ? tabs('st') : '');
    const foot = `<div class="fd-btns"><button class="txt" data-act="folder">${t('fdl.openFolder')}</button><span class="sp"></span>`
        + `<button class="sec" data-act="close">${t('fdl.close')}</button></div>`;
    if (!s) return head + `<div class="fd-msg"><span class="dim">${t('fdl.reading')}</span></div>` + foot;
    if (s.error) return head + `<div class="fd-msg err">${esc(s.error)}</div>` + foot;
    const m = storageModel(s.items);
    const all = m.used + m.unusedBytes || 1;
    const bar = m.rungs.map(r => `<i style="width:${r.bytes / all * 100}%;background:${r.color}"></i>`).join('')
        + (m.unusedBytes ? `<i class="fd-unused-fill" style="width:${m.unusedBytes / all * 100}%"></i>` : '');
    const rungs = m.rungs.map(r => `<div class="fd-row"><span class="fd-dot" style="background:${r.color}"></span>`
        + `<span class="l">${r.label}</span><span class="r fd-n">${t('fdl.files', { count: r.count })}</span>`
        + `<span class="r fd-sz">${fmtBytes(r.bytes)}</span></div>`).join('');
    const used = '<div class="fd-box">'
        + `<div class="fd-row total fd-head"><span class="l">${t('fdl.usedBy', { files: t('fdl.files', { count: m.usedCount }) })}</span>`
        + `<span class="r">${fmtBytes(m.used)}</span></div>`
        + `<div class="fd-usebar">${bar}</div>${rungs || `<div class="fd-row"><span class="l">${t('fdl.noneYet')}</span></div>`}</div>`;
    let unused = '';
    if (m.unused.length) {
        const busy = job && job.view === 'dl';
        const list = dlg.showFiles
            ? '<div class="fd-list">' + m.unused.map(it => `<div><span>${esc(it.name)}</span><span>${fmtBytes(it.size)}</span></div>`).join('')
              + `<div class="fd-why">${t('fdl.unusedWhy')}</div></div>`
            : '';
        unused = '<div class="fd-box fd-unused">'
            + `<div class="fd-row"><span class="fd-dot fd-dot-unused"></span><span class="l fd-unused-title">${t('fdl.notUsed')}`
            + `<span class="hint">${t('fdl.files', { count: m.unused.length })} · ${fmtBytes(m.unusedBytes)}</span></span>`
            + `<button class="fa-btn fd-trash" data-act="trash"${busy ? ` disabled title="${t('fdl.isDownloading')}"` : ''}>${t('fdl.trash')}</button></div>`
            + `<div class="fd-exp" data-act="files">${dlg.showFiles ? t('fdl.hideFiles') : t('fdl.showFiles')}</div>${list}</div>`;
    }
    const note = dlg.trashNote
        ? `<div class="fd-msg ${dlg.trashErr ? 'err' : 'ok'}">${esc(dlg.trashNote)}</div>`
        : (m.unused.length
            ? `<div class="fd-msg"><span class="dim">${t('fdl.trashNote')}</span></div>`
            : '');
    return head + used + unused + note + foot;
}

function wire(d) {
    d.querySelectorAll('[data-tab]').forEach(t => t.addEventListener('click', () => {
        if (t.dataset.tab === 'st') showStorage(); else showPlan();
    }));
    d.querySelectorAll('.fd-row.pick').forEach(r => r.addEventListener('click', () => {
        const g = r.dataset.group;
        if (dlg.picked.has(g)) dlg.picked.delete(g); else dlg.picked.add(g);
        dlg.spaceError = false;
        render();
    }));
    d.querySelectorAll('[data-act]').forEach(b => {
        if (b.wired) return; // kept across a repaint, already listening
        b.wired = true;
        b.addEventListener('click', () => act(b.dataset.act));
    });
}

function act(a) {
    switch (a) {
        case 'close': closeDialog(); break;
        case 'hide': hideDialog(); break;
        case 'start': start(selection(dlg.plan, dlg.picked, dlg.plan.free)); break;
        case 'replan': showPlan(true); break;
        case 'resume': restart(); break;
        case 'cancel': invoke('filters_cancel').catch(() => {}); break;
        case 'drop': job = null; closeDialog(); break;
        case 'storage': if (job && job.view !== 'dl') job = null; showStorage(); break;
        case 'hand': closeDialog(); popOpen = true; drawBar(); break;
        case 'files': dlg.showFiles = !dlg.showFiles; render(); break;
        case 'trash': trash(); break;
        case 'folder': invoke('filters_dir_open').catch(() => {}); break;
    }
}

// ── the download ───────────────────────────────────────────────────────────

function start(sel) {
    if (!sel.names.length) return;
    job = {
        key: ctx.key, taps: ctx.taps, tapsLabel: ctx.tapsLabel, fs: ctx.fs, phases: ctx.phases, label: ctx.label,
        names: sel.names, files_list: sel.files.map(f => ({ name: f.name, size: f.size })),
        view: 'dl', phase: 'checking', file: 0, files: sel.names.length, name: '', done: 0, total: sel.bytes, error: '',
    };
    restart();
}

async function restart() {
    if (!job) return;
    job.view = 'dl';
    job.phase = 'checking';
    job.error = '';
    samples = [];
    render();
    try {
        await invoke('filters_download', { names: job.names });
    } catch (e) {
        job.view = 'failed';
        job.error = String(e);
        render();
        return;
    }
    stopPoll();
    pollTimer = setInterval(poll, POLL_MS);
}

function stopPoll() {
    if (pollTimer) clearInterval(pollTimer);
    pollTimer = null;
}

async function poll() {
    let st;
    try {
        st = await (await fetch(auraUrl('/filters/status'))).json();
    } catch (_) { return; }
    if (!job) { stopPoll(); return; }
    const view = viewOf(st);
    job.phase = st.phase;
    if (st.total) { job.total = st.total; job.done = st.done; job.file = st.file; job.files = st.files; job.name = st.name; }
    const now = Date.now();
    samples.push({ t: now, done: job.done });
    samples = samples.filter(s => now - s.t <= 6000);
    job.eta = etaText(job.total - job.done, rateOf(samples, now));
    if (view === 'dl') {
        if (hidden) drawBar(); else render();
        return;
    }
    stopPoll();
    replan();
    if (view === 'cancelled') {
        job = null;
        if (hidden) { hidden = false; drawBar(); } else if (dlg) showPlan(true);
        return;
    }
    job.error = st.error || '';
    job.view = view === 'idle' ? 'failed' : view;
    if (view === 'done') {
        await loadFilterInventory();
        onChanged();
    }
    if (view !== 'done' && hidden) {
        // A stop the user has to answer comes back into view.
        hidden = false;
        modal().style.display = 'flex';
        dlg = { tab: 'dl', picked: DEFAULT_PICK(), showFiles: true };
    }
    hidden = false;
    // Finished while hidden: nobody is looking at the dialog.
    endReady();
    drawBar();
    if (dlg) render();
}

// ── storage ────────────────────────────────────────────────────────────────

async function trash() {
    const s = dlg?.storage;
    if (!s?.items) return;
    const names = storageModel(s.items).unused.map(it => it.name);
    if (!names.length) return;
    let res;
    try {
        res = await invoke('filters_trash', { names });
    } catch (e) {
        dlg.trashNote = String(e);
        dlg.trashErr = true;
        render();
        return;
    }
    const failed = res.filter(r => !r.ok);
    const moved = res.length - failed.length;
    const note = t('fdl.moved', { count: moved })
        + (failed.length ? ` ${t('fdl.couldNotMove', { count: failed.length, list: failed.map(r => r.name + (r.error ? ' (' + r.error + ')' : '')).join(', ') })}` : '');
    await loadFilterInventory();
    onChanged();
    replan();
    await showStorage();
    if (dlg) { dlg.trashNote = note; dlg.trashErr = failed.length > 0; render(); }
}
