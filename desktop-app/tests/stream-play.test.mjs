import { test } from 'node:test';
import assert from 'node:assert/strict';
import { bytesPerSecond, readyToStream, watchStreams, parseGrowing, growingUrl, streamOnAir, growingOnAir, followStream, rowButton, playStream, stopStreamOf, playGrowingFrom, noteArrived, noteLost, arrivedUrl, neverOpened } from '../src/js/medialib/stream-play.js';
import { createFetchQueue } from '../src/js/medialib/fetch-queue.js';

test('a copy\'s bytes per second by its quality', () => {
    assert.equal(Math.round(bytesPerSecond('FLAC 16/44.1')), Math.round(16 * 44100 * 2 / 8 * 0.6));
    assert.equal(Math.round(bytesPerSecond('FLAC 24/96')), Math.round(24 * 96000 * 2 / 8 * 0.6));
    assert.equal(bytesPerSecond('MP3 320'), 40000);
    assert.equal(bytesPerSecond(''), bytesPerSecond('FLAC 16/44.1'));
});

test('it plays while it downloads only when the rest comes before the listening gets there', () => {
    const cd = 'FLAC 16/44.1';
    const size = 30e6;  // ~4.7 min of CD FLAC
    assert.equal(readyToStream({ size, pct: 0.01, speed: 2e6, quality: cd }), false, 'not enough in yet');
    assert.equal(readyToStream({ size, pct: 0.05, speed: 2e6, quality: cd }), true, 'fast: at once');
    assert.equal(readyToStream({ size, pct: 0.05, speed: 60e3, quality: cd }), false, 'slower than the music');
    assert.equal(readyToStream({ size, pct: 0.6, speed: 60e3, quality: cd }), true, 'slow, but most of it is in');
    assert.equal(readyToStream({ size, pct: 0.3, speed: 0, quality: cd }), false, 'queued or stalled');
    assert.equal(readyToStream({ size, pct: 1, speed: 2e6, quality: cd }), false, 'whole: the queue plays it');
});

const tick = () => new Promise(r => setImmediate(r));

test('the queue\'s track to play goes on the air while it grows, and is not played again once here', async () => {
    let finish;
    const source = {
        ready: () => true,
        get(offer, { onStart, onProgress }) {
            onStart('tr1');
            onProgress(0.1, { quality: 'FLAC 16/44.1', size: 30e6, speed: 3e6, state: 'InProgress' });
            return new Promise(r => { finish = r; });
        },
    };
    const played = [];
    const calls = [];
    const q = createFetchQueue({ source, store: { get: () => null, set() {} }, onPlay: (j, r) => played.push(r.path) });
    watchStreams(q, {
        invoke: async (cmd, a) => {
            calls.push([cmd, a]);
            if (cmd === 'courier_partial') return { path: 'C:/inc/peer/a.flac', url: 'aura-growing:30000000:C:/inc/peer/a.flac', bytes: 3e6, size: 30e6 };
            return null;
        },
    });
    const p = q.fetch({ track: { name: 'a', artist: 'A' }, play: true });
    await tick(); await tick();
    q.setPlay(q.list()[0].id, true);   // a change: the watcher looks
    await tick(); await tick();
    assert.deepEqual(calls.map(c => c[0]), ['courier_partial', 'player_status', 'player_radio']);
    assert.equal(calls[0][1].id, 'tr1');
    assert.equal(calls[2][1].url, 'aura-growing:30000000:C:/inc/peer/a.flac');
    finish({ path: 'D:/Music/A/a.flac' });
    await p;
    await tick();
    assert.deepEqual(played, [], 'it is on the air already');
});

