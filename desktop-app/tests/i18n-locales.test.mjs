// Every language the picker offers has a full dictionary: every key of
// English (a plural in each of its language's forms), the same {{values}}.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { AVAILABLE } from '../src/locales/index.js';
import { LANGUAGES } from '../src/js/i18n.js';
import EN from '../src/locales/en.js';

const PLURAL = /_(zero|one|two|few|many|other)$/;
const vars = s => [...String(s).matchAll(/\{\{\s*(\w+)\s*\}\}/g)].map(m => m[1]).sort().join(',');

// English's keys: plain ones, and plural groups by their base.
const plain = Object.keys(EN).filter(k => !PLURAL.test(k));
const groups = new Map();
for (const k of Object.keys(EN)) {
    if (!PLURAL.test(k)) continue;
    const base = k.replace(PLURAL, '');
    if (!groups.has(base)) groups.set(base, new Set());
    groups.get(base).add(vars(EN[k]).split(',').filter(v => v !== 'count').join(','));
}

test('the picker lists exactly the languages there are dictionaries for', () => {
    assert.deepEqual([...LANGUAGES.map(l => l[0])].sort(), [...AVAILABLE].sort());
    assert.equal(AVAILABLE.length, 18);
    for (const gone of ['ar', 'he', 'hi', 'id', 'vi', 'th', 'zh-Hant']) assert.ok(!AVAILABLE.includes(gone), gone);
});

for (const code of AVAILABLE.filter(c => c !== 'en')) {
    test(`${code}: every English key, its values, its plural forms`, async () => {
        const D = (await import(`../src/locales/${code}.js`)).default;
        const problems = [];
        for (const k of plain) {
            if (typeof D[k] !== 'string' || !D[k].length) problems.push(`missing ${k}`);
            else if (vars(D[k]) !== vars(EN[k])) problems.push(`values of ${k}: ${vars(D[k])} ≠ ${vars(EN[k])}`);
        }
        const cats = new Intl.PluralRules(code).resolvedOptions().pluralCategories;
        for (const [base, envars] of groups) {
            const want = [...envars][0];
            for (const c of cats) {
                const k = `${base}_${c}`;
                // 'many' may fall back to 'other' (i18n.js does so).
                if (typeof D[k] !== 'string') { if (c !== 'many') problems.push(`missing ${k}`); continue; }
                const v = vars(D[k]).split(',').filter(x => x && x !== 'count').join(',');
                if (v !== want) problems.push(`values of ${k}: ${v} ≠ ${want}`);
            }
        }
        for (const k of Object.keys(D)) {
            const base = k.replace(PLURAL, '');
            if (!(k in EN) && !groups.has(base)) problems.push(`extra ${k}`);
        }
        assert.deepEqual(problems.slice(0, 20), [], `${problems.length} problems`);
    });
}
