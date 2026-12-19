//! Bit-perfect output: an output Rufin holds for itself gets each stream's decoded samples as
//! they are, in the one tuple resolved for that stream. Nothing changes them on the way: no
//! effects, volume or dither. A lossy decode, which can pass full scale where no integer
//! sample can, plays below its measured peak, and a limiter meets what is still past it.
//! Decoded streams reach it through the output session's mixer, which hands one stream on as
//! it came and sums two that overlap. DSD isn't decoded at all where the output takes it: as
//! DSD itself, or packed into PCM samples (DoP) for the converter behind an output that takes
//! only PCM. Compressed audio the receiver behind the output decodes is packed into IEC 61937
//! bursts, 16-bit stereo samples. Both pass from the player to the session undecoded, one
//! stream at a time, and the session keeps the device open between them.

use super::*;
use std::sync::atomic::AtomicBool;

/// An output Rufin holds for itself.
pub(super) trait DirectDevice: Send + Sync + std::fmt::Debug {
    /// The combinations the output takes, probed together.
    fn tuples(&self) -> &[OutputTuple];
    /// A sink playing to the output.
    fn make_sink(&self, name: &str) -> Result<gst::Element, BackendFailure>;
    /// What the hardware runs at, where it can be read, once the sink runs; an error when the
    /// output doesn't play the stream as it accepted it.
    fn readback(&self) -> Result<Option<OutputTuple>, String>;
    /// Sets the output's own level to `gain` (linear, up to the level it had when held) and its
    /// mute; false where it has no mute of its own, so silence stands in.
    fn set_level(&self, gain: f64, muted: bool) -> bool;
    /// Whether it has a level of its own that `set_level` sets; a fixed one stays as it is.
    fn has_own_volume(&self) -> bool;
    /// How long it takes to lock to a stream once it opens or changes rate: it plays silence
    /// that long first.
    fn lock_delay(&self) -> Duration {
        LOCK_DELAY
    }
    /// Whether Rufin plays to it: while it doesn't, the output may give way to another
    /// application that asks.
    fn set_playing(&self, _playing: bool) {}
    /// Whether the receiver behind it decodes `codec` at `rate` from IEC 61937 bursts; None
    /// where the output can't tell and its user says.
    fn decodes(&self, _codec: ReceiverCodec, _rate: u32) -> Option<bool> {
        Some(false)
    }
    /// Whether it plays in its full mode, where it has a basic one beside it.
    fn full_mode(&self) -> Option<bool> {
        None
    }
    /// The next hold, in its other mode, takes it on as this one lets go, without giving it back
    /// in between.
    fn hand_over(&self) {}
    /// A sink sending IEC 61937 bursts at `rate` to the output.
    fn make_burst_sink(&self, _name: &str, _rate: u32) -> Result<gst::Element, BackendFailure> {
        Err(BackendFailure::from(
            "This output takes no compressed audio",
        ))
    }
    /// What the output takes as DSD itself.
    fn dsd(&self) -> &[DsdTuple] {
        &[]
    }
    /// A sink playing DSD to the output as it is.
    fn make_dsd_sink(&self, _name: &str) -> Result<gst::Element, BackendFailure> {
        Err(BackendFailure::from("This output takes no DSD"))
    }
    /// What the hardware runs at while it plays DSD as it is, where `readback` reads PCM.
    fn dsd_readback(&self) -> Result<Option<DsdTuple>, String> {
        Ok(None)
    }
}

/// How a stream reaches a held output without being decoded.
#[derive(Clone, Debug)]
pub(super) enum Undecoded {
    /// Compressed audio in IEC 61937 bursts, for the receiver behind the output.
    Bursts(gst::Caps),
    /// DSD as it is, or packed into PCM samples (DoP).
    Dsd,
}

impl Undecoded {
    /// How the stream of `format` passes to `device`, among the tuples it may play; None where
    /// it decodes instead.
    pub(super) fn of(
        device: &dyn DirectDevice,
        offered: &[OutputTuple],
        format: &gst::CapsRef,
        settings: &BackendAudioSettings,
    ) -> Option<Self> {
        if let Some(dsd) = dsd_format(format) {
            return held_dsd(device, offered, settings.dop, dsd).map(|_| Self::Dsd);
        }
        bursts_for(device, offered, format, &settings.receiver_codecs).map(Self::Bursts)
    }
}

