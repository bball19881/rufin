//! A drive a plugin carries: a file source whose listing and bytes come from the plugin. Rufin
//! reads it as it reads a WebDAV or SMB share, with its own tags, covers, cue sheets and
//! grouping; the plugin only lists folders, describes an entry and gives a file's bytes.

use bytes::Bytes;
use futures_util::future::BoxFuture;
use futures_util::stream::BoxStream;

use crate::{SourceError, SourceResult};

/// The scheme of a drive's file locations: `rufin-plugin://<plugin id>/<path>`.
pub const DRIVE_SCHEME: &str = "rufin-plugin";

/// An entry of a drive's folder.
#[derive(Clone, Debug, Default)]
pub struct DriveEntry {
    pub name: String,
    pub folder: bool,
    pub size: Option<u64>,
    /// When it last changed, in unix seconds.
    pub modified: Option<i64>,
    /// What changes whenever its bytes change, such as an ETag or a revision number.
    pub revision: Option<String>,
    /// The drive's own id for it, which stays when it moves.
    pub id: Option<String>,
}

/// What changed on a drive since a position its feed gave.
#[derive(Clone, Debug, Default)]
pub struct DriveChanges {
    /// Where its changes stand after these.
    pub cursor: String,
    /// The files and folders that changed, were added or went away.
    pub paths: Vec<String>,
    /// The position is too old to say: the drive is walked whole.
    pub reset: bool,
}

/// Bytes of a file, from where a read asked.
pub type DriveBytes = BoxStream<'static, std::io::Result<Bytes>>;

/// A plugin's drive. Paths are relative to its top, with `/` between names; the top is "".
pub trait Drive: Send + Sync {
    /// The entries of a folder.
    fn list<'a>(&'a self, path: &'a str) -> BoxFuture<'a, SourceResult<Vec<DriveEntry>>>;
    /// One entry; its name is the last of the path's names.
    fn describe<'a>(&'a self, path: &'a str) -> BoxFuture<'a, SourceResult<DriveEntry>>;
    /// The bytes of a file from `start` to `end`.
    fn read<'a>(
        &'a self,
        path: &'a str,
        start: u64,
        end: u64,
    ) -> BoxFuture<'a, SourceResult<DriveBytes>>;
    /// Puts the bytes of `file` at `path`, in place of what was there.
    fn write<'a>(
        &'a self,
        _path: &'a str,
        _file: &'a std::path::Path,
    ) -> BoxFuture<'a, SourceResult<()>> {
        Box::pin(async { Err(unchangeable()) })
    }
    fn make_folder<'a>(&'a self, _path: &'a str) -> BoxFuture<'a, SourceResult<()>> {
        Box::pin(async { Err(unchangeable()) })
    }
    fn rename<'a>(&'a self, _from: &'a str, _to: &'a str) -> BoxFuture<'a, SourceResult<()>> {
        Box::pin(async { Err(unchangeable()) })
    }
    fn remove<'a>(&'a self, _path: &'a str) -> BoxFuture<'a, SourceResult<()>> {
        Box::pin(async { Err(unchangeable()) })
    }
    /// Whether it says what changed: Rufin then follows it, in place of walking it whole
    /// every hour.
    fn follows(&self) -> bool {
        false
    }
    /// Where its changes stand now.
    fn position(&self) -> BoxFuture<'_, SourceResult<String>> {
        Box::pin(async { Err(SourceError::InvalidRequest("This drive says no changes")) })
    }
    /// What changed since `cursor`. It may wait for a change before it answers.
    fn changes<'a>(&'a self, _cursor: &'a str) -> BoxFuture<'a, SourceResult<DriveChanges>> {
        Box::pin(async { Err(SourceError::InvalidRequest("This drive says no changes")) })
    }
}

fn unchangeable() -> SourceError {
    SourceError::InvalidRequest("This source's plugin does not change files")
}

/// The plugin id a drive source's address names.
pub(crate) fn drive_plugin(url: &url::Url) -> Option<String> {
    let plugin = url.host_str().filter(|plugin| !plugin.is_empty())?;
    url.path()
        .trim_matches('/')
        .is_empty()
        .then(|| plugin.to_owned())
}

/// The address a drive source of `plugin` is configured with.
pub fn drive_address(plugin: &str) -> String {
    format!("{DRIVE_SCHEME}://{plugin}/")
}

impl From<DriveEntry> for crate::file::walk::Entry {
    fn from(entry: DriveEntry) -> Self {
        Self {
            name: entry.name,
            directory: entry.folder,
            size: entry.size.and_then(|size| i64::try_from(size).ok()),
            mtime_ns: entry.modified.map_or(0, |seconds| seconds * 1_000_000_000),
            native_id: entry.id,
            revision: entry.revision,
            ..Self::default()
        }
    }
}
