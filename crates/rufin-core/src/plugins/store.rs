//! Where plugins come from: the sources, what each offers, and installing from them.
//!
//! A source is a catalog: one file that lists plugins, each with the text of its manifest, the
//! address its files are at and the checksum of every file it has. Rufin's plugin repository
//! serves those files itself, beside its catalog, copied from the author's repository at the
//! commit that was listed. A folder on this device is a source too, read as it is, for whoever
//! writes a plugin.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use localization::{tr, tr_with};
use plugins::{Glance, Manifest};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tracing::debug;

use crate::string_error;

/// The one source Rufin knows by itself: the plugins repository of its organization.
pub(crate) const REPOSITORY: &str = "rufin";

/// Where its catalog is read from.
pub(crate) const REPOSITORY_CATALOG: &str = "https://rufin-app.github.io/rufin-plugins/index.json";

/// Where its entries are edited: one file each, `plugins/<id>.toml`.
pub(crate) const REPOSITORY_ENTRIES: &str = "https://github.com/rufin-app/rufin-plugins";

/// A source the person added, by the address of its catalog or the path of its folder.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct AddedSource {
    pub address: String,
    pub on: bool,
}

/// The catalog file of a source.
#[derive(Deserialize)]
struct Catalog {
    plugins: Vec<Listed>,
}

