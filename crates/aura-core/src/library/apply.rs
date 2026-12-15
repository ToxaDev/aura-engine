//! The Organizer's Apply: a file's tags written, its cover put in where it has
//! none, the file moved to its new place, and every step written down first so
//! that Undo can bring it back. The sound is never touched: the tags are
//! written on a copy, the copy's sound is compared with the original's
//! (decoded, sample by sample), and only then does the copy take the
//! original's place. A file whose sound would differ stays as it was.

use std::collections::hash_map::DefaultHasher;
use std::hash::Hasher;
use std::io::{BufRead, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use lofty::config::WriteOptions;
use lofty::file::{AudioFile, TaggedFileExt};
use lofty::picture::{MimeType, Picture, PictureType};
use lofty::tag::{ItemKey, Tag, TagExt};
use lofty::ape::{ApeItem, ApeTag};
use lofty::id3::v2::{CommentFrame, Frame, FrameId, Id3v2Tag, Id3v2Version, TextInformationFrame};
use lofty::mp4::{Atom, AtomData, AtomIdent, Ilst};
use lofty::ogg::tag::VorbisComments;
use lofty::ogg::OggPictureStorage;
use lofty::TextEncoding;
use serde::{Deserialize, Serialize};

use aura_organizer::matcher::Choice;

/// The tags the Organizer writes (and Undo puts back), by name.
const KEYS: [(&str, ItemKey); 11] = [
    ("title", ItemKey::TrackTitle),
    ("artist", ItemKey::TrackArtist),
    ("album", ItemKey::AlbumTitle),
    ("albumArtist", ItemKey::AlbumArtist),
    ("date", ItemKey::RecordingDate),
    ("track", ItemKey::TrackNumber),
    ("tracks", ItemKey::TrackTotal),
    ("disc", ItemKey::DiscNumber),
    ("mbRecording", ItemKey::MusicBrainzRecordingId),
    ("mbRelease", ItemKey::MusicBrainzReleaseId),
    ("mbReleaseGroup", ItemKey::MusicBrainzReleaseGroupId),
];

fn key(name: &str) -> Option<ItemKey> {
    KEYS.iter().find(|(n, _)| *n == name).map(|(_, k)| k.clone())
}

/// The values a choice writes, by the names of KEYS.
pub fn values(c: &Choice) -> Vec<(String, String)> {
    let mut v = vec![
        ("title".to_string(), c.title.clone()),
        ("artist".to_string(), c.artist.clone()),
        ("album".to_string(), c.album.clone()),
        ("albumArtist".to_string(), c.album_artist.clone()),
        ("track".to_string(), c.track.to_string()),
        ("mbRecording".to_string(), c.recording.clone()),
        ("mbRelease".to_string(), c.release.clone()),
        ("mbReleaseGroup".to_string(), c.release_group.clone()),
    ];
    if let Some(y) = c.year {
        v.push(("date".into(), y.to_string()));
    }
    if c.tracks > 0 {
        v.push(("tracks".into(), c.tracks.to_string()));
    }
    if c.disc > 0 {
        v.push(("disc".into(), c.disc.to_string()));
    }
    v.retain(|(_, s)| !s.is_empty() && s != "0");
    v
}

/// What a file had before: each written key's old value (None: it had none),
/// whether the front cover was put in by us, and the junk values taken out
/// (field, value).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Before {
    pub tags: Vec<(String, Option<String>)>,
    pub art_added: bool,
    #[serde(default)]
    pub junk: Vec<(String, String)>,
}

/// Whether lofty can write this file's tags (else it is only moved).
pub fn writable(path: &Path) -> bool {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    matches!(ext.as_str(), "flac" | "mp3" | "m4a" | "mp4" | "aac" | "ogg" | "opus" | "wav" | "aif" | "aiff" | "dsf" | "ape" | "wv" | "mpc")
}

