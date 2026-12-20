//! What Rufin does, apart from drawing it and playing the samples. Every client runs this crate, so
//! a feature that is here is on GTK, Android, headless and the browser controller; a client only
//! shows it, in the way its platform asks.
//!
//! By what a person sees:
//!
//! - Library pages: `route` (which page), `view` (the rows behind it), `shown` (rows kept
//!   current), `filters`, `saved` (saved lists), `detail_links`, `menu` (what a row's menu
//!   offers), `artwork`, `sharing`.
//! - Playing: `playback` (the queue, transitions, outputs, the equalizer), `queue_history`,
//!   `open` (files opened from outside), `waveform`, `video_previews`, `lyrics`.
//! - Radio and mixes: `radio` (radio and Auto DJ picks), `stations` (internet radio stations),
//!   `mix`, `quick_mix`.
//! - Sources and files: `source` (signing in, scans, automatic artwork and lyrics downloads),
//!   `downloads` (keeping tracks offline, transcoded by their server or on this device when a
//!   format is chosen), `metadata` (tag edits and lookups), `album_release`,
//!   `analysis` (loudness, tempo and what else is measured from audio), `playlists`,
//!   `playlist_files`.
//! - Other devices and people: `connect` (Rufin Connect: pairing and sync), `room` (listening
//!   together), `presence` (Discord), `scrobbling`.
//! - The app itself: `settings`, `themes`, `backup`, `activity` (listening reports),
//!   `release_update`, `diagnostics` (the log), `feedback` (operation toasts), `about`.
//! - Plumbing: `app` (builds the owners), `runtime` (what clients and Rufin exchange),
//!   `features` (work that runs only while it is wanted), `paths`, `local_time`,
//!   `collection_context`.
#[cfg(feature = "bindings")]
uniffi::setup_scaffolding!();

pub mod about;
pub mod activity;
mod album_release;
mod analysis;
pub mod app;
pub mod artwork;
pub mod backup;
pub mod collection_context;
pub mod connect;
pub mod detail_links;
pub mod diagnostics;
pub mod downloads;
mod features;
pub mod feedback;
pub mod filters;
pub mod local_time;
pub mod mix;
pub mod paths;
pub mod playback;
pub mod plugins;
pub mod presence;
pub mod radio;
pub mod release_update;
pub mod room;
pub mod route;
pub mod runtime;
pub mod saved;
pub(crate) mod schedule;
pub mod scrobbling;
pub mod settings;
pub mod shown;
pub mod source;
pub mod stations;
pub mod themes;
pub mod video_previews;
pub mod view;
mod waveform;
pub use settings::SettingsHandle;

pub mod lyrics;
pub mod menu;

pub mod metadata;
pub mod open;
pub mod playlist_files;
pub mod playlists;
pub mod queue_history;
pub mod quick_mix;
pub mod sharing;

pub use playback::equalizer::{
    AutoEqHeadphone, EqCastFormat, EqEdit, EqPresetFormat, EqPresetSummary, EqSubscription, EqView,
    EqualizerPreferences,
};

pub(crate) fn string_error(error: impl std::fmt::Display) -> String {
    error.to_string()
}
