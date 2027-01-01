// The first start's output: what it is comes before the rates it claims.
import test from 'node:test';
import assert from 'node:assert/strict';
import { bestOutput, fsFor } from '../src/js/first-output.js';

const ALL = [44100, 48000, 88200, 96000, 176400, 192000, 352800, 384000, 705600, 768000];
const upTo = max => ALL.filter(r => r <= max);
const out = (id, kind, max, o = {}) => ({ id, name: id, kind, rates: upTo(max), isDefault: false, label: '', maker: '', ...o });

const monitor = out('monitor', 'display', 192000);
const cable = out('cable', 'virtual', 768000);
const board = out('board', 'builtin', 192000);
const a100 = out('a100', 'usb', 192000);
const mojo = out('mojo', 'usb', 768000, { label: 'Chord Mojo 2' });

test('a known DAC wins, whatever the others claim and whichever is the default', () => {
    for (const def of ['monitor', 'cable', 'board', 'a100']) {
        const outs = [cable, monitor, board, a100, mojo].map(o => ({ ...o, isDefault: o.id === def }));
        assert.equal(bestOutput(outs).id, 'mojo', def);
    }
    assert.equal(bestOutput([{ ...out('big', 'usb', 768000), isDefault: true }, { ...mojo, rates: upTo(192000) }]).id, 'mojo');
});

test('another USB output wins over the board, the monitor and a cable', () => {
    assert.equal(bestOutput([cable, { ...monitor, isDefault: true }, board, a100]).id, 'a100');
    assert.equal(bestOutput([{ ...board, isDefault: true }, a100]).id, 'a100');
});

test('a USB headset, or one that takes less than the default, does not win', () => {
    const headset = out('headset', 'usb', 48000);
    assert.equal(bestOutput([{ ...board, isDefault: true }, headset]).id, 'board');
    assert.equal(bestOutput([{ ...board, isDefault: true }, out('small', 'usb', 96000)]).id, 'board');
    assert.equal(bestOutput([{ ...board, isDefault: true }, out('busy', 'usb', 0)]).id, 'board');
});

test('a monitor, Bluetooth or a cable is never moved to, and stays when it is the default and nothing is better', () => {
    const bt = out('bt', 'bluetooth', 48000, { maker: 'Sony' });
    assert.equal(bestOutput([{ ...board, isDefault: true, rates: upTo(48000) }, monitor, cable, bt]).id, 'board');
    assert.equal(bestOutput([{ ...monitor, isDefault: true }, board, cable]).id, 'monitor');
    assert.equal(bestOutput([monitor, cable]), null);
    assert.equal(bestOutput([]), null);
});

test('among equals the highest rate, then the default', () => {
    const b = { ...a100, id: 'b', isDefault: true };
    assert.equal(bestOutput([a100, b]).id, 'b');
    assert.equal(bestOutput([{ ...a100, isDefault: true }, out('c', 'usb', 384000)]).id, 'c');
});

test('the FS is the highest the output takes, ×16 at most; unknown rates leave it', () => {
    assert.equal(fsFor(out('x', 'usb', 192000)), 4);
    assert.equal(fsFor(out('x', 'usb', 384000)), 8);
    assert.equal(fsFor(mojo), 16);
    assert.equal(fsFor({ rates: [...ALL, 1411200, 1536000] }), 16);
    assert.equal(fsFor({ rates: [44100, 48000, 96000] }), 2);
    assert.equal(fsFor({ rates: [48000] }), 2);
    assert.equal(fsFor({ rates: [] }), 0);
    assert.equal(fsFor(null), 0);
});
