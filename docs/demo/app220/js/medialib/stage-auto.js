// ══════════════════════════════════════════════════════════════════════
// Soundstage's plain logic, with no page and no backend: an object's
// defaults, the styles, the automatic placement from the objects' measures
// (the engine's `features::analyse`), the drum group spread over its pieces,
// and the parameters as the engine takes them. The page (soundstage.js) and
// the tests use it.
//
// Automatic placement, in short:
//   1. An object quieter than −30 dB under the mix, or sounding less than 5 %
//      of the time, is all but empty: parked at the back, it changes nothing.
//   2. Anchors stay in the middle, as mixers have put them since the 70s: the
//      voice (near), the bass (dry, no width), the drums (a step back, a little
//      wide; their pieces where a kit stands, when the group is opened).
//   3. Guitar, piano and the other parts take sides: every split into left
//      and right is tried and scored (two parts on one side cost their
//      spectral overlap × their loudness, the image leaning costs its
//      imbalance squared).
//   4. How far out: the more a part overlaps the voice, the further; a part
//      carrying most of the mix moves less.
//   5. Depth: sustained, soft-edged sound goes back, transient sound comes
//      forward. Width for sustained and bright parts; none for the bass.
//   6. The room and the echo from the tempo: a slower song gets a longer room;
//      the echo is a dotted eighth, on the voice and a guitar only, quiet.
// ══════════════════════════════════════════════════════════════════════

export const STYLES = {
    asis:    { label: 'As recorded', short: 'As recorded', tip: 'Every instrument where the record has it: the record as it is, until something is moved',              panScale: 0,    depthScale: 0,   room: 1,    itd: 1,   delay: 0 },
    modern:  { label: 'Modern mix', short: 'Modern', tip: 'The voice near and in the middle, the band on both sides, a room behind',               panScale: 1.0,  depthScale: 1.0, room: 1.0,  itd: 1.0, delay: 1.0 },
    vintage: { label: 'Early stereo (hard sides)', short: 'Early stereo', tip: 'As the first stereo records: parts thrown hard to the sides, little depth', panScale: 1.45, depthScale: 0.6, room: 1.25, itd: 0.3, delay: 0.3 },
    live:    { label: 'Live stage / jazz', short: 'Live', tip: 'A band on a stage: more depth and room, no echo',        panScale: 0.8,  depthScale: 1.5, room: 1.35, itd: 1.0, delay: 0 },
    gentle:  { label: 'Gentle (air only)', short: 'Gentle', tip: 'Nearly as recorded: a little width and air only',        panScale: 0.45, depthScale: 0.7, room: 0.8,  itd: 1.0, delay: 0.5 },
};

export const COLORS = {
    vocals: '#fbbf24', drums: '#fb7185', bass: '#818cf8', guitar: '#4ade80', piano: '#c084fc', other: '#22d3ee', rest: '#94a3b8',
    kick: '#f87171', snare: '#fb923c', toms: '#f472b6', hh: '#fde047', ride: '#facc15', crash: '#fcd34d', drums_rest: '#fda4af',
};

export const KIT = ['kick', 'snare', 'toms', 'hh', 'ride', 'crash', 'drums_rest'];

/// Where a kit's pieces stand against the group (the audience's view).
const KIT_PLACE = {
    kick: { pan: 0, depth: 0.02, width: 0 },
    snare: { pan: 0.06, depth: 0, width: 0.08 },
    toms: { pan: 0, depth: 0.03, width: 0.6 },
    hh: { pan: -0.34, depth: 0, width: 0.06 },
    ride: { pan: 0.44, depth: 0.04, width: 0.18 },
    crash: { pan: -0.24, depth: 0.05, width: 0.45 },
    drums_rest: { pan: 0, depth: 0.02, width: 0.3 },
};

export const clamp = (x, lo, hi) => Math.max(lo, Math.min(hi, x));

/// An object as the record has it: where it stood (a stereo record's), near, dry.
export function defaultObj(origin = 0) {
    return { pan: origin || 0, depth: 0, width: 0, reverb: 0, delay: 0, level: 0, lowcut: 0, itd: 1, image: 1, mute: false, solo: false };
}

export function defaultGlobal() {
    return {
        roomDecay: 1.8, roomPredelay: 22, roomDamp: 0.5, roomLevel: 0.9,
        delayMs: 330, delayFb: 0.25, delayLevel: 0.8, master: 0, depthAmount: 1, bypass: false, monoCheck: false,
    };
}

