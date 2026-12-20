//! What plugins look up beside Rufin's own lookups, and the provider orders that list both.

use std::sync::{Arc, Weak};

use metadata_lookup::{Asked, PictureLookup};
use plugins::Place;
use serde::Deserialize;
use serde_json::json;

use super::{Plugin, PluginOwner};

/// A provider as a provider order lists it: lyrics, covers or artist images.
#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "bindings", derive(uniffi::Record))]
pub struct ProviderRow {
    /// What the provider order in the settings calls it.
    pub id: String,
    pub title: String,
    pub subtitle: String,
}

/// A plugin's covers or artist images, asked as Rufin's own are. Lookups run off the
/// runtime's threads; the plugin is asked on the runtime and waited for.
struct Pictures {
    plugin: Arc<Plugin>,
    runtime: tokio::runtime::Handle,
}

/// What a plugin answers for a picture: where it is, which it may reach.
#[derive(Deserialize)]
struct Pictured {
    url: String,
}

impl Pictures {
    fn ask(&self, place: Place, asked: serde_json::Value) -> Result<Option<Vec<u8>>, String> {
        let plugin = Arc::clone(&self.plugin);
        self.runtime.block_on(async move {
            let Some(pictured) = plugin
                .call::<_, Option<Pictured>>(place.function(), &asked)
                .await?
            else {
                return Ok(None);
            };
            let requests = super::requests::Requests::new(
                plugin.manifest.access.clone(),
                plugin.own_servers(),
                plugin.settings.clone(),
            )?;
            requests.download(&pictured.url).await
        })
    }
}

impl PictureLookup for Pictures {
    fn id(&self) -> &str {
        self.plugin.id()
    }

    fn name(&self) -> &str {
        &self.plugin.manifest.name
    }

    fn album_cover(
        &self,
        album: &library::AlbumCover,
        asked: &Asked,
    ) -> Result<Option<Vec<u8>>, String> {
        let (artist, title) = album.text().unzip();
        self.ask(
            Place::Covers,
            json!({
                "kind": "album", "artist": artist, "album": title,
                "musicbrainz_release_id": album.release_id(),
                "musicbrainz_release_group_id": album.release_group_id(),
                "size": asked.size,
            }),
        )
    }

    fn song_cover(
        &self,
        artist: &str,
        title: &str,
        asked: &Asked,
    ) -> Result<Option<Vec<u8>>, String> {
        self.ask(
            Place::Covers,
            json!({ "kind": "song", "artist": artist, "title": title, "size": asked.size }),
        )
    }

    fn artist_image(
        &self,
        name: &str,
        musicbrainz_id: Option<&str>,
        asked: &Asked,
    ) -> Result<Option<Vec<u8>>, String> {
        self.ask(
            Place::ArtistImages,
            json!({ "name": name, "musicbrainz_id": musicbrainz_id, "size": asked.size }),
        )
    }
}

impl PluginOwner {
    /// A plugin's covers or artist images by its id, while it is on and adds them.
    pub(crate) fn pictures(&self, id: &str) -> Option<Arc<dyn PictureLookup>> {
        let runtime = self.runtime.get()?.clone();
        let plugin = (self.adding(Place::Covers).into_iter())
            .chain(self.adding(Place::ArtistImages))
            .find(|plugin| plugin.id() == id)?;
        Some(Arc::new(Pictures { plugin, runtime }))
    }

    /// Hands the artwork owner the pictures plugins look up.
    pub(crate) fn picture_lookups(self: &Arc<Self>, artwork: &artwork::Artwork) {
        let owner: Weak<Self> = Arc::downgrade(self);
        artwork.add_lookups(move |id| owner.upgrade()?.pictures(id));
    }

    fn picture_rows(&self, own: Vec<Arc<dyn PictureLookup>>, place: Place) -> Vec<ProviderRow> {
        (own.iter())
            .map(|provider| ProviderRow {
                id: provider.id().to_owned(),
                title: provider.name().to_owned(),
                subtitle: String::new(),
            })
            .chain(self.adding(place).into_iter().map(|plugin| ProviderRow {
                id: plugin.id().to_owned(),
                title: plugin.manifest.name.clone(),
                subtitle: plugin.words(&plugin.manifest.summary),
            }))
            .collect()
    }

    /// The cover providers there are, as the settings list them: Rufin's own, then the ones
    /// plugins that are on add.
    pub fn cover_provider_rows(&self) -> Vec<ProviderRow> {
        self.picture_rows(metadata_lookup::own_cover_providers(), Place::Covers)
    }

    /// The artist image providers there are, as the settings list them.
    pub fn artist_image_provider_rows(&self) -> Vec<ProviderRow> {
        self.picture_rows(
            metadata_lookup::own_artist_image_providers(),
            Place::ArtistImages,
        )
    }
}

/// A station of a plugin's list, as its script answers it.
#[derive(Clone, Debug, Deserialize)]
pub(crate) struct ListedStation {
    pub id: String,
    pub name: String,
    pub url: String,
    #[serde(default)]
    pub homepage: String,
    #[serde(default)]
    pub picture: String,
    #[serde(default)]
    pub genres: Vec<String>,
    #[serde(default)]
    pub description: String,
}

/// A plugin's list of stations: its name and its id, and the stations.
pub(crate) struct StationList {
    pub name: String,
    pub plugin: String,
    pub stations: Vec<ListedStation>,
}

#[derive(Deserialize)]
struct Similar {
    name: String,
    #[serde(default)]
    musicbrainz_id: Option<String>,
    #[serde(default)]
    closeness: Option<f32>,
}

/// A candidate as a script answers it.
#[derive(Deserialize)]
struct Tagged {
    id: String,
    title: String,
    #[serde(default)]
    detail: String,
}

