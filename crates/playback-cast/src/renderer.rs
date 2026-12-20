//! A renderer that plays an address Rufin's relay serves: a Google Cast receiver, or one a
//! plugin drives, such as MPD. Rufin keeps the queue and decides what plays; the renderer
//! loads the address, and reports where it is.

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::time::Duration;

use playback::RemoteOutput;

/// What a renderer is asked to play.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RendererMedia {
    pub url: String,
    pub content_type: String,
    /// Where in it to start, when the address plays from its own start.
    pub start_seconds: Option<f64>,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub picture: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RendererState {
    Idle,
    Buffering,
    Playing,
    Paused,
    /// It played to the end of what it loaded.
    Ended,
}

/// Where a renderer is, as it reports.
#[derive(Clone, Debug, PartialEq)]
pub struct RendererStatus {
    pub state: RendererState,
    pub position_seconds: Option<f64>,
    pub duration_seconds: Option<f64>,
    pub volume: Option<f64>,
    /// The address it plays; none when it does not say.
    pub url: Option<String>,
}

/// A renderer something other than Rufin drives, such as a plugin: asked to act, and asked
/// where it is twice a second while it is the output.
pub trait Renderer: Send + Sync {
    fn load(&self, media: &RendererMedia) -> Result<(), String>;
    fn play(&self) -> Result<(), String>;
    fn pause(&self) -> Result<(), String>;
    fn stop(&self) -> Result<(), String>;
    fn seek(&self, seconds: f64) -> Result<(), String>;
    fn volume(&self, volume: f64) -> Result<(), String>;
    fn status(&self) -> Result<RendererStatus, String>;
}

/// A renderer an outside driver offers as an output: what the pickers show, where it is on
/// the network (so the relay serves from an address it reaches), and the renderer.
#[derive(Clone)]
pub struct AddedOutput {
    pub output: RemoteOutput,
    pub address: SocketAddr,
    pub renderer: Arc<dyn Renderer>,
}

impl std::fmt::Debug for AddedOutput {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        (formatter.debug_struct("AddedOutput"))
            .field("output", &self.output)
            .field("address", &self.address)
            .finish_non_exhaustive()
    }
}

/// Gives the outputs outside drivers offer now.
pub type AddedOutputs = dyn Fn() -> Vec<AddedOutput> + Send + Sync;

/// What a renderer reports, in the order the controller reads it.
pub(crate) enum Report {
    Connected,
    Disconnected,
    Volume(f64),
    Position(f64),
    Duration(f64),
    State(RendererState),
    Source(String),
    Stopped,
    Error(String),
    OperationFailed(String),
}

/// What the controller asks a device.
pub(crate) trait Device: Send + Sync {
    fn load(&self, media: &RendererMedia) -> Result<(), String>;
    fn resume(&self) -> Result<(), String>;
    fn pause(&self) -> Result<(), String>;
    fn stop(&self) -> Result<(), String>;
    fn seek(&self, seconds: f64) -> Result<(), String>;
    fn change_volume(&self, volume: f64) -> Result<(), String>;
    fn disconnect(&self);
}

/// How often a driven renderer is asked where it is.
const STATUS_INTERVAL: Duration = Duration::from_millis(500);

/// A driven renderer as a device: its status is asked on a thread of its own, which reports
/// what changed, as a receiver's own messages are reported.
pub(crate) struct Driven {
    renderer: Arc<dyn Renderer>,
    /// The address loaded last, which a status without one is taken to play.
    loaded: Arc<parking_lot::Mutex<Option<String>>>,
    stopped: Arc<AtomicBool>,
}

impl Driven {
    pub(crate) fn start(renderer: Arc<dyn Renderer>, reports: Sender<Report>) -> Self {
        let loaded: Arc<parking_lot::Mutex<Option<String>>> = Arc::default();
        let stopped = Arc::new(AtomicBool::new(false));
        let _ = reports.send(Report::Connected);
        let (asked, address, done) = (
            Arc::clone(&renderer),
            Arc::clone(&loaded),
            Arc::clone(&stopped),
        );
        let _ = std::thread::Builder::new()
            .name("rufin-renderer-status".into())
            .spawn(move || {
                let mut last: Option<RendererStatus> = None;
                let mut failing = false;
                while !done.load(Ordering::Acquire) {
                    std::thread::sleep(STATUS_INTERVAL);
                    if done.load(Ordering::Acquire) {
                        break;
                    }
                    let status = match asked.status() {
                        Ok(status) => {
                            failing = false;
                            status
                        }
                        Err(error) => {
                            // One failed answer is reported; the next ones wait for it to answer.
                            if !failing && reports.send(Report::OperationFailed(error)).is_err() {
                                break;
                            }
                            failing = true;
                            continue;
                        }
                    };
                    let mut sent = Vec::new();
                    if let Some(url) = status.url.clone().or_else(|| address.lock().clone())
                        && last.as_ref().and_then(|last| last.url.clone()).as_deref() != Some(&url)
                    {
                        sent.push(Report::Source(url));
                    }
                    if let Some(volume) = status.volume
                        && last.as_ref().and_then(|last| last.volume) != Some(volume)
                    {
                        sent.push(Report::Volume(volume));
                    }
                    if let Some(duration) = status.duration_seconds
                        && last.as_ref().and_then(|last| last.duration_seconds) != Some(duration)
                    {
                        sent.push(Report::Duration(duration));
                    }
                    if last.as_ref().map(|last| last.state) != Some(status.state) {
                        sent.push(Report::State(status.state));
                    }
                    if let Some(position) = status.position_seconds {
                        sent.push(Report::Position(position));
                    }
                    let mut kept = status;
                    kept.url = kept.url.or_else(|| address.lock().clone());
                    last = Some(kept);
                    if sent.into_iter().any(|report| reports.send(report).is_err()) {
                        break;
                    }
                }
            });
        Self {
            renderer,
            loaded,
            stopped,
        }
    }
}

impl Device for Driven {
    fn load(&self, media: &RendererMedia) -> Result<(), String> {
        self.renderer.load(media)?;
        *self.loaded.lock() = Some(media.url.clone());
        Ok(())
    }

    fn resume(&self) -> Result<(), String> {
        self.renderer.play()
    }

    fn pause(&self) -> Result<(), String> {
        self.renderer.pause()
    }

    fn stop(&self) -> Result<(), String> {
        self.renderer.stop()
    }

    fn seek(&self, seconds: f64) -> Result<(), String> {
        self.renderer.seek(seconds)
    }

    fn change_volume(&self, volume: f64) -> Result<(), String> {
        self.renderer.volume(volume)
    }

    fn disconnect(&self) {
        self.stopped.store(true, Ordering::Release);
    }
}

impl Drop for Driven {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Release);
    }
}
