//! Handoff and casting between Rufin devices. Each device records its playback session and
//! queue; "Continue from" restores another device's queue here, and casting sends this
//! device's queue to another device, which streams its playback state back.
use super::{
    ConnectOwner, Control, Request, Session, Stream,
    records::{Copy as TrackCopy, Item, Records},
};
use crate::playback::state::ContinuedListen;
use crate::string_error;
use library::{QueuePlacement, QueueProvenance, QueueReorderTarget, QueueRepeatMode};
use rufin_connect::{
    media::PeerByteResponse,
    store::{self, Select},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{pin::Pin, sync::Arc};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWriteExt};

/// A queue entry as it leaves this device.
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct QueueItem {
    uri: String,
    copy: TrackCopy,
    provenance: QueueProvenance,
}

/// Where this device's playback stands: the current entry by its position in play order, as
/// the Store last saved it.
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct SessionValue {
    current: Option<(usize, QueueItem)>,
    position_ms: i64,
    /// When the session last changed, unix milliseconds.
    at: i64,
    queue_revision: String,
    /// The listen of the current entry as far as this device heard it.
    listen: Option<ContinuedListen>,
    /// Whether the device was playing it.
    #[serde(default)]
    playing: bool,
}

/// A device's session record with the clock of its row, which orders the sessions of all
/// devices however their wall clocks differ.
#[derive(Clone)]
pub(super) struct Recorded {
    pub(super) value: SessionValue,
    pub(super) clock: i64,
}

#[derive(Serialize, Deserialize)]
struct QueueValue {
    revision: String,
    items: Vec<QueueItem>,
    order: Vec<u32>,
    repeat: QueueRepeatMode,
    shuffle: bool,
    auto_dj: bool,
}

/// This device's queue for another device to play. With a placement the items go into the
/// receiver's queue there; without one they replace it at the position.
#[derive(Serialize, Deserialize)]
pub(super) struct Cast {
    items: Vec<QueueItem>,
    order: Vec<u32>,
    current: usize,
    position_ms: i64,
    playing: bool,
    repeat: QueueRepeatMode,
    shuffle: bool,
    auto_dj: bool,
    placement: Option<QueuePlacement>,
    target: Option<QueueReorderTarget>,
    listen: Option<ContinuedListen>,
    /// The rate the queue played at; the receiver keeps its own without one.
    rate: Option<f64>,
}

#[derive(Serialize, Deserialize)]
pub(super) struct QueuePage {
    rows: Vec<(usize, QueueItem)>,
    total: u64,
    window_offset: u64,
}

/// One frame of a receiver's playback state; a frame goes out when it changes.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Observed {
    pub(crate) current: Option<usize>,
    pub(crate) state: playback::TransportStatus,
    /// Whether the receiver is to play, also while its track buffers.
    pub(crate) playing: bool,
    pub(crate) position_ms: u64,
    pub(crate) duration_ms: u64,
    pub(crate) volume: f64,
    pub(crate) muted: bool,
    pub(crate) repeat: playback::QueueRepeatMode,
    pub(crate) shuffle: bool,
    pub(crate) auto_dj: bool,
    pub(crate) revision: u64,
    pub(crate) total: usize,
    pub(crate) rate: f64,
}

/// The playback state frames of a receiver.
pub(crate) struct Observing {
    lines: tokio::io::Lines<tokio::io::BufReader<Pin<Box<dyn AsyncRead + Send + Unpin>>>>,
}

impl Observing {
    /// The next frame; none when the receiver ended the stream.
    pub(crate) async fn next(&mut self) -> Result<Option<Observed>, String> {
        match self.lines.next_line().await.map_err(string_error)? {
            Some(line) => serde_json::from_str(&line).map(Some).map_err(string_error),
            None => Ok(None),
        }
    }
}

/// A queue this device is offered to continue: another device's session, or the queue a
/// server keeps. Clients show it once for each `key`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "bindings", derive(uniffi::Record))]
pub struct Continuation {
    pub key: String,
    pub id: crate::queue_history::HistoryId,
    /// The device offered, for its row in the device list.
    pub device: Option<String>,
    pub title: String,
    pub subtitle: String,
    /// This library's copy of the song it stopped at, whose cover stands for it.
    pub track: Option<library::TrackView>,
}