/// How DSD of `dsd` reaches `device`: as DSD itself where it takes that, else packed as DoP
/// where `dop` says the converter behind it reads that and the tuples `offered` carry it.
fn held_dsd(
    device: &dyn DirectDevice,
    offered: &[OutputTuple],
    dop: bool,
    dsd: DsdTuple,
) -> Option<HeldFormat> {
    if device.dsd().contains(&dsd) {
        return Some(HeldFormat::Dsd { tuple: dsd });
    }
    dop.then(|| dsd.dop(offered))
        .flatten()
        .map(|tuple| HeldFormat::Dop { tuple })
}

/// The rate and channels of DSD caps: GStreamer counts DSD in bytes a second.
pub(super) fn dsd_format(caps: &gst::CapsRef) -> Option<DsdTuple> {
    let structure = caps.structure(0)?;
    if structure.name() != "audio/x-dsd" {
        return None;
    }
    let (rate, channels) = caps_layout(caps)?;
    Some(DsdTuple {
        rate: rate.checked_mul(8)?,
        channels,
    })
}

fn dsd_caps(tuple: &DsdTuple) -> gst::Caps {
    gst::Caps::builder("audio/x-dsd")
        .field("rate", (tuple.rate / 8) as i32)
        .field("channels", i32::from(tuple.channels))
        .build()
}

/// What `device` takes, and what the receiver behind it decodes at 48 kHz, the rate every
/// receiver takes, where its bursts fit the tuples.
pub(super) fn held_output(device: &dyn DirectDevice) -> HeldOutput {
    let tuples = device.tuples().to_vec();
    let carries = |rate| {
        tuples
            .iter()
            .any(|tuple| (tuple.format, tuple.rate, tuple.channels) == (SampleFormat::S16, rate, 2))
    };
    let mut held = HeldOutput {
        own_volume: device.has_own_volume(),
        receiver_codecs: Vec::new(),
        asks_receiver: false,
        full_mode: device.full_mode(),
        tuples: tuples.clone(),
        dsd: device.dsd().to_vec(),
    };
    for (codec, burst_rate) in [
        (ReceiverCodec::Ac3, 48_000),
        (ReceiverCodec::Eac3, 192_000),
        (ReceiverCodec::Dts, 48_000),
    ] {
        match device.decodes(codec, 48_000) {
            Some(true) if carries(burst_rate) => held.receiver_codecs.push(codec),
            None if carries(burst_rate) => held.asks_receiver = true,
            _ => {}
        }
    }
    held
}

/// The bursts a shared output that names their codec in its caps takes a compressed stream
/// in: one that packs none itself, as Android's IEC 61937 tracks.
pub(super) fn output_bursts(output: &gst::Element, format: &gst::CapsRef) -> Option<gst::Caps> {
    let bursts = audio_processing::iec61937_caps(format)?;
    let packed = bursts.structure(0)?;
    let codec = packed.get::<&str>(audio_processing::IEC61937_CODEC).ok()?;
    let takes = output
        .static_pad("sink")?
        .query_caps(None)
        .iter()
        .any(|structure| {
            structure.get::<&str>(audio_processing::IEC61937_CODEC) == Ok(codec)
                && structure.can_intersect(packed)
        });
    takes.then_some(bursts)
}

