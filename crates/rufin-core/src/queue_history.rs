//! The queue's history: the queues this device kept as others took their place, what the other
//! devices of a Connect profile last played, and the queues servers keep for their user.
use std::sync::Arc;
use std::time::Duration;

use library::{QueueContextTitle, QueueLoad, QueuePlacement, QueueProvenance, ReadCancellation};
use localization::{tr, tr_with, trn_with};
use serde::{Deserialize, Serialize};

use crate::playback::PlayRequest;
use crate::runtime::ProductHandles;
use crate::source::source_refresh_error_text;

/// How long a server has to say which queue it keeps.
const SERVER_TIMEOUT: Duration = Duration::from_secs(8);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[cfg_attr(feature = "bindings", derive(uniffi::Enum))]
pub enum HistoryId {
    /// A past queue of this device.
    Queue { key: i64 },
    /// What another device of the Connect profile last played.
    Device { peer: String },
    /// The queue a server keeps.
    Server { source: String },
}

/// A queue to bring back: what it was, and where it stopped.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "bindings", derive(uniffi::Record))]
pub struct HistoryRow {
    pub id: HistoryId,
    pub title: String,
    pub subtitle: String,
    /// When it stopped, in a word or two.
    pub when: String,
    /// The song it stopped at, whose cover stands for it.
    pub track: Option<library::TrackView>,
}

/// A server that keeps a queue for its user, with the two things done with it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "bindings", derive(uniffi::Record))]
pub struct ServerRow {
    pub source: String,
    pub name: String,
    pub icon: String,
    /// What the server keeps, once it said so.
    pub subtitle: String,
    /// The server keeps a queue to restore.
    pub restore: bool,
    /// This queue can be saved to it; otherwise `refusal` says why not.
    pub save: bool,
    pub refusal: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[cfg_attr(feature = "bindings", derive(uniffi::Record))]
pub struct QueueHistory {
    pub devices: Vec<HistoryRow>,
    pub servers: Vec<ServerRow>,
    pub queues: Vec<HistoryRow>,
}

/// The context most of a queue's entries came from, and how many came from elsewhere.
fn context_of<'a>(
    provenances: impl Iterator<Item = &'a QueueProvenance>,
) -> (Option<Arc<QueueContextTitle>>, usize) {
    let mut counts = Vec::<(&Arc<QueueContextTitle>, usize)>::new();
    let mut total = 0;
    for provenance in provenances {
        total += 1;
        if let QueueProvenance::Context {
            context_title: Some(title),
            ..
        } = provenance
        {
            match counts.iter_mut().find(|(known, _)| *known == title) {
                Some((_, count)) => *count += 1,
                None => counts.push((title, 1)),
            }
        }
    }
    // The first of the largest: a later context of the same size does not take its place.
    let most = counts.iter().map(|(_, count)| *count).max();
    match counts.into_iter().find(|(_, count)| Some(*count) == most) {
        Some((title, count)) => (Some(title.clone()), total - count),
        None => (None, 0),
    }
}

/// A queue by what it was: its context, with the songs from elsewhere counted, or the song it
/// stopped at where it had none.
fn queue_title(
    context: Option<&QueueContextTitle>,
    others: usize,
    song: &str,
    total: usize,
) -> String {
    // A page's context carries its route's name, which reads as the page's.
    let page = context
        .filter(|context| context.kind.as_deref() == Some("route"))
        .map(|context| tr(&context.title));
    let (title, others) = match (context, &page) {
        (_, Some(page)) => (page.as_str(), others),
        (Some(context), None) => (context.title.as_ref(), others),
        (None, None) => (song, total.saturating_sub(1)),
    };
    // A queue whose song has no title goes by how many songs it holds.
    if title.is_empty() {
        return localization::track_count_text(total as u64);
    }
    if others == 0 {
        return title.to_owned();
    }
    trn_with(
        "{title} and {count} more song",
        "{title} and {count} more songs",
        others as u64,
        &[("title", title), ("count", &others.to_string())],
    )
}