/// What another device of the profile plays or last played, for the device list.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "bindings", derive(uniffi::Record))]
pub struct DeviceSession {
    pub device: String,
    pub title: String,
    pub subtitle: String,
    pub playing: bool,
    pub reachable: bool,
    pub track: Option<library::TrackView>,
}

impl Records {
    pub(super) async fn load_sessions(&self) -> Result<(), String> {
        self.remember_sessions(
            self.store
                .bodies("session:")
                .await
                .map_err(string_error)?
                .into_iter()
                .map(|row| {
                    let clock = row.clock;
                    (row.id, row.value.map(|value| (value, clock)))
                })
                .collect(),
        );
        Ok(())
    }

    /// Keeps the stored session records by device with their clocks; a record without a value
    /// is gone.
    pub(super) fn remember_sessions(&self, rows: Vec<(String, Option<(Value, i64)>)>) {
        if rows.is_empty() {
            return;
        }
        self.sessions.send_modify(|sessions| {
            for (id, row) in rows {
                let Some(device) = id.strip_prefix("session:") else {
                    continue;
                };
                let recorded = row.and_then(|(value, clock)| {
                    Some(Recorded {
                        value: serde_json::from_value(value).ok()?,
                        clock,
                    })
                });
                match recorded {
                    Some(recorded) => sessions.insert(device.to_owned(), recorded),
                    None => sessions.remove(device),
                };
            }
        });
    }

    /// This device's queue and session records as the Store last saved them. Unless `entries`
    /// changed, the queue keeps the revision its session last recorded.
    pub(super) async fn session_changes(
        &self,
        entries: bool,
    ) -> Result<Vec<store::Change>, String> {
        let auto_dj = self.owner()?.settings.file().load().ui.auto_dj_enabled;
        let recorded = (self.sessions.borrow().get(&self.device))
            .filter(|_| !entries)
            .map(|session| session.value.queue_revision.clone());
        let queue = (self.catalog.restore_queue(recorded.is_some()).await).map_err(string_error)?;
        let revision = (recorded.map(Ok))
            .unwrap_or_else(|| store::digest(&(&queue.entries, &queue.order)))
            .map_err(string_error)?;
        let ids = [
            format!("queue:{}", self.device),
            format!("session:{}", self.device),
        ];
        // The queue's value is encoded when it is sent.
        let shape = (&revision, queue.repeat_mode, queue.shuffled, auto_dj);
        let mut items = vec![Item::digested(ids[0].clone(), None, &(), &shape)?];
        let mut current = None;
        if let Some(row) = queue.rows.first() {
            let item = self
                .items_of(vec![(row.track.clone(), row.provenance.clone())])
                .await?
                .pop();
            current = item.map(|item| (row.position, item));
        }
        let playback = Arc::clone(&self.owner()?.playback);
        let listen = match current {
            Some(_) => playback.current_listen().await,
            None => None,
        };
        let playing = current.is_some()
            && (playback.current_projection())
                .is_some_and(|projection| projection.view.transport.desired_playing);
        let session = SessionValue {
            current,
            position_ms: queue.progress_millis,
            at: now_millis(),
            queue_revision: revision,
            listen,
            playing,
        };
        // A session that did not move keeps the time it last changed. While it plays its
        // position moves on its own and is not recorded: it pauses, stops or changes song.
        let digest = (
            session
                .current
                .as_ref()
                .map(|(position, item)| (position, &item.uri)),
            (!playing).then_some(session.position_ms),
            &session.queue_revision,
            playing,
        );
        items.push(Item::digested(ids[1].clone(), None, &session, &digest)?);
        self.diff(items, Select::Ids(&ids), false).await
    }

    /// This device's queue record as it leaves the device.
    pub(super) async fn queue_item(&self) -> Result<Item, String> {
        let auto_dj = self.owner()?.settings.file().load().ui.auto_dj_enabled;
        let queue = self
            .catalog
            .restore_queue(false)
            .await
            .map_err(string_error)?;
        let revision = store::digest(&(&queue.entries, &queue.order)).map_err(string_error)?;
        let shape = (&revision, queue.repeat_mode, queue.shuffled, auto_dj);
        let value = QueueValue {
            revision: revision.clone(),
            items: self.queue_items(&queue.entries).await?,
            order: queue.order.to_vec(),
            repeat: queue.repeat_mode,
            shuffle: queue.shuffled,
            auto_dj,
        };
        Item::digested(format!("queue:{}", self.device), None, &value, &shape)
    }

