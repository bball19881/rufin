//! Selects only the requested bounded Radio candidates from the resident Catalog.
//! The persisted queue is the complete exclusion authority; request-local exclusions stay bounded.

use std::collections::{HashMap, HashSet};

use sqlx::{QueryBuilder, Sqlite};

use crate::catalog::snapshot::{AlbumRec, Packed, Snapshot, TrackRec};
use crate::catalog::views::{Context, favorite, rating, year_of};
use crate::{
    AlbumKey, ArtistKey, Catalog, FolderKey, GenreKey, LibraryError, LibraryResult, PlaylistKey,
    ReadCancellation, SourceKey, TrackKey,
};

const RADIO_LIMIT: usize = 500;
const RADIO_EXTRA_EXCLUSION_LIMIT: usize = 500;

// What a track scores for each way it is close to a radio's seed.
const SAME_ARTIST: f64 = 6.0;
/// For the closest similar artist; the others by their closeness.
const SIMILAR_ARTIST: f64 = 6.0;
/// For genres as rare as `RARE_GENRES` together; commoner ones by their share of that.
const SHARED_GENRE: f64 = 3.0;
const RARE_GENRES: f64 = 0.9;
// What raises a related track's score, as a share of it, so that a far one stays far.
/// For the seed's year, falling to nothing `YEAR_REACH` years away.
const NEAR_YEAR: f64 = 0.35;
const YEAR_REACH: f64 = 10.0;
const LIKED: f64 = 0.15;
const OFTEN_PLAYED: f64 = 0.1;
/// The share of the best score a track needs while closer ones are left.
const CLOSE_ENOUGH: f64 = 0.25;
// How a kept tempo weighs in a draw. It leaves the score alone: no track gets closer to the
// seed for its tempo.
/// A track at the kept tempo draws as if this share heavier than one far from it.
const NEAR_TEMPO: f64 = 1.0;
/// Tempos this share apart count as the same: analysis measures most tracks to half of it.
const SAME_TEMPO: f64 = 0.08;
/// Tempos this share apart are far from each other. Between the two a track is partly near.
const FAR_TEMPO: f64 = 0.2;
/// Two stars of five: a rating from one up to here is low.
const LOW_RATING: u8 = 40;
/// A track shorter than this is likely a skit or an interlude.
const SHORT_MILLIS: u32 = 60_000;
/// The album artist a compilation of many performers stands under, as Navidrome names it.
const VARIOUS_ARTISTS: &str = "Various Artists";
/// How many of a playlist's tracks a server's picks start from.
const PLAYLIST_SERVER_SEEDS: u32 = 5;

/// What a radio starts from. Its serde form is the HTTP API's: `{kind: track, uri}`, or
/// `{kind: album, artist, album_artist, genre or playlist, id}`.
#[derive(Clone, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
#[cfg_attr(feature = "bindings", derive(uniffi::Enum))]
#[serde(from = "SeedForm", into = "SeedForm")]
pub enum RadioSeed {
    Track(String),
    Album(AlbumKey),
    Artist(ArtistKey),
    AlbumArtist(ArtistKey),
    Genre(GenreKey),
    Playlist(PlaylistKey),
}

#[derive(serde::Deserialize, serde::Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum SeedForm {
    Track { uri: String },
    Album { id: AlbumKey },
    Artist { id: ArtistKey },
    AlbumArtist { id: ArtistKey },
    Genre { id: GenreKey },
    Playlist { id: PlaylistKey },
}

impl From<SeedForm> for RadioSeed {
    fn from(form: SeedForm) -> Self {
        match form {
            SeedForm::Track { uri } => Self::Track(uri),
            SeedForm::Album { id } => Self::Album(id),
            SeedForm::Artist { id } => Self::Artist(id),
            SeedForm::AlbumArtist { id } => Self::AlbumArtist(id),
            SeedForm::Genre { id } => Self::Genre(id),
            SeedForm::Playlist { id } => Self::Playlist(id),
        }
    }
}

impl From<RadioSeed> for SeedForm {
    fn from(seed: RadioSeed) -> Self {
        match seed {
            RadioSeed::Track(uri) => Self::Track { uri },
            RadioSeed::Album(id) => Self::Album { id },
            RadioSeed::Artist(id) => Self::Artist { id },
            RadioSeed::AlbumArtist(id) => Self::AlbumArtist { id },
            RadioSeed::Genre(id) => Self::Genre { id },
            RadioSeed::Playlist(id) => Self::Playlist { id },
        }
    }
}

/// How much of a refill the seed's own artists may take: a fifth, two fifths, or all of it.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
#[cfg_attr(feature = "bindings", derive(uniffi::Enum))]
pub enum SameArtist {
    Few,
    #[default]
    Some,
    Many,
}

