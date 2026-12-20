//! The drive a plugin adds as a source. Its script lists folders and describes entries; a
//! file's bytes are fetched by Rufin from the address the script names, in the ranges a read
//! asks, or come from the script itself for a drive that encrypts on the device.
//!
//! The script's functions, by what they answer:
//! - `list(path)`: the folder's entries, `{ { name, folder, size, modified, revision, id } }`,
//!   or nothing where there is no such folder;
//! - `describe(path)`: one entry, or nothing where there is none;
//! - `file(path)`: `{ url, headers, expires }`, where the file's bytes are, which Rufin uses
//!   for a minute, or `expires` seconds where that is less; or instead
//!   `read({ path, offset, length })`: those bytes;
//! - and, for a drive Rufin may change, `upload({ path, size })`: `{ url, method, headers }`,
//!   where the whole file is sent; or `{ parts, state }`, to send it `parts` bytes at a time
//!   as an upload session takes it. Then `upload_part({ path, size, offset, length, state,
//!   answer })` answers each piece's `{ url, method, headers, state }`, `answer` being
//!   `{ status, headers, body }` of the piece sent before it and `state` the script's own,
//!   carried from one call to the next; and `upload_done` (when the script has it) is asked
//!   the same once the last piece is sent. And `make_folder(path)`, `rename({ from, to })` and
//!   `remove(path)`.
//! - and, for a drive that says what changed, `changes({ cursor })`: without a cursor,
//!   `{ cursor }`, where its changes stand now; with one, `{ cursor, paths, reset }`, the
//!   paths that changed since then, or `reset` where that is too long ago to say. It may wait
//!   for a change before it answers, as a long poll does. Rufin then follows it, keeping the
//!   cursor in the source's record, in place of walking the drive whole every hour.

use std::sync::Arc;

use futures_util::future::BoxFuture;
use futures_util::{StreamExt, TryStreamExt};
use plugins::Place;
use serde::Deserialize;
use serde_json::json;
use sources::{Drive, DriveBytes, DriveChanges, DriveEntry, SourceError, SourceResult};

use super::requests::Requests;
use super::{Plugin, PluginOwner};

/// How much of a file one `read` of a drive that gives the bytes itself asks for.
const READ: u64 = 1024 * 1024;

/// How long what a drive said of a file is used again without asking: a scan reads a file a
/// few times in a row, and playback asks for ranges as it seeks.
pub(super) const KEPT: std::time::Duration = std::time::Duration::from_secs(60);

struct PluginDrive {
    plugin: Arc<Plugin>,
    requests: Requests,
    kept: parking_lot::Mutex<Kept>,
}

/// What the drive said lately: its entries, from a listing or a description, and the
/// addresses of files, each until it is due to be asked again.
#[derive(Default)]
struct Kept {
    entries: std::collections::HashMap<String, (DriveEntry, std::time::Instant)>,
    addresses: std::collections::HashMap<String, (Address, std::time::Instant)>,
}

impl Kept {
    /// Forgets what it said of `path` and everything below it, which changed.
    fn forget(&mut self, path: &str) {
        let below = |kept: &String| kept == path || kept.starts_with(&format!("{path}/"));
        self.entries.retain(|kept, _| !below(kept));
        self.addresses.retain(|kept, _| !below(kept));
    }

    fn entry(&self, path: &str) -> Option<DriveEntry> {
        let (entry, until) = self.entries.get(path)?;
        (std::time::Instant::now() < *until).then(|| entry.clone())
    }

    fn address(&self, path: &str) -> Option<Address> {
        let (address, until) = self.addresses.get(path)?;
        (std::time::Instant::now() < *until).then(|| address.clone())
    }
}

/// An entry as a script answers it.
#[derive(Deserialize)]
struct Listed {
    name: String,
    #[serde(default)]
    folder: bool,
    #[serde(default)]
    size: Option<f64>,
    #[serde(default)]
    modified: Option<f64>,
    #[serde(default)]
    revision: Option<serde_json::Value>,
    #[serde(default)]
    id: Option<serde_json::Value>,
}