    async fn queue_items(&self, entries: &[library::QueueEntry]) -> Result<Vec<QueueItem>, String> {
        let tracks = self.queue_tracks(entries).await?;
        let tracks = entries
            .iter()
            .map(|entry| {
                let track = tracks
                    .get(&entry.track_key)
                    .cloned()
                    .ok_or("The current track is unavailable")?;
                Ok((track, entry.provenance.clone()))
            })
            .collect::<Result<Vec<_>, String>>()?;
        self.items_of(tracks).await
    }

    /// Queue items of the entries whose track the Store holds, as the queue panel shows them.
    async fn shown_items(
        &self,
        entries: Vec<library::QueueEntry>,
    ) -> Result<Vec<QueueItem>, String> {
        let tracks = self.queue_tracks(&entries).await?;
        let shown = entries
            .into_iter()
            .filter_map(|entry| Some((tracks.get(&entry.track_key)?.clone(), entry.provenance)))
            .collect();
        self.items_of(shown).await
    }

    /// The tracks of `entries` the Store holds, by key.
    async fn queue_tracks(
        &self,
        entries: &[library::QueueEntry],
    ) -> Result<std::collections::HashMap<library::TrackKey, library::TrackView>, String> {
        let mut keys = entries
            .iter()
            .map(|entry| entry.track_key)
            .collect::<Vec<_>>();
        keys.sort_unstable();
        keys.dedup();
        let mut tracks = std::collections::HashMap::with_capacity(keys.len());
        for page in keys.chunks(library::QUEUE_CONTEXT_LIMIT) {
            tracks.extend(
                self.catalog
                    .tracks(page, &library::ReadCancellation::new())
                    .await
                    .map_err(string_error)?
                    .into_iter()
                    .map(|track| (track.track_key, track)),
            );
        }
        Ok(tracks)
    }

    async fn items_of(
        &self,
        tracks: Vec<(library::TrackView, QueueProvenance)>,
    ) -> Result<Vec<QueueItem>, String> {
        let portable = self
            .portable(
                &tracks
                    .iter()
                    .map(|(track, _)| track.media_uri.clone())
                    .collect::<Vec<_>>(),
            )
            .await?;
        Ok(tracks
            .into_iter()
            .map(|(track, provenance)| QueueItem {
                uri: portable
                    .get(&track.media_uri)
                    .cloned()
                    .unwrap_or(track.media_uri),
                copy: TrackCopy {
                    title: track.metadata.title,
                    artist: track.metadata.artist,
                    album: track.metadata.album,
                    duration_ms: track.metadata.duration_millis,
                },
                provenance,
            })
            .collect())
    }

    /// Queue entries of items, with tracks this device does not hold written from their copy.
    async fn entries(&self, items: Vec<QueueItem>) -> Result<Vec<library::QueueEntry>, String> {
        let uris = self
            .local_all(
                &items
                    .iter()
                    .map(|item| item.uri.clone())
                    .collect::<Vec<_>>(),
            )
            .await?;
        let load = library::QueueLoad::items(
            items
                .into_iter()
                .zip(uris)
                .map(|(item, uri)| {
                    (
                        library::TrackReference::direct(
                            uri,
                            item.copy.title,
                            item.copy.artist,
                            item.copy.album,
                            item.copy.duration_ms,
                        ),
                        item.provenance,
                    )
                })
                .collect(),
        );
        Ok(self
            .catalog
            .queue_entries(load, None)
            .await
            .map_err(string_error)?
            .entries)
    }

    /// The queue another device recorded, at its session's position; none when it recorded
    /// no current entry.
    async fn queue_of(&self, device: &str) -> Result<Option<Cast>, String> {
        let Some((current, session)) =
            self.sessions.borrow().get(device).and_then(|session| {
                Some((session.value.current.as_ref()?.0, session.value.clone()))
            })
        else {
            return Ok(None);
        };
        let Some(queue) = self
            .store
            .bodies(&format!("queue:{device}"))
            .await
            .map_err(string_error)?
            .pop()
            .and_then(|row| serde_json::from_value::<QueueValue>(row.value?).ok())
            .filter(|queue| queue.revision == session.queue_revision)
        else {
            return Ok(None);
        };
        Ok(Some(Cast {
            items: queue.items,
            order: queue.order,
            current,
            position_ms: session.position_ms,
            playing: false,
            repeat: queue.repeat,
            shuffle: queue.shuffle,
            auto_dj: queue.auto_dj,
            placement: None,
            target: None,
            listen: session.listen,
            rate: None,
        }))
    }
}

