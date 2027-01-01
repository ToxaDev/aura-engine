import test from 'node:test';
import assert from 'node:assert/strict';
import { isNotConnectedError, isMissing, missingVerdict } from '../src/js/device-missing.js';

const DAC = { id: 'AppleUSBAudioEngine:RME:ADI-2 DAC', name: 'ADI-2 DAC (52052597)' };
const GONE = 'RMEUSBDevice-192-73047261';
const MAC = `The output device is not connected (${GONE})`;

test('each system\'s own words for a device that is not there', () => {
    assert.ok(isNotConnectedError(MAC));
    assert.ok(isNotConnectedError('hw:CARD=DAC: the device is not connected'));
    assert.ok(isNotConnectedError('IAudioClient: 0x88890004 [AUDCLNT_E_DEVICE_INVALIDATED]'));
    assert.ok(!isNotConnectedError('The device is in use by Roon'));
    assert.ok(!isNotConnectedError(null));
});

test('the default is never missing, nor anything before the list is read', () => {
    assert.ok(isMissing(GONE, [DAC]));
    assert.ok(!isMissing(DAC.id, [DAC]));
    assert.ok(!isMissing('', [DAC]));
    assert.ok(!isMissing(GONE, []));
});

test('a missing device is named; once it is back or changed the line is empty', () => {
    assert.equal(missingVerdict(MAC, GONE, [DAC], null), 'missing');
    assert.equal(missingVerdict(MAC, DAC.id, [DAC], MAC), 'settled');
    assert.equal(missingVerdict(MAC, '', [DAC], MAC), 'settled');
    // Listed all along: the system's error stands.
    assert.equal(missingVerdict(MAC, DAC.id, [DAC], null), 'asis');
    assert.equal(missingVerdict('in use', GONE, [DAC], MAC), 'asis');
});