/// Lets a stream that follows another in `sink`'s session go on from the sample after it. Its
/// first buffer comes marked to resync, as a parser, a demuxer or audiobuffersplit marks the
/// first after a segment, and the sink then places it by its timestamp. Until GStreamer 1.30 it
/// rounds that down, onto the other stream's last sample (gstaudiobasesink.c, "Fix rounding
/// when calculating render start/stop"); unmarked, it follows on. After a flush the sink starts
/// over anyway.
pub(super) fn follow_on_at_joins(sink: &gst::Element) {
    let Some(input) = sink.static_pad("sink") else {
        return;
    };
    let resync = gst::BufferFlags::DISCONT | gst::BufferFlags::RESYNC;
    let (played, joins) = (AtomicBool::new(false), AtomicBool::new(false));
    input.add_probe(
        gst::PadProbeType::BUFFER
            | gst::PadProbeType::EVENT_DOWNSTREAM
            | gst::PadProbeType::EVENT_FLUSH,
        move |_, info| {
            match &mut info.data {
                Some(gst::PadProbeData::Event(event)) => match event.type_() {
                    gst::EventType::Segment => {
                        joins.store(played.load(Ordering::Relaxed), Ordering::Relaxed)
                    }
                    gst::EventType::FlushStop => {
                        played.store(false, Ordering::Relaxed);
                        joins.store(false, Ordering::Relaxed);
                    }
                    _ => {}
                },
                Some(gst::PadProbeData::Buffer(buffer)) => {
                    played.store(true, Ordering::Relaxed);
                    if joins.swap(false, Ordering::Relaxed) && buffer.flags().intersects(resync) {
                        buffer.make_mut().unset_flags(resync);
                    }
                }
                _ => {}
            }
            gst::PadProbeReturn::Ok
        },
    );
}

/// The parser and the framer that pack a compressed stream into `bursts`.
pub(super) fn burst_chain(bursts: &gst::CapsRef) -> Result<[gst::Element; 2], BackendFailure> {
    let codec = bursts
        .structure(0)
        .and_then(|bursts| bursts.get::<&str>(audio_processing::IEC61937_CODEC).ok());
    let parser = gst::ElementFactory::make(if codec == Some("dts") {
        "dcaparse"
    } else {
        "ac3parse"
    })
    .build()
    .map_err(|error| BackendFailure::from(error.to_string()))?;
    Ok([parser, audio_processing::Iec61937Framer::new().upcast()])
}

/// The bursts a compressed stream passes to the receiver behind a held output in, among the
/// tuples it may play; None where it doesn't pass and decodes instead.
fn bursts_for(
    device: &dyn DirectDevice,
    offered: &[OutputTuple],
    format: &gst::CapsRef,
    receiver_codecs: &[ReceiverCodec],
) -> Option<gst::Caps> {
    let bursts = audio_processing::iec61937_caps(format)?;
    let structure = bursts.structure(0)?;
    let codec = match structure
        .get::<&str>(audio_processing::IEC61937_CODEC)
        .ok()?
    {
        "ac3" => ReceiverCodec::Ac3,
        "eac3" => ReceiverCodec::Eac3,
        _ => ReceiverCodec::Dts,
    };
    let (rate, _) = caps_layout(format)?;
    let (burst_rate, _) = caps_layout(&bursts)?;
    receiver_takes(device, offered, receiver_codecs, codec, rate, burst_rate).then_some(bursts)
}

/// Whether the receiver behind `device` decodes `codec` at `rate`, sent in bursts at
/// `burst_rate` that the tuples `offered` carry.
fn receiver_takes(
    device: &dyn DirectDevice,
    offered: &[OutputTuple],
    receiver_codecs: &[ReceiverCodec],
    codec: ReceiverCodec,
    rate: u32,
    burst_rate: u32,
) -> bool {
    let carried = offered.iter().any(|tuple| {
        (tuple.format, tuple.rate, tuple.channels) == (SampleFormat::S16, burst_rate, 2)
    });
    carried
        && device
            .decodes(codec, rate)
            .unwrap_or_else(|| receiver_codecs.contains(&codec))
}