impl From<Listed> for DriveEntry {
    fn from(listed: Listed) -> Self {
        let text = |value: serde_json::Value| match value {
            serde_json::Value::String(text) => text,
            value => value.to_string(),
        };
        Self {
            name: listed.name,
            folder: listed.folder,
            size: listed
                .size
                .filter(|size| *size >= 0.0)
                .map(|size| size as u64),
            modified: listed.modified.map(|seconds| seconds as i64),
            revision: listed.revision.map(text),
            id: listed.id.map(text),
        }
    }
}

/// The most bytes one piece of an upload holds; a piece is read into memory to be sent.
const PART: u64 = 256 * 1024 * 1024;

/// How a file is uploaded: whole to one address, or in pieces.
#[derive(Deserialize)]
#[serde(untagged)]
enum Upload {
    Parts {
        parts: u64,
        #[serde(default)]
        state: serde_json::Value,
    },
    Whole(Address),
}

/// A piece's address, and the script's state after it.
#[derive(Deserialize)]
struct Piece {
    #[serde(flatten)]
    address: Address,
    #[serde(default)]
    state: Option<serde_json::Value>,
}

/// Where a file's bytes are, or are sent.
#[derive(Clone, Default, Deserialize)]
pub(super) struct Address {
    pub(super) url: String,
    #[serde(default)]
    pub(super) method: Option<String>,
    #[serde(default)]
    pub(super) headers: std::collections::BTreeMap<String, String>,
    /// For how many seconds the address works, where that is less than Rufin keeps one.
    #[serde(default)]
    pub(super) expires: Option<f64>,
}

impl Address {
    /// How long Rufin uses it before asking again.
    pub(super) fn lasts(&self) -> std::time::Duration {
        (self.expires)
            .filter(|seconds| seconds.is_finite() && *seconds > 0.0)
            .map_or(KEPT, |seconds| {
                KEPT.min(std::time::Duration::from_secs_f64(seconds))
            })
    }
}

/// What `changes` answers.
#[derive(Deserialize)]
struct Changed {
    cursor: serde_json::Value,
    #[serde(default)]
    paths: Vec<String>,
    #[serde(default)]
    reset: bool,
}

/// A cursor as the script gave it, kept as text: a script may give any value.
fn cursor_text(cursor: serde_json::Value) -> SourceResult<String> {
    match cursor {
        serde_json::Value::Null => Err(failed("its changes answered no cursor".into())),
        serde_json::Value::String(text) => Ok(text),
        other => Ok(other.to_string()),
    }
}

/// Bytes a script answers: a Lua string, whatever it holds.
struct Raw(Vec<u8>);

impl<'de> Deserialize<'de> for Raw {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl serde::de::Visitor<'_> for Visitor {
            type Value = Raw;
            fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
                formatter.write_str("the bytes read")
            }
            fn visit_str<E>(self, text: &str) -> Result<Raw, E> {
                Ok(Raw(text.as_bytes().to_vec()))
            }
            fn visit_bytes<E>(self, bytes: &[u8]) -> Result<Raw, E> {
                Ok(Raw(bytes.to_vec()))
            }
        }
        deserializer.deserialize_any(Visitor)
    }
}

pub(super) fn failed(error: String) -> SourceError {
    SourceError::Other(error)
}

impl PluginDrive {
    async fn ask<T: serde::de::DeserializeOwned>(
        &self,
        function: &str,
        argument: serde_json::Value,
    ) -> SourceResult<T> {
        self.plugin.call(function, &argument).await.map_err(failed)
    }

    async fn send(
        &self,
        address: Address,
        range: Option<(u64, u64)>,
        body: Option<reqwest::Body>,
    ) -> SourceResult<reqwest::Response> {
        send(&self.requests, address, range, body).await
    }
}

