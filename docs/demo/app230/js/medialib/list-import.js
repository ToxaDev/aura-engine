// A list of tracks from elsewhere into the download queue (Anton 12.12):
// a Spotify playlist's or album's link pasted in Discovery's search. Its
// public embed page names the tracks (up to 100); those not in the library
// and not queued yet go to the downloads, as a playlist's missing rows do.

/// The playlist or album a Spotify link names: { kind, id }, or null.
export function spotifyRef(text) {
    const m = String(text || '').trim().match(/^(?:https?:\/\/)?open\.spotify\.com\/(?:intl-[a-z-]+\/)?(?:embed\/)?(playlist|album)\/([A-Za-z0-9]{10,40})/i)
        || String(text || '').trim().match(/^spotify:(playlist|album):([A-Za-z0-9]{10,40})$/i);
    return m ? { kind: m[1].toLowerCase(), id: m[2] } : null;
}

/// The tracks an embed page names: [{ name, artist, artists }], and its title.
export function embedTracks(html) {
    const m = String(html || '').match(/<script[^>]*id="__NEXT_DATA__"[^>]*>([\s\S]*?)<\/script>/);
    if (!m) return null;
    let e;
    try { e = JSON.parse(m[1])?.props?.pageProps?.state?.data?.entity; } catch (_) { return null; }
    if (!e?.trackList) return null;
    const tracks = e.trackList.map(t => {
        const artists = String(t.subtitle || '').split(/,\s*/).map(s => s.replace(/ /g, ' ').trim()).filter(Boolean);
        return { name: String(t.title || '').trim(), artist: artists[0] || '', artists };
    }).filter(t => t.name && t.artist);
    return { title: e.name || e.title || '', tracks };
}

/// Reads the link's list through the app (its gate lets only these pages through).
export async function spotifyTracks(ref, invoke) {
    const url = `https://open.spotify.com/embed/${ref.kind}/${ref.id}`;
    const a = await invoke('brainz_fetch', { ask: { method: 'GET', url, body: null, ttl: 0 } });
    if (!a?.status || a.status < 200 || a.status >= 300) throw new Error(`Spotify: HTTP ${a?.status || 'unreachable'}`);
    const got = embedTracks(a.body);
    if (!got) throw new Error('Spotify: no list of tracks on its page');
    return got;
}

/// Where a row of the list waits for its file: a path no file has, named
/// "Artist - Title", that the download points to the real file once it is
/// here (the queue's onArrived, as a playlist's restored row).
/// Under the music folder (a local path: a share's name would be looked for
/// on the network each time the row is checked).
export const placeholderPath = (list, t, root = 'C:\\') =>
    `${String(root).replace(/[\\/]+$/, '')}\\.aura-list\\${clean(list)}\\${clean(t.artist)} - ${clean(t.name)}.flac`;
const clean = s => String(s || '').replace(/[\\/:*?"<>|]+/g, ' ').replace(/\s+/g, ' ').trim();

/// The whole list as a playlist's rows, in its order (Anton 12.12: those in
/// the library too): a track `have(t)` finds is its file; any other is a
/// waiting row, downloaded unless queued already. { paths, added, had, queued }.
export async function listRows(tracks, { list, queue, have, root }) {
    let had = 0, queued = 0;
    const paths = [], items = [];
    for (const t of tracks) {
        let hit = null;
        try { hit = await have(t); } catch (_) {}
        if (hit?.path) { had++; paths.push(hit.path); continue; }
        const path = placeholderPath(list, t, root);
        paths.push(path);
        const job = queue.find?.(t);
        if (job && job.state !== 'done' && job.state !== 'failed') {
            queued++;
            // Queued before as a bare track: its file now fills this row too.
            if (!job.origin?.path) job.origin = { kind: 'restore', path };
            continue;
        }
        items.push({ track: { name: t.name, artist: t.artist }, origin: { kind: 'restore', path } });
    }
    const added = items.length ? queue.add(items) : 0;
    return { paths, added, had, queued };
}
