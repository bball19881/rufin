use super::*;
use crate::policy::raw_item_id;
use crate::remote_json::{id, items};

impl PlexSource {
    pub(crate) async fn image_bytes(
        &self,
        image: &crate::NativeImageRef,
        size: crate::ImageSize,
    ) -> SourceResult<crate::ImageBytes> {
        let request = match size {
            crate::ImageSize::Original => {
                let base = self.connection().await.address;
                let url = base
                    .join(&image.item_id)
                    .map_err(|_| SourceError::InvalidRequest("invalid Plex image URL"))?;
                if url.origin() == base.origin() {
                    self.request(Method::GET, &image.item_id, &[]).await?
                } else {
                    self.media_client.get(url)
                }
            }
            crate::ImageSize::Thumbnail(size) => {
                self.request(
                    Method::GET,
                    "/photo/:/transcode",
                    &[
                        ("url", image.item_id.clone()),
                        ("width", size.to_string()),
                        ("height", size.to_string()),
                        ("minSize", "1".into()),
                    ],
                )
                .await?
            }
        };
        remote_http::media_bytes(
            request,
            &self.media_client,
            Duration::from_secs(60),
            HTTP,
            RESPONSE,
        )
        .await
    }
    pub(crate) async fn set_rating(&self, object: &str, rating: Option<u8>) -> SourceResult<()> {
        self.unit(
            Method::PUT,
            "/:/rate",
            &[
                ("key", raw_item_id(object).into()),
                ("identifier", "com.plexapp.plugins.library".into()),
                (
                    "rating",
                    rating.map_or_else(|| "-1".into(), |rating| rating.to_string()),
                ),
            ],
        )
        .await
    }
    fn library_uri(&self, ids: &[String]) -> String {
        format!(
            "server://{}/com.plexapp.plugins.library/library/metadata/{}",
            self.config.server_id,
            ids.iter()
                .map(|id| raw_item_id(id))
                .collect::<Vec<_>>()
                .join(",")
        )
    }
    pub async fn create_playlist(&self, name: &str, ids: &[String]) -> SourceResult<String> {
        let response: Value = remote_http::json(
            self.request(
                Method::POST,
                "/playlists",
                &[
                    ("type", "audio".into()),
                    ("smart", "0".into()),
                    ("title", name.into()),
                    ("uri", self.library_uri(ids)),
                ],
            )
            .await?,
            HTTP,
            RESPONSE,
        )
        .await?;
        items(&response["MediaContainer"]["Metadata"])
            .first()
            .and_then(|item| id(&item["ratingKey"]))
            .map(|id| plex_id("playlist", &id))
            .ok_or(SourceError::NotFound)
    }
    /// The fields a section's tracks are filtered by, as Plex lists them.
    async fn section_meta(&self, section: &str) -> SourceResult<Value> {
        let response = self
            .get(
                &format!("/library/sections/{section}/all"),
                &[
                    ("includeMeta", "1".into()),
                    ("type", "10".into()),
                    ("X-Plex-Container-Start", "0".into()),
                    ("X-Plex-Container-Size", "0".into()),
                ],
            )
            .await?;
        Ok(response["MediaContainer"]["Meta"].clone())
    }

