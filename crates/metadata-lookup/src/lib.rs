//! Lookups in external services: MusicBrainz metadata and release types, AcoustID fingerprint
//! matches, ListenBrainz similar artists, and cover and artist images, behind one cache. It only
//! answers queries; what gets looked up and what is written to the library is decided in
//! `rufin-core`.

#[cfg(feature = "bindings")]
uniffi::setup_scaffolding!();

mod acoustid;
mod cache;
pub use acoustid::{FingerprintMatches, lookup_fingerprint};
pub use cache::{CacheMode, LookupCache, cache_time};
mod cover;
mod http;
mod images;
mod listenbrainz;
mod musicbrainz;
mod pictures;

pub use listenbrainz::similar_artists;
pub use pictures::{
    Added, Asked, COMMONS, FANART, MUSICBRAINZ, PictureLookup, own_artist_image_providers,
    own_cover_providers,
};

pub use images::{
    ArtworkQuery, ArtworkResult, download_artwork, lookup_artist_image, search_artwork,
};

pub use cover::{
    lookup_album_cover, lookup_song_cover, public_album_cover_url, public_song_cover_url,
};
pub use musicbrainz::{
    MetadataCandidate, MetadataLookup, MetadataMatchKind, artist_id_by_name, lookup_metadata,
    lookup_release_types, metadata_identity, search_metadata,
};

/// The providers a lookup asks, in order, and the keys they take.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct LookupPolicy {
    /// The cover providers asked, by id, in order: Rufin's own ([`MUSICBRAINZ`]) and plugins'.
    pub covers: Vec<String>,
    /// The artist image providers asked, by id, in order ([`FANART`], [`COMMONS`], plugins').
    pub artist_images: Vec<String>,
    /// The user's own fanart.tv key, sent beside Rufin's project key when set.
    pub fanart_api_key: String,
}
