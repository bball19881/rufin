//! The library, playlists, favorites and playback as a plugin's script reaches them. Each
//! call is the operation Rufin's own clients use, and needs the access the plugin declared
//! for it.

use std::sync::{Arc, Weak};

use library::{FavoriteTarget, QueuePlacement, ReadCancellation};
use plugins::Calls;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Plugin, tables};
use crate::route::Route;
use crate::source::SourceOwner;
use crate::string_error;
use crate::view::OpenOptions;

/// The most rows one read lists, as a list's own windows are.
const WINDOW: usize = 256;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct List {
    /// tracks, albums, artists, album-artists, genres, moods, favorites, history, playlists
    /// or smart-playlists. With `of`, tracks.
    #[serde(default)]
    kind: Option<String>,
    /// A row whose tracks are listed: an album, artist, genre, mood, playlist or smart
    /// playlist, as a list gave it.
    #[serde(default)]
    of: Option<Value>,
    /// What the rows are narrowed to, as the page's own filter narrows them.
    #[serde(default)]
    query: String,
    #[serde(default)]
    offset: usize,
    #[serde(default)]
    limit: Option<usize>,
}

/// The track, album or artist a table names.
fn target(row: &Value) -> Result<FavoriteTarget, String> {
    let id = row["id"]
        .as_str()
        .ok_or("the row is named by its id")?
        .to_owned();
    Ok(match row["kind"].as_str() {
        Some("track") => FavoriteTarget::Track(id),
        Some("album") => FavoriteTarget::Album(id),
        Some("artist") => FavoriteTarget::Artist(id),
        _ => return Err("only a track, album or artist takes this".into()),
    })
}

/// The ids of the tracks a call names.
fn track_ids(tracks: &Value) -> Result<Vec<String>, String> {
    let named = |track: &Value| {
        track
            .as_str()
            .or_else(|| track["id"].as_str())
            .map(str::to_owned)
            .ok_or_else(|| "a track is named by its id or its table".to_owned())
    };
    match tracks {
        Value::Array(tracks) => tracks.iter().map(named).collect(),
        one => Ok(vec![named(one)?]),
    }
}

impl Plugin {
    /// The library, once Rufin opened it.
    pub(super) fn opened(&self) -> Result<Arc<SourceOwner>, String> {
        self.library
            .get()
            .and_then(Weak::upgrade)
            .ok_or_else(|| "The library is not open yet".to_owned())
    }

    /// Refuses a call the plugin did not declare the access for.
    pub(super) fn may(&self, allowed: bool, what: &str) -> Result<(), String> {
        if allowed {
            Ok(())
        } else {
            Err(format!("this plugin did not ask for {what}"))
        }
    }

    async fn list_rows(&self, argument: Value) -> Result<Value, String> {
        let list: List = serde_json::from_value(argument).map_err(string_error)?;
        let access = &self.manifest.access;
        let route = match (&list.of, list.kind.as_deref()) {
            (Some(of), None | Some("tracks")) => {
                let route = tables::tracks_of(of)?;
                let playlist = matches!(
                    route,
                    Route::PlaylistDetail(_) | Route::SmartPlaylistDetail(_)
                );
                match playlist {
                    true => self.may(access.playlists, "your playlists")?,
                    false => self.may(access.library, "your library")?,
                }
                route
            }
            (Some(_), Some(_)) => return Err("a row has tracks to list".into()),
            (None, kind) => {
                let (route, allowed, what) = match kind.unwrap_or("tracks") {
                    "tracks" => (Route::Tracks, access.library, "your library"),
                    "albums" => (Route::Albums, access.library, "your library"),
                    "artists" => (Route::Artists, access.library, "your library"),
                    "album-artists" => (Route::AlbumArtists, access.library, "your library"),
                    "genres" => (Route::Genres, access.library, "your library"),
                    "moods" => (Route::Moods, access.library, "your library"),
                    "favorites" => (Route::Favorites, access.library, "your library"),
                    "history" => (Route::History, access.history, "your listening history"),
                    "playlists" => (Route::Playlists, access.playlists, "your playlists"),
                    "smart-playlists" => {
                        (Route::SmartPlaylists, access.playlists, "your playlists")
                    }
                    _ => return Err("there is no such list".into()),
                };
                self.may(allowed, what)?;
                route
            }
        };
        let limit = list.limit.unwrap_or(WINDOW).min(WINDOW);
        let range = list.offset..list.offset.saturating_add(limit);
        self.page_rows(route, list.query, range).await
    }