/// The user's say in what a radio draws, and whether it draws only from this device.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct RadioTaste {
    pub same_artist: SameArtist,
    /// Leaves out tracks rated two stars or lower.
    pub skip_low_rated: bool,
    /// Prefers tracks near the tempo this names. None gives tempo no say.
    pub steady_tempo: Option<SteadyTempo>,
    /// Picks only tracks that play on this device.
    pub here: bool,
    /// Picks only the source's tracks in this music folder.
    pub folder: Option<FolderKey>,
}

/// Whose tempo a radio's picks keep near.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SteadyTempo {
    /// The seed track's.
    Seed,
    /// That of the saved queue's last track, which an Auto DJ refill plays after; the seed
    /// track's where that one has none.
    QueueEnd,
}

/// An artist listeners play alongside another: its MusicBrainz id and name, and how close it
/// is, from 1 for the closest of its list towards 0.
#[derive(Clone, Debug, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct SimilarArtist {
    pub mbid: String,
    pub name: String,
    pub closeness: f32,
}

impl Catalog {
    /// Resolve the seed's catalog owner independently of the selected browse source.
    pub async fn radio_source(
        &self,
        seed: &RadioSeed,
        cancellation: &ReadCancellation,
    ) -> LibraryResult<Option<(SourceKey, crate::SourceId, Option<String>)>> {
        let mut connection = self.acquire_cancellable(cancellation).await?;
        let mut query = QueryBuilder::<Sqlite>::new(
            "SELECT sources.source_key,sources.object_id,seed.object_id FROM (",
        );
        match seed {
            RadioSeed::Track(uri) => {
                query
                    .push("SELECT source_key,NULL object_id FROM tracks WHERE media_uri=")
                    .push_bind(uri);
            }
            RadioSeed::Album(key) => {
                query
                    .push("SELECT source_key,object_id FROM albums WHERE album_key=")
                    .push_bind(key);
            }
            RadioSeed::Artist(key) | RadioSeed::AlbumArtist(key) => {
                query
                    .push("SELECT source_key,object_id FROM artists WHERE artist_key=")
                    .push_bind(key);
            }
            RadioSeed::Genre(key) => {
                query
                    .push("SELECT source_key,object_id FROM tags WHERE tag_key=")
                    .push_bind(key);
            }
            RadioSeed::Playlist(key) => {
                query.push("SELECT COALESCE(playlist.source_key,(SELECT track.source_key FROM playlist_entries entry JOIN tracks track USING(track_key) WHERE entry.playlist_key=playlist.playlist_key GROUP BY track.source_key ORDER BY count(*) DESC,min(entry.rank) LIMIT 1)) source_key,CASE WHEN playlist.owner='source' THEN playlist.object_id END object_id FROM playlists playlist WHERE playlist.playlist_key=").push_bind(key);
            }
        }
        query.push(") seed JOIN sources ON sources.source_key=seed.source_key");
        let result = query
            .build_query_as::<(SourceKey, String, Option<String>)>()
            .persistent(false)
            .fetch_optional(&mut *connection)
            .await?;
        Ok(result.map(|(key, id, object_id)| (key, crate::SourceId::new(id), object_id)))
    }

    /// Resolve provider recommendations in order, using the same queue and seed exclusions,
    /// and leaving out low-rated tracks where the user skips them and tracks outside the
    /// taste's music folder.
    pub async fn recommended_track_keys(
        &self,
        source: SourceKey,
        seed: &RadioSeed,
        object_ids: &[String],
        taste: RadioTaste,
        cancellation: &ReadCancellation,
    ) -> LibraryResult<Vec<TrackKey>> {
        if object_ids.is_empty() {
            return Ok(Vec::new());
        }
        require_radio_bounds(0, object_ids.len())?;
        let mut connection = self.acquire_cancellable(cancellation).await?;
        let mut query = QueryBuilder::<Sqlite>::new("WITH requested(object_id,position) AS (");
        query.push_values(object_ids.iter().enumerate(), |mut row, (position, id)| {
            row.push_bind(id).push_bind(position as i64);
        });
        query.push(") SELECT track.track_key FROM requested JOIN tracks track ON track.object_id=requested.object_id WHERE track.source_key=").push_bind(source)
            .push(" AND track.track_key NOT IN (SELECT track_key FROM queue_entries WHERE queue_key=(SELECT max(queue_key) FROM queues))");
        if taste.skip_low_rated {
            query.push(" AND coalesce((SELECT state.rating FROM user_state state WHERE state.media_uri=track.media_uri),track.native_rating,0) NOT BETWEEN 1 AND ").push_bind(i64::from(LOW_RATING));
        }
        match seed {
            RadioSeed::Track(uri) => {
                query.push(" AND track.media_uri<>").push_bind(uri);
            }
            RadioSeed::Album(key) => {
                query
                    .push(" AND (track.album_key IS NULL OR track.album_key<>")
                    .push_bind(key)
                    .push(")");
            }
            RadioSeed::Playlist(key) => {
                query
                    .push(" AND track.track_key NOT IN (SELECT track_key FROM playlist_entries WHERE playlist_key=")
                    .push_bind(key)
                    .push(")");
            }
            _ => {}
        }
        query.push(" GROUP BY track.track_key ORDER BY min(requested.position)");
        let mut keys: Vec<TrackKey> = query
            .build_query_scalar()
            .persistent(false)
            .fetch_all(&mut *connection)
            .await?;
        if taste.folder.is_some() {
            drop(connection);
            self.loaded().await;
            let snapshot = self.snapshot();
            let context = Context::new(&snapshot);
            let Some(folder) = (snapshot.source_slot(source))
                .and_then(|owner| context.folder_slot(taste.folder, Some(owner)))
            else {
                return Ok(Vec::new());
            };
            keys.retain(|key| {
                (snapshot.tracks.get(key.raw()))
                    .is_some_and(|track| context.in_source_folder(track, folder))
            });
        }
        Ok(keys)
    }

