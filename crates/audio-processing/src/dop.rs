//! Packs DSD into PCM samples (DoP 1.1), so an output that takes only PCM carries it unchanged
//! to a converter that reads it back out: sixteen DSD bits in the low bits of each sample, a
//! marker in the eight above that alternates between 0x05 and 0xFA.

use gst::glib;
use gst::prelude::*;
use gst::subclass::prelude::*;
use gstreamer as gst;
use gstreamer_audio as gst_audio;
use parking_lot::Mutex;
use std::sync::LazyLock;

const MARKERS: [u8; 2] = [0x05, 0xfa];
/// DSD's idle pattern: zero bytes are not silence.
pub const DSD_SILENCE: u8 = 0x69;

/// Where a sample's three DoP bytes sit in `format`, lowest first, and its size; None for a
/// format without 24 bits.
fn layout(format: gst_audio::AudioFormat) -> Option<(usize, usize)> {
    match format {
        gst_audio::AudioFormat::S24le | gst_audio::AudioFormat::S2432le => Some((
            0,
            if format == gst_audio::AudioFormat::S24le {
                3
            } else {
                4
            },
        )),
        gst_audio::AudioFormat::S32le => Some((1, 4)),
        _ => None,
    }
}

/// Packs `dsd` (interleaved bytes, each byte's oldest bit first, an even number of bytes a
/// channel) into `format` samples, starting with the marker at `phase`.
fn pack(format: gst_audio::AudioFormat, channels: usize, phase: usize, dsd: &[u8], out: &mut [u8]) {
    let (offset, size) = layout(format).expect("a DoP sample format");
    for (index, (pair, frame)) in dsd
        .chunks_exact(channels * 2)
        .zip(out.chunks_exact_mut(channels * size))
        .enumerate()
    {
        let marker = MARKERS[(phase + index) % 2];
        for (channel, sample) in frame.chunks_exact_mut(size).enumerate() {
            sample.fill(0);
            // The older byte holds the sample's higher bits.
            sample[offset] = pair[channels + channel];
            sample[offset + 1] = pair[channel];
            sample[offset + 2] = marker;
        }
    }
}

#[derive(Default)]
struct State {
    format: Option<gst_audio::AudioFormat>,
    /// Channels and DSD bytes a second of one channel.
    input: Option<(usize, u32)>,
    /// A byte of each channel left over by an odd buffer, and when it plays.
    carry: Vec<u8>,
    carry_pts: Option<gst::ClockTime>,
    /// Samples packed since the stream began or broke: the marker follows them.
    packed: usize,
}

glib::wrapper! {
    /// Takes `audio/x-dsd` as interleaved `DSDU8` with each byte's oldest bit first (what
    /// `dsdconvert` gives when asked), and gives `audio/x-raw` in its sample format at a
    /// sixteenth of the DSD rate.
    pub struct DopPacker(ObjectSubclass<imp::DopPacker>)
        @extends gst::Element, gst::Object;
}

impl DopPacker {
    /// Packs into `format`: S24LE, S24_32LE or S32LE.
    pub fn new(format: gst_audio::AudioFormat) -> Option<Self> {
        layout(format)?;
        let packer: Self = glib::Object::new();
        packer.imp().state().format = Some(format);
        Some(packer)
    }

    /// The caps `dsdconvert` is asked for ahead of the packer.
    pub fn input_caps() -> gst::Caps {
        gst::Caps::builder("audio/x-dsd")
            .field("format", "DSDU8")
            .field("layout", "interleaved")
            .field("reversed-bytes", false)
            .build()
    }
}

mod imp {
    use super::*;

    pub struct DopPacker {
        sinkpad: gst::Pad,
        srcpad: gst::Pad,
        state: Mutex<State>,
    }

    impl DopPacker {
        pub(super) fn state(&self) -> parking_lot::MutexGuard<'_, State> {
            self.state.lock()
        }

