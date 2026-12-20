//! Where album covers and artist images are looked up when sources and files have none. Each
//! provider answers what it can; Rufin's own are MusicBrainz for covers, and fanart.tv and
//! Wikimedia Commons for artist images, and a plugin's is one more of the same kind.

use std::sync::Arc;

use library::AlbumCover;

/// What a lookup asks besides the picture's subject.
pub struct Asked<'a> {
    /// The width wanted; none for the original.
    pub size: Option<u32>,
    /// The person's own fanart.tv key, sent beside Rufin's.
    pub fanart_api_key: &'a str,
}

/// A provider of pictures. One answers the kinds it knows and leaves the others to the
/// next provider in the person's order.
pub trait PictureLookup: Send + Sync {
    /// What the provider orders in the settings call it.
    fn id(&self) -> &str;
    fn name(&self) -> &str;

    /// An album's cover.
    fn album_cover(&self, _album: &AlbumCover, _asked: &Asked) -> Result<Option<Vec<u8>>, String> {
        Ok(None)
    }

    /// The cover of a song a radio stream announced, by its artist and title.
    fn song_cover(
        &self,
        _artist: &str,
        _title: &str,
        _asked: &Asked,
    ) -> Result<Option<Vec<u8>>, String> {
        Ok(None)
    }

    /// An artist's portrait.
    fn artist_image(
        &self,
        _name: &str,
        _musicbrainz_id: Option<&str>,
        _asked: &Asked,
    ) -> Result<Option<Vec<u8>>, String> {
        Ok(None)
    }
}

pub const MUSICBRAINZ: &str = "musicbrainz";
pub const FANART: &str = "fanart";
pub const COMMONS: &str = "commons";

/// Rufin's own cover providers, in their first order.
pub fn own_cover_providers() -> Vec<Arc<dyn PictureLookup>> {
    vec![Arc::new(crate::cover::MusicBrainz)]
}

/// Rufin's own artist image providers, in their first order.
pub fn own_artist_image_providers() -> Vec<Arc<dyn PictureLookup>> {
    vec![
        Arc::new(crate::images::FanartTv),
        Arc::new(crate::images::WikimediaCommons),
    ]
}

/// The providers a lookup has besides Rufin's own: a plugin's, by its id.
pub type Added<'a> = dyn Fn(&str) -> Option<Arc<dyn PictureLookup>> + Send + Sync + 'a;

/// The providers of `order`, Rufin's own and added ones alike. An id with none behind it, a
/// plugin that is off or gone, is passed over.
pub(crate) fn in_order(
    order: &[String],
    own: Vec<Arc<dyn PictureLookup>>,
    added: &Added<'_>,
) -> Vec<Arc<dyn PictureLookup>> {
    order
        .iter()
        .filter_map(|id| {
            (own.iter().find(|provider| provider.id() == id).cloned()).or_else(|| added(id))
        })
        .collect()
}

/// Asks each provider in turn until one has a picture. Only when none has one are the
/// failures told.
pub(crate) fn first(
    providers: Vec<Arc<dyn PictureLookup>>,
    mut failures: Vec<String>,
    ask: impl Fn(&dyn PictureLookup) -> Result<Option<Vec<u8>>, String>,
) -> Result<Option<Vec<u8>>, String> {
    for provider in providers {
        match ask(provider.as_ref()) {
            Ok(Some(bytes)) => return Ok(Some(bytes)),
            Ok(None) => {}
            Err(error) => failures.push(error),
        }
    }
    if failures.is_empty() {
        Ok(None)
    } else {
        Err(failures.join("; "))
    }
}