    /// The names and MusicBrainz ids of a seed's artists in `source`, heaviest first: a
    /// track's or album's artists, a playlist's by how many of its tracks they are on, or the
    /// artist itself. A genre has none.
    pub async fn radio_seed_artists(
        &self,
        source: SourceKey,
        seed: &RadioSeed,
        cancellation: &ReadCancellation,
    ) -> LibraryResult<Vec<(String, Option<String>)>> {
        let keys = match seed {
            RadioSeed::Artist(key) | RadioSeed::AlbumArtist(key) => vec![key.raw()],
            RadioSeed::Genre(_) => return Ok(Vec::new()),
            RadioSeed::Track(_) | RadioSeed::Album(_) | RadioSeed::Playlist(_) => {
                let track = {
                    let mut connection = self.acquire_cancellable(cancellation).await?;
                    seed_track(&mut connection, source, seed).await?
                };
                self.loaded().await;
                let snapshot = self.snapshot();
                let Some(owner) = snapshot.source_slot(source) else {
                    return Ok(Vec::new());
                };
                let context = Context::new(&snapshot);
                (SeedProfile::new(&snapshot, &context, owner, seed, track)
                    .artists
                    .iter())
                .filter_map(|(artist, _)| snapshot.artists.key_of(*artist))
                .collect()
            }
        };
        let mut connection = self.acquire_cancellable(cancellation).await?;
        let mut artists = sqlx::query_as::<_, (i64, String, Option<String>)>("SELECT artist_key,name,musicbrainz_artist_id FROM artists WHERE source_key=?1 AND artist_key IN (SELECT value FROM json_each(?2))")
            .bind(source)
            .bind(serde_json::to_string(&keys)?)
            .fetch_all(&mut *connection)
            .await?;
        artists.sort_by_key(|(key, _, _)| keys.iter().position(|seed| seed == key));
        Ok(artists
            .into_iter()
            .map(|(_, name, mbid)| (name, mbid.filter(|mbid| !mbid.is_empty())))
            .collect())
    }

    /// Up to `PLAYLIST_SERVER_SEEDS` of a playlist's tracks in `source`, by object id, drawn
    /// anew for each refill so that a server's picks start from all of it in turn.
    pub async fn radio_playlist_tracks(
        &self,
        source: SourceKey,
        playlist: PlaylistKey,
        cancellation: &ReadCancellation,
    ) -> LibraryResult<Vec<String>> {
        let mut connection = self.acquire_cancellable(cancellation).await?;
        Ok(sqlx::query_scalar("SELECT track.object_id FROM playlist_entries entry JOIN tracks track USING(track_key) WHERE entry.playlist_key=?1 AND track.source_key=?2 AND track.object_id IS NOT NULL GROUP BY track.track_key ORDER BY random() LIMIT ?3")
            .bind(playlist)
            .bind(source)
            .bind(PLAYLIST_SERVER_SEEDS)
            .fetch_all(&mut *connection)
            .await?)
    }

