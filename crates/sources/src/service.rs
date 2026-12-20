//! A music service a plugin carries, as a source: the person's own library on it is listed into
//! the Catalog as a server's is, a live search reaches the rest of it, and an album or artist a
//! search found only part of is fetched whole when it opens. Its tracks play from the address the
//! plugin names for each, which Rufin fetches itself when the request needs headers.

use std::sync::Arc;

use futures_util::future::BoxFuture;
use serde::{Deserialize, Deserializer};

use crate::{Drive, SourceError, SourceId, SourceResult};

/// The plugin-made sources: the drives and the music services plugins that are on add.
pub trait PluginSources: Send + Sync {
    /// The drive of a plugin; it fails while the plugin is off or gone.
    fn drive(&self, plugin: &str) -> SourceResult<Arc<dyn Drive>>;
    /// The music service of a plugin; it fails while the plugin is off or gone, or adds none.
    fn service(&self, plugin: &str) -> SourceResult<Arc<dyn Service>>;
}

/// A plugin's music service.
pub trait Service: Send + Sync {
    /// One page of the person's own library on the service; the first without a cursor, each
    /// next with the cursor the page before answered.
    fn library<'a>(&'a self, cursor: Option<&'a str>) -> BoxFuture<'a, SourceResult<ServicePage>>;
    /// What the service finds for `query`: up to `limit` of each kind from its offset, in the
    /// order tracks, albums, artists; a kind without an offset is not asked for.
    fn search<'a>(
        &'a self,
        query: &'a str,
        offsets: [Option<usize>; 3],
        limit: usize,
    ) -> BoxFuture<'a, SourceResult<ServiceFound>>;
    /// An album with its tracks.
    fn album<'a>(&'a self, id: &'a str) -> BoxFuture<'a, SourceResult<ServiceItems>>;
    /// An artist with their albums.
    fn artist<'a>(&'a self, id: &'a str) -> BoxFuture<'a, SourceResult<ServiceItems>>;
    /// Where a track plays from.
    fn stream<'a>(&'a self, id: &'a str) -> BoxFuture<'a, SourceResult<ServiceStream>>;
    /// The bytes of a picture at an address the service named.
    fn image<'a>(&'a self, address: &'a str) -> BoxFuture<'a, SourceResult<Vec<u8>>>;
    /// A track's lyrics as the service has them, which are the source's own; none from a
    /// service that keeps no lyrics, where the lyrics providers have them.
    fn lyrics<'a>(
        &'a self,
        id: &'a str,
    ) -> BoxFuture<'a, SourceResult<Option<lyrics::LyricsBundle>>>;
    /// Tells the service that the person made a track, album or artist a favorite, or no
    /// longer; a service that keeps no favorites is told nothing, and Rufin keeps the favorite.
    fn favorite<'a>(
        &'a self,
        kind: &'a str,
        id: &'a str,
        on: bool,
    ) -> BoxFuture<'a, SourceResult<()>>;
}

/// Where a track plays from.
pub enum ServiceStream {
    /// An address the player opens by itself, through `proxy`, which `keep` keeps running.
    Address {
        url: String,
        proxy: String,
        keep: Arc<dyn Send + Sync>,
    },
    /// The track's bytes, which Rufin fetches with the request the plugin named; its one file
    /// is at any path.
    Fetched(Arc<dyn Drive>),
}

/// An id as a plugin writes it: text or a number.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ServiceId(pub String);

impl<'de> Deserialize<'de> for ServiceId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        match serde_json::Value::deserialize(deserializer)? {
            serde_json::Value::String(text) => Ok(Self(text)),
            serde_json::Value::Number(number) => Ok(Self(match number.as_f64() {
                Some(value) if value.fract() == 0.0 && value.abs() < 9.0e15 => {
                    format!("{}", value as i64)
                }
                _ => number.to_string(),
            })),
            other => Err(serde::de::Error::custom(format!("{other} is not an id"))),
        }
    }
}

