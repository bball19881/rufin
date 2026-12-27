//! An ALSA sink for IEC 61937 bursts over 8 channels, as DTS-HD goes over HDMI.
//!
//! alsasink can't send these. It takes 8 channels for speakers and puts them in the order the
//! card names, with no way to turn that off, which moves the words of a burst around
//! (gstalsasink.c, `gst_audio_ring_buffer_set_channel_positions`; GStreamer 1.28).

use alsa::pcm::{Access, Format, HwParams, State};
use alsa::{Direction, PCM, ValueOr};
use gst::glib;
use gstreamer as gst;
use gstreamer_audio as gst_audio;
use gstreamer_audio::subclass::prelude::*;
use parking_lot::Mutex;
use std::sync::{LazyLock, OnceLock};
use std::time::Duration;

/// Linux's errnos for a device another process has open, and one that is gone.
const EBUSY: i32 = 16;
const ENODEV: i32 = 19;
/// How long a full device is left alone before the next try: well within a period of 10 ms.
const FULL: Duration = Duration::from_millis(2);

glib::wrapper! {
    /// Plays S16LE of 8 channels to an ALSA device, every sample in the channel it came in.
    pub struct BurstSink(ObjectSubclass<imp::BurstSink>)
        @extends gst_audio::AudioSink, gst_audio::AudioBaseSink,
            gst_audio::gst_base::BaseSink,
            gst::Element, gst::Object;
}

impl BurstSink {
    /// A sink on the ALSA device `pcm` names.
    pub fn new(name: &str, pcm: String) -> Self {
        let sink = glib::Object::builder::<Self>()
            .property("name", name)
            .build();
        let _ = sink.imp().name.set(pcm);
        sink
    }
}

/// The open device, and what it didn't take before it paused.
struct Device {
    pcm: PCM,
    waiting: Vec<u8>,
}

impl Device {
    /// Stops at once and drops what waits; the device is ready for more.
    fn clear(&mut self) {
        self.waiting.clear();
        let _ = self.pcm.drop();
        let _ = self.pcm.prepare();
    }
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct BurstSink {
        pub(super) name: OnceLock<String>,
        device: Mutex<Option<Device>>,
    }

    impl BurstSink {
        /// A device that can't pause stops, and starts again with what comes next.
        pub(super) fn set_paused(&self, paused: bool) {
            if let Some(device) = &mut *self.device.lock()
                && matches!(device.pcm.state(), State::Running | State::Paused)
                && device.pcm.pause(paused).is_err()
            {
                device.clear();
            }
        }

        /// The device can't go on after `error`.
        fn lost(&self, error: &alsa::Error) {
            if error.errno() == ENODEV {
                gst::element_imp_error!(
                    self,
                    gst::ResourceError::Write,
                    ["The device has been disconnected"]
                );
            } else {
                gst::warning!(gst::CAT_RUST, imp = self, "Write error: {error}");
            }
            std::thread::sleep(FULL);
        }

        /// Sets the device up as alsasink does: it starts once its buffer is full.
        fn set_up(pcm: &PCM, spec: &mut gst_audio::AudioRingBufferSpec) -> Result<(), alsa::Error> {
            let info = spec.audio_info();
            let time = |micros: u64| u32::try_from(micros).unwrap_or(u32::MAX);
            {
                let params = HwParams::any(pcm)?;
                params.set_access(Access::RWInterleaved)?;
                params.set_format(Format::S16LE)?;
                params.set_channels(info.channels())?;
                params.set_rate(info.rate(), ValueOr::Nearest)?;
                params.set_buffer_time_near(time(spec.buffer_time()), ValueOr::Nearest)?;
                params.set_period_time_near(time(spec.latency_time()), ValueOr::Nearest)?;
                pcm.hw_params(&params)?;
            }
            let params = pcm.hw_params_current()?;
            let (buffer, period) = (params.get_buffer_size()?, params.get_period_size()?);
            let software = pcm.sw_params_current()?;
            software.set_start_threshold(buffer / period * period)?;
            software.set_avail_min(period)?;
            pcm.sw_params(&software)?;
            spec.set_segsize(period as i32 * info.bpf() as i32);
            spec.set_segtotal((buffer / period) as i32);
            Ok(())
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for BurstSink {
        const NAME: &'static str = "RufinBurstSink";
        type Type = super::BurstSink;
        type ParentType = gst_audio::AudioSink;

        /// Pausing keeps what the device holds, which these AudioSink hooks missing from the
        /// Rust trait allow; without them a pause drops it.
        #[allow(unsafe_code)]
        fn class_init(class: &mut Self::Class) {
            let class = (class as *mut Self::Class).cast::<gst_audio::ffi::GstAudioSinkClass>();
            unsafe {
                (*class).pause = Some(super::pause);
                (*class).resume = Some(super::resume);
            }
        }
    }

    impl ObjectImpl for BurstSink {}
    impl GstObjectImpl for BurstSink {}

    impl ElementImpl for BurstSink {
        fn metadata() -> Option<&'static gst::subclass::ElementMetadata> {
            static METADATA: LazyLock<gst::subclass::ElementMetadata> = LazyLock::new(|| {
                gst::subclass::ElementMetadata::new(
                    "ALSA burst sink",
                    "Sink/Audio",
                    "Plays IEC 61937 bursts over 8 channels to an ALSA device",
                    "Rufin",
                )
            });
            Some(&METADATA)
        }

        fn pad_templates() -> &'static [gst::PadTemplate] {
            static PADS: LazyLock<Vec<gst::PadTemplate>> = LazyLock::new(|| {
                let caps = gst_audio::AudioCapsBuilder::new_interleaved()
                    .format(gst_audio::AudioFormat::S16le)
                    .channels(8)
                    .field("channel-mask", gst::Bitmask::new(0))
                    .build();
                vec![
                    gst::PadTemplate::new(
                        "sink",
                        gst::PadDirection::Sink,
                        gst::PadPresence::Always,
                        &caps,
                    )
                    .unwrap(),
                ]
            });
            &PADS
        }
    }