    /// Tracks for a radio or Auto DJ refill, drawn at random by how close each is to the seed.
    ///
    /// A track scores for the seed's artist, for an artist of `similar`, for the seed's genres
    /// by how rare each is in the source, for its year, and for the user's own liking and
    /// plays. A recent play or many skips lower it. The draw keeps to the closer tracks, lets
    /// one artist or album take only part of it, and takes one version of a song. Where the
    /// related tracks run out those limits lift, and then any track fills up. Queued tracks
    /// are left out. Under a steady tempo every draw favors the tracks near it.
    pub async fn radio_candidates(
        &self,
        source: SourceKey,
        seed: RadioSeed,
        similar: &[SimilarArtist],
        taste: RadioTaste,
        extra_excluded: &[TrackKey],
        requested: usize,
        now: i64,
        variation: i64,
        cancellation: &ReadCancellation,
    ) -> LibraryResult<Vec<TrackKey>> {
        require_radio_bounds(extra_excluded.len(), requested)?;
        let (seed_track, queued, named) = {
            let mut connection = self.acquire_cancellable(cancellation).await?;
            let track = seed_track(&mut connection, source, &seed).await?;
            // The source's artists a similar one can be: those with its id, and those without
            // any, which go by their name. A similar artist named without an id can be any
            // of them, by its name.
            let unnamed = similar.iter().any(|artist| artist.mbid.is_empty());
            let named = if similar.is_empty() {
                Vec::new()
            } else {
                sqlx::query_as::<_, (i64, Option<String>, String)>("SELECT artist_key,musicbrainz_artist_id,name FROM artists WHERE source_key=?1 AND (?3 OR coalesce(musicbrainz_artist_id,'')='' OR musicbrainz_artist_id IN (SELECT value FROM json_each(?2)))")
                    .bind(source)
                    .bind(serde_json::to_string(
                        &similar.iter().map(|artist| &artist.mbid).collect::<Vec<_>>(),
                    )?)
                    .bind(unnamed)
                    .fetch_all(&mut *connection)
                    .await?
            };
            (track, queued_tracks(&mut connection).await?, named)
        };
        self.loaded().await;
        let snapshot = self.snapshot();
        let context = Context::new(&snapshot);
        let Some(owner) = snapshot.source_slot(source) else {
            return Ok(Vec::new());
        };
        let Some(folder) = context.folder_slot(taste.folder, Some(owner)) else {
            return Ok(Vec::new());
        };
        let profile = SeedProfile::new(&snapshot, &context, owner, &seed, seed_track);
        let seed_track = seed_track.and_then(|key| snapshot.tracks.get(key));
        let seed_album = profile.album;
        let genre = |slot: &u32| {
            snapshot
                .tags
                .live(*slot)
                .is_some_and(|tag| tag.kind() == crate::TagKind::Genre)
        };
        let artists = profile.artists.iter().copied().collect::<HashMap<_, _>>();
        let mut genres = profile.genres;
        // How close a track's artists are to the seed's own: 1 for its heaviest, 0 for none.
        let seed_artist = |runs: &[&[u32]; 4]| {
            if (profile.album_artist).is_some_and(|artist| runs[1].contains(&artist)) {
                return 1.0;
            }
            runs[0]
                .iter()
                .filter_map(|artist| artists.get(artist))
                .fold(0.0_f64, |heaviest, weight| heaviest.max(*weight))
        };
        let by_seed_artist = |runs: &[&[u32]; 4]| seed_artist(runs) > 0.0;
        let mut closeness = HashMap::<u32, f32>::new();
        if !named.is_empty() {
            let by_id = similar
                .iter()
                .filter(|artist| !artist.mbid.is_empty())
                .map(|artist| (artist.mbid.as_str(), artist.closeness))
                .collect::<HashMap<_, _>>();
            let (mut by_name, mut without_id) = (HashMap::<String, f32>::new(), HashMap::new());
            for artist in similar {
                let key = names::name_key(&artist.name);
                if artist.mbid.is_empty() {
                    let close: &mut f32 = without_id.entry(key.clone()).or_default();
                    *close = close.max(artist.closeness);
                }
                let close = by_name.entry(key).or_default();
                *close = close.max(artist.closeness);
            }
            for (key, mbid, name) in named {
                let close = match mbid.as_deref().filter(|mbid| !mbid.is_empty()) {
                    Some(mbid) => (by_id.get(mbid).copied())
                        .or_else(|| without_id.get(&names::name_key(&name)).copied()),
                    None => by_name.get(&names::name_key(&name)).copied(),
                };
                if let (Some(close), Some(slot)) = (close, snapshot.artists.slot(key)) {
                    closeness.insert(slot, close);
                }
            }
        }
        // A source's zero is no tempo.
        let tempo = |slot: u32, track: &TrackRec| {
            (snapshot.bpm(slot, track).filter(|bpm| *bpm > 0)).map(f64::from)
        };
        let tempo_of = |key: i64| {
            let slot = snapshot.tracks.slot(key)?;
            tempo(slot, snapshot.tracks.live(slot)?)
        };
        let seed_tempo = || profile.tempo;
        let kept_tempo = match taste.steady_tempo {
            None => None,
            Some(SteadyTempo::Seed) => seed_tempo(),
            Some(SteadyTempo::QueueEnd) => (queued.last().copied())
                .and_then(tempo_of)
                .or_else(seed_tempo),
        };
        let near_tempo = |slot: u32, track: &TrackRec| {
            let kept = kept_tempo?;
            Some(tempo_nearness(tempo(slot, track)?, kept))
        };
        let excluded = extra_excluded
            .iter()
            .map(|key| key.raw())
            .chain(queued)
            .collect::<HashSet<_>>();
        let low_rated = |track: &TrackRec| {
            taste.skip_low_rated
                && rating(track.rating, track.native_rating)
                    .is_some_and(|rating| (1..=LOW_RATING).contains(&rating))
        };
        // A playlist's own tracks are left out of the draw, and come back only to fill up.
        let own = &profile.own;
        let eligible = |fill: bool| {
            let drawn = snapshot.tracks.iter().filter(|(_, track)| {
                track.source == owner
                    && track.indexed()
                    && !excluded.contains(&i64::from(track.key))
                    && seed_track.is_none_or(|seed| seed.key != track.key)
                    && (!matches!(seed, RadioSeed::Album(_))
                        || seed_album.is_none_or(|album| track.album != album))
                    && !low_rated(track)
                    && (!taste.here || context.plays_here(track))
                    && context.in_source_folder(track, folder)
            });
            drawn.filter(move |(_, track)| fill || !own.contains(&track.key))
        };
        // How many of the source's tracks carry each genre, and which the seed's artists play
        // most: a seed without a genre of its own goes by those.
        let mut total = 0_u32;
        let mut carried = HashMap::<u32, u32>::new();
        let mut played_by_artist = HashMap::<u32, u32>::new();
        for (_, track) in snapshot.tracks.iter() {
            if track.source != owner || !track.indexed() {
                continue;
            }
            total += 1;
            let runs = snapshot.track_runs(track);
            let seeds = genres.is_empty() && by_seed_artist(&runs);
            for tag in context.track_tags(track).filter(genre) {
                *carried.entry(tag).or_default() += 1;
                if seeds {
                    *played_by_artist.entry(tag).or_default() += 1;
                }
            }
        }
        if genres.is_empty() {
            let mut most = played_by_artist.into_iter().collect::<Vec<_>>();
            most.sort_unstable_by_key(|(tag, count)| (std::cmp::Reverse(*count), *tag));
            genres.extend(most.into_iter().take(3).map(|(tag, _)| (tag, 1.0)));
        }
        // A genre weighs by how rare it is: one that half the source carries says little. It
        // weighs too by how much of the seed carries it.
        let spread = f64::from(total.max(2)).ln();
        let rarity = genres
            .iter()
            .map(|(tag, weight)| {
                let count = f64::from(carried.get(tag).copied().unwrap_or(1).max(1));
                (
                    *tag,
                    weight * ((f64::from(total.max(2)) / count).ln() / spread).max(0.0),
                )
            })
            .collect::<HashMap<_, _>>();
        let score = |slot: u32, track: &TrackRec| {
            let runs = snapshot.track_runs(track);
            let mut related = (SAME_ARTIST * seed_artist(&runs)).max(
                runs[0]
                    .iter()
                    .filter_map(|artist| closeness.get(artist))
                    .fold(0.0_f32, |closest, close| closest.max(*close)) as f64
                    * SIMILAR_ARTIST,
            );
            let (mut first, mut second) = (0.0_f64, 0.0_f64);
            for weight in
                (context.track_tags(track).filter(genre)).filter_map(|tag| rarity.get(&tag))
            {
                if *weight > first {
                    (first, second) = (*weight, first);
                } else if *weight > second {
                    second = *weight;
                }
            }
            related += SHARED_GENRE * ((first + second) / RARE_GENRES).min(1.0);
            if related <= 0.0 {
                return None;
            }
            let mut score = related;
            if let (Some(seed), Some(year)) = (profile.year, year_of(track.year)) {
                score *= 1.0
                    + NEAR_YEAR
                        * (1.0 - f64::from((seed - year).unsigned_abs()) / YEAR_REACH).max(0.0);
            }
            if favorite(track.flags)
                || rating(track.rating, track.native_rating).is_some_and(|rating| rating >= 80)
            {
                score *= 1.0 + LIKED;
            }
            let played = context.played(slot, track);
            score *= 1.0 + OFTEN_PLAYED * (f64::from(played.plays).ln_1p() / 21_f64.ln()).min(1.0);
            if played.skips >= 3 && played.skips > played.plays {
                score *= 0.5;
            }
            match played.last.map(|last| now - i64::from(last)) {
                Some(since) if since < 86_400 => score *= 0.25,
                Some(since) if since < 7 * 86_400 => score *= 0.6,
                _ => {}
            }
            Some(score)
        };
        // Each related track draws a key by its score, so a closer one comes first more often.
        let mut random = variation as u64;
        let related = drawn(
            eligible(false).filter_map(|(slot, track)| {
                Some((score(slot, track)?, near_tempo(slot, track), track))
            }),
            &mut random,
        );
        let best = related.iter().fold(0.0_f64, |best, draw| best.max(draw.1));
        let reach = requested * 16 + 256;
        let seed_share = match taste.same_artist {
            SameArtist::Few => requested.div_ceil(5),
            SameArtist::Some => (requested * 2).div_ceil(5),
            SameArtist::Many => requested,
        };
        let artist_share = (requested * 3).div_ceil(20).max(1);
        let album_share = requested.div_ceil(10).max(1);
        let mut chosen = Vec::<&TrackRec>::with_capacity(requested);
        let mut versions = HashSet::new();
        let (mut by_seed, mut by_artist, mut on_album) = (0, HashMap::new(), HashMap::new());
        // Closer tracks under the shares first, then farther ones, then past the shares.
        for (near, limited) in [(true, true), (false, true), (false, false)] {
            if chosen.len() == requested {
                break;
            }
            let floor = if near { best * CLOSE_ENOUGH } else { 0.0 };
            let drawn = closest(
                related
                    .iter()
                    .filter(|(_, score, _)| *score >= floor)
                    .copied()
                    .collect(),
                reach,
            );
            for (_, _, track) in drawn {
                if chosen.len() == requested {
                    break;
                }
                if chosen.iter().any(|taken| taken.key == track.key) {
                    continue;
                }
                let runs = snapshot.track_runs(track);
                let seeds = by_seed_artist(&runs);
                let artist_full = if seeds {
                    by_seed >= seed_share
                } else {
                    runs[0]
                        .iter()
                        .any(|artist| by_artist.get(artist).copied().unwrap_or(0) >= artist_share)
                };
                let album_full = on_album.get(&track.album).copied().unwrap_or(0) >= album_share;
                if limited && (artist_full || album_full) {
                    continue;
                }
                // One version of a song, and no skit while longer tracks are left.
                let title = snapshot.text(track.title);
                if near && ((1..SHORT_MILLIS).contains(&track.duration_ms) || between_songs(title))
                    || !versions.insert((
                        runs[0].first().copied(),
                        names::name_key(names::base_title(title)),
                    ))
                {
                    continue;
                }
                if seeds {
                    by_seed += 1;
                } else {
                    for artist in runs[0] {
                        *by_artist.entry(*artist).or_default() += 1;
                    }
                }
                if context.album_of(track).is_some() {
                    *on_album.entry(track.album).or_default() += 1;
                }
                chosen.push(track);
            }
        }
        if chosen.len() < requested {
            let wanted = requested - chosen.len();
            let fill = drawn(
                eligible(true)
                    .filter(|(_, track)| !chosen.iter().any(|taken| taken.key == track.key))
                    .map(|(slot, track)| (1.0, near_tempo(slot, track), track)),
                &mut random,
            );
            chosen.extend(closest(fill, wanted).into_iter().map(|draw| draw.2));
        }
        Ok(chosen
            .into_iter()
            .map(|track| TrackKey::from_raw(i64::from(track.key)))
            .collect())
    }
}