    /// The editor's fields for `section`, with the choices of its tags, for `rules`.
    async fn smart_catalog(
        &self,
        section: &str,
        rules: impl FnOnce(
            &dyn Fn(&str) -> Option<String>,
        ) -> SourceResult<crate::smart_rules::ServerSmartRules>,
    ) -> SourceResult<(
        crate::smart_rules::ServerSmartCatalog,
        crate::smart_rules::ServerSmartRules,
    )> {
        let meta = self.section_meta(section).await?;
        let kinds = smart_rules::field_kinds(&meta);
        let kind = |field: &str| {
            kinds
                .iter()
                .find(|(key, _)| key == field)
                .map(|(_, kind)| kind.clone())
        };
        let rules = rules(&kind)?;
        let tags = smart_rules::choice_paths(&meta)
            .into_iter()
            .filter(|(field, _)| {
                kind(field).is_some_and(|kind| {
                    !matches!(kind.as_str(), "string" | "integer" | "date" | "boolean")
                })
            })
            .collect::<Vec<_>>();
        let lists = futures_util::future::join_all(tags.iter().map(|(_, path)| async move {
            let (path, query) = path.split_once('?').unwrap_or((path.as_str(), ""));
            let parameters = url::form_urlencoded::parse(query.as_bytes())
                .map(|(key, value)| (key.into_owned(), value.into_owned()))
                .collect::<Vec<_>>();
            let parameters = parameters
                .iter()
                .map(|(key, value)| (key.as_str(), value.clone()))
                .collect::<Vec<_>>();
            self.get(path, &parameters).await
        }))
        .await;
        let mut choices = Vec::new();
        for ((field, _), list) in tags.into_iter().zip(lists) {
            let list = list?;
            choices.push((
                field,
                items(&list["MediaContainer"]["Directory"])
                    .iter()
                    .filter_map(|choice| {
                        Some(crate::smart_rules::RuleChoice {
                            key: id(&choice["key"])?,
                            title: choice["title"].as_str()?.to_owned(),
                        })
                    })
                    .collect(),
            ));
        }
        Ok((smart_rules::catalog(&meta, &choices, &rules), rules))
    }

    pub async fn smart_playlist(
        &self,
        playlist: &str,
    ) -> SourceResult<Option<crate::smart_rules::ServerSmartPlaylist>> {
        let response = self
            .get(&format!("/playlists/{}", raw_item_id(playlist)), &[])
            .await?;
        let Some(item) = items(&response["MediaContainer"]["Metadata"]).first() else {
            return Err(SourceError::NotFound);
        };
        let Some(content) = item["content"].as_str().filter(|_| item::smart(item)) else {
            return Ok(None);
        };
        let section = smart_rules::section(content).ok_or(SourceError::Other(
            "Plex smart playlist names no section".into(),
        ))?;
        let (catalog, rules) = self
            .smart_catalog(&section, |kind| smart_rules::read(content, kind))
            .await?;
        Ok(Some(crate::smart_rules::ServerSmartPlaylist {
            server: crate::smart_rules::SmartServer::Plex,
            catalog,
            rules,
            editable: true,
        }))
    }

    /// A new smart playlist's editor, searching the first music section.
    pub async fn new_smart_playlist(
        &self,
    ) -> SourceResult<crate::smart_rules::ServerSmartPlaylist> {
        let sections = self.get("/library/sections", &[]).await?;
        let section = items(&sections["MediaContainer"]["Directory"])
            .iter()
            .find(|section| section["type"].as_str() == Some("artist"))
            .and_then(|section| id(&section["key"]))
            .ok_or(SourceError::Other("Plex has no music library".into()))?;
        let (catalog, rules) = self
            .smart_catalog(&section, |_| Ok(smart_rules::new_rules(&section)))
            .await?;
        Ok(crate::smart_rules::ServerSmartPlaylist {
            server: crate::smart_rules::SmartServer::Plex,
            catalog,
            rules,
            editable: true,
        })
    }

    fn search_uri(&self, rules: &crate::smart_rules::ServerSmartRules) -> SourceResult<String> {
        Ok(format!(
            "server://{}/com.plexapp.plugins.library{}",
            self.config.server_id,
            smart_rules::write(rules)?
        ))
    }

    pub async fn save_smart_rules(
        &self,
        playlist: &str,
        rules: &crate::smart_rules::ServerSmartRules,
    ) -> SourceResult<()> {
        self.unit(
            Method::PUT,
            &format!("/playlists/{}/items", raw_item_id(playlist)),
            &[("uri", self.search_uri(rules)?)],
        )
        .await
    }