test('a file whose bytes do not play in order waits to be whole', async () => {
    const source = {
        ready: () => true,
        get(offer, { onStart, onProgress }) {
            onStart('tr2');
            onProgress(0.2, { quality: 'AAC 256', size: 8e6, speed: 3e6, state: 'InProgress' });
            return new Promise(() => {});
        },
    };
    const calls = [];
    const q = createFetchQueue({ source, store: { get: () => null, set() {} } });
    watchStreams(q, { invoke: async (cmd) => { calls.push(cmd); return cmd === 'courier_partial' ? { path: 'C:/inc/p/a.m4a', url: 'aura-growing:8000000:C:/inc/p/a.m4a' } : null; } });
    q.fetch({ track: { name: 'b', artist: 'A' }, play: true });
    await tick(); await tick();
    q.setPlay(q.list()[0].id, true);
    await tick(); await tick();
    assert.deepEqual(calls, ['courier_partial']);
    assert.equal(q.list()[0].streamNo, true);
});

test('a file slskd keeps to itself plays once whole', async () => {
    const source = {
        ready: () => true,
        get(offer, { onStart, onProgress }) {
            onStart('tr3');
            onProgress(0.1, { quality: 'FLAC 16/44.1', size: 30e6, speed: 3e6, state: 'InProgress' });
            return new Promise(() => {});
        },
    };
    const calls = [];
    const q = createFetchQueue({ source, store: { get: () => null, set() {} } });
    watchStreams(q, { invoke: async (cmd) => { calls.push(cmd); return cmd === 'courier_partial' ? { path: 'C:/inc/p/a.flac', locked: true, bytes: 3e6, size: 30e6 } : null; } });
    q.fetch({ track: { name: 'c', artist: 'A' }, play: true });
    await tick(); await tick();
    q.setPlay(q.list()[0].id, true);
    await tick(); await tick();
    assert.deepEqual(calls, ['courier_partial']);
    assert.equal(q.list()[0].streamNo, true);
});

const WIN = 'C:\\Users\\A\\AppData\\Local\\AuraEngine\\courier\\slskd\\incomplete\\peer\\A - B.flac';

test('a growing file\'s address: size, an optional skip, a Windows path with its own colon', () => {
    assert.deepEqual(parseGrowing(`aura-growing:30000000:${WIN}`), { size: 30000000, skipMs: 0, path: WIN });
    assert.deepEqual(parseGrowing(`aura-growing:30000000:83250:${WIN}`), { size: 30000000, skipMs: 83250, path: WIN });
    assert.deepEqual(parseGrowing('aura-growing:9:/m/1:2.flac'), { size: 9, skipMs: 0, path: '/m/1:2.flac' });
    assert.equal(parseGrowing('http://x/y.flac'), null);
    assert.equal(parseGrowing('aura-growing:0:x.flac'), null);
    assert.equal(growingUrl(`aura-growing:30000000:${WIN}`, 83250.4), `aura-growing:30000000:83250:${WIN}`);
    assert.equal(growingUrl(`aura-growing:30000000:5000:${WIN}`, 0), `aura-growing:30000000:${WIN}`, 'from the start: the old address');
    assert.equal(growingUrl(`aura-growing:30000000:5000:${WIN}`, 12000), `aura-growing:30000000:12000:${WIN}`, 'a skip replaces the one before');
});

const air = (url, state, heardFrame = 441000, extra = {}) => ({ state, radio: { stopped: false, heardFrame, info: { url, rate: 44100 } }, ...extra });