/// What a held output takes undecoded among the tuples `offered`, as the caps of the parsed
/// streams decodebin3 is to leave so: compressed audio the receiver behind it decodes, where
/// the tuples carry its bursts and Rufin's framer packs it, and DSD it takes as DSD itself or
/// as DoP.
pub(super) fn undecoded_caps(
    device: &dyn DirectDevice,
    offered: &[OutputTuple],
    settings: &BackendAudioSettings,
) -> gst::Caps {
    const RATES: [u32; 10] = [
        16_000, 22_050, 24_000, 32_000, 44_100, 48_000, 88_200, 96_000, 176_400, 192_000,
    ];
    let framed = audio_processing::iec61937_input();
    let mut caps = gst::Caps::new_empty();
    for (name, codec, bursts) in [
        ("audio/x-ac3", ReceiverCodec::Ac3, 1),
        ("audio/x-eac3", ReceiverCodec::Eac3, 4),
        ("audio/x-dts", ReceiverCodec::Dts, 1),
    ] {
        for rate in RATES {
            let codes = &settings.receiver_codecs;
            if receiver_takes(device, offered, codes, codec, rate, rate * bursts) {
                let stream = gst::Caps::builder(name).field("rate", rate as i32).build();
                caps.merge(framed.intersect(&stream));
            }
        }
    }
    let channels =
        (1..=8).flat_map(|channels| playback::DSD_RATES.map(|rate| DsdTuple { rate, channels }));
    for dsd in device.dsd().iter().copied().chain(channels) {
        if held_dsd(device, offered, settings.dop, dsd).is_some() {
            caps.merge(dsd_caps(&dsd));
        }
    }
    caps
}

/// The kind a stream that reaches a held output in `caps` plays to it as: its bursts, its DSD
/// as DSD itself or as DoP, else decoded samples.
pub(super) fn held_kind(
    device: &dyn DirectDevice,
    offered: &[OutputTuple],
    dop: bool,
    caps: &gst::CapsRef,
) -> HeldKind {
    if caps
        .structure(0)
        .is_some_and(|structure| structure.has_field(audio_processing::IEC61937_CODEC))
    {
        return HeldKind::Bursts(caps.to_owned());
    }
    dsd_format(caps)
        .and_then(|dsd| held_dsd(device, offered, dop, dsd))
        .map_or(HeldKind::Decoded, HeldKind::Dsd)
}

pub(super) fn tuple_caps(tuple: &OutputTuple) -> gst::Caps {
    let mut caps = gst::Caps::builder("audio/x-raw")
        .field("format", tuple.format.gst_name())
        .field("layout", "interleaved")
        .field("rate", tuple.rate as i32)
        .field("channels", i32::from(tuple.channels));
    if let Some(mask) = tuple.channel_mask {
        caps = caps.field("channel-mask", gst::Bitmask::new(mask));
    }
    caps.build()
}

/// The rate and channels of decoded or parsed audio caps.
pub(super) fn caps_layout(caps: &gst::CapsRef) -> Option<(u32, u16)> {
    let structure = caps.structure(0)?;
    let rate = structure.get::<i32>("rate").ok()?;
    let channels = structure.get::<i32>("channels").ok()?;
    Some((u32::try_from(rate).ok()?, u16::try_from(channels).ok()?))
}

pub(super) fn decoded_format(caps: &gst::CapsRef) -> Option<DecodedFormat> {
    if let Some(dsd) = dsd_format(caps) {
        return Some(DecodedFormat {
            float: false,
            bits: 1,
            rate: dsd.rate,
            channels: dsd.channels,
        });
    }
    let info = gstreamer_audio::AudioInfo::from_caps(caps).ok()?;
    Some(DecodedFormat {
        float: info.format_info().is_float(),
        bits: u8::try_from(info.depth()).ok()?,
        rate: info.rate(),
        channels: u16::try_from(info.channels()).ok()?,
    })
}

/// Lossy formats, which can't play bit-perfect: a queued one plays gapless in the session's
/// tuple, converted where it differs. Their parsed rate isn't always what decodes, either: AAC
/// may carry SBR, and Opus decodes at 48 kHz.
pub(super) fn lossy(caps: &gst::CapsRef) -> bool {
    caps.structure(0).is_some_and(|structure| {
        matches!(
            structure.name().as_str(),
            "audio/mpeg"
                | "audio/x-opus"
                | "audio/x-vorbis"
                | "audio/x-speex"
                | "audio/x-wma"
                | "audio/x-ac3"
                | "audio/x-eac3"
                | "audio/x-dts"
        )
    })
}

/// The silence an output plays first, to lock to a stream that opens or changes rate.
pub(super) const LOCK_DELAY: Duration = Duration::from_millis(50);