    /// Rows `range` of the page `route` narrowed to `query`, with how many it lists.
    pub(super) async fn page_rows(
        &self,
        route: Route,
        query: String,
        range: std::ops::Range<usize>,
    ) -> Result<Value, String> {
        let owner = self.opened()?;
        let options = OpenOptions {
            filter: query,
            ..OpenOptions::default()
        };
        let opened = owner
            .open(
                route,
                owner.selected_library(),
                options,
                library::RouteSeedWindow::rows(range),
                false,
                &ReadCancellation::new(),
            )
            .await
            .map_err(string_error)?;
        let rows: Vec<Value> = (opened.rows.iter()).map(|row| tables::row(row).1).collect();
        Ok(json!({ "rows": rows, "total": opened.view.len() }))
    }

    async fn read_track(&self, argument: Value) -> Result<Value, String> {
        self.may(self.manifest.access.library, "your library")?;
        let id = argument.as_str().ok_or("a track is read by its id")?;
        let found = self
            .opened()?
            .shared
            .catalog
            .tracks_by_uris(&[id.to_owned()], &ReadCancellation::new())
            .await
            .map_err(string_error)?
            .pop();
        Ok(found.map_or(Value::Null, |view| {
            tables::track(Some(&view.media_uri), &view.metadata)
        }))
    }

    async fn sources(&self) -> Result<Value, String> {
        self.may(self.manifest.access.library, "your library")?;
        let stored = self.settings.load();
        Ok((stored.sources.configured.iter())
            .map(|source| {
                json!({
                    "id": source.configuration.source_id,
                    "name": source.configuration.name,
                })
            })
            .collect())
    }

    async fn refresh(&self, argument: Value) -> Result<Value, String> {
        self.may(self.manifest.access.library, "your library")?;
        let id = argument.as_str().ok_or("a source is named by its id")?;
        self.opened()?
            .refresh_source(sources::SourceId::new(id), false)
            .await
            .map_err(string_error)?;
        Ok(Value::Null)
    }

    async fn favorite(&self, argument: Value) -> Result<Value, String> {
        self.may(self.manifest.access.favorites, "your favorites and ratings")?;
        let on = argument["on"].as_bool().unwrap_or(true);
        self.opened()?
            .set_favorite_with_result(target(&argument["row"])?, on)
            .await
            .map(Value::Bool)
            .map_err(string_error)
    }

    async fn rate(&self, argument: Value) -> Result<Value, String> {
        self.may(self.manifest.access.favorites, "your favorites and ratings")?;
        // One to ten in half stars; none takes the rating away.
        let rating = (argument["rating"].as_u64())
            .filter(|rating| *rating > 0)
            .map(|rating| rating.min(10) as u8);
        self.opened()?.set_rating(target(&argument["row"])?, rating);
        Ok(Value::Null)
    }

    async fn create_playlist(&self, argument: Value) -> Result<Value, String> {
        self.may(self.manifest.access.playlists, "your playlists")?;
        let name = (argument["name"].as_str())
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .ok_or("a playlist needs a name")?
            .to_owned();
        let tracks = match &argument["tracks"] {
            Value::Null => Vec::new(),
            tracks => track_ids(tracks)?,
        };
        let created = crate::playlists::create_playlist(
            &*self.opened()?,
            None,
            name.clone(),
            Arc::new(library::MemberSelection::Uris(tracks.into())),
            None,
            None,
        )
        .await
        .map_err(string_error)?;
        Ok(created.and_then(|created| created.playlist_key).map_or(
            Value::Null,
            |key| json!({"kind": "playlist", "id": key, "name": name}),
        ))
    }

    async fn add_to_playlist(&self, argument: Value) -> Result<Value, String> {
        self.may(self.manifest.access.playlists, "your playlists")?;
        let playlist = &argument["playlist"];
        let key = (playlist.as_i64())
            .or_else(|| playlist["id"].as_i64())
            .ok_or("a playlist is named by its id or its table")?;
        let added = crate::playlists::add_playlist_tracks(
            &*self.opened()?,
            library::PlaylistKey::from_raw(key),
            Arc::new(library::MemberSelection::Uris(
                track_ids(&argument["tracks"])?.into(),
            )),
            argument["skip_duplicates"].as_bool().unwrap_or(false),
        )
        .await
        .map_err(string_error)?;
        Ok(json!(added))
    }

    async fn add_station(&self, argument: Value) -> Result<Value, String> {
        self.may(self.manifest.access.library, "your library")?;
        let text = |name: &str| argument[name].as_str().unwrap_or_default().to_owned();
        crate::stations::add(
            &*self.opened()?,
            crate::stations::StationInput {
                name: text("name"),
                stream_url: text("url"),
                homepage: text("homepage"),
                logo: text("picture"),
            },
        )
        .await?;
        Ok(Value::Null)
    }