/// What a radio's picks are scored against: the seed, and the tracks it is made of.
struct SeedProfile {
    /// The seed's artists, each weighed by how many of its tracks it is on, 1 for the most
    /// frequent; heaviest first.
    artists: Vec<(u32, f64)>,
    /// An album artist's radio goes by whose album a track is on, not by who performs it.
    album_artist: Option<u32>,
    /// The seed's genres, weighed as its artists are.
    genres: HashMap<u32, f64>,
    /// The median of its tracks' years, and of their tempos.
    year: Option<i16>,
    tempo: Option<f64>,
    /// An album seed's album.
    album: Option<u32>,
    /// A playlist's tracks, by key.
    own: HashSet<u32>,
}

impl SeedProfile {
    fn new(
        snapshot: &Snapshot,
        context: &Context<'_>,
        owner: u16,
        seed: &RadioSeed,
        seed_track: Option<i64>,
    ) -> Self {
        let member = |slot: u32| Some((slot, snapshot.tracks.live(slot)?));
        let members = match seed {
            RadioSeed::Track(_) => seed_track
                .and_then(|key| member(snapshot.tracks.slot(key)?))
                .into_iter()
                .collect(),
            RadioSeed::Playlist(playlist) => (snapshot.playlists.get(playlist.raw()))
                .map(|playlist| {
                    (playlist.entries.iter())
                        .filter_map(|entry| member(entry.track))
                        .filter(|(_, track)| track.source == owner)
                        .collect()
                })
                .unwrap_or_default(),
            _ => Vec::new(),
        };
        let album = match seed {
            RadioSeed::Album(key) => snapshot.albums.slot(key.raw()),
            _ => None,
        };
        let genre = |slot: &u32| {
            (snapshot.tags.live(*slot)).is_some_and(|tag| tag.kind() == crate::TagKind::Genre)
        };
        // A compilation's "Various Artists" names no one who performs on it.
        let various = names::name_key(VARIOUS_ARTISTS);
        let performer = |slot: &u32| {
            (snapshot.artists.live(*slot))
                .is_some_and(|artist| names::name_key(snapshot.text(artist.name)) != various)
        };
        // Each artist's count, and when it was first credited.
        let mut artists = HashMap::<u32, (u32, usize)>::new();
        let mut genres = HashMap::<u32, u32>::new();
        let (mut years, mut tempos) = (Vec::new(), Vec::new());
        let mut count = |track: Option<(u32, &TrackRec)>, album: Option<&AlbumRec>| {
            let mut credited = Vec::new();
            let mut tagged = HashSet::new();
            if let Some((slot, track)) = track {
                credited.extend(snapshot.track_runs(track)[0].iter().copied());
                tagged.extend(context.track_tags(track).filter(genre));
                tempos.extend((snapshot.bpm(slot, track).filter(|bpm| *bpm > 0)).map(f64::from));
            }
            if let Some(album) = album {
                let runs = snapshot.album_runs(album);
                credited.extend(runs[0].iter().copied());
                // A track's own genres say more than its album's, which a compilation gathers.
                if tagged.is_empty() {
                    tagged.extend(runs[1].iter().copied());
                }
            }
            let year = track.and_then(|(_, track)| year_of(track.year));
            years.extend(year.or_else(|| album.and_then(|album| year_of(album.year))));
            let mut seen = HashSet::new();
            for artist in credited.into_iter().filter(performer) {
                if seen.insert(artist) {
                    let first = artists.len();
                    artists.entry(artist).or_insert((0, first)).0 += 1;
                }
            }
            for tag in tagged {
                *genres.entry(tag).or_default() += 1;
            }
        };
        for (slot, track) in &members {
            let album = context
                .album_of(track)
                .and_then(|album| snapshot.albums.live(album));
            count(Some((*slot, track)), album);
        }
        if let Some(album) = album.and_then(|album| snapshot.albums.live(album)) {
            count(None, Some(album));
        }
        let most = |counts: &mut dyn Iterator<Item = u32>| f64::from(counts.max().unwrap_or(1));
        let heaviest = most(&mut artists.values().map(|(count, _)| *count));
        let mut artists = artists.into_iter().collect::<Vec<_>>();
        artists.sort_unstable_by_key(|(_, (count, first))| (std::cmp::Reverse(*count), *first));
        let mut artists = (artists.into_iter())
            .map(|(artist, (count, _))| (artist, f64::from(count) / heaviest))
            .collect::<Vec<_>>();
        let commonest = most(&mut genres.values().copied());
        let mut genres = (genres.into_iter())
            .map(|(tag, count)| (tag, f64::from(count) / commonest))
            .collect::<HashMap<_, _>>();
        let mut album_artist = None;
        match seed {
            RadioSeed::Artist(key) => {
                artists.extend(snapshot.artists.slot(key.raw()).map(|artist| (artist, 1.0)))
            }
            RadioSeed::AlbumArtist(key) => album_artist = snapshot.artists.slot(key.raw()),
            RadioSeed::Genre(key) => {
                genres.extend(snapshot.tags.slot(key.raw()).map(|tag| (tag, 1.0)))
            }
            _ => {}
        }
        Self {
            artists,
            album_artist,
            genres,
            year: median(&mut years),
            tempo: median(&mut tempos),
            album,
            own: match seed {
                RadioSeed::Playlist(_) => members.iter().map(|(_, track)| track.key).collect(),
                _ => HashSet::new(),
            },
        }
    }
}

