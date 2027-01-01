// The Library queue's row is a grid (css/queue-rows.css): whatever is shown in
// it has its own column and row. One left without (EXT was) goes into a free
// cell, and under the note, into a third line, once the keys show under the
// cursor and take them all (Anton 01.01).
//
// Run with:  node --test "desktop-app/tests/**/*.test.mjs"

import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const src = rel => readFileSync(new URL('../src/' + rel, import.meta.url), 'utf8');
const rules = [...src('css/queue-rows.css').replace(/\/\*[\s\S]*?\*\//g, '').matchAll(/([^{}]+)\{([^{}]*)\}/g)]
    .map(m => [m[1].split(',').map(s => s.trim()), m[2]]);
const LIST = 'body.win-landscape #fileQueue ';
/// The last value of `prop` a rule gives the class `cls` itself.
const value = (cls, prop) => rules
    .filter(([sels]) => sels.some(s => s.startsWith(LIST) && s.split(' ').at(-1).split('.').includes(cls)))
    .map(([, body]) => body.match(new RegExp(`(?:^|;)\\s*${prop}:\\s*([^;]+)`))?.[1].trim())
    .filter(Boolean).at(-1);

test('every element of the row\'s head has a place of its own in the grid', () => {
    const js = src('js/dropzone.js');
    const head = js.slice(js.indexOf('<div class="fi-head">'), js.indexOf('<div class="badge-container">'));
    const row = js.slice(js.indexOf('function rowHtml('), js.indexOf('<div class="badge-container">'));
    const shown = new Set([...row.matchAll(/class="(pl-btn pl-[a-z-]+|pl-ext|file-item-[a-z]+)/g)]
        .map(m => m[1].split(' ').at(-1)).filter(c => c !== 'file-item-progress'));
    const keys = new Set(['pl-play', 'pl-disk-play', 'pl-conv']);   // .pl-btn gives them their row
    assert.ok(head.includes('pl-ext') && shown.has('pl-ext') && shown.has('pl-play') && shown.has('file-item-close'));
    // Not shown in this window: the file's name (the two lines stand for it), M.
    shown.delete('file-item-name'); shown.delete('pl-mem');
    for (const cls of [...shown, 'rm-qt-title', 'rm-qt-sub', 'rm-qm']) {
        assert.ok(value(cls, 'grid-column'), `.${cls} has no column`);
        assert.ok(value(keys.has(cls) ? 'pl-btn' : cls, 'grid-row'), `.${cls} has no row`);
    }
});

test('on the second line and among the keys no two share a column', () => {
    const line = ['file-item-icon', 'rm-qt-sub', 'pl-ext', 'rm-qm', 'pl-play', 'pl-conv', 'file-item-close'];
    const cols = line.map(c => value(c, 'grid-column'));
    assert.deepEqual(cols, ['1', '2', '3', '4', '5', '6', '7']);
    const fi = rules.filter(([s]) => s.includes(LIST + '.fi-head')).map(([, b]) => b.match(/grid-template-columns:\s*([^;]+)/)?.[1]).filter(Boolean).at(-1);
    assert.equal(fi.replace(/\([^)]*\)/g, '').split(/\s+/).length, 7, 'as many columns as things in the row');
    assert.equal(value('rm-qt-title', 'grid-column'), '2 / 5', 'the title over all of the second line');
});