/// A file's own tag, as its format keeps it: only the keys we set are
/// touched, every other field, value and frame stays as it was.
enum Doc<'a> {
    /// FLAC: the comments, with the pictures kept by the file.
    Flac(&'a mut lofty::flac::FlacFile),
    Vorbis(&'a mut VorbisComments),
    Id3(&'a mut Id3v2Tag),
    Mp4(&'a mut Ilst),
    Ape(&'a mut ApeTag),
}

/// The fields where junk (a site's name as genre or comment) is looked for.
const VORBIS_JUNK: [&str; 4] = ["GENRE", "STYLE", "COMMENT", "DESCRIPTION"];
const APE_JUNK: [&str; 2] = ["Genre", "Comment"];
const MP4_GENRE: AtomIdent<'static> = AtomIdent::Fourcc(*b"\xa9gen");
const MP4_COMMENT: AtomIdent<'static> = AtomIdent::Fourcc(*b"\xa9cmt");

fn tcon() -> FrameId<'static> {
    FrameId::Valid(std::borrow::Cow::Borrowed("TCON"))
}

fn junk(s: &str) -> bool {
    !s.trim().is_empty() && aura_organizer::junk::is_junk(s)
}

fn one_tag(items: &[(ItemKey, String)]) -> Tag {
    let mut t = Tag::new(lofty::tag::TagType::VorbisComments);
    for (k, v) in items {
        t.insert_text(k.clone(), v.clone());
    }
    t
}

impl Doc<'_> {
    fn vc(&mut self) -> Option<&mut VorbisComments> {
        match self {
            Doc::Flac(f) => {
                if f.vorbis_comments().is_none() {
                    f.set_vorbis_comments(VorbisComments::default());
                }
                f.vorbis_comments_mut()
            }
            Doc::Vorbis(v) => Some(v),
            _ => None,
        }
    }

    /// The values of our keys as they read now (for Undo's second way).
    fn get(&mut self, k: &ItemKey) -> Option<String> {
        let t: Tag = match self {
            Doc::Flac(_) | Doc::Vorbis(_) => self.vc()?.clone().into(),
            Doc::Id3(t) => (**t).clone().into(),
            Doc::Mp4(t) => (**t).clone().into(),
            Doc::Ape(t) => (**t).clone().into(),
        };
        t.get_string(k.clone()).map(str::to_string)
    }

    /// Sets exactly these keys (every value of each replaced; None: removed).
    fn set(&mut self, items: &[(ItemKey, Option<String>)]) {
        // The fields the keys are kept in, in this format, from a stand-in.
        let ghost = one_tag(&items.iter().map(|(k, _)| (k.clone(), "1".to_string())).collect::<Vec<_>>());
        let real = one_tag(&items.iter().filter_map(|(k, v)| Some((k.clone(), v.clone()?))).collect::<Vec<_>>());
        match self {
            Doc::Flac(_) | Doc::Vorbis(_) => {
                let Some(vc) = self.vc() else { return };
                let ghost = VorbisComments::from(ghost);
                let keys: Vec<String> = ghost.items().map(|(k, _)| k.to_string()).collect();
                for k in &keys {
                    vc.remove(k).for_each(drop);
                }
                for (k, v) in VorbisComments::from(real).items() {
                    vc.push(k.to_string(), v.to_string());
                }
            }
            Doc::Id3(t) => {
                for f in Id3v2Tag::from(ghost) {
                    match &f {
                        Frame::UserText(x) => while t.remove_user_text(&x.description).is_some() {},
                        Frame::UniqueFileIdentifier(x) => t.retain(|y| !matches!(y, Frame::UniqueFileIdentifier(y) if y.owner == x.owner)),
                        Frame::Comment(x) => t.retain(|y| !matches!(y, Frame::Comment(y) if y.description == x.description)),
                        _ => t.remove(f.id()).for_each(drop),
                    }
                }
                for f in Id3v2Tag::from(real) {
                    t.insert(f);
                }
            }
            Doc::Mp4(t) => {
                for a in Ilst::from(ghost) {
                    t.remove(a.ident()).for_each(drop);
                }
                for a in Ilst::from(real) {
                    t.insert(a);
                }
            }
            Doc::Ape(t) => {
                for i in ApeTag::from(ghost) {
                    t.remove(i.key());
                }
                for i in ApeTag::from(real) {
                    t.insert(i);
                }
            }
        }
    }

    /// Takes junk values out of the genre, style and comment fields.
    fn drop_junk(&mut self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        match self {
            Doc::Flac(_) | Doc::Vorbis(_) => {
                let Some(vc) = self.vc() else { return out };
                let items: Vec<(String, String)> = vc.items().map(|(k, v)| (k.to_string(), v.to_string())).collect();
                for key in VORBIS_JUNK {
                    let these: Vec<&(String, String)> = items.iter().filter(|(k, _)| k.eq_ignore_ascii_case(key)).collect();
                    if !these.iter().any(|(_, v)| junk(v)) {
                        continue;
                    }
                    vc.remove(key).for_each(drop);
                    for (k, v) in these {
                        if junk(v) {
                            out.push((k.clone(), v.clone()));
                        } else {
                            vc.push(k.clone(), v.clone());
                        }
                    }
                }
            }
            Doc::Id3(t) => {
                if let Some(g) = t.get_text(&tcon()).map(str::to_string) {
                    let parts: Vec<&str> = g.split('\0').collect();
                    if parts.iter().any(|p| junk(p)) {
                        out.extend(parts.iter().filter(|p| junk(p)).map(|p| ("TCON".to_string(), p.to_string())));
                        let kept: Vec<&str> = parts.into_iter().filter(|p| !junk(p)).collect();
                        let enc = match t.get(&tcon()) {
                            Some(Frame::Text(f)) => f.encoding,
                            _ => TextEncoding::UTF8,
                        };
                        t.remove(&tcon()).for_each(drop);
                        if !kept.is_empty() {
                            t.insert(Frame::Text(TextInformationFrame::new(tcon(), enc, kept.join("\0"))));
                        }
                    }
                }
                let mut style: Vec<Frame<'static>> = Vec::new();
                t.retain(|f| match f {
                    Frame::UserText(x) if x.description.eq_ignore_ascii_case("STYLE") && x.content.split('\0').any(junk) => {
                        style.push(f.clone());
                        false
                    }
                    Frame::Comment(x) if junk(&x.content) => {
                        out.push((format!("COMM:{}", x.description), x.content.to_string()));
                        false
                    }
                    _ => true,
                });
                for f in style {
                    if let Frame::UserText(mut x) = f {
                        let parts: Vec<String> = x.content.split('\0').map(str::to_string).collect();
                        out.extend(parts.iter().filter(|p| junk(p)).map(|p| (format!("TXXX:{}", x.description), p.clone())));
                        let kept: Vec<String> = parts.into_iter().filter(|p| !junk(p)).collect();
                        if !kept.is_empty() {
                            x.content = kept.join("\0").into();
                            t.insert(Frame::UserText(x));
                        }
                    }
                }
            }
            Doc::Mp4(t) => {
                for id in [MP4_GENRE, MP4_COMMENT] {
                    let Some(a) = t.get(&id) else { continue };
                    let data: Vec<AtomData> = a.data().cloned().collect();
                    let bad = |d: &AtomData| matches!(d, AtomData::UTF8(s) | AtomData::UTF16(s) if junk(s));
                    if !data.iter().any(bad) {
                        continue;
                    }
                    let name = if id == MP4_GENRE { "©gen" } else { "©cmt" };
                    for d in &data {
                        if let (true, AtomData::UTF8(s) | AtomData::UTF16(s)) = (bad(d), d) {
                            out.push((name.to_string(), s.clone()));
                        }
                    }
                    t.remove(&id).for_each(drop);
                    let kept: Vec<AtomData> = data.into_iter().filter(|d| !bad(d)).collect();
                    if let Some(a) = Atom::from_collection(id.clone(), kept) {
                        t.insert(a);
                    }
                }
            }
            Doc::Ape(t) => {
                for key in APE_JUNK {
                    let Some(vals) = t.get(key).and_then(|i| i.text_values().map(|v| v.map(str::to_string).collect::<Vec<_>>())) else { continue };
                    if !vals.iter().any(|v| junk(v)) {
                        continue;
                    }
                    out.extend(vals.iter().filter(|v| junk(v)).map(|v| (key.to_string(), v.clone())));
                    t.remove(key);
                    let kept: Vec<String> = vals.into_iter().filter(|v| !junk(v)).collect();
                    if !kept.is_empty() {
                        if let Ok(i) = ApeItem::new(key.to_string(), lofty::tag::ItemValue::Text(kept.join("\0"))) {
                            t.insert(i);
                        }
                    }
                }
            }
        }
        out
    }

    /// Puts a junk value taken out back (Undo's second way).
    fn add_back(&mut self, field: &str, value: &str) {
        match self {
            Doc::Flac(_) | Doc::Vorbis(_) => {
                if let Some(vc) = self.vc() {
                    vc.push(field.to_string(), value.to_string());
                }
            }
            Doc::Id3(t) => {
                if field == "TCON" {
                    let g = t.get_text(&tcon()).map(|g| format!("{g}\0{value}")).unwrap_or_else(|| value.to_string());
                    t.remove(&tcon()).for_each(drop);
                    t.insert(Frame::Text(TextInformationFrame::new(tcon(), TextEncoding::UTF8, g)));
                } else if let Some(d) = field.strip_prefix("TXXX:") {
                    let c = t.get_user_text(d).map(|c| format!("{c}\0{value}")).unwrap_or_else(|| value.to_string());
                    t.insert_user_text(d.to_string(), c);
                } else if let Some(d) = field.strip_prefix("COMM:") {
                    t.insert(Frame::Comment(CommentFrame::new(TextEncoding::UTF8, *b"eng", d.to_string(), value.to_string())));
                }
            }
            Doc::Mp4(t) => {
                let id = if field == "©gen" { MP4_GENRE } else { MP4_COMMENT };
                let mut data: Vec<AtomData> = t.get(&id).map(|a| a.data().cloned().collect()).unwrap_or_default();
                data.push(AtomData::UTF8(value.to_string()));
                t.remove(&id).for_each(drop);
                if let Some(a) = Atom::from_collection(id, data) {
                    t.insert(a);
                }
            }
            Doc::Ape(t) => {
                let v = t.get(field).and_then(|i| i.text_values().map(|v| v.collect::<Vec<_>>().join("\0"))).map(|g| format!("{g}\0{value}")).unwrap_or_else(|| value.to_string());
                if let Ok(i) = ApeItem::new(field.to_string(), lofty::tag::ItemValue::Text(v)) {
                    t.insert(i);
                }
            }
        }
    }

    fn has_picture(&mut self) -> bool {
        match self {
            Doc::Flac(f) => !f.pictures().is_empty() || f.vorbis_comments().is_some_and(|v| !v.pictures().is_empty()),
            Doc::Vorbis(v) => !v.pictures().is_empty(),
            Doc::Id3(t) => t.iter().any(|f| matches!(f, Frame::Picture(_))),
            Doc::Mp4(t) => t.pictures().is_some_and(|mut p| p.next().is_some()),
            // APE keeps pictures as binary items: not added there.
            Doc::Ape(_) => true,
        }
    }

    fn add_picture(&mut self, p: Picture) -> bool {
        match self {
            Doc::Flac(f) => f.insert_picture(p, None).is_ok(),
            Doc::Vorbis(v) => v.insert_picture(p, None).is_ok(),
            Doc::Id3(t) => {
                t.insert_picture(p);
                true
            }
            Doc::Mp4(t) => {
                t.insert_picture(p);
                true
            }
            Doc::Ape(_) => false,
        }
    }

    fn remove_front_cover(&mut self) {
        match self {
            Doc::Flac(f) => f.remove_picture_type(PictureType::CoverFront),
            Doc::Vorbis(v) => v.remove_picture_type(PictureType::CoverFront),
            Doc::Id3(t) => t.remove_picture_type(PictureType::CoverFront),
            Doc::Mp4(t) => t.remove_pictures(),
            Doc::Ape(_) => {}
        }
    }
}

/// An ID3v2 tag at a file's start: (major version, flags, size of its body).
fn id3_head(b: &[u8]) -> Option<(u8, u8, usize)> {
    if b.len() < 10 || &b[..3] != b"ID3" || !matches!(b[3], 3 | 4) || b[6..10].iter().any(|x| x & 0x80 != 0) {
        return None;
    }
    let size = b[6..10].iter().fold(0usize, |n, x| (n << 7) | *x as usize);
    (b.len() >= 10 + size).then_some((b[3], b[5], size))
}

fn syncsafe(n: usize) -> [u8; 4] {
    [((n >> 21) & 0x7F) as u8, ((n >> 14) & 0x7F) as u8, ((n >> 7) & 0x7F) as u8, (n & 0x7F) as u8]
}

/// Text up to its terminator, in an ID3v2 encoding.
fn id3_text(enc: u8, b: &[u8]) -> String {
    match enc {
        1 | 2 => {
            let mut be = enc == 2;
            let mut b = b;
            if b.len() >= 2 && (b[..2] == [0xFF, 0xFE] || b[..2] == [0xFE, 0xFF]) {
                be = b[0] == 0xFE;
                b = &b[2..];
            }
            let units: Vec<u16> = b.chunks_exact(2).map(|c| if be { u16::from_be_bytes([c[0], c[1]]) } else { u16::from_le_bytes([c[0], c[1]]) }).take_while(|u| *u != 0).collect();
            String::from_utf16_lossy(&units)
        }
        3 => String::from_utf8_lossy(b.split(|x| *x == 0).next().unwrap_or(&[])).into_owned(),
        _ => b.iter().take_while(|x| **x != 0).map(|x| *x as char).collect(),
    }
}

/// What a frame is, as Undo and Apply tell frames apart: its id, and the
/// description (or owner, or picture type) where a tag may hold several.
fn raw_who(id: &str, flags: [u8; 2], data: &[u8], major: u8) -> (String, String) {
    let id = if major == 3 { lofty::id3::v2::upgrade_v3(id).unwrap_or(id) } else { id };
    // Packed, hidden or prefixed bodies: told apart by id only.
    let plain = if major == 4 { flags[1] & 0x0F == 0 } else { flags[1] & 0xE0 == 0 };
    let k = match (plain, id) {
        (false, _) => "?".to_string(),
        (_, "TXXX" | "WXXX") if !data.is_empty() => id3_text(data[0], &data[1..]),
        (_, "COMM" | "USLT") if data.len() >= 4 => id3_text(data[0], &data[4..]),
        (_, "UFID") => id3_text(0, data),
        (_, "APIC") if !data.is_empty() => {
            let mime = data[1..].iter().position(|x| *x == 0).map(|p| p + 2);
            mime.and_then(|p| data.get(p)).map(|t| t.to_string()).unwrap_or_default()
        }
        _ => String::new(),
    };
    (id.to_string(), k)
}

fn frame_who(f: &Frame<'_>) -> (String, String) {
    let k = match f {
        Frame::UserText(x) => x.description.to_string(),
        Frame::UserUrl(x) => x.description.to_string(),
        Frame::Comment(x) => x.description.to_string(),
        Frame::UnsynchronizedText(x) => x.description.to_string(),
        Frame::UniqueFileIdentifier(x) => x.owner.to_string(),
        Frame::Picture(x) => x.picture.pic_type().as_u8().to_string(),
        _ => String::new(),
    };
    (f.id_str().to_string(), k)
}

/// A text frame as bytes, values split by NUL (UTF-8 only in 2.4).
fn raw_text_frame(id: &str, enc: TextEncoding, value: &str, major: u8) -> Vec<u8> {
    let enc = match enc {
        TextEncoding::Latin1 if value.chars().all(|c| (c as u32) < 256) => 0u8,
        TextEncoding::UTF8 if major == 4 => 3,
        _ => 1,
    };
    let mut body = vec![enc];
    match enc {
        0 => body.extend(value.chars().map(|c| c as u8)),
        3 => body.extend_from_slice(value.as_bytes()),
        _ => {
            body.extend_from_slice(&[0xFF, 0xFE]);
            body.extend(value.encode_utf16().flat_map(u16::to_le_bytes));
        }
    }
    let mut v = id.as_bytes().to_vec();
    if major == 4 {
        v.extend_from_slice(&syncsafe(body.len()));
    } else {
        v.extend_from_slice(&(body.len() as u32).to_be_bytes());
    }
    v.extend_from_slice(&[0, 0]);
    v.extend(body);
    v
}

/// The frames of a tag's body as they lie: (what it is, its bytes). None: a
/// frame that cannot be read through.
fn raw_frames(body: &[u8], major: u8) -> Option<Vec<((String, String), &[u8])>> {
    let mut out = Vec::new();
    let mut p = 0usize;
    while p + 10 <= body.len() {
        let id = &body[p..p + 4];
        if id[0] == 0 {
            break;
        }
        if !id.iter().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()) {
            return None;
        }
        let s = &body[p + 4..p + 8];
        let size = if major == 4 { s.iter().fold(0usize, |n, x| (n << 7) | (*x & 0x7F) as usize) } else { u32::from_be_bytes([s[0], s[1], s[2], s[3]]) as usize };
        let end = p + 10 + size;
        if end > body.len() {
            return None;
        }
        let who = raw_who(std::str::from_utf8(id).ok()?, [body[p + 8], body[p + 9]], &body[p + 10..end], major);
        out.push((who, &body[p..end]));
        p = end;
    }
    Some(out)
}

/// The file with the ID3v2 frames that changed between `before` and `after`
/// (as lofty reads them) replaced, and every other frame left as its bytes
/// lie, also those lofty reads otherwise (several frames of one name, odd
/// encodings). None: the tag is not one this can do (the lofty way then).
fn splice_id3(raw: &[u8], before: &Id3v2Tag, after: &Id3v2Tag) -> Option<Vec<u8>> {
    let (major, flags, size) = id3_head(raw)?;
    if flags != 0 {
        return None;
    }
    let frames = raw_frames(&raw[10..10 + size], major)?;
    let text = |f: &Frame<'_>| format!("{f:?}");
    let was: Vec<String> = before.iter().map(text).collect();
    let now: Vec<String> = after.iter().map(text).collect();
    let mut gone: std::collections::HashSet<(String, String)> = before.iter().filter(|f| !now.contains(&text(f))).map(frame_who).collect();
    let mut new = Id3v2Tag::new();
    let mut add: Vec<u8> = Vec::new();
    for f in after.iter().filter(|f| !was.contains(&text(f))) {
        gone.insert(frame_who(f));
        match f {
            // Genres as the tag had them, split by NUL (lofty would write
            // "(Rock)Pop" in a 2.3 tag).
            Frame::Text(t) if f.id_str() == "TCON" => add.extend(raw_text_frame("TCON", t.encoding, &t.value, major)),
            _ => {
                new.insert(f.clone());
            }
        }
    }
    if !new.is_empty() {
        let mut dump = Vec::new();
        new.dump_to(&mut dump, WriteOptions::default().use_id3v23(major == 3).preferred_padding(0)).ok()?;
        let (m2, f2, s2) = id3_head(&dump)?;
        if m2 != major || f2 != 0 {
            return None;
        }
        for (_, b) in raw_frames(&dump[10..10 + s2], major)? {
            add.extend_from_slice(b);
        }
    }
    let mut body: Vec<u8> = frames.iter().filter(|(w, _)| !gone.contains(w)).flat_map(|(_, b)| b.iter().copied()).collect();
    body.extend_from_slice(&add);
    let room = if body.len() <= size { size } else { body.len() + 2048 };
    body.resize(room, 0);
    let mut out = Vec::with_capacity(10 + room + raw.len() - 10 - size);
    out.extend_from_slice(&raw[..5]);
    out.push(0);
    out.extend_from_slice(&syncsafe(room));
    out.extend_from_slice(&body);
    out.extend_from_slice(&raw[10 + size..]);
    Some(out)
}

/// Opens `path` as its own format, lets `f` change its tag, saves it.
/// Err(None): not a format handled here (the generic way is left).
fn edit<R>(path: &Path, f: impl FnOnce(&mut Doc<'_>) -> R) -> Result<R, Option<String>> {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let err = |e: &dyn std::fmt::Display| Some(format!("tags of {}: {e}", path.display()));
    let mut fh = std::fs::OpenOptions::new().read(true).write(true).open(path).map_err(|e| err(&e))?;
    let po = lofty::config::ParseOptions::new();
    let wo = WriteOptions::default();
    macro_rules! id3 {
        ($ty:ty) => {{
            let mut file = <$ty>::read_from(&mut fh, po).map_err(|e| err(&e))?;
            if file.id3v2().is_none() {
                file.set_id3v2(Id3v2Tag::new());
            }
            let v3 = file.id3v2().is_some_and(|t| t.original_version() == Id3v2Version::V3);
            let r = f(&mut Doc::Id3(file.id3v2_mut().unwrap()));
            fh.rewind().map_err(|e| err(&e))?;
            file.save_to(&mut fh, WriteOptions::default().use_id3v23(v3)).map_err(|e| err(&e))?;
            Ok(r)
        }};
    }
    // MP3 and ADTS: the tag at the file's start, spliced frame by frame.
    macro_rules! id3_spliced {
        ($ty:ty) => {{
            let raw = std::fs::read(path).map_err(|e| err(&e))?;
            let mut file = <$ty>::read_from(&mut fh, po).map_err(|e| err(&e))?;
            if file.id3v2().is_none() {
                file.set_id3v2(Id3v2Tag::new());
            }
            let v3 = file.id3v2().is_some_and(|t| t.original_version() == Id3v2Version::V3);
            let was = file.id3v2().cloned().unwrap_or_default();
            let r = f(&mut Doc::Id3(file.id3v2_mut().unwrap()));
            if let Some(bytes) = file.id3v2().and_then(|now| splice_id3(&raw, &was, now)) {
                fh.rewind().map_err(|e| err(&e))?;
                fh.set_len(0).map_err(|e| err(&e))?;
                fh.write_all(&bytes).map_err(|e| err(&e))?;
                fh.sync_all().map_err(|e| err(&e))?;
                return Ok(r);
            }
            fh.rewind().map_err(|e| err(&e))?;
            file.save_to(&mut fh, WriteOptions::default().use_id3v23(v3)).map_err(|e| err(&e))?;
            Ok(r)
        }};
    }
    macro_rules! ape {
        ($ty:ty) => {{
            let mut file = <$ty>::read_from(&mut fh, po).map_err(|e| err(&e))?;
            if file.ape().is_none() {
                file.set_ape(ApeTag::new());
            }
            let r = f(&mut Doc::Ape(file.ape_mut().unwrap()));
            fh.rewind().map_err(|e| err(&e))?;
            file.save_to(&mut fh, wo).map_err(|e| err(&e))?;
            Ok(r)
        }};
    }
    macro_rules! ogg {
        ($ty:ty) => {{
            let mut file = <$ty>::read_from(&mut fh, po).map_err(|e| err(&e))?;
            let r = f(&mut Doc::Vorbis(file.vorbis_comments_mut()));
            fh.rewind().map_err(|e| err(&e))?;
            file.save_to(&mut fh, wo).map_err(|e| err(&e))?;
            Ok(r)
        }};
    }
    match ext.as_str() {
        "flac" => {
            let mut file = lofty::flac::FlacFile::read_from(&mut fh, po).map_err(|e| err(&e))?;
            let r = f(&mut Doc::Flac(&mut file));
            fh.rewind().map_err(|e| err(&e))?;
            file.save_to(&mut fh, wo).map_err(|e| err(&e))?;
            Ok(r)
        }
        "mp3" => id3_spliced!(lofty::mpeg::MpegFile),
        "aac" => id3_spliced!(lofty::aac::AacFile),
        "wav" => id3!(lofty::iff::wav::WavFile),
        "aif" | "aiff" => id3!(lofty::iff::aiff::AiffFile),
        "dsf" => id3!(lofty::dsf::DsfFile),
        "m4a" | "mp4" => {
            let mut file = lofty::mp4::Mp4File::read_from(&mut fh, po).map_err(|e| err(&e))?;
            if file.ilst().is_none() {
                file.set_ilst(Ilst::new());
            }
            let r = f(&mut Doc::Mp4(file.ilst_mut().unwrap()));
            fh.rewind().map_err(|e| err(&e))?;
            file.save_to(&mut fh, wo).map_err(|e| err(&e))?;
            Ok(r)
        }
        "opus" => ogg!(lofty::ogg::OpusFile),
        // An .ogg that is not Vorbis (Opus, FLAC in Ogg): the generic way.
        "ogg" => match lofty::ogg::VorbisFile::read_from(&mut fh, po) {
            Ok(mut file) => {
                let r = f(&mut Doc::Vorbis(file.vorbis_comments_mut()));
                fh.rewind().map_err(|e| err(&e))?;
                file.save_to(&mut fh, wo).map_err(|e| err(&e))?;
                Ok(r)
            }
            Err(_) => Err(None),
        },
        "ape" => ape!(lofty::ape::ApeFile),
        "wv" => ape!(lofty::wavpack::WavPackFile),
        "mpc" => ape!(lofty::musepack::MpcFile),
        _ => Err(None),
    }
}

fn cover_picture(img: &[u8]) -> Picture {
    let mime = if img.starts_with(&[0x89, b'P', b'N', b'G']) { MimeType::Png } else { MimeType::Jpeg };
    Picture::unchecked(img.to_vec()).pic_type(PictureType::CoverFront).mime_type(mime).build()
}

/// Writes `vals` into `path` through the format's own tag (and `cover` as
/// its front cover if it has no picture), and takes junk genres and comments
/// out. Only our keys change. The old values come back for Undo.
pub fn write_tags(path: &Path, vals: &[(String, String)], cover: Option<&[u8]>) -> Result<Before, String> {
    let items: Vec<(String, ItemKey, String)> = vals.iter().filter_map(|(n, v)| Some((n.clone(), key(n)?, v.clone()))).collect();
    let r = edit(path, |d| {
        let mut before = Before { tags: items.iter().map(|(n, k, _)| (n.clone(), d.get(k))).collect(), ..Default::default() };
        d.set(&items.iter().map(|(_, k, v)| (k.clone(), Some(v.clone()))).collect::<Vec<_>>());
        before.junk = d.drop_junk();
        if let Some(img) = cover.filter(|i| i.len() > 8) {
            if !d.has_picture() && d.add_picture(cover_picture(img)) {
                before.art_added = true;
            }
        }
        before
    });
    match r {
        Ok(b) => Ok(b),
        Err(Some(e)) => Err(e),
        Err(None) => write_tags_generic(path, vals, cover),
    }
}

/// Puts back what `before` says (when the original bytes cannot be).
pub fn restore_tags(path: &Path, before: &Before) -> Result<(), String> {
    let r = edit(path, |d| {
        d.set(&before.tags.iter().filter_map(|(n, old)| Some((key(n)?, old.clone()))).collect::<Vec<_>>());
        for (f, v) in &before.junk {
            d.add_back(f, v);
        }
        if before.art_added {
            d.remove_front_cover();
        }
    });
    match r {
        Ok(()) => Ok(()),
        Err(Some(e)) => Err(e),
        Err(None) => restore_tags_generic(path, before),
    }
}

/// The last resort, for a format without its own tag here: lofty's common
/// tag (fields it does not know of may not stay).
fn write_tags_generic(path: &Path, vals: &[(String, String)], cover: Option<&[u8]>) -> Result<Before, String> {
    let mut f = lofty::read_from_path(path).map_err(|e| format!("tags of {}: {e}", path.display()))?;
    if f.primary_tag().is_none() {
        let t = f.primary_tag_type();
        f.insert_tag(Tag::new(t));
    }
    let tag = f.primary_tag_mut().ok_or("no tag")?;
    let mut before = Before::default();
    for (name, val) in vals {
        let Some(k) = key(name) else { continue };
        before.tags.push((name.clone(), tag.get_string(k.clone()).map(str::to_string)));
        tag.insert_text(k, val.clone());
    }
    if let Some(img) = cover {
        if tag.picture_count() == 0 && img.len() > 8 {
            tag.push_picture(cover_picture(img));
            before.art_added = true;
        }
    }
    f.save_to_path(path, WriteOptions::default()).map_err(|e| format!("writing the tags of {}: {e}", path.display()))?;
    Ok(before)
}

fn restore_tags_generic(path: &Path, before: &Before) -> Result<(), String> {
    let mut f = lofty::read_from_path(path).map_err(|e| format!("tags of {}: {e}", path.display()))?;
    let Some(tag) = f.primary_tag_mut() else { return Ok(()) };
    for (name, old) in &before.tags {
        let Some(k) = key(name) else { continue };
        match old {
            Some(v) => {
                tag.insert_text(k, v.clone());
            }
            None => tag.remove_key(k),
        }
    }
    if before.art_added {
        tag.remove_picture_type(PictureType::CoverFront);
    }
    f.save_to_path(path, WriteOptions::default()).map_err(|e| format!("writing the tags of {}: {e}", path.display()))
}

/// The sound of a file as one number: every decoded sample (PCM), or the bytes
/// of the DSD data (DSF). None: neither can be read (the file is then moved,
/// never written).
pub fn sound_digest(path: &Path) -> Option<(u64, u64)> {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    if ext == "dsf" {
        return dsf_digest(path);
    }
    let (frames, _, _) = crate::audio::converter::decode::probe_input_frames(path)?;
    let mut h = DefaultHasher::new();
    let mut n = 0u64;
    crate::audio::converter::decode::decode_in_pieces(path, frames as usize, &mut |_| {}, &mut |l, r| {
        for (a, b) in l.iter().zip(r) {
            h.write_u64(a.to_bits());
            h.write_u64(b.to_bits());
        }
        n += l.len() as u64;
        true
    })
    .ok()?;
    (n > 0).then(|| (n, h.finish()))
}

/// A DSF file's `data` chunk, hashed (its tags live past it).
fn dsf_digest(path: &Path) -> Option<(u64, u64)> {
    let mut f = std::fs::File::open(path).ok()?;
    let mut head = [0u8; 28];
    f.read_exact(&mut head).ok()?;
    if &head[0..4] != b"DSD " {
        return None;
    }
    let mut at = u64::from_le_bytes(head[4..12].try_into().ok()?);
    loop {
        f.seek(SeekFrom::Start(at)).ok()?;
        let mut ch = [0u8; 12];
        f.read_exact(&mut ch).ok()?;
        let size = u64::from_le_bytes(ch[4..12].try_into().ok()?);
        if &ch[0..4] == b"data" {
            let mut left = size.saturating_sub(12);
            let len = left;
            let mut h = DefaultHasher::new();
            let mut buf = vec![0u8; 1 << 20];
            while left > 0 {
                let k = left.min(buf.len() as u64) as usize;
                f.read_exact(&mut buf[..k]).ok()?;
                h.write(&buf[..k]);
                left -= k as u64;
            }
            return Some((len, h.finish()));
        }
        if size < 12 {
            return None;
        }
        at += size;
    }
}

/// One file of a batch, as written down before it is touched.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Moved {
    pub from: String,
    pub to: String,
    #[serde(default)]
    pub before: Option<Before>,
    /// Done: the file is at `to`.
    #[serde(default)]
    pub done: bool,
    /// The original's own bytes where the new file differs (its tags as they
    /// were, every frame and picture): Undo puts them back byte for byte.
    #[serde(default)]
    pub orig: Option<Orig>,
    /// Lost: done, but the file is neither at `to` nor back at `from` (deleted
    /// outside Aura). Not counted, merged or undone; nothing on disk is touched.
    #[serde(default, skip_serializing_if = "is_false")]
    pub lost: bool,
}

fn is_false(b: &bool) -> bool {
    !*b
}

impl Moved {
    /// At its place, as far as the journal knows (done and not lost).
    pub fn live(&self) -> bool {
        self.done && !self.lost
    }
}

/// The bytes of the original that the written file does not share: the new
/// file is `head` bytes alike, then differs, then `tail` bytes alike to its
/// end. The original's differing part is kept in `file`; `new_len` and
/// `new_hash` tell the new file as it was written (changed since: the tags
/// are put back one by one instead).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Orig {
    pub file: String,
    pub head: u64,
    pub tail: u64,
    pub new_len: u64,
    pub new_hash: u64,
}

