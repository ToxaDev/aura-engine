# 26. Discovery

Discovery (new in 2.3.0; «Открытия» in the Russian interface) is the page of
the Library window where you find music you do not have yet. It shows what
people listen to — the world's chart, by country and by genre — and search
results from open music data, marks every track that is already in your
library (one click plays it from there), and, if you connect it, fetches a
missing track from the Soulseek peer-to-peer network in the best quality a peer
will send, files it into your music folder and plays it. It works the same in
the app and in [Aura Streamer](23-aura-streamer.md)'s remote; on the streamer
the tracks go into the streamer computer's music folders.

This page describes what Discovery does, what it sends over the network, what
you should know before you connect Soulseek, and — in
[section 7](#7-responsibility-what-aura-does-and-what-is-up-to-you) — where
the program's part ends and yours begins. Please read that section before
you use the Soulseek part.

- [1. Where it is](#1-where-it-is)
- [2. Browsing: charts, countries, genres, search](#2-browsing-charts-countries-genres-search)
- [3. Soulseek: getting a track you do not have](#3-soulseek-getting-a-track-you-do-not-have)
- [4. Sharing](#4-sharing)
- [5. What Discovery cannot promise](#5-what-discovery-cannot-promise)
- [6. Privacy: what goes over the network](#6-privacy-what-goes-over-the-network)
- [7. Responsibility: what Aura does and what is up to you](#7-responsibility-what-aura-does-and-what-is-up-to-you)
- [8. Settings](#8-settings)
- [9. Troubleshooting](#9-troubleshooting)

---

## 1. Where it is

<p align="center"><img src="media/shot-lib-discovery-world-1600.webp" width="820" alt="Discovery's world chart: a fetched track playing, tracks in the library with their format and length, the others with Play and Download"/></p>

**Library window › Discovery**, the first entry under LIBRARY in the side
list. Browsing works at once and needs no account. The Soulseek part stays off
until you connect it yourself (section 3).

---

## 2. Browsing: charts, countries, genres, search

The catalogue is **open data**: [ListenBrainz](https://listenbrainz.org/) and
[MusicBrainz](https://musicbrainz.org/), both run by the non-profit MetaBrainz
Foundation. Discovery asks them anonymously: no key, no token, no account.
The app asks them itself, under its own name: MusicBrainz no more than once a
second, a "busy" answer waited out, answers kept on disk for the app and the
streamer. ListenBrainz keeps a few lists for signed-in users (an artist's own
top tracks and albums for some artists); Discovery then builds them from the
artist's MusicBrainz recordings and albums, ranked by their ListenBrainz
listens, so every artist page works without an account (2.3.1).
Covers come from the [Cover Art Archive](https://coverartarchive.org/).

**Discovery settings (⚙) › Catalogue** chooses between the two:

| | ListenBrainz (default) | MusicBrainz |
|---|---|---|
| **World** | What is played now: Apple Music's "Top 100: Global", in its order (2.4.4) | — |
| **From a country** | What is played there now: the country's Apple Music chart, in its order. Where Apple has no chart: music *from* that country, its artists, as MusicBrainz knows them, ranked by their listens on ListenBrainz, and their best tracks | — |
| **Genre** | Apple Music's own chart of the genre, songs and albums, in its order: the chosen country's, or the US one for all countries (2.4.4). A genre Apple Music has no chart of (punk, funk, ambient): the iTunes Store's chart, else the genre's all-time top by MusicBrainz tags and ListenBrainz listens. Once seen, a genre's top shows at once and refreshes behind after half a day (2.4.0) | — |
| **Search** | Tracks, artists, albums (MusicBrainz) | The same |
| **An artist's page** | Top tracks and albums by listens, similar artists | Albums, newest first |
| **Tracks like this one** | ListenBrainz Radio from the artist and similar artists | — |
| **An album's page** | Its track list (MusicBrainz) | The same |

A list the chosen catalogue does not have is dimmed, and says so.

<p align="center"><img src="media/shot-lib-discovery-artist-1600.webp" width="820" alt="An artist's page in Discovery: Modern Talking's top tracks with their genre tags, the ones in the library marked with their format, one of them playing"/></p>

**One song once.** A chart lists a song once, however many releases of it are
played: the first credited artist and the title without *(with …)* or
*feat. …* make its key, so a remaster, a single and the album track do not
fill three places. Apple Music's charts are shown as Apple has them; in the
lists Discovery puts together itself (when those cannot be had) an artist has
three tracks at most.

**About countries without a chart.** Where Apple Music publishes no chart of a
country, Discovery shows instead the most played music *made* in that country: "Popular from
Ukraine", not "Top in Ukraine". ListenBrainz's listeners are a smaller and
different crowd from a streaming service's, so its lists lean towards what they
play: more rock, metal and independent music, less of the radio's pop.

Every track is matched against your library's index, and every row is the
Library's own track row — the same in albums, search, folders, playlists,
My Top, Recently added and Discovery:

- **You have it** — the row shows your file's format (FLAC 24/96, DSD64, …),
  its length and **Play**. Play turns into Pause at once, with a turning ring
  round it until the first sound; the green mark of the playing row moves to
  the pressed one at once. **Convert** and the track's menu are there too. It
  plays your own file, with your whole rack, exactly as from the Library.
- **You had it, but the file is gone from the disk** — the row no longer says
  it is in your library: **Play** and **Download** are back (2.4.4).
- **You do not have it** — the row's button is **Download**, when a source
  is set up (today: Soulseek, section 3). Without one, the row only shows that
  you do not have it.

The catalogue and the source do not know about each other. The catalogue gives
Discovery a name, an artist, an album and a cover; for a missing track,
Discovery passes the source the text `Artist Title` and nothing more.

Discovery is polite to MetaBrainz: it keeps to their limit of about one request
a second, waits when they say they are busy, and keeps answers on your disk (a
day for charts and searches, a week for pages and a country's artists). The
first visit to a country or a genre takes a few seconds; going back is instant.
Discovery plays no audio from the internet: everything you hear is a file on
your computer.

The data is credited at the head of the page (*Data: ListenBrainz ·
MusicBrainz*), which opens its site. MusicBrainz's core data is in the public
domain (CC0); its tags are CC BY-NC-SA. AuraEngine is not affiliated with
MetaBrainz.

---

## 3. Soulseek: getting a track you do not have

[Soulseek](https://www.slsknet.org/) is a long-running, free peer-to-peer
network where people share music from their own computers. Aura talks to it
through [slskd](https://github.com/slskd/slskd), an open-source Soulseek client
(AGPL-3.0) that Aura installs into its own data folder and runs in the
background, listening only on this computer (127.0.0.1).

### Connecting

Nothing starts by itself. The first time you open Discovery without an
account, a window offers three choices:

1. **Create free account** — Aura makes a new Soulseek account with a random
   name (`aura_` and 8 letters and digits) and a 20-character random password,
   and keeps them for you. Soulseek has no separate sign-up: the first login
   with a free name creates the account.
2. **Sign in with my account** — type your own Soulseek name and password. A
   name nobody has yet registers it; a taken name with another password is
   refused.
3. **Close** — Discovery goes on working for browsing; a strip over the list
   reminds you that Soulseek is not connected.

The same window asks about **sharing** (section 4) and explains it before you
connect. The first connection installs the Soulseek service; it takes about a
minute. Later starts sign in with the saved account on their own.

### Download

A track that is not in your library gets a **Download** button. A click:

1. **Searches** Soulseek for *Artist Title*. The words no file name carries
   (a remaster year, *feat. …*, brackets) are left out; a named cut (*Live*,
   *Radio Edit*, a remix) is kept. When nothing comes, shorter asks follow:
   without the cut, then the title alone. The asked title must be in the
   file's own name, not only in its folder's (2.4.4): an album's folder no
   longer passes another of its songs for the title track. An a cappella, a
   backing track, karaoke or a sped-up or slowed copy is never taken for the
   song unless the title asks for it (2.4.5): better not found than another
   thing played. With the album known, the album is
   searched once and its tracks come from one peer's folder.
2. **Ranks** the copies found. Quality class first:
   hi-res lossless (above 16 bit or 48 kHz, and DSD) › lossless (CD) ›
   lossy at 256 kbps and up (e.g. MP3 320) › the rest.
   Remixes, live, karaoke and other versions go behind unless you searched for
   them. Locked files, files that are not audio and files under 30 s are left
   out. **Only standard sample rates from 44.1 kHz up are fetched**: a copy
   under 44.1 kHz or at an odd rate is never downloaded (a copy that does not
   say its rate is kept).
3. **Picks the peer.** Inside one class, the peer likely to send soonest goes
   first: a free upload slot, then a short queue, then a fast line. A peer
   that keeps the track queued for 20 s, or sends nothing for 30 s, gives way
   to the next one — five peers at most per track, and never more than one
   transfer from the same peer at a time. Soulseek users serve each other for
   free; Aura does not hammer them.
4. **Shows the transfer** in place on the row: the copy's format, size, speed
   and percent.
5. **Files it** into the music folder you chose (section 8) as
   `Artist / Album / Title`, with the album's cover, and adds it to the
   library. The row gets its format and **Play**, and the track plays.

Downloads go through the **download queue**, which runs in the app itself
(and in the [streamer](23-aura-streamer.md) for its remote): five at a time,
one search at a time, their starts a few seconds apart so the Soulseek server
is not searched too often, with pause, cancel and retry, kept across restarts.
A page only shows it, at the Library's foot: close the window's Library, the
remote's tab or let the phone sleep, and the downloads go on and are filed.
The app and a streamer on the same computer each keep a queue of their own. The load badge shows **NET** while Soulseek is working, and the load
window has a *Download* graph: speed, peers sending, queued transfers.

To be reachable by more peers, Aura asks your router to forward Soulseek's
listening port (UPnP, then NAT-PMP) while Soulseek runs, and removes the
forward when it stops. A router that does not allow it simply says no;
downloads still work.

Every peer that has a match for a search connects in to deliver it; a
popular search used to leave thousands of such connections open and could
hang a home router. Aura therefore installs its own build of slskd
([ToxaDev/slskd](https://github.com/ToxaDev/slskd), with
[Soulseek.NET](https://github.com/ToxaDev/Soulseek.NET) changed to close a
connection that only brought search results and to cap how many come in at
once), searches one query at a time and takes 60 answers a search. The source
of both changes is published under their original licences.

While a track is being written, its folder is left alone by the
[Organizer](27-organizer.md).

### Play while it downloads

Next to **Download**, a track you do not have has **Play**: it is downloaded
the same way and starts playing while it is still coming in, as soon as the
download is sure to stay ahead of the music (FLAC, MP3, Ogg and WAV; a ring
turns until then). The player shows the album cover, title and artist, the
time and length; you can seek within what is in so far, and the seek bar
fills as the download goes. Once whole, the track plays on to its end and is
then played from the file. Play on a track the queue already downloads plays
what is in so far (2.4.4).

Play on a row plays the list down from it (2.4.6): the next two tracks are
downloaded ahead and go into the player's queue after the one playing, a
track no source has is skipped, and with Repeat one nothing is fetched
ahead. A download that holds less sound than its header says, or whose tags
name another recording (a mash-up, a DJ's edit), is not taken: the next copy
is tried. **Download again** in a row's menu replaces a broken file with any
whole copy of the same recording. The last Play pressed goes first: when every
download place is taken, the one furthest from its end waits.

### A Spotify playlist or album

Paste the link of a Spotify playlist or album
(`https://open.spotify.com/playlist/…` or `…/album/…`) into Discovery's
search and press Enter. Aura reads its track list from Spotify's public
embed page (the first 100 tracks; no account) and makes a playlist of the
same name with every track in the same order: the tracks in your library are
there at once, the others are queued for download and fill their rows as
they arrive.

### Restoring lost tracks of a playlist

A playlist whose files were moved or deleted can get them back. A row whose
file is gone is dimmed and has its own **Restore** at the right edge; the
playlist's head has **Restore all missing**. Each one is queued for download;
the new file takes the lost one's place in every playlist, and the row comes
alive as it arrives. This also needs Soulseek to be connected.

### Upgrading a track you have

**Upgrade** in a track's menu (and **Upgrade all** on a playlist or an album)
fetches a better copy of a file you already have and puts it in the file's
place; only the same recording is taken, checked by its length and sound. See
[the library](19-player-and-radio.md#the-library-knows-a-track-by-its-sound-240).

---

## 4. Sharing

Soulseek is built on give and take: its users are expected to share what they
have. When sharing is on, **other Soulseek users can browse and download the
files in the music folders of your Aura library** — all of them, including the
tracks Discovery fetched.

- Aura asks before anything is shared: in the connect window, with an
  explanation. The box there is ticked, so look at it before you press
  *Create free account* or *Connect*.
- Until you have answered that window, nothing is shared.
- **Discovery settings (⚙) › Share my music folders on Soulseek** turns
  sharing off or on at any time. Turning it off removes the folders from
  Soulseek at once.
- What is shared is the library's music folders as a whole; Aura does not
  pick files inside them. If a folder holds something you must not share,
  turn sharing off, or keep that music outside the library's folders.

**Sharing is distribution.** In many countries making copyrighted music
available to others is treated more strictly than downloading it. See
section 7.

---

## 5. What Discovery cannot promise

- **That a track is there.** Soulseek has only what people online at that
  moment share. "Nobody on Soulseek shares this track" and "no one would send
  it now, try later" are ordinary answers.
- **That the copy is the right one.** The match is made from file and folder
  names. A wrong version, a wrong master or a mislabelled file can come. The
  file is in your folder: delete it if it is not what you wanted.
- **That "hi-res" is hi-res.** A peer's 24/96 FLAC may be a CD or an MP3
  upsampled. Aura's source forensics (the adaptive apodizer, see
  [14](14-adaptive-apodizer-v3.md)) often unmasks such files when they play.
- **Speed.** It depends on the peer's line and queue, not on Aura.
- **The catalogue.** What ListenBrainz and MusicBrainz know, and whether
  their services are up, is up to them and to the people who edit them.
  A name spelled differently in the catalogue and on Soulseek can miss.

---

## 6. Privacy: what goes over the network

AuraEngine has no accounts of its own and sends nothing about Discovery to its
developers. What leaves your computer:

| To whom | What | When |
|---|---|---|
| **ListenBrainz and MusicBrainz** (api.listenbrainz.org, musicbrainz.org) | The lists, pages and searches you open; your IP address, as with any web request | When you browse Discovery and the answer is not on disk yet |
| **Cover Art Archive** (coverartarchive.org) | Which covers are shown | When a list with covers is shown |
| **Apple** (music.apple.com, rss.marketingtools.apple.com, itunes.apple.com) | Which public chart is asked (a country, a genre); your IP address | When a chart of what is played now is opened and not on disk yet |
| **Spotify** (open.spotify.com) | The playlist or album link you pasted; your IP address | When you paste a Spotify link into the search |
| **The Soulseek server** | Your Soulseek name and password, the searches you make | When Soulseek is connected |
| **Other Soulseek users (peers)** | Your Soulseek name and IP address; the file list of your shared folders when sharing is on; the files they download from you | When Soulseek is connected |
| **AcoustID** (api.acoustid.org) and **MusicBrainz** | A library track's sound fingerprint and length, or its title and artist — not the audio | In the background, once per track, to show its name as MusicBrainz has it (kept 30 days) |
| **Your router** (on your home network) | A request to forward Soulseek's listening port | When Soulseek starts; removed when it stops |

Your Soulseek name and password are kept on your computer only, in the
Soulseek module's settings in the app's data folder. Discovery's page itself
keeps neither. **Sign out** in Discovery settings forgets them.

Like on any peer-to-peer network, your IP address is visible to the peers you
exchange files with. If that matters to you, take it into account before you
connect.

---

## 7. Responsibility: what Aura does and what is up to you

Discovery is a tool. This section says plainly what the program does and
where your own responsibility starts. It is not legal advice; the law differs
from country to country.

### What AuraEngine is and does

- AuraEngine is **software that runs on your computer**: a player and a
  client. It connects you to services and networks run by others — the open
  ListenBrainz and MusicBrainz catalogues and the Soulseek network.
- AuraEngine **does not host, store, upload, sell or distribute music**. It
  has no servers of its own between you and those services, keeps no
  catalogue of files and no index of what people share, and does not see what
  you search or download.
- AuraEngine **is not affiliated** with MetaBrainz, with Soulseek or with slskd.
- Aura **does not check rights**. It ranks copies only by technical quality
  and by how soon a peer can send them. It cannot know whether a file on the
  network may lawfully be copied in your country.
- Aura **does nothing without you**: no download starts without your click, no
  account is made without your choice, and nothing is shared before you have
  answered the sharing question. Sharing can be turned off at any time.
- AuraEngine is provided **as is**, without warranty (see [LICENSE](../LICENSE)).
  The developers are not responsible for the files you download, for what you
  share, or for how you use the program.

### What is up to you

- **What you download, keep and share is your decision and your
  responsibility.** Use Discovery only for music you are allowed to copy and,
  if you share, allowed to make available to others.
- **Know the law where you live.** Copyright rules for downloading and for
  sharing differ widely between countries. In many, sharing (uploading) is the
  more serious matter, and rights holders do watch peer-to-peer networks.
  Owning a CD or a streaming subscription does not by itself make a download
  of the same album lawful everywhere.
- **Check your network's rules.** Some internet providers, workplaces and
  universities forbid peer-to-peer traffic.
- **Follow the rules of the services you use**: the Soulseek network's rules
  and those of ListenBrainz and MusicBrainz.
- **Your Soulseek account is yours.** An account Aura creates for you is an
  ordinary Soulseek account under a random name; what is done with it is done
  by you.
- **Files come from strangers.** Aura accepts only audio files, but it cannot
  vouch for their content or quality.

### Support the artists

Discovery is meant for finding music. When you find something you love, buy
it — from the artist, a label or a store that pays them — or listen to it on a
service that does. Many artists sell lossless and hi-res files directly.

---

## 8. Settings

Discovery settings: the round ⚙ at the right end of the page's head.

| Setting | What |
|---|---|
| **Catalogue** | ListenBrainz or MusicBrainz (section 2) |
| **ListenBrainz token** · *Check* | Optional (2.3.1). Your own token from [listenbrainz.org/settings](https://listenbrainz.org/settings/): the lists ListenBrainz keeps for signed-in users come straight from it. Kept on this computer only; an empty field and *Check* forget it |
| **Signed in as …** · *Use another account* · *Sign out* | The Soulseek account; *Sign out* forgets it |
| **Create free account automatically** / **Your own Soulseek account** | When not signed in |
| **Share my music folders on Soulseek** | Sharing on or off (section 4) |
| **Into** | The music folder of the library that fetched tracks go into (`Artist / Album / Title`) |
| **Soulseek's own folder** · *Choose…* · *Default* | Where the Soulseek service keeps the files it receives before they are filed |

A music folder must be added to the library first: fetched tracks always go
into one.

---

## 9. Troubleshooting

| You see | Meaning, what to do |
|---|---|
| *Connecting… the first time the Soulseek service is installed* | The first connection installs it: about a minute |
| The name or password is refused | The name is taken with another password. Use your own password, or *Create free account* for a fresh name |
| *… is busy right now* | MusicBrainz or ListenBrainz asks to slow down. Wait a minute; what was loaded stays |
| A list is dimmed | The chosen catalogue does not have it: MusicBrainz has no charts. Switch to ListenBrainz in ⚙ |
| *Nobody on Soulseek shares this track* | No one online has a copy now. Try another spelling, or later |
| *Soulseek has N copies, but no one would send it now* | The peers are busy or offline. Try later; the queue's *Retry* does it in one click |
| *Add a music folder to the library first* | Fetched tracks go into a music folder: add one in the Library |
| Downloads are slow | It is the peer's line or queue. Aura already moves on from a peer that stalls |
| A firewall asks about the Soulseek service | It is slskd, the Soulseek client Aura runs. Allowing it lets peers reach you and helps transfers |
