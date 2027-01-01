<div align="center">

<img src="docs/media/aura-icon.png" width="112" alt="AuraEngine icon"/>

# AuraEngine

**A free, no-compromise audiophile music player and FIR upsampler for Windows, Linux and macOS.**<br/>
**New in 2.0 — [Aura Streamer](#aura-streamer):** the same engine on the computer next to your DAC, played from your phone.<br/>
**And [Cue Consistency](#cue-consistency--a-real-place-for-every-panned-source):** a panned mix gets the time and head-shadow cues of a real place.

**[Website](https://aura-engine.app/)** &nbsp;·&nbsp; **[Documentation](https://aura-engine.app/docs.html)** &nbsp;·&nbsp; **[Aura Streamer](https://aura-engine.app/streamer.html)** &nbsp;·&nbsp; **[Web converter](https://huggingface.co/spaces/toxadev/aura-engine-audio-upscaler)**

<a href="#aura-streamer"><img src="docs/media/readme-showcase.webp" width="100%" alt="Aura Engine 2.0: the desktop app with its DSP rack, player and list; Aura Streamer's web remote on a tablet with the library and the queue; and the same remote on a phone"/></a>

Auto: a FIR filter made for each track, exactly as long as it needs, nothing to download · multistage and silence-skipping — a fraction of the CPU, bit for bit · output to 1.536 MHz · DSD64/128/256 output over DoP, native DSD up to DSD1024 through the DAC's ASIO driver, and DSF/DFF playback
· Hybrid-Phase transient engine · runs on an ordinary CPU, no graphics card needed — optional GPU convolution in double-single precision · true-peak protection · bit-perfect output verification
· real-time playback, internet radio and an ASIO input through the same chain

**Bit-perfect output:** WASAPI exclusive (Windows) · ALSA `hw:` (Linux) · CoreAudio exclusive / hog mode (macOS) · DSD over DoP
· **ASIO input** for foobar2000, JRiver, HQPlayer and Roon · **UPnP / OpenHome renderer** in Aura Streamer

[![CI](https://github.com/ToxaDev/aura-engine/actions/workflows/ci.yml/badge.svg)](https://github.com/ToxaDev/aura-engine/actions/workflows/ci.yml)
[![License: PolyForm NC](https://img.shields.io/badge/License-PolyForm%20Noncommercial-teal.svg)](LICENSE)
![Platform](https://img.shields.io/badge/platform-Windows%20%7C%20Linux%20%7C%20macOS-0078D6)
![Rust](https://img.shields.io/badge/backend-Rust-orange)
![DSP](https://img.shields.io/badge/DSP-f64%20end--to--end-blueviolet)

[![Try it on Hugging Face](docs/media/try-on-hf.svg)](https://huggingface.co/spaces/toxadev/aura-engine-audio-upscaler)

*The same engine, in your browser — up to 30 million taps, eight tracks at a time, nothing to install.*

[![Try the live demo](https://img.shields.io/badge/%E2%96%B6%20Try%20the%20live%20demo-aura--engine.app-38bdf8?style=for-the-badge)](https://aura-engine.app/#top)

*GitHub cannot run scripts on this page, so the live demo — the real interface (player, Aura EQ, XTC and the streamer's remote) running silently in your browser — lives on the site.*

### ⬇ Download 2.6.0

[**Windows**](https://github.com/ToxaDev/aura-engine/releases/download/v2.6.0/aura-engine-v2.6.0-windows-x64.zip) &nbsp;·&nbsp; [**Linux**](https://github.com/ToxaDev/aura-engine/releases/download/v2.6.0/aura-engine-v2.6.0-linux-x86_64.AppImage) &nbsp;·&nbsp; [**macOS**](https://github.com/ToxaDev/aura-engine/releases/download/v2.6.0/aura-engine-v2.6.0-macos-universal.dmg)

*[All options and install notes](#download) — no filters to download: the app makes them itself.*

**Aura Streamer:** [Windows](https://github.com/ToxaDev/aura-engine/releases/download/v2.6.0/aura-streamer-v2.6.0-windows-x64.zip) &nbsp;·&nbsp; [Linux](https://github.com/ToxaDev/aura-engine/releases/download/v2.6.0/aura-streamer-v2.6.0-linux-x86_64.zip) &nbsp;·&nbsp; [macOS](https://github.com/ToxaDev/aura-engine/releases/download/v2.6.0/aura-streamer-v2.6.0-macos-universal.zip)

</div>

---

<img src="docs/media/shot-hero-880.webp" align="right" width="300" alt="AuraEngine 2.6.0 at FS16 on Auto: the head with the COMPACT | LIBRARY switch, the settings, the Advanced DSP rack with Hybrid-Phase, a track playing through a 378M-tap filter made for it, and the list"/>

**AuraEngine** takes ordinary 44.1/48 kHz FLAC/WAV/MP3 files and re-renders
them at up to **768 kHz / 24-bit FLAC** (1.536 MHz for DSD output and the
player), through a FIR filter **made for each track**, hundreds of millions of
taps long for an ordinary song. It spends the math your DAC's built-in interpolation filter never
could: the DAC then receives an already-reconstructed, oversampled waveform and
only has to play it.

**It converts, and it plays — one engine, one chain.** Every file in the list
has ▶ beside **C**, its convert button, and internet radio plays through the
same rack. The converter takes as long as it needs and writes a file; the
player prepares ahead what needs the whole track and switches each stage in as
soon as it is ready, and neither trades sound for speed without saying so —
[one engine, two ways to use it](#one-engine-two-ways-to-use-it). A live
analyzer and scenes that draw the music come with it.

**No powerful PC or graphics card needed.** The long filter runs once, at the
source rate, and a short exact interpolator does the rest — multistage
(cascade) upsampling. On four efficiency cores of an i9-14900K, standing in for
a modest laptop, the player runs a 30-million-tap filter at ×8 on 27 ms of CPU
per second of music, and the first sound of a 30M track is ready 1.2–1.5 s
after the press, without waiting for a conversion. The output matches the single-stage
30M filter to −204…−220 dBFS —
[performance on modest hardware](#performance-on-modest-hardware).

Everything the engine does is **verifiable by design**: the full DSP trace is
logged to the console, every output file is re-decoded and compared
sample-by-sample against the internal f64 buffer, and files that fail
verification are renamed `_UNVERIFIED` instead of being silently kept.

**New in 1.9.0 — Linux and macOS versions**
1. **Linux (x86_64)** — AppImage and .deb; playback straight to the DAC through
   ALSA `hw:`, bit for bit (your user needs to be in the `audio` group).
2. **macOS** — one universal .dmg (Apple Silicon and Intel), CoreAudio in
   exclusive (hog) mode, checked bit for bit through a loopback device.
3. **One copy per system** — on Linux and macOS too, a second launch brings
   the open window to the front.
4. **Fixed:** a stuck USB device no longer hangs the app on Linux.
   The sound on Windows is unchanged; renders made by 1.8.x stay valid.

**2.6.0 — Original Ambience:** a new stage brings out the space already in the recording, from its own echo, with no artificial reverb; Cue Consistency gives several instruments in one frequency band each its own place; XTC's band follows the angle between your speakers, so it is steadier when you move. The first two are switched on once by the update, and a window says so.

**2.5.0 — updates itself while the music plays:** interface updates go in without a restart, in silence, at a song's end or after a countdown, in the app and on the streamer's open remote; the first start picks your DAC and the FS it takes, with Hybrid-Phase and Cue Consistency on; lists follow the song.

**2.4.9 — room filters:** Aura EQ takes your own impulse responses as WAV files (REW, rePhase, Acourate), one stereo file or a left and a right one for each sample rate, with their phase; the player, the streamer and the converter all use them — [the Equalizer](#aura-eq).

**2.4.8 — the streamer follows the interface updates:** the remote's pages come from the same signed interface update as the app's, so a fix to the media library or Discovery reaches it without a new version; a track downloaded in Discovery stays downloaded even when its tags spell the name differently; Discovery no longer downloads down a list after Stop or Cancel, Play in its search results plays that one track, and its quality badges are those of every list.

**2.4.7 — always Auto, nothing to download:** the slider with tap counts is gone, every track plays through its own filter; the few filters needed beside it are made on your computer, not downloaded; the radio asks once for 10M or 30M taps and makes that filter with a progress bar; on a processor that cannot keep up, a shorter filter plays and the strip shows its size with ↓; TFS Phase has left the rack.

**2.4.6 — the rules move into the interface:** what the app decides by (which copy to download, duplicates, the Organizer, song names, the radio catalogue…) is now JavaScript run by an engine built into the app and the streamer, so it is updated with the interface, without a new version; Play in a Discovery list plays the list down, downloading the next songs ahead; Download again replaces a broken file; a cut-short or wrong download is not taken.

**2.4.5 — the processor rests on pause:** when the graphics card is short of memory and Hybrid-Phase works on the CPU, it takes a quarter of the cores and waits while the player is paused; an open playlist stays still while the library checks its folders; Discovery no longer brings an a cappella or a backing track for the song.

**2.4.4 — Discovery gets the song you asked for:** its charts are Apple Music's own, a Soulseek download has the title in the file's name, Play works while a track downloads, playlists are edited in the Library window, and the player lets go of its memory when nothing plays.

**2.4.3 — conversions match what the player plays:** a file is made at the rate the player uses on your DAC, at the player's level, and is never converted twice; the playing row shows whether a file or the live chain sounds.

**2.4.2 — the playlist goes on where you stopped:** at the next start the last track is ready on pause at the second you left it; Play goes on from there.

**2.4.1 — 32-bit FLAC without crackle:** a 32-bit FLAC whose stereo is stored as mid and side no longer plays as loud crackle and hiss; it decodes bit for bit.

**2.4.0 — Play it while it downloads:** a track you do not have plays from Soulseek while it is still downloading; the library knows a track by its sound, so its plays and playlist rows follow a renamed or upgraded file, and shows the names MusicBrainz keeps for it; Upgrade fetches a better copy of the same recording into the file's place; the download queue runs in the app and the streamer with no page open; a Spotify playlist or album link becomes a playlist of the same tracks, the ones you have at once, the rest as they arrive; Aura's own slskd build keeps a home router from being flooded by search answers; track rows show the format, sample rate and bit rate as badges; genre tops show at once and refresh behind; DSD on a device that cannot take it goes back to PCM and says why.

**2.3.1 — Discovery without sign-in:** an artist's top tracks and albums show for every artist again, built from MusicBrainz and ranked by ListenBrainz listens where ListenBrainz now keeps its own lists for signed-in users; the app asks both services itself (its own name, MusicBrainz once a second, busy answers waited out, answers kept on disk), search joins both catalogues and picks the original album, and an optional ListenBrainz token can be set in Discovery's settings.

**2.3.0 — Discovery and the Organizer:** the new **Discovery** page shows the world's chart, a country's music and a genre's popular tracks from ListenBrainz and MusicBrainz, plays what you already have and fetches a missing track from Soulseek (in the app and in Aura Streamer); the **Organizer** sorts a music folder by the sound of each file; one track row everywhere; the interface in 18 languages.

**2.2.2 — Auto from the first second:** Auto's own filter is heard about 1 s into a track, not at 20 s; on radio and the live input Auto plays its own 50 ms stream filter, and the input lost a second of delay.

**2.2.1 — fix:** a device that takes no rate of one family in exclusive mode (an AirPulse A100 takes 44.1/48/96/192 kHz only, so a CD at FS2 or FS4 did not play) now plays at the other family's nearest rate: the track is resampled once to 48 kHz and plays at 96 or 192 kHz, from where it was.

**2.2.0:** the new **Soundstage** page in the Library takes a track apart into its instruments (vocals, drums, bass, guitar, piano, other; with the GPU, the drums into seven kit pieces) and puts each on a stage: place, distance, width, volume, room and echo. Mono records become stereo, stereo records can be rearranged; it plays live on top of the rack, each track remembers its scene, and a conversion bakes it into the file. With no scene on, the sound is unchanged. **CUE sheets:** one FLAC/WAV rip with a `.cue` beside it shows and plays as separate tracks, each joining the next as the side plays, and converts to one file per track with the sheet's tags.

**2.1.4:** with Declip and ISP on, the peaks Declip rebuilds stay within 0.5 dB of the output ceiling, so the output limiter no longer dips them by several dB (heard as distortion on clipped voices). The track's level is unchanged.

**2.1.3:** the streamer's web remote no longer opens in the desktop Library layout on phones and tablets; each device picks its own layout by its screen again. The sound is unchanged.

**2.1.2:** the player and the streamer run at high process priority, so other busy programs disturb playback less; switching to Library closes the compact window's Analyzer, Cue Consistency, Equalizer and Crosstalk Cancel windows, so a page never opens twice. The sound is unchanged.

**2.1.1 — fix:** with Cue Consistency on, the analyzer's whole-track pass (O) no longer stalls at ~20 %; it runs to 100 %. The sound is unchanged.

**2.1.0 — the Library window, the Conversions and Visualizer pages:** **LIBRARY** in the head (or Ctrl+L) turns the window wide — the media library in the middle (albums, artists, genres, folders, playlists, search and HI-RES / DSD chips), the list and the rack as **Queue | Sound** on the right, the player across the foot with the track's amplitude on its seek bar; **COMPACT** brings back the window you know ([the Library window](#the-library-window)). The **Conversions** page lists every converted file under its original and plays a version from the second the original is at; the **Visualizer** page draws the chosen scene large. The analyzer, Cue Consistency, Crosstalk Cancel and the EQ open in the window's middle. With Cue Consistency on, a converted file now carries it. The streamer's remote on a big screen is the same Library window. Copies of a track stand as one with **×N**, and the **Duplicates** page moves the spare copies to the Recycle Bin, never a track's last copy. The name in the head comes together through a chromatic lens at start and breathes only while music plays. The check of this PC for the DSD modulators is steadier: each modulator is timed six times, and a re-check keeps the best of the checks.

**2.0.4 — the output format panel, Your DAC, SDM9 LA from DSD64:** the format button beside the device opens a panel — PCM / DSD tabs, sliders for the DSD rate and the modulator, presets Auto / Max / Light, the CPU load, and an **All modes** table of every modulator at every rate ([DSD](#dsd), [the player](#the-player)). A list of 617 DACs tells the panel the highest DSD rate your DAC plays, so it locks rates a driver would take but the DAC stays silent at. SDM9 LA now runs at DSD64–DSD256 (−170.5 dB in-band N+D at DSD64, −201.3 dB at DSD256), and SDM7 LA+ at DSD256 too and about 3× lighter. Fixed: no crackle through an ASIO driver set to a small buffer (RME, for example); no click between tracks in native DSD; DSD of 48/96/192 kHz tracks plays on any DSD DAC (issue #8); on Auto the taps chip shows the track's own size on its way while the quick 30M filter plays. Linux gets native DSD and an input through ALSA Loopback (experimental, not yet tested live). Renders made by 2.0.3 stay valid.

**2.0.3 — ASIO output, native DSD up to DSD1024:** on Windows the player's device list now also offers your DAC's own ASIO driver (Chord ASIO, for example). Through it the player sends PCM, and DSD made on the fly goes out natively — DSD bytes in the driver's DSD mode, not DoP — which opens **DSD512 and DSD1024** in the player, on an ASIO device only. A driver without a DSD mode gets DSD64–DSD256 as DoP over its PCM. If Windows holds the DAC as its default device, the player says so and how to free it. The converter is unchanged: renders made by 2.0.2 stay valid. ([DSD](#dsd))

**2.0.1 — Auto, a filter made for each track (experimental):** the top of the Resolution slider is no longer a download. **Auto** makes an unwindowed sinc for the track that plays, exactly `2 · frames · L` taps long — the length beyond which more taps change no output sample (a 5-minute track at ×16: 423M). Two grids: **Auto S** (Auto Shift, the default) puts every output sample between the source samples, as the stored filters always did; **Auto** puts every L-th one on a source sample. Both are the same waveform, read half an output sample apart; the author prefers Auto S by ear, in a sighted comparison, and no measurement shows a difference — so it is a choice, explained by a small graph in the Resolution header. The stored filters above 30M are gone from the slider (a setting saved there opens on Auto S); 5k–30M stay as they were. Radio and live input, which have no length, play 30M on Auto ([docs](docs/24-auto-filter.md)).

**2.0.0 — Aura Streamer, the Cue window, XTC for a head:** Aura Streamer is a separate download: the engine plays on the computer next to the DAC, and a phone, a tablet or another computer controls it from a browser at home, with the library, the windows and the meters ([docs](docs/23-aura-streamer.md)). XTC is now designed for a head, Cue Consistency completes the time and level cues of a panned mix, and the Cue window shows the stage it reads. Changing a filter while a track plays now goes on from the same place, and a track's start plays whole. Renders with XTC have to be converted again; the rest stay valid. [Details](CHANGELOG.md)

**1.9.9 — a fix for the hang in 1.9.8:** the app could freeze at a few percent on the first Play after an update or in a conversion on the graphics card; a log line waited for a lock its own thread held. Now fixed. New: crash reports that leave only if you say so, with no file names or paths ([privacy](https://aura-engine.app/privacy.html)). The sound does not change; renders stay valid. [Details](CHANGELOG.md#199--a-fix-for-the-hang-in-198-and-crash-reports-you-choose-to-send)

**1.9.8 — faster, bit for bit:** the long filter no longer computes the silence before and after a track, so the longest filter at ×16 takes 2.5–3 % of the processor instead of 10–11 %, and a block on the graphics card 1.2–3.5 ms instead of 72–79 ms; with the instruments pack, Hybrid-Phase starts a new track in 5–7 s instead of about 30 s, making the drum kit's lists in parts as the track plays. GPU is now Auto: the card takes over by itself when the processor cannot keep up. The sound does not change by a single bit; renders stay valid. [Details and measurements](CHANGELOG.md#198--faster-the-1g-filter-needs-a-fraction-of-the-cpu-and-gpu-and-hybrid-phase-starts-a-new-track-in-seconds)

**1.9.7 — a fix for 1.9.6:** the release builds of 1.9.6 carried an outdated graphics-card shader, so they played the longest filters at ×16 too slowly and kept the graphics card busy catching up. The shader is fixed, and the build now checks it. If you play very large filters, update.

**1.9.6 — speakers in Aura EQ:** a balance (L/R or M/S, up to 30 dB, it only lowers) and a delay of one channel up to 30 ms for an uneven room, worked out from your distances to the speakers if you like, kept outside presets and, if you wish, with the EQ off ([the Equalizer](#aura-eq)); the EQ analyzer no longer stops with the EQ off. Renders made by 1.9.5 stay valid.

**1.9.5 — Aura EQ, a reworked Hybrid-Phase, tags and cover art in renders:** **Aura EQ** is a parametric equalizer of your own — 24 analog-matched bands edited as in a studio EQ, the spectrum before and after it, Manual/Auto/Safe gain with a CLIP light, AutoEq headphone profiles, off by default, the same in the player and the converter ([the Equalizer](#aura-eq)); Hybrid-Phase was reworked and a track with it sounds new — a magnitude detector, dense textures kept linear, the drum kit from the instruments pack, the level of HP off, no dip in the top octave of αHP ([how](#the-hybrid-phase-engine--why-this-exists)); renders keep the source's tags and cover art; the player shows the taps that really play under load and can be told to keep them; Hybrid-Phase is one rack unit with a lamp in step with the sound, a sensitivity slider, a live view and a progress bar while it prepares; a chain that cannot keep real time pauses cleanly instead of stuttering; the output limiter no longer drops a track by 6 dB. Renders made with HP or αHP before 1.9.5 need converting again; other renders stay valid.

**1.9.4 — no clicks, analyzer fixes:** a short fade where the sound stops or starts again (seek, settings change, pause, Stop); the O spectrum shows for a converted file played from disk; smooth spectrum curves; Live / Instant follows the playhead on a file. Renders stay valid.

**1.9.3 — fixes:** the αHP badge lights up with very large filters (segmented render). The sound is unchanged.

**1.9.2 — updates itself on Linux and macOS**, as on Windows (AppImage, .deb and .dmg). From 1.9.0 or 1.9.1 on Linux and macOS, install 1.9.2 by hand once.

**1.9.1 — fixes:** a track started by hand on the longest filter no longer stutters; album level no longer stops on PCs with little free RAM; MP3 titles no longer show as Chinese characters; the playlist's border stays inside the window; the "filters ready" bar goes away after a download.

**1.8.4 — fix:** the in-app filter download now also fetches the minimum-phase filter that TFS Phase (on by default) needs, so playback no longer stops with "Missing FIR filter".

**1.8.3 — fix:** conversion now works with about 1 GB of free RAM on 8 GB PCs (slower, through temporary files) instead of refusing the file.

**1.8.2 — fix:** conversion now starts on PCs with 8 GB of RAM; it no longer waits forever for 4.4 GB of free memory.

**New in 1.8.1 — filters download inside the app, a Storage tab, bundles by output rate**
1. **In-app filter download.** Missing filters show as one compact line with
   their size; a dialog downloads them from the signed `filters` release, with
   resume, a free-space check and progress in the bar.
2. **Storage tab** — filter files this version no longer uses, to the Recycle Bin.
3. **Four bundles by output rate** (Lite, ×8, ×16, ×32) replace the 5k/1M/10M/30M ones.
4. **Fixed:** the updater gave up on slow connections after five minutes.

**New in 1.8.0 — filters past 30M taps, ×32 rates, shaped noise above 48 kHz**
([changelog](CHANGELOG.md))

1. **The tap ladder grows past 30M** — longer rungs from **100M** up
   (counted at the output rate; since 2.0.1, Auto takes their place). The new rungs are stored as
   branch 0 at the source rate — 32 times smaller than the whole filter at
   ×32 — with minimum phase available, and play through the multistage
   upsampler. 30M is marked *optimal*: its stop band, −220.9 dB, is the
   deepest of the ladder (100M −216, 300M −207); longer filters make the
   cutoff steeper, not the floor deeper —
   [docs/12 §11](docs/12-precomputed-fir-matrix.md#branch0).
2. **×32: 1411.2 and 1536 kHz** — in the player where the device takes it,
   and in the converter for DSD256 and faster. FLAC cannot hold the rate, so
   the converter refuses FLAC at ×32 up front.
3. **Noise shaping above 48 kHz** — each output rate from 88.2 to 1536 kHz has
   its own minimum-phase shaper that takes the 24-bit rounding noise out of the
   audio band: 13–15 dB at ×2 down to 63–64 dB at ×32 against plain TPDF.
   On by default; a blind A/B found no difference. A **16-bit device** in the
   player now gets dither and shaping on its own grid —
   [docs/18](docs/18-dsp-stages.md#noise-shaping).
4. **New filter packs** on the [1.0.0 release](https://github.com/ToxaDev/aura-engine/releases/tag/v1.0.0):
   the ×32 rates of the five old rungs and the five new rungs (per rate family
   and phase). The bundles are unchanged — [download](#download).
5. **Interface** — the FS and taps sliders redrawn (sockets in one groove,
   thin outline), volume as "−5.5 dB", and the custom filter button, held
   while Hybrid-Phase is on, says why. **Fixed:** the window's close button
   needed a second click while a popup was open.

After updating, renders made by **1.7.x** show as not converted ("Made by 1.7.x
— convert again") — the noise shaping changed every render above 48 kHz, so
the render generation is raised. The source plays meanwhile and the old file
is kept.

**1.7.1** — the list's **Convert** button writes DSF as well as FLAC (its arrow
picks the format), and the rack's Output pane opens again
([changelog](CHANGELOG.md)).

**New in 1.7.0 — DSD, multistage upsampling, faster starts**
([changelog](CHANGELOG.md))

1. **DSD output** — any source to DSD64, DSD128 or DSD256 over DoP (WASAPI
   exclusive), or natively up to DSD1024 through the DAC's ASIO driver, with twelve modulators up to 9th order including look-ahead:
   noise plus distortion in the audio band from −121 dB (SDM5) to −158.8 dB
   (SDM7 LA+) at DSD64, −180 dB at DSD128. The list shows what this PC can
   run and steps down if it falls behind. **DSF and DFF files** play as they
   are (bit-perfect over DoP) or through the full chain; the converter writes
   DSF from DSD64 to DSD1024. Verified on a Chord Mojo 2 — [DSD](#dsd).
2. **Multistage upsampling, now the default** — the long filter runs once at
   the source rate, a short exact interpolator (≥ 210 dB) does the rest. With
   5M filters and longer the player needs 3.1× (×4) to 7.2× (×16) less CPU with
   30M — up to 9.5× on four efficiency cores — the converter 2.2–3.5× less, and
   30M ×8 on the GPU about 170 MiB instead of 591. The difference to the
   single-stage output is −204…−220 dBFS; in a blind A/B no difference was
   heard — [docs/21](docs/21-multistage-upsampling.md).
3. **Faster starts, same output to the bit** — the next track in 62 ms instead
   of 260, an analysed track at ×4 in 609 ms instead of 937, a converted file
   in 0.36 s instead of 1.23. The whole-track analysis is cached and the list
   is analysed ahead.
4. **CPU | GPU load** — a badge beside the version, and a window with the last
   hour of load.
5. **A reworked top bar** — the output format dropdown in one housing with the
   device button, *high CPU* / *too heavy for this PC* marks, tips above
   popovers, one badge style.

After updating to 1.7.0, renders made by earlier versions showed as not
converted — each render carries a version stamp; 1.8.0 raised its generation
(see above).

**Highlights**

- **⭐ The Hybrid-Phase engine — the signature invention of this project.**
  The track is rendered **twice in full** (linear phase + minimum phase) and an
  onset detector switches between the two renders per-attack, stereo-linked, at
  zero crossings. No pre-ringing ahead of the attacks it fires on, stereo image
  intact everywhere else —
  [see it animated below](#the-hybrid-phase-engine--why-this-exists).
- **Aura EQ — an equalizer of your own.** Up to 24 bands, a graph you drag,
  AutoEq / Equalizer APO / REW headphone profiles with a search in the AutoEq
  database, presets, and your own room filter as WAV impulse responses. Off by
  default and bit-identical when off; live in the
  player without clicks and the same code in the converter, so a render equals
  the live sound — [the Equalizer](#aura-eq).
- **Crosstalk cancellation (XTC) for speakers** — what each speaker sends to the
  wrong ear is cancelled for the listening triangle you measure with a tape, with
  a filter designed for a rigid-sphere head, over a band that follows the angle
  between your speakers; it deliberately colours the sound,
  off by default — [XTC](docs/18-dsp-stages.md#xtc--crosstalk-cancellation).
- **Original Ambience (AMB)** — brings out the space already in the recording: its
  own dying-away sound is made more different left and right and a little louder.
  No reverb, no delay and no noise is added, and mono passes bit for bit; on by
  default, three strengths — [Original Ambience](#original-ambience--the-recordings-own-space).
- **Cue Consistency (CUE)** — a pan-pot mix has only a level difference; this
  stage gives each panned source, also several in one frequency band, the time difference and head shadow of the angle
  the mix already gives it, on speakers and headphones alike, with XTC after it or without. On by default in
  a fresh install, without XTC; carried by a converted file as XTC is, and a mono or already natural recording passes bit for bit —
  [CUE](docs/18-dsp-stages.md#cue--cue-consistency). It rests on published
  hearing research and earlier work on re-rendering stereo, all cited in
  [docs/22](docs/22-spatial-science.md).
- **A player on the same chain** — ▶ on any file plays it through the rack it
  would be converted with; a seek, the next track or a change in the rack never
  cuts the sound, and badges under the player show which stages are already in
  it. What it sends to the device and the converted file differ by less than
  −120 dB once every stage is in — [the player](#the-player).
- **Internet radio through the rack** — featured stations, a catalog of tens
  of thousands to search, or any stream's address: MP3, AAC, HE-AAC, FLAC,
  Vorbis, Opus and HLS, upsampled live. A dropped connection comes back
  without a seam, and long filters do not make a stream wait —
  [internet radio](#internet-radio).
- **Massive FIR upsampling** — [Auto](docs/24-auto-filter.md), an unwindowed sinc
  made for each track, exactly as long as the track can use (a 5-minute track
  at ×16: 423M taps), applied in end-to-end **f64** with Kahan-compensated
  summation. The radio plays a 10M or 30M Kaiser filter (β = 14, measured
  stopband **−221 dB** at 30M), made on your computer.
- **Adaptive apodizer v3 — source forensics** — measures the exact *frequency*
  of the ADC/SRC pre-ring baked into a master and places a minimum-phase
  corrective lowpass just below it; unmasks fake hi-res (upsampled masters,
  including mirror-image aliasing from bad resamplers) at any container rate;
  leaves clean and minimum-phase sources untouched.
- **Optional GPU acceleration with no precision loss** — not required: the
  CPU path plays and converts everything on its own. With a card, convolution runs on Vulkan
  compute in **double-single (DS) arithmetic** (~48-bit effective mantissa,
  ~−260 dB residual vs f64), enforced at the SPIR-V level with
  `NoContraction` so the driver cannot fold it back to f32.
- **True-peak safety, album by album** — 4× Lanczos-4 intersample peak scan
  with a −0.5 dBTP ceiling, applied only when needed; quiet material passes
  bit-exact. With **Album Level** the tracks of one album share one gain, so
  the album keeps the balance it was mastered with.
- **Honest output** — 24-bit TPDF dither with noise shaping at every rate
  (Wannamaker-9 at ≤48 kHz; a per-rate shaper from 88.2 to 1536 kHz that takes
  13–64 dB of noise out of the audio band), then a **bit-perfect re-decode verification** of every FLAC.
- **No external tools** — decoding and FLAC encoding are both pure Rust, and
  no subprocess is started during a conversion. The encoder streams frames to
  disk as they fill, so a 90-minute file costs the same peak RAM as a
  three-minute one.
- **It says what plays** — if the processor cannot carry a track's filter, a
  shorter one plays and the strip shows its size with ↓. It never quietly
  falls back to an ordinary resampler.
- **An analyzer, and pictures** — loudness, LRA, true peak and DR of the
  source and the output side by side, with spectrograms that compare them; and
  19 GLSL scenes that draw the music, three of them each instrument on its own
  — [the analyzer](#the-analyzer), [visualizations](#visualizations).

<br clear="right"/>

## One engine, two ways to use it

The question is not offline against real time. There is one engine and one
chain, and it does not quietly give up sound for speed. The converter has no
deadline. The player prepares ahead what a track needs whole and switches each
stage in as soon as it is ready — the badges show which are in — and once every
stage is in, what it sends to the device matches the converted file to −120 dB
(measured on 30M taps, FS×8, TFS, XTC). When the machine cannot keep up, the
player moves the convolution to the graphics card, then steps the tap count
down, and says so. A live stream has no future to read ahead into: only the two
stages that need the whole track, Declip and the Adaptive Apodizer, stand down
there, and the interface shows it.

| | Converter | Player — a file | Player — a stream |
|---|---|---|---|
| **Chain** | The whole rack, every stage at full length | The same rack; the source stages prepared ahead over the whole track | The same rack, as the stream arrives; linear phase looks 50 ms ahead |
| **Whole-track stages** | All of them, before anything is written | All of them — switched in as they get ready, or all before the first sound with Instant start off | Declip and the Adaptive Apodizer stand down; the level follows a slow gain under the same ceiling |
| **Album Level** | One level for the tracks of an album | Each track at its own level | — |
| **Hardware** | Any machine: 10M or 30M taps at a high FS just take longer | Real time on the CPU — since 1.7.0 a 30M filter at ×4 takes about a quarter of one core — or on a discrete graphics card; if neither keeps up, fewer taps for that track, and the taps chip says so | As for a file |
| **Output** | A 24-bit FLAC, re-decoded and checked against the f64 render; or DSF, DSD64 to DSD1024 | WASAPI exclusive at the output rate, DSD64/128/256 over DoP; or the DAC's ASIO driver (Windows), DSD natively up to DSD1024; or BIT-PERFECT | The same |
| **Best for** | Music to keep and play anywhere | Hearing a setting before converting; listening at once | Internet radio |

**Why convert, when the player matches it?** Any filter runs on any machine —
10M or 30M taps at a high FS just take longer. Album Level gives an album one
level, and that needs every track at once; the player plays each track at its
own. The file plays anywhere — a player, a streamer, a phone, no PC needed.
Listening to it costs no CPU and has nothing to keep up with. And the file is
checked against the f64 render it came from.

**Why play?** To hear a setting before an evening goes into converting with it;
to listen at once, without disk space spent on hi-res copies; and for radio —
a stream cannot be converted, so the player is the one way to put it through
the chain.

## Performance on modest hardware

**30-million-tap upsampling on a CPU, without a graphics card.** Since 1.7.0
the long filter — the same 5M to 30M file as before —
runs once at the source rate; a short linear-phase interpolator, designed to
218 dB with a stop band of at least 210 dB, takes the result the rest of the way
to ×2…×32. The long filter still decides the wall, the phase and the ringing;
the work per output sample falls several times. How it works and how it was
checked: [docs/21](docs/21-multistage-upsampling.md).

All numbers below were measured on an Intel Core i9-14900K. The *four
efficiency cores* rows pin the process to four of its E-cores, as a stand-in for
a modest laptop CPU — not a real laptop. Source: 44.1 kHz CD material; filter:
30M taps (counted at the output rate), linear phase.

**Player — CPU per second of music** (milliseconds of CPU time, convolution)

| | ×4 | ×8 | ×16 |
|---|---|---|---|
| Four efficiency cores — multistage | 50 | **27** | 23 |
| Four efficiency cores — single-stage | ~160 | ~160 | ~160 |
| All cores — multistage | 11 | **6.9** | 4.7 |
| All cores — single-stage | 34 | 34 | 34 |

On four efficiency cores a 30M ×8 stream now runs about 35 times faster than
real time (about 7 times single-stage). In a real window, 30M ×4 went from one
full core to a quarter of one; the CPU badge read *CPU 3–4* before and *CPU 1*
after.

**Player — from the press to the first sound** (30M, a four-minute track,
CPU only, XTC and the subsonic filter on; the time until the first 0.3 s of
output is ready, opening the device not included; median of three)

| | ×4 | ×16 |
|---|---|---|
| Four efficiency cores — multistage | **1.51 s** | **1.15 s** |
| Four efficiency cores — single-stage | 1.86 s | 1.80 s |
| All cores — multistage | **0.40 s** | **0.62 s** |
| All cores — single-stage | 0.79 s | 0.77 s |

Playback does not wait for a conversion: the track is decoded and the source
stages run ahead of what you hear (10–16 s of it is ready by the time the chain
is built), and stages that need the whole track switch in as they get ready.
Measured on 1.8.1 code, 2026-10-24, with the `first_block_cost` bench in
`player/first_block_bench.rs`. In the window, a track the player has already
analysed starts in about 0.6 s at ×4 and a converted file in 0.36 s
([docs/19](docs/19-player-and-radio.md)).

**Converter — a 3:43 track, 30M, all cores, CPU only**

| | ×4 | ×8 | ×16 |
|---|---|---|---|
| Multistage, wall time | **13 s** | **20 s** | **33 s** |
| Single-stage, wall time | 23 s | 29 s | 45 s |
| Multistage, times faster than real time | 17× | 11× | 6.8× |

On the graphics card a 30M ×8 conversion takes 16.7 s instead of 23.5, in
about 170 MiB of video memory instead of 591.

**Multistage against single-stage — the difference in the output** (null, dBFS)

| 30M ×8 | Difference |
|---|---|
| Linear phase | −212 … −220 |
| Minimum phase | −212 … −219 |
| TFS | −204 … −210.5 |
| Hybrid-Phase | −219.8 |

The last bit of a 24-bit file is at −144 dBFS, so the difference sits about
66 dB below it. It is not bit-identical: rounded to 24 bits, one sample in
20 000 to 90 000 differs by one LSB. The wall (−6 dB at 21 050.01 Hz), the
phase, the ringing and the delay are unchanged, and in a blind A/B the
listener could not tell single-stage and multistage renders apart.

What multistage does not change: how long a filter should be is still a
choice of steepness, not a quality tier — on music a 5k and a 30M render agree below
20 kHz ([docs/12](docs/12-precomputed-fir-matrix.md#short)). Multistage makes
the long filters cheap enough to choose on an ordinary computer. It applies
to Auto and from 5M taps up; 1M, 5k, custom filters and ×3/×6 stay
single-stage.

## Download

| | Download | Also |
|---|---|---|
| **Windows 10/11** (x64) | [**Windows ZIP**](https://github.com/ToxaDev/aura-engine/releases/download/v2.6.0/aura-engine-v2.6.0-windows-x64.zip) | |
| **Linux** (x86_64, ALSA) | [**AppImage**](https://github.com/ToxaDev/aura-engine/releases/download/v2.6.0/aura-engine-v2.6.0-linux-x86_64.AppImage) | [.deb](https://github.com/ToxaDev/aura-engine/releases/download/v2.6.0/aura-engine-v2.6.0-linux-amd64.deb) |
| **macOS** (Apple Silicon + Intel, CoreAudio) | [**Universal DMG**](https://github.com/ToxaDev/aura-engine/releases/download/v2.6.0/aura-engine-v2.6.0-macos-universal.dmg) | |
| **[Aura Streamer](#aura-streamer)** (no window, a web remote) | [**Windows**](https://github.com/ToxaDev/aura-engine/releases/download/v2.6.0/aura-streamer-v2.6.0-windows-x64.zip) · [**Linux**](https://github.com/ToxaDev/aura-engine/releases/download/v2.6.0/aura-streamer-v2.6.0-linux-x86_64.zip) · [**macOS**](https://github.com/ToxaDev/aura-engine/releases/download/v2.6.0/aura-streamer-v2.6.0-macos-universal.zip) | [how it works](docs/23-aura-streamer.md) |

[Checksums](https://github.com/ToxaDev/aura-engine/releases/download/v2.6.0/SHA256SUMS.txt) · [all releases](https://github.com/ToxaDev/aura-engine/releases)

- **Linux:** `chmod +x aura-engine-v2.6.0-linux-x86_64.AppImage` and run it (or install the `.deb`). For direct bit-perfect
  `hw:` output your user must be in the `audio` group (`sudo usermod -aG audio $USER`, then log in again).
- **macOS:** the app is not signed by Apple. Right-click it → **Open**, or run
  `xattr -cr "/Applications/Aura Engine.app"` once. Output goes to CoreAudio in exclusive (hog) mode.
- Results on Linux and macOS match Windows to rounding.

### Windows

Unzip, run `aura-engine.exe`, drop a track on the window: ▶ plays it, **C**
converts it. No Python, no Rust, no filters to download: the app makes the
filter for each track as it plays ([how](docs/24-auto-filter.md)), and at the
first start the few small ones it keeps beside that, in about 15 seconds.

These point at the current release. The
[releases page](https://github.com/ToxaDev/aura-engine/releases/latest) always
has the newest one, whatever this table says.

**What it needs**

| | |
|---|---|
| Windows | 10 or 11, 64-bit |
| CPU | AVX2 — Intel Haswell (2013) or AMD Excavator (2015) and newer |
| Runtime | [Microsoft Edge WebView2](https://developer.microsoft.com/microsoft-edge/webview2/). Windows 11 has it already; Windows 10 often does not, and the LTSC and N editions never do |
| Audio output *(for playback)* | Opened in WASAPI exclusive mode at the output rate: nothing else can play through the device at the same time, and it must accept that rate — FS×8 is 352.8 / 384 kHz, FS×32 (1.8.0) is 1411.2 / 1536 kHz, and a DAC that does not take the rate needs a lower FS multiplier. DSD output needs a DAC that accepts DoP (DSD64 opens the device at 176.4 kHz, DSD128 at 352.8, DSD256 at 705.6), or, on Windows, the DAC's own ASIO driver with a DSD mode for native DSD up to DSD1024. Converting needs no audio device. |
| Internet *(for radio)* | Any connection a stream plays on. The station catalog is [Radio Browser](https://www.radio-browser.info/). |
| Graphics card *(optional)* | Vulkan with SPIR-V passthrough. Conversion uses any such card; playback uses a discrete one, and only when the CPU cannot keep up — since 1.7.0 that is rare: with multistage upsampling a CPU does 30M ×8 at a fraction of its former cost. Without a card, everything runs on the CPU. |
| Disk *(optional)* | For the visualizations with instruments: a 282 MB model pack, downloaded once, when such a scene is first chosen — 374 MB installed, 724 MB free while it installs. |

**Updates install themselves from 1.5.0 on.** At start the app looks for a
newer release and offers it; the download is checked against a signature over
its version tag, file name and SHA-256 before anything is written, and the app
restarts into the new version. It will not update while a conversion is
running. 1.3.4 and earlier have no updater — install 1.5.0 from this page once;
your settings are kept.

**If nothing happens when you run it**, open a command prompt in the folder and
run `aura-engine.exe --selftest`. It prints what the build needs against what
your machine has, and writes `AuraEngine-crash.txt` next to the exe. That file
is enough to tell us why — [open an issue](https://github.com/ToxaDev/aura-engine/issues)
and attach it. From 1.2.3 the program also says so in a window of its own
rather than closing without a word, and where the cure is a download it offers
to open it.

How long should a filter be? The tap count sets how steep the wall at the cutoff
is, and how long the conversion takes. It has a ceiling, it is not a quality tier: on the
magnitude response there is nothing in thirty million taps that five thousand
with a wider window cannot do, and on music a 5k and a 30M render agree below
20 kHz — what differs is the last kilohertz of the CD band
([measured](docs/12-precomputed-fir-matrix.md#short)). Since 2.4.7 there is
nothing to choose: each track plays through [Auto](docs/24-auto-filter.md), a
filter as long as the track can use, made on your computer. Only the radio asks,
once: 10M or 30M taps.

Filter files of older versions in `fir-optimizer/output/` beside
`aura-engine.exe` keep working and are never deleted; `AURA_FILTER_DIR` points
the app at a folder anywhere else.

## The player

Each row of the list has four buttons: **▶** plays the file, **C** converts it
with the rack as it is now, **M** gives the track a memory of its own, and **✕**
takes it off the list. The player — the strip above the list, with previous,
play/pause, stop, next, repeat, a seek bar, the output device, **BIT-PERFECT**,
the volume and the analyzer — runs the chain the file would be converted with:
the same filter, the same phase engine, the same rack and output stages. A
batch can run while it plays. A row that has been converted with the current
rack plays its file from disk. The playing row shows which sounds: **cyan**
while the track is worked out live, **green** while its converted file plays
(2.4.3). Measured on one chain
(30M taps, FS×8, TFS, XTC), the samples the player sends to the device and the
converted file differ by less than −120 dB once every stage is in.

**Nothing cuts the sound.** A seek keeps the old place playing until the new
one is ready; the sound then fades out and back in over about 250 ms — so
do pause, Stop and a change in the rack, with no click. About 20 s before the
end of a track (longer on heavy racks) the next one is prepared and follows it
without a gap; when it belongs to the other
rate family (44.1 against 48 kHz), the only pause is the device reopening at
the new rate, about 0.6 s. A change in the rack goes out 1.5 s after the last
click, so ten quick clicks make one rebuild, and the new chain is built while
the old one plays.

**You see the taps that really play.** When the computer can't keep up (other
programs on the CPU, a slow CPU, a graphics-card failure), the player moves to
a shorter filter rather than stutter, and the Resolution cell shows its size
with an arrow — for example **30M ↓** — until the full filter plays again. If
the device is starved anyway, the player pauses on a short **Preparing…**
instead of stuttering.

**Starts are fast, and the player does not work ahead.** Since 1.9.5 a track
is prepared when it starts to play, and a track switch stops the preparation
of every other one, so quick skipping no longer keeps half the CPU busy in the
background. The old way — the next track prepared whole while the current one
plays, which then starts in 62 ms instead of 260 — is the player-menu item
**Prepare next track early** (off by default). The whole-track analysis is
kept on disk (up to 256 MB), so an analysed track at ×4
starts in 609 ms instead of 937, a clipped one in 1.42 s instead of 2.65, a
converted file in 0.36 s instead of 1.23, and a seek right after a start takes
463 ms instead of 657. What you hear is the same to the bit.

**What is in the sound, and when.** Some stages need the whole track before
they can decide anything. By default the sound starts at once with most of the
rack already in it — Declip, ISP, the Subsonic Filter and Adaptive Headroom run
over the track as it is decoded, ahead of what you hear — and the badges under
the player light as the rest switch in, while a thin bar beneath them fills
until everything is on. **Instant start**, in the player's right-click menu,
is the switch: off, nothing plays until every stage is ready, and the first
sound after a start, a seek, a new track or a rack change already has all of
them.

**On the graphics card.** The player measures, on your machine and for the
chosen filter, whether the CPU can convolve in real time with room to spare,
and moves the convolution to a discrete graphics card when it cannot. With
multistage upsampling (1.7.0) that is rare: a 30M filter at ×4 takes about a
quarter of one core. On the card 30M ×8 takes about 170 MiB of video memory,
and the result matches the CPU's to below −280 dBFS. If neither can keep up,
the tap count steps down once for that track, and the taps chip says so.

**The output.** The device is opened in WASAPI exclusive mode at the output
rate — or, on Windows from 2.0.3, through the DAC's own ASIO driver, which the
device list offers beside it (PCM, and DSD natively). If an ASIO driver opens
but never asks for sound — the DAC is Windows' default device, another program
holds it, or it is unplugged — the player says so: make another device the
default output in Windows and press Play again. What goes to it is checked after the volume control, and a block more
than 12 dB louder than the volume allows is replaced by silence.
**BIT-PERFECT** sends the decoded file instead — at its own rate and depth (a
lossy one as the widest integer format the device takes), without the rack,
the volume or dither — and switches on and off while a track plays. A DSF or
DFF file in BIT-PERFECT goes out as it is, over DoP — see [DSD](#dsd).

<img src="docs/media/shot-outfmt-panel.webp" align="right" width="260" alt="The output format panel at FS16: DSD tab, Auto preset, DSD256 with SDM9 LA, Your DAC, CPU and chain meters, and All modes with every modulator's load at each rate"/>

**The top bar.** The output format button sits in one housing with the device
button and opens the **output format panel** (from 2.0.4):

- **PCM / DSD tabs.** PCM plays the chain's output at the rate the FS setting
  gives. On DSD the tab tells the way it goes out — ASIO (native) or DoP.
- **Presets** — **Auto** (the best modulator that runs freely on this PC at
  this rate), **Max** (the best it can run, even if heavy), **Light** (the
  lightest); anything else shows as *Manual*.
- **DSD rate slider**, DSD64 to DSD1024 (DSD512 and DSD1024 on an ASIO device
  only), and a **modulator slider** from *lighter on the CPU* to *cleaner*,
  each stop coloured by how it fares on this PC. **Wide** is its own switch.
- **Your DAC.** A list of 617 known DACs gives the highest DSD rate your DAC
  plays, and the panel locks the rates above it: a driver can accept a rate
  its DAC stays silent at. The DAC is found by the driver's name or, when the
  driver names no model (Chord's one driver serves every Chord), by the USB
  name of the plugged device. The field searches the list: pick your model, or
  set only the top rate. A locked rate can still be allowed with a click.
- **CPU and Chain meters** — the load the chosen mode puts on a core, and the
  FS the chain runs for this output — and a hint line under them.
- **All modes** opens a table of every modulator at every rate, in % of a core
  per channel: green runs freely, amber is heavy, red too heavy for this PC.
- **48 kHz DSD for 48 kHz tracks** — see [DSD](#dsd); **Re-check this PC** in
  the panel's foot measures again what the machine can run.

The panel stays inside the window: when it does not fit under the button it
opens upward and its middle scrolls. In the device list ASIO drivers have their
own heading, and a known DAC model is highlighted. Every popup dims the window
beneath it; tips show above every popover. The stage badges have one style
everywhere — the player line, the big player over the cover, the list.

**CPU | GPU load.** A faint *CPU n · GPU n · RAM n* badge beside the version shows how
much of the machine the app is using, every second: CPU is its CPU time
across all logical cores, GPU the time the card is busy with AuraEngine's own
work (an upper bound; the spatial scenes' ONNX models and the window's drawing
are not counted), RAM the memory the app holds. Click it for a window with the last hour — 10 minutes,
30 minutes or 1 hour — with playing and converting marked in colour.

| Control | What it does |
|---|---|
| **F / R / I** | One narrow button at the head of the list: it shows the letter of the current view (your files, internet radio or the ASIO input) and three pips below. A click goes to the next view, a right-click or Shift+click to the one before, the arrow keys step. What is playing goes on; the pip of another view breathes while something plays there. |
| **▶ C M ✕** on a row | Play the file through the rack, convert it, give it a memory, take it off the list. A double-click plays it too. |
| **Convert N** | Converts every row not yet converted with the current rack; N is how many that is. Its arrow (**FLAC ▾**) picks the output — FLAC, or DSF from DSD1024 down to DSD64, with the modulators of each rate — the same setting as the rack's Output cell. It fills as the batch runs and ends with `✓ ×N`, how many times faster than real time it went; its tooltip has the audio length and the first twelve files by name. Hold it for two seconds to cancel. A finished row shows its own ×N beside its ✓. Changing the DSF rate or modulator makes the rows converted before count as not converted again. |
| **M** | Track memory: the rack, Headroom and Apodizing for this file — Declip, ISP, the Subsonic Filter and its corner, Adaptive Headroom, the Adaptive Apodizer, Hybrid-Phase, Continuous Alpha, TFS, XTC and its geometry. They come back when the track plays or converts. FS multiplier, resolution and GPU stay global. |
| **BIT-PERFECT** | The decoded file goes to the device untouched, without the rack or the volume. Switches while a track plays; works on radio too. |
| **Badges under the player** | One per stage of the rack. Lit means it is in the sound now; a thin bar under them fills while the rack switches in and goes when every stage is on. Chips beside them name the taps playing, the graphics card, M, and DISK for a converted file played from disk. |
| **Instant start** *(right-click menu)* | On (default): the sound starts at once and the stages switch in as they get ready. Off: every stage is prepared first. |
| **L** | Listening mode: the settings fold away, and the player and the list take the window. When the pointer leaves a playing player, the album cover shows with the artist, the album and the year. |
| **Ctrl+Shift+A** | The live analyzer: what you hear now. A row's right-click menu opens it on the file, or on its converted copy. |
| **Visualization** *(right-click menu in listening mode)* | Scenes by name, the album cover, or off; Spectrum bars, Full screen, Picture delay (per output device), and the Studio for writing your own scene. |
| **?** *(in the head)* | A short tour of the window, zone by zone. It is offered once, at first start. |
| **COMPACT \| LIBRARY** *(in the head, or Ctrl+L)* | The narrow window, or the wide [Library window](#the-library-window) with the media library, Queue \| Sound and the player across the foot. |
| **Format** *(beside the device button)* | Opens the output format panel: PCM or DSD, the DSD rate (DSD64–DSD256 over DoP; on an ASIO device natively, DSD512 / DSD1024 too) and the modulator, presets Auto / Max / Light, Your DAC, the All modes table. *Re-check this PC* in its foot checks again what this machine can run. |
| **CPU n · GPU n · RAM n** *(at the head's left)* | The app's own load and memory, every second; click for the last hour. |

How a chain is prepared, what each badge state means and how the graphics card
is chosen: [docs/19 — The Player and Internet Radio](docs/19-player-and-radio.md).

## The Library window

<p align="center"><img src="docs/media/shot-library-2240.webp" width="820" alt="The Library window at FS16: the sections and tools on the left, the albums with HI-RES and DSD chips in the middle, the queue on the right, and the player across the foot with the track's amplitude on the seek bar"/></p>

**LIBRARY** in the window's head (or Ctrl+L) turns the window wide and
resizable; **COMPACT** brings back the narrow one. A fresh install opens in
Library, and so does the update to 2.1.0; after that the app opens in the look
it was closed in. The first time, a two-step tutorial points at the switch.

On its first start the app looks over the outputs plugged in and picks one: a
DAC it knows, else another USB output that takes more than 48 kHz and no less
than the system default, else the system default. FS is set to the highest
that output takes, ×16 at most (×8 when its rates are not known). Nothing is
played for it, a notice names the choice, and both can be changed.

- **The middle** is the media library: Albums, Artists, Genres, Folders and
  Playlists, a search, HI-RES / DSD and genre chips, the sort, covers or a
  list. Back and Forward go along the path in the head; albums and tracks have
  a right-click menu. A section comes back as you left it. Copies of a track
  are grouped under one with **×N** (the **Dupes** switch shows them), and the
  Organizer's **Duplicates** tab moves spare copies to the Recycle Bin.
  **My Top** and **Recently added** sit beside them (a play counts after 30 s
  of sound). Every track row is the same everywhere: Play, which turns into
  Pause at once, Convert, the menu, and three badges — the file's format, its
  sample rate (bits/kHz for PCM, the DSD rate, kHz for MP3 and AAC) and its bit
  rate. **Discovery** heads the list ([Discovery](#discovery)); the **Organizer**
  is among the tools ([Organizer](#organizer)).
- **The library knows a track by its sound** (2.4.0): a file renamed, moved or
  replaced in another format is known again, and its plays and playlist rows
  follow it. In the background each track is looked up in MusicBrainz, and the
  lists show its title and artist from there (sure matches only; files and
  tags are not touched). **Upgrade** in a track's menu, and **Upgrade all** on a
  playlist or an album, fetch a better copy of the same recording from
  Soulseek into the old file's place, the old one going to the Recycle Bin.
- **A playlist is edited on its page** (2.4.4): **Remove from playlist** in a
  track's menu, rows dragged to a new place, files and library folders dropped
  where you want them. A file outside the music folders is marked **EXT**.
- **The playlist goes on where you stopped** (2.4.2): at the next start the
  last track is selected and ready on pause at the second you left it; Play
  goes on from there.
- **The right** holds the list as **Queue** and the rack as **Sound**.
- **The foot** is the player across the window: the seek bar draws the
  track's amplitude, and the track's conversion (CONVERTED, a Convert button,
  its progress) and the playlist it plays from sit beside it. A panel there has
  two tabs, **DOWNLOADS** and **CONVERTING**, with percentages; it folds away
  when empty.
- **Conversions match the player** (2.4.3): a file is made at the rate and FS
  the player uses on your DAC and at the player's level, written under a
  `.part` name until it is checked, and a track already made with the current
  settings is not converted again. **Convert as** in a track's menu makes the
  format picked with the player's other settings.
- **Tools** under the sections open as pages in the middle, with **Back**:
  **Conversions** — every converted file under its original, its versions as a
  tree by kind, the space they take as a bar by kind, a search and a sort; a
  version plays from the second the original is at, the output switches to its
  kind and comes back after, and a version can be deleted (also from a track's
  menu: **Delete converted version**, one or all). A running conversion can be
  cancelled there and in the foot's **CONVERTING** tab. **Visualizer** — the
  chosen scene large, full screen if you like, with the Studio inside.
  **Soundstage** — the track's instruments on a stage, moved while it plays
  ([Soundstage](#soundstage)). The **Analyzer**, **Cue Consistency**,
  **Crosstalk Cancel** and the **Equalizer** open there too.

The streamer's remote on a big screen with a mouse is this same window
([Aura Streamer](#aura-streamer)).

## Discovery

<p align="center"><img src="docs/media/shot-lib-discovery-genre-1600.webp" width="820" alt="Discovery in AuraEngine's Library window: the world chart with Play and Download on each track, a track asked to play coming from Soulseek with its quality, size and speed, a track already in the library with its format and length, and the downloads panel"/></p>

**Find the music you do not have yet** (new in 2.3.0, free; «Открытия» in
Russian). **Library → Discovery**, the first entry on the left, and the same
page in Aura Streamer's remote.

- **Open data.** What the world plays now (Apple Music's Top 100: Global), what
  a country plays, a genre's top (Apple Music's chart of it; the US one for all
  countries), search, artist and album pages and similar
  tracks — from [ListenBrainz](https://listenbrainz.org/) and
  [MusicBrainz](https://musicbrainz.org/), asked anonymously, covers from the
  Cover Art Archive.
- **Your library knows it.** Every row is the Library's own track row: a track
  you have shows its format and length and plays through the whole rack.
- **Download from Soulseek** (optional, a free account in one click or your
  own): the best-quality copy a peer will send — hi-res and DSD first, only
  standard sample rates from 44.1 kHz up — from the peer likely to send soonest,
  filed into your music folder as `Artist / Album / Title` with its cover. The
  download queue runs in the app (and the streamer) itself, so files keep
  arriving with no page open; up to five at once. A playlist row whose file is
  gone has **Restore**.
- **Play a track you do not have** (2.4.0): **Play** next to **Download**
  starts the track while it is still coming in from Soulseek, once the download
  is sure to stay ahead, with a seek bar that fills as it downloads.
- **A Spotify playlist or album link** pasted into the search becomes a
  playlist of the same name: the tracks you have at once, the rest downloaded
  into their rows. Genres are one endless strip, here, in the albums and on
  the remote.
- **Your responsibility.** Aura is a player and a client: it hosts and
  distributes no music and checks no rights. What you download and share is up
  to you and the law where you live. Sharing is asked before anything is shared.

[The Discovery guide: privacy and responsibility](docs/26-discovery.md) ·
[Discovery on the website](https://aura-engine.app/discovery.html)

## Organizer

<p align="center"><img src="docs/media/shot-lib-organizer-1600.webp" width="820" alt="The Organizer in the Library window: the report of a run on a folder of badly named files, and the plan with each file's old and new place and the tags it gets, an album to check with its other releases"/></p>

**A music folder put in order by the sound of each file** (new in 2.3.0,
free). **Library → Organizer** fingerprints every file (Chromaprint, on your
computer), looks it up in AcoustID and MusicBrainz, and shows a **plan** before
anything moves: `Album artist / Year - Album / NN. Title`, singles and
compilations apart, with tags and covers. Sorting renames and tags files through
their own format's tag; the audio is checked before and after and never
changed. **History** undoes any album; emptied folders go to the Recycle Bin.
**Duplicates** is its tab.

[The Organizer guide](docs/27-organizer.md) ·
[The Organizer on the website](https://aura-engine.app/organizer.html)

## Soundstage

<p align="center"><img src="docs/media/shot-lib-soundstage.webp" width="820" alt="The Soundstage page in the Library window: a track's instruments as glowing objects on a stage, the drum kit opened into its pieces, the list of instruments with meters, the chosen instrument's settings, and the room, echo and stage controls under it"/></p>

**A track's instruments on a new stage, live** (new in 2.2.0, free).
**Library → Soundstage** takes the track that plays apart into its
instruments — vocals, drums, bass, guitar, piano, other, and the residual the
separation gave to no instrument; with a graphics card (Windows) the drums open further
into the kit (kick, snare, toms, hi-hat, ride, crash and the rest) — and puts
each one on a stage in front of you. Drag the voice nearer, the guitar to the
left, the piano further back, and hear it while the track goes on.

- **Mono records become stereo.** Every instrument starts in the middle; a
  style or your own moves give each its place, with a room and an echo behind.
- **Stereo records can be rearranged.** Every instrument starts where the mix
  put it, with its own width; a moved one is turned to its new place as a
  whole, its power kept.
- **The stage:** left to right is where an instrument stands, up the stage how
  far away (quieter, darker, more of the room). Drag to place, wheel for width,
  Shift + wheel for a stereo instrument's own image, double-click to the middle.
  Each instrument has Position, Distance, Width, Own image, Volume, Low cut,
  Micro-delay, Room and Echo sends, Mute and Solo; the whole scene has a Room,
  an Echo (timed from the tempo) and the Stage's depth and output.
- **Styles** place everything from the track's own measures — As recorded,
  Modern, Early stereo, Live, Gentle. **Original** (A) plays the record as it
  is, **Mono** (M) folds the scene to one channel, **Mirror** swaps the sides.
- **Live, on top of the rack.** What plays is the track itself plus the
  difference the scene makes, added after the rack's filter in blocks of about
  6 ms: a scene left in place is the track sample for sample, a move is heard
  about half a second later, and the FIR filter, Hybrid-Phase and DSD go on as
  before.
- **Kept per track.** A track plays its scene again whenever it comes up, with
  **STAGE** among the player's badges; a conversion made with it on bakes the
  scene into the file (`AURA_STAGE`).

It needs the instruments pack (Library → Visualizer → Instruments) and runs on
Windows, Linux (x86_64) and macOS (Apple Silicon); a song is taken apart in
about a minute on a graphics card (Windows), in a few minutes on the CPU (Linux
and macOS always), and keeps playing as it is meanwhile.
[How Soundstage works](docs/25-soundstage.md) ·
[Soundstage on the website](https://aura-engine.app/soundstage.html)

## Aura Streamer

<img src="docs/media/shot-streamer-phone-760.webp" align="right" width="260" alt="Aura Streamer's remote on a phone: the settings strip, the library with search, tabs, genre chips and album covers, the player and the meters below"/>

**The engine on the computer next to the DAC, played from a phone.** Aura
Streamer is AuraEngine without a window: one small program that plays through
the same engine, the same filters and the same rack as the desktop app, and is
controlled from a browser on a phone, a tablet or another computer at home —
nothing to install on the phone. Nothing in the chain is simplified for the
remote.

- **The web remote:** the player and the queue, a library of your music
  (albums, artists, genres, folders, search, covers), Discovery, the app's
  windows as pages, full screen on a phone. Downloads and conversions run in
  the streamer itself, so they go on with the page closed.
- **The meters keep time with the DAC:** they come in blocks on the streamer's
  own clock, so the Hybrid-Phase lamp and graph on the phone move with the
  sound.
- **A UPnP AV and OpenHome renderer,** for the control points you already use.
- **It makes its filters itself, as the app does,** and the streamer updates itself from a
  button in the remote, its signature checked with the app's key.
- **Home network only, plain http.** Unzip it anywhere and run it.

[Download for Windows, Linux or macOS](#download) · [docs/23 — Aura Streamer](docs/23-aura-streamer.md) · [**try the remote live**](https://aura-engine.app/#streamer) on the site (a silent demo in your browser)

<br clear="right"/>

<p align="center"><img src="docs/media/shot-streamer-tablet-2200.webp" width="820" alt="The remote on a tablet: the app's Library window, with the sections at the side, the albums, the queue and the player across the foot"/></p>

## DSD

From 1.7.0 the player sends DSD to a DAC that takes it. Pick the device in
exclusive mode, open the output format panel beside it, take the **DSD** tab
and set the rate — **DSD64**, **DSD128** or **DSD256**. The chain runs as for PCM, up to the DoP carrier
rate (176.4, 352.8 or 705.6 kHz), and a sigma-delta modulator turns it into
the DSD stream, which goes out as **DoP** — DSD packed into 24-bit PCM —
through WASAPI exclusive. Your DAC must accept DoP at that rate.

**Native DSD through ASIO (from 2.0.3, Windows).** Choose your DAC's own ASIO
driver in the device list (Chord ASIO, for example) and the DSD stream goes
out natively, in the driver's DSD mode — DSD bytes, not DoP words. That adds
**DSD512** and **DSD1024**, offered for an ASIO device only: the chain runs at
×16 and the modulator interpolates the rest. A driver without a DSD mode gets
DSD64–DSD256 as DoP over its PCM stream (`AURA_ASIO_DOP=1` asks for DoP even
when the driver has a DSD mode).

**48 kHz family tracks (from 2.0.4).** A 48, 96 or 192 kHz track goes out at
the 44.1 kHz family's DSD rate by default (DSD128 = 5.6448 MHz), which every
DSD DAC takes: the filter still runs at the track's own family, and a short
polyphase step (147/160) before the modulator moves it over. **48 kHz DSD for
48 kHz tracks** in the output format panel keeps the 48 kHz family's rate (DSD128 =
6.144 MHz) for a DAC that takes it.

**Which modulator.** The panel's **Auto** preset takes the best modulator that
runs freely on this PC at the chosen rate; leave it there unless the machine
is busy. **Max** takes the best it can run even if heavy, **Light** the
lightest. Noise plus distortion in the 20 kHz band:

| Modulator | DSD64 | DSD128 | DSD256 |
|---|---|---|---|
| SDM9 LA *(9th order, look-ahead; from 2.0.4 at DSD64–256)* | −170.5 dB | −190.2 dB | −201.3 dB |
| SDM7 LA+ *(look-ahead, deeper)* | −158.8 dB | −180.2 dB | 3.5 dB below SDM7 LA |
| SDM7 LA *(look-ahead)* | −151.1 dB | −172.7 dB | −187.4 dB |
| SDM7 | −138.9 dB | −160 dB | |
| SDM5 | −121 dB | −138 dB | |

SDM9 LA is heavier than SDM7 LA; when the CPU cannot keep up, the player falls
back to SDM7 LA. Since 2.0.4 SDM7 LA+ runs at DSD256 too (4 dB quieter than
SDM7 LA in silence) and is about 3× lighter at DSD64/128 on CPUs with AVX2 and
FMA. **All modes** in the panel shows every modulator at every rate in % of a
core per channel: green runs freely, amber is heavy, red is too heavy for this
PC — a too-heavy mode can still be picked to try anyway. If the PC falls
behind while playing, the encoder steps down to a lighter modulator and says
so. The check of what this PC can run brings the core up to full clock, keeps
the best result between starts and waits 10 s after start; from 90 % of a core
per channel a mode counts as too heavy.

**DSD files.** DSF and DFF play through the chain like any other file. In
BIT-PERFECT they go out as they are, over DoP at their own rate (natively on
an ASIO device), bytes untouched, and start at once. The converter writes **DSF from DSD64 to
DSD1024** with any modulator, including the slow *Trellis* kinds the player
cannot run.

**Limits.** WASAPI exclusive carries DSD over DoP only, up to DSD256; native
DSD and DSD512/DSD1024 need an ASIO driver (Windows only). DSD512 and faster
files play as PCM; no DFF export.
Verified on a Chord Mojo 2. Everything else, with the full modulator table:
[docs/20 — DSD](docs/20-dsd.md).

## Internet radio

<img src="docs/media/shot-radio.webp" align="right" width="300" alt="The radio: Featured, Favorites, Recent and Search above the station list — Radio Paradise, Rondo Classic"/>

**F / R** at the head of the list switches it to the radio: featured stations,
your favorites and the ones you played recently, a search of the
[Radio Browser](https://www.radio-browser.info/) catalog — tens of thousands of
stations by name, genre, country, language and format, sorted by name, votes,
plays or quality, and filtered down to lossless or a minimum bitrate — and a
field for any stream's address. On a stream the player keeps play and stop
only — another station is a click in the list — and the title of what is
playing changes when you hear the new song, not when the server announces it.

It plays MP3, AAC and HE-AAC, FLAC (also in Ogg), Vorbis and Opus, from plain
HTTP streams, .pls and .m3u playlists and HLS. HE-AAC and Opus are decoded
inside the program, so they play on every edition of Windows. Streams at 44.1
or 48 kHz and their multiples are upsampled; an encrypted HLS stream does not
play. A service that does not allow third-party players is left out of the
catalog.

A live stream has no whole track, so the two stages that need one stand down:
Declip and the Adaptive Apodizer are grey on a stream. Everything else runs as
the stream arrives — DC removal (as a 2 Hz high-pass), ISP, the Subsonic
Filter, the phase engine (Hybrid-Phase and Continuous Alpha from the first
sound), XTC and the output limiter — and Adaptive Headroom decides on the
stream's first ten seconds. **Long filters do not make a stream wait.** A
linear-phase filter needs half its length of signal ahead of it — 42 s at 30M
taps and FS×8, which no broadcast can give — so a stream plays a version of
the same filter that looks 50 ms ahead: the same magnitude and stopband, linear
phase up to 20 kHz and minimum phase in the last kilohertz under the wall. It
is derived from the shipped filters the first time a length plays on a stream,
and kept beside them.

When the connection drops, the player reconnects, finds where the new
connection repeats what it already has, and skips the repeat, so the music goes
on without a seam. The buffer starts at 8 seconds and grows when the network
leaves it empty. The server's clock and the DAC's never quite agree; the player
keeps the buffer within a second of where it should be by dropping or repeating
a few milliseconds in a quiet place, with nothing resampled. **BIT-PERFECT**
works on a stream too: a FLAC station reaches the DAC at its own depth, a lossy
one as the widest integer format the device takes.

Upsampling cannot add what the codec removed: a 128 kbps MP3 stream stays a
128 kbps MP3, played through a better reconstruction filter. Stations that
stream FLAC are where the rack has the most to work with. Details:
[docs/19 §2](docs/19-player-and-radio.md#2-internet-radio).

## The ASIO input

<img src="docs/media/aura-input-listening.png" align="right" width="300" alt="The input view: VBCABLE_AsioBridge playing 48 kHz, 32-bit, 2 channels into Aura Player, with the switch to the input and Remove driver below"/>

**F / R / I** — the view button at the head of the list has a third view. **I** is the
input: **Aura Player ASIO**, a virtual ASIO device. In any player that can send
its sound to an ASIO device — foobar2000, JRiver, HQPlayer, Roon — choose it as
the output, press play, and the music goes through Aura Player's rack to your
DAC, at the output rate and with BIT-PERFECT if you switch it on. Windows only.

The input view is one card, from what is happening:

- **Install driver** — the driver is installed once, with one elevated command
  (Windows asks for permission). **Update driver** appears when this Aura Player
  brings a newer one; **Remove driver** is at the foot of the view.
- **Waiting for a player** — the card says where to choose the device in
  foobar2000, JRiver, HQPlayer and Roon.
- **Listen** — a player is playing and Aura Player is not listening to it yet.
  The switch **Switch to the input when a player starts playing** does it for you.
- **Listening** — the player's name, what comes in (`48 kHz · 32-bit · 2 ch`),
  *Playing* or *Paused*; the strip says the player's name and INPUT, and the
  rate the rack plays it at.

The driver takes two channels at 44.1 to 768 kHz and works with 64- and 32-bit
players. A change of rate in the player is followed. The sound comes out of
Aura Player about 2.3–2.6 s after the player that plays into it (1.5 s without
the Subsonic Filter), so a pause or a seek in the player is heard that much later.

<img src="docs/media/aura-input-waiting.png" align="right" width="300" alt="The input view when a player plays but Aura Player is not listening: 'VBCABLE_AsioBridge is playing — Aura Player isn't listening to it', with the Listen button"/>

### Spotify, or any Windows program

A program with no ASIO output of its own can reach the input through two
third-party programs from VB-Audio, a *Hi-Fi Cable* and an *ASIO Bridge*
([VB-Audio Hi-Fi Cable & ASIO Bridge, download](https://vb-audio.com/Cable/index.htm#DownloadASIOBridge) —
donationware, Windows; they are not part of AuraEngine, and what they do and
how they behave is theirs). The way it runs:

1. Install it: run the setup as administrator, then restart Windows.
2. Install the driver in Aura Player's **I** view, if you have not.
3. In Windows sound settings, or in the program (Spotify and others), play to
   **Hi-Fi Cable Input**.
4. In ASIO Bridge, choose **Aura Player ASIO** and press **ASIO ON**.
5. Play. The view shows *VBCABLE_AsioBridge*; press **Listen** if it does not
   switch by itself. Aura Player picks the sound up there and plays it through
   the rack.

<img src="docs/media/aura-asio-bridge.png" width="460" alt="VB-Audio ASIO Bridge's control panel: input 48000 Hz 24-bit, ASIO device Aura Player ASIO, buffer 2048"/>

The panel above is one working setup: the Cable's input at 48 kHz and a buffer of
2048. Spotify → Hi-Fi Cable (48 kHz) → ASIO Bridge (32-bit) → Aura Player ASIO
→ the rack → the DAC is the chain this was heard on.

The driver is licensed GPL-3.0-only, the protocol between it and Aura Player
MIT; the player stays under PolyForm Noncommercial. Details:
[docs/19 §6](docs/19-player-and-radio.md#6-the-asio-input).

## The analyzer

A window of its own. **Ctrl+Shift+A** opens it on what you hear now; a row's
right-click menu opens it on the file as it is, or on its converted copy. It
measures three signals side by side — **S**, the source; **B**, the source
after the rack's repair stages, before the filter; **O**, the output of the
whole chain, from a pass over the entire track — with integrated, short-term
and momentary loudness, LRA, true peak (BS.1770 and the engine's own 4×
reading), DR, RMS, clipping runs and overs, DC offset, and what lies above and
below the audio band.

![The analyzer open in the centre of the Library window on a playing track: live loudness, true peak, PLR and DR for the source and the output, and the spectrum with the filter's own response drawn over it](docs/media/shot-lib-analyzer.webp)

The spectrogram — a 4096-point FFT at 44.1/48 kHz with a Kaiser window, 512
logarithmic bands from 5 Hz to Nyquist (below about 40 Hz from a 3 s window),
three resolutions blended; Log, Lin, Mel and Bark scales, four colour maps —
compares the signals directly: S | O, O − S (blue quieter, red louder) and
B − S, with a readout in Hz, note name, level and time. Shift-drag on it
selects a stretch, and the table measures that stretch alone. The spectrum, the
loudness history, the waveform (down to single samples, following the playback,
with the peaks of S and O read under the pointer), a histogram and a stereo
view with a vectorscope and correlation have tabs of their own. The numbers
copy as text in the formats forums use for DR and true-peak reports, or save as
TSV; the loudness history saves as CSV, and any view as PNG. The whole-track
passes run only while the analyzer is open, so playback without it costs no
extra CPU. On a radio stream it measures the stream as it came in (S) and the
output (O) live, totals them for the song playing and for the session (↺ starts
it afresh), lists the songs heard, and shows how far the stream's spectrum
really reaches — an MP3 at 128 kbps ends near 16 kHz, a lossless stream reaches
half its sample rate. Its views keep what has played — about three minutes of
the spectrogram, 30 minutes of the loudness and of the waveform, with a minimap
— and follow the live edge until you zoom in or look back; the histogram and
the stereo view give the song's and the session's, and the stream's loudness
saves as CSV. In BIT-PERFECT one set of numbers stands for both: the output is
the source.

## Visualizations

In listening mode the player can draw the music. A scene is a GLSL shader in an
`.aura-vis` file: 19 come with the app, and the **studio** (Visualization ›
Studio…) edits them, tunes their settings with sliders and saves new ones. It
takes Shadertoy's multipass shaders — one pasted in keeps its author, link and
licence — with the album cover as one of the inputs. Because the player renders
a few seconds ahead of what you hear, a scene can see what is coming: it can
show a kick on its way and have it land as it sounds. How to write one is set
out in the specification that comes with the app,
[`AURA-VIS-SPEC.md`](desktop-app/src/vis/AURA-VIS-SPEC.md).

Most scenes draw the whole mix — its spectrum, beats and loudness. Three, the
ones **with instruments** (Stage, Lineup, Diamond Dust Stage), draw each
instrument of the song on its own: the kit piece by piece, the bass, the voice
and the rest, with their hits and notes. They need a pack of models the app
does not carry — 282 MB, downloaded once when such a scene is first chosen,
and checked file by file before anything in it is used — and each track is
analysed once, in the background, and kept; on an RTX 4090 a four-minute track
takes 15–25 seconds. The separation wants a graphics card with 3 GB of video
memory free; without one the CPU does it, and the drum kit is then told apart
only by its bands. On a radio stream the instruments are found as the stream
plays: it is taken apart on the graphics card a little ahead of what you hear,
so they come a few seconds after a station starts, and each song's picture
gains instruments as they join in. The kit comes piece by piece — the toms and
the cymbals once they play — where the card has room for the drum network
beside the separation (about 1.5 GB more of free memory); otherwise it is kick,
snare and hi-hat taken from the drums' sound. Every instrument but the drums
has its notes about two seconds before it sounds, and on a file and a stream
alike it flashes on its strong notes. At first the notes of the guitars, the
keys and the rest go to their places by pan; once their source has played some
forty strong notes in the song, it is split into its instruments by their
notes, as on a file, and each place is taken over by the instrument nearest to
it, which keeps its slot and changes its colour once. Until the instruments are
there, the scene draws the mix and says so ("Separating instruments…"); without
a graphics card, or without enough of its memory free, it shows the mix and
says why.

<p align="center">
<img src="docs/media/shot-lib-visualizer.webp" width="800" alt="The Visualizer open in the centre of the Library window: the Tunnel scene on a playing track, with its settings beside it"/>
</p>

**Picture delay**, per output device, holds the bars and the scenes back by the
time a DAC's own filter or active speakers add and Windows does not report.

## Aura EQ

<img src="docs/media/shot-lib-eq.webp" align="right" width="400" alt="Aura EQ open in the centre of the Library window: a headphone profile on the graph over the live spectrum, the list of bands, the gain modes and the Speakers box with a balance and a delay"/>

An equalizer of your own, as the last unit of the rack's Output zone — a
headphone to its target curve, a room, or a taste. **Off by default; with it off
the output does not change by a single bit.** Click the unit to switch it;
right-click → **Edit EQ…** (or the **SET** key) opens the window.

[**▶ Try the live demo**](https://aura-engine.app/#top)

- **Up to 24 bands** — bell, shelves, tilt, cuts of 6–96 dB/oct, notch, band-pass.
  Point at the graph and a preview shows the band a click adds there (a cut at
  the edges, a notch at the floor, a shelf at the curve's ends). Drag a band;
  Shift for fine steps, Alt to hold one axis, Ctrl to drag Q; the wheel sets Q,
  Ctrl-wheel the gain, and on a cut the slope; Alt-click bypasses a band.
  Select several (a rectangle, Ctrl/Shift-click) and move them together. A
  floating panel takes typed values — `2k`, `A4`, `C#2+13`. The dB scale
  (±3/6/12/30) grows while you drag; the frequency axis zooms and pans; arrows,
  Tab, Ctrl+A and Del work from the keyboard. Undo/Redo, A/B.
- **Spectrum before and after** — the window draws the music under the curve,
  the spectrum before the EQ and after it, with range, tilt and peak hold.
- **Gain** — **Manual** (the default: only the output level, ±30 dB),
  **Auto** (about as loud with the EQ on as off, by K-weighted loudness) or
  **Safe** (lowered by the largest boost plus 0.5 dB, so it cannot clip). A
  **CLIP** light shows overs in the player.
- **Presets** — Flat, Warm, Bright, Bass boost, Loudness, Vocal, De-harsh,
  Acoustic, and your own.
- **Headphone profiles** — AutoEq, Equalizer APO, REW and squig.link
  ParametricEQ text, as a file or pasted; **Find headphones** searches the
  AutoEq database (MIT) with the recommended measurement first and downloads
  only when you press the button; export to APO text. A GraphicEQ file is
  recognised but not applied.
- **Room filter** — your own impulse responses as WAV files from REW, rePhase or
  Acourate: 16/24/32-bit or float, one stereo file or a left and a right one,
  for each sample rate you play at. The file of the output's own rate plays as
  it is, else the nearest one is resampled. It is convolved in 64-bit in front
  of the bands with its phase kept, and has a switch of its own; presets
  neither keep nor bring it. The player's sound comes later by the filter's own
  delay; a render has that delay taken out. In the streamer it is the same
  window in the remote.
- **Live and exact** — in the player a change is heard at once, with no rebuild
  of the chain and no click (30 ms crossfade): the EQ, the speakers and the
  volume act after the second or so the player renders ahead, one output
  period at a time. Off, or on with a flat curve, it does not touch a single
  bit. The converter runs the same EQ
  code before dither; the stamp records `EQ`, and a file with
  the EQ baked in plays without the live EQ on top. In the player, overs after
  the EQ are clipped at full scale, counted and lit on CLIP; the converter
  measures its true-peak ceiling after the EQ, so a render holds the target
  and never clips. BIT-PERFECT bypasses it.
- **Analog-matched bands** — bells, shelves, tilt, notch and band-pass follow
  their analog curve up to Nyquist (a 16 kHz bell no longer loses 2–4 dB at
  the top at 44.1/48 kHz); cuts stay Butterworth, −3 dB exactly at the corner.
  Renders with the EQ made before this math read as "convert again".
- **Speakers** — for an uneven room: a **balance** (L/R, or M/S to make the
  sound wider or narrower) of up to 30 dB that only lowers, and a **delay** of
  one channel up to 30 ms (about 10 m) for a speaker nearer to you than the
  other; the field takes a distance too (`L70cm`). **Distances…** works the
  delay (and, if you ask, a free-field balance) out from your distances to the
  tweeters, in cm, m, in or ft, at the room's temperature. They belong to the
  room: presets neither keep nor bring them, and they have their own Reset.
  The EQ's power switch turns them off too, unless **Keep with EQ off** is on;
  the EQ unit in the main window then shows **SPK**. A render takes them only
  with the converter's EQ switched on.

<br clear="right"/>

The listening-geometry window of [crosstalk cancellation](docs/18-dsp-stages.md#xtc--crosstalk-cancellation)
opens from the same **SET** key on its own unit:

<p align="center">
  <img src="docs/media/shot-lib-xtc.webp" width="640" alt="Crosstalk Cancel open in the centre of the Library window: the listening geometry, with the speaker span, the distance back to the speakers and the head width"/>
</p>

## Original Ambience — the recording's own space

New in 2.6.0. A hall answers every note with an echo that reaches your two ears
differently, and that difference is much of what you hear as space. A pair of
speakers, or a narrow mix, plays it smaller than the hall gave it. The echo is
still in the recording. **Original Ambience (AMB) brings it out:**

- **Remembers where the instrument stands.** While a sound is at its peak, the stage
  notes its place between left and right, in each small piece of time and frequency.
- **Listens to how it dies away.** An instrument fades in its own place. An echo
  spreads away from it. How far counts as an echo is taken from the recording itself:
  each fade is compared with the usual ones of the same track.
- **Adds nothing of its own.** What it adds is the recording's own left/right
  difference, by the share that is echo: as much goes to the left as is taken from the
  right, so the sum of the two channels stays the same. No reverb, no delay, no noise.
- **Passes mono and silence bit for bit**, and leaves alone an echo that is the same
  in both channels: there is nothing in it to open.

The slider on its button has three steps: **Minimal**, **Normal** and **Strong**. It
works in the player, on radio, in the streamer and in the converter, where the file
name says `AMB`. Strong can make some recordings sound slightly watery.

How it works, with its limits: [docs/18 — AMB](docs/18-dsp-stages.md#amb--original-ambience) ·
what it builds on: [docs/22](docs/22-spatial-science.md#4-original-ambience-what-it-builds-on)

## Cue Consistency — a real place for every panned source

New in 2.0.0. A studio pans a guitar to the left by making it **louder** in the
left channel — that is all. A real guitar on your left does more: it reaches
your left ear **first** (up to about 0.7 ms) and your right ear **in the shadow
of your head**, its highs darker. Your hearing uses all three cues, and when
they disagree — through headphones, or through speakers with crosstalk
cancellation — the source sits inside your head or nowhere in particular.

<p align="center">
  <img src="docs/media/cue-explained.svg" width="900" alt="Left: a pan-pot mix gives the guitar panned left only a level difference, both ears hear it at the same moment. Right: a real source at that angle reaches the near ear first and the far ear later and darker, around the head. CUE turns the first into the second."/>
</p>

**CUE completes the missing cues for the angle the mix already gives each
source.** It does not invent a place; it reads the one that is there:

- **Reads the pan** band by band, from how L and R move together, so a
  guitar, a voice and a piano each get their own angle — even playing at once, and
  since 2.6.0 even on the same notes: one band can hold several sources.
- **Adds the time difference** as a true delay of the far ear at every
  frequency, so the attack moves with it and no echoes appear, and the
  **head shadow** of a rigid sphere for the highs.
- **Keeps the loudness:** it turns each source between L and R instead of adding
  gain, so on and off play at about the same level. Like XTC, it deliberately changes the sound.
- **Leaves alone** what has nothing to fix: a mono track or a recording with
  natural cues passes **bit for bit**, and diffuse ambience is not touched.
- **With XTC or without:** without XTC it works over the whole range and is heard
  clearly on speakers as well as on headphones; with XTC after it, it works where
  XTC works, from 150–300 Hz up. **Leave as recorded below** (80–1000 Hz, off by
  default) keeps the bass as the mix has it.

**CUE** is on in the rack of a fresh install, without XTC. Open its **SET**: the
**Cue window** shows the stage as CUE reads it — each source a column of its
own sound, solid where it sounds now and in strips where the speakers alone
would put it — with an A/B against the dry signal at the same level (key **B**)
and **Stage width** (30–90°) to set how far apart the sources stand. Every
control has an **(i)**, and the window has its own tour.

<p align="center">
  <img src="docs/media/shot-lib-cue.webp" width="640" alt="Cue Consistency open in the centre of the Library window on a playing track: the stage as CUE reads it, each source a column at its angle, the pan-pot confidence meter, A/B, With XTC or Without XTC, and the controls under it"/>
</p>

How it works in detail: [docs/18 — CUE](docs/18-dsp-stages.md#cue--cue-consistency) ·
the hearing research it rests on, with sources: [docs/22](docs/22-spatial-science.md)

## The Hybrid-Phase engine — why this exists

<p align="center">
  <img src="docs/media/hybrid-phase.gif" width="780" alt="Animation: a conventional linear-phase filter pre-rings before every attack; AuraEngine's Hybrid-Phase detects the attack, switches to the minimum-phase render at a zero crossing, and the attack lands clean."/>
</p>

> **New in 1.9.5.** Hybrid-Phase was reworked, and a track with it sounds new:
> the onset detector reads the magnitude of the percussive part (a kick no
> longer holds quiet plucks below the threshold); a dense texture of pads and
> synths stays in linear phase unless something really rises out of it; with
> the instruments pack, the kick, snare and hat lists of the whole track are made
> before the sound, so a kick buried under a wall of synths is still caught —
> in the player and the converter alike; HP plays at the level of HP off (it
> used to be 0.4–1.6 dB quieter); αHP no longer dips the top octave; and a chain that cannot keep real time now
> holds the sound cleanly instead of stuttering. It is
> one two-row unit in the rack — a lamp in step with the sound, a sensitivity
> slider and a live view of the last two seconds — and while it prepares a
> track, the unit shows a progress bar with the percent.
> [Try the live demo](https://aura-engine.app/#top) · renders made with HP before 1.9.5 need converting again.

<p align="center">
  <img src="docs/media/shot-hp-prep.webp" width="440" alt="The Hybrid-Phase unit while it prepares a track: strands pass through the block with a percent in the middle"/>
</p>

Every FIR filter forces a trade. **Linear phase** keeps inter-channel timing
perfect — the stereo image stays holographic — but it *pre-rings*: a faint
anticipatory smear arrives **before** every drum hit. **Minimum phase** hits
perfectly clean, but warps timing across frequencies. The industry's usual
answer is a fixed "intermediate-phase" compromise filter — which simply
carries a little of both flaws, everywhere, all the time.

**Hybrid-Phase refuses the trade.** AuraEngine renders the track **twice, in
full** — one complete linear-phase pass and one complete minimum-phase pass —
then a native-Rust HPSS transient detector decides, moment by moment, which
render you hear: linear phase through sustains and decays (imaging),
minimum phase through attacks (zero pre-ringing). The switch itself is
engineered to be inaudible:

- fires only at a **zero crossing of the mid signal**;
- **stereo-linked** — one switch plan applied to both channels at the same
  sample, so the image can never skew;
- 1 ms fade on a smooth curve + 20 ms anti-chatter hold;
- both renders aligned sample-exact via band-weighted group delay before
  blending.

**What the detector keys on, precisely.** It measures the rise of percussive
energy between analysis frames — the *start of a sound*. It does not measure
whether the filter would ring on this material; it knows nothing about the
transition band. On music the two coincide, because an attack is both a
beginning and a broadband event. On synthetic material they come apart: a
steady square wave with arbitrarily steep edges produces no trigger at all,
because nothing begins. So the honest name for the stage is *minimum phase on
attacks*, and there is a known blind spot in the first ~24 ms of a file — both
are written up, with the numbers, in
[docs/06-hybrid-phase-proof.md §1](docs/06-hybrid-phase-proof.md).

This technique was invented for AuraEngine. We are not aware of any other
converter that does content-aware switching between two complete phase
renders — if you know one, open an issue: we would genuinely love to compare
notes. The verification methodology is documented in
[docs/06-hybrid-phase-proof.md](docs/06-hybrid-phase-proof.md).

## The signal path

```mermaid
flowchart TD
    A["Decode<br/><i>Symphonia · FDK AAC for HE-AAC · f64, no clamp</i>"] --> B["DC block<br/><i>static mean or 2 Hz IIR</i>"]
    B --> C["Declip · ISP (optional)<br/><i>flattened peaks rebuilt ·<br/>intersample overs corrected</i>"]
    C --> S["Subsonic filter (optional)<br/><i>linear-phase FIR · 20 / 15 / 10 Hz</i>"]
    S --> D["Apodizer (optional)<br/><i>source forensics: measured ring cutoff ·<br/>fake-hi-res unmasking · min-phase Kaiser</i>"]
    D --> E{Path}
    E -->|Standard| F["Rubato sinc resampler<br/><i>512-tap sinc · ~−180 dB</i>"]
    F --> G["FIR post-filter<br/><i>Auto, made for each track · partitioned OLS ·<br/>CPU f64+Kahan or GPU DS</i>"]
    E -->|"Polyphase FIR<br/>(integer ratio)"| H["Multistage interpolation (default, 5M+)<br/><i>the long filter at the source rate ·<br/>short exact ×2…×32 interpolator, ≥210 dB<br/>(1M, custom filters, ×3/×6: single-stage polyphase)</i>"]
    G --> I["Phase engine (optional)<br/><i>Hybrid-Phase · Continuous Alpha</i>"]
    H --> I
    I --> AC["Original Ambience · Cue Consistency (optional)<br/><i>the recording's own echo · the cues of each place</i>"]
    AC --> X["XTC (optional)<br/><i>crosstalk cancellation · speakers only</i>"]
    X --> L["Output limiter · subsonic guard<br/><i>~1.5 ms dips at overs ·<br/>second subsonic pass</i>"]
    L --> J["True-peak ceiling<br/><i>4× Lanczos-4 · −0.5 dBTP or Headroom ·<br/>one gain per album with Album Level</i>"]
    J --> EQ["Equalizer (optional)<br/><i>Aura EQ · up to 24 bands · f64 minimum-phase ·<br/>bypassed in BIT-PERFECT</i>"]
    EQ --> K["Dither<br/><i>24-bit TPDF · noise shaped:<br/>Wannamaker-9 ≤48 kHz, per-rate shaper above</i>"]
    K --> M["FLAC encode<br/><i>native · 24-bit · streaming</i>"]
    M --> V["Bit-perfect verification<br/><i>re-decode · compare ±2 LSB</i>"]
    K -.->|"DSD output / DSF"| Q["Sigma-delta modulator<br/><i>SDM5/7/9 · look-ahead ·<br/>DoP or native DSD (ASIO) to the DAC, or DSF file</i>"]
```

Two conversion paths share the same preparation and output stages:

| | Standard path | Polyphase FIR path |
|---|---|---|
| Resampler | Rubato `SincFixedIn` (512-tap sinc), then the big FIR as a post-filter | The big FIR **is** the resampler. Since 1.7.0, from 5M taps up, it runs once at the source rate and a short exact interpolator (≥ 210 dB) finishes the ratio — [multistage](docs/21-multistage-upsampling.md); 1M, custom filters and ×3/×6 run as L sub-filters in parallel |
| Ratios | Any | Integer only (non-integer targets snap down: 44.1 kHz → FS8 gives 352.8 kHz) |
| Trailing padding | ~0.4 s of resampler zero-pad | None — output length is exactly input × L |
| Filter blobs missing | Post-filter skipped with a warning | Hard error (by design — no silent quality downgrade) |

The player runs this chain live: the source stages prepared ahead over the
whole track, then the polyphase FIR (multistage), the phase engine and the
output stages as it plays — and, for DSD output, the modulator after them. A detailed, beautifully rendered walkthrough of every stage lives at
**[aura-engine.app/docs.html](https://aura-engine.app/docs.html#path)**
(source: [docs/docs.html](docs/docs.html)), and the same material as plain
markdown starts at **[docs/README.md](docs/README.md)**. The engineering laws the DSP core is
audited against are in **[DSP_MANIFESTO.md](DSP_MANIFESTO.md)**.

## Build from source (Windows)

> Only needed if you want to change the engine. To *use* it, take the
> [download](#download) — there is nothing to install and nothing to compile.

> AuraEngine is developed and tested mostly on **Windows 11** (Windows 10
> should work but is untested). Since 1.9.0 the same source also builds on
> Linux and macOS (Tauri 2; ALSA `hw:` and CoreAudio output). The steps below
> are for Windows; on Linux install, besides Rust, CMake and Python,
> `libwebkit2gtk-4.1-dev libgtk-3-dev libxdo-dev libayatana-appindicator3-dev
> librsvg2-dev libssl-dev libvulkan-dev libasound2-dev libdbus-1-dev
> pkg-config build-essential`; on macOS, the Xcode command-line tools.

### 1. Prerequisites

| Requirement | Why | Notes |
|---|---|---|
| [Rust](https://rustup.rs/) 1.88 or newer (MSVC) | builds the app | fat LTO |
| [CMake](https://cmake.org/) 3.16 or newer | builds libopus from source | for the radio's Opus streams |
| [Python 3.10+](https://www.python.org/) with `numpy scipy mpmath soundfile` | generates the FIR filters | one-time step |
| WebView2 runtime | Tauri UI | ships with Windows 11 |
| Vulkan-capable GPU *(optional)* | GPU DS convolution path | falls back to CPU automatically — no adapter, or out of video memory; playback uses a discrete card only |

### 2. Clone and build

```bat
git clone https://github.com/ToxaDev/aura-engine.git
cd aura-engine\desktop-app
start.bat
```

`start.bat` compiles the release binary on first run and launches it.
Subsequent runs skip cargo entirely when nothing changed (instant start);
`start.bat --build` forces a rebuild, `--clean` wipes the build cache.
No Node.js, no npm, no Tauri CLI — the frontend is static HTML/JS embedded
into the binary.

### 3. Get the FIR filters (one-time)

Nothing to do: the app makes its filters itself. Each track plays through a
filter made as it starts ([Auto](docs/24-auto-filter.md)); the few small stored
ones are made at the first start, in about 15 seconds.

The same stored filters can be designed offline, in 128-bit precision if you
like, with the Python toolchain they were first made with
([fir-optimizer/README.md](fir-optimizer/README.md)). Files in
`fir-optimizer/output/`, or in the folder `AURA_FILTER_DIR` names, are used
before anything is made.

### 4. Convert, or play

1. Launch the app (`start.bat`).
2. In the strip at the top of the window, set the **FS Multiplier** (FS2–FS32).
   Resolution needs no setting: it is always Auto.
3. Optionally switch stages on or off in **Advanced DSP**, below the list —
   Subsonic Filter, Adaptive Apodizer, Polyphase FIR Resampling, Hybrid-Phase,
   XTC, Album Level and the rest — or **GPU** in the strip.
4. Drop files onto the window — they join the list. **C** on a row converts
   it, **Convert N** converts every row not converted yet, and **▶** plays a
   row through the same chain.
5. The output FLAC appears **next to the source file**, named like:

```
Track [AE · 44.1k→352.8k · AutoShift 212M · f64 · SUB15·AA·PFR].flac
```

The bracket lists the stages that ran, in the order they ran. A
`✓ VERIFIED` badge means the written FLAC was re-decoded and matched the
internal DSP buffer within ±2 LSB. A console window runs alongside the UI on
purpose — it is the engine's full audit log (filter resolution, hybrid-phase
coverage, true-peak decisions, verification results). It starts minimized;
the taskbar brings it up.

## Controls reference

The five main settings — FS Multiplier, Resolution, GPU, Apodizing,
Headroom — sit in a strip at the top of the window; a click on a cell opens
its control; GPU is Auto and only tells which card it found. Advanced DSP is below the list.

| Control | What it does |
|---|---|
| **FS Multiplier** (FS2/4/8/16/32) | Output rate = source family base × multiplier. 44.1 kHz family → 88.2/176.4/352.8/705.6/1411.2 kHz; 48 kHz family → 96/192/384/768/1536 kHz. FS32 (1.8.0) is for the player and for DSD output in the converter — a FLAC cannot hold it, so the converter refuses FLAC there. A source above 48 kHz keeps what it holds above the CD band: 96 kHz at FS8 is upsampled ×4, with the filter made for ×4. |
| **Resolution** (Auto S/Auto) | Always a filter made for the track that plays or converts, exactly as long as the track can use — [docs/24](docs/24-auto-filter.md). Auto S is the default; Auto is the same filter on the other grid. The number shown is its tap count, at the output rate. A down arrow beside it means this computer could not keep up and a shorter filter plays. The radio, which has no length, asks for 10M or 30M taps at its first start. |
| **Custom filter (.npy)** | In the Resolution cell. Load your own 1-D float64 coefficient file instead of the built-in matrix. |
| **GPU** (Auto since 1.9.8) | No switch: the converter uses the card when it has one; the player plays on the CPU while it keeps up with room to spare and moves to the card by itself when it cannot. The tooltip names the card and its memory; a click looks for it again. Runs convolution on Vulkan compute in DS precision. Automatically falls back to CPU (f64) when the adapter lacks `SPIRV_SHADER_PASSTHROUGH` (e.g. DX12-only), and when the card runs out of memory during a batch — per phase on the polyphase path, so the phases already on the GPU stay there. Playback uses a discrete card. |
| **Apodizing** (Off/Gentle/Moderate/Strong) | Static minimum-phase corrective lowpass at 20/19/18 kHz for CD-era sources. Locked off while the Adaptive Apodizer is on. |
| **Headroom** (Off/−0.5/−1/−3 dB) | The true-peak ceiling the finished render is normalised to. `Off` keeps the shipped −0.5 dBTP; −3 dB puts the output peak on −3.0 dBTP. A file already below it is left alone. Opens on −0.5 dB. |
| **Declip** | On by default. Rebuilds peaks a master flattened at full scale, by constrained AR interpolation with the rail as a lower bound. Stands down on runs shorter than 17 samples — that is a limiter, not a clipper — and, since 1.5.0, on MP3, AAC, Vorbis and Opus sources, whose overs are the codec's (tag `DC`). |
| **Intersample Peak Correction** | On by default. Finds true-peak overs above 0 dBTP with a 4× Lanczos scan and applies the smallest correction that clears them, skipping spans Declip has just rebuilt. At the end of the chain a limiter with ~1.5 ms dips trims the overs the reconstruction itself makes, so the whole file doesn't come down for a few milliseconds of peaks (tag `ISP`). |
| **Subsonic Filter** (20/15/10 Hz) | On by default, opening on 15 Hz. A linear-phase FIR high-pass at the source rate, running after the source repairs so a high-pass cannot tilt the flat tops they read: flat within 0.01 dB from the corner up, at least 100 dB down from half the corner to DC. Click the chip on the row to change the corner. It is there for speakers — infrasound and slow drift a disc can carry, which removing the DC offset does not touch — not as a sound improvement (tag `SUB20` / `SUB15` / `SUB10`). With Hybrid-Phase on, the switch points follow the filtered signal. Since 1.3.3 it runs a second time at the output rate, after the ISP output limiter, whose gain dips would otherwise leave a shelf of infrasound about 40 dB under the bass. |
| **Adaptive Headroom** | On by default. Decides whether to honour the Headroom setting on this file: keeps the shipped −0.5 dBTP when the source peak already sits below the target, or when ENOB says the master is a clean high-bit-depth one. Needs Headroom set to something other than `Off` — with nothing requested there is nothing to decide (tag `AHR`). |
| **Adaptive Apodizer** | Per-track source forensics: detects pre-ring and measures its exact frequency, unmasks fake hi-res via spectral-cliff detection and a mirror-image alias probe, and applies a corrective filter only on real evidence. Since 1.5.0 it stands down where its cutoff would sit at or above a lossy codec's wall, where it could only turn the phase (tag `AA`). |
| **Polyphase FIR Resampling** | On by default. The direct path: FIR-as-resampler at integer ratios, exact output length (tag `PFR`). Since 1.7.0 it is multistage from 5M taps up — the long filter at the source rate, a short exact interpolator for the rest; several times less CPU, the same sound (difference −204…−220 dBFS); the rungs of 100M and more play only this way. 1M, custom filters and ×3/×6 stay single-stage. For the old single-stage path everywhere: `"upsampler": "single"` in the settings file, or `AURA_MULTISTAGE=0` — [docs/21](docs/21-multistage-upsampling.md). |
| **Hybrid-Phase Blending** | On by default in a fresh install. Dual linear+minimum-phase convolution with transient-driven switching (tag `HP`, ~2× processing time). One unit in the rack with Continuous Alpha: a lamp lit in step with the sound, a sensitivity slider −3…+3 (how often it switches; a step other than 0 is in the file name, e.g. `HP+2`) and a live view of the switching. In the player, with the instruments pack, it also hears the drum kit (lists made before the sound), and the converter uses the same lists; the stamp records which detector made a render (`AURA_HP_NET`). |
| **Continuous Alpha** | On by default in a fresh install. Replaces Hybrid-Phase's hard switch with a per-sample crossfade driven by the HPSS envelope. Needs Hybrid-Phase (tag `aHP`). |
| **Original Ambience** | On by default since 2.6.0, at Normal; the update to 2.6.0 switches it on once. Finds the recording's own dying-away sound and makes it more different left and right and a little louder; adds no reverb. Minimal, Normal, Strong. Mono passes bit for bit (tag `AMB`, `AMB-1`, `AMB+1`). |
| **Cue Consistency** | On by default in a fresh install, without XTC; the update to 2.6.0 switches it on once; a converted file carries it, as it carries XTC. Gives a panned source the time difference and head shadow of the angle the mix gives it, on speakers and headphones alike, with XTC after it or without. Passes a mono or already natural recording bit for bit (tag `CUE`). |
| **Crosstalk Cancellation** | Off by default, and it deliberately colours the signal. Cancels what each speaker sends to the wrong ear, built from a listening triangle you measure, for a rigid-sphere head. Will not switch on until that geometry is entered. Speakers only, never headphones (tag `XTC`). |
| **Equalizer** | Off by default. Aura EQ: up to 24 bands, AutoEq headphone profiles, presets; the last unit of the Output zone, after the true-peak gain and before dither; bit-identical when off. Right-click → Edit EQ…, or the SET key. See [Aura EQ](#aura-eq). |
| **Album Level** | On by default. The queued files that share a folder **and** an Album tag are converted as one album: before the first one is written every track is prepared and its true-peak cut estimated, and each takes the deepest of them, so the album keeps the balance it was mastered with. A file without the tag, or the only queued track of its album, converts exactly as before. The queue row shows `ALB`; no filename token. The player plays each track at its own level. |

The rack these live in is three zones — Source, Conversion, Output — with the
stages in each standing in the order the pipeline runs them. Each stage is
described, with measurements, in
[docs/18 — The Advanced DSP Stages](docs/18-dsp-stages.md).

Sources at or below 48 kHz get the full treatment. Hi-res containers skip the
static apodizing presets, but the Adaptive Apodizer analyzes them too: if a
"hi-res" file is really an upsampled 44.1/48 kHz master, the baked-in brickwall
is detected and treated against the *original* Nyquist. Input formats: WAV,
FLAC, MP3, OGG, AAC, M4A (HE-AAC included), DSF and DFF. Output is 24-bit FLAC,
or DSF, DSD64 to DSD1024. Since 1.9.5 the render keeps the source's tags and
all its pictures (FLAC: Vorbis comments and PICTURE blocks; DSF: ID3v2 with
APIC); ReplayGain and R128 are not carried over, since the level is new.
Files with non-standard rates are rejected (`BAD`), files already at or above
the target are skipped (`SKIP`).

## How the quality claims are enforced

This project treats sound-quality claims as **testable invariants**, not
marketing. The rules live in [DSP_MANIFESTO.md](DSP_MANIFESTO.md); the
mechanics, briefly:

- **Unity gain**: every filter is DC-normalized (`sum(h) == 1.0`) at design
  time; the converter never changes loudness unless true-peak protection has
  to act.
- **f64 everywhere**: decode writes f64 directly — integer PCM exactly (a
  32-bit FLAC, whose side channel needs 33 bits, through the engine's own 64-bit
  decoder since 2.4.1, matched to the file's MD5), and
  lossy decoders' samples above full scale kept rather than clipped; there is
  no f32 truncation anywhere in the CPU sample path. The GPU path uses double-single
  f32 pairs (~48-bit mantissa) specifically because plain f32 would not meet
  the noise floor. A radio stream is f64 from the decoder to the filter.
- **Latency-exact alignment**: OLS convolver latency (2 blocks CPU, 1 block
  GPU) and FIR group delay are trimmed analytically — tested by unit tests
  (`cargo test`), not tuned by ear.
- **Bit-perfect verification**: every output file is re-decoded and compared
  against the DSP buffer. More than 900 unit tests cover convolver latency,
  unity gain, polyphase reconstruction, phase alignment, true-peak and dither
  behaviour — and hold the player's streaming stages to the converter's
  whole-file code.

### Measured, not promised

These are measurements of the **actual production filter files** — not
design-tool renderings. Reproduce them with
[`fir-optimizer/plot_measurements.py`](fir-optimizer/plot_measurements.py);
full gallery with methodology in **[docs/15-measurements.md](docs/15-measurements.md)**.

| Quantity (30M taps, 44.1 → 352.8 kHz) | Design law | **Measured** |
|---|---|---|
| Stopband attenuation | ≤ −140 dB | **≤ −220.9 dB** |
| Passband ripple | flat | **± 0.09 nano-dB** |
| DC gain error | 0 | **1.1 × 10⁻¹⁵** |
| Transition width (−6 → −120 dB) | — | **0.05 Hz** (a DAC chip: 2–4 kHz) |

![Measured frequency response of the production 30M-tap filter](docs/media/m1-frequency-response.png)

![Measured transition band of all four filter sizes](docs/media/m3-resolution-ladder.png)

## Documentation

| Document | Contents |
|---|---|
| [User documentation (website)](https://aura-engine.app/docs.html) | Installing on Windows, Linux and macOS, every converter setting, the player, the ASIO input, filters, FAQ and troubleshooting |
| [The Signal Path (website)](https://aura-engine.app/docs.html#path) | The full signal path, visually — every stage with its parameters and rationale |
| [docs/20-dsd.md](docs/20-dsd.md) | DSD output over DoP or natively through ASIO, the modulators and their measured noise, DSF/DFF files, DSF export, limits |
| [docs/21-multistage-upsampling.md](docs/21-multistage-upsampling.md) | How multistage upsampling works, its accuracy against single-stage, CPU and GPU savings, how to switch back |
| [docs/22-spatial-science.md](docs/22-spatial-science.md) | What XTC, CUE and Original Ambience rest on: the hearing research and earlier work behind them, with sources, what is our own design, and how they are checked |
| [docs/23-aura-streamer.md](docs/23-aura-streamer.md) | Aura Streamer: the engine on the computer next to the DAC, controlled from a phone, a tablet or a UPnP / OpenHome control point |
| [docs/26-discovery.md](docs/26-discovery.md) | Discovery: the world's charts from ListenBrainz and MusicBrainz, your library's tracks marked, Soulseek downloads, privacy and responsibility |
| [docs/27-organizer.md](docs/27-organizer.md) | The Organizer: files recognised by their sound and sorted with tags and covers, History and Undo, duplicates |
| [docs/25-soundstage.md](docs/25-soundstage.md) | Soundstage: a track taken apart into its instruments and placed on a stage, live — the controls, the automatic placement and how the sound is made |
| [docs/19-player-and-radio.md](docs/19-player-and-radio.md) | The player, internet radio, the analyzer and the visualizations — how the conversion chain plays live, and what a stream can and cannot run |
| [docs/18-dsp-stages.md](docs/18-dsp-stages.md) | Every stage in the Advanced DSP rack — declip, intersample peaks, adaptive headroom, original ambience, cue consistency, crosstalk cancellation, album level — with the measurements behind each |
| [docs/15-measurements.md](docs/15-measurements.md) | Measured frequency/impulse responses of the production filters + how to reproduce them |
| [docs/16-filter-length-and-rate.md](docs/16-filter-length-and-rate.md) | What a tap count means, at which rate — and why 30M taps is not a 10-minute window |
| [docs/17-flac-encoding.md](docs/17-flac-encoding.md) | The native FLAC encoder: streaming design, high-rate handling, and the measured compression settings |
| [docs/01-architecture.md](docs/01-architecture.md) | Data flow, module map, technology stack |
| [docs/05-converter-pipeline.md](docs/05-converter-pipeline.md) | Both processing paths, stage by stage |
| [docs/06-hybrid-phase-proof.md](docs/06-hybrid-phase-proof.md) | Hybrid-Phase engine: detection, switching, verification |
| [docs/07-audiophile-features.md](docs/07-audiophile-features.md) | Each sound-quality feature in plain language |
| [docs/09-audio-auditor-guide.md](docs/09-audio-auditor-guide.md) | Step-by-step signal audit for reviewers |
| [docs/12-precomputed-fir-matrix.md](docs/12-precomputed-fir-matrix.md) | Filter blob naming, lookup, generation |
| [docs/13-pipeline-hardening-2026-07.md](docs/13-pipeline-hardening-2026-07.md) | The 2026-07 correctness audit pass |
| [DSP_MANIFESTO.md](DSP_MANIFESTO.md) | The laws: gain staging, phase, precision |
| [CHANGELOG.md](CHANGELOG.md) | Release history |

## FAQ

**30 million taps ÷ 48 kHz = 10 minutes. Is the filter really that long?**
No — a tap count here is defined at the **output** rate, never at the source
rate. The 30M blob for 44.1 kHz × 8 runs at 352.8 kHz, so its kernel is 85 s
(39 s at 768 kHz), and 99.76 % of its energy lies within ±1 ms of the centre.
Full arithmetic, per-rate table and measured tail decay:
**[docs/16-filter-length-and-rate.md](docs/16-filter-length-and-rate.md)**.

**Is Auto, or a longer filter, better than 30M?**
Not by depth. The worst stop band (44.1 kHz × 8, linear phase) is −191 dB at
1M, −205 at 5M, −211 at 10M, **−220.9 dB at 30M**; longer filters measured no deeper
(−216 dB at 100M, −211 at 180M, −207 at 300M): 30M already sits at the floor of
double-precision arithmetic. What longer filters buy is a steeper wall at the cutoff, not a
deeper floor. Since 2.0.1 that wall is taken to its end by Auto: for a given
track no longer filter could change a sample, and nothing is downloaded —
[docs/24](docs/24-auto-filter.md).

**Why will the converter not write FLAC at ×32?**
A FLAC header stores the sample rate in 20 bits — at most 1 048 575 Hz — and
×32 is 1411.2 or 1536 kHz. The converter says so before it starts. ×32 works
for the player (if the device takes the rate) and for DSD256 and faster in the
converter, where the chain runs at ×32 and the result is a DSF.

**Offline conversion or real-time playback?**
Both, through one chain — see
[One engine, two ways to use it](#one-engine-two-ways-to-use-it).

**Which radio stations can it play?**
Any stream at 44.1 or 48 kHz (or a multiple) in MP3, AAC, HE-AAC, FLAC,
Vorbis or Opus — over plain HTTP, a .pls or .m3u playlist, or HLS. Encrypted
HLS does not play. Upsampling cannot add what the codec removed: a 128 kbps
MP3 stream stays a 128 kbps MP3, played through a better reconstruction
filter. Stations that stream FLAC are where the rack has the most to work
with.

**Do I need a powerful PC or a graphics card?**
No. Pinned to four efficiency cores of an i9-14900K — a stand-in for a modest
laptop — the player runs a 30M-tap filter at ×8 on 27 ms of CPU per second of
music, about 35 times faster than real time, with no graphics card. Any filter
also converts on any machine; a long one just takes longer —
[performance on modest hardware](#performance-on-modest-hardware).

**Do I have to wait for the conversion before I can listen?**
No. ▶ plays the source through the same chain at once: on those four
efficiency cores the first sound of a 30M track is ready 1.2–1.5 s after the
press (0.4–0.6 s on all cores), and the stages that need the whole track switch
in as they get ready. Converting is for keeping a file, not for listening.

**Is multistage (cascade) upsampling lossy?**
It is not bit-identical, but the difference to the single-stage output of the
same 30M filter is −204 to −220 dBFS, about 66 dB below the last bit of a
24-bit file; the wall, the phase and the delay are unchanged, and in a blind
A/B no difference was heard — [docs/21](docs/21-multistage-upsampling.md).

**Do I really need the GPU?**
No, and since 1.7.0 even less than before. The CPU path is the reference
implementation (f64, Kahan-compensated), and multistage upsampling cut its
cost several times with 5M filters and longer: a 3:43 track at 30M ×4
converts in 13 s instead of 23 on the CPU, and the player runs 30M ×4 on about
a quarter of one core. The GPU path stays within ~−260 dB of the CPU result —
far below audibility — and still helps most with hi-res sources (176.4/192 kHz)
and Hybrid-Phase pairs on a weak CPU. For playback it matters only when the
CPU cannot run the chosen filter in real time: the player measures that on
your machine, per filter, and uses the card only then.

**Can I run two copies side by side?**
Not since 1.5.0. A second launch brings the open window forward instead of
starting another copy: the player needs the output device to itself, so one
copy runs per machine. Running two copies in parallel to convert faster, as
earlier versions allowed, is no longer possible; within one copy a batch still
converts several files at once.

**Why is there a console window next to the app?**
It is the audit log, and it is intentional. AuraEngine's core promise is that
you can *see* what it did to your audio — filter selection, hybrid-phase
switch coverage, true-peak action, verification verdicts. It starts minimized,
so it stays out of the way until you want it; the same log is written to
`%LOCALAPPDATA%\AuraEngine\logs`.

**Does it need ffmpeg or any other external tool?**
No. Since 1.1.0 both decoding and encoding are pure Rust — Symphonia (and,
since 1.5.0, the FDK AAC decoder for HE-AAC; since 2.4.1, the engine's own
decoder for 32-bit FLAC) in, `flacenc` out — and no
subprocess is started during a conversion. The one
remaining exception is *verifying* 705.6/768 kHz output: those rates exceed
the FLAC specification's own 655350 Hz cap, so no pure-Rust decoder will read
them back. Without ffmpeg installed the log says plainly that verification
could not run at that rate, instead of marking a good file `_UNVERIFIED`. See
[docs/17-flac-encoding.md](docs/17-flac-encoding.md).

**Can it damage loudness or dynamics?**
No. The engine applies one gain to a whole file, in one documented place: the
true-peak normaliser, when the reconstructed waveform would exceed the ceiling
— −0.5 dBTP, or whatever Headroom names. With Album Level on, the tracks of one
album share that gain — each takes the deepest cut any of them needs — so their
balance stays as mastered. The only other is the ISP stage's output limiter,
which holds an over with a dip of about 1.5 ms instead of taking the whole file
down. It never raises a quiet file. Everything else is unity-gain by
construction, and the verification step proves the file on disk matches the
math.

## Privacy

AuraEngine has no accounts and no tracking, and your music is never uploaded. It
counts its listeners anonymously (a random number, version, system and minutes of
use); you can turn that off in Report a problem. Details:
https://aura-engine.app/privacy.html

It goes online for update checks, downloads you ask for, the
radio and the headphone profile search.

**Crash reports.** After a crash, a hang or a power cut, the report window opens
at the next start. A report goes only if you press Send, or if you ticked "Always
send automatically", which is off by default. If it cannot go, it waits on your
computer, encrypted, and is tried again for up to 14 days; closing the window does
not cancel it, deleting the file does. A report holds the program's version, your hardware model
details, the sound settings and the end of the log, with file names, paths, tags,
device names and addresses removed; you can read the exact text first. It has no
lasting ID. It is encrypted on your computer so that only the developer's offline
key can open it, kept for 90 days, and deleted earlier if you send its code.

Every connection the app makes is listed on the
[privacy page](https://aura-engine.app/privacy.html).

## Project structure

```
aura-engine/
├── desktop-app/               # The app (Tauri): converter and player
│   ├── src/                   #   Frontend: static HTML/CSS/JS (no build step)
│   │   └── vis/               #     Visualization scenes (.aura-vis) and their specification
│   ├── src-tauri/             #   The app's Rust shell: commands, updater, library and
│   │                          #   Discovery glue, radio_catalog/ (Radio Browser stations)
│   └── start.bat              #   Build-and-run launcher
├── apps/streamer/             # Aura Streamer: the engine without a window, driven from a browser
├── crates/
│   ├── aura-core/             #   The engine both share
│   │   └── src/               #     audio/ (converter, GPU, DSD, Hybrid-Phase), player/ (output,
│   │                          #     real-time chain, radio, analyzer), library/, spatial/
│   ├── aura-discovery/        #   Discovery's fetching: the MusicBrainz / ListenBrainz catalogue
│   ├── aura-organizer/        #   The Organizer: fingerprints, plan, sorting, history
│   ├── aura-songname/         #   Song-name cleaner: a messy line to an artist and a title
│   ├── aura-rules/            #   The JavaScript engine that runs desktop-app/src/rules
│   └── aura-courier/          #   Aura Courier: Soulseek downloads
├── fir-optimizer/             # Python filter designer (generates .npy blobs)
├── docs/                      # Technical documentation + docs/index.html
├── DSP_MANIFESTO.md           # Engineering laws of the DSP core
└── CHANGELOG.md
```

## Contributing

PRs are welcome — read [CONTRIBUTING.md](CONTRIBUTING.md) first, especially
the part about the [DSP manifesto](DSP_MANIFESTO.md): changes to the audio
path must keep its invariants (unity gain, f64 precision, phase behaviour)
and ship with tests. CI runs `cargo check` + `cargo test` on Windows.

## Acknowledgments

Built on excellent open-source foundations:
[Tauri](https://tauri.app/) · [rustfft](https://crates.io/crates/rustfft) ·
[realfft](https://crates.io/crates/realfft) ·
[rubato](https://crates.io/crates/rubato) ·
[Symphonia](https://crates.io/crates/symphonia) ·
[libopus](https://opus-codec.org/) ·
[FDK AAC](https://android.googlesource.com/platform/external/aac) ·
[wgpu](https://wgpu.rs/) · [rayon](https://crates.io/crates/rayon) ·
[flacenc](https://crates.io/crates/flacenc) · [wasapi](https://crates.io/crates/wasapi) ·
[ort](https://crates.io/crates/ort) · NumPy/SciPy/mpmath. The full list, with
every licence, is in [THIRD-PARTY-NOTICES.txt](THIRD-PARTY-NOTICES.txt).

The radio catalog is [Radio Browser](https://www.radio-browser.info/), a free
and open database of stations, made to be used by players like this one.

Several visualization scenes are adaptations of work published on
[Shadertoy](https://www.shadertoy.com/) — by Tonny Espeset, mrange, Virgill,
espeon, ixmibrahim after Martijn Steinrucken (BigWings), weyland, El_Sargo,
Jan Mróz (jaszunio15), patrickjaillet and Stephane Cuillerdier (Aiekick). Each
scene names its source, its author and its licence in its own header.

The visualizations with instruments use HTDemucs (Meta), DrumSep (an MDX23C
model by aufr33 and jarredou), Basic Pitch (Spotify) and ONNX Runtime with
DirectML (Microsoft), downloaded as a separate pack with their licences.

## License

**[PolyForm Noncommercial 1.0.0](LICENSE)** © 2026 ToxaDev

In plain words: the source is open to read, build, use, modify and share
**for any noncommercial purpose** — personal listening, hobby projects,
research, education. **Commercial use of any kind requires a separate
license from the author** — all commercial rights are reserved. If you want
to use AuraEngine (or a derivative of it) in a product or service, write to
<auraengine.dev@gmail.com> to discuss commercial licensing.

Three parts carry licences of their own. The ASIO driver is GPL-3.0-only and the protocol it speaks to Aura Player is MIT. The visualization scenes adapted from
other authors keep theirs — CC BY-NC-SA 3.0, CC BY 3.0 or CC0, named in each
scene file. The instruments pack keeps the licences of its models and runtime
(MIT, Apache 2.0, CC BY-NC-SA 4.0 for DrumSep, Microsoft's for DirectML),
listed in `LICENSES.txt` inside it. The third-party libraries the program is
built with keep their own licences;
[THIRD-PARTY-NOTICES.txt](THIRD-PARTY-NOTICES.txt) lists them all, with their
texts, and ships in every download.

## Contact

| | |
|---|---|
| Something is broken | [open an issue](https://github.com/ToxaDev/aura-engine/issues) |
| Questions, ideas, results you want to share | [Discussions](https://github.com/ToxaDev/aura-engine/discussions) |
| Commercial licensing, or anything private | <auraengine.dev@gmail.com> |

GitHub has no private messaging, so the address above is the way to reach the
author directly.