test('the row\'s button follows this track\'s stream in the player\'s status', () => {
    const url = `aura-growing:30000000:${WIN}`;
    const j = { id: 1, state: 'running', play: true, streamed: true, streamPath: WIN };
    assert.equal(rowButton({ id: 1, state: 'running', play: false }, null), 'play', 'dim: download only');
    assert.equal(rowButton({ id: 1, state: 'waiting', play: true }, null), 'wait', 'lit: plays as soon as enough is in');
    let a = followStream(j, air(url, 'playing'));
    assert.deepEqual(a, { state: 'playing', posS: 10 });
    assert.equal(rowButton(j, a), 'pause');
    assert.equal(rowButton(j, followStream(j, air(url, 'paused', 441000 * 2))), 'resume');
    assert.equal(j.heardS, 20, 'where it is heard is kept');
    // Stopped (the bottom ■): ▶ plays on from there.
    a = followStream(j, { state: 'stopped', radio: { stopped: true, info: { url, rate: 44100 } } });
    assert.equal(a, null);
    assert.equal(rowButton(j, a), 'again');
    assert.equal(j.heardS, 20);
    // Another stream or a file on the air: this one is stopped too.
    assert.equal(rowButton(j, followStream(j, air('aura-growing:9:C:\\other.flac', 'playing'))), 'again');
    assert.equal(rowButton(j, followStream(j, { state: 'playing', radio: null })), 'again');
    // Played on with a skip: the second heard counts what was skipped.
    assert.deepEqual(followStream(j, air(`aura-growing:30000000:20000:${WIN}`, 'playing', 44100)), { state: 'playing', posS: 21 });
    // Played to its end: ▶ starts it again from the top.
    assert.equal(rowButton(j, followStream(j, { state: 'stopped', radioError: 'stopped', radio: { stopped: true, info: { url, rate: 44100 } } })), 'again');
    assert.equal(j.heardS, 0);
    // Whole now and still its stream on the air: the same button.
    const done = { ...j, state: 'done', path: 'D:\\Music\\A - B.flac' };
    assert.equal(rowButton(done, followStream(done, air(url, 'playing'))), 'pause');
    assert.equal(streamOnAir(air(url, 'playing'), WIN.toLowerCase()).state, 'playing', 'paths match as Windows does');
});

test('the row\'s ▶ after a Stop plays the stream on from where it stopped', async () => {
    const calls = [];
    const invoke = async (cmd, a) => {
        calls.push([cmd, a]);
        if (cmd === 'courier_partial') return { url: `aura-growing:30000000:${WIN}`, path: WIN };
    };
    const j = { id: 3, transfer: 'tr9', state: 'running', streamed: true, streamPath: WIN, heardS: 83.25 };
    assert.equal(await playStream(j, { invoke, skipS: j.heardS }), true);
    assert.deepEqual(calls[1], ['player_radio', { url: `aura-growing:30000000:83250:${WIN}` }]);
    assert.equal(j.streamed, true);
    // slskd keeps it to itself, or a file that plays only whole: nothing starts.
    const locked = { id: 4, transfer: 'x', state: 'running' };
    assert.equal(await playStream(locked, { invoke: async () => ({ locked: true }) }), false);
    assert.equal(locked.streamNo, true);
    assert.equal(await playStream({ id: 5, transfer: 'y' }, { invoke: async () => ({ url: 'aura-growing:9:C:\\a.m4a', path: 'C:\\a.m4a' }) }), false);
});

test('a cancelled download stops its stream, and only its own', async () => {
    const url = `aura-growing:30000000:${WIN}`;
    const j = { id: 1, state: 'cancelled', streamed: true, streamPath: WIN };
    const run = async (status, job = j) => {
        const calls = [];
        const invoke = async c => { calls.push(c); return c === 'player_status' ? status : null; };
        const stopped = await stopStreamOf(job, { invoke });
        return { stopped, calls };
    };
    assert.deepEqual(await run(air(url, 'playing')), { stopped: true, calls: ['player_status', 'player_stop'] });
    assert.equal((await run(air(url, 'paused'))).stopped, true, 'paused: stopped too');
    assert.deepEqual(await run(air('aura-growing:9:C:\\other.flac', 'playing')), { stopped: false, calls: ['player_status'] }, 'another stream plays on');
    assert.deepEqual(await run({ state: 'playing', radio: null }), { stopped: false, calls: ['player_status'] }, 'a file plays on');
    assert.deepEqual(await run(air(url, 'playing'), { id: 2, state: 'cancelled' }), { stopped: false, calls: [] }, 'never streamed: nothing asked');
});

