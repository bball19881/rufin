//! The last stage before an output's converter: no sample leaves past full scale.

use gst::glib;
use gstreamer as gst;
use gstreamer_audio as gst_audio;
use gstreamer_audio::gst_base::subclass::prelude::*;
use gstreamer_audio::subclass::prelude::*;
use parking_lot::Mutex;
use std::sync::LazyLock;

/// How fast the gain returns to unity after a peak: the time constant of its approach.
const RELEASE_MS: f64 = 100.0;

/// Gain the frames share, so the image stays where it was. A frame past full scale lowers it
/// at once to what brings that frame to full scale, so nothing overshoots; it returns at
/// `RELEASE_MS`. Audio that stays within full scale passes with its samples untouched.
#[derive(Debug)]
struct Limiter {
    gain: f64,
    release: f64,
    channels: usize,
}

impl Default for Limiter {
    fn default() -> Self {
        Self {
            gain: 1.0,
            release: 0.0,
            channels: 1,
        }
    }
}

impl Limiter {
    fn setup(&mut self, rate: u32, channels: usize) {
        self.gain = 1.0;
        self.channels = channels.max(1);
        self.release = 1.0 - (-1000.0 / (RELEASE_MS * f64::from(rate.max(1)))).exp();
    }

    fn is_idle(&self, samples: &[u8]) -> bool {
        self.gain == 1.0
            && samples
                .chunks_exact(8)
                .all(|b| f64::from_ne_bytes(b.try_into().unwrap()).abs() <= 1.0)
    }

    fn process(&mut self, samples: &mut [u8]) {
        for frame in samples.chunks_exact_mut(self.channels * 8) {
            let peak = frame
                .chunks_exact(8)
                .map(|b| f64::from_ne_bytes(b.try_into().unwrap()).abs())
                .fold(0.0, f64::max);
            let needed = if peak > 1.0 { 1.0 / peak } else { 1.0 };
            self.gain = needed.min(self.gain + (1.0 - self.gain) * self.release);
            // Within -120 dB of unity the rest of the return is inaudible; ending it lets
            // the samples pass untouched again.
            if self.gain > 1.0 - 1e-6 {
                self.gain = 1.0;
            }
            if self.gain < 1.0 {
                for bytes in frame.chunks_exact_mut(8) {
                    let value = f64::from_ne_bytes((&*bytes).try_into().unwrap()) * self.gain;
                    bytes.copy_from_slice(&value.to_ne_bytes());
                }
            }
        }
    }
}

glib::wrapper! {
    pub struct SafetyLimiter(ObjectSubclass<imp::SafetyLimiter>)
        @extends gst_audio::AudioFilter, gstreamer_audio::gst_base::BaseTransform, gst::Element, gst::Object;
}

impl SafetyLimiter {
    pub fn new(name: &str) -> Self {
        glib::Object::builder().property("name", name).build()
    }
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct SafetyLimiter {
        pub(super) state: Mutex<Limiter>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for SafetyLimiter {
        const NAME: &'static str = "RufinSafetyLimiter";
        type Type = super::SafetyLimiter;
        type ParentType = gst_audio::AudioFilter;
    }

    impl ObjectImpl for SafetyLimiter {}
    impl GstObjectImpl for SafetyLimiter {}

    impl ElementImpl for SafetyLimiter {
        fn metadata() -> Option<&'static gst::subclass::ElementMetadata> {
            static METADATA: LazyLock<gst::subclass::ElementMetadata> = LazyLock::new(|| {
                gst::subclass::ElementMetadata::new(
                    "Safety limiter",
                    "Filter/Effect/Audio",
                    "Keeps every sample within full scale",
                    "Rufin",
                )
            });
            Some(&METADATA)
        }
    }

    impl BaseTransformImpl for SafetyLimiter {
        const MODE: gstreamer_audio::gst_base::subclass::BaseTransformMode =
            gstreamer_audio::gst_base::subclass::BaseTransformMode::AlwaysInPlace;
        const PASSTHROUGH_ON_SAME_CAPS: bool = false;
        const TRANSFORM_IP_ON_PASSTHROUGH: bool = false;

        fn transform_ip(
            &self,
            buffer: &mut gst::BufferRef,
        ) -> Result<gst::FlowSuccess, gst::FlowError> {
            let mut state = self.state.lock();
            {
                let map = buffer.map_readable().map_err(|_| gst::FlowError::Error)?;
                if state.is_idle(map.as_slice()) {
                    return Ok(gst::FlowSuccess::Ok);
                }
            }
            let mut map = buffer.map_writable().map_err(|_| gst::FlowError::Error)?;
            state.process(map.as_mut_slice());
            Ok(gst::FlowSuccess::Ok)
        }
    }

    impl AudioFilterImpl for SafetyLimiter {
        fn allowed_caps() -> &'static gst::Caps {
            static CAPS: LazyLock<gst::Caps> = LazyLock::new(|| {
                gst_audio::AudioCapsBuilder::new_interleaved()
                    .format(gst_audio::AUDIO_FORMAT_F64)
                    .build()
            });
            &CAPS
        }

        fn setup(&self, info: &gst_audio::AudioInfo) -> Result<(), gst::LoggableError> {
            self.state
                .lock()
                .setup(info.rate(), info.channels() as usize);
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    fn bytes(samples: &[f64]) -> Vec<u8> {
        samples.iter().flat_map(|v| v.to_ne_bytes()).collect()
    }

    fn samples(bytes: &[u8]) -> Vec<f64> {
        bytes
            .chunks_exact(8)
            .map(|b| f64::from_ne_bytes(b.try_into().unwrap()))
            .collect()
    }

    fn run(limiter: &mut Limiter, input: &[f64]) -> Vec<f64> {
        let mut data = bytes(input);
        limiter.process(&mut data);
        samples(&data)
    }

    #[test]
    fn audio_within_full_scale_passes_untouched() {
        let mut limiter = Limiter::default();
        limiter.setup(48_000, 2);
        let input = (0..9600)
            .map(|n| (f64::from(n) * 0.37).sin())
            .collect::<Vec<_>>();
        assert!(run(&mut limiter, &input) == input);
    }

    /// No sample leaves past full scale, the channels keep their balance, and once the
    /// overs end the gain returns until audio passes untouched again.
    #[test]
    fn overs_are_held_to_full_scale_then_released() {
        let mut limiter = Limiter::default();
        limiter.setup(48_000, 2);
        let sine =
            |n: usize, amplitude: f64| amplitude * (2.0 * PI * 997.0 * n as f64 / 48_000.0).sin();
        let loud = (0..48_000)
            .flat_map(|n| [sine(n, 2.0), sine(n, 1.0)])
            .collect::<Vec<_>>();
        let limited = run(&mut limiter, &loud);
        assert!(limited.iter().all(|v| v.abs() <= 1.0));
        for (out, input) in limited.chunks_exact(2).zip(loud.chunks_exact(2)) {
            assert!((out[0] * input[1] - out[1] * input[0]).abs() < 1e-12);
        }
        let quiet = (0..96_000)
            .flat_map(|n| [sine(n, 0.5), sine(n, 0.5)])
            .collect::<Vec<_>>();
        let released = run(&mut limiter, &quiet);
        assert!(released[24..26] != quiet[24..26]);
        assert!(released[released.len() - 9600..] == quiet[quiet.len() - 9600..]);
    }
}
