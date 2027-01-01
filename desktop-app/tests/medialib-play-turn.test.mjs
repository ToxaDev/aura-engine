import test from 'node:test';
import assert from 'node:assert/strict';
import { takeTurn, isTurn } from '../src/js/medialib/play-turn.js';

test('the press taken last is the only one still on its turn', () => {
    const a = takeTurn();
    assert.ok(isTurn(a));
    const b = takeTurn();
    assert.ok(!isTurn(a), 'an earlier press gives way');
    assert.ok(isTurn(b));
});