/// An artist a track or album credits, or the album a track is on.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct ServiceCredit {
    pub id: Option<ServiceId>,
    pub name: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct ServiceTrack {
    pub id: ServiceId,
    pub title: String,
    pub artists: Vec<ServiceCredit>,
    pub album: Option<ServiceCredit>,
    pub album_artists: Vec<ServiceCredit>,
    /// In seconds.
    pub duration: f64,
    pub track: f64,
    pub disc: f64,
    pub year: Option<f64>,
    pub genres: Vec<String>,
    /// The address of its picture.
    pub cover: Option<String>,
    /// Whether the person made it a favorite on the service; none from a service that keeps
    /// no favorites, where Rufin keeps them.
    pub favorite: Option<bool>,
    /// Whether it is a video: its stream then carries a picture Rufin shows, as a local video
    /// file's does.
    pub video: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct ServiceAlbum {
    pub id: ServiceId,
    pub title: String,
    pub artists: Vec<ServiceCredit>,
    pub year: Option<f64>,
    pub genres: Vec<String>,
    pub compilation: Option<bool>,
    pub cover: Option<String>,
    pub favorite: Option<bool>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct ServiceArtist {
    pub id: ServiceId,
    pub name: String,
    pub cover: Option<String>,
    pub favorite: Option<bool>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct ServicePlaylist {
    pub id: ServiceId,
    pub name: String,
    pub cover: Option<String>,
    /// Its tracks in order.
    pub tracks: Vec<ServiceTrack>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct ServiceItems {
    pub tracks: Vec<ServiceTrack>,
    pub albums: Vec<ServiceAlbum>,
    pub artists: Vec<ServiceArtist>,
}

/// A page of the person's library. Its lists are its own fields: a script's empty list is an
/// empty table, which reads as a list only where a list is asked for.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct ServicePage {
    pub tracks: Vec<ServiceTrack>,
    pub albums: Vec<ServiceAlbum>,
    pub artists: Vec<ServiceArtist>,
    pub playlists: Vec<ServicePlaylist>,
    /// Where the next page starts; none on the last.
    pub cursor: Option<ServiceId>,
}

/// What a search found, and of which kinds there is more, in the order tracks, albums, artists.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct ServiceFound {
    pub tracks: Vec<ServiceTrack>,
    pub albums: Vec<ServiceAlbum>,
    pub artists: Vec<ServiceArtist>,
    pub more: ServiceMore,
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(default)]
pub struct ServiceMore {
    pub tracks: bool,
    pub albums: bool,
    pub artists: bool,
}

/// What a source of kind `service` keeps: the plugin whose service it is.
#[derive(Deserialize, serde::Serialize)]
struct Payload {
    plugin: String,
}

/// The plugin a source of kind `service` keeps.
pub(crate) fn plugin_of(payload: &str) -> SourceResult<String> {
    let payload: Payload = serde_json::from_str(payload)
        .map_err(|error| SourceError::InvalidConfig(error.to_string()))?;
    Ok(payload.plugin)
}

/// A plugin's music service as a source.
pub(crate) struct ServiceSource {
    plugin: String,
    plugins: Option<Arc<dyn PluginSources>>,
}

/// An object id, as the Catalog keeps it: `service:<kind>:<id>`.
fn object_id(kind: &str, id: &str) -> String {
    format!("service:{kind}:{id}")
}

/// The kind and the plugin's own id of an object of a music service.
pub fn service_item(object_id: &str) -> Option<(&str, &str)> {
    object_id.strip_prefix("service:")?.split_once(':')
}

/// The plugin's own id of an object id of `kind`.
fn raw<'a>(object_id: &'a str, kind: &str) -> Option<&'a str> {
    object_id
        .strip_prefix("service:")?
        .strip_prefix(kind)?
        .strip_prefix(':')
}

/// The id of a credit: the service's, else one made of its name, which nothing is fetched by.
fn credit_id(kind: &str, credit: &ServiceCredit) -> String {
    match &credit.id {
        Some(id) => object_id(kind, &id.0),
        None => object_id(&format!("{kind}-name"), &credit.name),
    }
}