#[derive(Deserialize)]
struct Listed {
    /// The address of the folder its files are in, ending in a slash: whole, or from the
    /// catalog's own address.
    base: String,
    /// The text of its `plugin.toml`.
    manifest: String,
    /// Every file of the plugin, `plugin.toml` among them.
    files: Vec<ListedFile>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
pub(crate) struct ListedFile {
    /// Its path inside the plugin's folder.
    pub name: String,
    pub sha256: String,
    pub size: u64,
}

/// Where a plugin's files are.
#[derive(Clone, Debug)]
enum Place {
    /// The address of its folder, ending in a slash.
    Web(url::Url),
    Folder(PathBuf),
}

/// A plugin a source offers.
#[derive(Clone, Debug)]
pub(crate) struct Offer {
    pub manifest: Manifest,
    pub files: Vec<ListedFile>,
    place: Place,
}

/// The commit a git checkout that holds `folder` has checked out, read from its files: no git
/// program is needed.
pub(crate) fn checked_out(folder: &Path) -> Result<String, String> {
    let not_git = || tr("Its folder is not in a git repository");
    let checkout = folder
        .ancestors()
        .find(|above| above.join(".git").exists())
        .ok_or_else(not_git)?;
    let dot_git = checkout.join(".git");
    // A worktree's .git is a file naming its own folder of git's files.
    let git = if dot_git.is_file() {
        let named = std::fs::read_to_string(&dot_git).map_err(string_error)?;
        let named = named
            .trim()
            .strip_prefix("gitdir:")
            .ok_or_else(not_git)?
            .trim();
        checkout.join(named)
    } else {
        dot_git
    };
    // The refs a worktree shares are in the repository's own folder.
    let common = std::fs::read_to_string(git.join("commondir"))
        .map(|common| git.join(common.trim()))
        .unwrap_or_else(|_| git.clone());
    let head = std::fs::read_to_string(git.join("HEAD")).map_err(string_error)?;
    let head = head.trim();
    let Some(named) = head.strip_prefix("ref:").map(str::trim) else {
        return Ok(head.to_owned());
    };
    for folder in [&git, &common] {
        if let Ok(commit) = std::fs::read_to_string(folder.join(named)) {
            return Ok(commit.trim().to_owned());
        }
    }
    let packed = std::fs::read_to_string(common.join("packed-refs")).unwrap_or_default();
    packed
        .lines()
        .find_map(|line| {
            let (commit, name) = line.split_once(' ')?;
            (name == named).then(|| commit.to_owned())
        })
        .ok_or_else(|| tr("Its git repository has no commit yet"))
}

/// What a source offers when it was read: the plugins this Rufin can install, and the ones
/// written for a newer Rufin, which lists show without letting them be installed.
#[derive(Clone, Debug, Default)]
pub(crate) struct Read {
    pub offers: Vec<Offer>,
    pub newer: Vec<Glance>,
}

impl Read {
    /// Whether it lists `id` at all, for this Rufin or a newer one.
    pub fn lists(&self, id: &str) -> bool {
        self.offers
            .iter()
            .any(|offer| offer.manifest.id.as_str() == id)
            || self.newer.iter().any(|glance| glance.id.as_str() == id)
    }
}

/// A listed plugin's manifest as this Rufin reads it.
enum Listing {
    Ready(Box<Manifest>),
    Newer(Box<Glance>),
}

pub(crate) fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent(concat!("Rufin/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(10))
        .build()
        .map_err(string_error)
}

pub(crate) fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// A path made of plain names only: it stays inside the folder it is joined to.
fn plain(path: &str) -> bool {
    !path.is_empty()
        && !path.contains('\\')
        && Path::new(path)
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
}

/// A version as numbers, for telling the newer of two: `1.10.0` is after `1.9`.
pub(crate) fn version_key(version: &str) -> Vec<u64> {
    version
        .split('.')
        .map(|part| {
            part.chars()
                .take_while(char::is_ascii_digit)
                .collect::<String>()
                .parse()
                .unwrap_or(0)
        })
        .collect()
}

/// Whether an address names a folder of this device rather than a catalog on the web.
pub(crate) fn is_folder(address: &str) -> bool {
    !address.contains("://")
}

/// What the source at `address` offers: the address of a catalog, or the path of a folder of
/// plugins. One plugin that cannot be read is left out; the others are still offered.
pub(crate) async fn offers(client: &reqwest::Client, address: &str) -> Result<Read, String> {
    if is_folder(address) {
        let folder = PathBuf::from(address);
        return tokio::task::spawn_blocking(move || folder_offers(&folder))
            .await
            .map_err(string_error)?;
    }
    let catalog_url = url::Url::parse(address).map_err(string_error)?;
    if !matches!(catalog_url.scheme(), "http" | "https") {
        return Err("A source is a web address or a folder".into());
    }
    let bytes = get(client, catalog_url.clone()).await?;
    let catalog: Catalog = serde_json::from_slice(&bytes)
        .map_err(|error| format!("The catalog does not read: {error}"))?;
    let mut read = Read::default();
    for listed in catalog.plugins {
        let mut offer = || -> Result<(), String> {
            let place = catalog_url.join(&listed.base).map_err(string_error)?;
            if !matches!(place.scheme(), "http" | "https") || !place.path().ends_with('/') {
                return Err("its files are not at a web address of a folder".into());
            }
            read.add(
                checked(&listed.manifest, &listed.files)?,
                &listed.files,
                Place::Web(place),
            );
            Ok(())
        };
        if let Err(error) = offer() {
            debug!(base=%listed.base, %error, "a listed plugin is left out");
        }
    }
    Ok(read)
}

impl Read {
    fn add(&mut self, listing: Listing, files: &[ListedFile], place: Place) {
        match listing {
            Listing::Ready(manifest) => self.offers.push(Offer {
                manifest: *manifest,
                files: files.to_vec(),
                place,
            }),
            Listing::Newer(glance) => self.newer.push(*glance),
        }
    }
}

/// The manifest of a listed plugin, which must be the `plugin.toml` its files name.
fn checked(manifest: &str, files: &[ListedFile]) -> Result<Listing, String> {
    let named = |name: &str| files.iter().find(|file| file.name == name);
    let listed = named("plugin.toml").ok_or("it lists no plugin.toml")?;
    if listed.sha256 != sha256(manifest.as_bytes()) {
        return Err("its manifest is not the plugin.toml it lists".into());
    }
    named("main.luau").ok_or("it lists no main.luau")?;
    if files.iter().any(|file| !plain(&file.name)) {
        return Err("one of its files is not a plain path".into());
    }
    match Manifest::parse(manifest) {
        Ok(manifest) => Ok(Listing::Ready(Box::new(manifest))),
        Err(plugins::Error::NeedsNewerRufin { .. }) => Glance::parse(manifest)
            .map(|glance| Listing::Newer(Box::new(glance)))
            .map_err(string_error),
        Err(error) => Err(error.to_string()),
    }
}

/// The folders that hold a plugin, each with a `plugin.toml`: `folder` itself, as a plugin's
/// own repository is, or the folders under it, kept as their writer likes.
fn plugin_folders(folder: &Path, found: &mut Vec<PathBuf>) -> std::io::Result<()> {
    if folder.join("plugin.toml").is_file() {
        found.push(folder.to_owned());
        return Ok(());
    }
    for entry in std::fs::read_dir(folder)?.flatten() {
        if entry.path().is_dir() && !entry.file_name().to_string_lossy().starts_with('.') {
            plugin_folders(&entry.path(), found)?;
        }
    }
    Ok(())
}

/// The folder of the plugin `id` in a folder source, found by the id its `plugin.toml` names.
pub(crate) fn plugin_folder(source: &Path, id: &str) -> Option<PathBuf> {
    let mut folders = Vec::new();
    plugin_folders(source, &mut folders).ok()?;
    folders.into_iter().find(|folder| {
        std::fs::read_to_string(folder.join("plugin.toml"))
            .ok()
            .and_then(|text| Glance::parse(&text).ok())
            .is_some_and(|glance| glance.id.as_str() == id)
    })
}

fn folder_offers(folder: &Path) -> Result<Read, String> {
    let mut folders = Vec::new();
    plugin_folders(folder, &mut folders)
        .map_err(|error| format!("{}: {error}", folder.display()))?;
    folders.sort();
    let mut read = Read::default();
    for folder in folders {
        let mut offer = || -> Result<(), String> {
            let mut files = Vec::new();
            list_files(&folder, &folder, &mut files)?;
            let manifest =
                std::fs::read_to_string(folder.join("plugin.toml")).map_err(string_error)?;
            read.add(
                checked(&manifest, &files)?,
                &files,
                Place::Folder(folder.clone()),
            );
            Ok(())
        };
        if let Err(error) = offer() {
            debug!(folder=%folder.display(), %error, "a plugin folder is left out");
        }
    }
    Ok(read)
}

/// Every file under `folder`, by its path inside `root`. Names that start with a dot are not
/// part of a plugin.
pub(crate) fn list_files(
    root: &Path,
    folder: &Path,
    files: &mut Vec<ListedFile>,
) -> Result<(), String> {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(folder)
        .map_err(string_error)?
        .flatten()
        .map(|entry| entry.path())
        .collect();
    entries.sort();
    for path in entries {
        let hidden = path
            .file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with('.'));
        if hidden {
            continue;
        }
        if path.is_dir() {
            list_files(root, &path, files)?;
        } else {
            let bytes = std::fs::read(&path).map_err(string_error)?;
            let name = path
                .strip_prefix(root)
                .map_err(string_error)?
                .components()
                .map(|part| part.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");
            files.push(ListedFile {
                name,
                sha256: sha256(&bytes),
                size: bytes.len() as u64,
            });
        }
    }
    Ok(())
}

pub(super) async fn get(client: &reqwest::Client, url: url::Url) -> Result<Vec<u8>, String> {
    let short = |error: reqwest::Error| error.without_url().to_string();
    let mut answer = client.get(url).send().await.map_err(short)?;
    if !answer.status().is_success() {
        return Err(tr_with(
            "It answered {status}",
            &[("status", &answer.status().to_string())],
        ));
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = answer.chunk().await.map_err(short)? {
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

/// The files of an offered plugin, each checked against the size and checksum its source lists.
pub(crate) async fn fetch(
    client: &reqwest::Client,
    offer: &Offer,
) -> Result<Vec<(String, Vec<u8>)>, String> {
    let mut fetched = Vec::new();
    for file in &offer.files {
        let bytes = match &offer.place {
            Place::Web(folder) => {
                let url = folder.join(&file.name).map_err(string_error)?;
                get(client, url).await?
            }
            Place::Folder(folder) => {
                let path = folder.join(&file.name);
                tokio::task::spawn_blocking(move || std::fs::read(path))
                    .await
                    .map_err(string_error)?
                    .map_err(string_error)?
            }
        };
        if bytes.len() as u64 != file.size || sha256(&bytes) != file.sha256 {
            return Err(format!("{} is not the file its source lists", file.name));
        }
        fetched.push((file.name.clone(), bytes));
    }
    Ok(fetched)
}

/// Puts a plugin's files in `folder`, in place of what is there. They are written beside it
/// first, so a plugin is never left half written.
pub(crate) fn write(folder: &Path, files: &[(String, Vec<u8>)]) -> Result<(), String> {
    let parent = folder.parent().ok_or("The plugin has no folder")?;
    std::fs::create_dir_all(parent).map_err(string_error)?;
    let staging = tempfile::Builder::new()
        .prefix(".installing-")
        .tempdir_in(parent)
        .map_err(string_error)?;
    for (name, bytes) in files {
        let path = staging.path().join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(string_error)?;
        }
        std::fs::write(path, bytes).map_err(string_error)?;
    }
    if folder.exists() {
        std::fs::remove_dir_all(folder).map_err(string_error)?;
    }
    std::fs::rename(staging.keep(), folder).map_err(string_error)
}

/// The checksum of each file, by name: two plugins with the same ones are the same.
pub(crate) fn contents(files: &[ListedFile]) -> BTreeMap<&str, &str> {
    files
        .iter()
        .map(|file| (file.name.as_str(), file.sha256.as_str()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_order_by_their_numbers() {
        assert!(version_key("1.10.0") > version_key("1.9"));
        assert!(version_key("2.0") > version_key("1.99.99"));
        assert_eq!(version_key("1.0.0"), version_key("1.0.0"));
    }

    #[test]
    fn a_listed_path_stays_inside_its_folder() {
        assert!(plain("netease"));
        assert!(plain("android/part.dex"));
        for path in ["", "..", "../x", "/etc/passwd", "a/../../b", "a\\b", "./a"] {
            assert!(!plain(path), "{path}");
        }
    }
}