/// What marks a candidate as a plugin's: its id is this, the plugin's id and the plugin's own
/// id for it, with colons between.
const TAGGED_BY_PLUGIN: &str = "plugin";

impl PluginOwner {
    /// What plugins find for the tags of something, as the review lists candidates. Each
    /// says in its detail which plugin found it.
    pub(crate) async fn tag_candidates(
        &self,
        kind: sources::SourceEntityKind,
        values: &sources::MetadataChanges,
        query: &str,
    ) -> Vec<metadata_lookup::MetadataCandidate> {
        use metadata_lookup::MetadataMatchKind;
        let asked = json!({ "kind": kind.as_str(), "values": values, "query": query });
        let mut found = Vec::new();
        for plugin in self.adding(Place::TagLookup) {
            let Ok(answered) = plugin
                .call::<_, Vec<Tagged>>(Place::TagLookup.function(), &asked)
                .await
            else {
                continue;
            };
            let name = &plugin.manifest.name;
            found.extend(
                answered
                    .into_iter()
                    .map(|tagged| metadata_lookup::MetadataCandidate {
                        id: format!("{TAGGED_BY_PLUGIN}:{}:{}", plugin.id(), tagged.id),
                        kind: match kind {
                            sources::SourceEntityKind::Track => MetadataMatchKind::Recording,
                            sources::SourceEntityKind::Album => MetadataMatchKind::Release,
                            sources::SourceEntityKind::Artist => MetadataMatchKind::Artist,
                        },
                        title: tagged.title,
                        detail: match tagged.detail.is_empty() {
                            true => name.clone(),
                            false => format!("{name} · {}", tagged.detail),
                        },
                        from_fingerprint: false,
                    }),
            );
        }
        found
    }

    /// The fields of a candidate a plugin found, by the editor's names for them. None for a
    /// candidate that is not a plugin's.
    pub(crate) async fn tag_changes(
        &self,
        kind: sources::SourceEntityKind,
        candidate: &metadata_lookup::MetadataCandidate,
        values: &sources::MetadataChanges,
    ) -> Option<Result<sources::MetadataChanges, String>> {
        let mut parts = candidate.id.splitn(3, ':');
        let (Some(TAGGED_BY_PLUGIN), Some(plugin), Some(id)) =
            (parts.next(), parts.next(), parts.next())
        else {
            return None;
        };
        let asked = json!({ "kind": kind.as_str(), "id": id, "values": values });
        let answered = match self.plugin(plugin) {
            Ok(plugin) if plugin.on() => {
                plugin
                    .call::<_, std::collections::BTreeMap<String, serde_json::Value>>(
                        "tag_lookup",
                        &asked,
                    )
                    .await
            }
            Ok(_) => Err(localization::tr("This plugin is off")),
            Err(error) => Err(error),
        };
        // A number is a field's text as it is written.
        Some(answered.map(|fields| {
            (fields.into_iter())
                .filter_map(|(field, value)| match value {
                    serde_json::Value::String(text) => Some((field, text)),
                    serde_json::Value::Number(number) => Some((field, number.to_string())),
                    _ => None,
                })
                .collect()
        }))
    }

    /// The station lists of the plugins that are on, as far as each has answered: a list is
    /// asked once each time its plugin starts, and the Radio page reads again when it comes.
    pub(crate) fn station_lists(&self) -> Vec<StationList> {
        (self.adding(Place::Stations).into_iter())
            .filter_map(|plugin| {
                let answered = plugin.asked_by(
                    "~stations",
                    Some(Place::Stations.function().to_owned()),
                    Some(crate::source::feed::Notice::Stations),
                )?;
                let stations = (answered.as_array().into_iter().flatten())
                    .filter_map(|station| ListedStation::deserialize(station).ok())
                    .filter(|station| !station.name.trim().is_empty() && !station.url.is_empty())
                    .collect();
                Some(StationList {
                    name: plugin.manifest.name.clone(),
                    plugin: plugin.id().to_owned(),
                    stations,
                })
            })
            .collect()
    }

    /// The station of a plugin's list a listed id names: the plugin's id and the station's,
    /// with `#` between.
    pub(crate) fn listed_station(&self, listed: &str) -> Option<ListedStation> {
        let (plugin, id) = listed.split_once('#')?;
        let lists = self.station_lists();
        let list = lists.into_iter().find(|list| list.plugin == plugin)?;
        list.stations.into_iter().find(|station| station.id == id)
    }

    /// The artists plugins know to be like `seeds`, each a name and its MusicBrainz id where
    /// the library has one. One without a closeness takes its place in the answer for it.
    pub(crate) async fn similar_artists(
        &self,
        seeds: &[(String, Option<String>)],
    ) -> Vec<library::SimilarArtist> {
        let mut similar = Vec::new();
        for plugin in self.adding(Place::SimilarArtists) {
            for (name, mbid) in seeds {
                let asked = json!({ "name": name, "musicbrainz_id": mbid });
                // Why it failed is in the log, where `call` writes it.
                let Ok(answered) = plugin
                    .call::<_, Vec<Similar>>(Place::SimilarArtists.function(), &asked)
                    .await
                else {
                    continue;
                };
                let count = answered.len().max(1) as f32;
                similar.extend(answered.into_iter().enumerate().map(|(place, artist)| {
                    library::SimilarArtist {
                        mbid: artist.musicbrainz_id.unwrap_or_default(),
                        name: artist.name,
                        closeness: (artist.closeness)
                            .unwrap_or(1.0 - place as f32 / count)
                            .clamp(0.0, 1.0),
                    }
                }));
            }
        }
        similar
    }
}
