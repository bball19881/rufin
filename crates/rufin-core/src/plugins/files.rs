//! Files where a person picked for a plugin. The script names a place by `at`, the key of a
//! folder or file setting, and for a folder a `path` inside it. A picked folder is a plain
//! one on a desktop and a document tree on Android; a picked file likewise.

use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Weak};

use plugins::{Calls, FieldKind, Handed};
use serde::Deserialize;
use serde_json::{Value, json};

use super::Plugin;
use crate::string_error;

/// Where a place is.
enum Spot {
    /// A plain path: inside a picked folder, or a picked file.
    Path(PathBuf),
    /// Inside a picked document tree, by the names that lead there.
    Tree { root: String, names: Vec<String> },
    /// A picked document.
    Document(String),
}

fn documents(location: &str) -> bool {
    location.starts_with("content://")
}

/// A new file in `folder` that becomes one of a picked folder's: it is read as any file the
/// person makes there is, where a temporary file is its owner's alone.
fn fresh(folder: &Path) -> Result<tempfile::NamedTempFile, String> {
    #[cfg_attr(
        not(unix),
        expect(unused_mut, reason = "only Unix sets who may read it")
    )]
    let mut file = tempfile::Builder::new();
    #[cfg(unix)]
    file.permissions(std::os::unix::fs::PermissionsExt::from_mode(0o666));
    file.tempfile_in(folder).map_err(string_error)
}

/// How a picked folder is named to the person.
pub(super) fn shown(location: &str) -> String {
    if documents(location) {
        sources::document_label(location).unwrap_or_else(|_| location.to_owned())
    } else {
        location.to_owned()
    }
}