/// The most of an original kept for Undo (its tags with their pictures).
const ORIG_MAX: u64 = 48 << 20;

fn file_hash(path: &Path) -> Option<u64> {
    let mut f = std::io::BufReader::with_capacity(1 << 20, std::fs::File::open(path).ok()?);
    let mut h = DefaultHasher::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            return Some(h.finish());
        }
        h.write(&buf[..n]);
    }
}

fn read_at(f: &mut std::fs::File, at: u64, buf: &mut [u8]) -> std::io::Result<()> {
    f.seek(SeekFrom::Start(at))?;
    f.read_exact(buf)
}

/// Keeps the part of `orig` that `new` does not share, in `keep`.
fn keep_orig(orig: &Path, new: &Path, keep: &Path) -> Option<Orig> {
    const C: usize = 1 << 16;
    let (la, lb) = (std::fs::metadata(orig).ok()?.len(), std::fs::metadata(new).ok()?.len());
    let mut fa = std::fs::File::open(orig).ok()?;
    let mut fb = std::fs::File::open(new).ok()?;
    let (mut ba, mut bb) = (vec![0u8; C], vec![0u8; C]);
    let most = la.min(lb);
    let mut head = 0u64;
    while head < most {
        let n = (most - head).min(C as u64) as usize;
        read_at(&mut fa, head, &mut ba[..n]).ok()?;
        read_at(&mut fb, head, &mut bb[..n]).ok()?;
        match ba[..n].iter().zip(&bb[..n]).position(|(a, b)| a != b) {
            Some(i) => {
                head += i as u64;
                break;
            }
            None => head += n as u64,
        }
    }
    let mut tail = 0u64;
    let room = most - head;
    while tail < room {
        let n = (room - tail).min(C as u64) as usize;
        read_at(&mut fa, la - tail - n as u64, &mut ba[..n]).ok()?;
        read_at(&mut fb, lb - tail - n as u64, &mut bb[..n]).ok()?;
        match ba[..n].iter().rev().zip(bb[..n].iter().rev()).position(|(a, b)| a != b) {
            Some(i) => {
                tail += i as u64;
                break;
            }
            None => tail += n as u64,
        }
    }
    let len = la - head - tail;
    if len > ORIG_MAX {
        return None;
    }
    let mut part = vec![0u8; len as usize];
    read_at(&mut fa, head, &mut part).ok()?;
    std::fs::create_dir_all(keep).ok()?;
    let file = keep.join(format!("{}.orig", aura_organizer::cache::key(&format!("{}|{}", orig.display(), new.display()))));
    std::fs::write(&file, &part).ok()?;
    Some(Orig { file: file.display().to_string(), head, tail, new_len: lb, new_hash: file_hash(new)? })
}

