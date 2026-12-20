//! The music service a plugin adds as a source. Rufin lists the person's library on it as it
//! lists a server's, finds the rest of it through Search, and plays a track from the address
//! the script names, fetching the bytes itself where that address needs headers.
//!
//! The script's functions, by what they answer. A track is `{ id, title, artists, album,
//! album_artists, duration, track, disc, year, genres, cover, favorite }`, `artists` and
//! `album_artists` being `{ { id, name } }`, `album` `{ id, name }`, `duration` in seconds,
//! `cover` the address of its picture and `favorite` whether the person made it one on the
//! service, left out by a service that keeps no favorites. An album is `{ id, title, artists,
//! year, genres, compilation, cover, favorite }` and an artist `{ id, name, cover, favorite }`.
//! - `library({ cursor })`: one page of the person's library, `{ tracks, albums, artists,
//!   playlists, cursor }`, a playlist being `{ id, name, cover, tracks }`; the first page is
//!   asked without a cursor and each next with the `cursor` the page before answered, until
//!   one answers none. A service without a library of the person's answers nothing.
//! - `find({ query, tracks, albums, artists, limit })`: what the service finds, `{ tracks,
//!   albums, artists, more = { tracks, albums, artists } }`; `tracks`, `albums` and `artists`
//!   are the offsets to answer from, each left out for a kind not asked, and `more` says of
//!   which kinds there is more.
//! - `album(id)`: `{ albums = { album }, tracks }`; `artist(id)`: `{ artists = { artist },
//!   albums }`.
//! - `stream(id)`: `{ url, headers, expires }`, where the track's audio is, which Rufin uses
//!   for a minute, or `expires` seconds where that is less. An address without headers is
//!   handed to the player as it is.
//! - `favorite({ kind, id, favorite })`, where the script has it: tells the service that the
//!   person made a track, album or artist a favorite, or no longer.
//!
//! Pictures are fetched by Rufin from their addresses, which the plugin's access must reach.

use std::sync::Arc;

use futures_util::TryStreamExt;
use futures_util::future::BoxFuture;
use plugins::Place;
use serde_json::json;
use sources::{
    Drive, DriveBytes, DriveEntry, Service, ServiceFound, ServiceItems, ServicePage, ServiceStream,
    SourceError, SourceResult,
};

use super::drive::{Address, failed, send, skipped};
use super::requests::Requests;
use super::{Plugin, PluginOwner};

struct PluginService {
    plugin: Arc<Plugin>,
    requests: Requests,
}

impl PluginService {
    async fn ask<T: serde::de::DeserializeOwned>(
        &self,
        function: &str,
        argument: serde_json::Value,
    ) -> SourceResult<T> {
        self.plugin.call(function, &argument).await.map_err(failed)
    }
}

impl Service for PluginService {
    fn library<'a>(&'a self, cursor: Option<&'a str>) -> BoxFuture<'a, SourceResult<ServicePage>> {
        Box::pin(async move {
            let page: Option<ServicePage> =
                self.ask("library", json!({ "cursor": cursor })).await?;
            Ok(page.unwrap_or_default())
        })
    }

    fn search<'a>(
        &'a self,
        query: &'a str,
        offsets: [Option<usize>; 3],
        limit: usize,
    ) -> BoxFuture<'a, SourceResult<ServiceFound>> {
        Box::pin(async move {
            let [tracks, albums, artists] = offsets;
            let asked = json!({
                "query": query, "tracks": tracks, "albums": albums, "artists": artists,
                "limit": limit,
            });
            let found: Option<ServiceFound> = self.ask("find", asked).await?;
            Ok(found.unwrap_or_default())
        })
    }

    fn album<'a>(&'a self, id: &'a str) -> BoxFuture<'a, SourceResult<ServiceItems>> {
        Box::pin(async move {
            let album: Option<ServiceItems> = self.ask("album", json!(id)).await?;
            album.ok_or(SourceError::NotFound)
        })
    }

    fn artist<'a>(&'a self, id: &'a str) -> BoxFuture<'a, SourceResult<ServiceItems>> {
        Box::pin(async move {
            let artist: Option<ServiceItems> = self.ask("artist", json!(id)).await?;
            artist.ok_or(SourceError::NotFound)
        })
    }

    fn stream<'a>(&'a self, id: &'a str) -> BoxFuture<'a, SourceResult<ServiceStream>> {
        Box::pin(async move {
            let address: Option<Address> = self.ask("stream", json!(id)).await?;
            let address = address.ok_or(SourceError::NotFound)?;
            let url = url::Url::parse(&address.url).map_err(|error| failed(error.to_string()))?;
            self.requests.allowed(&url).map_err(failed)?;
            if address.headers.is_empty() {
                // The player opens it, through a proxy that holds it to what the plugin may
                // reach.
                let proxy = self.requests.proxy().await.map_err(failed)?;
                return Ok(ServiceStream::Address {
                    url: address.url,
                    proxy: proxy.url(),
                    keep: proxy,
                });
            }
            let until = std::time::Instant::now() + address.lasts();
            Ok(ServiceStream::Fetched(Arc::new(TrackBytes {
                plugin: Arc::clone(&self.plugin),
                requests: self.requests.clone(),
                id: id.to_owned(),
                address: parking_lot::Mutex::new((address, until)),
                size: parking_lot::Mutex::new(None),
            })))
        })
    }

    fn image<'a>(&'a self, address: &'a str) -> BoxFuture<'a, SourceResult<Vec<u8>>> {
        Box::pin(async move {
            let address = Address {
                url: address.to_owned(),
                ..Address::default()
            };
            let answer = send(&self.requests, address, None, None).await?;
            let bytes = answer
                .bytes()
                .await
                .map_err(|error| SourceError::Network(error.to_string()))?;
            Ok(bytes.to_vec())
        })
    }

    fn lyrics<'a>(
        &'a self,
        id: &'a str,
    ) -> BoxFuture<'a, SourceResult<Option<lyrics::LyricsBundle>>> {
        Box::pin(async move {
            // A service that keeps no lyrics leaves them to the lyrics providers.
            if !self.plugin.instance().map_err(failed)?.answers("lyrics") {
                return Ok(None);
            }
            let fetched: Option<super::lyrics::Fetched> = self.ask("lyrics", json!(id)).await?;
            Ok(fetched.and_then(|fetched| {
                lyrics::lyrics_from_provided(lyrics::LyricsOrigin::Native, fetched.provided())
            }))
        })
    }

    fn favorite<'a>(
        &'a self,
        kind: &'a str,
        id: &'a str,
        on: bool,
    ) -> BoxFuture<'a, SourceResult<()>> {
        Box::pin(async move {
            // A service that keeps no favorites is told nothing: Rufin keeps them.
            if !self.plugin.instance().map_err(failed)?.answers("favorite") {
                return Ok(());
            }
            let told = json!({ "kind": kind, "id": id, "favorite": on });
            let _: serde_json::Value = self.ask("favorite", told).await?;
            Ok(())
        })
    }
}