test('a track playing as it downloads shows its own title, artist, album and cover in the player, not the file name', async () => {
    const { trackMeta } = await import('../src/js/medialib/stream-play.js');
    const { rememberGrowing, growingMeta, growingPathOf, radioLines } = await import('../src/js/radio.js');
    const meta = trackMeta({ name: 'Junk', artist: { name: 'The Beatles' }, album: 'McCartney', image: 'https://x/c.jpg' });
    assert.deepEqual(meta, { artist: 'The Beatles', title: 'Junk', album: 'McCartney', cover: 'https://x/c.jpg' });
    const path = 'C:\\Users\\A\\courier\\incomplete\\peer\\Junk.flac';
    assert.equal(growingPathOf(`aura-growing:123:${path}`), path);
    assert.equal(growingPathOf(`aura-growing:123:4500:${path}`), path);
    rememberGrowing(path, meta);
    const s = { state: 'playing', radio: { info: { url: `aura-growing:123:4500:${path.toUpperCase()}` } } };
    assert.equal(growingMeta(s).cover, 'https://x/c.jpg');
    const l = radioLines(s);
    assert.equal(l.title, 'Junk');
    assert.equal(l.station, 'The Beatles');
    assert.equal(l.album, 'McCartney');
    assert.equal(growingMeta({ radio: { info: { url: 'http://station/x' } } }), null);
});
test('half of a pressed track in: it plays whatever the speed of the moment', () => {
    const size = 30e6, q = 'FLAC 16/44.1';
    assert.equal(readyToStream({ size, pct: 0.5, speed: 1e3, quality: q }), true, 'slow sender');
    assert.equal(readyToStream({ size, pct: 0.8, speed: 0, quality: q }), true, 'no speed read this moment');
    assert.equal(readyToStream({ size, pct: 0.2, speed: 0, quality: q }), false, 'too little and no speed');
});

test('the seek bar\'s amplitude follows the growing file on the air', () => {
    const url = `aura-growing:30000000:20000:${WIN}`;
    assert.deepEqual(growingOnAir(air(url, 'playing', 44100)), { url, path: WIN, posS: 21 });
    assert.equal(growingOnAir(air('http://radio.example/stream', 'playing')), null, 'a station: none');
    assert.equal(growingOnAir({ state: 'playing', radio: null }), null);
    assert.equal(growingOnAir({ state: 'stopped', radioError: 'stopped', radio: { stopped: true, info: { url, rate: 44100 } } }), null, 'played to its end');
    assert.equal(growingOnAir(null), null);
});

// ── a seek while the file is between the two folders (Anton 21.12: the player hung) ──
function moving({ exists, status = { state: 'playing', radio: { info: { url: 'x' } } } }) {
    const calls = [], files = [];
    let n = 0;
    return {
        calls, files,
        status: s => { status = s; },
        opts: (onSleep = () => {}) => ({
            invoke: async (c, a) => { calls.push([c, a]); return c === 'player_paths_exist' ? [exists] : c === 'player_status' ? status : null; },
            playFile: async (p, at) => { files.push([p, at]); },
            sleep: async () => onSleep(++n), now: () => n * 250,
        }),
        radio: () => calls.filter(c => c[0] === 'player_radio').map(c => c[1].url),
    };
}

test('a seek in a file still landing starts its stream there, within what is in', async () => {
    const x = moving({ exists: true });
    assert.equal(await playGrowingFrom('aura-growing:900:C:\\in\\s1.flac', 100, { ...x.opts(), room: 40 }), true);
    assert.deepEqual(x.radio(), ['aura-growing:900:40000:C:\\in\\s1.flac']);
});

test('a seek while the file is taken into the library lets the sound go on, then plays the file there', async () => {
    const x = moving({ exists: false });
    const ok = await playGrowingFrom('aura-growing:900:C:\\in\\s2.flac', 100, x.opts(n => { if (n === 8) noteArrived('C:\\in\\s2.flac', 'E:\\M\\s2.flac'); }));
    assert.equal(ok, true);
    assert.deepEqual([x.radio(), x.files], [[], [['E:\\M\\s2.flac', 100]]]);
    // From then on at once.
    await playGrowingFrom('aura-growing:900:C:\\in\\s2.flac', 7, x.opts());
    assert.deepEqual(x.files[1], ['E:\\M\\s2.flac', 7]);
});

