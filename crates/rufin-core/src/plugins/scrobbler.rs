//! A scrobbler a plugin adds: one more account in the scrobbler's queue, sent to as Rufin's own
//! protocols are.

use std::sync::Arc;

use plugins::Place;
use reqwest::blocking::Client;
use serde::Deserialize;
use serde_json::json;

use super::Plugin;
use crate::scrobbling::{DeliveryError, Endpoint, Submission, SubmissionTrack};

pub(super) struct Added {
    plugin: Arc<Plugin>,
    runtime: tokio::runtime::Handle,
    /// What the person had set in its settings when this account was taken: an account held
    /// for its sign-in is tried again once any of it differs.
    set: Vec<String>,
}

impl Added {
    pub(super) fn new(plugin: Arc<Plugin>, runtime: tokio::runtime::Handle) -> Self {
        let stored = plugin.settings.load();
        let id = plugin.id();
        let set = vec![
            serde_json::to_string(&stored.plugins.values.get(id)).unwrap_or_default(),
            serde_json::to_string(&stored.plugins.secrets.get(id)).unwrap_or_default(),
        ];
        Self {
            plugin,
            runtime,
            set,
        }
    }
}

/// What `scrobble` answers. Nothing means every listen was taken.
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Answered {
    /// The listens it put off, by their place in what it was handed, counted from 1: they are
    /// sent again later.
    #[serde(default)]
    put_off: Vec<usize>,
    /// Why none was taken, when none was.
    #[serde(default)]
    failed: Option<Failed>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Failed {
    /// What is to be done about it.
    then: Then,
    #[serde(default)]
    reason: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Then {
    /// Send them again later.
    Retry,
    /// Its sign-in no longer works: they wait until its settings change.
    SignIn,
    /// It refuses them: they are dropped.
    Drop,
}

fn track(track: &SubmissionTrack) -> serde_json::Value {
    json!({
        "title": track.title,
        "artist": track.artist,
        "album": track.album,
        "duration": track.duration_millis as f64 / 1000.0,
        "musicbrainz_recording_id": track.musicbrainz_recording_id,
        "musicbrainz_release_track_id": track.musicbrainz_release_track_id,
    })
}

impl Endpoint for Added {
    fn submit(
        &self,
        _client: &Client,
        submission: &Submission,
    ) -> Result<Vec<usize>, DeliveryError> {
        match submission {
            Submission::NowPlaying(playing) => {
                // Being told what plays is a function it may leave out.
                let tells = self
                    .plugin
                    .instance()
                    .is_ok_and(|instance| instance.answers("scrobble_now_playing"));
                if tells {
                    self.runtime
                        .block_on(
                            self.plugin.call::<_, serde_json::Value>(
                                "scrobble_now_playing",
                                &track(playing),
                            ),
                        )
                        .map_err(DeliveryError::retry)?;
                }
                Ok(Vec::new())
            }
            Submission::Scrobbles(scrobbles) => {
                let listens: Vec<serde_json::Value> = scrobbles
                    .iter()
                    .map(|scrobble| {
                        let mut listen = track(&scrobble.track);
                        listen["started_at"] = json!(scrobble.started_at_unix_seconds);
                        listen
                    })
                    .collect();
                let answered: Option<Answered> = self
                    .runtime
                    .block_on(self.plugin.call(Place::Scrobbler.function(), &listens))
                    .map_err(DeliveryError::retry)?;
                let answered = answered.unwrap_or_default();
                match answered.failed {
                    None => Ok(answered
                        .put_off
                        .into_iter()
                        .filter_map(|place| place.checked_sub(1))
                        .collect()),
                    Some(failed) => Err(match failed.then {
                        Then::Retry => DeliveryError::retry(failed.reason),
                        Then::SignIn => DeliveryError::credential_blocked(failed.reason),
                        Then::Drop => DeliveryError::stop(failed.reason),
                    }),
                }
            }
        }
    }

    fn signed_in(&self) -> bool {
        true
    }

    fn credentials(&self) -> Vec<String> {
        self.set.clone()
    }
}
