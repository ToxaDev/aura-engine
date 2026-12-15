//! The library organizer's own logic, kept apart from the engine so it builds
//! and tests in seconds: a file's sound fingerprint (Chromaprint), the lookups
//! that name it (AcoustID, MusicBrainz, Cover Art Archive) behind a rate
//! limiter and a disk cache, the choice of the release a file belongs to, the
//! clean-up of names and tags, and the sort plan (where each file would go).
//!
//! Nothing here touches a music file: the engine (`aura_core::library`) feeds
//! the audio, does the HTTP through its own client and carries out a plan.

pub mod acoustid;
pub mod cache;
pub mod fingerprint;
pub mod http;
pub mod identify;
pub mod junk;
pub mod matcher;
pub mod musicbrainz;
pub mod names;
pub mod plan;

/// The User-Agent MusicBrainz asks for: the app, its version and where to
/// reach its makers. Anonymous agents are throttled hard.
pub fn user_agent(version: &str) -> String {
    format!("AuraEngine/{version} ( https://github.com/ToxaDev/aura-engine )")
}