/// The names of a path inside a folder. It leads nowhere but down.
fn names(path: &str) -> Result<Vec<String>, String> {
    Path::new(path)
        .components()
        .map(|part| match part {
            Component::Normal(name) => name
                .to_str()
                .map(str::to_owned)
                .ok_or_else(|| "a file's name is not text".to_owned()),
            _ => Err("a path leads only into the folder".to_owned()),
        })
        .collect()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Place {
    /// The key of a folder or file setting.
    at: String,
    /// The path inside a folder; none is the folder itself. A file has none.
    #[serde(default)]
    path: String,
}

impl Plugin {
    /// Where `path` of the setting `key` is: inside the folder the person picked for it, or
    /// the file they picked.
    fn spot(&self, key: &str, path: &str) -> Result<Spot, String> {
        let kind = (self.manifest.settings.iter())
            .find(|field| field.key == key)
            .map(|field| &field.kind);
        let file = match kind {
            Some(FieldKind::Folder) => false,
            Some(FieldKind::File) => true,
            _ => {
                return Err(format!(
                    "{key} is not a folder or file setting of this plugin"
                ));
            }
        };
        let location = self
            .value(key)
            .and_then(|value| value.as_str().map(str::to_owned))
            .filter(|location| !location.is_empty())
            .ok_or(if file {
                "No file is picked yet"
            } else {
                "No folder is picked yet"
            })?;
        let names = names(path)?;
        if file && !names.is_empty() {
            return Err("a picked file has no path inside it".into());
        }
        Ok(match (documents(&location), file) {
            (true, true) => Spot::Document(location),
            (true, false) => Spot::Tree {
                root: location,
                names,
            },
            // Joining nothing would end a file's path in a separator.
            (false, _) => Spot::Path(
                names
                    .iter()
                    .fold(PathBuf::from(location), |path, name| path.join(name)),
            ),
        })
    }

    /// Whether a place is the picked folder itself, which stays.
    fn picked_folder(&self, place: &Place) -> bool {
        place.path.trim_matches('/').is_empty()
            && (self.manifest.settings.iter())
                .any(|field| field.key == place.at && matches!(field.kind, FieldKind::Folder))
    }

    /// A file of its own to hand to the document provider or take from it.
    fn scratch(&self) -> Result<tempfile::NamedTempFile, String> {
        std::fs::create_dir_all(&self.work).map_err(string_error)?;
        fresh(&self.work)
    }

    fn list(&self, place: &Place) -> Result<Value, String> {
        let listed = |name: String, folder: bool, size: Option<u64>| json!({"name": name, "folder": folder, "size": size});
        let mut entries = match self.spot(&place.at, &place.path)? {
            Spot::Path(folder) => std::fs::read_dir(folder)
                .map_err(string_error)?
                .flatten()
                .filter_map(|entry| {
                    // A link is what it leads to; one that leads nowhere is still listed.
                    let kept = std::fs::metadata(entry.path())
                        .or_else(|_| entry.metadata())
                        .ok()?;
                    Some(listed(
                        entry.file_name().to_str()?.to_owned(),
                        kept.is_dir(),
                        kept.is_file().then_some(kept.len()),
                    ))
                })
                .collect::<Vec<_>>(),
            Spot::Tree { root, names } => {
                let folder = found(&root, &names)?.ok_or("There is no such folder")?;
                let (mut entries, mut offset) = (Vec::new(), Some(0));
                while let Some(from) = offset {
                    let page = sources::list_documents(&folder.uri, from).map_err(string_error)?;
                    entries.extend(page.entries.into_iter().map(|entry| {
                        // A folder has no size, whatever its provider says of it.
                        let size = entry.size.filter(|_| !entry.directory);
                        listed(entry.name, entry.directory, size)
                    }));
                    offset = page.next;
                }
                entries
            }
            Spot::Document(_) => return Err("a file has nothing to list".into()),
        };
        entries.sort_by_cached_key(|entry| entry["name"].as_str().map(str::to_lowercase));
        Ok(Value::Array(entries))
    }

    fn read(&self, place: &Place) -> Result<Vec<u8>, String> {
        let document = match self.spot(&place.at, &place.path)? {
            Spot::Path(file) => return std::fs::read(file).map_err(string_error),
            Spot::Tree { root, names } => found(&root, &names)?.ok_or("There is no such file")?.uri,
            Spot::Document(document) => document,
        };
        let copy = self.scratch()?;
        sources::copy_document(&document, copy.path()).map_err(string_error)?;
        std::fs::read(copy.path()).map_err(string_error)
    }

    fn write(&self, place: &Place, bytes: &[u8]) -> Result<(), String> {
        if self.picked_folder(place) {
            return Err("A file is written by its name".into());
        }
        if let Spot::Path(target) = self.spot(&place.at, &place.path)? {
            let folder = target.parent().ok_or("A file is written by its name")?;
            std::fs::create_dir_all(folder).map_err(string_error)?;
            // Whole or not at all: what reads the folder never meets half a file.
            let mut file = fresh(folder)?;
            std::io::Write::write_all(&mut file, bytes).map_err(string_error)?;
            file.persist(target).map_err(string_error)?;
            return Ok(());
        }
        let mut scratch = self.scratch()?;
        std::io::Write::write_all(&mut scratch, bytes).map_err(string_error)?;
        std::io::Write::flush(&mut scratch).map_err(string_error)?;
        self.place(&place.at, &place.path, scratch.path())
    }

    fn remove(&self, place: &Place) -> Result<(), String> {
        if self.picked_folder(place) {
            return Err("The folder itself is not removed".into());
        }
        let document = match self.spot(&place.at, &place.path)? {
            Spot::Path(path) if path.is_dir() => {
                return std::fs::remove_dir_all(path).map_err(string_error);
            }
            Spot::Path(path) => return std::fs::remove_file(path).map_err(string_error),
            Spot::Tree { root, names } => found(&root, &names)?.ok_or("There is no such file")?.uri,
            Spot::Document(document) => document,
        };
        sources::delete_document(&document).map_err(string_error)
    }

    fn make_folder(&self, place: &Place) -> Result<(), String> {
        match self.spot(&place.at, &place.path)? {
            Spot::Path(folder) => std::fs::create_dir_all(folder).map_err(string_error),
            Spot::Tree { root, names } => sources::create_document_directories(&root, &names)
                .map(drop)
                .map_err(string_error),
            Spot::Document(_) => Err("a file holds no folders".into()),
        }
    }

    /// Puts the file at `source` at `path` of the setting `key`, in place of what is there.
    /// What Rufin fetches or exports for a plugin lands through this.
    pub(super) fn place(&self, key: &str, path: &str, source: &Path) -> Result<(), String> {
        match self.spot(key, path)? {
            Spot::Path(target) => {
                let folder = target.parent().ok_or("A file is written by its name")?;
                std::fs::create_dir_all(folder).map_err(string_error)?;
                // Another disk takes a copy; the same one takes the file itself.
                if std::fs::rename(source, &target).is_err() {
                    std::fs::copy(source, &target).map_err(string_error)?;
                }
                Ok(())
            }
            Spot::Tree { root, mut names } => {
                let name = names.pop().ok_or("A file is written by its name")?;
                put(&root, &names, &name, source)
            }
            Spot::Document(document) => {
                sources::save_document(&document, source, None).map_err(string_error)
            }
        }
    }

    /// A file a place names as audio to read.
    pub(super) async fn file_stream(
        &self,
        place: &Place,
    ) -> Result<audio_processing::ResolvedStream, String> {
        let document = match self.spot(&place.at, &place.path)? {
            Spot::Path(file) => {
                return url::Url::from_file_path(file)
                    .map(|address| audio_processing::ResolvedStream::new(address.as_str()))
                    .map_err(|()| "The folder has no whole path".to_owned());
            }
            Spot::Tree { root, names } => {
                tokio::task::spawn_blocking(move || found(&root, &names))
                    .await
                    .map_err(string_error)??
                    .ok_or("There is no such file")?
                    .uri
            }
            Spot::Document(document) => document,
        };
        sources::resolve_document_stream(&document)
            .await
            .map_err(string_error)
    }

    /// Where Rufin keeps a file it makes for this plugin until it is placed.
    pub(super) fn made(&self) -> Result<tempfile::NamedTempFile, String> {
        self.scratch()
    }
}

/// The document at `names` under a tree, the tree itself when there are none.
fn found(root: &str, names: &[String]) -> Result<Option<sources::DocumentEntry>, String> {
    if names.is_empty() {
        return sources::stat_document(root).map(Some).map_err(string_error);
    }
    sources::find_document(root, names).map_err(string_error)
}

/// Writes the file at `source` as `name` in the folder `names` of a tree, making the folders
/// that are missing.
fn put(root: &str, names: &[String], name: &str, source: &Path) -> Result<(), String> {
    let folder = sources::create_document_directories(root, names).map_err(string_error)?;
    match sources::find_document_child(&folder.uri, name).map_err(string_error)? {
        Some(existing) => sources::save_document(&existing.uri, source, None).map_err(string_error),
        None => sources::create_document(&folder.uri, name, "application/octet-stream", source)
            .map(drop)
            .map_err(string_error),
    }
}

/// The file calls of a plugin: `rufin.files.list`, `read`, `write`, `remove` and
/// `make_folder`, each with `{ at = <setting key>, path = <path inside a folder> }`. `read`
/// hands the file's bytes back as a string, and `write` takes them as one after the place.
pub(super) fn add(calls: &mut Calls, plugin: &Arc<Plugin>) {
    fn at<T: Send + 'static>(
        plugin: Weak<Plugin>,
        argument: Value,
        work: impl FnOnce(&Plugin, &Place) -> Result<T, String> + Send + 'static,
    ) -> impl std::future::Future<Output = Result<T, String>> + Send + 'static {
        let plugin = plugin.upgrade();
        async move {
            let plugin = plugin.ok_or("The plugin is gone")?;
            let place: Place = serde_json::from_value(argument).map_err(string_error)?;
            // Disks and document providers are waited for off the runtime's own threads.
            tokio::task::spawn_blocking(move || work(&plugin, &place))
                .await
                .map_err(string_error)?
        }
    }
    let weak = Arc::downgrade(plugin);
    let plugin = weak.clone();
    calls.add("files", "list", move |argument| {
        at(plugin.clone(), argument, |plugin, place| plugin.list(place))
    });
    let plugin = weak.clone();
    calls.add_bytes("files", "read", move |argument, _| {
        let read = at(plugin.clone(), argument, |plugin, place| plugin.read(place));
        async move { read.await.map(Handed::Bytes) }
    });
    let plugin = weak.clone();
    calls.add_bytes("files", "write", move |argument, bytes| {
        let written = at(plugin.clone(), argument, move |plugin, place| {
            plugin.write(place, &bytes.ok_or("Nothing was given to write")?)
        });
        async move { written.await.map(|()| Handed::Value(Value::Null)) }
    });
    let plugin = weak.clone();
    calls.add("files", "remove", move |argument| {
        let removed = at(plugin.clone(), argument, |plugin, place| {
            plugin.remove(place)
        });
        async move { removed.await.map(|()| Value::Null) }
    });
    let plugin = weak;
    calls.add("files", "make_folder", move |argument| {
        let made = at(plugin.clone(), argument, |plugin, place| {
            plugin.make_folder(place)
        });
        async move { made.await.map(|()| Value::Null) }
    });
}
