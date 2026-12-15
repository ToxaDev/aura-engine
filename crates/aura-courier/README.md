# Aura Courier (`aura-courier`)

Finds a track on the Soulseek network, picks the copy with the best sound that
a peer will send now, and starts its download. The Soulseek client is
[slskd](https://github.com/slskd/slskd), a server driven over its REST API;
this crate is its client, pure Rust, so it builds for Windows, Linux, macOS and
iOS alike.

```rust
let fetcher = TrackFetcher::new(FetchConfig::new("http://localhost:5030").with_api_key(key))?;
match fetcher.fetch("Daft Punk - Get Lucky").await? {
    FetchOutcome::Started(dl) => { /* dl.quality, dl.file_name(); fetcher.status(&dl) / fetcher.wait(&dl, …) */ }
    FetchOutcome::NotFound => { /* nobody has it */ }
    FetchOutcome::Unavailable { found } => { /* copies exist, every peer tried was offline or refused */ }
}
```

## How a copy is chosen

1. Every word of the query must be somewhere in the file's path (artist in a
   folder name counts). Remixes, live, karaoke and other versions go behind
   unless the query asks for them. Locked files, non-audio files and files
   shorter than 30 s are left out.
2. Class first: hi-res lossless (above 16 bit or 48 kHz, DSD) › lossless ›
   lossy at 256 kbps and up › the rest (`QualityPolicy` can require lossless,
   set a lossy floor, turn DSD off, or rank hi-res with CD lossless).
3. Inside a class, a peer with a free upload slot beats a slightly better file
   behind a queue; then bit depth and rate (or bitrate), how closely the file
   name matches, the shorter queue, the faster peer.
4. `fetch` queues the best copy; a peer that is offline or refuses is skipped
   and the next peer is asked (`max_attempts`, 5 by default).

## slskd run by the module (Windows, Linux, macOS)

`local::LocalSlskd` starts slskd as a child process on 127.0.0.1 and keeps
the module's settings in `<data>/aura-courier.json`: the Soulseek account, the
shared folders, the downloads folder, its own API key.

`install::install_slskd` installs the Aura Engine build of slskd
([ToxaDev/slskd](https://github.com/ToxaDev/slskd), branch `aura`; version and
SHA-256 pinned in `install.rs`): the official release with a downloading file
left readable by other programs, so the player can play it as it grows. Where
there is no build of ours (win-arm64, linux-arm) it installs the latest
official release. An installed official slskd gives way to ours
(`install::wants_aura`).

Soulseek has no separate sign-up: the first login with a free name creates
the account; a taken name with another password is refused.

```rust
let bin = install::find_installed(&bin_dir).unwrap_or(install::install_slskd(&bin_dir).await?);
let local = LocalSlskd::open(data_dir, bin)?;
let fetcher = match local.start().await {          // logs in with the saved account
    Err(SignInError::NoAccount) => local.sign_in(&name, &password).await?, // first run: registers / logs in, saved on success
    other => other?,
};
local.set_shared_dirs(vec![music_dir]).await?;     // remembered; slskd restarts and indexes them
```

Nothing is searched or downloaded until slskd is logged in: `fetch` answers
`FetchError::NotLoggedIn`. `sign_in` answers `SignInError::Rejected` for a
taken name with a wrong password.

## slskd elsewhere (a phone, or a slskd of your own)

slskd does not run on iOS: there the module talks to the slskd on a desktop
or home server. Give that slskd an API key with role `readwrite` in `slskd.yml`:

```yaml
web:
  authentication:
    api_keys:
      aura:
        key: <16+ random characters>
        role: readwrite
```

(or use its web login: `FetchConfig::with_login`). Files land in slskd's
downloads folder, by default `<downloads>/<the peer's folder>/<file>`
(`Download::expected_relative_path`).

## Try it

```text
set SLSKD_URL=http://localhost:5030
set SLSKD_API_KEY=<key>
cargo run --profile fast -p aura-courier --example fetch -- "Daft Punk - Get Lucky"
cargo run --profile fast -p aura-courier --example fetch -- --list "Daft Punk - Get Lucky"
```

The whole local flow (downloads slskd, asks for the account on the first run):

```text
cargo run --profile fast -p aura-courier --example local -- --data D:\aura-courier-test --share D:\Music "Daft Punk - Get Lucky"
```

Tests (no network; a stand-in slskd): `cargo test --profile fast -p aura-courier`.