/// The original back from `o` and the file at `to`, as `out`. None: `to` is
/// not the file that was written, or the kept part is gone.
fn put_orig(o: &Orig, to: &Path, out: &Path) -> Option<()> {
    if std::fs::metadata(to).ok()?.len() != o.new_len || file_hash(to)? != o.new_hash {
        return None;
    }
    let part = std::fs::read(&o.file).ok()?;
    let mut src = std::fs::File::open(to).ok()?;
    let mut dst = std::io::BufWriter::new(std::fs::File::create(out).ok()?);
    let ok = (|| -> std::io::Result<()> {
        std::io::copy(&mut (&mut src).take(o.head), &mut dst)?;
        dst.write_all(&part)?;
        src.seek(SeekFrom::Start(o.new_len - o.tail))?;
        std::io::copy(&mut src, &mut dst)?;
        dst.flush()?;
        dst.get_ref().sync_all()
    })();
    drop(dst);
    if ok.is_err() {
        let _ = std::fs::remove_file(out);
        return None;
    }
    Some(())
}

/// An album applied at once (one line of the journal per change of it).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Batch {
    pub id: u64,
    pub at: u64,
    pub title: String,
    pub files: Vec<Moved>,
    /// begun · done · undone · lost (every file deleted outside Aura)
    pub state: String,
    /// The cover file written beside the album (removed again by Undo).
    #[serde(default)]
    pub cover_file: Option<String>,
    /// The music folder the album was sorted into (Undo clears the emptied
    /// folders up to it). None: an older batch, sorted into NEW LIBRARY.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root: Option<String>,
}