    /// Makes a smart playlist on the server; its object id.
    pub async fn create_smart_playlist(
        &self,
        name: &str,
        rules: &crate::smart_rules::ServerSmartRules,
    ) -> SourceResult<String> {
        let response: Value = remote_http::json(
            self.request(
                Method::POST,
                "/playlists",
                &[
                    ("type", "audio".into()),
                    ("smart", "1".into()),
                    ("title", name.trim().into()),
                    ("uri", self.search_uri(rules)?),
                ],
            )
            .await?,
            HTTP,
            RESPONSE,
        )
        .await?;
        items(&response["MediaContainer"]["Metadata"])
            .first()
            .and_then(|item| id(&item["ratingKey"]))
            .map(|id| plex_id("playlist", &id))
            .ok_or(SourceError::NotFound)
    }

    pub async fn rename_playlist(&self, playlist: &str, name: &str) -> SourceResult<()> {
        self.unit(
            Method::PUT,
            &format!("/playlists/{}", raw_item_id(playlist)),
            &[("title", name.into())],
        )
        .await
    }
    pub async fn delete_playlist(&self, playlist: &str) -> SourceResult<()> {
        self.unit(
            Method::DELETE,
            &format!("/playlists/{}", raw_item_id(playlist)),
            &[],
        )
        .await
    }
    /// Deletes a track with its file, when the server allows media deletion.
    pub async fn delete_track(&self, track: &str) -> SourceResult<()> {
        self.unit(
            Method::DELETE,
            &format!("/library/metadata/{}", raw_item_id(track)),
            &[],
        )
        .await
    }
    pub async fn add_playlist_tracks(&self, playlist: &str, ids: &[String]) -> SourceResult<()> {
        self.unit(
            Method::PUT,
            &format!("/playlists/{}/items", raw_item_id(playlist)),
            &[("uri", self.library_uri(ids))],
        )
        .await
    }
    pub async fn remove_playlist_entries(
        &self,
        playlist: &str,
        occurrences: &[String],
    ) -> SourceResult<()> {
        for occurrence in occurrences {
            self.unit(
                Method::DELETE,
                &format!(
                    "/playlists/{}/items/{}",
                    raw_item_id(playlist),
                    raw_item_id(occurrence)
                ),
                &[],
            )
            .await?;
        }
        Ok(())
    }
    /// Moves the playlist item `occurrence` right after the item `after`, or to the start.
    pub async fn move_playlist_entry(
        &self,
        playlist: &str,
        occurrence: &str,
        after: Option<&str>,
    ) -> SourceResult<()> {
        let after = after.map_or_else(|| "0".to_owned(), |after| raw_item_id(after).to_string());
        self.unit(
            Method::PUT,
            &format!(
                "/playlists/{}/items/{}/move",
                raw_item_id(playlist),
                raw_item_id(occurrence)
            ),
            &[("after", after)],
        )
        .await
    }
    pub(crate) async fn generated_track_object_ids(
        &self,
        seed: &crate::SourceRadioSeed,
        limit: usize,
    ) -> SourceResult<Vec<String>> {
        let limit = limit.min(100);
        if limit == 0 {
            return Ok(Vec::new());
        }
        let response = match seed {
            crate::SourceRadioSeed::Track(track) => self.nearest(track, limit).await?,
            crate::SourceRadioSeed::Artist(artist) => {
                let metadata = self.metadata(artist).await?;
                let station = items(&metadata["Stations"]["Metadata"])
                    .iter()
                    .find_map(|station| station["key"].as_str());
                let Some(station) = station else {
                    return Ok(Vec::new());
                };
                return Ok(self
                    .station_candidates(station, limit)
                    .await?
                    .iter()
                    .filter_map(|item| id(&item["ratingKey"]))
                    .map(|id| plex_id("track", &id))
                    .collect());
            }
            crate::SourceRadioSeed::Album(album) => {
                self.get(
                    &format!("/library/metadata/{}/similar", raw_item_id(album)),
                    &[("limit", limit.to_string())],
                )
                .await?
            }
            // Plex has no radio of a playlist: its tracks' sonic neighbours stand for one.
            crate::SourceRadioSeed::Playlist { tracks, .. } => {
                return crate::source::merged_picks(tracks, limit, |track| async move {
                    Ok(tracks_of(&self.nearest(track, limit).await?, limit))
                })
                .await;
            }
            crate::SourceRadioSeed::Genre(_) => return Ok(Vec::new()),
        };
        Ok(tracks_of(&response, limit))
    }
    async fn nearest(&self, track: &str, limit: usize) -> SourceResult<serde_json::Value> {
        self.get(
            &format!("/library/metadata/{}/nearest", raw_item_id(track)),
            &[("limit", limit.to_string())],
        )
        .await
    }
    pub(crate) async fn acquire_collection(
        &self,
        observation: &mut library::Observation<'_>,
        collection: &crate::SourceCollection,
        header: Option<&serde_json::Value>,
        complete_membership: bool,
        cancelled: &(dyn Fn() -> bool + Send + Sync),
    ) -> SourceResult<()> {
        let source_id = observation.source_id;
        if complete_membership && !observation.is_walk() {
            observation.start_observation().await?;
        }
        let object = match collection {
            crate::SourceCollection::Album(id) | crate::SourceCollection::Artist(id) => id,
        };
        let fetched = if header.is_none() {
            match self.metadata(object).await {
                Ok(metadata) => Some(metadata),
                Err(error) => {
                    crate::source::optional_collection_error(error)?;
                    None
                }
            }
        } else {
            None
        };
        if let Some(metadata) = header.or(fetched.as_ref()) {
            for batch in item::read_items(
                source_id,
                std::iter::once((metadata, item::ItemResponse::Complete)),
            )? {
                if cancelled() {
                    return Err(crate::SourceError::Cancelled);
                }
                observation.apply_catalog(&batch, true).await?;
            }
        }
        let (object, suffix) = match collection {
            crate::SourceCollection::Album(id) => (id, "children"),
            crate::SourceCollection::Artist(id) => (id, "allLeaves"),
        };
        let mut offset = 0;
        loop {
            let response = self
                .get(
                    &format!("/library/metadata/{}/{suffix}", raw_item_id(object)),
                    &[
                        ("X-Plex-Container-Start", offset.to_string()),
                        ("X-Plex-Container-Size", "512".into()),
                    ],
                )
                .await?;
            let entries = items(&response["MediaContainer"]["Metadata"]);
            let finished = super::catalog::page_finished(&response, offset, entries.len())?;
            self.acquire_metadata_page(observation, entries, None, cancelled)
                .await?;

            offset += entries.len();
            if finished {
                break;
            }
        }
        if complete_membership && let crate::SourceCollection::Album(id) = collection {
            let mut after = None;
            loop {
                let missing = observation
                    .omitted_album_track_page(id, after.as_deref(), 100)
                    .await?;
                if missing.is_empty() {
                    break;
                }
                after = missing.last().cloned();
                let ids = missing
                    .iter()
                    .map(|id| raw_item_id(id).to_owned())
                    .collect();
                Box::pin(self.acquire_items(observation, ids, Vec::new(), cancelled)).await?;
            }
            if cancelled() {
                return Err(crate::SourceError::Cancelled);
            }
            observation.complete_album_observation(&id).await?;
        }
        Ok(())
    }
    /// A page of what the server finds for `query`, in `section` when one is given, of each
    /// kind (tracks, albums, artists) `offsets` asks for, and whether the server may hold more
    /// of it. Its search takes no offset and gives more of a kind only under a larger limit,
    /// in another order: a later page asks with the limit doubled and gives every result, of
    /// which the caller keeps the ones it has not seen; a page with none is the end.
    pub(crate) async fn live_search(
        &self,
        source_id: &str,
        query: &str,
        offsets: [Option<usize>; 3],
        section: Option<&str>,
    ) -> SourceResult<(library::CatalogBatch, [bool; 3])> {
        let page = library::SEARCH_PAGE;
        let pages = offsets.iter().flatten().max().copied().unwrap_or(0) / page;
        let limit = page << pages.min(16);
        let mut parameters = vec![
            ("query", query.into()),
            ("limit", limit.to_string()),
            ("includeCollections", "0".into()),
        ];
        parameters.extend(section.map(|section| ("sectionId", raw_item_id(section).into())));
        let response = self.get("/hubs/search", &parameters).await?;
        let mut more = [false; 3];
        let mut native = Vec::new();
        for hub in items(&response["MediaContainer"]["Hub"]) {
            let kind = match hub["type"].as_str() {
                Some("track") => 0,
                Some("album") => 1,
                Some("artist") => 2,
                _ => continue,
            };
            if offsets[kind].is_none() {
                continue;
            }
            let found = items(&hub["Metadata"]);
            more[kind] = !found.is_empty();
            native.extend(found.iter().map(|item| (item, item::ItemResponse::Summary)));
        }
        let batch = item::read_items(source_id, native)?
            .into_iter()
            .next()
            .unwrap_or_default();
        Ok((batch, more))
    }
    pub(crate) async fn browse_folder(
        &self,
        folder: Option<&str>,
        section: Option<&str>,
    ) -> SourceResult<crate::LiveFolderPage> {
        // A folder is the path Plex lists it at; a top-level one is a section.
        let path = match folder.or(section).map(raw_item_id) {
            Some(key) if key.starts_with('/') => key.to_owned(),
            Some(section) => format!("/library/sections/{section}/folder"),
            None => "/library/sections".into(),
        };
        let response = self.get(&path, &[]).await?;
        let container = &response["MediaContainer"];
        let mut page = crate::LiveFolderPage::default();
        for entry in items(&container["Directory"])
            .iter()
            .chain(items(&container["Metadata"]))
        {
            let track = entry["type"] == "track";
            let Some(raw) = id(&entry[if track { "ratingKey" } else { "key" }]) else {
                continue;
            };
            if track {
                page.tracks.push(plex_id("track", &raw));
            } else {
                page.folders.push(crate::LiveFolder {
                    object_id: plex_id("folder", &raw),
                    name: entry["title"].as_str().unwrap_or_default().into(),
                });
            }
        }
        Ok(page)
    }
}