/// Where a queue stopped: the song, and its place among the queue's songs.
fn stopped_at(song: &str, current: usize, total: usize) -> String {
    let place = tr_with(
        "{position} of {total}",
        &[
            ("position", &(current + 1).to_string()),
            ("total", &total.to_string()),
        ],
    );
    if song.is_empty() {
        place
    } else {
        format!("{song} · {place}")
    }
}

/// A day of the last week by its name, an earlier one by its date.
fn day_text(at: &glib::DateTime, now: &glib::DateTime) -> String {
    let week = now.difference(at).as_days() < 7;
    (at.format(if week { "%a" } else { "%-e %b" }).ok())
        .map(|text| text.to_string())
        .unwrap_or_default()
}

/// How long ago a queue stopped, in a word or two.
pub(crate) fn when_text(at_millis: i64) -> String {
    let (Some(at), Some(now)) = (
        crate::local_time::at(at_millis / 1000),
        crate::local_time::now(),
    ) else {
        return String::new();
    };
    let minutes = now.difference(&at).as_minutes().max(0);
    match minutes {
        0 => tr("now"),
        1..60 => tr_with("{count} min", &[("count", &minutes.to_string())]),
        60..1440 => tr_with("{count} h", &[("count", &(minutes / 60).to_string())]),
        _ => day_text(&at, &now),
    }
}

/// What a server keeps, as its row says it.
fn saved_text(queue: Option<&sources::ServerQueue>) -> String {
    let Some(queue) = queue else {
        return tr("Nothing saved");
    };
    let client = queue.saved_by.trim();
    let day = (queue.saved_at)
        .and_then(crate::local_time::at)
        .zip(crate::local_time::now())
        .filter(|(at, now)| now.difference(at).as_hours() >= 24)
        .map(|(at, now)| day_text(&at, &now));
    match (day, client.is_empty()) {
        (Some(day), true) => tr_with("Saved {date}", &[("date", &day)]),
        (Some(day), false) => tr_with(
            "Saved {date} from {client}",
            &[("date", &day), ("client", client)],
        ),
        (None, true) => tr("Saved today"),
        (None, false) => tr_with("Saved today from {client}", &[("client", client)]),
    }
}

fn source_id(source: &str) -> Result<library::SourceId, String> {
    if source.is_empty() {
        return Err(tr("The connection no longer exists"));
    }
    Ok(library::SourceId::new(source))
}

/// The servers that keep a queue, by their source ids.
fn servers(products: &ProductHandles) -> Vec<(library::SourceId, String, String)> {
    servers_of(&products.settings.file().load())
}

fn servers_of(
    stored: &crate::settings::StoredSettings,
) -> Vec<(library::SourceId, String, String)> {
    (stored.sources.configured.iter())
        .map(|configured| &configured.configuration)
        .filter(|source| {
            library::SourceKind::parse(&source.kind).is_some_and(library::SourceKind::keeps_queue)
        })
        .map(|source| {
            (
                source.source_id.clone(),
                source.name.clone(),
                source.kind.clone(),
            )
        })
        .collect()
}

/// This player's queue as `source` would keep it: its songs by their ids there, or nothing
/// when one of them is not that server's.
async fn queue_on(
    products: &ProductHandles,
    source: &library::SourceId,
) -> Result<Option<Vec<String>>, String> {
    let entries = products.playback.queue_entries().await?;
    let keys = entries
        .iter()
        .map(|entry| entry.track_key)
        .collect::<Vec<_>>();
    let uris = (products.library.track_media_uris(&keys).await)
        .map_err(|error| error.to_string())?
        .into_iter()
        .collect::<std::collections::HashMap<_, _>>();
    Ok(keys
        .iter()
        .map(|key| {
            library::source_entity_parts(uris.get(key)?)
                .filter(|(owner, kind, _)| owner == source && kind == "track")
                .map(|(_, _, object)| object)
        })
        .collect())
}