/// The middle of `values`, or the lower of the middle two.
fn median<T: Copy + PartialOrd>(values: &mut [T]) -> Option<T> {
    values.sort_unstable_by(|left, right| {
        left.partial_cmp(right).unwrap_or(std::cmp::Ordering::Equal)
    });
    values.get(values.len().saturating_sub(1) / 2).copied()
}

/// How near a tempo is to the kept one: 1 within `SAME_TEMPO` of it, falling to 0 at
/// `FAR_TEMPO`. Twice or half a tempo is the same one, as their beats fall together and a
/// measured tempo is often one for the other.
fn tempo_nearness(tempo: f64, kept: f64) -> f64 {
    let octaves = (tempo / kept).log2();
    let apart = (octaves - octaves.round()).abs().exp2() - 1.0;
    ((FAR_TEMPO - apart) / (FAR_TEMPO - SAME_TEMPO)).clamp(0.0, 1.0)
}

/// A key for each track, drawn by its weight so that a heavier one comes first more often,
/// and the weight beside it. `near` is how near the kept tempo a track is, None without a
/// tempo of its own. The nearest draws as if `NEAR_TEMPO` heavier. A track without a tempo
/// draws as if heavier by what the others gained together, so it comes first as often as it
/// would with no tempo kept: tempo moves only the tracks that have one, among themselves.
fn drawn<'a>(
    tracks: impl Iterator<Item = (f64, Option<f64>, &'a TrackRec)>,
    random: &mut u64,
) -> Vec<(f64, f64, &'a TrackRec)> {
    let (mut timed, mut untimed) = (Vec::new(), Vec::new());
    let (mut plain, mut steady) = (0.0_f64, 0.0_f64);
    for (weight, near, track) in tracks {
        let chance = ((crate::mix::splitmix(random) >> 11) as f64 + 1.0) / (1_u64 << 53) as f64;
        match near {
            Some(near) => {
                let heavier = weight * (1.0 + NEAR_TEMPO * near);
                plain += weight;
                steady += heavier;
                timed.push((chance.ln() / heavier, weight, track));
            }
            None => untimed.push((chance.ln() / weight, weight, track)),
        }
    }
    // A heavier track's key is nearer zero.
    if plain > 0.0 {
        for draw in &mut untimed {
            draw.0 *= plain / steady;
        }
    }
    untimed.append(&mut timed);
    untimed
}