fn credits(credits: &[ServiceCredit]) -> Vec<library::ArtistCredit> {
    (credits.iter())
        .filter(|credit| !credit.name.trim().is_empty())
        .map(|credit| library::ArtistCredit {
            object_id: credit_id("artist", credit),
            name: credit.name.trim().to_owned(),
            ..Default::default()
        })
        .collect()
}

fn genres(genres: &[String]) -> Vec<library::TagReference> {
    (genres.iter())
        .map(|genre| genre.trim())
        .filter(|genre| !genre.is_empty())
        .map(|genre| library::TagReference {
            object_id: object_id("genre", genre),
            name: genre.to_owned(),
            sort_text: None,
        })
        .collect()
}

fn joined(credits: &[ServiceCredit]) -> String {
    (credits.iter())
        .map(|credit| credit.name.trim())
        .filter(|name| !name.is_empty())
        .collect::<Vec<_>>()
        .join(", ")
}

fn year(year: Option<f64>) -> Option<i64> {
    year.filter(|year| year.is_finite() && *year > 0.0)
        .map(|year| year as i64)
}

fn whole(number: f64) -> i64 {
    if number.is_finite() && number > 0.0 {
        number as i64
    } else {
        0
    }
}

fn favorite(favorite: Option<bool>) -> library::NativeUserState {
    library::NativeUserState {
        favorite,
        ..Default::default()
    }
}

fn artwork(source_id: &str, cover: Option<&str>) -> library::LibraryResult<Option<Vec<u8>>> {
    let Some(cover) = cover.filter(|cover| !cover.is_empty()) else {
        return Ok(None);
    };
    let image = crate::NativeImageRef::new(object_id("cover", cover), None);
    Ok(Some(crate::native_artwork_binding(source_id, &image)?))
}

/// The Catalog's rows of what the service answered; a track's album, when only the track names
/// it, is a row too.
fn batch(source_id: &str, items: ServiceItems) -> SourceResult<library::CatalogBatch> {
    let mut batch = library::CatalogBatch::default();
    for artist in items.artists {
        if artist.id.0.is_empty() {
            continue;
        }
        batch.artists.push(library::ArtistObservation {
            object_id: object_id("artist", &artist.id.0),
            metadata: library::ArtistMetadata {
                name: artist.name.trim().to_owned(),
                ..Default::default()
            },
            artwork_binding: artwork(source_id, artist.cover.as_deref())?,
            user_data: favorite(artist.favorite),
        });
    }
    for album in items.albums {
        if album.id.0.is_empty() {
            continue;
        }
        let title = album.title.trim().to_owned();
        batch.albums.push(library::AlbumObservation {
            object_id: object_id("album", &album.id.0),
            metadata: library::AlbumMetadata {
                sort_text: title.to_lowercase(),
                artist: joined(&album.artists),
                title,
                year: year(album.year),
                is_compilation: album.compilation,
                album_artists: credits(&album.artists),
                genres: genres(&album.genres),
                ..Default::default()
            },
            artwork_binding: artwork(source_id, album.cover.as_deref())?,
            user_data: favorite(album.favorite),
            first_seen_at: None,
        });
    }
    for track in items.tracks {
        if track.id.0.is_empty() {
            continue;
        }
        let title = match track.title.trim() {
            "" => "Untitled Track".to_owned(),
            title => title.to_owned(),
        };
        let id = object_id("track", &track.id.0);
        // Its audio changes only with the track itself, which the service keeps under its id.
        let revision: [u8; 32] = blake3::hash(id.as_bytes()).into();
        batch.tracks.push(library::TrackObservation {
            album_object_id: track
                .album
                .as_ref()
                .filter(|album| album.id.is_some())
                .map(|album| credit_id("album", album)),
            metadata: library::TrackMetadata {
                sort_text: title.to_lowercase(),
                title,
                artist: joined(&track.artists),
                album: (track.album.as_ref())
                    .map(|album| album.name.trim().to_owned())
                    .unwrap_or_default(),
                year: year(track.year),
                duration_millis: (track.duration.is_finite() && track.duration > 0.0)
                    .then(|| (track.duration * 1000.0).round() as i64)
                    .unwrap_or_default(),
                track_number: whole(track.track),
                disc_number: whole(track.disc),
                artists: credits(&track.artists),
                album_artists: credits(&track.album_artists),
                genres: genres(&track.genres),
                video: track.video,
                ..Default::default()
            },
            artwork_binding: artwork(source_id, track.cover.as_deref())?,
            user_data: favorite(track.favorite),
            audio_revision: Some(revision),
            object_id: id,
            ..Default::default()
        });
    }
    Ok(batch)
}