/// The rows of the queue's history. While another device plays for this one, they are this
/// device's own past queues alone; in a room, any of them plays into the room. A server's row says what the server keeps
/// only once `server_rows` asked it.
pub async fn list(products: &ProductHandles) -> Result<QueueHistory, String> {
    let past = (products.library.queue_history().await).map_err(|error| error.to_string())?;
    let own = products.playback.holds_own_queue() || products.playback.in_room();
    let devices = match own {
        true => products.connect.device_queues().await,
        false => Vec::new(),
    };
    let keys = (past.iter().filter_map(|queue| queue.track_key))
        .chain(devices.iter().filter_map(|queue| queue.track))
        .collect::<Vec<_>>();
    let tracks = (products
        .library
        .tracks(&keys, &ReadCancellation::new())
        .await)
        .unwrap_or_default()
        .into_iter()
        .map(|track| (track.track_key, track))
        .collect::<std::collections::HashMap<_, _>>();
    let mut history = QueueHistory {
        queues: past
            .into_iter()
            .map(|queue| HistoryRow {
                id: HistoryId::Queue { key: queue.key },
                title: queue_title(
                    queue.context.as_deref(),
                    queue.others,
                    &queue.title,
                    queue.total,
                ),
                subtitle: stopped_at(&queue.title, queue.current_index, queue.total),
                when: when_text(queue.stopped_at),
                track: queue.track_key.and_then(|key| tracks.get(&key).cloned()),
            })
            .collect(),
        devices: devices
            .into_iter()
            .map(|queue| {
                let (context, others) = context_of(queue.provenances.iter());
                HistoryRow {
                    id: HistoryId::Device { peer: queue.device },
                    title: queue_title(context.as_deref(), others, &queue.title, queue.total),
                    subtitle: format!(
                        "{} · {}",
                        queue.name,
                        stopped_at(&queue.title, queue.current, queue.total)
                    ),
                    when: when_text(queue.at),
                    track: queue.track.and_then(|key| tracks.get(&key).cloned()),
                }
            })
            .collect(),
        servers: Vec::new(),
    };
    if own {
        for (source, name, kind) in servers(products) {
            let queued = queue_on(products, &source).await?;
            let refusal = match &queued {
                None => tr_with(
                    "The queue has songs that are not on {server}",
                    &[("server", &name)],
                ),
                Some(_) => String::new(),
            };
            history.servers.push(ServerRow {
                source: source.to_string(),
                icon: (crate::runtime::source::source_kind_icon_name(&kind))
                    .unwrap_or("rufin-network-server-symbolic")
                    .to_owned(),
                name,
                subtitle: String::new(),
                restore: false,
                save: queued.is_some_and(|tracks| !tracks.is_empty()),
                refusal,
            });
        }
    }
    Ok(history)
}

/// The servers' rows of `history` once each server said what it keeps.
pub async fn server_rows(products: &ProductHandles, mut rows: Vec<ServerRow>) -> Vec<ServerRow> {
    let asked = rows.iter().map(|row| async {
        let source = products.source.client(&source_id(&row.source)?)?;
        match tokio::time::timeout(SERVER_TIMEOUT, source.server_queue()).await {
            Ok(queue) => queue.map_err(|error| source_refresh_error_text(&error)),
            Err(_) => Err(tr("Server is unreachable")),
        }
    });
    let answers = futures_util::future::join_all(asked).await;
    for (row, answer) in rows.iter_mut().zip(answers) {
        match answer {
            Ok(queue) => {
                row.subtitle = saved_text(queue.as_ref());
                row.restore = queue.is_some();
            }
            Err(error) => row.subtitle = error,
        }
    }
    rows
}

/// Brings a queue back: the player takes it up at the song and position it stopped at, and
/// the queue it replaces becomes the newest past one. In a room it is played into the room.
pub async fn restore(products: &ProductHandles, id: HistoryId) -> Result<(), String> {
    bring_back(products, id, true).await
}

