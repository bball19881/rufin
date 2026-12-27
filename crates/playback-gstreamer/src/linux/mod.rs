//! Holding an ALSA card for bit-perfect output: its reservation against the desktop audio
//! servers, and what Rufin reads and sets on the card through ALSA.

pub mod alsa;
mod burst_sink;
pub mod reserve;

use gstreamer as gst;
use gstreamer::prelude::*;
pub(super) use playback::{OutputTuple, SampleFormat};

/// A card Rufin holds for direct output: its reservation, what it takes, and a sink on it.
pub(super) struct HeldCard {
    device: alsa::AlsaDevice,
    tuples: Vec<OutputTuple>,
    dsd: Vec<playback::DsdTuple>,
    bursts: Option<alsa::BurstDevice>,
    /// Dropped before the hold, so the audio server gets its level back with the card.
    volume: parking_lot::Mutex<Option<alsa::HardwareVolume>>,
    hold: reserve::Hold,
}

impl HeldCard {
    /// Takes the card of `output` from the audio servers at Rufin's level `gain`, and probes it.
    pub(super) fn acquire(
        output: &gst::Device,
        gain: f64,
        events: impl Fn(reserve::HoldEvent) + Send + 'static,
    ) -> Result<Self, String> {
        let device = alsa::AlsaDevice::for_output(output)
            .ok_or("This output is not a sound card Rufin can hold")?
            .map_err(|error| error.to_string())?;
        let hold = reserve::Hold::acquire(&device, events)?;
        // The card is at Rufin's level before it opens: opening it powers it up, which
        // sounds at the level it is at.
        let mut volume = alsa::HardwareVolume::open(&device).unwrap_or_else(|error| {
            tracing::warn!(%error, "The held card's volume can't be read");
            None
        });
        if let Some(volume) = &mut volume
            && let Err(error) = volume.set_gain(gain)
        {
            tracing::warn!(%error, "The held card's volume can't be set");
        }
        let (tuples, dsd) = alsa::probe(&device).map_err(|error| error.to_string())?;
        if tuples.is_empty() {
            return Err(format!("{} takes no format Rufin can send", device.name));
        }
        let bursts = alsa::burst_device(&device);
        tracing::info!(
            device = device.pcm_name(),
            ?tuples,
            ?dsd,
            ?bursts,
            "Probed the held card"
        );
        // HDMI has no level of its own: a card's level beside it is its analog outputs', which
        // get it back.
        let volume = volume.filter(|_| !bursts.as_ref().is_some_and(|bursts| bursts.hdmi));
        Ok(Self {
            device,
            tuples,
            dsd,
            bursts,
            volume: parking_lot::Mutex::new(volume),
            hold,
        })
    }
}

impl std::fmt::Debug for HeldCard {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("HeldCard")
            .field("device", &self.device)
            .field("tuples", &self.tuples)
            .finish_non_exhaustive()
    }
}

impl super::direct::DirectDevice for HeldCard {
    fn tuples(&self) -> &[OutputTuple] {
        &self.tuples
    }

    fn make_sink(&self, name: &str) -> Result<gst::Element, playback::BackendFailure> {
        gst::ElementFactory::make("alsasink")
            .name(name)
            .property("device", self.device.pcm_name())
            .build()
            .map_err(|error| playback::BackendFailure::from(error.to_string()))
    }

    fn readback(&self) -> Result<Option<OutputTuple>, String> {
        match alsa::readback(&self.device).ok().flatten() {
            Some(playback::HeldFormat::Dsd { .. }) => Err("The hardware runs in DSD".into()),
            Some(playback::HeldFormat::Pcm { tuple } | playback::HeldFormat::Dop { tuple }) => {
                Ok(Some(tuple))
            }
            None => Ok(None),
        }
    }

    fn dsd(&self) -> &[playback::DsdTuple] {
        &self.dsd
    }

    /// alsasink takes DSD on the same device, in the grouping the device names.
    fn make_dsd_sink(&self, name: &str) -> Result<gst::Element, playback::BackendFailure> {
        self.make_sink(name)
    }

    fn dsd_readback(&self) -> Result<Option<playback::DsdTuple>, String> {
        match alsa::readback(&self.device).ok().flatten() {
            Some(playback::HeldFormat::Dsd { tuple }) => Ok(Some(tuple)),
            Some(_) => Err("The hardware runs in PCM, not the DSD it accepted".into()),
            None => Ok(None),
        }
    }

    fn set_level(&self, gain: f64, muted: bool) -> bool {
        let mut volume = self.volume.lock();
        let Some(volume) = volume.as_mut() else {
            return false;
        };
        let muted_by_card = volume.can_mute();
        let result = volume.set_gain(gain).and_then(|()| {
            if muted_by_card {
                volume.set_muted(muted)
            } else {
                Ok(())
            }
        });
        if let Err(error) = result {
            tracing::warn!(%error, "The held card's volume can't be set");
        }
        muted_by_card
    }

    fn has_own_volume(&self) -> bool {
        self.volume.lock().is_some()
    }

    /// A stream waits as well for the card to reach the level Rufin set: until then it plays
    /// near the level the audio server left, far above Rufin's.
    fn lock_delay(&self) -> std::time::Duration {
        let settling =
            (self.volume.lock().as_ref()).map_or_else(Default::default, |volume| volume.settling());
        super::direct::LOCK_DELAY.max(settling)
    }

    fn decodes(&self, codec: playback::ReceiverCodec, rate: u32) -> Option<bool> {
        match &self.bursts {
            Some(bursts) if bursts.hdmi => {
                let code = match codec {
                    playback::ReceiverCodec::Ac3 => 2,
                    playback::ReceiverCodec::Dts => 7,
                    playback::ReceiverCodec::Eac3 => 10,
                };
                alsa::display_decodes(&self.device, code, rate)
            }
            // S/PDIF can't tell: its user says.
            Some(_) => None,
            None => Some(false),
        }
    }

    /// CEA-861 calls DTS-HD High Resolution, Master Audio and DTS:X all format 11.
    fn decodes_dts_hd(&self, rate: u32) -> bool {
        self.bursts.as_ref().is_some_and(|bursts| bursts.hdmi)
            && alsa::display_decodes(&self.device, 11, rate) == Some(true)
    }

    fn make_burst_sink(
        &self,
        name: &str,
        rate: u32,
        channels: u16,
    ) -> Result<gst::Element, playback::BackendFailure> {
        let bursts = self
            .bursts
            .as_ref()
            .ok_or("This output takes no compressed audio")?;
        if channels > 2 {
            let sink = burst_sink::BurstSink::new(name, bursts.pcm_name(rate));
            return Ok(sink.upcast());
        }
        gst::ElementFactory::make("alsasink")
            .name(name)
            .property("device", bursts.pcm_name(rate))
            .build()
            .map_err(|error| playback::BackendFailure::from(error.to_string()))
    }

    fn set_playing(&self, playing: bool) {
        self.hold.set_state(if playing {
            reserve::HoldState::Playing
        } else {
            reserve::HoldState::Paused
        });
    }
}
