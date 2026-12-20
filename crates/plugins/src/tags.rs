//! The tags a plugin may carry in its manifest, which lists filter and search by. Rufin keeps
//! the list, so it can name each tag in the person's language; one it does not know is left
//! out, so a tag added later does not keep an older Rufin from reading a plugin.

use localization::{language_name, msgid, tr};

/// What a plugin is for, by tag, with the name its chip shows.
const PURPOSES: &[(&str, &str)] = &[
    ("lyrics", msgid("Lyrics")),
    ("scrobbling", msgid("Scrobbling")),
    ("radio", msgid("Radio")),
    ("streaming", msgid("Streaming")),
    ("cloud", msgid("Cloud")),
    ("metadata", msgid("Metadata")),
    ("artwork", msgid("Artwork")),
    ("export", msgid("Export")),
    ("devices", msgid("Devices")),
    ("video", msgid("Video")),
    ("podcasts", msgid("Podcasts")),
    ("social", msgid("Social")),
];

/// The name a tag shows in the person's language, when Rufin knows it: a purpose, or the code
/// of a language, such as `es`, for a plugin made for that language's listeners, named in
/// that language.
pub fn tag_name(tag: &str) -> Option<String> {
    PURPOSES
        .iter()
        .find(|(known, _)| *known == tag)
        .map(|(_, name)| tr(name))
        .or_else(|| language_name(tag).map(str::to_owned))
}

/// Where a tag goes among others: purposes in their order, then languages by name.
pub fn tag_order(tag: &str) -> (usize, String) {
    let purpose = PURPOSES.iter().position(|(known, _)| *known == tag);
    (
        purpose.unwrap_or(PURPOSES.len()),
        tag_name(tag).unwrap_or_default().to_lowercase(),
    )
}

/// Every tag Rufin knows, for a source's checks to name.
pub fn known_tags() -> Vec<&'static str> {
    PURPOSES.iter().map(|(tag, _)| *tag).collect()
}