/// Brings a queue back, playing or paused.
async fn bring_back(products: &ProductHandles, id: HistoryId, playing: bool) -> Result<(), String> {
    match id {
        HistoryId::Queue { key } => {
            let mut queue =
                (products.library.past_queue(key).await).map_err(|error| error.to_string())?;
            if queue.entries.is_empty() {
                return Err(tr("This queue is no longer kept"));
            }
            if !products.playback.holds_own_queue() {
                let entries = (queue.order.iter())
                    .filter_map(|member| queue.entries.get(*member as usize).cloned())
                    .collect::<Vec<_>>();
                let request = PlayRequest::from_input(
                    QueueLoad::Captured(entries.into()),
                    QueuePlacement::Now,
                )
                .with_anchor_index(queue.current_index.unwrap_or(0));
                let playback = Arc::clone(&products.playback);
                return tokio::task::spawn_blocking(move || playback.play_selection(request))
                    .await
                    .map_err(|error| error.to_string());
            }
            queue.current_index = queue.current_index.or(Some(0));
            if let Some(projection) = products.playback.current_projection() {
                queue.repeat_mode = projection.view.controls.repeat_mode;
            }
            products
                .playback
                .continue_queue(queue, playing, None)
                .await?;
            (products.library.forget_queue(key).await).map_err(|error| error.to_string())
        }
        HistoryId::Device { peer } => match products.connect.continue_from(&peer, playing).await? {
            true => Ok(()),
            false => Err(tr("There is no playback to continue")),
        },
        HistoryId::Server { source } => {
            let source = source_id(&source)?;
            let client = products.source.client(&source)?;
            let saved = (client.server_queue().await)
                .map_err(|error| source_refresh_error_text(&error))?
                .ok_or_else(|| tr("Nothing saved"))?;
            let uris = (saved.tracks.iter())
                .map(|track| library::source_entity_uri(&source, "track", track));
            let entries = (products.library)
                .queue_entries(QueueLoad::media_uris(uris, QueueProvenance::Manual), None)
                .await
                .map_err(|error| error.to_string())?
                .entries;
            let mut queue = library::QueueRestore {
                order: (0..entries.len() as u32).collect(),
                current_index: Some(saved.current.min(entries.len().saturating_sub(1))),
                entries: entries.into(),
                progress_millis: saved.position_millis.min(i64::MAX as u64) as i64,
                ..Default::default()
            };
            if let Some(projection) = products.playback.current_projection() {
                queue.repeat_mode = projection.view.controls.repeat_mode;
            }
            products.playback.continue_queue(queue, playing, None).await
        }
    }
}

/// Saves this player's queue, where it is now, as the queue `source` keeps for its user. When
/// the server took only part of it, returns the note that says so.
pub async fn save_to_server(
    products: &ProductHandles,
    source: String,
) -> Result<Option<String>, String> {
    let source = source_id(&source)?;
    let name = (servers(products).into_iter())
        .find(|(id, ..)| *id == source)
        .map(|(_, name, _)| name)
        .ok_or_else(|| tr("The connection no longer exists"))?;
    let tracks = queue_on(products, &source).await?.ok_or_else(|| {
        tr_with(
            "The queue has songs that are not on {server}",
            &[("server", &name)],
        )
    })?;
    // An empty queue would only clear what the server keeps.
    if tracks.is_empty() {
        return Err(tr("Your queue is empty."));
    }
    let here = (products.playback).observed(products.playback.current_projection().as_ref());
    let client = products.source.client(&source)?;
    let kept = client
        .save_server_queue(&tracks, here.current.unwrap_or(0), here.position_ms)
        .await
        .map_err(|error| source_refresh_error_text(&error))?;
    Ok((kept < tracks.len()).then(|| {
        trn_with(
            "{server} kept only the {count} song around the current one",
            "{server} kept only the {count} songs around the current one",
            kept as u64,
            &[("server", &name), ("count", &kept.to_string())],
        )
    }))
}