    impl BaseSinkImpl for BurstSink {}
    impl AudioBaseSinkImpl for BurstSink {}

    impl AudioSinkImpl for BurstSink {
        fn open(&self) -> Result<(), gst::LoggableError> {
            let name = self.name.get().map_or("default", String::as_str);
            let pcm = PCM::new(name, Direction::Playback, true).map_err(|error| {
                if error.errno() == EBUSY {
                    gst::element_imp_error!(
                        self,
                        gst::ResourceError::Busy,
                        ["Device '{name}' is busy"]
                    );
                } else {
                    gst::element_imp_error!(
                        self,
                        gst::ResourceError::OpenWrite,
                        ["Playback open error on device '{name}': {error}"]
                    );
                }
                gst::loggable_error!(gst::CAT_RUST, "{error}")
            })?;
            *self.device.lock() = Some(Device {
                pcm,
                waiting: Vec::new(),
            });
            Ok(())
        }

        fn prepare(
            &self,
            spec: &mut gst_audio::AudioRingBufferSpec,
        ) -> Result<(), gst::LoggableError> {
            let device = self.device.lock();
            let device = device
                .as_ref()
                .ok_or_else(|| gst::loggable_error!(gst::CAT_RUST, "The device is closed"))?;
            Self::set_up(&device.pcm, spec).map_err(|error| {
                gst::element_imp_error!(
                    self,
                    gst::ResourceError::Settings,
                    ["The device does not take these bursts: {error}"]
                );
                gst::loggable_error!(gst::CAT_RUST, "{error}")
            })
        }

        fn unprepare(&self) -> Result<(), gst::LoggableError> {
            if let Some(device) = &mut *self.device.lock() {
                device.waiting.clear();
                let _ = device.pcm.drop();
                let _ = device.pcm.hw_free();
            }
            Ok(())
        }

        fn close(&self) -> Result<(), gst::LoggableError> {
            *self.device.lock() = None;
            Ok(())
        }

        /// Writes one period, once the device has room for all of it and not before: `data` is
        /// GStreamer's ring buffer, which the stream may still be filling until then. The lock is
        /// free meanwhile: the device's delay is asked for, and it may pause or stop. A paused
        /// device takes nothing, and GStreamer waits for this to return before it closes one:
        /// what it didn't take goes before the next period.
        fn write(&self, data: &[u8]) -> Result<i32, gst::LoggableError> {
            loop {
                {
                    let mut device = self.device.lock();
                    let Some(Device { pcm, waiting }) = &mut *device else {
                        break;
                    };
                    let result = pcm.avail_update().and_then(|room| {
                        let room = pcm.frames_to_bytes(room) as usize;
                        if !waiting.is_empty() && room >= waiting.len() {
                            pcm.io_bytes().writei(waiting)?;
                            waiting.clear();
                            return Ok(false);
                        }
                        let fits = waiting.is_empty() && room >= data.len();
                        if fits {
                            pcm.io_bytes().writei(data)?;
                        }
                        Ok(fits)
                    });
                    match result {
                        Ok(true) => break,
                        Ok(false) if pcm.state() == State::Paused => {
                            waiting.extend_from_slice(data);
                            break;
                        }
                        Ok(false) => {}
                        Err(error) => {
                            if let Err(error) = pcm.try_recover(error, true) {
                                // What the device can't take is skipped, as alsasink skips it.
                                waiting.clear();
                                drop(device);
                                self.lost(&error);
                                break;
                            }
                        }
                    }
                }
                std::thread::sleep(FULL);
            }
            Ok(data.len() as i32)
        }

        fn delay(&self) -> u32 {
            (self.device.lock().as_ref()).map_or(0, |Device { pcm, waiting }| {
                let waiting = pcm.bytes_to_frames(waiting.len() as _);
                u32::try_from(pcm.delay().unwrap_or(0) + waiting).unwrap_or(0)
            })
        }

        fn reset(&self) {
            if let Some(device) = &mut *self.device.lock() {
                device.clear();
            }
        }
    }
}

#[allow(unsafe_code)]
unsafe extern "C" fn pause(sink: *mut gst_audio::ffi::GstAudioSink) {
    let instance = unsafe { &*sink.cast::<<imp::BurstSink as ObjectSubclass>::Instance>() };
    instance.imp().set_paused(true);
}

#[allow(unsafe_code)]
unsafe extern "C" fn resume(sink: *mut gst_audio::ffi::GstAudioSink) {
    let instance = unsafe { &*sink.cast::<<imp::BurstSink as ObjectSubclass>::Instance>() };
    instance.imp().set_paused(false);
}