/// Silence in place of what passes `pad` while `muted`: nothing on a held output's path may
/// scale the samples.
fn mute_on(pad: &gst::Pad, silence: u8) -> Arc<AtomicBool> {
    let muted = Arc::new(AtomicBool::new(false));
    let silent = Arc::clone(&muted);
    pad.add_probe(gst::PadProbeType::BUFFER, move |_, info| {
        if silent.load(Ordering::Relaxed)
            && let Some(buffer) = info.buffer_mut()
            && let Ok(mut map) = buffer.make_mut().map_writable()
        {
            map.fill(silence);
        }
        gst::PadProbeReturn::Ok
    });
    muted
}

/// What a held output takes from its session.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum HeldKind {
    /// Decoded samples, in the tuple resolved for their layout. Two that overlap are summed.
    Decoded,
    /// IEC 61937 bursts in these caps, for the receiver behind the output.
    Bursts(gst::Caps),
    /// DSD bytes, which the device takes as DSD itself or packed as DoP.
    Dsd(HeldFormat),
}

impl HeldKind {
    /// Whether streams of this kind meet in the mixer: one that passes undecoded plays alone.
    pub(super) fn mixes(&self) -> bool {
        matches!(self, Self::Decoded)
    }

    /// Whether streams of `other` play on the same path to the device: bursts at the same
    /// rate whatever they carry, the same DSD, or decoded samples.
    pub(super) fn same_path(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Decoded, Self::Decoded) => true,
            (Self::Bursts(left), Self::Bursts(right)) => caps_layout(left) == caps_layout(right),
            (Self::Dsd(left), Self::Dsd(right)) => left == right,
            _ => false,
        }
    }

    /// What the device plays a stream that passes undecoded as.
    pub(super) fn format(&self) -> Option<HeldFormat> {
        match self {
            Self::Decoded => None,
            Self::Bursts(caps) => caps_layout(caps).map(|(rate, channels)| HeldFormat::Pcm {
                tuple: burst_tuple(rate, channels),
            }),
            Self::Dsd(format) => Some(*format),
        }
    }
}

/// The tuple IEC 61937 bursts at `rate` pass as: 16-bit samples, two channels.
fn burst_tuple(rate: u32, channels: u16) -> OutputTuple {
    OutputTuple {
        format: SampleFormat::S16,
        valid_bits: 16,
        rate,
        channels,
        channel_mask: None,
    }
}

/// What follows the mixer of an output session on a held output, for streams of one kind.
/// Decoded samples leave in the tuple resolved for the session's format, in 40 ms blocks, with
/// nothing on the way that changes them: one stream at its own level comes out as it went in,
/// two that overlap as their sum, and only a sample past full scale, which a lossy decode can
/// hold and a lossless one can't, meets a limiter instead of the converter's clipping. Bursts
/// go to the device's sink for them as they are; DSD is regrouped into what the device takes,
/// or packed into PCM samples as DoP. The packer lives here, with the device, so its markers
/// alternate on across every stream and the silence between them.
pub(super) struct HeldTail {
    bin: gst::Element,
    sink: gst::Element,
    /// Fixes the tuple the device plays decoded samples in, once the session has a format.
    tuple: Option<gst::Element>,
    kind: HeldKind,
    device: Arc<dyn DirectDevice>,
    offered: Vec<OutputTuple>,
    /// DSD the device doesn't take as it is goes as DoP.
    dop: bool,
    muted: Arc<AtomicBool>,
}

