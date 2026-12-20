//! Audio Rufin encodes for a plugin into a folder the person picked: a track of the library,
//! an address, or a file of a picked folder, in the format and at the rate the plugin names.

use std::sync::Arc;

use audio_processing::{ResolvedStream, TranscodeOptions};
use library::{AudioChannels, AudioCodec, AudioEncoding};
use plugins::Calls;
use serde::Deserialize;
use serde_json::{Value, json};

use super::Plugin;
use super::files::Place;
use super::requests::Requests;
use crate::string_error;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Export {
    /// What is encoded, one of: a track of the library by its id,
    #[serde(default)]
    track: Option<String>,
    /// an address the plugin may reach,
    #[serde(default)]
    url: Option<String>,
    /// or a file the person picked, or one in a folder they picked: `{ at, path }`.
    #[serde(default)]
    file: Option<Place>,
    /// Where it lands: the key of a folder setting and the file inside it, or the key of a
    /// file setting alone.
    at: String,
    #[serde(default)]
    path: String,
    /// opus, aac, mp3, vorbis or flac.
    format: AudioCodec,
    /// In kbit/s; FLAC has none.
    #[serde(default)]
    bitrate: Option<u32>,
    /// Every stretch of the file takes the same rate.
    #[serde(default)]
    constant: bool,
    /// The highest sample rate of the file, in Hz.
    #[serde(default)]
    sample_rate: Option<u32>,
    /// Folds more channels than two down to stereo.
    #[serde(default)]
    stereo: bool,
    /// What the file says of itself: title, artist, album, album_artist, track, disc, year and
    /// genre. A track of the library brings its own, and each one named here stands in place
    /// of the track's.
    #[serde(default)]
    tags: sources::ExportTags,
}

/// What is encoded, with what the library knows of it.
struct Input {
    stream: ResolvedStream,
    tags: sources::ExportTags,
    cover: Option<Vec<u8>>,
}

impl Plugin {
    /// A track of the library: the audio its source has, its tags and its cover.
    async fn track(&self, track: &str) -> Result<Input, String> {
        self.may(self.manifest.access.library, "your library")?;
        let library = self.opened()?;
        let catalog = &library.shared.catalog;
        let playable = catalog
            .playable_by_uri(track)
            .await
            .map_err(string_error)?
            .ok_or("There is no such track")?;
        let source = playable
            .source_id
            .as_ref()
            .ok_or("The track belongs to no source")?;
        let resolved = library
            .client(source)?
            .resolve_download(&playable, sources::AudioQuality::Original)
            .await
            .map_err(string_error)?;
        let (sources::ResolvedDownload::Ready { stream, .. }
        | sources::ResolvedDownload::Encode { stream, .. }) = resolved;
        let view = catalog
            .tracks_by_uris(&[track.to_owned()], &library::ReadCancellation::new())
            .await
            .map_err(string_error)?
            .pop()
            .ok_or("There is no such track")?;
        let cover = match &view.artwork_binding {
            Some(binding) => {
                let request = artwork::ArtworkRequest::original(
                    artwork::ArtworkBinding::opaque(binding),
                    512,
                )
                .with_external(library.shared.settings.load().ui.artwork_policy());
                // A track without a cover that can be read is exported without one.
                library
                    .shared
                    .artwork
                    .image_bytes(request)
                    .await
                    .ok()
                    .flatten()
            }
            None => None,
        };
        let known = view.metadata;
        let text = |text: String| Some(text).filter(|text| !text.is_empty());
        let number = |number: i64| u32::try_from(number).ok().filter(|number| *number > 0);
        Ok(Input {
            stream,
            cover,
            tags: sources::ExportTags {
                title: text(known.title),
                artist: text(known.artist),
                album: text(known.album),
                album_artist: known.album_display_artist.and_then(text),
                track: number(known.track_number),
                disc: number(known.disc_number),
                year: known.year.and_then(number),
                genre: text(
                    known
                        .genres
                        .iter()
                        .map(|genre| genre.name.as_str())
                        .collect::<Vec<_>>()
                        .join("; "),
                ),
            },
        })
    }

    async fn export(
        self: &Arc<Self>,
        requests: &Requests,
        argument: Value,
    ) -> Result<Value, String> {
        let export: Export = serde_json::from_value(argument).map_err(string_error)?;
        let unknown = |stream| Input {
            stream,
            tags: sources::ExportTags::default(),
            cover: None,
        };
        let input = match (&export.track, &export.url, &export.file) {
            (Some(track), None, None) => self.track(track).await?,
            (None, Some(address), None) => {
                requests.allowed(&url::Url::parse(address).map_err(string_error)?)?;
                let proxy = requests.proxy().await?;
                unknown(
                    (ResolvedStream::new(address.as_str()))
                        .with_proxy(proxy.url())
                        .with_resource(proxy),
                )
            }
            (None, None, Some(file)) => unknown(self.file_stream(file).await?),
            _ => return Err("An export names one of track, url and file".into()),
        };
        let (stream, cover) = (input.stream, input.cover);
        let tags = input.tags.with(export.tags);
        let options = TranscodeOptions {
            constant_bitrate: export.constant,
            max_sample_rate: export.sample_rate,
            ..TranscodeOptions::from(AudioEncoding {
                codec: export.format,
                bitrate_kbps: export.bitrate.filter(|_| export.format != AudioCodec::Flac),
                channels: if export.stereo {
                    AudioChannels::Stereo
                } else {
                    AudioChannels::Preserve
                },
            })
        };
        let plugin = Arc::clone(self);
        tokio::task::spawn_blocking(move || {
            let made = plugin.made()?;
            audio_processing::transcode_audio(&stream, options, made.path(), || false)
                .map_err(string_error)?;
            sources::tag_export(made.path(), &tags, cover.as_deref())?;
            let size = made.as_file().metadata().map_err(string_error)?.len();
            plugin.place(&export.at, &export.path, made.path())?;
            Ok(json!({ "size": size }))
        })
        .await
        .map_err(string_error)?
    }
}

/// `rufin.audio.export`, which answers with the size of the file it wrote.
pub(super) fn add(calls: &mut Calls, plugin: &Arc<Plugin>, requests: &Arc<Requests>) {
    let (plugin, requests) = (Arc::downgrade(plugin), Arc::clone(requests));
    calls.add("audio", "export", move |argument| {
        let (plugin, requests) = (plugin.upgrade(), Arc::clone(&requests));
        async move {
            let plugin = plugin.ok_or("The plugin is gone")?;
            plugin.export(&requests, argument).await
        }
    });
}