/// Sends a request to an address a script named, which it may reach.
pub(super) async fn send(
    requests: &Requests,
    address: Address,
    range: Option<(u64, u64)>,
    body: Option<reqwest::Body>,
) -> SourceResult<reqwest::Response> {
    let url = url::Url::parse(&address.url).map_err(|error| failed(error.to_string()))?;
    requests.allowed(&url).map_err(failed)?;
    let method = match address.method.as_deref() {
        Some(method) => reqwest::Method::from_bytes(method.to_ascii_uppercase().as_bytes())
            .map_err(|error| failed(error.to_string()))?,
        None if body.is_some() => reqwest::Method::PUT,
        None => reqwest::Method::GET,
    };
    let mut sending = requests.client().request(method, url);
    for (name, value) in &address.headers {
        sending = sending.header(name, value);
    }
    if let Some((start, end)) = range {
        sending = sending.header(reqwest::header::RANGE, format!("bytes={start}-{}", end - 1));
    }
    if let Some(body) = body {
        sending = sending.body(body);
    }
    let answer = sending
        .send()
        .await
        .map_err(|error| SourceError::Network(error.to_string()))?;
    // A redirect is followed before this; one left, such as an upload session's 308 for a
    // piece that is not its last, is an answer the script reads.
    match answer.status().as_u16() {
        100..=399 => Ok(answer),
        404 => Err(SourceError::NotFound),
        401 | 403 => Err(SourceError::Auth(answer.status().to_string())),
        status => Err(SourceError::Server {
            status,
            message: answer.status().to_string(),
        }),
    }
}

impl Drive for PluginDrive {
    fn list<'a>(&'a self, path: &'a str) -> BoxFuture<'a, SourceResult<Vec<DriveEntry>>> {
        Box::pin(async move {
            // A folder that is not there answers nothing.
            let listed: Option<Vec<Listed>> = self.ask("list", json!(path)).await?;
            let listed = listed.ok_or(SourceError::NotFound)?;
            let entries: Vec<DriveEntry> = listed.into_iter().map(DriveEntry::from).collect();
            // What a listing says of each entry is what describing it would.
            let (mut kept, until) = (self.kept.lock(), std::time::Instant::now() + KEPT);
            let now = std::time::Instant::now();
            kept.entries.retain(|_, (_, due)| *due > now);
            for entry in &entries {
                let at = match path {
                    "" => entry.name.clone(),
                    path => format!("{path}/{}", entry.name),
                };
                kept.entries.insert(at, (entry.clone(), until));
            }
            Ok(entries)
        })
    }

    fn describe<'a>(&'a self, path: &'a str) -> BoxFuture<'a, SourceResult<DriveEntry>> {
        Box::pin(async move {
            if let Some(entry) = self.kept.lock().entry(path) {
                return Ok(entry);
            }
            let listed: Option<Listed> = self.ask("describe", json!(path)).await?;
            let mut entry = DriveEntry::from(listed.ok_or(SourceError::NotFound)?);
            entry.name = path.rsplit('/').next().unwrap_or_default().to_owned();
            let until = std::time::Instant::now() + KEPT;
            (self.kept.lock().entries).insert(path.to_owned(), (entry.clone(), until));
            Ok(entry)
        })
    }