impl HeldTail {
    /// Plays streams of `kind` to `device` in the tuples `offered`: what it takes, as the
    /// output's settings allow.
    pub(super) fn new(
        device: &Arc<dyn DirectDevice>,
        offered: Vec<OutputTuple>,
        dop: bool,
        kind: HeldKind,
        name: &str,
    ) -> Result<Self, BackendFailure> {
        let failure = |error: gst::glib::BoolError| BackendFailure::from(error.to_string());
        let make = |factory: &str| gst::ElementFactory::make(factory).build().map_err(failure);
        let filter = |caps: gst::Caps| {
            let filter = make("capsfilter")?;
            filter.set_property("caps", caps);
            Ok::<_, BackendFailure>(filter)
        };
        let split = || {
            let split = make("audiobuffersplit")?;
            // Whole nanoseconds at every common rate: until GStreamer 1.30 an output drops the
            // first sample of a first block that isn't (gstaudiobasesink.c, "Clipped start").
            split.set_property("output-buffer-duration", gst::Fraction::new(1, 25));
            Ok::<_, BackendFailure>(split)
        };
        // The chain, the tuple filter, and the pad silence is written on with the byte that is
        // silent there.
        let (chain, tuple, (mute, silence)) = match &kind {
            HeldKind::Decoded => {
                let convert = make("audioconvert")?;
                convert.set_property_from_str("dithering", "none");
                convert.set_property_from_str("noise-shaping", "none");
                let tuple = make("capsfilter")?;
                let limiter =
                    audio_processing::effects::SafetyLimiter::new(&format!("{name}-limiter"));
                let mute = tuple.static_pad("src").expect("filter output");
                (
                    vec![
                        limiter.upcast(),
                        convert,
                        tuple.clone(),
                        split()?,
                        device.make_sink(name)?,
                    ],
                    Some(tuple),
                    (mute, 0),
                )
            }
            HeldKind::Bursts(bursts) => {
                let (rate, _) = caps_layout(bursts).ok_or("These bursts have no rate")?;
                let sink = device.make_burst_sink(name, rate)?;
                let mute = sink.static_pad("sink").expect("output input");
                (vec![sink], None, (mute, 0))
            }
            HeldKind::Dsd(HeldFormat::Dsd { tuple }) => {
                let regroup = make("dsdconvert")?;
                let mute = regroup.static_pad("sink").expect("converter input");
                (
                    vec![
                        regroup,
                        filter(dsd_caps(tuple))?,
                        device.make_dsd_sink(name)?,
                    ],
                    None,
                    (mute, audio_processing::DSD_SILENCE),
                )
            }
            HeldKind::Dsd(HeldFormat::Dop { tuple }) => {
                let packer = tuple
                    .format
                    .gst_name()
                    .parse::<gstreamer_audio::AudioFormat>()
                    .ok()
                    .and_then(audio_processing::DopPacker::new)
                    .ok_or("This output's samples can't carry DSD")?;
                let mute = packer.static_pad("sink").expect("packer input");
                (
                    vec![
                        packer.upcast(),
                        filter(tuple_caps(tuple))?,
                        split()?,
                        device.make_sink(name)?,
                    ],
                    None,
                    (mute, audio_processing::DSD_SILENCE),
                )
            }
            HeldKind::Dsd(HeldFormat::Pcm { .. }) => {
                return Err(BackendFailure::from(
                    "Decoded audio plays through the mixer",
                ));
            }
        };
        let sink = chain.last().expect("output path").clone();
        let bin = gst::Bin::new();
        bin.add_many(&chain).map_err(failure)?;
        gst::Element::link_many(&chain).map_err(failure)?;
        let ghost = gst::GhostPad::with_target(&chain[0].static_pad("sink").expect("path input"))
            .map_err(failure)?;
        ghost.set_active(true).map_err(failure)?;
        bin.add_pad(&ghost).map_err(failure)?;
        let muted = mute_on(&mute, silence);
        Ok(Self {
            bin: bin.upcast(),
            sink,
            tuple,
            kind,
            device: Arc::clone(device),
            offered,
            dop,
            muted,
        })
    }

    pub(super) fn element(&self) -> &gst::Element {
        &self.bin
    }

    pub(super) fn sink(&self) -> &gst::Element {
        &self.sink
    }

    pub(super) fn offered(&self) -> &[OutputTuple] {
        &self.offered
    }

    pub(super) fn kind(&self) -> &HeldKind {
        &self.kind
    }

    /// Whether this is a path to `device` in the tuples `offered`, with DSD it doesn't take
    /// as it is going as DoP where `dop` says.
    pub(super) fn plays(
        &self,
        device: &Arc<dyn DirectDevice>,
        offered: &[OutputTuple],
        dop: bool,
    ) -> bool {
        Arc::ptr_eq(&self.device, device) && self.offered == offered && self.dop == dop
    }

