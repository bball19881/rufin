//! The tags of a file Rufin encoded to be played elsewhere.

use std::path::Path;

use ::lofty::config::WriteOptions;
use ::lofty::picture::{MimeType, Picture, PictureType};
use ::lofty::tag::{ItemKey, Tag, TagExt};
use serde::Deserialize;

/// What such a file says of itself. A field left out is not written.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct ExportTags {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub album_artist: Option<String>,
    pub track: Option<u32>,
    pub disc: Option<u32>,
    pub year: Option<u32>,
    pub genre: Option<String>,
}

impl ExportTags {
    /// These, with each field `over` names in place of this one's.
    pub fn with(self, over: Self) -> Self {
        Self {
            title: over.title.or(self.title),
            artist: over.artist.or(self.artist),
            album: over.album.or(self.album),
            album_artist: over.album_artist.or(self.album_artist),
            track: over.track.or(self.track),
            disc: over.disc.or(self.disc),
            year: over.year.or(self.year),
            genre: over.genre.or(self.genre),
        }
    }
}

/// A cover as players everywhere read it, with its type: a JPEG or PNG as it is, any other
/// picture as a JPEG. None for bytes that are no picture.
fn readable_cover(cover: &[u8]) -> Option<(Vec<u8>, &'static str)> {
    use image::ImageFormat;
    match image::guess_format(cover).ok()? {
        format @ (ImageFormat::Jpeg | ImageFormat::Png) => {
            Some((cover.to_vec(), format.to_mime_type()))
        }
        _ => {
            let picture = image::load_from_memory(cover).ok()?.into_rgb8();
            let mut jpeg = Vec::new();
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 90)
                .encode_image(&picture)
                .ok()?;
            Some((jpeg, ImageFormat::Jpeg.to_mime_type()))
        }
    }
}

/// Writes the tags and the cover into an encoded file, in its format's own tag. An MP3 or AAC
/// file takes ID3v2.3, which the oldest players read.
pub fn tag_export(path: &Path, tags: &ExportTags, cover: Option<&[u8]>) -> Result<(), String> {
    let kind = super::lofty::probe_file_type(path).ok_or("The encoded file has no known type")?;
    let mut tag = Tag::new(kind.primary_tag_type());
    let number = |number: Option<u32>| number.filter(|number| *number > 0).map(|n| n.to_string());
    for (key, value) in [
        (ItemKey::TrackTitle, tags.title.clone()),
        (ItemKey::TrackArtist, tags.artist.clone()),
        (ItemKey::AlbumTitle, tags.album.clone()),
        (ItemKey::AlbumArtist, tags.album_artist.clone()),
        (ItemKey::TrackNumber, number(tags.track)),
        (ItemKey::DiscNumber, number(tags.disc)),
        (ItemKey::RecordingDate, number(tags.year)),
        (ItemKey::Genre, tags.genre.clone()),
    ] {
        if let Some(value) = value.filter(|value| !value.trim().is_empty()) {
            tag.insert_text(key, value);
        }
    }
    if let Some((cover, kind)) = cover.and_then(readable_cover) {
        tag.push_picture(
            Picture::unchecked(cover)
                .pic_type(PictureType::CoverFront)
                .mime_type(MimeType::from_str(kind))
                .build(),
        );
    }
    if tag.is_empty() {
        return Ok(());
    }
    tag.save_to_path(path, WriteOptions::new().use_id3v23(true))
        .map_err(|error| error.to_string())
}