/// A track's audio, which Rufin fetches with the request `stream` named, asking again once that
/// stops working. It is the one file of a drive, at any path.
struct TrackBytes {
    plugin: Arc<Plugin>,
    requests: Requests,
    id: String,
    address: parking_lot::Mutex<(Address, std::time::Instant)>,
    size: parking_lot::Mutex<Option<u64>>,
}

impl TrackBytes {
    /// Sends the request for `range`, asking the script for the address again when the one it
    /// has is due, or stopped working.
    async fn fetch(&self, range: (u64, u64)) -> SourceResult<reqwest::Response> {
        let (address, until) = self.address.lock().clone();
        if until > std::time::Instant::now() {
            match send(&self.requests, address, Some(range), None).await {
                Err(SourceError::Auth(_) | SourceError::NotFound) => {}
                Err(SourceError::Server { status: 410, .. }) => {}
                answer => return answer,
            }
        }
        let address: Option<Address> =
            (self.plugin.call("stream", &json!(self.id)).await).map_err(failed)?;
        let address = address.ok_or(SourceError::NotFound)?;
        let until = std::time::Instant::now() + address.lasts();
        *self.address.lock() = (address.clone(), until);
        send(&self.requests, address, Some(range), None).await
    }
}

impl Drive for TrackBytes {
    fn list<'a>(&'a self, _path: &'a str) -> BoxFuture<'a, SourceResult<Vec<DriveEntry>>> {
        Box::pin(async { Err(SourceError::NotFound) })
    }

    /// The track, by its size, which the first byte's answer says.
    fn describe<'a>(&'a self, _path: &'a str) -> BoxFuture<'a, SourceResult<DriveEntry>> {
        Box::pin(async move {
            let known = *self.size.lock();
            let size = match known {
                Some(size) => size,
                None => {
                    let answer = self.fetch((0, 1)).await?;
                    let total = (answer.headers().get(reqwest::header::CONTENT_RANGE))
                        .and_then(|range| range.to_str().ok())
                        .and_then(|range| range.rsplit('/').next())
                        .and_then(|total| total.parse::<u64>().ok())
                        .or_else(|| {
                            (answer.status() == reqwest::StatusCode::OK)
                                .then(|| answer.content_length())
                                .flatten()
                        })
                        .ok_or_else(|| {
                            failed("The service does not say how big the track is".into())
                        })?;
                    *self.size.lock() = Some(total);
                    total
                }
            };
            Ok(DriveEntry {
                name: "track".to_owned(),
                size: Some(size),
                id: Some(self.id.clone()),
                ..DriveEntry::default()
            })
        })
    }

    fn read<'a>(
        &'a self,
        _path: &'a str,
        start: u64,
        end: u64,
    ) -> BoxFuture<'a, SourceResult<DriveBytes>> {
        Box::pin(async move {
            let answer = self.fetch((start, end)).await?;
            // A server that ignores the range sends the whole track: its start is skipped.
            let skip = if answer.status() == reqwest::StatusCode::PARTIAL_CONTENT {
                0
            } else {
                start
            };
            let bytes = answer.bytes_stream().map_err(std::io::Error::other);
            Ok(skipped(bytes, skip, end - start))
        })
    }
}

impl PluginOwner {
    /// The music service of a plugin that adds one, while it is on.
    pub(crate) fn service(&self, id: &str) -> SourceResult<Arc<dyn Service>> {
        let plugin = (self.adding(Place::Service).into_iter())
            .find(|plugin| plugin.id() == id)
            .ok_or(SourceError::InvalidRequest(
                "The plugin of this source is off or removed",
            ))?;
        let requests = Requests::new(
            plugin.manifest.access.clone(),
            plugin.own_servers(),
            plugin.settings.clone(),
        )
        .map_err(failed)?;
        Ok(Arc::new(PluginService { plugin, requests }))
    }
}