/// The name of the server `source` names, when it is configured and keeps a queue.
pub(crate) fn server_name(
    stored: &crate::settings::StoredSettings,
    source: &str,
) -> Option<String> {
    (servers_of(stored).into_iter())
        .find(|(id, ..)| id.as_str() == source)
        .map(|(_, name, _)| name)
}

/// Where the queue restored at start stood before anything touched it.
#[derive(PartialEq)]
struct Untouched {
    revision: u64,
    position_millis: u64,
}

impl Untouched {
    fn of(products: &ProductHandles) -> Option<Self> {
        let projection = products.playback.current_projection()?;
        let view = &projection.view;
        (!view.queue_loading
            && !view.transport.desired_playing
            && products.playback.holds_own_queue())
        .then(|| Self {
            revision: view.queue.revision,
            position_millis: view.transport.position_millis,
        })
    }
}

/// Once at start: offers or restores the queue the start settings name. Another device's queue
/// is offered as Connect's review decides; restored by itself, it is continued paused from its
/// records. A server's queue is offered, or restored paused, when it stopped elsewhere than this
/// device's queue. Nothing replaces a queue touched since start.
pub(crate) async fn start(products: ProductHandles) {
    use crate::settings::{StartQueue, StartRestore};
    let mut updates = products.playback.updates.subscribe();
    let settled = tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            if let Some(start) = Untouched::of(&products) {
                return Some(start);
            }
            if (products.playback.current_projection())
                .is_some_and(|projection| !projection.view.queue_loading)
            {
                return None;
            }
            if updates.recv().await.is_err() {
                return None;
            }
        }
    })
    .await;
    let Ok(Some(untouched)) = settled else {
        return;
    };
    let stored = products.settings.file().load();
    let application = &stored.ui.application;
    if application.start_restore == StartRestore::Off {
        return;
    }
    match &application.start_queue {
        StartQueue::Own => {}
        StartQueue::Server { source } if server_name(&stored, source).is_some() => {
            start_from_server(&products, source, application.start_restore, untouched).await;
        }
        _ if application.start_restore == StartRestore::Automatic => {
            let _ = tokio::time::timeout(Duration::from_secs(20), products.connect.started()).await;
            let newest =
                (products.connect.continuable().into_iter()).max_by_key(|(_, clock)| *clock);
            if let Some((peer, clock)) = newest
                && Untouched::of(&products).as_ref() == Some(&untouched)
            {
                match products.connect.continue_recorded(&peer).await {
                    Ok(true) => products.connect.mark_offered(&peer, clock),
                    Ok(false) => {}
                    Err(error) => {
                        tracing::warn!(%error, "could not continue another device at start")
                    }
                }
            }
        }
        _ => {}
    }
}

