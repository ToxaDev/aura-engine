# 25. Soundstage — a track's instruments on a new stage

Soundstage is a page of the Library window (**Library → Soundstage**, above
Visualizer), new in 2.2.0 and free like the rest of the app. It takes the track
that plays apart into its instruments, puts each one on a stage in front of
you, and lets you move them while you listen. A mono record becomes stereo. A
stereo record shows where the mix put every instrument, and each one can be
moved from there.

This document explains what the page does, how the sound is made, and what it
does and does not change.

---

## What you need

- **The instruments pack.** It is the same pack the Visualizer and Hybrid-Phase
  use (Library → Visualizer → Instruments). Without it the page says so and
  tells you where to install it.
- **Windows, Linux (x86_64) or macOS (Apple Silicon).** The instruments pack
  has a build for each: the same models on ONNX Runtime, with DirectML on
  Windows. Intel Macs and other systems have no build of it.
- **A graphics card is best (Windows).** On Windows the separation runs on the
  GPU through DirectML and takes about a minute for a song; without a graphics
  card (or without about 3 GB of its memory free) it runs on the CPU. On Linux
  and macOS it always runs on the CPU, a few minutes for a song. Splitting the
  drums into a kit needs the GPU, so on the CPU (and on Linux and macOS) the
  drums stay one instrument.
- Nothing else. The track keeps playing as it is while it is taken apart.

## Using the page

1. Play a track. The page follows the track that plays.
2. The first time, the track is taken apart: *Reading the track → Taking it
   apart into instruments → Taking the drums apart into the kit → Measuring
   where everything stands*. The track goes on playing untouched meanwhile.
3. Switch **STAGE** on (top right of the page). The track now plays through its
   scene, and you hear every change as you make it.

### The stage

Each instrument is a glowing object: **left–right** is where it stands, **up
the stage** is how far away it is (FAR at the back: more room, darker,
quieter; NEAR at the front: dry and bright). Its glow follows its own loudness
in the song as it plays.

- **Drag** an object to place it.
- **Wheel** over it changes its width.
- **Shift + wheel** changes a stereo instrument's own image (see below).
- **Double-click** puts it back in the middle.

In a stereo record, a faint dashed ring shows where the record had an
instrument, with a line to where it stands now.

### The instruments

The list on the right has every instrument with a live meter, **M** (mute) and
**S** (solo): Vocals, Drums, Bass, Guitar, Piano, Other, and Residual (what the
separation could not assign). The drums can be **opened** into seven pieces —
kick, snare, toms, hi-hat, ride, crash and the rest of the kit — and each piece
placed on its own, the way a kit stands on a stage. Closed, the kit moves as
one.

The chosen instrument's settings are below the list. **Reset** puts it back
where the record has it: its place, near, dry.

| Group | Setting | What it does |
|---|---|---|
| Place | Position | Where it stands, left to right |
| | Distance | How far away: quieter, darker, more of the room |
| | Width | How wide it sounds (a late copy that cancels in mono) |
| | Own image | A stereo instrument's own width as the record has it: 0 folds it to one point, 100 % as recorded |
| Sound | Volume | Its level, −24 to +6 dB |
| | Low cut | Takes the lows away below this frequency |
| | Micro-delay | The far ear a fraction of a millisecond later, as a head hears it: the place gets sharper |
| Sends | Room | More of the room, besides what distance gives |
| | Echo | Its share of the echo, answered from the other side |

Under the stage, three groups set the whole scene:

| Group | Settings |
|---|---|
| Room — the space behind the stage | Size (how long it rings), Pre-delay, Darkness, Level |
| Echo — answers from the other side | Time (from the tempo: a dotted eighth), Repeats, Level |
| Stage — for every instrument | Depth (how much distance does), Output |

### Styles and comparison

- **Styles** give a starting point: every instrument is placed from the
  measures of the track, in one of five styles. *As recorded* leaves everything
  where the record has it. *Modern* puts the voice near and in the middle, the
  band on both sides and a room behind. *Early stereo* throws parts hard to the
  sides, as the first stereo records did. *Live* is a band on a stage, with more
  depth and room and no echo. *Gentle* is nearly as recorded, with a little width
  and air. Anything you move afterwards stays as you set it until you pick
  another style. **Place again** places everything again in the chosen style.
- **Original (A)** plays the record as it is, then the scene again.
- **Mono (M)** folds the scene to mono. Whatever cancels there is lost on one
  speaker, so this is the check for width that goes too far.
- **Mirror** swaps left and right for every instrument.

## Every track keeps its scene

A track remembers its scene and whether STAGE is on. When it plays again, the
scene comes back by itself: the track is taken apart again if needed, and its
scene switches in. While that happens the player shows **STAGE** among its
badges, pulsing. Once the scene plays it is lit (warm amber).