    fn read<'a>(
        &'a self,
        path: &'a str,
        start: u64,
        end: u64,
    ) -> BoxFuture<'a, SourceResult<DriveBytes>> {
        Box::pin(async move {
            let instance = self.plugin.instance().map_err(failed)?;
            if !instance.answers("read") {
                let kept = self.kept.lock().address(path);
                let answer = match kept {
                    // An address kept that no longer works is asked for again, once.
                    Some(address) => match self.send(address, Some((start, end)), None).await {
                        Ok(answer) => Some(answer),
                        Err(SourceError::Auth(_) | SourceError::NotFound) => None,
                        Err(SourceError::Server { status: 410, .. }) => None,
                        Err(error) => return Err(error),
                    },
                    None => None,
                };
                let answer = match answer {
                    Some(answer) => answer,
                    None => {
                        let address: Address = self.ask("file", json!(path)).await?;
                        let until = std::time::Instant::now() + address.lasts();
                        (self.kept.lock().addresses)
                            .insert(path.to_owned(), (address.clone(), until));
                        self.send(address, Some((start, end)), None).await?
                    }
                };
                // A server that ignores the range sends the whole file: its start is skipped.
                let skip = if answer.status() == reqwest::StatusCode::PARTIAL_CONTENT {
                    0
                } else {
                    start
                };
                let bytes = answer.bytes_stream().map_err(std::io::Error::other);
                return Ok(skipped(bytes, skip, end - start));
            }
            let plugin = Arc::clone(&self.plugin);
            let path = path.to_owned();
            let bytes = futures_util::stream::try_unfold(start, move |offset| {
                let (plugin, path) = (Arc::clone(&plugin), path.clone());
                async move {
                    if offset >= end {
                        return Ok(None);
                    }
                    let length = (end - offset).min(READ);
                    let asked = json!({ "path": path, "offset": offset, "length": length });
                    let Raw(bytes) = plugin
                        .call("read", &asked)
                        .await
                        .map_err(std::io::Error::other)?;
                    if bytes.is_empty() {
                        return Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof));
                    }
                    let next = offset + bytes.len() as u64;
                    Ok(Some((bytes::Bytes::from(bytes), next)))
                }
            });
            Ok(bytes.boxed())
        })
    }

    fn write<'a>(
        &'a self,
        path: &'a str,
        file: &'a std::path::Path,
    ) -> BoxFuture<'a, SourceResult<()>> {
        Box::pin(async move {
            self.kept.lock().forget(path);
            use tokio::io::{AsyncReadExt, AsyncSeekExt};
            let io = |error: std::io::Error| failed(error.to_string());
            let mut opened = tokio::fs::File::open(file).await.map_err(io)?;
            let size = opened.metadata().await.map_err(io)?.len();
            let upload: Upload = self
                .ask("upload", json!({ "path": path, "size": size }))
                .await?;
            let (parts, mut state) = match upload {
                Upload::Whole(mut address) => {
                    let body =
                        reqwest::Body::wrap_stream(tokio_util::io::ReaderStream::new(opened));
                    (address.headers)
                        .entry("content-length".into())
                        .or_insert_with(|| size.to_string());
                    return self.send(address, None, Some(body)).await.map(drop);
                }
                Upload::Parts { parts, state } => (parts.clamp(1, PART), state),
            };
            let mut answer = serde_json::Value::Null;
            let mut offset = 0;
            loop {
                let length = parts.min(size - offset);
                let asked = json!({
                    "path": path, "size": size, "offset": offset, "length": length,
                    "state": state, "answer": answer,
                });
                let mut piece: Piece = self.ask("upload_part", asked).await?;
                if let Some(next) = piece.state.take() {
                    state = next;
                }
                let mut bytes = vec![0; length as usize];
                opened
                    .seek(std::io::SeekFrom::Start(offset))
                    .await
                    .map_err(io)?;
                opened.read_exact(&mut bytes).await.map_err(io)?;
                (piece.address.headers)
                    .entry("content-length".into())
                    .or_insert_with(|| length.to_string());
                let sent = self
                    .send(piece.address, None, Some(reqwest::Body::from(bytes)))
                    .await?;
                answer = answered(sent).await?;
                offset += length;
                if offset >= size {
                    break;
                }
            }
            if self
                .plugin
                .instance()
                .map_err(failed)?
                .answers("upload_done")
            {
                let asked = json!({ "path": path, "size": size, "state": state, "answer": answer });
                self.ask::<serde_json::Value>("upload_done", asked).await?;
            }
            Ok(())
        })
    }

    fn make_folder<'a>(&'a self, path: &'a str) -> BoxFuture<'a, SourceResult<()>> {
        Box::pin(async move {
            self.kept.lock().forget(path);
            self.ask::<serde_json::Value>("make_folder", json!(path))
                .await
                .map(drop)
        })
    }

    fn rename<'a>(&'a self, from: &'a str, to: &'a str) -> BoxFuture<'a, SourceResult<()>> {
        Box::pin(async move {
            {
                let mut kept = self.kept.lock();
                kept.forget(from);
                kept.forget(to);
            }
            (self
                .ask::<serde_json::Value>("rename", json!({ "from": from, "to": to }))
                .await)
                .map(drop)
        })
    }

    fn follows(&self) -> bool {
        (self.plugin.instance()).is_ok_and(|instance| instance.answers("changes"))
    }

    fn position(&self) -> BoxFuture<'_, SourceResult<String>> {
        Box::pin(async move {
            let found: Changed = self.ask("changes", json!({})).await?;
            cursor_text(found.cursor)
        })
    }

    fn changes<'a>(&'a self, cursor: &'a str) -> BoxFuture<'a, SourceResult<DriveChanges>> {
        Box::pin(async move {
            let found: Changed = self.ask("changes", json!({ "cursor": cursor })).await?;
            let paths: Vec<String> = (found.paths.into_iter())
                .map(|path| path.trim_matches('/').to_owned())
                .filter(|path| !path.is_empty())
                .collect();
            // What changed is asked anew.
            {
                let mut kept = self.kept.lock();
                if found.reset {
                    *kept = Kept::default();
                }
                for path in &paths {
                    kept.forget(path);
                }
            }
            Ok(DriveChanges {
                cursor: cursor_text(found.cursor)?,
                paths,
                reset: found.reset,
            })
        })
    }

    fn remove<'a>(&'a self, path: &'a str) -> BoxFuture<'a, SourceResult<()>> {
        Box::pin(async move {
            self.kept.lock().forget(path);
            self.ask::<serde_json::Value>("remove", json!(path))
                .await
                .map(drop)
        })
    }
}