/// What another device of this profile last played, as its session and queue records say.
pub(crate) struct DeviceQueue {
    pub device: String,
    pub name: String,
    /// The song it stopped at, its place in play order and how many songs the queue holds.
    pub title: String,
    pub current: usize,
    pub total: usize,
    pub provenances: Vec<QueueProvenance>,
    /// This library's copy of that song.
    pub track: Option<library::TrackKey>,
    /// When its session last changed, in unix milliseconds.
    pub at: i64,
}

impl ConnectOwner {
    /// What each other device of this profile last played, newest first: nothing while
    /// Connect is off.
    pub(crate) async fn device_queues(&self) -> Vec<DeviceQueue> {
        let Some(session) = self.session() else {
            return Vec::new();
        };
        let records = Arc::clone(&session.records);
        let sessions = (records.sessions.borrow().iter())
            .map(|(device, session)| (device.clone(), session.value.at))
            .collect::<Vec<_>>();
        let mut queues = Vec::new();
        for (device, at) in sessions {
            let Some(name) = records.devices().remove(&device) else {
                continue;
            };
            let Ok(Some(cast)) = records.queue_of(&device).await else {
                continue;
            };
            let Some(item) = (cast.order.get(cast.current))
                .and_then(|member| cast.items.get(*member as usize))
                .cloned()
            else {
                continue;
            };
            let title = item.copy.title.clone();
            let total = cast.items.len();
            let provenances = (cast.items.iter())
                .map(|item| item.provenance.clone())
                .collect();
            let track = (records.entries(vec![item]).await.ok())
                .and_then(|entries| entries.first().map(|entry| entry.track_key));
            queues.push(DeviceQueue {
                device,
                name,
                title,
                current: cast.current,
                total,
                provenances,
                track,
                at,
            });
        }
        queues.sort_by_key(|queue| std::cmp::Reverse(queue.at));
        queues
    }

    /// Reviews the Continue offer and the device list as the session records, the devices, the
    /// start settings, or whether this device plays or holds its own queue change.
    pub(super) fn follow_sessions(self: &Arc<Self>, session: &Session) {
        let mut sessions = session.records.sessions.subscribe();
        let mut updates = self.playback.updates.subscribe();
        let reviews = Arc::clone(&self.reviews);
        let weak = Arc::downgrade(self);
        self.runtime
            .spawn(session.stop.clone().run_until_cancelled_owned(async move {
                let mut busy = None;
                loop {
                    let Some(owner) = weak.upgrade() else { return };
                    owner.review().await;
                    drop(owner);
                    loop {
                        tokio::select! {
                            changed = sessions.changed() => if changed.is_err() {
                                return;
                            } else {
                                break;
                            },
                            () = reviews.notified() => break,
                            update = updates.recv() => {
                                let Some(owner) = weak.upgrade() else { return };
                                if update.is_err() {
                                    return;
                                }
                                let now = owner.busy();
                                if std::mem::replace(&mut busy, Some(now)) != Some(now) {
                                    break;
                                }
                            }
                        }
                    }
                }
            }));
    }

    /// This device plays, casts to another, or follows a room: it is offered nothing.
    fn busy(&self) -> bool {
        !self.playback.holds_own_queue()
            || (self.playback.current_projection())
                .is_some_and(|projection| projection.view.transport.desired_playing)
    }

