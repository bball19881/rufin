//! The lyrics providers plugins add: each is asked as Rufin's own are and sits in the same
//! order.

use std::sync::Arc;

use ::lyrics::{
    LyricsProvider, LyricsRole, LyricsSearchContent, LyricsSearchResult, ProvidedLyrics,
    ProvidedText, Provider,
};
use futures_util::future::BoxFuture;
use plugins::Place;
use serde::Deserialize;
use serde_json::json;

use super::{Plugin, PluginOwner, ProviderRow};

/// A song a plugin's `lyrics_search` found. One that carries no lyrics and is not marked
/// instrumental has them fetched by its id.
#[derive(Deserialize)]
struct Found {
    id: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    artist: String,
    #[serde(default)]
    album: String,
    /// Seconds.
    #[serde(default)]
    duration: Option<f64>,
    #[serde(default)]
    instrumental: bool,
    /// Lyrics with times, as LRC.
    #[serde(default)]
    synced: Option<String>,
    #[serde(default)]
    plain: Option<String>,
}

/// What a plugin's `lyrics_fetch` answers, and a music service's `lyrics` for one of its tracks.
#[derive(Deserialize)]
pub(super) struct Fetched {
    #[serde(default)]
    instrumental: bool,
    #[serde(default)]
    texts: Vec<Text>,
}

#[derive(Deserialize)]
struct Text {
    text: String,
    #[serde(default)]
    role: Role,
    #[serde(default)]
    language: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Role {
    #[default]
    Original,
    Translation,
    Pronunciation,
}

struct Added(Arc<Plugin>);

impl LyricsProvider for Added {
    fn id(&self) -> &str {
        self.0.manifest.id.as_str()
    }

    fn name(&self) -> &str {
        &self.0.manifest.name
    }

    fn search<'a>(
        &'a self,
        artist_name: &'a str,
        track_name: &'a str,
        _automatic: bool,
    ) -> BoxFuture<'a, Result<Vec<LyricsSearchResult>, String>> {
        Box::pin(async move {
            let found: Vec<Found> = self
                .0
                .call(
                    Place::Lyrics.function(),
                    &json!({"artist": artist_name, "title": track_name}),
                )
                .await?;
            let worded =
                |text: &Option<String>| text.as_deref().is_some_and(|text| !text.trim().is_empty());
            Ok(found
                .into_iter()
                .filter(|found| !found.id.trim().is_empty())
                .map(|found| LyricsSearchResult {
                    provider: self.id().to_owned(),
                    provider_name: self.name().to_owned(),
                    content: if found.instrumental {
                        LyricsSearchContent::Instrumental
                    } else if worded(&found.synced) || worded(&found.plain) {
                        LyricsSearchContent::Inline {
                            synced_lyrics: found.synced,
                            plain_lyrics: found.plain,
                        }
                    } else {
                        LyricsSearchContent::Deferred
                    },
                    id: found.id,
                    track_name: found.title,
                    artist_name: found.artist,
                    album_name: found.album,
                    duration_seconds: found
                        .duration
                        .filter(|seconds| seconds.is_finite() && *seconds > 0.0)
                        .map_or(0, |seconds| seconds.round() as u32),
                })
                .collect())
        })
    }

    fn fetch<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<Option<ProvidedLyrics>, String>> {
        Box::pin(async move {
            let fetched: Option<Fetched> = self.0.call("lyrics_fetch", id).await?;
            Ok(fetched.map(Fetched::provided))
        })
    }
}

impl Fetched {
    pub(super) fn provided(self) -> ProvidedLyrics {
        if self.instrumental {
            return ProvidedLyrics::Instrumental;
        }
        ProvidedLyrics::Texts(
            (self.texts.into_iter())
                .map(|text| ProvidedText {
                    role: match text.role {
                        Role::Original => LyricsRole::Original,
                        Role::Translation => LyricsRole::Translation,
                        Role::Pronunciation => LyricsRole::Pronunciation,
                    },
                    language: text.language,
                    text: text.text,
                })
                .collect(),
        )
    }
}

impl PluginOwner {
    /// The providers to ask for the ids of a provider order, in that order. An id with no
    /// provider behind it, a plugin that is off or not here, is passed over.
    /// Every lyrics provider there is: Rufin's own, then the ones plugins that are on add.
    fn all_lyrics_providers(&self) -> Vec<(Provider, String)> {
        ::lyrics::own_providers()
            .into_iter()
            .map(|provider| (provider, localization::tr("Synced and plain lyrics")))
            .chain(self.adding(Place::Lyrics).into_iter().map(|plugin| {
                let summary = plugin.manifest.summary.clone();
                (Arc::new(Added(plugin)) as Provider, summary)
            }))
            .collect()
    }

    /// The providers the order names, in that order. An id with no provider behind it is
    /// passed over.
    pub(crate) fn lyrics_providers(&self, ids: &[String]) -> Vec<Provider> {
        let all = self.all_lyrics_providers();
        ids.iter()
            .filter_map(|id| {
                all.iter()
                    .find(|(provider, _)| provider.id() == id)
                    .map(|(provider, _)| Arc::clone(provider))
            })
            .collect()
    }

    /// The lyrics providers there are, as the settings list them.
    pub fn lyrics_provider_rows(&self) -> Vec<ProviderRow> {
        self.all_lyrics_providers()
            .into_iter()
            .map(|(provider, subtitle)| ProviderRow {
                id: provider.id().to_owned(),
                title: provider.name().to_owned(),
                subtitle,
            })
            .collect()
    }
}