/// The page's objects from the engine's measures: { list, byId, kit, stereo }.
/// `list` in the engine's order, the group (when the kit came) before its pieces.
export function objectsOf(info) {
    const objs = info?.objects || [];
    const byId = {};
    for (const o of objs) byId[o.id] = o;
    const kit = objs.some(o => o.group === 'drums');
    const list = [];
    for (const o of objs) {
        if (o.group === 'drums') continue;
        if (o.isGroup) continue;
        if (o.id === 'vocals') { list.push(o); if (kit && byId.drums) { list.push(byId.drums); for (const p of objs) if (p.group === 'drums') list.push(p); } continue; }
        list.push(o);
    }
    // no vocals line at all (should not happen): the group still shows
    if (kit && byId.drums && !list.includes(byId.drums)) { list.push(byId.drums); for (const p of objs) if (p.group === 'drums') list.push(p); }
    return { list, byId, kit, stereo: !!info?.stereo };
}

const present = f => !!f && f.rmsDb > -30 && f.active > 0.05;

function overlap(a, b) {
    let s = 0, t = 0;
    for (let i = 0; i < Math.min(a?.length || 0, b?.length || 0); i++) { s += Math.min(a[i], b[i]); t += a[i]; }
    return t > 0 ? s / t : 0;
}

/// The scene a style gives: { objects: { id: params }, global, why: { id: text } }.
/// `seed` odd: the picture mirrored.
export function autoPlace(info, styleKey = 'modern', seed = 0) {
    const st = STYLES[styleKey] || STYLES.modern;
    const { list, byId, kit, stereo } = objectsOf(info);
    const origin = id => (stereo ? byId[id]?.pan || 0 : 0);
    const objects = {}, why = {};
    for (const o of list) objects[o.id] = defaultObj(origin(o.id));
    const g = defaultGlobal();
    const bpm = info?.bpm;
    const beat = bpm ? 60 / bpm : 0.6;
    g.roomDecay = clamp((1.2 + beat * 1.2) * st.room, 0.8, 3.5);
    g.roomPredelay = clamp(beat * 1000 / 32, 12, 40);
    g.delayMs = Math.round(beat * 750);
    g.delayFb = 0.22;
    if (styleKey === 'asis') {
        for (const o of list) why[o.id] = stereo ? 'where the record has it, with its own image' : 'in the middle, as the mono record has it';
        return { objects, global: g, why };
    }
    const main = list.filter(o => o.group !== 'drums');
    const ids = main.map(o => o.id);
    const there = {};
    for (const id of ids) there[id] = present(byId[id]);
    const energy = id => Math.pow(10, (byId[id]?.rmsDb ?? -90) / 10);
    const totalE = ids.filter(id => there[id]).reduce((a, id) => a + energy(id), 0) || 1;
    const share = id => energy(id) / totalE;
    const tr = ids.filter(id => there[id]).map(id => byId[id].transient);
    const tMin = Math.min(...tr), tMax = Math.max(...tr);
    const tNorm = id => (tMax > tMin ? (byId[id].transient - tMin) / (tMax - tMin) : 0.5);
    const set = (id, p) => Object.assign(objects[id], p);

    // 1. all but empty: parked at the back edge
    let park = 0;
    for (const id of ids) {
        if (there[id] || id === 'rest') continue;
        set(id, { pan: -0.8 + 0.32 * park++, depth: 0.97, width: 0, itd: 0, image: 0 });
        why[id] = `all but empty (${Math.round(byId[id].rmsDb)} dB to the mix): parked at the back, it changes nothing`;
    }
    // what the network gave to no source: the middle, a little back and open
    if (objects.rest) {
        set('rest', { pan: 0, depth: 0.62 * st.depthScale, width: 0.25, reverb: 0.05 });
        why.rest = 'what went to no instrument: in the middle and back, so the objects still add up to the whole record';
    }
    // 2. anchors
    if (there.vocals) {
        set('vocals', { pan: 0, depth: 0.12 * st.depthScale, width: 0.06, reverb: 0.14, delay: 0.09 * st.delay, lowcut: 90, image: 0.6 });
        why.vocals = 'the middle, nearest of all: the lead voice; a little room and a quiet dotted-eighth echo';
    }
    if (there.bass) {
        set('bass', { pan: 0, depth: 0.22 * st.depthScale, width: 0, reverb: 0, delay: 0, itd: 0, image: 0 });
        why.bass = 'the middle, dry, no width: the low end stays tight and safe in mono';
    }
    if (there.drums) {
        set('drums', { pan: 0, depth: 0.42 * st.depthScale, width: 0.32, reverb: 0.06, delay: 0 });
        why.drums = kit ? 'a step behind the voice; open the group to place the kick, the snare and the cymbals one by one'
            : 'the middle, a step behind the voice; a little width so the cymbals open up';
    }
    // 3. sides for the rest
    const mov = ['guitar', 'piano', 'other'].filter(id => there[id]);
    const vocB = there.vocals ? byId.vocals.bands : null;
    let best = null;
    const n = mov.length;
    for (let m = 0; m < (1 << n); m++) {
        const side = mov.map((_, i) => ((m >> i) & 1 ? 1 : -1));
        if (n > 0 && side[0] !== -1) continue;
        let cost = 0, lean = 0;
        for (let i = 0; i < n; i++) {
            lean += side[i] * share(mov[i]);
            for (let j = i + 1; j < n; j++) if (side[i] === side[j]) cost += overlap(byId[mov[i]].bands, byId[mov[j]].bands) * Math.sqrt(share(mov[i]) * share(mov[j]));
        }
        cost += 1.5 * lean * lean;
        if (!best || cost < best.cost - 1e-9) best = { side, cost };
    }
    const flip = seed % 2 ? -1 : 1;
    if (n === 1) {
        const id = mov[0];
        set(id, { pan: flip * 0.18 * st.panScale, depth: clamp((0.38 + 0.25 * (1 - tNorm(id))) * st.depthScale, 0, 1), width: 0.55, reverb: 0.1, delay: 0 });
        why[id] = `the one part besides the anchors (${Math.round(share(id) * 100)} % of the energy): near the middle, opened by width so the stage does not lean`;
    } else if (n > 1) {
        mov.forEach((id, i) => {
            const f = byId[id];
            const vo = vocB ? overlap(f.bands, vocB) : 0.3;
            let mag = 0.42 + 0.38 * vo;
            if (share(id) > 0.35) mag -= 0.15;
            mag = clamp(mag * st.panScale, 0.15, 0.95);
            const depth = clamp((0.28 + 0.32 * (1 - tNorm(id)) + 0.12 * f.active) * st.depthScale, 0.05, 0.95);
            const width = clamp(0.15 + 0.35 * (1 - tNorm(id)) + (f.centroid > 1500 ? 0.1 : 0), 0, 0.7);
            set(id, { pan: flip * best.side[i] * mag, depth, width, reverb: 0.08, delay: id === 'guitar' ? 0.06 * st.delay : 0 });
            why[id] = `${flip * best.side[i] < 0 ? 'left' : 'right'} ${Math.round(mag * 100)} %: ${Math.round(vo * 100)} % overlap with the voice; `
                + (tNorm(id) < 0.4 ? 'sustained sound — further back and wider' : 'attacking sound — nearer');
        });
        const lean = mov.reduce((a, id) => a + objects[id].pan * share(id), 0);
        const w = mov.reduce((a, id) => a + share(id), 0) || 1;
        for (const id of mov) objects[id].pan = clamp(objects[id].pan - lean / w * 0.8, -1, 1);
    }
    for (const id of ids) objects[id].itd *= st.itd;
    // the kit's pieces, where a kit stands, behind the group's place
    if (kit && objects.drums) placeKit(objects, info, st.panScale);
    for (const o of list) if (o.group === 'drums' && !why[o.id]) why[o.id] = 'where a kit stands, seen from the audience';
    return { objects, global: g, why };
}

