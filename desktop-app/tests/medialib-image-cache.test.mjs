import test from 'node:test';
import assert from 'node:assert/strict';

test('a cover is fetched once and then shown from memory at once; a failure gives the plain address', async () => {
    let asked = 0;
    const saved = globalThis.fetch;
    globalThis.fetch = async url => {
        asked++;
        if (url.includes('bad')) throw new TypeError('offline');
        return { ok: true, blob: async () => new Blob([new Uint8Array([1, 2, 3])], { type: 'image/jpeg' }) };
    };
    try {
        const { coverSrc, coverNow } = await import('../src/js/medialib/image-cache.js');
        const url = 'https://coverartarchive.org/release/x/front-250';
        assert.equal(coverNow(url), '');
        const [a, b] = await Promise.all([coverSrc(url), coverSrc(url)]);
        assert.match(a, /^blob:/);
        assert.equal(a, b);
        assert.equal(coverNow(url), a);
        assert.equal(await coverSrc(url), a);
        assert.equal(asked, 1);
        assert.equal(await coverSrc('https://x/bad.jpg'), 'https://x/bad.jpg');
        assert.equal(await coverSrc('asset://local.jpg'), 'asset://local.jpg');
    } finally { globalThis.fetch = saved; }
});