/// The journal: one JSON line per batch state; the last line of an id wins.
pub struct Journal {
    file: PathBuf,
}

impl Journal {
    pub fn new(file: PathBuf) -> Journal {
        Journal { file }
    }

    pub fn write(&self, b: &Batch) -> Result<(), String> {
        if let Some(d) = self.file.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&self.file).map_err(|e| e.to_string())?;
        let mut line = serde_json::to_vec(b).map_err(|e| e.to_string())?;
        line.push(b'\n');
        f.write_all(&line).map_err(|e| e.to_string())?;
        f.sync_data().map_err(|e| e.to_string())
    }

    /// Every batch as it stands, oldest first.
    pub fn batches(&self) -> Vec<Batch> {
        let Ok(f) = std::fs::File::open(&self.file) else { return vec![] };
        let mut by: Vec<Batch> = Vec::new();
        for line in std::io::BufReader::new(f).lines().map_while(Result::ok) {
            let Ok(b) = serde_json::from_str::<Batch>(&line) else { continue };
            match by.iter_mut().find(|x| x.id == b.id) {
                Some(x) => *x = b,
                None => by.push(b),
            }
        }
        by
    }

    pub fn next_id(&self) -> u64 {
        self.batches().iter().map(|b| b.id).max().unwrap_or(0) + 1
    }
}