/// The pieces placed round the group's place (opening the group).
export function placeKit(objects, info, spread = 1) {
    const g = objects.drums;
    if (!g) return;
    for (const id of KIT) {
        if (!objects[id]) continue;
        const k = KIT_PLACE[id] || { pan: 0, depth: 0, width: 0 };
        Object.assign(objects[id], {
            pan: clamp(g.pan + k.pan * clamp(spread || 1, 0.4, 1.4), -1, 1),
            depth: clamp(g.depth + k.depth, 0, 1),
            width: clamp(Math.max(g.width * 0.6, k.width), 0, 1),
            reverb: g.reverb, delay: g.delay, level: g.level, lowcut: id === 'kick' ? 0 : g.lowcut,
            itd: g.itd, image: g.image, mute: g.mute, solo: g.solo,
        });
    }
}

/// The parameters as the engine takes them: every object it has, the drum
/// group spread over its pieces while it is closed (the pieces moved as one,
/// each from where the record had it).
export function engineParams(scene, info) {
    const { list, byId, kit, stereo } = objectsOf(info);
    const objects = [];
    const origin = id => (stereo ? byId[id]?.pan || 0 : 0);
    const g = scene.objects?.drums;
    for (const o of list) {
        if (kit && o.id === 'drums') continue;
        let p = scene.objects?.[o.id] || defaultObj(origin(o.id));
        if (kit && o.group === 'drums' && !scene.drumsOpen && g) {
            p = { ...g, pan: clamp(origin(o.id) + (g.pan - origin('drums')), -1, 1) };
        }
        objects.push({ id: o.id, ...p });
    }
    return { objects, global: { ...defaultGlobal(), ...(scene.global || {}) } };
}
