// ══════════════════════════════════════════════════════════════════════
// The library's Soundstage page (Anton 4.12): the track that plays, taken
// apart into its instruments, each an object on a stage seen from above —
// moved left and right, near and far, made wider, sent to the room and the
// echo, louder or quieter — heard as it is moved (the engine's scene,
// `spatial::soundstage`, a player buffer later). A mono record is made
// stereo; a stereo record shows where the record put each instrument, and
// each can be moved from there.
//
// The page has four states: nothing plays (what Soundstage is), the track
// being taken apart (its steps), a failure (why, and Try again), and the
// stage: the track's card with the STAGE switch, the styles, the stage
// itself, the instruments and the chosen one's settings, the room and the
// echo. The switch has the track play its scene; the track keeps it
// (stage-store.js): STAGE on its row, on again whenever it plays, baked
// into a file converted while it is on.
// ══════════════════════════════════════════════════════════════════════

import { STYLES, COLORS, KIT, objectsOf, autoPlace, placeKit, engineParams, defaultObj, defaultGlobal, clamp } from './stage-auto.js';
import { stageRecord, stageKeep, stageSwitch } from '../stage-store.js';
import { playerStatus } from '../player.js';
import { restingLoop } from '../frame-loop.js';

const T = () => window.__TAURI__;
const invoke = (c, a) => T().core.invoke(c, a);
const esc = s => String(s ?? '').replace(/[&<>"]/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' }[c]));
const baseName = p => String(p || '').split(/[\\/]/).pop();
const stem = p => baseName(p).replace(/\.[a-z0-9]{2,5}$/i, '');
const fmtTime = s => `${Math.floor(s / 60)}:${String(Math.floor(s % 60)).padStart(2, '0')}`;

export const STAGE_TEXTS = {
    idleTitle: 'Nothing is playing',
    idleText: 'Soundstage takes the track that plays apart into its instruments and lays them out on a stage in front of you. Move them while you listen: the sound follows.',
    idlePoints: [
        ['Mono records', 'become stereo: the voice in the middle, the band around it, a room behind.'],
        ['Stereo records', 'show where each instrument stands, and each can be moved from there.'],
        ['STAGE', 'on a track keeps its scene: it comes back whenever the track plays, and goes into its converted file.'],
    ],
    idleHint: 'Start any track — this page follows the one playing.',
    steps: [
        ['decoding', 'Reading the track'],
        ['separating', 'Taking it apart into instruments'],
        ['kit', 'Taking the drums apart into the kit'],
        ['analysing', 'Measuring where everything stands'],
    ],
    workNote: 'About a minute on the GPU. The track keeps playing as it is meanwhile.',
    failTitle: 'This track could not be taken apart',
    retry: 'Try again',
    pack: 'The instruments pack is not installed: Library → Visualizer → Instruments.',
    switchOn: 'Plays through its scene',
    switchOff: 'Plays as recorded',
    switchTip: 'Play this track through its scene. The track keeps it: STAGE on its row, on again whenever it plays, baked into a file converted while it is on.',
    styleTip: 'A starting point: every instrument placed from the measures, in this style. Moving anything afterwards keeps your changes until another style is picked.',
    again: 'Place again', againTip: 'Place everything again in the style chosen, from the measures',
    ab: 'Original', abTip: 'Hear the record as it is, then the scene again (key A)',
    mono: 'Mono', monoTip: 'The scene folded to mono: whatever cancels there is lost on one speaker (key M)',
    mirror: 'Mirror', mirrorTip: 'Swap left and right for every instrument',
    hint: [['Drag', 'place'], ['Wheel', 'width'], ['Shift + wheel', 'own image'], ['Double-click', 'to the middle']],
    instruments: 'INSTRUMENTS',
    kitPieces: n => `${n} pieces`,
    openKit: 'Open the kit: place the kick, the snare and the cymbals one by one',
    closeKit: 'Close the kit: the drums move as one again',
    noKit: 'The drums stay one instrument: the kit needs the GPU.',
    resetObj: 'Reset', resetObjTip: 'This instrument where the record has it: its place, near, dry',
    inGroup: 'Set for the whole kit. Open the kit to set each piece.',
};

const SECTIONS = [
    ['PLACE', [
        ['pan', 'Position', -100, 100, 1, v => (v === 0 ? 'Centre' : v < 0 ? `L ${-v}` : `R ${v}`), 100, 'Where it stands, left to right', 'bi'],
        ['depth', 'Distance', 0, 100, 1, v => `${v} %`, 100, 'How far away: quieter, darker, more of the room'],
        ['width', 'Width', 0, 100, 1, v => `${v} %`, 100, 'How wide it sounds (a copy that cancels in mono)'],
        ['image', 'Own image', 0, 200, 1, v => `${v} %`, 100, 'A stereo instrument’s own width as the record has it: 0 folds it to one point, 100 % as recorded', 'stereo'],
    ]],
    ['SOUND', [
        ['level', 'Volume', -24, 6, 0.5, v => `${v > 0 ? '+' : ''}${v} dB`, 1, 'Its volume'],
        ['lowcut', 'Low cut', 0, 400, 5, v => (v ? `${v} Hz` : 'Off'), 1, 'Takes the lows away below this'],
        ['itd', 'Micro-delay', 0, 100, 1, v => `${v} %`, 100, 'The far ear a fraction of a millisecond later, as a head hears it: the place gets sharper'],
    ]],
    ['SENDS', [
        ['reverb', 'Room', 0, 100, 1, v => `${v} %`, 100, 'More of the room, besides what distance gives'],
        ['delay', 'Echo', 0, 50, 1, v => `${v} %`, 100, 'Its share of the echo, answered from the other side'],
    ]],
];
const GLOBALS = [
    ['ROOM', 'The space behind the stage', [
        ['roomDecay', 'Size', 0.4, 4, 0.1, v => `${v.toFixed(1)} s`, 1, 'How long the room rings'],
        ['roomPredelay', 'Pre-delay', 0, 80, 1, v => `${v} ms`, 1, 'How late the room answers'],
        ['roomDamp', 'Darkness', 0, 100, 1, v => `${v} %`, 100, 'How fast the room’s tail darkens'],
        ['roomLevel', 'Level', 0, 150, 1, v => `${v} %`, 100, 'The whole room’s level'],
    ]],
    ['ECHO', 'Answers from the other side', [
        ['delayMs', 'Time', 60, 900, 5, v => `${v} ms`, 1, 'From the tempo: a dotted eighth'],
        ['delayFb', 'Repeats', 0, 70, 1, v => `${v} %`, 100, 'How much each echo comes back'],
        ['delayLevel', 'Level', 0, 150, 1, v => `${v} %`, 100, 'The whole echo’s level'],
    ]],
    ['STAGE', 'For every instrument', [
        ['depthAmount', 'Depth', 0, 150, 1, v => `${v} %`, 100, 'How much distance does for every instrument'],
        ['master', 'Output', -18, 6, 0.5, v => `${v > 0 ? '+' : ''}${v} dB`, 1, 'The scene’s level'],
    ]],
];

const ICONS = {
    stage: '<svg viewBox="0 0 48 48"><circle cx="24" cy="22" r="4.5"/><circle cx="12" cy="15" r="3"/><circle cx="36" cy="15" r="3"/><circle cx="17" cy="29" r="2.4"/><circle cx="31" cy="29" r="2.4"/><path d="M6 40c5-4 11.2-6 18-6s13 2 18 6"/></svg>',
    note: '<svg viewBox="0 0 24 24"><path d="M9 18V5l11-2v13"/><circle cx="6" cy="18" r="3"/><circle cx="17" cy="16" r="3"/></svg>',
    swap: '<svg viewBox="0 0 24 24"><path d="M4 8h14l-3.5-3.5M20 16H6l3.5 3.5"/></svg>',
    redo: '<svg viewBox="0 0 24 24"><path d="M20 11a8 8 0 1 0-2.3 5.7"/><path d="M20 4v7h-7"/></svg>',
    check: '<svg viewBox="0 0 24 24"><path d="M5 12.5l4.5 4.5L19 7.5"/></svg>',
};

export function soundstagePage(ctx) {
    const node = document.createElement('div');
    node.className = 'ml-ss';
    node.innerHTML = `
      <section class="ss-idle" hidden>
        <div class="ss-idle-art">${ICONS.stage}</div>
        <h2>${STAGE_TEXTS.idleTitle}</h2>
        <p class="ss-lead">${esc(STAGE_TEXTS.idleText)}</p>
        <ul class="ss-points">${STAGE_TEXTS.idlePoints.map(([a, b]) => `<li><b>${esc(a)}</b> ${esc(b)}</li>`).join('')}</ul>
        <p class="ss-small">${esc(STAGE_TEXTS.idleHint)}</p>
      </section>

      <section class="ss-track" hidden>
        <div class="ss-cover">${ICONS.note}</div>
        <div class="ss-tmeta">
          <div class="ss-tname"></div>
          <div class="ss-chips"></div>
        </div>
        <label class="ss-switch" data-tip="${esc(STAGE_TEXTS.switchTip)}">
          <span class="ss-swtext"><b>STAGE</b><small></small></span>
          <input type="checkbox"><span class="ss-knob"></span>
        </label>
      </section>

      <section class="ss-work" hidden>
        <div class="ss-work-art">${ICONS.stage}</div>
        <ol class="ss-steps">${STAGE_TEXTS.steps.map(([k, t]) => `<li data-step="${k}"><i></i><span>${esc(t)}</span><em></em></li>`).join('')}</ol>
        <div class="ss-bar"><i></i></div>
        <p class="ss-small">${esc(STAGE_TEXTS.workNote)}</p>
      </section>

      <section class="ss-fail" hidden>
        <h3>${STAGE_TEXTS.failTitle}</h3>
        <p class="ss-why"></p>
        <button type="button" class="ml-btn" data-act="retry">${STAGE_TEXTS.retry}</button>
      </section>

      <section class="ss-main" hidden>
        <div class="ss-tools">
          <div class="ss-styles" role="radiogroup" aria-label="Style"></div>
          <button type="button" class="ss-tb" data-act="auto" data-tip="${esc(STAGE_TEXTS.againTip)}">${ICONS.redo}<span>${STAGE_TEXTS.again}</span></button>
          <span class="ss-acts">
          <button type="button" class="ss-tb ss-tg" data-act="ab" data-tip="${esc(STAGE_TEXTS.abTip)}"><span>${STAGE_TEXTS.ab}</span><kbd>A</kbd></button>
          <button type="button" class="ss-tb ss-tg" data-act="mono" data-tip="${esc(STAGE_TEXTS.monoTip)}"><span>${STAGE_TEXTS.mono}</span><kbd>M</kbd></button>
          <button type="button" class="ss-tb" data-act="mirror" data-tip="${esc(STAGE_TEXTS.mirrorTip)}">${ICONS.swap}<span>${STAGE_TEXTS.mirror}</span></button>
          </span>
        </div>
        <div class="ss-grid">
          <div class="ss-stagecol">
            <div class="ss-stage"><canvas class="ss-cv"></canvas><div class="ss-flag" hidden></div><div class="ss-pending" aria-hidden="true"><i></i></div></div>
            <div class="ss-hint">${STAGE_TEXTS.hint.map(([k, v]) => `<span><kbd>${esc(k)}</kbd>${esc(v)}</span>`).join('')}</div>
          </div>
          <aside class="ss-side">
            <div class="ss-panel">
              <div class="ss-ph">${STAGE_TEXTS.instruments}<span class="ss-count"></span></div>
              <div class="ss-list"></div>
            </div>
            <div class="ss-panel ss-insp"></div>
          </aside>
        </div>
        <div class="ss-glob"></div>
      </section>`;
    const $ = s => node.querySelector(s);
    const cv = $('.ss-cv'), g2 = cv.getContext('2d');
    const sw = $('.ss-switch input');

    // ── what the page holds ──
    const S = {
        path: null, st: null, info: null, objs: null, levels: null,
        scene: null, why: {}, sel: 'vocals', ab: false, mono: false, seed: 0,
        // where each object is drawn (glides to its place)
        shown: {},
    };
    let gone = false, pollT = 0, sendT = 0, keepT = 0;
    let loop = { wake() {}, stop() {} };
    const toast = t => ctx?.toast?.(t);

    // ── which part shows ──
    function view(name) {
        for (const k of ['idle', 'work', 'fail', 'main']) $(`.ss-${k}`).hidden = k !== name;
        $('.ss-track').hidden = name === 'idle';
        node.dataset.view = name;
        if (name === 'main') loop?.wake();
    }

    // ── the track ──
    function follow() {
        const s = playerStatus();
        const path = s?.trackPath || null;
        if (path && path !== S.path) load(path);
        else if (!path && !S.path) view('idle');
    }

    async function load(path) {
        S.path = path;
        S.st = null; S.info = null; S.objs = null; S.levels = null; S.scene = null; S.why = {}; S.shown = {};
        S.ab = false; S.mono = false;
        paintAB();
        $('.ss-tname').textContent = stem(path);
        $('.ss-tname').title = path;
        sw.checked = !!stageRecord(path)?.on;
        paintSwitch();
        paintChips();
        paintWork({ stage: 'queued', progress: 0 });
        view('work');
        try { take(await invoke('soundstage_open', { path })); } catch (e) { fail(String(e)); }
        poll();
    }

    function poll() {
        clearTimeout(pollT);
        if (gone || !S.path) return;
        const path = S.path;
        pollT = setTimeout(async () => {
            if (gone || path !== S.path) return;
            try { take(await invoke('soundstage_status', { path })); } catch (_) {}
            if (S.st?.stage !== 'ready' && S.st?.stage !== 'failed') poll();
        }, 500);
    }

    function fail(e) {
        $('.ss-why').textContent = /pack/.test(e) ? STAGE_TEXTS.pack : e;
        view('fail');
    }

    async function take(st) {
        if (gone || !st || st.path !== S.path) return;
        const was = S.st?.stage;
        S.st = st;
        paintChips();
        if (st.stage === 'failed') {
            const e = String(st.error || '');
            if (/not opened|let go/.test(e)) {
                try { S.st = await invoke('soundstage_open', { path: S.path }); } catch (_) {}
                poll();
                return;
            }
            fail(e);
            return;
        }
        if (st.stage !== 'ready') { paintWork(st); view('work'); return; }
        if (was === 'ready' && S.info) return;
        S.info = st.info;
        S.objs = objectsOf(st.info);
        try { S.levels = await invoke('soundstage_levels', { path: S.path }); } catch (_) { S.levels = null; }
        const rec = stageRecord(S.path);
        const auto = autoPlace(S.info, S.objs.stereo ? 'asis' : 'modern', 0);
        S.why = auto.why;
        if (rec?.scene) {
            S.scene = rec.scene;
            S.scene.global = { ...defaultGlobal(), ...(S.scene.global || {}), bypass: false, monoCheck: false };
            for (const o of S.objs.list) if (!S.scene.objects[o.id]) S.scene.objects[o.id] = auto.objects[o.id] || defaultObj(origin(o.id));
            S.scene.style = S.scene.style || 'modern';
        } else {
            S.scene = { objects: auto.objects, global: auto.global, style: S.objs.stereo ? 'asis' : 'modern', drumsOpen: false };
        }
        if (!rows().some(o => o.id === S.sel)) S.sel = rows()[0]?.id;
        send(true);
        paintChips();
        renderStyles(); renderList(); renderEdit(); renderGlobals();
        view('main');
    }

    const origin = id => (S.objs?.stereo ? S.objs.byId[id]?.pan || 0 : 0);

    function paintWork(st) {
        const order = STAGE_TEXTS.steps.map(s => s[0]);
        const at = order.indexOf(st.stage);
        for (const li of node.querySelectorAll('.ss-steps li')) {
            const i = order.indexOf(li.dataset.step);
            li.className = at < 0 ? '' : i < at ? 'done' : i === at ? 'now' : '';
            li.querySelector('em').textContent = i === at && (st.stage === 'separating' || st.stage === 'kit') ? `${Math.round((st.progress || 0) * 100)} %` : '';
            li.querySelector('i').innerHTML = i < at ? ICONS.check : '';
        }
        // the bar: the separation is most of the time
        const w = { queued: 0, decoding: 0.03, separating: 0.05 + 0.7 * (st.progress || 0), kit: 0.75 + 0.2 * (st.progress || 0), analysing: 0.97 }[st.stage] ?? 0;
        $('.ss-bar i').style.width = `${Math.round(w * 100)}%`;
    }

    function paintChips() {
        const st = S.st;
        const chips = [];
        if (st && (st.stage === 'ready' || st.sideDb != null || st.mono)) {
            chips.push(st.mono ? ['MONO', 'One channel, or two the same: the scene makes it stereo'] : ['STEREO', 'A stereo record: each instrument starts where the record has it']);
        }
        if (st?.info?.bpm) chips.push([`${Math.round(st.info.bpm)} BPM`, 'The tempo, from the drums: the room and the echo follow it']);
        if (st?.info?.duration) chips.push([fmtTime(st.info.duration), 'The track’s length']);
        if (st?.stage === 'ready' && st.kit) chips.push(['DRUM KIT', 'The drums were taken apart into their pieces: open the Drums group to place each one']);
        if (st?.stage === 'ready' && st.seconds) chips.push([`${st.gpu ? 'GPU' : 'CPU'} · ${st.seconds.toFixed(0)} s`, `Taken apart in ${st.seconds.toFixed(1)} s`]);
        $('.ss-chips').innerHTML = chips.map(([t, tip]) => `<span class="ss-chip" data-tip="${esc(tip)}">${esc(t)}</span>`).join('');
    }
    function paintSwitch() {
        const on = sw.checked;
        node.classList.toggle('ss-on', on);
        $('.ss-swtext small').textContent = on ? STAGE_TEXTS.switchOn : STAGE_TEXTS.switchOff;
    }

    // ── changes ──
    /// The scene to the engine (gathered), and kept for the track.
    function send(now = false) {
        if (!S.scene || !S.info) return;
        const go = () => {
            const params = engineParams(S.scene, S.info);
            params.global.bypass = S.ab;
            params.global.monoCheck = S.mono;
            invoke('soundstage_set', { path: S.path, params }).then(watchPending, () => {});
        };
        clearTimeout(sendT);
        if (now) go(); else sendT = setTimeout(go, 40);
    }
    function keep() {
        clearTimeout(keepT);
        const path = S.path, scene = S.scene, info = S.info;
        keepT = setTimeout(() => {
            if (!scene || !info) return;
            stageKeep(path, JSON.parse(JSON.stringify(scene)), engineParams(scene, info));
        }, 300);
    }
    const changed = () => { send(); keep(); loop.wake(); };

    // ── a change on its way to the ears ──
    // The player has rendered ahead of what is heard: a change is made into
    // the sound at once but reaches the ears after that buffer. A thin blue
    // line runs along the stage's foot until it does (Anton 5.12).
    let pendT = 0, pendOffT = 0, pendAt = 0;
    function watchPending() {
        if (gone || !S.path) return;
        clearTimeout(pendT);
        const path = S.path, t0 = performance.now();
        const tick = async () => {
            if (gone || path !== S.path) return showPending(false);
            let on = false;
            try { on = await invoke('soundstage_pending', { path }); } catch (_) {}
            showPending(on);
            if (on && performance.now() - t0 < 20000) pendT = setTimeout(tick, 80);
            else if (on) showPending(false);
        };
        tick();
    }
    function showPending(on) {
        const b = $('.ss-pending');
        if (!b) return;
        clearTimeout(pendOffT);
        if (on) {
            if (!b.classList.contains('on')) { b.classList.add('on', 'run'); pendAt = performance.now(); }
            return;
        }
        if (!b.classList.contains('on')) return;
        // shown a moment at least, so a quick change is still seen going through;
        // the line keeps running while it fades
        const off = () => {
            b.classList.remove('on');
            pendOffT = setTimeout(() => b.classList.remove('run'), 500);
        };
        const left = 400 - (performance.now() - pendAt);
        if (left > 0) pendOffT = setTimeout(off, left);
        else off();
    }

    sw.addEventListener('change', () => {
        if (!S.path) return;
        if (S.scene && S.info) stageKeep(S.path, JSON.parse(JSON.stringify(S.scene)), engineParams(S.scene, S.info));
        stageSwitch(S.path, sw.checked);
        paintSwitch();
        toast(sw.checked ? 'Soundstage on for this track' : 'Soundstage off for this track — its scene is kept');
    });

    // ── the styles ──
    function renderStyles() {
        const host = $('.ss-styles');
        host.innerHTML = Object.entries(STYLES).map(([k, st]) =>
            `<button type="button" role="radio" data-style="${k}" aria-checked="${S.scene?.style === k}" class="${S.scene?.style === k ? 'on' : ''}" data-tip="${esc(st.tip || st.label)}">${esc(st.short || st.label)}</button>`).join('');
    }
    $('.ss-styles').addEventListener('click', e => {
        const b = e.target.closest('[data-style]');
        if (!b || !S.scene) return;
        S.scene.style = b.dataset.style;
        doAuto();
    });
    function doAuto() {
        if (!S.info) return;
        const a = autoPlace(S.info, S.scene.style, S.seed);
        for (const id of Object.keys(a.objects)) {
            const old = S.scene.objects[id];
            if (old) { a.objects[id].mute = old.mute; a.objects[id].solo = old.solo; }
        }
        S.scene.objects = a.objects;
        S.scene.global = { ...a.global, master: S.scene.global?.master ?? 0 };
        S.why = a.why;
        changed();
        renderStyles(); renderList(); renderEdit(); renderGlobals();
    }

    node.addEventListener('click', e => {
        const b = e.target.closest('[data-act]');
        if (!b || !node.contains(b)) return;
        const a = b.dataset.act;
        if (a === 'auto') doAuto();
        else if (a === 'retry' && S.path) { const p = S.path; S.path = null; load(p); }
        else if (a === 'ab') { S.ab = !S.ab; paintAB(); send(true); }
        else if (a === 'mono') { S.mono = !S.mono; paintAB(); send(true); }
        else if (a === 'mirror' && S.scene) {
            for (const p of Object.values(S.scene.objects)) p.pan = clamp(-p.pan, -1, 1);
            S.seed++;
            changed(); syncEdit();
        }
    });
    function paintAB() {
        node.querySelector('[data-act="ab"]').classList.toggle('on', S.ab);
        node.querySelector('[data-act="mono"]').classList.toggle('on', S.mono);
        const f = $('.ss-flag');
        f.hidden = !(S.ab || S.mono);
        f.textContent = S.ab ? 'ORIGINAL · THE RECORD AS IT IS' : S.mono ? 'MONO CHECK' : '';
        loop?.wake();
    }
    const onKey = e => {
        if (!node.isConnected || node.offsetParent === null || !S.scene || node.dataset.view !== 'main') return;
        if (/^(INPUT|SELECT|TEXTAREA)$/.test(e.target?.tagName) && e.target.type !== 'range' && e.target.type !== 'checkbox') return;
        if (e.ctrlKey || e.altKey || e.metaKey) return;
        if (e.key === 'a' || e.key === 'A' || e.key === 'ф') { S.ab = !S.ab; paintAB(); send(true); }
        else if (e.key === 'm' || e.key === 'M' || e.key === 'ь') { S.mono = !S.mono; paintAB(); send(true); }
    };
    document.addEventListener('keydown', onKey);

    // ── the instruments ──
    const isPiece = o => o.group === 'drums';
    const kitGroup = () => S.objs?.kit && S.scene?.objects?.drums;
    /// The rows the listener sets: a closed kit's group, an open one's pieces.
    const rows = () => (S.objs?.list || []).filter(o => (S.objs.kit && o.id === 'drums' ? !S.scene.drumsOpen : isPiece(o) ? S.scene.drumsOpen : true));
    const audibleOf = id => {
        const o = S.scene.objects;
        if (!o[id]) return false;
        const piece = isPiece(S.objs.byId[id] || {});
        const p = piece && !S.scene.drumsOpen && kitGroup() ? o.drums : o[id];
        const anySolo = rows().some(x => o[x.id]?.solo);
        return !p.mute && (!anySolo || p.solo);
    };
    const dbOf = id => S.objs.byId[id]?.rmsDb;

    function renderList() {
        const host = $('.ss-list');
        host.innerHTML = '';
        if (!S.objs) return;
        const open = !!S.scene.drumsOpen;
        const pieces = S.objs.list.filter(isPiece).length;
        let n = 0;
        for (const o of S.objs.list) {
            const piece = isPiece(o);
            const group = S.objs.kit && o.id === 'drums';
            if (piece && !open) continue;
            if (!group) n++;
            const p = S.scene.objects[o.id];
            const row = document.createElement('div');
            row.className = 'ss-obj' + (o.id === S.sel || (group && open && false) ? ' on' : '') + (piece ? ' piece' : '') + (group ? ' group' : '')
                + (group && open ? ' open' : '') + (dbOf(o.id) != null && dbOf(o.id) < -30 ? ' faint' : '');
            row.dataset.id = o.id;
            row.style.setProperty('--c', COLORS[o.id] || '#94a3b8');
            row.innerHTML = `
              ${group ? `<button type="button" class="ss-chev" data-k="open" data-tip="${esc(open ? STAGE_TEXTS.closeKit : STAGE_TEXTS.openKit)}"><svg viewBox="0 0 24 24"><path d="M9 6l6 6-6 6"/></svg></button>` : ''}
              <span class="ss-dot"></span>
              <span class="ss-on">${esc(o.label)}${group ? `<small>${STAGE_TEXTS.kitPieces(pieces)}</small>` : ''}</span>
              <span class="ss-meter"><i></i></span>
              <button type="button" class="ss-ms${p?.mute ? ' on' : ''}" data-k="mute" data-tip="Mute">M</button>
              <button type="button" class="ss-ms s${p?.solo ? ' on' : ''}" data-k="solo" data-tip="Solo">S</button>`;
            host.append(row);
        }
        $('.ss-count').textContent = String(n);
        if (S.objs.kit === false) host.insertAdjacentHTML('beforeend', '');
        meterEls = [...host.querySelectorAll('.ss-obj')].map(r => [r.dataset.id, r.querySelector('.ss-meter i')]);
    }
    let meterEls = [];
    let meterT = 0;
    /// The list's meters, from the objects' loudness at the playhead (a closed
    /// kit's: its loudest piece).
    function paintMeters(t) {
        const now = performance.now();
        if (now - meterT < 60) return;
        meterT = now;
        for (const [id, el] of meterEls) {
            let v = levelAt(id, t);
            if (S.objs.kit && id === 'drums') for (const k of KIT) v = Math.max(v, levelAt(k, t));
            el.style.transform = `scaleX(${v.toFixed(3)})`;
        }
    }
    $('.ss-list').addEventListener('click', e => {
        const row = e.target.closest('.ss-obj');
        if (!row || !S.scene) return;
        const id = row.dataset.id;
        const k = e.target.closest('[data-k]')?.dataset.k;
        const p = S.scene.objects[id];
        if (k === 'open') {
            S.scene.drumsOpen = !S.scene.drumsOpen;
            if (S.scene.drumsOpen) {
                // the pieces start where the group stands (each from where the
                // record had it, a stereo record's)
                if (S.objs.stereo) {
                    const g = S.scene.objects.drums;
                    for (const kid of KIT) if (S.scene.objects[kid]) Object.assign(S.scene.objects[kid], { ...g, pan: clamp(origin(kid) + g.pan - origin('drums'), -1, 1) });
                } else placeKit(S.scene.objects, S.info, STYLES[S.scene.style]?.panScale || 1);
                if (S.sel === 'drums') S.sel = 'kick';
            } else if (isPiece(S.objs.byId[S.sel] || {})) S.sel = 'drums';
            changed(); renderList(); renderEdit();
            return;
        }
        if (k === 'mute' || k === 'solo') {
            p[k] = !p[k];
            if (S.objs.kit && id === 'drums') for (const kid of KIT) if (S.scene.objects[kid]) S.scene.objects[kid][k] = p[k];
            changed(); renderList();
            return;
        }
        S.sel = id;
        renderList(); renderEdit(); loop.wake();
    });

    // ── sliders ──
    /// A slider row: its name, the slider (filled to its value; from the
    /// middle for a two-sided one), the value. Double-click: its default.
    function slider(host, def, obj, dflt, onchange) {
        const [key, name, min, max, step, show, scale, tip, kind] = def;
        const row = document.createElement('div');
        row.className = 'ss-row';
        row.innerHTML = `<span class="ss-rl" data-tip="${esc(tip || '')}">${esc(name)}</span>
          <input type="range" min="${min}" max="${max}" step="${step}"><output></output>`;
        const inp = row.querySelector('input'), out = row.querySelector('output');
        const fill = () => {
            const v = +inp.value, p = (v - min) / (max - min) * 100;
            if (kind === 'bi') {
                const z = (0 - min) / (max - min) * 100;
                inp.style.setProperty('--a', `${Math.min(p, z)}%`);
                inp.style.setProperty('--b', `${Math.max(p, z)}%`);
            } else {
                inp.style.setProperty('--a', '0%');
                inp.style.setProperty('--b', `${p}%`);
            }
            out.textContent = show(v);
        };
        const set = () => { inp.value = Math.round(((obj[key] ?? 0) * scale) / step) * step; fill(); };
        set();
        inp.addEventListener('input', () => { obj[key] = +inp.value / scale; fill(); onchange(key); });
        inp.addEventListener('dblclick', () => {
            const d = dflt()[key];
            if (d == null) return;
            obj[key] = d;
            set();
            onchange(key);
        });
        row._set = set;
        host.append(row);
        return row;
    }

    // ── the chosen instrument ──
    let editRows = [];
    function renderEdit() {
        const host = $('.ss-insp');
        host.innerHTML = '';
        editRows = [];
        if (!S.scene || !S.sel) return;
        const id = S.sel, p = S.scene.objects[id];
        const o = S.objs.byId[id];
        if (!p || !o) return;
        const group = S.objs.kit && id === 'drums';
        host.style.setProperty('--c', COLORS[id] || '#94a3b8');
        const h = document.createElement('div');
        h.className = 'ss-ih';
        h.innerHTML = `<span class="ss-dot"></span><b>${esc(o.label)}</b>${group ? `<small>${esc(STAGE_TEXTS.inGroup)}</small>` : ''}`
            + `<button type="button" class="ss-reset" data-tip="${esc(STAGE_TEXTS.resetObjTip)}">${STAGE_TEXTS.resetObj}</button>`;
        h.querySelector('.ss-reset').addEventListener('click', () => {
            Object.assign(p, defaultObj(origin(id)), { mute: p.mute, solo: p.solo });
            changed(); syncEdit();
        });
        host.append(h);
        if (S.why[id]) {
            const w = document.createElement('p');
            w.className = 'ss-whyline';
            w.textContent = S.why[id];
            host.append(w);
        }
        for (const [title, defs] of SECTIONS) {
            const sec = document.createElement('div');
            sec.className = 'ss-sec';
            sec.innerHTML = `<div class="ss-sh">${title}</div>`;
            for (const def of defs) {
                if (def[8] === 'stereo' && !S.objs.stereo) continue;
                editRows.push(slider(sec, def, p, () => defaultObj(origin(id)), () => changed()));
            }
            host.append(sec);
        }
        const f = document.createElement('p');
        f.className = 'ss-meas';
        f.textContent = `${Math.round(o.centroid)} Hz centre · sounds ${Math.round(o.active * 100)} % of the time · ${Math.round(o.rmsDb)} dB to the mix`
            + (S.objs.stereo ? ` · ${o.pan === 0 ? 'in the middle' : (o.pan < 0 ? `L ${Math.round(-o.pan * 100)}` : `R ${Math.round(o.pan * 100)}`)} in the record` : '');
        host.append(f);
    }
    const syncEdit = () => { for (const r of editRows) r._set?.(); };

    function renderGlobals() {
        const host = $('.ss-glob');
        host.innerHTML = '';
        if (!S.scene) return;
        for (const [name, sub, list] of GLOBALS) {
            const g = document.createElement('div');
            g.className = 'ss-panel ss-gg';
            g.innerHTML = `<div class="ss-ph">${name}<small>${esc(sub)}</small></div>`;
            for (const def of list) slider(g, def, S.scene.global, defaultGlobal, () => changed());
            host.append(g);
        }
    }

    // ── the stage ──
    let geo = null;
    const stars = Array.from({ length: 140 }, (_, i) => {
        const r = (Math.sin(i * 12.9898) * 43758.5453) % 1;
        const q = (Math.sin(i * 78.233) * 12345.6789) % 1;
        return { x: Math.abs(r), y: Math.abs(q), s: 0.4 + Math.abs((r * 7) % 1) * 1.1, ph: i * 1.7 };
    });
    // the instruments' labels made once, at the screen's own resolution
    const sprites = new Map();
    function labelSprite(text) {
        const dpr = window.devicePixelRatio || 1;
        const key = `${text}|${dpr}`;
        let sp = sprites.get(key);
        if (sp) return sp;
        const font = '600 11px Segoe UI, system-ui, sans-serif';
        g2.font = font;
        const w = Math.ceil(g2.measureText(text).width) + 8;
        const c = document.createElement('canvas');
        c.width = Math.ceil(w * dpr); c.height = Math.ceil(15 * dpr);
        const x = c.getContext('2d');
        x.scale(dpr, dpr);
        x.fillStyle = 'rgba(2, 6, 23, 0.66)';
        x.fillRect(0, 0, w, 15);
        x.font = font; x.textAlign = 'center'; x.fillStyle = '#e2e8f0';
        x.fillText(text, w / 2, 11);
        sp = { c, w };
        sprites.set(key, sp);
        return sp;
    }
    function resize() {
        const r = cv.getBoundingClientRect(), dpr = window.devicePixelRatio || 1;
        if (!r.width || !r.height) return false;
        const w = Math.round(r.width * dpr), h = Math.round(r.height * dpr);
        if (cv.width !== w || cv.height !== h) { cv.width = w; cv.height = h; }
        g2.setTransform(dpr, 0, 0, dpr, 0, 0);
        const W = r.width, H = r.height;
        const front = H - 92, back = 44;
        geo = { W, H, cx: W / 2, half: Math.min(W * 0.43, (front - back) * 1.9), front, back };
        return true;
    }
    const toXY = p => {
        const { cx, half, front, back } = geo;
        const y = front - p.depth * (front - back);
        const narrow = 1 - 0.28 * p.depth;          // the far edge is narrower: perspective
        return [cx + p.pan * half * narrow, y];
    };
    const fromXY = (x, y) => {
        const { cx, half, front, back } = geo;
        const depth = clamp((front - y) / (front - back), 0, 1);
        const narrow = 1 - 0.28 * depth;
        return { pan: clamp((x - cx) / (half * narrow), -1, 1), depth };
    };

    // the playhead, smoothed between statuses
    let pos = { t: 0, at: 0, path: null, playing: false };
    function playhead(now) {
        const s = playerStatus();
        if (!s || s.trackPath !== S.path) { pos.playing = false; return null; }
        const t = Number(s.positionS) || 0;
        const playing = s.state === 'playing';
        if (t !== pos.raw || playing !== pos.playing) {
            // a new status: a small difference from the clock is taken in over
            // the next ones (the meters and the glow do not step back and forth);
            // a seek, a pause or a start is taken at once
            const ran = pos.t + (now - pos.at) / 1000;
            const near = playing && pos.playing && Math.abs(t - ran) < 0.3;
            pos.t = near ? ran + (t - ran) * 0.25 : t;
            pos.raw = t; pos.at = now; pos.playing = playing;
        }
        return playing ? pos.t + (now - pos.at) / 1000 : pos.t;
    }
    function levelAt(id, t) {
        const L = S.levels;
        if (!L || t == null) return 0;
        const i = L.ids?.indexOf(id);
        if (i == null || i < 0) return 0;
        const d = L.data[i];
        const k = Math.floor(t * (L.fps || 25));
        if (k < 0 || k >= d.length) return 0;
        // a little of the next frame, for a smooth pulse
        const fr = t * (L.fps || 25) - k;
        const v = d[k] * (1 - fr) + (d[k + 1] ?? d[k]) * fr;
        return clamp((v - 18) / 40, 0, 1);
    }

    const drawn = () => (S.objs ? rows() : []);

    let lastTs = 0;
    function draw(ts) {
        if (!resize()) return;
        const { W, H, cx, half, front, back } = geo;
        const dt = lastTs ? Math.min(0.1, (ts - lastTs) / 1000) : 0.016;
        lastTs = ts;
        // space
        const bg = g2.createRadialGradient(cx, H * 0.85, 10, cx, H * 0.6, Math.max(W, H) * 0.8);
        bg.addColorStop(0, '#0d1b33');
        bg.addColorStop(0.55, '#060b19');
        bg.addColorStop(1, '#02040b');
        g2.fillStyle = bg;
        g2.fillRect(0, 0, W, H);
        for (const s of stars) {
            const tw = 0.55 + 0.45 * Math.sin(ts / 900 + s.ph);
            g2.fillStyle = `rgba(186, 230, 253, ${0.12 + 0.35 * tw * (s.s / 1.5)})`;
            g2.fillRect(s.x * W, s.y * H * 0.92, s.s, s.s);
        }
        // the floor: a perspective grid, lit near the listener
        const fl = g2.createLinearGradient(0, back, 0, front);
        fl.addColorStop(0, 'rgba(56, 189, 248, 0.02)');
        fl.addColorStop(1, 'rgba(56, 189, 248, 0.09)');
        g2.fillStyle = fl;
        g2.beginPath();
        g2.moveTo(cx - half * 0.72, back); g2.lineTo(cx + half * 0.72, back);
        g2.lineTo(cx + half, front); g2.lineTo(cx - half, front); g2.closePath(); g2.fill();
        g2.lineWidth = 1;
        for (let k = 0; k <= 5; k++) {
            const d = k / 5, y = front - d * (front - back), w = half * (1 - 0.28 * d);
            g2.strokeStyle = `rgba(125, 211, 252, ${0.05 + 0.1 * (1 - d)})`;
            g2.beginPath(); g2.moveTo(cx - w, y); g2.lineTo(cx + w, y); g2.stroke();
        }
        for (const p of [-1, -0.5, 0, 0.5, 1]) {
            g2.strokeStyle = p === 0 ? 'rgba(125, 211, 252, 0.16)' : 'rgba(125, 211, 252, 0.07)';
            g2.beginPath(); g2.moveTo(cx + p * half, front); g2.lineTo(cx + p * half * 0.72, back); g2.stroke();
        }
        g2.font = '600 9px ui-monospace, Consolas, monospace';
        g2.fillStyle = 'rgba(148, 163, 184, 0.55)';
        g2.textAlign = 'center';
        // the depth's scale along the left edge, the sides at the front
        g2.textAlign = 'left';
        g2.fillText('FAR', 14, back + 4);
        g2.fillText('more room · darker · quieter'.toUpperCase(), 14, back + 17);
        g2.fillText('NEAR', 14, front + 4);
        g2.fillText('dry · bright'.toUpperCase(), 14, front + 17);

        // the speakers and the listener
        const sy = front + 52;
        for (const sx of [cx - half * 0.5, cx + half * 0.5]) {
            g2.fillStyle = 'rgba(51, 65, 85, 0.9)';
            g2.fillRect(sx - 7, sy - 11, 14, 20);
            g2.fillStyle = 'rgba(15, 23, 42, 1)';
            g2.beginPath(); g2.arc(sx, sy + 2, 4, 0, 7); g2.fill();
        }
        const lis = g2.createRadialGradient(cx, sy + 8, 0, cx, sy + 8, 14);
        lis.addColorStop(0, 'rgba(125, 211, 252, 0.9)');
        lis.addColorStop(1, 'rgba(125, 211, 252, 0)');
        g2.fillStyle = lis;
        g2.beginPath(); g2.arc(cx, sy + 8, 14, 0, 7); g2.fill();
        if (!S.objs || !S.scene) return;

        const t = playhead(ts);
        const list = drawn();
        const k = 1 - Math.exp(-dt * 10);
        // where each is drawn: glides to its place
        for (const o of list) {
            const p = S.scene.objects[o.id];
            const sh = S.shown[o.id] || (S.shown[o.id] = { pan: p.pan, depth: p.depth, width: p.width, lv: 0 });
            sh.pan += (p.pan - sh.pan) * k;
            sh.depth += (p.depth - sh.depth) * k;
            sh.width += (p.width - sh.width) * k;
            const lv = levelAt(o.id, t);
            // by time, not by frame: the same on a 60 Hz and a 175 Hz screen
            sh.lv += (lv - sh.lv) * (1 - Math.exp(-dt * (lv > sh.lv ? 30 : 6)));
            // the breath's size follows the music slowly: a beat swells the
            // glow, it never jerks the object off its place
            sh.br = (sh.br ?? 0.3) + (0.3 + sh.lv - (sh.br ?? 0.3)) * (1 - Math.exp(-dt * 1.5));
        }
        paintMeters(t);
        const order = [...list].sort((a, b) => S.shown[b.id].depth - S.shown[a.id].depth);
        const anyAudible = list.some(o => audibleOf(o.id));
        for (const o of order) {
            const p = S.scene.objects[o.id], sh = S.shown[o.id];
            const [x0, y0] = toXY(sh);
            const col = COLORS[o.id] || '#94a3b8';
            const db = dbOf(o.id) ?? -40;
            const r = (8 + 9 * Math.pow(10, db / 40)) * (1 - 0.3 * sh.depth);
            const aud = audibleOf(o.id) || !anyAudible;
            const faint = db < -30;
            // a slow drift: the object breathes in its place
            const x = x0 + Math.sin(ts / 1300 + o.id.length * 2.1) * 1.6 * sh.br;
            const y = y0 + Math.cos(ts / 1700 + o.id.length) * 1.2 * sh.br;
            g2.globalAlpha = aud ? (faint ? 0.45 : 1) : 0.16;
            // where a stereo record had it
            if (S.objs.stereo && Math.abs(origin(o.id) - p.pan) > 0.03) {
                const [ox, oy] = toXY({ pan: origin(o.id), depth: sh.depth });
                g2.strokeStyle = col + '66';
                g2.setLineDash([2, 3]);
                g2.beginPath(); g2.arc(ox, oy, r * 0.7, 0, 7); g2.stroke();
                g2.beginPath(); g2.moveTo(ox, oy); g2.lineTo(x, y); g2.stroke();
                g2.setLineDash([]);
            }
            // width: a nebula band
            const img = S.objs.stereo ? (p.image ?? 1) * 0.35 : 0;
            const wspan = (sh.width * 0.5 + img * 0.5) * half * 0.55;
            if (wspan > 2) {
                const neb = g2.createRadialGradient(x, y, 0, x, y, wspan + r);
                neb.addColorStop(0, col + '55');
                neb.addColorStop(1, col + '00');
                g2.save();
                g2.translate(x, y); g2.scale(1, 0.32); g2.translate(-x, -y);
                g2.fillStyle = neb;
                g2.beginPath(); g2.arc(x, y, wspan + r, 0, 7); g2.fill();
                g2.restore();
            }
            // the glow with the sound
            const glow = r * (1.6 + 2.2 * sh.lv);
            const gl = g2.createRadialGradient(x, y, r * 0.4, x, y, glow);
            gl.addColorStop(0, col + 'aa');
            gl.addColorStop(1, col + '00');
            g2.fillStyle = gl;
            g2.beginPath(); g2.arc(x, y, glow, 0, 7); g2.fill();
            // the body
            const body = g2.createRadialGradient(x - r * 0.35, y - r * 0.35, r * 0.1, x, y, r);
            body.addColorStop(0, '#ffffff');
            body.addColorStop(0.35, col);
            body.addColorStop(1, col + 'cc');
            g2.fillStyle = body;
            g2.beginPath(); g2.arc(x, y, r * (1 + 0.12 * sh.lv), 0, 7); g2.fill();
            // a closed kit: its pieces circle it, each pulsing with its sound
            if (S.objs.kit && o.id === 'drums') {
                KIT.forEach((kid, i) => {
                    if (!S.objs.byId[kid]) return;
                    const a = ts / 2400 + (i / KIT.length) * Math.PI * 2;
                    const lv = levelAt(kid, t);
                    const rr = r + 7 + 3 * lv;
                    g2.fillStyle = COLORS[kid];
                    g2.globalAlpha = (aud ? 0.5 : 0.12) + (aud ? 0.5 * lv : 0);
                    g2.beginPath(); g2.arc(x + Math.cos(a) * rr * 1.3, y + Math.sin(a) * rr * 0.55, 1.5 + 2 * lv, 0, 7); g2.fill();
                });
                g2.globalAlpha = aud ? 1 : 0.16;
            }
            if (o.id === S.sel) {
                g2.strokeStyle = 'rgba(255, 255, 255, 0.85)';
                g2.lineWidth = 1.5;
                g2.beginPath(); g2.arc(x, y, r + 4, 0, 7); g2.stroke();
            }
            sh.x = x; sh.y = y; sh.r = r;
            g2.globalAlpha = 1;
        }
        // names over everything, nearest first; a name that would cover one
        // already written goes up a line
        g2.font = '600 11px Segoe UI, system-ui, sans-serif';
        g2.textAlign = 'center';
        // each label right over its own object, always (Anton 5.12: labels
        // stepping over each other jumped up and down as the objects moved);
        // neighbours may overlap: the nearer one, and the chosen one, on top
        const labelled = [...order].sort((a, b) => (a.id === S.sel) - (b.id === S.sel));
        for (const o of labelled) {
            const sh = S.shown[o.id];
            const aud = audibleOf(o.id) || !anyAudible;
            g2.globalAlpha = aud || o.id === S.sel ? 0.95 : 0.3;
            const sp = labelSprite(o.label);
            // drawn as an image, at the fraction of a pixel it stands on:
            // text drawn as text is put on whole pixels and steps as it moves
            g2.drawImage(sp.c, sh.x - sp.w / 2, sh.y - sh.r - 21, sp.w, 15);
        }
        g2.globalAlpha = 1;
        // the time, quietly
        if (t != null && S.info?.duration) {
            g2.font = '10px ui-monospace, Consolas, monospace';
            g2.fillStyle = 'rgba(148, 163, 184, 0.6)';
            g2.textAlign = 'right';
            g2.fillText(`${fmtTime(t)} / ${fmtTime(S.info.duration)}`, W - 12, H - 12);
        }
    }

    loop = restingLoop(ts => {
        if (gone) return false;
        if (document.hidden || !cv.isConnected || cv.clientWidth === 0) return false;
        draw(ts);
        return true;
    });

    // ── dragging ──
    let drag = null;
    const local = e => { const r = cv.getBoundingClientRect(); return [e.clientX - r.left, e.clientY - r.top]; };
    function hit(x, y) {
        let best = null, bd = 1e9;
        for (const o of drawn()) {
            const sh = S.shown[o.id];
            if (!sh || sh.x == null) continue;
            const d = Math.hypot(sh.x - x, sh.y - y);
            if (d < Math.max(18, sh.r + 6) && d < bd) { bd = d; best = o.id; }
        }
        return best;
    }
    cv.addEventListener('pointerdown', e => {
        if (!S.scene) return;
        const [x, y] = local(e);
        const id = hit(x, y);
        if (!id) return;
        S.sel = id;
        drag = id;
        cv.setPointerCapture(e.pointerId);
        renderList(); renderEdit();
    });
    let syncT = 0;
    cv.addEventListener('pointermove', e => {
        if (!S.scene) return;
        const [x, y] = local(e);
        cv.style.cursor = drag ? 'grabbing' : hit(x, y) ? 'grab' : 'default';
        if (!drag) return;
        Object.assign(S.scene.objects[drag], fromXY(x, y));
        changed();
        if (performance.now() - syncT > 60) { syncT = performance.now(); syncEdit(); }
    });
    const endDrag = () => { if (drag) { drag = null; syncEdit(); } };
    cv.addEventListener('pointerup', endDrag);
    cv.addEventListener('pointercancel', endDrag);
    cv.addEventListener('dblclick', e => {
        const id = S.scene && hit(...local(e));
        if (!id) return;
        S.scene.objects[id].pan = 0;
        changed(); syncEdit();
    });
    cv.addEventListener('wheel', e => {
        const id = S.scene && hit(...local(e));
        if (!id) return;
        e.preventDefault();
        const p = S.scene.objects[id];
        const d = -Math.sign(e.deltaY) * 0.05;
        if (e.shiftKey && S.objs.stereo) p.image = clamp((p.image ?? 1) + d * 2, 0, 2);
        else p.width = clamp(p.width + d, 0, 1);
        if (S.sel !== id) { S.sel = id; renderList(); renderEdit(); } else syncEdit();
        changed();
    }, { passive: false });

    // ── the page's life ──
    view('idle');
    const followT = setInterval(() => {
        if (gone) return;
        follow();
        // the switch follows the track's memory (a row's menu, another window)
        const on = !!stageRecord(S.path)?.on;
        if (S.path && sw.checked !== on) { sw.checked = on; paintSwitch(); }
    }, 700);
    node.__after = () => { follow(); loop.wake(); };
    node.__refresh = () => { follow(); loop.wake(); };
    node.__leave = () => {
        gone = true;
        clearInterval(followT);
        clearTimeout(pollT);
        clearTimeout(sendT);
        clearTimeout(pendT);
        clearTimeout(pendOffT);
        // the last edits are kept (keep's own timer may still run: it holds its scene)
        loop.stop?.();
        document.removeEventListener('keydown', onKey);
        // the original and the mono check end with the page
        if ((S.ab || S.mono) && S.scene && S.info) {
            const params = engineParams(S.scene, S.info);
            invoke('soundstage_set', { path: S.path, params }).catch(() => {});
        }
    };
    return node;
}