/// Moves `from` to `to` on the same disk, never over a file that is there.
pub fn move_file(from: &Path, to: &Path) -> Result<(), String> {
    if to.exists() {
        return Err(format!("{} is there already", to.display()));
    }
    if let Some(d) = to.parent() {
        std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
    }
    std::fs::rename(from, to).map_err(|e| format!("moving {}: {e}", from.display()))
}

/// What became of one file.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    /// Moved, with its tags (and maybe the cover) written.
    Done { art_added: bool },
    /// Moved only: its tags cannot be written here (or its sound not read).
    MovedOnly,
    /// Left where it was, and why.
    Kept(String),
}

/// Applies one file: tags written on a copy in `work`, the copy's sound
/// checked against the original's, the copy put at `to`, the original
/// removed. `m.before` is filled in, and `m.orig` (the original's differing
/// bytes, kept in `keep`) when there is a `keep`. Anything wrong: the
/// original stays.
pub fn apply_file(m: &mut Moved, vals: &[(String, String)], cover: Option<&[u8]>, work: &Path, keep: Option<&Path>) -> Outcome {
    let from = PathBuf::from(&m.from);
    let to = PathBuf::from(&m.to);
    if to.exists() {
        return Outcome::Kept(format!("{} is there already", to.display()));
    }
    let digest = if writable(&from) { sound_digest(&from) } else { None };
    let Some(d0) = digest else {
        return match move_file(&from, &to) {
            Ok(()) => {
                m.done = true;
                move_sidecars(&from, &to);
                Outcome::MovedOnly
            }
            Err(e) => Outcome::Kept(e),
        };
    };
    if let Err(e) = std::fs::create_dir_all(work) {
        return Outcome::Kept(format!("{}: {e}", work.display()));
    }
    let tmp = work.join(format!("{}.{}", aura_organizer::cache::key(&m.from), from.extension().and_then(|e| e.to_str()).unwrap_or("x")));
    let _ = std::fs::remove_file(&tmp);
    if let Err(e) = std::fs::copy(&from, &tmp) {
        return Outcome::Kept(format!("copying {}: {e}", from.display()));
    }
    let before = match write_tags(&tmp, vals, cover) {
        Ok(b) => b,
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            return Outcome::Kept(e);
        }
    };
    if sound_digest(&tmp) != Some(d0) {
        let _ = std::fs::remove_file(&tmp);
        return Outcome::Kept("its sound would change: left as it was".into());
    }
    let orig = keep.and_then(|k| keep_orig(&from, &tmp, k));
    if let Err(e) = move_file(&tmp, &to) {
        let _ = std::fs::remove_file(&tmp);
        if let Some(o) = orig {
            let _ = std::fs::remove_file(o.file);
        }
        return Outcome::Kept(e);
    }
    m.orig = orig;
    let art_added = before.art_added;
    m.before = Some(before);
    m.done = true;
    if let Err(e) = std::fs::remove_file(&from) {
        // The original could not go: the new one is the extra, it goes.
        let _ = std::fs::remove_file(&to);
        if let Some(o) = m.orig.take() {
            let _ = std::fs::remove_file(o.file);
        }
        m.done = false;
        return Outcome::Kept(format!("removing {}: {e}", from.display()));
    }
    move_sidecars(&from, &to);
    Outcome::Done { art_added }
}

/// The files Aura keeps beside a track (the Hybrid-Phase analysis:
/// `<name>.hp_kit.json`, `<stem>.onset_envelope.json`; lyrics `<stem>.lrc`),
/// for a track at `audio`.
fn sidecars_of(audio: &Path) -> Vec<PathBuf> {
    let (Some(dir), Some(name), Some(stem)) = (audio.parent(), audio.file_name(), audio.file_stem()) else { return vec![] };
    let (name, stem) = (name.to_string_lossy(), stem.to_string_lossy());
    vec![dir.join(format!("{name}.hp_kit.json")), dir.join(format!("{stem}.onset_envelope.json")), dir.join(format!("{stem}.lrc"))]
}

/// Moves a track's own files along with it (Anton 08.12: the analysis stayed
/// behind in the emptied folder). One that cannot go stays where it was.
pub fn move_sidecars(from_audio: &Path, to_audio: &Path) {
    for (a, b) in sidecars_of(from_audio).into_iter().zip(sidecars_of(to_audio)) {
        if a.exists() && !b.exists() {
            let _ = std::fs::rename(&a, &b);
        }
    }
}

