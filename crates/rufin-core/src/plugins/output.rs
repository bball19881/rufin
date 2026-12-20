//! The renderers a plugin drives as outputs, such as MPD. Rufin keeps the queue and its relay
//! serves the audio; the plugin tells the renderer to load an address, and says where it is.
//! The plugin never sees the audio.
//!
//! The script's functions, by what they answer:
//! - `outputs()`: the renderers it offers now, `{ { id, name, address } }`, where `address`
//!   is the renderer's `host:port`, so Rufin serves from a network that reaches it;
//! - `load({ output, url, content_type, start, title, artist, album, picture })`, which plays
//!   that address from `start`;
//! - `play(output)`, `pause(output)`, `stop(output)`, `seek({ output, position })` and
//!   `volume({ output, volume })`, with positions in seconds and volume from 0 to 1;
//! - `status(output)`: `{ state, position, duration, volume, url }`, where `state` is
//!   `idle`, `buffering`, `playing`, `paused` or `ended`.

use std::net::ToSocketAddrs;
use std::sync::{Arc, Weak};

use playback_cast::{AddedOutput, Renderer, RendererMedia, RendererState, RendererStatus};
use plugins::Place;
use serde::Deserialize;
use serde_json::json;
use tracing::warn;

use super::PluginOwner;

/// A renderer as `outputs()` answers it.
#[derive(Deserialize)]
struct Offered {
    id: String,
    name: String,
    address: String,
}

#[derive(Deserialize)]
struct Status {
    state: String,
    #[serde(default)]
    position: Option<f64>,
    #[serde(default)]
    duration: Option<f64>,
    #[serde(default)]
    volume: Option<f64>,
    #[serde(default)]
    url: Option<String>,
}

/// A renderer a plugin drives. It asks the plugin as it is now, so an update or a folder's
/// change takes over a renderer already chosen.
struct Driven {
    owner: Weak<PluginOwner>,
    plugin: String,
    output: String,
    runtime: tokio::runtime::Handle,
}

impl Driven {
    /// Calls the script on the runtime and waits; an output's own threads ask it.
    fn ask<T: serde::de::DeserializeOwned + Send + 'static>(
        &self,
        function: &'static str,
        argument: serde_json::Value,
    ) -> Result<T, String> {
        let owner = self.owner.upgrade().ok_or("Rufin is closing")?;
        let plugin = owner.plugin(&self.plugin)?;
        self.runtime
            .block_on(async move { plugin.call::<_, T>(function, &argument).await })
    }

    fn act(&self, function: &'static str, argument: serde_json::Value) -> Result<(), String> {
        self.ask::<serde_json::Value>(function, argument).map(drop)
    }
}

impl Renderer for Driven {
    fn load(&self, media: &RendererMedia) -> Result<(), String> {
        self.act(
            "load",
            json!({
                "output": self.output, "url": media.url, "content_type": media.content_type,
                "start": media.start_seconds, "title": media.title, "artist": media.artist,
                "album": media.album, "picture": media.picture,
            }),
        )
    }

    fn play(&self) -> Result<(), String> {
        self.act("play", json!(self.output))
    }

    fn pause(&self) -> Result<(), String> {
        self.act("pause", json!(self.output))
    }

    fn stop(&self) -> Result<(), String> {
        self.act("stop", json!(self.output))
    }

    fn seek(&self, seconds: f64) -> Result<(), String> {
        self.act(
            "seek",
            json!({ "output": self.output, "position": seconds }),
        )
    }

    fn volume(&self, volume: f64) -> Result<(), String> {
        self.act("volume", json!({ "output": self.output, "volume": volume }))
    }

    fn status(&self) -> Result<RendererStatus, String> {
        let status: Status = self.ask("status", json!(self.output))?;
        Ok(RendererStatus {
            state: match status.state.as_str() {
                "buffering" => RendererState::Buffering,
                "playing" => RendererState::Playing,
                "paused" => RendererState::Paused,
                "ended" => RendererState::Ended,
                _ => RendererState::Idle,
            },
            position_seconds: status.position,
            duration_seconds: status.duration,
            volume: status.volume.map(|volume| volume.clamp(0.0, 1.0)),
            url: status.url,
        })
    }
}

impl PluginOwner {
    /// The renderers the plugins that are on offer as outputs, each by
    /// `plugin:<plugin id>:<its own id>`. Asked from discovery's own thread.
    pub(crate) fn added_outputs(self: &Arc<Self>) -> Vec<AddedOutput> {
        let Some(runtime) = self.runtime.get().cloned() else {
            return Vec::new();
        };
        let mut added = Vec::new();
        for plugin in self.adding(Place::Output) {
            let asked = Arc::clone(&plugin);
            let offered = runtime.block_on(async move {
                asked
                    .call::<_, Vec<Offered>>(Place::Output.function(), &json!(null))
                    .await
            });
            let Ok(offered) = offered else {
                continue;
            };
            for offered in offered {
                let address = offered
                    .address
                    .to_socket_addrs()
                    .ok()
                    .and_then(|mut addresses| addresses.next());
                let Some(address) = address else {
                    warn!(plugin = %plugin.id(), address = %offered.address, "a plugin's output has an address that does not resolve");
                    continue;
                };
                added.push(AddedOutput {
                    output: playback::RemoteOutput {
                        id: format!("plugin:{}:{}", plugin.id(), offered.id),
                        name: offered.name,
                        protocol: playback::RemoteOutputProtocol::Plugin,
                    },
                    address,
                    renderer: Arc::new(Driven {
                        owner: Arc::downgrade(self),
                        plugin: plugin.id().to_owned(),
                        output: offered.id,
                        runtime: runtime.clone(),
                    }),
                });
            }
        }
        added
    }
}
