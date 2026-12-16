//! An LRC copy of a downloaded track's lyrics next to the download, while the setting is on and
//! the download sits in a folder a person chose. The Store keeps the lyrics: the copy follows
//! each change of them, and leaves with the download's files.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use library::{Catalog, DownloadFile, Scope};
use tokio::sync::broadcast::error::RecvError;
use tracing::warn;

use super::storage::{DownloadAudio, document_folders};
use super::track_download::{completed_download_paths, source_directory};
use crate::settings::{SettingsFile, StoredSettings};

const EXTENSION: &str = "lrc";

#[derive(Clone, Copy, PartialEq)]
struct Choice {
    enabled: bool,
    prefer_source: bool,
}

impl Choice {
    fn of(settings: &StoredSettings) -> Self {
        Self {
            enabled: settings.ui.application.copy_lyrics_to_downloads,
            prefer_source: settings.ui.lyrics.preferences.prefer_server_lyrics,
        }
    }
}

pub(super) async fn run(root: Arc<PathBuf>, catalog: Catalog, settings: SettingsFile) {
    let mut changes = catalog.changes();
    let mut committed = settings.changes();
    let mut choice = Choice::of(&committed.borrow_and_update());
    loop {
        tokio::select! {
            change = changes.recv() => match change {
                Ok(change) if choice.enabled => {
                    let mut uris = Vec::new();
                    for scope in &change.scopes {
                        match scope {
                            Scope::Lyrics { uri, .. } => uris.push(uri.clone()),
                            Scope::Downloads { tracks } => uris.extend(
                                tracks
                                    .iter()
                                    .filter(|track| track.downloaded)
                                    .map(|track| track.uri.clone()),
                            ),
                            _ => {}
                        }
                    }
                    uris.sort_unstable();
                    uris.dedup();
                    for uri in uris {
                        match catalog.download_file(&uri).await {
                            Ok(Some(file)) => follow(&root, &catalog, &file, choice).await,
                            Ok(None) => {}
                            Err(error) => warn!(%error, %uri, "could not read a download"),
                        }
                    }
                }
                Ok(_) => {}
                Err(RecvError::Lagged(_)) if choice.enabled => {
                    follow_all(&root, &catalog, choice).await;
                }
                Err(RecvError::Lagged(_)) => {}
                Err(RecvError::Closed) => break,
            },
            Ok(()) = committed.changed() => {
                let current = Choice::of(&committed.borrow_and_update());
                let previous = std::mem::replace(&mut choice, current);
                if current != previous && (current.enabled || previous.enabled) {
                    follow_all(&root, &catalog, current).await;
                }
            }
        }
    }
}

async fn follow_all(root: &Path, catalog: &Catalog, choice: Choice) {
    let mut after = String::new();
    loop {
        let page = match catalog.downloads_page(&after).await {
            Ok(page) => page,
            Err(error) => {
                warn!(%error, "could not read downloads");
                return;
            }
        };
        let Some(last) = page.last() else {
            return;
        };
        after = last.media_uri.clone();
        for file in &page {
            follow(root, catalog, file, choice).await;
        }
    }
}

/// Writes the copy of a download's lyrics, or removes it when there are none to copy.
async fn follow(root: &Path, catalog: &Catalog, file: &DownloadFile, choice: Choice) {
    if file.owners == library::STREAM_CACHE_OWNERS {
        return;
    }
    let Ok(paths) = completed_download_paths(root, file) else {
        return;
    };
    // Rufin's own folder keeps a source's downloads under that source's hashed folder, in its
    // data folder as the lyrics are; a profile copied from another place names it there.
    let source = file.source_id.as_deref().map(sources::SourceId::new);
    let own = source_directory(Path::new(""), source.as_ref());
    if let DownloadAudio::Native { path, .. } = &paths.audio
        && path
            .ancestors()
            .any(|folder| folder.file_name() == own.file_name())
    {
        return;
    }
    // A copy goes only next to a file that is there.
    if !matches!(paths.audio.inspect().await, Ok(Some(_))) {
        return;
    }
    let text = if choice.enabled {
        lyrics_text(catalog, &file.media_uri, choice.prefer_source).await
    } else {
        None
    };
    let result = match &text {
        Some(text) => write(root, &paths.audio, text).await,
        None => remove(&paths.audio).await,
    };
    if let Err(error) = result {
        warn!(%error, uri = %file.media_uri, "could not keep the lyrics file of a download");
    }
    // A download removed meanwhile leaves no copy behind.
    if text.is_some()
        && !matches!(catalog.download_file(&file.media_uri).await, Ok(Some(now)) if now.path == file.path)
        && let Err(error) = remove(&paths.audio).await
    {
        warn!(%error, uri = %file.media_uri, "could not remove the lyrics file of a download");
    }
}