/// Undoes one file: tags back, moved back. Err: it stays as it is.
pub fn undo_file(m: &Moved) -> Result<(), String> {
    if !m.done {
        return Ok(());
    }
    let to = Path::new(&m.to);
    let from = Path::new(&m.from);
    if !to.exists() {
        return Err(format!("{} is gone", to.display()));
    }
    // Byte for byte when the file is still the one written.
    if let Some(o) = &m.orig {
        let out = PathBuf::from(format!("{}.aura-undo", m.to));
        if put_orig(o, to, &out).is_some() {
            if let Err(e) = move_file(&out, from) {
                let _ = std::fs::remove_file(&out);
                return Err(e);
            }
            let _ = std::fs::remove_file(to);
            let _ = std::fs::remove_file(&o.file);
            move_sidecars(to, from);
            return Ok(());
        }
    }
    if let Some(b) = &m.before {
        restore_tags(to, b)?;
    }
    move_file(to, from)?;
    move_sidecars(to, from);
    if let Some(o) = &m.orig {
        let _ = std::fs::remove_file(&o.file);
    }
    Ok(())
}

/// Removes folders left empty under `stop` (not `stop` itself), walking up
/// from `dir`.
pub fn prune(dir: &Path, stop: &Path) {
    let mut d = dir.to_path_buf();
    while d.starts_with(stop) && d != stop {
        // A folder a download is about to fill stays, even empty.
        if super::busy::touches(&d) || std::fs::remove_dir(&d).is_err() {
            break;
        }
        match d.parent() {
            Some(p) => d = p.to_path_buf(),
            None => break,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("aura-apply-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn choice() -> Choice {
        Choice {
            recording: "rec-1".into(),
            release: "rel-1".into(),
            release_group: "rg-1".into(),
            kind: "Album".into(),
            title: "Get Lucky".into(),
            artist: "Daft Punk".into(),
            album: "Random Access Memories".into(),
            album_artist: "Daft Punk".into(),
            year: Some(2013),
            track: 8,
            tracks: 13,
            disc: 1,
            confidence: 0.97,
            others: vec![],
        }
    }

    #[test]
    fn a_wav_is_tagged_moved_and_brought_back_with_its_sound_untouched() {
        let d = tmp("wav");
        let from = d.join("in").join("01 track.wav");
        std::fs::create_dir_all(from.parent().unwrap()).unwrap();
        crate::library::index::tests::write_wav(&from, 44_100, 16, 44_100 * 3);
        let original = std::fs::read(&from).unwrap();
        let sound = sound_digest(&from).unwrap();
        // Aura's analysis beside the track goes with it, and comes back on Undo.
        std::fs::write(from.with_file_name("01 track.wav.hp_kit.json"), b"{}").unwrap();
        std::fs::write(from.with_file_name("01 track.onset_envelope.json"), b"{}").unwrap();
        let to = d.join("NEW LIBRARY").join("Daft Punk").join("2013 - Random Access Memories").join("08. Get Lucky.wav");
        let mut m = Moved { from: from.display().to_string(), to: to.display().to_string(), before: None, done: false, orig: None, lost: false };
        let out = apply_file(&mut m, &values(&choice()), Some(&[0xFF, 0xD8, 0xFF, 0xE0, 0, 0x10, b'J', b'F', b'I', b'F']), &d.join("work"), Some(&d.join("undo")));
        assert_eq!(out, Outcome::Done { art_added: true });
        assert!(!from.exists() && to.exists());
        assert_eq!(sound_digest(&to), Some(sound), "the sound is the same");
        assert!(to.with_file_name("08. Get Lucky.wav.hp_kit.json").exists() && to.with_file_name("08. Get Lucky.onset_envelope.json").exists());
        assert!(!from.with_file_name("01 track.wav.hp_kit.json").exists());
        let tagged = lofty::read_from_path(&to).unwrap();
        let t = tagged.primary_tag().unwrap();
        assert_eq!(t.get_string(ItemKey::TrackTitle), Some("Get Lucky"));
        assert_eq!(t.get_string(ItemKey::AlbumArtist), Some("Daft Punk"));
        assert_eq!(t.picture_count(), 1);

        undo_file(&m).unwrap();
        assert!(from.with_file_name("01 track.wav.hp_kit.json").exists() && from.with_file_name("01 track.onset_envelope.json").exists());
        assert!(from.exists() && !to.exists());
        assert_eq!(sound_digest(&from), Some(sound));
        let back = lofty::read_from_path(&from).unwrap();
        let t = back.primary_tag();
        assert!(t.is_none_or(|t| t.get_string(ItemKey::TrackTitle).is_none() && t.picture_count() == 0));
        // Byte for byte as it was, and nothing kept any more.
        assert_eq!(std::fs::read(&from).unwrap(), original);
        assert!(m.orig.as_ref().is_some_and(|o| !Path::new(&o.file).exists()));
        prune(to.parent().unwrap(), &d);
        assert!(!d.join("NEW LIBRARY").exists());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_taken_place_keeps_the_file_where_it_is() {
        let d = tmp("taken");
        let from = d.join("a.wav");
        let to = d.join("b.wav");
        crate::library::index::tests::write_wav(&from, 44_100, 16, 4410);
        crate::library::index::tests::write_wav(&to, 44_100, 16, 4410);
        let mut m = Moved { from: from.display().to_string(), to: to.display().to_string(), before: None, done: false, orig: None, lost: false };
        assert!(matches!(apply_file(&mut m, &values(&choice()), None, &d.join("w"), None), Outcome::Kept(_)));
        assert!(from.exists());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn the_journal_keeps_the_last_state_of_each_batch() {
        let d = tmp("journal");
        let j = Journal::new(d.join("journal.jsonl"));
        let mut b = Batch { id: j.next_id(), at: 1, title: "A".into(), files: vec![], state: "begun".into(), cover_file: None, root: None };
        j.write(&b).unwrap();
        b.state = "done".into();
        j.write(&b).unwrap();
        let b2 = Batch { id: j.next_id(), at: 2, title: "B".into(), files: vec![], state: "begun".into(), cover_file: None, root: None };
        j.write(&b2).unwrap();
        let all = j.batches();
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].state, "done");
        assert_eq!(all[1].id, 2);
        let _ = std::fs::remove_dir_all(d);
    }

    /// A FLAC of a tone, made by the converter's own encoder.
    fn write_flac(p: &Path) {
        let (l, r) = crate::audio::converter::decode::tests::grid_signal(44_100 * 2, 7);
        crate::audio::converter::encode::encode_flac(&l, &r, 44_100, p, &[], &[]).expect("encode");
    }

    /// An MP3 of silent frames (MPEG-1 layer III, 128k, 44.1 kHz), made here.
    fn write_mp3(p: &Path) {
        let mut out = Vec::new();
        for _ in 0..40 {
            let mut f = vec![0u8; 417];
            f[..4].copy_from_slice(&[0xFF, 0xFB, 0x90, 0x00]);
            out.extend_from_slice(&f);
        }
        std::fs::write(p, out).unwrap();
    }

    fn vorbis_items(p: &Path) -> Vec<(String, String)> {
        let mut fh = std::fs::File::open(p).unwrap();
        let f = lofty::flac::FlacFile::read_from(&mut fh, lofty::config::ParseOptions::new()).unwrap();
        let mut v: Vec<(String, String)> = f.vorbis_comments().map(|c| c.items().map(|(k, v)| (k.to_uppercase(), v.to_string())).collect()).unwrap_or_default();
        v.sort();
        v
    }

    fn id3_frames(p: &Path) -> Vec<String> {
        let mut fh = std::fs::File::open(p).unwrap();
        let f = lofty::mpeg::MpegFile::read_from(&mut fh, lofty::config::ParseOptions::new()).unwrap();
        let mut v: Vec<String> = f.id3v2().map(|t| t.iter().map(|f| format!("{f:?}")).collect()).unwrap_or_default();
        v.sort();
        v
    }

    /// The fields our keys are kept in, in Vorbis comments.
    fn our_vorbis_keys() -> Vec<String> {
        let all: Vec<(ItemKey, String)> = KEYS.iter().map(|(_, k)| (k.clone(), "1".to_string())).collect();
        VorbisComments::from(one_tag(&all)).items().map(|(k, _)| k.to_uppercase()).collect()
    }

    #[test]
    fn a_flac_keeps_every_field_but_ours_loses_its_junk_genre_and_comes_back_byte_for_byte() {
        let d = tmp("flac");
        let from = d.join("in").join("02 x.flac");
        std::fs::create_dir_all(from.parent().unwrap()).unwrap();
        write_flac(&from);
        assert!(sound_digest(&from).is_some(), "raw flac decodes");
        {
            let mut fh = std::fs::OpenOptions::new().read(true).write(true).open(&from).unwrap();
            let mut f = lofty::flac::FlacFile::read_from(&mut fh, lofty::config::ParseOptions::new()).unwrap();
            let mut vc = VorbisComments::default();
            for (k, v) in [("GENRE", "Rock"), ("GENRE", "Nmuz.net"), ("GENRE", "Pop"), ("ALBUMARTIST", "A"), ("ALBUMARTIST", "B"), ("ALBUM ARTIST", "A"), ("ALBUM ARTIST", "B"), ("TRACKNUMBER", "02"), ("CUSTOMFIELD", "keep me"), ("REPLAYGAIN_TRACK_GAIN", "-6.5 dB"), ("TITLE", "old")] {
                vc.push(k.into(), v.into());
            }
            f.set_vorbis_comments(vc);
            fh.rewind().unwrap();
            f.save_to(&mut fh, WriteOptions::default()).unwrap();
        }
        let original = std::fs::read(&from).unwrap();
        let sound = sound_digest(&from).unwrap();
        let before = vorbis_items(&from);
        let to = d.join("NEW LIBRARY").join("Daft Punk").join("2013 - RAM").join("08. Get Lucky.flac");
        let mut m = Moved { from: from.display().to_string(), to: to.display().to_string(), before: None, done: false, orig: None, lost: false };
        assert_eq!(apply_file(&mut m, &values(&choice()), None, &d.join("work"), Some(&d.join("undo"))), Outcome::Done { art_added: false });
        assert_eq!(sound_digest(&to), Some(sound));
        let ours = our_vorbis_keys();
        let after = vorbis_items(&to);
        let others = |v: &[(String, String)]| v.iter().filter(|(k, _)| !ours.contains(k)).cloned().collect::<Vec<_>>();
        let mut expect = others(&before);
        expect.retain(|(k, v)| !(k == "GENRE" && v == "Nmuz.net"));
        assert_eq!(others(&after), expect, "fields not ours stay as they were, the junk genre goes");
        assert!(after.contains(&("TITLE".into(), "Get Lucky".into())));
        assert_eq!(after.iter().filter(|(k, _)| k == "ALBUMARTIST").count(), 1, "ours: one value");
        assert!(after.contains(&("TRACKNUMBER".into(), "8".into())), "{after:?}");
        assert_eq!(m.before.as_ref().unwrap().junk, vec![("GENRE".to_string(), "Nmuz.net".to_string())]);

        // Undo's second way (the file changed since): the fields come back.
        let side = d.join("side.flac");
        std::fs::copy(&to, &side).unwrap();
        restore_tags(&side, m.before.as_ref().unwrap()).unwrap();
        let mut back2 = vorbis_items(&side);
        let mut want = before.clone();
        // TRACKNUMBER "02" reads as 2 the common way.
        want.iter_mut().filter(|(k, _)| k == "TRACKNUMBER").for_each(|(_, v)| *v = "2".into());
        want.retain(|(k, _)| k != "ALBUMARTIST" && k != "TITLE");
        back2.retain(|(k, _)| k != "ALBUMARTIST" && k != "TITLE");
        assert_eq!(back2, want);

        undo_file(&m).unwrap();
        assert_eq!(std::fs::read(&from).unwrap(), original, "byte for byte");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn an_mp3_keeps_its_frames_but_ours_loses_its_junk_and_comes_back_byte_for_byte() {
        let d = tmp("mp3");
        let from = d.join("in").join("02 x.mp3");
        std::fs::create_dir_all(from.parent().unwrap()).unwrap();
        write_mp3(&from);
        // An ID3v2.3 tag as taggers write it: two STYLE frames (lofty reads
        // one), UTF-16 text, a private frame, a junk genre and comment.
        let fr = |id: &str, body: &[u8]| -> Vec<u8> {
            let mut v = id.as_bytes().to_vec();
            v.extend_from_slice(&(body.len() as u32).to_be_bytes());
            v.extend_from_slice(&[0, 0]);
            v.extend_from_slice(body);
            v
        };
        let utf16 = |s: &str| -> Vec<u8> {
            let mut v = vec![0xFF, 0xFE];
            v.extend(s.encode_utf16().flat_map(u16::to_le_bytes));
            v
        };
        let style = |s: &str| -> Vec<u8> {
            let mut b = vec![1];
            b.extend(utf16("STYLE"));
            b.extend_from_slice(&[0, 0]);
            b.extend(utf16(s));
            fr("TXXX", &b)
        };
        let keep = [style("Industrial"), style("Dubstep"), fr("TXXX", b" CUSTOM keep me"), fr("PRIV", b"com.example ")];
        let mut body: Vec<u8> = keep.concat();
        body.extend(fr("TCON", b" Rock Nmuz.net Pop"));
        body.extend(fr("COMM", b" eng Downloaded from www.Nmuz.net"));
        body.extend(fr("TRCK", b" 02/12"));
        body.extend(fr("TIT2", b" old"));
        body.resize(body.len() + 64, 0);
        let mut tag = b"ID3  ".to_vec();
        tag.extend_from_slice(&syncsafe(body.len()));
        tag.extend(body);
        tag.extend(std::fs::read(&from).unwrap());
        std::fs::write(&from, tag).unwrap();
        let original = std::fs::read(&from).unwrap();
        let sound = sound_digest(&from).expect("silent frames decode");
        let to = d.join("NEW LIBRARY").join("Daft Punk").join("2013 - RAM").join("08. Get Lucky.mp3");
        let mut m = Moved { from: from.display().to_string(), to: to.display().to_string(), before: None, done: false, orig: None, lost: false };
        assert_eq!(apply_file(&mut m, &values(&choice()), None, &d.join("work"), Some(&d.join("undo"))), Outcome::Done { art_added: false });
        assert_eq!(sound_digest(&to), Some(sound));
        let bytes = std::fs::read(&to).unwrap();
        for k in &keep {
            assert!(bytes.windows(k.len()).any(|w| w == k.as_slice()), "an untouched frame lies as it lay");
        }
        let after = id3_frames(&to);
        let has = |s: &str| after.iter().any(|f| f.contains(s));
        assert!(has("\"Rock\\0Pop\"") && !has("Rock\\0Nmuz"), "{after:#?}");
        assert!(has("keep me"), "{after:#?}");
        assert!(!has("Downloaded from"), "the junk comment goes");
        assert!(has("Get Lucky") && !has("\"old\""));
        assert!(has("\"8/13\""), "{after:#?}");
        let junk = &m.before.as_ref().unwrap().junk;
        assert!(junk.contains(&("TCON".to_string(), "Nmuz.net".to_string())) && junk.iter().any(|(f, _)| f == "COMM:"), "{junk:?}");
        undo_file(&m).unwrap();
        assert_eq!(std::fs::read(&from).unwrap(), original, "byte for byte");
        let _ = std::fs::remove_dir_all(d);
    }
}
