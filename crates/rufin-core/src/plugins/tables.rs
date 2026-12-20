//! What a plugin is told of the library's things. A track is the same table wherever it
//! appears: in a list, on a menu action's row, as what plays and in a listen. A row's `kind`
//! and `id` name it to the calls that take one.

use library::{PlaylistListRow, Row, TagKind, TrackMetadata};
use plugins::RowKind;
use serde_json::{Value, json};

use crate::route::Route;

/// A track by what the library keeps of it. `id` is what names it to a call.
pub(crate) fn track(id: Option<&str>, known: &TrackMetadata) -> Value {
    json!({
        "kind": "track",
        "id": id,
        "title": known.title,
        "artist": known.artist,
        "album": known.album,
        "album_artist": known.album_display_artist,
        "duration": known.duration_millis as f64 / 1000.0,
        "track_number": known.track_number,
        "disc_number": known.disc_number,
        "year": known.year,
        "genres": known.genres.iter().map(|genre| &genre.name).collect::<Vec<_>>(),
        "format": known.source_format,
        "musicbrainz_recording_id": known.musicbrainz_recording_id,
        "musicbrainz_release_track_id": known.musicbrainz_release_track_id,
        "musicbrainz_album_id": known.musicbrainz_album_id,
    })
}

/// A row of a list or a menu: its kind for a plugin's actions, and its table.
pub(crate) fn row(row: &Row) -> (RowKind, Value) {
    match row {
        Row::Track(track) | Row::AlbumTrack { track, .. } => (
            RowKind::Track,
            json!({
                "kind": "track",
                "id": track.media_uri,
                "title": track.title,
                "artist": track.artist,
                "album": track.album,
                "duration": track.duration_millis as f64 / 1000.0,
                "track_number": track.track_number,
                "disc_number": track.disc_number,
                "year": track.year,
                "genres": track.links.genres.iter().map(|genre| &genre.name).collect::<Vec<_>>(),
                "format": track.source_format,
                "favorite": track.state.favorite,
                "rating": track.state.rating,
            }),
        ),
        Row::Album(album) | Row::AlbumHeading(album) => (
            RowKind::Album,
            json!({
                "kind": "album", "id": album.media_uri, "title": album.title,
                "artist": album.artist, "year": album.year,
                "tracks": album.summary.track_count,
                "favorite": album.state.favorite, "rating": album.state.rating,
            }),
        ),
        Row::Artist(artist) => (
            RowKind::Artist,
            json!({
                "kind": "artist", "id": artist.media_uri, "name": artist.name,
                "album_artist": artist.album_artist, "favorite": artist.state.favorite,
            }),
        ),
        Row::Tag(tag) => {
            let (kind, name) = match tag.kind {
                TagKind::Genre => (RowKind::Genre, "genre"),
                TagKind::Mood => (RowKind::Mood, "mood"),
            };
            (kind, json!({"kind": name, "id": tag.key, "name": tag.name}))
        }
        Row::Playlist(PlaylistListRow::Playlist(playlist)) => (
            RowKind::Playlist,
            json!({
                "kind": "playlist", "id": playlist.playlist_key, "name": playlist.name,
                "tracks": playlist.track_count,
            }),
        ),
        Row::Playlist(PlaylistListRow::SmartPlaylist(playlist)) => (
            RowKind::SmartPlaylist,
            json!({
                "kind": "smart-playlist", "id": playlist.smart_playlist_key,
                "name": playlist.name,
            }),
        ),
        Row::Playlist(PlaylistListRow::Folder(folder)) => (
            RowKind::PlaylistFolder,
            json!({"kind": "playlist-folder", "id": folder.folder_key, "name": folder.name}),
        ),
        Row::Folder(folder) => (
            RowKind::Folder,
            json!({"kind": "folder", "name": folder.name}),
        ),
    }
}

/// The page that lists the tracks of the row a table names: an album's, an artist's, a
/// genre's, a mood's, a playlist's or a smart playlist's.
pub(crate) fn tracks_of(row: &Value) -> Result<Route, String> {
    let kind = row["kind"].as_str().unwrap_or_default();
    let text = || {
        row["id"]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| format!("a {kind} is named by its id"))
    };
    let number = || {
        row["id"]
            .as_i64()
            .ok_or_else(|| format!("a {kind} is named by its id"))
    };
    Ok(match kind {
        "album" => Route::AlbumDetail(text()?),
        "artist" if row["album_artist"].as_bool() == Some(true) => {
            Route::AlbumArtistTracks(text()?)
        }
        "artist" => Route::ArtistTracks(text()?),
        "genre" => Route::GenreDetail(library::GenreKey::from_raw(number()?)),
        "mood" => Route::MoodDetail(library::MoodKey::from_raw(number()?)),
        "playlist" => Route::PlaylistDetail(library::PlaylistKey::from_raw(number()?)),
        "smart-playlist" => {
            Route::SmartPlaylistDetail(library::SmartPlaylistKey::from_raw(number()?))
        }
        _ => return Err("only an album, artist, genre, mood or playlist has tracks".into()),
    })
}
