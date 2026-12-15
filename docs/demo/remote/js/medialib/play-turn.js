// Whose turn it is to start playing (Anton 11.12): each press on a Play in the
// library or Discovery takes a new turn; a start still on its way (its row not
// yet ready, its stream not yet opened) gives up once a later press has taken
// one, so the track heard is always the one pressed last, never an earlier
// one that happened to get ready after it.

let turn = 0;

/// A new turn for a press on Play; returns its number.
export function takeTurn() {
    return ++turn;
}

/// Whether the press of turn `t` is still the latest.
export function isTurn(t) {
    return t === turn;
}