/// The tracks of a Plex answer, by object id.
fn tracks_of(response: &serde_json::Value, limit: usize) -> Vec<String> {
    items(&response["MediaContainer"]["Metadata"])
        .iter()
        .filter(|item| item["type"] == "track")
        .filter_map(|item| id(&item["ratingKey"]))
        .take(limit)
        .map(|id| plex_id("track", &id))
        .collect()
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn artist_radio_uses_the_returned_station_metadata_key() {
        use wiremock::{
            Mock, MockServer, ResponseTemplate,
            matchers::{method, path, query_param},
        };
        let server = MockServer::start().await;
        let source = super::super::catalog::tests::source(&server);
        Mock::given(method("GET")).and(path("/library/metadata/artist")).and(query_param("includeStations","1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"MediaContainer":{"Metadata":[{"ratingKey":"artist","type":"artist","Stations":{"Metadata":[{"key":"/library/metadata/artist/station/server-selected?type=10","type":"playlist"}]}}]}}))).mount(&server).await;
        Mock::given(method("POST")).and(path("/playQueues")).and(query_param("uri","server://server/com.plexapp.plugins.library/library/metadata/artist/station/server-selected?type=10")).and(query_param("window","5"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"MediaContainer":{"Metadata":[{"ratingKey":"song","type":"track"}]}}))).expect(1).mount(&server).await;
        assert_eq!(
            source
                .generated_track_object_ids(
                    &crate::SourceRadioSeed::Artist("plex:artist:artist".into()),
                    5
                )
                .await
                .unwrap(),
            ["plex:track:song"]
        );
    }
    use wiremock::matchers::{method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};
    #[tokio::test]
    async fn playlist_radio_takes_its_tracks_sonic_neighbours_in_turn() {
        let server = MockServer::start().await;
        let source = super::super::catalog::tests::source(&server);
        for (track, near) in [("one", ["a", "b"]), ("two", ["b", "c"])] {
            let metadata = near.map(|id| serde_json::json!({"ratingKey": id, "type": "track"}));
            Mock::given(method("GET"))
                .and(path(format!("/library/metadata/{track}/nearest")))
                .respond_with(
                    ResponseTemplate::new(200).set_body_json(
                        serde_json::json!({"MediaContainer": {"Metadata": metadata}}),
                    ),
                )
                .expect(1)
                .mount(&server)
                .await;
        }
        assert_eq!(
            source
                .generated_track_object_ids(
                    &crate::SourceRadioSeed::Playlist {
                        id: Some("plex:playlist:list".into()),
                        tracks: vec!["plex:track:one".into(), "plex:track:two".into()],
                    },
                    10,
                )
                .await
                .unwrap(),
            ["plex:track:a", "plex:track:b", "plex:track:c"]
        );
    }
    #[tokio::test]
    async fn playlist_writes_address_occurrences_and_keep_track_order() {
        let server = MockServer::start().await;
        let source = super::super::catalog::tests::source(&server);
        Mock::given(method("POST"))
            .and(path("/playlists"))
            .and(query_param(
                "uri",
                "server://server/com.plexapp.plugins.library/library/metadata/one,two",
            ))
            .respond_with(ResponseTemplate::new(200).set_body_json(
                serde_json::json!({"MediaContainer":{"Metadata":[{"ratingKey":"mix"}]}}),
            ))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("PUT"))
            .and(path("/playlists/mix/items"))
            .and(query_param(
                "uri",
                "server://server/com.plexapp.plugins.library/library/metadata/one,two",
            ))
            .respond_with(ResponseTemplate::new(200))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("DELETE"))
            .and(path("/playlists/mix/items/occurrence-two"))
            .respond_with(ResponseTemplate::new(200))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("PUT"))
            .and(path("/playlists/mix/items/occurrence-three/move"))
            .and(query_param("after", "preceding"))
            .respond_with(ResponseTemplate::new(200))
            .expect(1)
            .mount(&server)
            .await;
        let tracks = vec!["plex:track:one".into(), "plex:track:two".into()];
        let playlist = source.create_playlist("Mix", &tracks).await.unwrap();
        assert_eq!(playlist, "plex:playlist:mix");
        source
            .add_playlist_tracks(&playlist, &tracks)
            .await
            .unwrap();
        source
            .remove_playlist_entries(&playlist, &["occurrence-two".into()])
            .await
            .unwrap();
        source
            .move_playlist_entry(&playlist, "occurrence-three", Some("preceding"))
            .await
            .unwrap();
    }
    #[tokio::test]
    async fn server_ratings_keep_half_star_steps_and_clear_separately() {
        let server = MockServer::start().await;
        let source = super::super::catalog::tests::source(&server);
        for rating in ["7", "-1"] {
            Mock::given(method("PUT"))
                .and(path("/:/rate"))
                .and(query_param("key", "track"))
                .and(query_param("rating", rating))
                .respond_with(ResponseTemplate::new(200))
                .expect(1)
                .mount(&server)
                .await;
        }
        source
            .set_rating("plex:track:track", Some(7))
            .await
            .unwrap();
        source.set_rating("plex:track:track", None).await.unwrap();
    }
}