        fn chain(&self, buffer: gst::Buffer) -> Result<gst::FlowSuccess, gst::FlowError> {
            let packed = {
                let mut state = self.state();
                let (channels, rate) = state.input.ok_or(gst::FlowError::NotNegotiated)?;
                let format = state.format.ok_or(gst::FlowError::NotNegotiated)?;
                let discont = buffer.flags().contains(gst::BufferFlags::DISCONT);
                if discont {
                    state.carry.clear();
                    state.packed = 0;
                }
                let map = buffer.map_readable().map_err(|_| gst::FlowError::Error)?;
                let byte = gst::ClockTime::SECOND
                    .mul_div_floor(1, u64::from(rate))
                    .unwrap_or(gst::ClockTime::ZERO);
                let pts = if state.carry.is_empty() {
                    buffer.pts()
                } else {
                    state.carry_pts
                };
                let mut dsd = std::mem::take(&mut state.carry);
                dsd.extend_from_slice(&map[..map.len() / channels * channels]);
                let pairs = dsd.len() / (channels * 2);
                state.carry = dsd.split_off(pairs * channels * 2);
                state.carry_pts = pts.map(|pts| pts + byte * 2 * pairs as u64);
                if pairs == 0 {
                    return Ok(gst::FlowSuccess::Ok);
                }
                self.pack(&mut state, format, channels, rate, &dsd, pts, discont)?
            };
            self.srcpad.push(packed)
        }

        fn pack(
            &self,
            state: &mut State,
            format: gst_audio::AudioFormat,
            channels: usize,
            rate: u32,
            dsd: &[u8],
            pts: Option<gst::ClockTime>,
            discont: bool,
        ) -> Result<gst::Buffer, gst::FlowError> {
            let samples = dsd.len() / (channels * 2);
            let size = layout(format).expect("a DoP sample format").1;
            let mut packed = gst::Buffer::with_size(samples * channels * size)
                .map_err(|_| gst::FlowError::Error)?;
            {
                let packed = packed.get_mut().expect("a new buffer");
                let mut map = packed.map_writable().map_err(|_| gst::FlowError::Error)?;
                super::pack(format, channels, state.packed % 2, dsd, &mut map);
                drop(map);
                packed.set_pts(pts);
                packed.set_duration(
                    gst::ClockTime::SECOND.mul_div_floor(samples as u64 * 2, u64::from(rate)),
                );
                if discont {
                    packed.set_flags(gst::BufferFlags::DISCONT);
                }
            }
            state.packed += samples;
            Ok(packed)
        }

        /// Sends a byte left over at the stream's end with idle DSD beside it.
        fn drain(&self) {
            let packed = {
                let mut state = self.state();
                let (Some((channels, rate)), Some(format)) = (state.input, state.format) else {
                    return;
                };
                if state.carry.is_empty() {
                    return;
                }
                let mut dsd = std::mem::take(&mut state.carry);
                dsd.resize(channels * 2, DSD_SILENCE);
                let pts = state.carry_pts;
                self.pack(&mut state, format, channels, rate, &dsd, pts, false)
            };
            if let Ok(packed) = packed {
                let _ = self.srcpad.push(packed);
            }
        }