test('a later seek, a Stop, or no file at all: the waiting one gives up', async () => {
    const url = 'aura-growing:900:C:\\in\\s3.flac';
    const x = moving({ exists: false });
    let second;
    const first = await playGrowingFrom(url, 10, x.opts(n => {
        if (n === 2) second = playGrowingFrom(url, 20, x.opts(m => { if (m > 5) noteArrived('C:\\in\\s3.flac', 'E:\\M\\s3.flac'); }));
    }));
    assert.equal(first, false);
    assert.equal(await second, true);
    assert.deepEqual(x.files, [['E:\\M\\s3.flac', 20]], 'one start, the last one asked for');
    const y = moving({ exists: false });
    assert.equal(await playGrowingFrom('aura-growing:900:C:\\in\\s4.flac', 10, y.opts(() => y.status({ state: 'stopped' }))), false);
    const z = moving({ exists: false });
    assert.equal(await playGrowingFrom('aura-growing:900:C:\\in\\s5.flac', 10, z.opts()), false);
    assert.deepEqual([y.files, z.files], [[], []]);
});

test('a stream that never opened its file is known, with where it was to start', () => {
    const s = (connects, extra = {}) => ({ state: 'preparing', radio: { info: { url: `aura-growing:9:48909:${WIN}`, connects }, ...extra } });
    assert.equal(neverOpened(s(0), WIN), 48.909);
    assert.equal(neverOpened(s(1), WIN), null);
    assert.equal(neverOpened(s(0, { stopped: true }), WIN), null);
    assert.equal(neverOpened(s(0), 'C:\\other.flac'), null);
    assert.equal(rowButton({ streamed: true, streamPath: WIN, fileWait: true, state: 'running' }, null), 'wait');
});

// ── the copy that played is refused, another comes (Anton 01.01: the seek hung, the amplitude went) ──
async function switched(end) {
    const left = [], handed = [], played = [];
    let job;
    const source = {
        ready: () => true, cancel: async () => {},
        get: async (_, { onStart, onProgress }) => {
            onStart('tr1', { peer: 'p', path: 'x', size: 900 });
            Object.assign(job.now(), { streamed: true, streamPath: WIN });
            onProgress(0, { state: 'Switching' });
            job.now().play = false;   // its own stream plays: the next copy only downloads
            return end();
        },
    };
    const q = createFetchQueue({
        source, store: { get: () => null, set() {} },
        onLeft: (p, to) => left.push([p, to]), onHandOver: () => handed.push(1), onPlay: () => played.push(1),
    });
    job = { now: () => q.list()[0] };
    await q.fetch({ track: { name: 'a', artist: 'b' }, play: true }).catch(() => {});
    await new Promise(r => setTimeout(r, 5));
    return { left, handed, played };
}

test('a stream whose copy was refused is told of the copy that came instead', async () => {
    const r = await switched(() => ({ path: 'E:\\M\\a.flac' }));
    assert.deepEqual(r, { left: [[[WIN], 'E:\\M\\a.flac']], handed: [], played: [] });
});

test('…and that none came', async () => {
    const r = await switched(() => { throw new Error('no copy'); });
    assert.deepEqual(r.left, [[[WIN], null]]);
});

test('a seek in a stream whose every copy failed gives up at once', async () => {
    noteLost('C:\\in\\s9.flac');
    const x = moving({ exists: false });
    let naps = 0;
    assert.equal(await playGrowingFrom('aura-growing:900:C:\\in\\s9.flac', 10, x.opts(n => { naps = n; })), false);
    assert.equal(naps, 0);
});

test('a file that arrived is asked for as whole, even smaller than the copy that played', () => {
    noteArrived('C:\\in\\s10.flac', 'E:\\M\\s10.flac');
    assert.equal(arrivedUrl('aura-growing:900:5000:C:\\in\\s10.flac'), 'aura-growing:1:E:\\M\\s10.flac');
});
