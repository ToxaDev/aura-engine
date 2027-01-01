// The chosen output device that is not there: told by its name, not by the
// id the system keeps for it, with the way to another one (GitHub #11: the
// listener's Babyface was unplugged and its DAC was not the one chosen; the
// line said "RMEUSBDevice-192-…" and nothing led to the device list).

/// Whether `error`, as the backend says it, is that the device is not there:
/// CoreAudio's and ALSA's own words, WASAPI's AUDCLNT_E_DEVICE_INVALIDATED.
export function isNotConnectedError(error) {
    return /device is not connected|0x88890004/i.test(String(error || ''));
}

/// The chosen device (`id`) is not among the listed ones. The system default
/// ('') never is missing, and nothing is before the list was read.
export function isMissing(id, listed) {
    return !!id && !!listed?.length && !listed.some(d => d.id === id);
}

/// What the status line says of `error`: 'missing' (name the device, lead to
/// the list), 'settled' (said of a device that was missing and is back, or
/// was changed for another: nothing to say any more) or 'asis'. `said` is the
/// error last told as 'missing'.
export function missingVerdict(error, id, listed, said) {
    if (!isNotConnectedError(error)) return 'asis';
    if (isMissing(id, listed)) return 'missing';
    return error === said ? 'settled' : 'asis';
}
