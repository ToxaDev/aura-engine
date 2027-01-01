//! What the catalog lists, by the rules (`rules/40-brainz.js`, `radio_*`):
//! the services whose terms forbid a client like this one, the formats the
//! player plays, how a station's record is read, how a search is asked and
//! how the lists are sorted. Here only the bridge to them; the network is
//! `rb`'s.

#[cfg(test)]
use serde_json::json;
use serde_json::Value;

/// A rule's answer; an engine that fails is told once in the log.
pub(super) fn rule(name: &str, arg: &Value) -> Result<Value, String> {
    static TOLD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    aura_rules::call(name, arg).inspect_err(|e| {
        if !TOLD.swap(true, std::sync::atomic::Ordering::Relaxed) {
            eprintln!("[radio] rule {name}: {e}");
        }
    })
}

/// Whether the player plays a format.
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Support {
    Plays,
    /// Listed, marked "not supported yet".
    NotYet,
    /// A TV channel's stream: not listed.
    Video,
}

/// The revision of the rules' formats table: a station remembered as
/// failing on its format under an older one is tried again. 0 when the
/// rules cannot say.
pub fn formats_rev() -> u32 {
    rule("radio_formats_rev", &Value::Null).ok().and_then(|v| v.as_u64()).map_or(0, |v| v as u32)
}

/// Whether a station Radio Browser lists with `codec` (its names, comma
/// separated) and `hls` plays here. A codec not in the table is "not yet".
#[cfg(test)]
pub fn support(codec: &str, hls: bool) -> Support {
    match rule("radio_support", &json!({ "codec": codec, "hls": hls })).ok().as_ref().and_then(Value::as_str) {
        Some("plays") => Support::Plays,
        Some("video") => Support::Video,
        _ => Support::NotYet,
    }
}

/// The host of an http(s) address, lower case.
#[cfg(test)]
fn host(url: &str) -> Option<String> {
    rule("radio_host", &json!(url)).ok().and_then(|v| v.as_str().map(str::to_string))
}

/// Whether a station is one of a service that forbids third-party clients:
/// by any of its addresses (stream, resolved stream, home page, icon) or
/// its name. When the rules cannot say: blocked.
#[cfg(test)]
pub fn blocked(name: &str, addresses: &[&str]) -> bool {
    rule("radio_blocked", &json!({ "name": name, "addresses": addresses })).ok().and_then(|v| v.as_bool()).unwrap_or(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_formats_the_player_plays() {
        for c in ["MP3", "mp3", "AAC", "FLAC", "OGG", "UNKNOWN", "", " MP3 "] {
            assert_eq!(support(c, false), Support::Plays, "{c:?}");
        }
        // HE-AAC and Opus play; a name nobody listed is not assumed.
        assert_eq!(support("AAC+", false), Support::Plays);
        assert_eq!(support("OPUS", false), Support::Plays);
        assert_eq!(support("MP4", false), Support::NotYet);
        // HLS plays as far as its codec does.
        assert_eq!(support("AAC", true), Support::Plays);
        assert_eq!(support("MP3", true), Support::Plays);
        assert_eq!(support("", true), Support::Plays);
        assert_eq!(support("AAC+", true), Support::Plays);
        // TV channels are not listed.
        assert_eq!(support("AAC,H.264", false), Support::Video);
        assert_eq!(support("UNKNOWN,H.264", true), Support::Video);
        assert_eq!(support("FLV", false), Support::Video);
    }

    #[test]
    fn a_service_that_forbids_clients_is_not_listed() {
        // By its addresses, under its domain at any depth.
        assert!(blocked("Groove Salad", &["https://ice1.somafm.com/groovesalad-256-mp3"]));
        assert!(blocked("Groove Salad", &["http://example.org/x", "https://somafm.com/"]));
        assert!(blocked("Drone Zone", &["http://user@SomaFM.com:8000/drone"]));
        // By its name.
        assert!(blocked("SomaFM: Groove Salad", &["http://example.org/x"]));
        assert!(blocked("Soma FM Drone Zone", &[]));
        // Not a look-alike domain, not a name that merely contains "soma".
        assert!(!blocked("Groove", &["https://notsomafm.com/x", "https://somafm.com.example.org/"]));
        assert!(!blocked("Radio Somalia", &["http://example.org/x"]));
        assert!(!blocked("Radio Paradise", &["https://stream.radioparadise.com/flac", "", "not an address"]));
    }

    #[test]
    fn hosts_are_read_from_any_address_form() {
        assert_eq!(host("https://Stream.Example.org:8443/a?b#c").as_deref(), Some("stream.example.org"));
        assert_eq!(host("http://[2a01:4f8::1]:80/x").as_deref(), Some("2a01:4f8::1"));
        assert_eq!(host("http://example.org.").as_deref(), Some("example.org"));
        assert_eq!(host("example.org/x"), None);
        assert_eq!(host("http:///x"), None);
    }
}