fn check_cancelled(cancelled: &(dyn Fn() -> bool + Send + Sync)) -> SourceResult<()> {
    if cancelled() {
        Err(SourceError::Cancelled)
    } else {
        Ok(())
    }
}

impl ServiceSource {
    pub(crate) fn open(
        configuration: &crate::SourceConfiguration,
        plugins: Option<Arc<dyn PluginSources>>,
    ) -> SourceResult<Self> {
        Ok(Self {
            plugin: plugin_of(&configuration.provider_payload)?,
            plugins,
        })
    }

    fn service(&self) -> SourceResult<Arc<dyn Service>> {
        self.plugins
            .as_ref()
            .ok_or(SourceError::InvalidRequest(
                "Plugins are not available here",
            ))?
            .service(&self.plugin)
    }

    /// Lists the person's library on the service, page by page; on a walk what it no longer
    /// holds is withdrawn.
    pub(crate) async fn acquire_catalog(
        &self,
        observation: &mut library::Observation<'_>,
        progress: &(dyn Fn(crate::SourceProgress) + Send + Sync),
        cancelled: &(dyn Fn() -> bool + Send + Sync),
    ) -> SourceResult<bool> {
        let service = self.service()?;
        let source_id = observation.source_id;
        let mut cursor: Option<String> = None;
        let mut listed = 0;
        loop {
            check_cancelled(cancelled)?;
            let page = service.library(cursor.as_deref()).await?;
            check_cancelled(cancelled)?;
            listed += page.tracks.len();
            let items = ServiceItems {
                tracks: page.tracks,
                albums: page.albums,
                artists: page.artists,
            };
            let mut written = batch(source_id, items)?;
            let mut entries = Vec::new();
            for playlist in page.playlists {
                if playlist.id.0.is_empty() {
                    continue;
                }
                let playlist_id = object_id("playlist", &playlist.id.0);
                let name = playlist.name.trim().to_owned();
                written.playlists.push(library::PlaylistObservation {
                    object_id: playlist_id.clone(),
                    sort_text: name.to_lowercase(),
                    name,
                    artwork_binding: artwork(source_id, playlist.cover.as_deref())?,
                    writable: Some(false),
                    metadata_writable: Some(false),
                });
                let tracks = batch(
                    source_id,
                    ServiceItems {
                        tracks: playlist.tracks,
                        ..Default::default()
                    },
                )?
                .tracks;
                let order = (tracks.iter().enumerate())
                    .map(|(position, track)| library::PlaylistEntryObservation {
                        object_id: format!("{playlist_id}:{position}"),
                        track_id: track.object_id.clone(),
                    })
                    .collect::<Vec<_>>();
                written.tracks.extend(tracks);
                entries.push((playlist_id, order));
            }
            observation.apply_catalog(&written, true).await?;
            for (playlist, order) in entries {
                observation
                    .write_source_playlist_page(&playlist, 0, &order, true)
                    .await?;
            }
            progress(crate::SourceProgress {
                stage: crate::SourceProgressStage::Tracks,
                completed: listed,
                total: None,
            });
            match page.cursor {
                Some(next) if Some(&next.0) != cursor.as_ref() => cursor = Some(next.0),
                _ => break,
            }
        }
        if observation.is_walk() {
            check_cancelled(cancelled)?;
            // Records that credit others go first: an artist stays while a track credits it.
            observation
                .complete_source_observation(&["playlist", "track", "album", "artist"], None, None)
                .await?;
        }
        Ok(true)
    }