        fn sink_event(&self, pad: &gst::Pad, event: gst::Event) -> bool {
            match event.view() {
                gst::EventView::Caps(caps) => {
                    let Some(structure) = caps.caps().structure(0) else {
                        return false;
                    };
                    let (Ok(rate), Ok(channels)) = (
                        structure.get::<i32>("rate"),
                        structure.get::<i32>("channels"),
                    ) else {
                        return false;
                    };
                    let (Ok(rate), Ok(channels)) = (u32::try_from(rate), usize::try_from(channels))
                    else {
                        return false;
                    };
                    if rate == 0 || rate % 2 != 0 || channels == 0 {
                        return false;
                    }
                    self.drain();
                    let mut state = self.state();
                    let Some(format) = state.format else {
                        return false;
                    };
                    state.input = Some((channels, rate));
                    state.carry.clear();
                    drop(state);
                    let mut packed = gst_audio::AudioCapsBuilder::new_interleaved()
                        .format(format)
                        .rate((rate / 2) as i32)
                        .channels(channels as i32);
                    if let Ok(mask) = structure.get::<gst::Bitmask>("channel-mask") {
                        packed = packed.field("channel-mask", mask);
                    }
                    self.srcpad
                        .push_event(gst::event::Caps::new(&packed.build()))
                }
                gst::EventView::Eos(_) => {
                    self.drain();
                    gst::Pad::event_default(pad, Some(&*self.obj()), event)
                }
                gst::EventView::FlushStop(_) => {
                    let mut state = self.state();
                    state.carry.clear();
                    state.packed = 0;
                    drop(state);
                    gst::Pad::event_default(pad, Some(&*self.obj()), event)
                }
                _ => gst::Pad::event_default(pad, Some(&*self.obj()), event),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for DopPacker {
        const NAME: &'static str = "RufinDopPacker";
        type Type = super::DopPacker;
        type ParentType = gst::Element;

        fn with_class(klass: &Self::Class) -> Self {
            let sinkpad = gst::Pad::builder_from_template(&klass.pad_template("sink").unwrap())
                .chain_function(|_, parent, buffer| {
                    Self::catch_panic_pad_function(
                        parent,
                        || Err(gst::FlowError::Error),
                        |packer| packer.chain(buffer),
                    )
                })
                .event_function(|pad, parent, event| {
                    Self::catch_panic_pad_function(
                        parent,
                        || false,
                        |packer| packer.sink_event(pad, event),
                    )
                })
                .build();
            let srcpad =
                gst::Pad::builder_from_template(&klass.pad_template("src").unwrap()).build();
            Self {
                sinkpad,
                srcpad,
                state: Mutex::default(),
            }
        }
    }

    impl ObjectImpl for DopPacker {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            obj.add_pad(&self.sinkpad).unwrap();
            obj.add_pad(&self.srcpad).unwrap();
        }
    }

    impl GstObjectImpl for DopPacker {}

    impl ElementImpl for DopPacker {
        fn metadata() -> Option<&'static gst::subclass::ElementMetadata> {
            static METADATA: LazyLock<gst::subclass::ElementMetadata> = LazyLock::new(|| {
                gst::subclass::ElementMetadata::new(
                    "DoP packer",
                    "Codec/Payloader/Audio",
                    "Packs DSD into PCM samples (DoP)",
                    "Rufin",
                )
            });
            Some(&METADATA)
        }

        fn pad_templates() -> &'static [gst::PadTemplate] {
            static PADS: LazyLock<Vec<gst::PadTemplate>> = LazyLock::new(|| {
                let src = gst_audio::AudioCapsBuilder::new_interleaved()
                    .format_list([
                        gst_audio::AudioFormat::S24le,
                        gst_audio::AudioFormat::S2432le,
                        gst_audio::AudioFormat::S32le,
                    ])
                    .build();
                [
                    (
                        "sink",
                        gst::PadDirection::Sink,
                        super::DopPacker::input_caps(),
                    ),
                    ("src", gst::PadDirection::Src, src),
                ]
                .into_iter()
                .map(|(name, direction, caps)| {
                    gst::PadTemplate::new(name, direction, gst::PadPresence::Always, &caps).unwrap()
                })
                .collect()
            });
            &PADS
        }

        fn change_state(
            &self,
            transition: gst::StateChange,
        ) -> Result<gst::StateChangeSuccess, gst::StateChangeError> {
            let result = self.parent_change_state(transition)?;
            if transition == gst::StateChange::PausedToReady {
                let mut state = self.state();
                *state = State {
                    format: state.format,
                    ..State::default()
                };
            }
            Ok(result)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn samples_hold_sixteen_bits_under_an_alternating_marker() {
        // Two channels, four bytes each: L 11 22 33 44, R aa bb cc dd.
        let dsd = [0x11, 0xaa, 0x22, 0xbb, 0x33, 0xcc, 0x44, 0xdd];
        let mut packed = [0xee; 12];
        pack(gst_audio::AudioFormat::S24le, 2, 0, &dsd, &mut packed);
        assert_eq!(
            packed,
            [
                0x22, 0x11, 0x05, 0xbb, 0xaa, 0x05, 0x44, 0x33, 0xfa, 0xdd, 0xcc, 0xfa
            ]
        );
        let mut packed = [0xee; 16];
        pack(gst_audio::AudioFormat::S32le, 2, 1, &dsd, &mut packed);
        assert_eq!(
            packed,
            [
                0, 0x22, 0x11, 0xfa, 0, 0xbb, 0xaa, 0xfa, 0, 0x44, 0x33, 0x05, 0, 0xdd, 0xcc, 0x05
            ]
        );
        let mut packed = [0xee; 8];
        pack(
            gst_audio::AudioFormat::S2432le,
            1,
            0,
            &[0x11, 0x22, 0x33, 0x44],
            &mut packed,
        );
        assert_eq!(packed, [0x22, 0x11, 0x05, 0, 0x44, 0x33, 0xfa, 0]);
    }
}