/// The `count` draws with the best keys, best first.
fn closest<'a>(
    mut drawn: Vec<(f64, f64, &'a TrackRec)>,
    count: usize,
) -> Vec<(f64, f64, &'a TrackRec)> {
    let first = |left: &(f64, f64, &TrackRec), right: &(f64, f64, &TrackRec)| {
        right
            .0
            .total_cmp(&left.0)
            .then_with(|| left.2.key.cmp(&right.2.key))
    };
    if drawn.len() > count {
        drawn.select_nth_unstable_by(count, first);
        drawn.truncate(count);
    }
    drawn.sort_unstable_by(first);
    drawn
}

/// Whether a title names what plays between an album's songs.
fn between_songs(title: &str) -> bool {
    title
        .split(|character: char| !character.is_alphanumeric())
        .any(|word| word.eq_ignore_ascii_case("skit") || word.eq_ignore_ascii_case("interlude"))
}

/// A track seed's key in `source`.
async fn seed_track(
    connection: &mut sqlx::SqliteConnection,
    source: SourceKey,
    seed: &RadioSeed,
) -> LibraryResult<Option<i64>> {
    let RadioSeed::Track(uri) = seed else {
        return Ok(None);
    };
    Ok(
        sqlx::query_scalar("SELECT track_key FROM tracks WHERE source_key=?1 AND media_uri=?2")
            .bind(source)
            .bind(uri)
            .fetch_optional(connection)
            .await?,
    )
}

/// Keys of the saved queue's tracks, in the order it plays them.
pub(crate) async fn queued_tracks(
    connection: &mut sqlx::SqliteConnection,
) -> LibraryResult<Vec<i64>> {
    Ok(
        sqlx::query_scalar("SELECT entry.track_key FROM queue_entries entry JOIN queues queue USING(queue_key) WHERE queue.queue_key=(SELECT max(queue_key) FROM queues) ORDER BY CASE WHEN queue.shuffled THEN coalesce(entry.shuffle_rank,entry.rank) ELSE entry.rank END,entry.entry_id")
            .fetch_all(connection)
            .await?,
    )
}

pub(crate) fn require_radio_bounds(extra_excluded: usize, requested: usize) -> LibraryResult<()> {
    if extra_excluded > RADIO_EXTRA_EXCLUSION_LIMIT || !(1..=RADIO_LIMIT).contains(&requested) {
        return Err(LibraryError::InvalidRequest(format!(
            "Radio reads accept at most {RADIO_LIMIT} candidates and {RADIO_EXTRA_EXCLUSION_LIMIT} request-local exclusions"
        )));
    }
    Ok(())
}