**Converting** a track with STAGE on bakes the scene into the file (an
`AURA_STAGE` tag, and a STAGE step in the row's chain). A converted file is
tied to its scene: if you change the scene, or switch STAGE off, the file made
with another scene does not play in its place. Conversions made before 2.2.0
stay valid.

---

## How the automatic placement works

The styles start from measures the engine takes of every instrument: its
loudness against the mix, how much of the time it sounds, its spectral centre,
how sustained or transient it is, the tempo, and in a stereo record where it
stands.

1. An instrument quieter than −30 dB under the mix, or sounding less than 5 %
   of the time, is all but empty. It is parked at the back, where it changes
   nothing.
2. Anchors stay in the middle, as mixers have put them since the 1970s: the
   voice (near), the bass (dry, no width), the drums (a step back, a little
   wide; their pieces where a kit stands when the group is opened).
3. Guitar, piano and the other parts take sides. Every split into left and right
   is tried and scored: two parts on one side cost their spectral overlap times
   their loudness, and an image that leans to one side costs its imbalance
   squared.
4. How far out: the more a part overlaps the voice, the further it goes. A part
   carrying most of the mix moves less.
5. Depth: sustained, soft-edged sound goes back; transient sound comes forward.
   Width goes to sustained and bright parts, and never to the bass.
6. The room and the echo come from the tempo: a slower song gets a longer room,
   and the echo is a dotted eighth, on the voice and a guitar only, and quiet.

## How the sound is made

### Taking the track apart

The track is decoded and taken apart at 44.1 kHz by **HTDemucs** (six sources:
vocals, drums, bass, guitar, piano, other), with the **residual** — the record
minus the sum of the six — kept as its own object so nothing is lost. With the
GPU, the drums are taken apart further into the kit by **DrumSep** (an MDX23C
model). Both come in the instruments pack, under their own licences (see
[docs/19-player-and-radio.md](19-player-and-radio.md)).

A record whose two channels are the same (their difference 60 dB under their
sum) is treated as mono: its instruments are mono objects, placed from the
middle. Any other record gives **stereo objects**: each keeps its own left and
right, and the place the record gave it is measured from its energy on the two
sides (a constant-power pan law).

### Each object

Every object goes through the same chain, in 64-bit floating point:

```
source → low cut → air (a low-pass that closes with distance) → level (drops with distance)
  ├─ dry: a constant-power pan, 0 dB in the middle; the far ear late by up to 0.65 ms
  ├─ width: a late copy (9–23 ms, no lows) added on one side and taken from the other,
  │         so it cancels in a mono fold-down
  ├─ room send (its own + what distance gives) → the shared room, panned near the object
  └─ echo send → the shared ping-pong echo, answering from the other side
```

Distance is what a listener judges distance by: level, air and the share of the
room. Every change glides over 30 ms, so nothing clicks.

A **stereo object** keeps its own image. Its sound is split into what lies
along the place it had in the record and what lies across it, turned to its new
place (a rotation, so its power is kept), and its width across is scaled by
*Own image*. Left where it stood, with its image at 100 %, it is its source as
it was.

### The scene is the record until you move it

The page never replaces the record with a remix of its stems. What plays is the
**track itself** plus the **difference** the scene makes:

```
played = track + (scene − record)
```

The difference is made from the separated instruments at 44.1 kHz and brought
to the track's rate. A scene left as the record has it — every object where it
stood, near, dry — has a difference of zero, and the track plays sample for
sample as it is. What the separation cannot reach (above 22 kHz in a hi-res
file, the source stages' work) stays as it was.

### Live, on top of the rack

The difference is added **after the rack's filter**, at the output rate, in
small blocks of about 6 ms, with the scene's settings of that moment. So:

- switching STAGE on or off, and every move, is heard without the chain being
  built again, with a 40 ms crossfade;
- the long FIR filter, Hybrid-Phase and the rest of the rack keep playing as
  they were;
- while a scene is being edited, the render keeps at most 0.7 s ahead of what
  you hear, so a move is heard about half a second later.

The stems of the two tracks opened last are kept in memory (up to about
900 MB besides the one open); older ones are let go and taken apart again when
needed.

### Converting

The converter bakes the scene right after decoding, through the same renderer,
before the rest of the chain. The file carries an `AURA_STAGE` tag with the
scene's hash, and its row lists STAGE among its stages.

---

## Questions

**Does it change my files?** No. The scene lives in the app; only a conversion
made with STAGE on carries it, as a new file.

**Is the separation perfect?** No separation is. Instruments that share
frequencies bleed into each other a little, and a moved instrument may leave a
faint trace where it was. The residual object keeps everything the separation
did not assign, so nothing is lost; the more you move, the more you hear the
separation's limits. *Gentle* and small moves sound the most natural.

**Why does Mono matter?** Width is made from a late copy that cancels in mono.
If the Mono check makes an instrument thin or quiet, its width is too much for
a speaker that plays one channel.

**Headphones or speakers?** Both. On speakers, Crosstalk Cancel (XTC) after it
widens the stage further; on headphones the micro-delay gives each place a
sharper edge.
