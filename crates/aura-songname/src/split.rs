//! How a cleaned line was read as artist and title: by a separator, by
//! quotes, by "Title by Artist", by a page title's known shape (Spotify,
//! Яндекс Музыка, Shazam), and, the strongest hint, by the artists the
//! library already has. The reading itself is in `rules/10-songname.js`.

/// How the split was found; each says how sure it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Method {
    /// A page title or share text of a known service.
    Template,
    /// An artist the library has, found in the line.
    Library,
    /// "Artist - Title".
    Separator,
    /// `Artist "Title"`.
    Quotes,
    /// "Title by Artist".
    By,
    /// Only a title: no artist in the line.
    TitleOnly,
    /// A music catalog named the song (`resolve`).
    Catalog,
}