    /// The devices whose session this device may continue, with their clocks: another trusted
    /// device's stopped session, newer than this device's own, from the devices the start
    /// setting names.
    pub(crate) fn continuable(&self) -> Vec<(String, i64)> {
        let Some(session) = self.session() else {
            return Vec::new();
        };
        let records = &session.records;
        let devices = records.devices();
        let start = self
            .settings
            .file()
            .load()
            .ui
            .application
            .start_queue
            .clone();
        let named = match start {
            crate::settings::StartQueue::Own | crate::settings::StartQueue::Server { .. }
                if self.start_choice_exists(&start, &devices) =>
            {
                return Vec::new();
            }
            crate::settings::StartQueue::Device { device } if devices.contains_key(&device) => {
                Some(device)
            }
            _ => None,
        };
        let reachable = self.reachable();
        let sessions = records.sessions.borrow();
        let own = (sessions.get(&records.device)).map_or(i64::MIN, |own| own.clock);
        sessions
            .iter()
            .filter(|(device, recorded)| {
                **device != records.device
                    && devices.contains_key(*device)
                    && named.as_ref().is_none_or(|named| named == *device)
                    && recorded.value.current.is_some()
                    && !(recorded.value.playing && reachable.contains(*device))
                    && recorded.clock > own
            })
            .map(|(device, recorded)| (device.clone(), recorded.clock))
            .collect()
    }

    /// Whether the device or server a start setting names is still there; one that is gone
    /// reads as the newest device.
    pub(crate) fn start_choice_exists(
        &self,
        start: &crate::settings::StartQueue,
        devices: &std::collections::BTreeMap<String, String>,
    ) -> bool {
        match start {
            crate::settings::StartQueue::Own | crate::settings::StartQueue::Newest => true,
            crate::settings::StartQueue::Device { device } => devices.contains_key(device),
            crate::settings::StartQueue::Server { source } => {
                crate::queue_history::server_name(&self.settings.file().load(), source).is_some()
            }
        }
    }

    fn reachable(&self) -> std::collections::HashSet<String> {
        (self.status.borrow().devices.iter())
            .filter(|device| device.reachable)
            .map(|device| device.id.clone())
            .collect()
    }

    /// Decides the Continue offer and the device list. The newest continuable session not
    /// offered before is offered, once; an offer goes when this device plays or its session
    /// changes. A server's offer, which the start rule makes, goes when this device plays.
    pub(super) async fn review(&self) {
        let _review = self.review.lock().await;
        let Some(session) = self.session() else {
            return;
        };
        let records = Arc::clone(&session.records);
        let busy = self.busy();
        let ask = self.settings.file().load().ui.application.start_restore
            == crate::settings::StartRestore::Ask;
        let continuable = if ask { self.continuable() } else { Vec::new() };
        let newest = continuable.iter().max_by_key(|(_, clock)| *clock).cloned();
        let current = self.status.borrow().continuation.clone();
        let offered = self.device_config().offered;
        let devices = records.devices();
        let sessions = records.sessions.borrow().clone();
        let mut raised = None;
        let continuation = if busy {
            None
        } else if let Some((device, clock)) =
            newest.filter(|(device, clock)| offered.get(device).is_none_or(|seen| seen < clock))
        {
            raised = Some((device.clone(), clock));
            let recorded = sessions.get(&device);
            let item = recorded.and_then(|recorded| recorded.value.current.clone());
            match item {
                Some((_, item)) => {
                    let track = records.local_track(&item.uri).await;
                    let (title, artist) = song(&item.copy, track.as_ref());
                    Some(Continuation {
                        key: format!("{device}@{clock}"),
                        id: crate::queue_history::HistoryId::Device {
                            peer: device.clone(),
                        },
                        title: localization::tr_with(
                            "Continue from {device}",
                            &[("device", devices.get(&device).map_or("", String::as_str))],
                        ),
                        subtitle: stopped_at(
                            title,
                            artist,
                            recorded.map_or(0, |recorded| recorded.value.position_ms),
                        ),
                        device: Some(device),
                        track,
                    })
                }
                None => None,
            }
        } else {
            current.filter(|offer| match &offer.device {
                None => true,
                Some(device) => continuable.iter().any(|(other, clock)| {
                    other == device && offer.key == format!("{device}@{clock}")
                }),
            })
        };
        if let Some((device, clock)) = raised
            && let Err(error) = self.save(|config| {
                config.offered.insert(device, clock);
            })
        {
            tracing::warn!(%error, "Connect could not keep the offered session");
        }
        let reachable = self.reachable();
        let offered_device = continuation.as_ref().and_then(|offer| offer.device.clone());
        let mut list = Vec::new();
        for (device, recorded) in &sessions {
            let (Some(name), Some((_, item))) = (devices.get(device), &recorded.value.current)
            else {
                continue;
            };
            if *device == records.device {
                continue;
            }
            let online = reachable.contains(device);
            let playing = recorded.value.playing && online;
            let state = if playing {
                localization::tr("Playing")
            } else if !online {
                localization::tr("Offline")
            } else {
                crate::queue_history::when_text(recorded.value.at)
            };
            let track = records.local_track(&item.uri).await;
            let title = song(&item.copy, track.as_ref()).0.to_owned();
            list.push((
                (
                    offered_device.as_ref() != Some(device),
                    std::cmp::Reverse(recorded.clock),
                ),
                DeviceSession {
                    device: device.clone(),
                    title,
                    subtitle: localization::tr_with(
                        "{device} · {state}",
                        &[("device", name), ("state", &state)],
                    ),
                    playing,
                    reachable: online,
                    track,
                },
            ));
        }
        list.sort_by_key(|(order, _)| *order);
        let list = list
            .into_iter()
            .map(|(_, session)| session)
            .collect::<Vec<_>>();
        self.status.send_if_modified(|status| {
            let changed = status.continuation != continuation || status.sessions != list;
            status.continuation = continuation;
            status.sessions = list;
            changed
        });
    }