    pub(crate) async fn live_search(
        &self,
        source_id: &str,
        query: &str,
        offsets: [Option<usize>; 3],
    ) -> SourceResult<(library::CatalogBatch, [bool; 3])> {
        if query.trim().is_empty() {
            return Ok(Default::default());
        }
        let found = self
            .service()?
            .search(query.trim(), offsets, library::SEARCH_PAGE)
            .await?;
        let more = [found.more.tracks, found.more.albums, found.more.artists];
        let items = ServiceItems {
            tracks: found.tracks,
            albums: found.albums,
            artists: found.artists,
        };
        let mut written = batch(source_id, items)?;
        written.tracks.truncate(library::SEARCH_PAGE);
        written.albums.truncate(library::SEARCH_PAGE);
        written.artists.truncate(library::SEARCH_PAGE);
        Ok((written, more))
    }

    /// Fetches an album with its tracks, or an artist with their albums and those albums'
    /// tracks.
    pub(crate) async fn acquire_collection(
        &self,
        observation: &mut library::Observation<'_>,
        collection: &crate::SourceCollection,
        cancelled: &(dyn Fn() -> bool + Send + Sync),
    ) -> SourceResult<()> {
        let service = self.service()?;
        let source_id = observation.source_id;
        let albums = match collection {
            crate::SourceCollection::Album(id) => match raw(id, "album") {
                Some(id) => vec![id.to_owned()],
                None => return Ok(()),
            },
            crate::SourceCollection::Artist(id) => {
                let Some(id) = raw(id, "artist") else {
                    return Ok(());
                };
                let artist = service.artist(id).await?;
                let albums = (artist.albums.iter())
                    .map(|album| album.id.0.clone())
                    .filter(|id| !id.is_empty())
                    .collect();
                observation
                    .apply_catalog(&batch(source_id, artist)?, true)
                    .await?;
                albums
            }
        };
        for album in albums {
            check_cancelled(cancelled)?;
            let items = service.album(&album).await?;
            observation
                .apply_catalog(&batch(source_id, items)?, true)
                .await?;
        }
        Ok(())
    }

    pub(crate) async fn resolve_stream(
        &self,
        object_id: &str,
        media_uri: &str,
    ) -> SourceResult<audio_processing::ResolvedStream> {
        let id = raw(object_id, "track").ok_or(SourceError::NotFound)?;
        Ok(match self.service()?.stream(id).await? {
            ServiceStream::Address { url, proxy, keep } => {
                audio_processing::ResolvedStream::with_redacted(&url, media_uri)
                    .with_proxy(proxy)
                    .with_resource(keep)
            }
            ServiceStream::Fetched(drive) => crate::file::remote::input::FileInputServer::start(
                crate::file::remote::input::FileInput::Drive(drive),
            )
            .await?
            .stream("track", media_uri),
        })
    }

    pub(crate) async fn lyrics(
        &self,
        object_id: &str,
    ) -> SourceResult<Option<lyrics::LyricsBundle>> {
        let id = raw(object_id, "track").ok_or(SourceError::NotFound)?;
        self.service()?.lyrics(id).await
    }

    pub(crate) async fn image(&self, item_id: &str) -> SourceResult<Vec<u8>> {
        let address = raw(item_id, "cover").ok_or(SourceError::NotFound)?;
        self.service()?.image(address).await
    }

    pub(crate) async fn set_favorite(&self, object_id: &str, on: bool) -> SourceResult<()> {
        let (kind, id) = ["track", "album", "artist"]
            .into_iter()
            .find_map(|kind| Some((kind, raw(object_id, kind)?)))
            .ok_or(SourceError::NotFound)?;
        self.service()?.favorite(kind, id, on).await
    }
}

/// A plugin's music service, as a new source.
pub(crate) fn connect(
    source_id: SourceId,
    plugin: &str,
    name: String,
    plugins: Option<Arc<dyn PluginSources>>,
) -> SourceResult<crate::ConnectedSource> {
    let configuration = crate::SourceConfiguration {
        source_id,
        kind: library::SourceKind::Service.name().to_owned(),
        name,
        provider_payload: serde_json::to_string(&Payload {
            plugin: plugin.to_owned(),
        })?,
    };
    let source = ServiceSource::open(&configuration, plugins)?;
    // A service of a plugin that is off or gone is not added.
    source.service()?;
    Ok(crate::ConnectedSource::service(configuration, source))
}