/// What a request answered, as the script reads it: `{ status, headers, body }`.
async fn answered(answer: reqwest::Response) -> SourceResult<serde_json::Value> {
    let status = answer.status().as_u16();
    let headers: std::collections::BTreeMap<String, String> = (answer.headers().iter())
        .map(|(name, value)| {
            (
                name.to_string(),
                String::from_utf8_lossy(value.as_bytes()).into_owned(),
            )
        })
        .collect();
    let body = answer
        .text()
        .await
        .map_err(|error| SourceError::Network(error.to_string()))?;
    Ok(json!({ "status": status, "headers": headers, "body": body }))
}

/// `bytes` without its first `skip` bytes, and no more than `length` after them.
pub(super) fn skipped(
    bytes: impl futures_util::Stream<Item = std::io::Result<bytes::Bytes>> + Send + 'static,
    skip: u64,
    length: u64,
) -> DriveBytes {
    bytes
        .scan((skip, length), |(skip, left), chunk| {
            let chunk = chunk.map(|mut chunk| {
                let dropped = (*skip).min(chunk.len() as u64);
                *skip -= dropped;
                let chunk = chunk.split_off(dropped as usize);
                let kept = (*left).min(chunk.len() as u64);
                *left -= kept;
                chunk.slice(..kept as usize)
            });
            std::future::ready(Some(chunk))
        })
        .try_filter(|chunk| std::future::ready(!chunk.is_empty()))
        .boxed()
}

impl PluginOwner {
    /// The drives plugins that are on add, which hold file connections: each plugin's id, name
    /// and summary.
    pub fn drive_rows(&self) -> Vec<super::ProviderRow> {
        self.rows(&[Place::Source])
    }

    /// What Add Source offers of plugins, one row per plugin that is on and adds a drive or a
    /// music service. Choosing one adds `SourceSetup::Plugin` with its id.
    pub fn source_rows(&self) -> Vec<super::ProviderRow> {
        self.rows(&[Place::Source, Place::Service])
    }

    fn rows(&self, places: &[Place]) -> Vec<super::ProviderRow> {
        (places.iter())
            .flat_map(|place| self.adding(*place))
            .map(|plugin| super::ProviderRow {
                id: plugin.id().to_owned(),
                title: plugin.words(&plugin.manifest.name),
                subtitle: plugin.words(&plugin.manifest.summary),
            })
            .collect()
    }

    /// The drive of a plugin that adds one, while it is on.
    pub(crate) fn drive(&self, id: &str) -> SourceResult<Arc<dyn Drive>> {
        let plugin = (self.adding(Place::Source).into_iter())
            .find(|plugin| plugin.id() == id)
            .ok_or(SourceError::InvalidRequest(
                "The plugin of this source is off or removed",
            ))?;
        let requests = Requests::new(
            plugin.manifest.access.clone(),
            plugin.own_servers(),
            plugin.settings.clone(),
        )
        .map_err(failed)?;
        Ok(Arc::new(PluginDrive {
            plugin,
            requests,
            kept: Default::default(),
        }))
    }
}