/// Offers or restores the queue `source` keeps, when it stopped elsewhere than this device's.
async fn start_from_server(
    products: &ProductHandles,
    source: &str,
    restore: crate::settings::StartRestore,
    untouched: Untouched,
) {
    let Ok(client) = products.source.client(&library::SourceId::new(source)) else {
        return;
    };
    let Ok(Ok(Some(saved))) = tokio::time::timeout(SERVER_TIMEOUT, client.server_queue()).await
    else {
        return;
    };
    let Some(track) = saved.tracks.get(saved.current) else {
        return;
    };
    let uri = library::source_entity_uri(&library::SourceId::new(source), "track", track);
    let here = (products.playback.current_projection()).and_then(|projection| {
        let transport = &projection.view.transport;
        let current = transport.current.as_ref()?;
        Some((
            current.row.track.media_uri.clone(),
            transport.position_millis,
        ))
    });
    if let Some((current, position)) = &here
        && *current == uri
        && position.abs_diff(saved.position_millis) <= 5_000
    {
        return;
    }
    let id = HistoryId::Server {
        source: source.to_owned(),
    };
    if restore == crate::settings::StartRestore::Automatic {
        if Untouched::of(products).as_ref() == Some(&untouched)
            && let Err(error) = bring_back(products, id, false).await
        {
            tracing::warn!(%error, "could not restore the server's queue at start");
        }
        return;
    }
    let name = server_name(&products.settings.file().load(), source).unwrap_or_default();
    let track = (products.library)
        .tracks_by_uris(&[uri], &ReadCancellation::new())
        .await
        .ok()
        .and_then(|mut tracks| tracks.pop());
    let position = saved.position_millis.min(i64::MAX as u64) as i64;
    let subtitle = match &track {
        Some(track) => {
            crate::connect::stopped_at(&track.metadata.title, &track.metadata.artist, position)
        }
        None => saved_text(Some(&saved)),
    };
    products.connect.offer_server(crate::connect::Continuation {
        key: format!("server:{source}"),
        id,
        device: None,
        title: tr_with("Continue from {device}", &[("device", &name)]),
        subtitle,
        track,
    });
    // The offer goes once this device plays.
    let mut updates = products.playback.updates.subscribe();
    let connect = Arc::clone(&products.connect);
    let playback = Arc::clone(&products.playback);
    products.runtime.spawn(async move {
        loop {
            match updates.recv().await {
                Err(_) => return,
                _ if (playback.current_projection())
                    .is_some_and(|projection| projection.view.transport.desired_playing) =>
                {
                    connect.withdraw_server_offer();
                    return;
                }
                _ => {}
            }
        }
    });
}

/// Saves this device's queue to the servers the settings name as it changes song or pauses,
/// when every queued song is that server's. One save runs per server at a time.
pub(crate) fn follow_server_saves(products: &ProductHandles) {
    let mut updates = products.playback.updates.subscribe();
    let products = products.clone();
    let saving = Arc::new(parking_lot::Mutex::new(
        std::collections::HashSet::<String>::new(),
    ));
    products.runtime.clone().spawn(async move {
        let mut last: Option<(Option<library::TrackKey>, bool)> = None;
        loop {
            if updates.recv().await.is_err() {
                return;
            }
            let Some(projection) = products.playback.current_projection() else {
                continue;
            };
            let transport = &projection.view.transport;
            let now = (
                transport
                    .current
                    .as_ref()
                    .map(|current| current.row.track.track_key),
                transport.desired_playing,
            );
            let before = last.replace(now);
            let moved = before.is_some_and(|(track, playing)| {
                (track != now.0 && now.0.is_some()) || (playing && !now.1)
            });
            if !moved || !products.playback.holds_own_queue() {
                continue;
            }
            for source in products
                .settings
                .file()
                .load()
                .ui
                .application
                .server_queue_saves
                .clone()
            {
                if !saving.lock().insert(source.clone()) {
                    continue;
                }
                let products = products.clone();
                let saving = Arc::clone(&saving);
                products.runtime.clone().spawn(async move {
                    if let Err(error) = save_to_server(&products, source.clone()).await {
                        tracing::debug!(%error, %source, "the queue was not saved to the server");
                    }
                    saving.lock().remove(&source);
                });
            }
        }
    });
}

/// Saves the queue to the servers the settings name as Rufin quits, for a few seconds at most.
pub(crate) async fn save_on_quit(products: &ProductHandles) {
    if !products.playback.holds_own_queue() {
        return;
    }
    let sources = products
        .settings
        .file()
        .load()
        .ui
        .application
        .server_queue_saves
        .clone();
    let saves = sources
        .into_iter()
        .map(|source| save_to_server(products, source));
    let _ = tokio::time::timeout(
        Duration::from_secs(3),
        futures_util::future::join_all(saves),
    )
    .await;
}

