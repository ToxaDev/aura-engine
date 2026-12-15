# 27. Organizer — a music folder put in order

The Organizer (new in 2.3.0) is a page of the Library window
(**Library → Organizer**). It recognises your files by their sound, finds out
which album each one belongs to, and sorts them into your music folder under
one layout, with clean names, correct tags and covers. The sound of a file is
never touched, and every album it moves can be put back.

- [1. What it does](#1-what-it-does)
- [2. Analyze: the plan first](#2-analyze-the-plan-first)
- [3. Sorting](#3-sorting)
- [4. History and Undo](#4-history-and-undo)
- [5. Duplicates](#5-duplicates)
- [6. What goes over the network](#6-what-goes-over-the-network)
- [7. What it does not do](#7-what-it-does-not-do)

---

## 1. What it does

A music folder that grew over the years holds the same album three times, a
folder named `new folder (2)`, files called `track01.flac` and tags that say
*Unknown Artist*. The Organizer reads such a folder and makes it one library:

```
Album artist / Year - Album / NN. Title
Artist / Singles / Year - Title                 (a single)
Various Artists / Year - Album / NN. Artist - Title   (a compilation)
```

It has three tabs: **Sort library**, **Duplicates** and **History**.

<p align="center"><img src="media/shot-lib-organizer-1600.webp" width="820" alt="The Organizer in the Library window: the report of a run on a folder of badly named files, and the plan with each file's old and new place and the tags it gets, an album to check with its other releases"/></p>

---

## 2. Analyze: the plan first

Choose **what to sort** (a music folder of the library, or a folder in it)
and press **Analyze**.

1. **By sound.** Each file gets a sound fingerprint (Chromaprint), made on
   this computer.
2. **Looked up.** The fingerprint is looked up in
   [AcoustID](https://acoustid.org/), and the recording it names in
   [MusicBrainz](https://musicbrainz.org/), which knows its releases, their
   track numbers, years and covers. A file that already carries a MusicBrainz
   id is looked up by it; a file the sound does not find is tried by its tags
   and name.
3. **The release.** From the releases a recording appears on, the one the
   folder's other files point to is chosen, so an album stays one album.

The result is a **plan**, shown as it grows, folder by folder:

| Mark | Meaning |
|---|---|
| **Matched · ready** | Found for sure: it will go to its place |
| **Already in place** | Already where and how the layout wants it |
| **To check** | Found, but not for sure: it stays until you look at it |
| **Duplicates** | Another copy of a track already planned |
| **Unknown · stay put** | Not found by sound, tags or name: nothing is written |

Each album shows where its files would go and what tags they would get
(artist, album artist, album, year, track, title), and how it was found
(*by sound*, *by MusicBrainz id*, *by name*). Nothing is moved by Analyze.

A large library takes a while: the services are asked at the pace they allow
(about one request a second), answers are kept on disk, and a busy service is
waited out. The work goes on in the background when the window is closed (a
tray icon shows it), and goes on by itself at the next start if the app was
closed before it ended.

---

## 3. Sorting

- **Sort into the music folder as found** (set before Analyze): every album
  recognised for sure goes to its place as soon as it is found.
- **Sort N matched albums into the music folder**: moves the albums found for
  sure from a finished plan, with no new analysis.
- **Move this album**: an album marked *To check* that you looked at and found
  right.

A moved file is renamed, tagged and given its album's cover. Tags are written
through each format's own tag (Vorbis comments in FLAC, ID3 in MP3, MP4 atoms,
…); fields the Organizer does not set are kept, and junk genres are dropped.
The audio data is checked before and after: it is never changed. Aura's own
analysis files of a track follow it to the new place, and since 2.4.0 the
library knows the moved file as the same track, so its plays (My Top) and its
rows in every playlist follow it too
([19](19-player-and-radio.md#the-library-knows-a-track-by-its-sound-240)).

Folders left with no music in them (only `cover.jpg`, `.cue` or `.log`) are
offered for the **Recycle Bin**, never deleted outright.

**Downloads are left alone.** A track that Discovery or a playlist's Restore
is writing holds its folder and file until it is finished: the Organizer does
not list, move or bin it meanwhile. A file sorted and then deleted by hand
outside Aura is marked lost.

---

## 4. History and Undo

Every album the Organizer moves is written to the **History** first: where
each file was, its old name and its old tags. **Undo** puts an album back
where it was, with the old tags; **Undo all** does it for every album. A
**report** after each run says how many files were found, sorted and left
where they were, which albums got a cover, and why the rest stayed.

---

## 5. Duplicates

The **Duplicates** tab finds the copies in the library and in which folders
they are:

| Kind | What |
|---|---|
| **Exact copies** | The same file twice |
| **Same audio, other tags** | The same sound (audio MD5), different tags |
| **Folder twins** | Two folders with the same album |
| **Other versions** | Remasters, live cuts: not duplicates, all stay; shown for your eyes only |

In each group one copy is marked **KEEP** (you can choose another).
**Move to Recycle Bin** moves the others there; one copy of every track always
stays in the library, and the Recycle Bin can give the files back.

---

## 6. What goes over the network

| To whom | What |
|---|---|
| **AcoustID** (api.acoustid.org) | A file's sound fingerprint and its length — not the audio |
| **MusicBrainz** (musicbrainz.org) | The recording and release ids it looks up |
| **Cover Art Archive** (coverartarchive.org) | Which covers are fetched |

No file, no file name and no list of your library leaves the computer. The
requests carry Aura's name and version, as MusicBrainz asks of every program.

---

## 7. What it does not do

- It **never changes the sound** of a file and never converts one.
- It **does not delete**: whatever goes, goes to the Recycle Bin.
- It **does not guess**: a file it cannot find for sure stays where it is,
  untouched, until you decide.
- It knows what MusicBrainz knows. A rare pressing missing there is found as
  its nearest release or not at all; MusicBrainz can be improved by anyone at
  [musicbrainz.org](https://musicbrainz.org/).