    /// Offers the queue a server keeps, until this device plays.
    pub(crate) fn offer_server(&self, offer: Continuation) {
        if self.busy() {
            return;
        }
        self.status
            .send_modify(|status| status.continuation = Some(offer));
    }

    /// A server's offer goes once this device plays.
    pub(crate) fn withdraw_server_offer(&self) {
        self.status.send_if_modified(|status| {
            let server = (status.continuation.as_ref()).is_some_and(|offer| offer.device.is_none());
            if server {
                status.continuation = None;
            }
            server
        });
    }

    /// Marks a device's session as offered, so a start rule that continued it raises no offer.
    pub(crate) fn mark_offered(&self, device: &str, clock: i64) {
        if let Err(error) = self.save(|config| {
            config.offered.insert(device.to_owned(), clock);
        }) {
            tracing::warn!(%error, "Connect could not keep the offered session");
        }
        self.reviews.notify_one();
    }

    /// Continues another device's session from its records alone, paused: the device is not
    /// asked, so a device that plays after all is never paused. False when it recorded nothing.
    pub(crate) async fn continue_recorded(&self, peer: &str) -> Result<bool, String> {
        let records = Arc::clone(&self.active()?.records);
        let Some(cast) = records.queue_of(peer).await? else {
            return Ok(false);
        };
        self.receive_cast(Cast {
            playing: false,
            ..cast
        })
        .await?;
        Ok(true)
    }

    /// Takes over another device's queue at its position. A device online pauses and hands
    /// its playback over as it stopped; one away is continued from its records here. False
    /// when that device has nothing to continue.
    pub(crate) async fn continue_from(&self, peer: &str, playing: bool) -> Result<bool, String> {
        let records = Arc::clone(&self.active()?.records);
        // A device not known to be reachable gets a moment to answer, not the half minute a
        // connection may take: one that is away is continued from its records at once.
        let reachable = (self.status.borrow().devices.iter())
            .any(|device| device.id == peer && device.reachable);
        let asked = self.request(peer, Request::Handoff);
        let handed = match reachable {
            true => asked.await,
            false => (tokio::time::timeout(std::time::Duration::from_secs(3), asked).await)
                .unwrap_or_else(|_| Err(String::new())),
        };
        let cast = match handed {
            Ok(answer) => serde_json::from_value::<Option<Cast>>(answer).map_err(string_error)?,
            Err(_) => records.queue_of(peer).await?,
        };
        let Some(cast) = cast else {
            return Ok(false);
        };
        self.receive_cast(Cast { playing, ..cast }).await?;
        Ok(true)
    }

    pub(super) async fn answer_handoff(&self) -> Result<Option<Cast>, String> {
        let playback = Arc::clone(&self.playback);
        let queue = tokio::task::spawn_blocking(move || playback.hand_off())
            .await
            .map_err(string_error)??;
        if queue.current_index.is_none() || queue.entries.is_empty() {
            return Ok(None);
        }
        self.cast_of(&queue, false, None).await.map(Some)
    }

