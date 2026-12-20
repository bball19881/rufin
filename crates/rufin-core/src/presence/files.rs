//! Now playing files: what plays, kept in files of a folder the person picks, for streaming
//! software such as OBS to show. Each text file holds the words its template makes of the
//! track; the cover is a PNG. They are written again as the track changes and emptied when
//! nothing plays; a pause keeps them.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use parking_lot::Mutex;
use playback::{PlaybackProjection, TransportStatus, TransportView};
use serde::{Deserialize, Serialize};
use tracing::warn;

use crate::artwork::{self, CoverFormat};

/// The cover's size in the folder, in pixels on its longer side.
const COVER_SIZE: u32 = 512;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct Settings {
    pub enabled: bool,
    /// The folder the files are written in; empty until one is picked.
    pub folder: String,
    pub texts: Vec<TextFile>,
    pub cover: bool,
    pub cover_name: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: false,
            folder: String::new(),
            texts: vec![
                TextFile::new("artist.txt", "{artist}"),
                TextFile::new("title.txt", "{title}"),
            ],
            cover: true,
            cover_name: "cover.png".into(),
        }
    }
}

/// A text file: its name in the folder and the template of what it holds.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct TextFile {
    pub name: String,
    pub template: String,
}

impl TextFile {
    fn new(name: &str, template: &str) -> Self {
        Self {
            name: name.into(),
            template: template.into(),
        }
    }
}

/// What a template can name, each as `{key}`, with what the page calls it.
pub const FIELDS: [(&str, &str); 7] = [
    ("title", localization::msgid("Title")),
    ("artist", localization::msgid("Artist")),
    ("album", localization::msgid("Album")),
    ("album_artist", localization::msgid("Album artist")),
    ("year", localization::msgid("Year")),
    ("track_number", localization::msgid("Track number")),
    ("duration", localization::msgid("Duration")),
];

/// The words `template` makes of what plays: each `{field}` of [`FIELDS`] becomes the track's,
/// empty where the track has none; anything else stays as written. A radio station's song
/// names the station as its album.
pub fn render(template: &str, transport: Option<&TransportView>) -> String {
    let Some((transport, metadata)) = transport
        .and_then(|transport| Some((transport, &transport.current.as_ref()?.row.track.metadata)))
    else {
        return String::new();
    };
    let duration_millis = match transport.duration_millis {
        0 => metadata.duration_millis.max(0) as u64,
        millis => millis,
    };
    let mut text = template.to_string();
    for (field, _) in FIELDS {
        let value = match field {
            "title" => metadata.title.clone(),
            "artist" => metadata.artist.clone(),
            "album" => metadata.album.clone(),
            "album_artist" => metadata
                .album_display_artist
                .clone()
                .filter(|artist| !artist.trim().is_empty())
                .unwrap_or_else(|| metadata.artist.clone()),
            "year" => metadata
                .year
                .map(|year| year.to_string())
                .unwrap_or_default(),
            "track_number" => (metadata.track_number > 0)
                .then(|| metadata.track_number.to_string())
                .unwrap_or_default(),
            "duration" => (duration_millis > 0)
                .then(|| {
                    crate::settings::presentation::format_duration((duration_millis / 1000) as u32)
                })
                .unwrap_or_default(),
            _ => unreachable!("every field is named"),
        };
        text = text.replace(&format!("{{{field}}}"), &value);
    }
    text
}

/// What plays as the files show it: the track while it plays or pauses, else none.
fn shown(projection: Option<&PlaybackProjection>) -> Option<TransportView> {
    let transport = projection?.reporting_transport();
    let showing = matches!(
        transport.state,
        TransportStatus::Playing
            | TransportStatus::Buffering
            | TransportStatus::Paused
            | TransportStatus::Resolving
    );
    (showing && transport.current.is_some()).then_some(transport)
}

/// A file's place in the folder: its name alone, so a name never leads out of it.
fn place(folder: &str, name: &str) -> Option<PathBuf> {
    let name = Path::new(name.trim()).file_name()?;
    (!folder.trim().is_empty()).then(|| Path::new(folder.trim()).join(name))
}

/// What was asked to be written last, so an update that changes nothing in the files writes
/// nothing.
#[derive(Default)]
struct Shown {
    settings: Option<Settings>,
    texts: Vec<(PathBuf, String)>,
    /// The cover's place and the picture it holds.
    cover: Option<(PathBuf, Option<Vec<u8>>)>,
}

/// A change to a file, done in the order asked.
enum Job {
    Write(PathBuf, Vec<u8>),
    Remove(PathBuf),
}

pub(super) struct Writer {
    artwork: artwork::Artwork,
    runtime: tokio::runtime::Handle,
    shown: Mutex<Shown>,
    jobs: tokio::sync::mpsc::UnboundedSender<Job>,
    /// Counts cover lookups: a cover found after a newer one was asked for is not written.
    covers: Arc<std::sync::atomic::AtomicU64>,
}