/// The LRC text of the lyrics the track shows; None for none or an instrumental.
async fn lyrics_text(catalog: &Catalog, uri: &str, prefer_source: bool) -> Option<String> {
    let rows = match catalog.preferred_lyrics(uri, prefer_source).await {
        Ok(rows) => rows,
        Err(error) => {
            warn!(%error, %uri, "could not read lyrics");
            return None;
        }
    };
    for row in rows {
        let Some(bundle) = ::lyrics::LyricsBundle::from_cache_payload(&row.lyrics)
            .and_then(::lyrics::lyrics_with_displayable_content)
        else {
            continue;
        };
        if bundle.is_instrumental() {
            return None;
        }
        return bundle
            .documents()
            .first()
            .map(|document| ::lyrics::lyrics_to_lrc_text(document, 0));
    }
    None
}

fn copy_name(file_name: &str) -> String {
    Path::new(file_name)
        .with_extension(EXTENSION)
        .to_string_lossy()
        .into_owned()
}

async fn write(root: &Path, audio: &DownloadAudio, text: &str) -> Result<(), String> {
    match audio {
        DownloadAudio::Native { path, .. } => {
            let copy = path.with_extension(EXTENSION);
            if tokio::fs::read_to_string(&copy)
                .await
                .is_ok_and(|kept| kept == text)
            {
                return Ok(());
            }
            tokio::fs::write(&copy, text)
                .await
                .map_err(|error| format!("could not write {}: {error}", copy.display()))
        }
        DownloadAudio::Document {
            root: tree,
            relative,
            ..
        } => {
            let Some((file_name, folders)) = relative.split_last() else {
                return Ok(());
            };
            let (tree, folders, name) = (tree.clone(), folders.to_vec(), copy_name(file_name));
            let staged = root.join("lyrics-copy.part");
            let text = text.to_owned();
            tokio::task::spawn_blocking(move || {
                std::fs::create_dir_all(staged.parent().unwrap_or(&staged))
                    .and_then(|()| std::fs::write(&staged, text))
                    .map_err(|error| error.to_string())?;
                let result = (|| {
                    let _folders = document_folders();
                    let parent = sources::create_document_directories(&tree, &folders)?.uri;
                    match sources::find_document_child(&parent, &name)? {
                        Some(entry) => sources::save_document(&entry.uri, &staged, None),
                        None => {
                            sources::create_document(
                                &parent,
                                &name,
                                "application/octet-stream",
                                &staged,
                            )?;
                            Ok(())
                        }
                    }
                })();
                let _ = std::fs::remove_file(&staged);
                result.map_err(|error| error.to_string())
            })
            .await
            .map_err(|error| error.to_string())?
        }
    }
}

/// Removes the copy next to a download's file, if there is one.
pub(super) async fn remove(audio: &DownloadAudio) -> Result<(), String> {
    match audio {
        DownloadAudio::Native { path, .. } => {
            let copy = path.with_extension(EXTENSION);
            match tokio::fs::remove_file(&copy).await {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                    Err(format!("could not remove {}: {error}", copy.display()))
                }
                _ => Ok(()),
            }
        }
        DownloadAudio::Document {
            root: tree,
            relative,
            ..
        } => {
            let Some((file_name, folders)) = relative.split_last() else {
                return Ok(());
            };
            let (tree, folders, name) = (tree.clone(), folders.to_vec(), copy_name(file_name));
            tokio::task::spawn_blocking(move || {
                let mut path = folders;
                path.push(name);
                match sources::find_document(&tree, &path)? {
                    Some(entry) => sources::delete_document(&entry.uri),
                    None => Ok(()),
                }
            })
            .await
            .map_err(|error| error.to_string())?
            .map_err(|error: sources::SourceError| error.to_string())
        }
    }
}
