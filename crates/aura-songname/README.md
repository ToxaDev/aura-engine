# aura-songname

Any line of text to a song's artist and title, the junk taken off: a file
name, a pasted YouTube title, a Spotify or Shazam share text, a hand-typed
query, a tag full of site names. Not wired into the app yet: the host decides
where it goes (search, Discovery, the organizer, tag cleaning).

```rust
let p = aura_songname::parse("01. Баста - Сансара (feat. Скриптонит) | Премьера клипа [zaycev.net].mp3");
assert_eq!(p.artist.as_deref(), Some("Баста"));
assert_eq!(p.title, "Сансара");
assert_eq!(p.featuring, ["Скриптонит"]);
```

The rules are JavaScript: the interface's `desktop-app/src/rules/10-songname.js`,
run by `aura-rules` (an interface update changes them, no new build). This
crate is their Rust face; a whole list goes in one call (`parse_many`).

Three layers, each optional past the first:

1. `parse`: rules only, no network. Sites, bit rates,
   "Official Video", emoji, hashtags, track numbers, `_` and `.` for spaces,
   %20, typographic dashes; brackets sorted into junk / feat. / version
   ("Live", "Remix": another recording, kept in `version`) / remaster and
   year (same recording) / the title's own (kept); page-title shapes of
   Spotify, Shazam, Apple Music, Яндекс Музыка.
2. `parse_with(line, &Hints)`: the library's artists. "Pink Floyd Time"
   splits, "Time - Pink Floyd" turns round; `with_context` gives the folder's
   artist to a bare "01. Song.flac".
3. `resolve(line, &hints, &catalog, always)`: one search in a catalog the host
   plugs in (`Catalog` trait: MusicBrainz, Last.fm, the library); every
   reading (as read, halves swapped, all of the line) is scored against the
   results, and the canonical spelling replaces the rules' when it fits
   (score ≥ 0.72). The crate holds no HTTP client.

`Parsed.confidence` (0..1) says how sure the reading is; `needs_check()` is
under 0.6. `dropped` keeps what was thrown away.

Tests: `tests/corpus.tsv` (175 lines the rules were tuned on, 175/175) and
`tests/holdout.tsv` (70 lines written afterwards: 65/70 on the first run,
69/70 now). Try a line:

```
cargo run -p aura-songname --example songname -- "KAZKA — ПЛАКАЛА [OFFICIAL VIDEO]"
```

A small neural model (GLiNER via `ort`, already in aura-core) is left for
later: on these sets the rules leave too few lines for it to pay off.