    /// The kind a stream that reaches the session in `caps` plays to the device as.
    pub(super) fn kind_for(&self, caps: &gst::CapsRef) -> HeldKind {
        held_kind(&*self.device, &self.offered, self.dop, caps)
    }

    /// A path to the same device for streams of `kind`.
    pub(super) fn for_kind(&self, kind: HeldKind, name: &str) -> Result<Self, BackendFailure> {
        Self::new(&self.device, self.offered.clone(), self.dop, kind, name)
    }

    /// The session plays streams of `layout`, a rate and channels, or none yet: the device
    /// plays the tuple resolved for them.
    pub(super) fn set_layout(&mut self, layout: Option<(u32, u16)>) {
        let Some(filter) = &self.tuple else {
            return;
        };
        let tuple =
            layout.and_then(|(rate, channels)| OutputTuple::resolve(&self.offered, rate, channels));
        filter.set_property(
            "caps",
            tuple.as_ref().map_or_else(gst::Caps::new_any, tuple_caps),
        );
    }

    pub(super) fn set_muted(&self, muted: bool) {
        self.muted.store(muted, Ordering::Relaxed);
    }
}

/// The levels test outputs were set to, the latest last.
#[cfg(test)]
pub(super) static TEST_LEVELS: Mutex<Vec<f64>> = Mutex::new(Vec::new());

/// A held test output: an appsink that takes exactly `tuples`.
#[cfg(test)]
#[derive(Debug)]
pub(super) struct TestDevice {
    pub(super) tuples: Vec<OutputTuple>,
    /// What it takes as DSD itself, in bytes with each byte's oldest bit first.
    pub(super) dsd: Vec<DsdTuple>,
    /// It plays decoded samples, DSD and bursts at the clock's pace, as a device does, where a
    /// test follows what happens while they play; else it takes them as fast as they come.
    pub(super) paced: bool,
}

#[cfg(test)]
impl DirectDevice for TestDevice {
    fn tuples(&self) -> &[OutputTuple] {
        &self.tuples
    }

    fn make_sink(&self, name: &str) -> Result<gst::Element, BackendFailure> {
        let sink = gstreamer_app::AppSink::builder()
            .name(name)
            .caps(&self.tuples.iter().map(tuple_caps).collect::<gst::Caps>())
            .sync(self.paced)
            .build();
        if self.paced {
            sink.set_max_buffers(8);
        }
        Ok(sink.upcast())
    }

    fn readback(&self) -> Result<Option<OutputTuple>, String> {
        Ok(None)
    }

    fn set_level(&self, gain: f64, _: bool) -> bool {
        TEST_LEVELS.lock().push(gain);
        false
    }

    fn has_own_volume(&self) -> bool {
        true
    }

    fn dsd(&self) -> &[DsdTuple] {
        &self.dsd
    }

    fn make_dsd_sink(&self, name: &str) -> Result<gst::Element, BackendFailure> {
        let caps = gst::Caps::builder("audio/x-dsd")
            .field("format", "DSDU8")
            .field("layout", "interleaved")
            .field("reversed-bytes", false)
            .build();
        let sink = gstreamer_app::AppSink::builder()
            .name(name)
            .caps(&caps)
            .sync(self.paced)
            .build();
        if self.paced {
            sink.set_max_buffers(8);
        }
        Ok(sink.upcast())
    }

    /// A receiver that decodes everything, where the tuples carry its bursts.
    fn decodes(&self, _: ReceiverCodec, _: u32) -> Option<bool> {
        Some(true)
    }

    fn make_burst_sink(&self, name: &str, rate: u32) -> Result<gst::Element, BackendFailure> {
        let caps = gstreamer_audio::AudioCapsBuilder::new_interleaved()
            .format(gstreamer_audio::AudioFormat::S16le)
            .channels(2)
            .rate(rate as i32)
            .build();
        let sink = gstreamer_app::AppSink::builder()
            .name(name)
            .caps(&caps)
            .sync(self.paced)
            .build();
        if self.paced {
            sink.set_max_buffers(8);
        }
        Ok(sink.upcast())
    }
}