    /// Plays `queue` on another device: from its current entry at its position, or at
    /// `placement` in the receiver's queue.
    pub(crate) async fn cast(
        &self,
        peer: &str,
        queue: &library::QueueRestore,
        playing: bool,
        placement: Option<(QueuePlacement, Option<QueueReorderTarget>)>,
    ) -> Result<(), String> {
        let cast = self.cast_of(queue, playing, placement).await?;
        self.request(peer, Request::Cast(cast)).await.map(drop)
    }

    async fn cast_of(
        &self,
        queue: &library::QueueRestore,
        playing: bool,
        placement: Option<(QueuePlacement, Option<QueueReorderTarget>)>,
    ) -> Result<Cast, String> {
        let records = Arc::clone(&self.active()?.records);
        let (placement, target) = placement.unzip();
        // The receiver that takes the queue over at its position carries on its listen.
        let listen = match placement {
            None => self.playback.current_listen().await,
            Some(_) => None,
        };
        let settings = &self.settings.file().load().ui;
        Ok(Cast {
            items: records.queue_items(&queue.entries).await?,
            order: queue.order.to_vec(),
            current: queue.current_index.unwrap_or_default(),
            position_ms: queue.progress_millis,
            playing,
            repeat: queue.repeat_mode,
            shuffle: queue.shuffled,
            auto_dj: settings.auto_dj_enabled,
            placement,
            target: target.flatten(),
            listen,
            rate: Some(settings.playback.playback_rate),
        })
    }

    pub(super) async fn receive_cast(&self, cast: Cast) -> Result<(), String> {
        let records = Arc::clone(&self.active()?.records);
        let entries = records.entries(cast.items).await?;
        let playback = Arc::clone(&self.playback);
        let Some(placement) = cast.placement else {
            // A room keeps its own rate and Auto DJ: the queue only goes into it.
            let in_room = playback.in_room();
            // It plays at the rate the queue played at, which the player reads as committed.
            if let Some(rate) = cast.rate.filter(|_| !in_room) {
                self.settings.file().edit(|stored| {
                    stored.ui.playback.playback_rate = rate;
                    Ok(())
                })?;
            }
            playback
                .continue_queue(
                    library::QueueRestore {
                        entries: entries.into(),
                        order: cast.order.into(),
                        current_index: Some(cast.current),
                        progress_millis: cast.position_ms,
                        repeat_mode: cast.repeat,
                        shuffled: cast.shuffle,
                        ..Default::default()
                    },
                    cast.playing,
                    cast.listen,
                )
                .await?;
            if in_room {
                return Ok(());
            }
            return tokio::task::spawn_blocking(move || playback.send_cast_auto_dj(cast.auto_dj))
                .await
                .map_err(string_error);
        };
        let input = library::QueueLoad::Captured(entries.into());
        tokio::task::spawn_blocking(move || match cast.target {
            Some(target) => playback.insert_load(input, target),
            None => playback.play_selection(
                crate::playback::PlayRequest::from_input(input, placement)
                    .with_anchor_index(cast.current),
            ),
        })
        .await
        .map_err(string_error)
    }

    pub(crate) async fn control(&self, peer: &str, command: Control) -> Result<(), String> {
        self.request(peer, Request::Control { command })
            .await
            .map(drop)
    }

    /// Another device's whole queue in play order, as its queue panel shows it, as queue
    /// entries of this device.
    pub(crate) async fn queue(&self, peer: &str) -> Result<Vec<library::QueueEntry>, String> {
        let records = Arc::clone(&self.active()?.records);
        let items: Vec<QueueItem> =
            serde_json::from_value(self.request(peer, Request::Queue).await?)
                .map_err(string_error)?;
        records.entries(items).await
    }

    pub(super) async fn answer_queue(&self) -> Result<Vec<QueueItem>, String> {
        let records = Arc::clone(&self.active()?.records);
        records
            .shown_items(self.playback.queue_entries().await?)
            .await
    }