    async fn pair_video(&self, argument: Value) -> Result<Value, String> {
        self.may(self.manifest.access.library, "your library")?;
        let id = |name: &str| {
            let named = &argument[name];
            named
                .as_str()
                .or_else(|| named["id"].as_str())
                .map(str::to_owned)
        };
        self.opened()?
            .pair_video(
                id("track").ok_or("a track is named by its id")?,
                id("video"),
            )
            .await?;
        Ok(Value::Null)
    }

    /// Playback, once Rufin started it.
    fn playing(&self) -> Result<Arc<crate::playback::PlaybackOwner>, String> {
        self.may(self.manifest.access.playback, "playback")?;
        self.playback
            .get()
            .and_then(Weak::upgrade)
            .ok_or_else(|| "Playback has not started yet".to_owned())
    }

    fn now(&self) -> Result<Value, String> {
        let playback = self.playing()?;
        let Some(view) = playback.updates.current() else {
            return Ok(json!({"playing": false}));
        };
        let transport = &view.transport;
        let track = transport.current.as_ref().map(|current| {
            let track = &current.row.track;
            tables::track(Some(&track.media_uri), &track.metadata)
        });
        Ok(json!({
            "track": track,
            "playing": transport.desired_playing && transport.current.is_some(),
            "position": transport.position_millis as f64 / 1000.0,
            "duration": transport.duration_millis as f64 / 1000.0,
        }))
    }

    async fn queue(&self, argument: Value) -> Result<Value, String> {
        let playback = self.playing()?;
        let placement = match argument["placement"].as_str().unwrap_or("replace") {
            "replace" => QueuePlacement::Replace { anchor_index: 0 },
            "next" => QueuePlacement::AfterCurrent,
            "later" => QueuePlacement::End,
            _ => return Err("placement is replace, next or later".into()),
        };
        let request =
            crate::playback::PlayRequest::uris(track_ids(&argument["tracks"])?, placement);
        // Loading a queue waits on the library, off the runtime's own threads.
        tokio::task::spawn_blocking(move || playback.play_selection(request))
            .await
            .map_err(string_error)?;
        Ok(Value::Null)
    }
}

/// `rufin.library.*`, `rufin.playlists.*` and `rufin.playback.*`.
pub(super) fn add(calls: &mut Calls, plugin: &Arc<Plugin>) {
    macro_rules! call {
        ($group:literal, $name:literal, |$plugin:ident, $argument:ident| $body:expr) => {{
            let weak = Arc::downgrade(plugin);
            calls.add($group, $name, move |$argument: Value| {
                let plugin = weak.upgrade();
                async move {
                    let $plugin = plugin.ok_or("The plugin is gone")?;
                    $body
                }
            });
        }};
    }
    call!("library", "list", |plugin, argument| plugin
        .list_rows(argument)
        .await);
    call!("library", "track", |plugin, argument| plugin
        .read_track(argument)
        .await);
    call!("library", "sources", |plugin, _argument| plugin
        .sources()
        .await);
    call!("library", "refresh", |plugin, argument| plugin
        .refresh(argument)
        .await);
    call!("library", "favorite", |plugin, argument| plugin
        .favorite(argument)
        .await);
    call!("library", "rate", |plugin, argument| plugin
        .rate(argument)
        .await);
    call!("library", "add_station", |plugin, argument| plugin
        .add_station(argument)
        .await);
    call!("library", "pair_video", |plugin, argument| plugin
        .pair_video(argument)
        .await);
    call!("playlists", "create", |plugin, argument| plugin
        .create_playlist(argument)
        .await);
    call!("playlists", "add", |plugin, argument| plugin
        .add_to_playlist(argument)
        .await);
    call!("playback", "now", |plugin, _argument| plugin.now());
    call!("playback", "queue", |plugin, argument| plugin
        .queue(argument)
        .await);
    call!("playback", "play", |plugin, _argument| plugin
        .playing()
        .map(|playback| {
            playback.play();
            Value::Null
        }));
    call!("playback", "pause", |plugin, _argument| plugin
        .playing()
        .map(|playback| {
            playback.pause();
            Value::Null
        }));
    call!("playback", "next", |plugin, _argument| plugin
        .playing()
        .map(|playback| {
            playback.next();
            Value::Null
        }));
    call!("playback", "previous", |plugin, _argument| plugin
        .playing()
        .map(|playback| {
            playback.previous();
            Value::Null
        }));
    call!("playback", "seek", |plugin, argument| {
        let seconds = argument.as_f64().ok_or("a place is in seconds")?;
        plugin.playing().map(|playback| {
            playback.seek_millis((seconds.max(0.0) * 1000.0) as u64);
            Value::Null
        })
    });
}