/// One choice of whose queue Rufin offers or restores at start.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "bindings", derive(uniffi::Record))]
pub struct StartChoice {
    pub value: crate::settings::StartQueue,
    pub label: String,
    /// The source kind whose icon it shows, as in the source picker: local for this device,
    /// peer for the devices, the server's own kind for a server.
    pub kind: String,
    /// The heading this choice begins: "Devices" before the first device, "Servers" before the
    /// first server.
    pub heading: Option<String>,
}

/// A server this device's queue can be saved to as it plays.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "bindings", derive(uniffi::Record))]
pub struct ServerSave {
    pub source: String,
    pub title: String,
    pub enabled: bool,
}

/// One way of restoring the queue at start.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "bindings", derive(uniffi::Record))]
pub struct RestoreChoice {
    pub value: crate::settings::StartRestore,
    pub label: String,
}

/// What the "When Rufin starts" group shows, its text included: Restore queue first, then the
/// queue source, then the servers this device's queue is saved to.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "bindings", derive(uniffi::Record))]
pub struct StartSettings {
    pub title: String,
    pub restore_title: String,
    pub restore_subtitle: String,
    /// Off, Ask, Automatically.
    pub restore_choices: Vec<RestoreChoice>,
    pub restore: crate::settings::StartRestore,
    pub queue_title: String,
    pub choices: Vec<StartChoice>,
    pub selected: u32,
    /// The queue source means nothing while restoring is off.
    pub queue_enabled: bool,
    pub save_subtitle: String,
    pub saves: Vec<ServerSave>,
}

/// The start settings' choices: this device's queue, the newest device's, each paired device,
/// each server that keeps a queue. A device or server that is gone shows as the newest device.
pub fn start_settings(products: &ProductHandles) -> StartSettings {
    use crate::settings::{StartQueue, StartRestore};
    let stored = products.settings.file().load();
    let application = &stored.ui.application;
    let mut choices = vec![
        StartChoice {
            value: StartQueue::Own,
            label: tr("This device's queue"),
            kind: "local".to_owned(),
            heading: None,
        },
        StartChoice {
            value: StartQueue::Newest,
            label: tr("Newest from any device"),
            kind: "peer".to_owned(),
            heading: None,
        },
    ];
    let devices = products.connect.status().devices;
    for (index, device) in devices.iter().filter(|device| device.enrolled).enumerate() {
        choices.push(StartChoice {
            value: StartQueue::Device {
                device: device.id.clone(),
            },
            label: device.name.clone(),
            kind: "peer".to_owned(),
            heading: (index == 0).then(|| tr("Devices")),
        });
    }
    let servers = servers_of(&stored);
    for (index, (source, name, kind)) in servers.iter().enumerate() {
        choices.push(StartChoice {
            value: StartQueue::Server {
                source: source.to_string(),
            },
            label: name.clone(),
            kind: kind.clone(),
            heading: (index == 0).then(|| tr("Servers")),
        });
    }
    let selected = (choices.iter())
        .position(|choice| choice.value == application.start_queue)
        .unwrap_or(1) as u32;
    StartSettings {
        title: tr("When Rufin starts"),
        restore_title: tr("Restore queue"),
        restore_subtitle: tr("Restoring by itself always loads it paused"),
        restore_choices: [
            (StartRestore::Off, tr("Off")),
            (StartRestore::Ask, tr("Ask")),
            (StartRestore::Automatic, tr("Automatically")),
        ]
        .into_iter()
        .map(|(value, label)| RestoreChoice { value, label })
        .collect(),
        restore: application.start_restore,
        queue_title: tr("Queue source"),
        choices,
        selected,
        queue_enabled: application.start_restore != StartRestore::Off,
        save_subtitle: tr("On each track change and on quit, for other players to resume"),
        saves: servers
            .into_iter()
            .map(|(source, name, _)| ServerSave {
                enabled: application.server_queue_saves.contains(&source.to_string()),
                source: source.to_string(),
                title: tr_with("Save the queue to {server}", &[("server", &name)]),
            })
            .collect(),
    }
}