impl Writer {
    pub(super) fn new(artwork: artwork::Artwork, runtime: &tokio::runtime::Handle) -> Self {
        let (jobs, mut queue) = tokio::sync::mpsc::unbounded_channel();
        runtime.spawn(async move {
            while let Some(job) = queue.recv().await {
                let _ = tokio::task::spawn_blocking(move || {
                    let (path, result) = match job {
                        Job::Write(path, bytes) => {
                            let result = write(&path, &bytes);
                            (path, result)
                        }
                        Job::Remove(path) => {
                            let result = remove(&path);
                            (path, result)
                        }
                    };
                    if let Err(error) = result {
                        warn!(%error, path = %path.display(), "could not write a now playing file");
                    }
                })
                .await;
            }
        });
        Self {
            artwork,
            runtime: runtime.clone(),
            shown: Mutex::default(),
            jobs,
            covers: Arc::default(),
        }
    }

    /// Brings the files up to date with what plays and the settings.
    pub(super) fn show(
        &self,
        settings: &Settings,
        external: artwork::ExternalPolicy,
        projection: Option<&PlaybackProjection>,
    ) {
        let transport = shown(projection);
        let mut shown = self.shown.lock();
        if shown.settings.as_ref() != Some(settings) {
            *shown = Shown {
                settings: Some(settings.clone()),
                ..Shown::default()
            };
        }
        for text in &settings.texts {
            let Some(path) = place(&settings.folder, &text.name) else {
                continue;
            };
            let words = render(&text.template, transport.as_ref());
            if shown
                .texts
                .iter()
                .any(|(held, words_held)| held == &path && words_held == &words)
            {
                continue;
            }
            shown.texts.retain(|(held, _)| held != &path);
            shown.texts.push((path.clone(), words.clone()));
            let _ = self.jobs.send(Job::Write(path, words.into_bytes()));
        }
        let Some(path) = settings
            .cover
            .then(|| place(&settings.folder, &settings.cover_name))
            .flatten()
        else {
            return;
        };
        let binding = transport
            .as_ref()
            .and_then(|transport| transport.current.as_ref())
            .and_then(|media| media.row.track.artwork_binding.clone());
        if shown
            .cover
            .as_ref()
            .is_some_and(|(held, binding_held)| held == &path && binding_held == &binding)
        {
            return;
        }
        shown.cover = Some((path.clone(), binding.clone()));
        let lookup = self
            .covers
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
            + 1;
        let Some(binding) = binding else {
            let _ = self.jobs.send(Job::Remove(path));
            return;
        };
        let (artwork, jobs, covers) = (
            self.artwork.clone(),
            self.jobs.clone(),
            Arc::clone(&self.covers),
        );
        self.runtime.spawn(async move {
            let image =
                artwork::cover_image(&artwork, external, &binding, COVER_SIZE, CoverFormat::Png)
                    .await
                    .unwrap_or_else(|error| {
                        warn!(%error, "could not read the cover for now playing files");
                        None
                    });
            if covers.load(std::sync::atomic::Ordering::SeqCst) != lookup {
                return;
            }
            let _ = jobs.send(match image {
                Some(image) => Job::Write(path, image),
                None => Job::Remove(path),
            });
        });
    }
}

/// Writes a file whole, so what reads it never meets half of one.
fn write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let folder = path.parent().ok_or(std::io::ErrorKind::InvalidInput)?;
    std::fs::create_dir_all(folder)?;
    #[cfg_attr(
        not(unix),
        expect(unused_mut, reason = "only Unix sets who may read it")
    )]
    let mut builder = tempfile::Builder::new();
    // Readable as any file the person makes there, not only by Rufin.
    #[cfg(unix)]
    builder.permissions(std::os::unix::fs::PermissionsExt::from_mode(0o666));
    let mut file = builder.tempfile_in(folder)?;
    std::io::Write::write_all(&mut file, bytes)?;
    file.persist(path).map_err(|error| error.error)?;
    Ok(())
}

fn remove(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_template_names_the_track_and_keeps_other_words() {
        let view =
            crate::presence::discord::tests::test_view(1, "Album", TransportStatus::Playing, 0);
        let mut transport = view.transport;
        transport.duration_millis = 125_000;
        assert_eq!(
            render(
                "{artist} · {title} ({year}, {duration}) {mood}",
                Some(&transport)
            ),
            "Artist · Track (2026, 2:05) {mood}"
        );
        assert_eq!(
            render("{album_artist}: {album} #{track_number}", Some(&transport)),
            "Album Artist: Album #1"
        );
        assert_eq!(render("{title}", None), "");
    }

    #[test]
    fn a_name_stays_in_the_folder() {
        assert_eq!(
            place("/tmp/overlay", "../../etc/passwd"),
            Some(PathBuf::from("/tmp/overlay/passwd"))
        );
        assert_eq!(place("", "title.txt"), None);
        assert_eq!(place("/tmp/overlay", ".."), None);
    }
}