    /// A page of another device's queue, as queue items of this device.
    pub(crate) async fn queue_page(
        &self,
        peer: &str,
        offset: u64,
        limit: u32,
        filter: String,
    ) -> Result<(Vec<(usize, library::QueueEntry)>, u64, u64), String> {
        let records = Arc::clone(&self.active()?.records);
        let page: QueuePage = serde_json::from_value(
            self.request(
                peer,
                Request::QueuePage {
                    offset,
                    limit,
                    filter,
                },
            )
            .await?,
        )
        .map_err(string_error)?;
        let (positions, items): (Vec<_>, Vec<_>) = page.rows.into_iter().unzip();
        let entries = records.entries(items).await?;
        Ok((
            positions.into_iter().zip(entries).collect(),
            page.total,
            page.window_offset,
        ))
    }

    pub(super) async fn answer_queue_page(
        &self,
        offset: u64,
        limit: u32,
        filter: String,
    ) -> Result<QueuePage, String> {
        let records = Arc::clone(&self.active()?.records);
        let page = self
            .playback
            .receiver_queue_page(offset, limit, filter)
            .await?;
        let positions = page.rows.iter().map(|row| row.position).collect::<Vec<_>>();
        let items = records
            .items_of(
                page.rows
                    .iter()
                    .map(|row| (row.track.clone(), row.provenance.clone()))
                    .collect(),
            )
            .await?;
        Ok(QueuePage {
            rows: positions.into_iter().zip(items).collect(),
            total: page.total,
            window_offset: page.window_offset,
        })
    }

    /// Streams another device's playback state.
    pub(crate) async fn observe(&self, peer: &str) -> Result<Observing, String> {
        let network = self
            .network
            .lock()
            .await
            .clone()
            .ok_or_else(|| localization::tr("Connect is not enabled"))?;
        let response = network
            .stream_request(
                peer,
                serde_json::to_vec(&Stream::Observe).map_err(string_error)?,
            )
            .await
            .map_err(string_error)?;
        Ok(Observing {
            lines: tokio::io::BufReader::new(response.reader).lines(),
        })
    }

    /// This device's playback state for a device that casts here: one line per change, until
    /// that device closes the stream or Connect stops.
    pub(super) fn observed(&self) -> Result<PeerByteResponse, String> {
        let session = self.active()?;
        let (mut frames, reader) = tokio::io::duplex(4096);
        let mut updates = self.playback.updates.subscribe();
        let playback = Arc::downgrade(&self.playback);
        self.runtime
            .spawn(session.stop.clone().run_until_cancelled_owned(async move {
                let mut sent: Option<Observed> = None;
                while let Ok(projection) = updates.recv().await {
                    let Some(playback) = playback.upgrade() else {
                        return;
                    };
                    let frame = playback.observed(projection.as_ref());
                    let seeked = projection.as_ref().is_some_and(|projection| {
                        projection.notices.iter().any(|notice| {
                            matches!(notice, playback::PlaybackNotice::PositionDiscontinuity(_))
                        })
                    });
                    let unchanged = sent.as_ref().is_some_and(|sent| {
                        Observed {
                            position_ms: frame.position_ms,
                            ..sent.clone()
                        } == frame
                    });
                    if unchanged && !seeked {
                        continue;
                    }
                    let Ok(mut line) = serde_json::to_vec(&frame) else {
                        return;
                    };
                    line.push(b'\n');
                    if frames.write_all(&line).await.is_err() {
                        return;
                    }
                    sent = Some(frame);
                }
            }));
        Ok(PeerByteResponse {
            metadata: Value::Null,
            reader: Box::pin(reader),
        })
    }
}

/// "Song · Artist · at 1:47": what a session stopped at, and where.
/// A song another device recorded, by this device's own copy of it when it has one: the other
/// may not know it yet, as one that has not read its library.
fn song<'a>(copy: &'a TrackCopy, track: Option<&'a library::TrackView>) -> (&'a str, &'a str) {
    match track {
        Some(track) => (&track.metadata.title, &track.metadata.artist),
        None => (&copy.title, &copy.artist),
    }
}

pub(crate) fn stopped_at(title: &str, artist: &str, position_ms: i64) -> String {
    let at = crate::settings::presentation::format_duration((position_ms.max(0) / 1000) as u32);
    let song = match artist.is_empty() {
        true => title.to_owned(),
        false => localization::tr_with(
            "{title} · {artist}",
            &[("title", title), ("artist", artist)],
        ),
    };
    localization::tr_with("{song} · at {time}", &[("song", &song), ("time", &at)])
}

fn now_millis() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| time.as_millis() as i64)
}
