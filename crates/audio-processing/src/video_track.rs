//! Whether a file holds a video track, read from its container's track list.

use std::io::{self, Read, Seek, SeekFrom};

/// How many boxes, elements, objects or pages one level of a file is looked through.
const MOST_ITEMS: usize = 1024;

const ASF_HEADER: [u8; 16] = [
    0x30, 0x26, 0xb2, 0x75, 0x8e, 0x66, 0xcf, 0x11, 0xa6, 0xd9, 0x00, 0xaa, 0x00, 0x62, 0xce, 0x6c,
];
const ASF_STREAM_PROPERTIES: [u8; 16] = [
    0x91, 0x07, 0xdc, 0xb7, 0xb7, 0xa9, 0xcf, 0x11, 0x8e, 0xe6, 0x00, 0xc0, 0x0c, 0x20, 0x53, 0x65,
];
const ASF_HEADER_EXTENSION: [u8; 16] = [
    0xb5, 0x03, 0xbf, 0x5f, 0x2e, 0xa9, 0xcf, 0x11, 0x8e, 0xe3, 0x00, 0xc0, 0x0c, 0x20, 0x53, 0x65,
];
const ASF_EXTENDED_STREAM_PROPERTIES: [u8; 16] = [
    0xcb, 0xa5, 0xe6, 0x14, 0x72, 0xc6, 0x32, 0x43, 0x83, 0x99, 0xa9, 0x69, 0x52, 0x06, 0x5b, 0x5a,
];
const ASF_VIDEO: [u8; 16] = [
    0xc0, 0xef, 0x19, 0xbc, 0x4d, 0x5b, 0xcf, 0x11, 0xa8, 0xfd, 0x00, 0x80, 0x5f, 0x5c, 0x44, 0x2b,
];
/// The first packets of Ogg's video streams: Theora, Dirac, VP8, OGM video and Daala.
const OGG_VIDEO: [&[u8]; 5] = [
    b"\x80theora",
    b"BBCD\0",
    b"OVP80",
    b"\x01video\0\0\0",
    b"\x80daala",
];
const MATROSKA_SEGMENT: u32 = 0x1853_8067;
const MATROSKA_SEEK_HEAD: u32 = 0x114d_9b74;
const MATROSKA_SEEK: u32 = 0x4dbb;
const MATROSKA_SEEK_ID: u32 = 0x53ab;
const MATROSKA_SEEK_POSITION: u32 = 0x53ac;
const MATROSKA_TRACKS: u32 = 0x1654_ae6b;
const MATROSKA_TRACK_ENTRY: u32 = 0xae;
const MATROSKA_TRACK_TYPE: u32 = 0x83;
const MATROSKA_CLUSTER: u32 = 0x1f43_b675;

/// Whether the file holds a track GStreamer's demuxer hands out as video, a disabled one or
/// one of a single picture included: an MP4 or QuickTime track of handler `vide`, a Matroska
/// or WebM video track, an Ogg Theora, Dirac, VP8, OGM video or Daala stream, or an ASF video
/// stream. AVI, FLV, RealMedia and MPEG program and transport streams count as holding one.
/// Other files hold audio only. An error is a track list that could not be read.
pub fn holds_video_track(input: &mut (impl Read + Seek)) -> io::Result<bool> {
    let mut head = [0; 400];
    let length = read_some(input, &mut head)?;
    let head = &head[..length];
    let at = |offset: usize, magic: &[u8]| head.get(offset..offset + magic.len()) == Some(magic);
    let mp4 = [
        b"ftyp", b"moov", b"mdat", b"free", b"skip", b"wide", b"pnot",
    ];
    if mp4.iter().any(|kind| at(4, *kind)) {
        return mp4_holds_video(input);
    }
    if at(0, &[0x1a, 0x45, 0xdf, 0xa3]) {
        return matroska_holds_video(input);
    }
    if at(0, b"OggS") {
        return ogg_holds_video(input);
    }
    if at(0, &ASF_HEADER) {
        return asf_holds_video(input);
    }
    // Transport stream packets, plain or with a timecode ahead of each, start with 0x47.
    let transport = |start: usize, size: usize| (0..3).all(|n| at(start + n * size, &[0x47]));
    Ok(at(0, b"RIFF") && at(8, b"AVI ")
        || at(0, b"FLV\x01")
        || at(0, b".RMF")
        || at(0, &[0, 0, 1, 0xba])
        || transport(0, 188)
        || transport(4, 192))
}

fn mp4_holds_video(input: &mut (impl Read + Seek)) -> io::Result<bool> {
    let end = input.seek(SeekFrom::End(0))?;
    let Some((body, end)) = mp4_child(input, 0, end, b"moov")? else {
        return Err(invalid("MP4 file without a movie box"));
    };
    let mut offset = body;
    for _ in 0..MOST_ITEMS {
        let Some((kind, body, next)) = mp4_box(input, offset, end)? else {
            return Ok(false);
        };
        match &kind {
            b"trak" => {
                if let Some((media, media_end)) = mp4_child(input, body, next, b"mdia")?
                    && let Some((handler, _)) = mp4_child(input, media, media_end, b"hdlr")?
                {
                    // Version and flags, then a field that is always zero, then the handler.
                    let mut kind = [0; 4];
                    input.seek(SeekFrom::Start(handler + 8))?;
                    input.read_exact(&mut kind)?;
                    if kind == *b"vide" {
                        return Ok(true);
                    }
                }
            }
            b"cmov" => return Err(invalid("compressed MP4 movie box")),
            _ => {}
        }
        offset = next;
    }
    Err(invalid("too many MP4 boxes"))
}

/// The body of the first box of `kind` between `start` and `end`, and where it ends.
fn mp4_child(
    input: &mut (impl Read + Seek),
    start: u64,
    end: u64,
    kind: &[u8; 4],
) -> io::Result<Option<(u64, u64)>> {
    let mut offset = start;
    for _ in 0..MOST_ITEMS {
        let Some((found, body, next)) = mp4_box(input, offset, end)? else {
            return Ok(None);
        };
        if found == *kind {
            return Ok(Some((body, next)));
        }
        offset = next;
    }
    Err(invalid("too many MP4 boxes"))
}

/// The box at `offset`: its kind, where its body starts and where it ends.
fn mp4_box(
    input: &mut (impl Read + Seek),
    offset: u64,
    end: u64,
) -> io::Result<Option<([u8; 4], u64, u64)>> {
    if offset.saturating_add(8) > end {
        return Ok(None);
    }
    let mut header = [0; 16];
    input.seek(SeekFrom::Start(offset))?;
    input.read_exact(&mut header[..8])?;
    let kind = header[4..8].try_into().expect("4 bytes");
    let (size, body) = match u32::from_be_bytes(header[..4].try_into().expect("4 bytes")) {
        // The last box runs to the end.
        0 => (end - offset, offset + 8),
        1 => {
            input.read_exact(&mut header[8..])?;
            let size = u64::from_be_bytes(header[8..].try_into().expect("8 bytes"));
            (size, offset + 16)
        }
        size => (u64::from(size), offset + 8),
    };
    if size < body - offset {
        return Err(invalid("MP4 box shorter than its header"));
    }
    Ok(Some((kind, body, offset.saturating_add(size).min(end))))
}

fn matroska_holds_video(input: &mut (impl Read + Seek)) -> io::Result<bool> {
    let end = input.seek(SeekFrom::End(0))?;
    let Some((segment, segment_end)) = ebml_child(input, 0, end, MATROSKA_SEGMENT)? else {
        return Err(invalid("Matroska file without a segment"));
    };
    let mut tracks_at = None;
    let mut offset = segment;
    for _ in 0..MOST_ITEMS {
        let Some((id, body, next)) = ebml_element(input, offset, segment_end)? else {
            break;
        };
        match id {
            MATROSKA_TRACKS => return matroska_tracks_hold_video(input, body, next),
            MATROSKA_SEEK_HEAD if tracks_at.is_none() => {
                tracks_at = matroska_tracks_position(input, body, next)?
                    .map(|position| segment.saturating_add(position));
            }
            // Clusters run on to the end; past them the seek head says where the tracks are.
            MATROSKA_CLUSTER => break,
            _ => {}
        }
        offset = next;
    }
    let Some(at) = tracks_at else {
        return Err(invalid("Matroska file without a track list"));
    };
    match ebml_element(input, at, segment_end)? {
        Some((MATROSKA_TRACKS, body, next)) => matroska_tracks_hold_video(input, body, next),
        _ => Err(invalid("Matroska seek head points past its track list")),
    }
}

fn matroska_tracks_hold_video(
    input: &mut (impl Read + Seek),
    start: u64,
    end: u64,
) -> io::Result<bool> {
    let mut offset = start;
    for _ in 0..MOST_ITEMS {
        let Some((id, body, next)) = ebml_element(input, offset, end)? else {
            return Ok(false);
        };
        if id == MATROSKA_TRACK_ENTRY
            && let Some((kind, kind_end)) = ebml_child(input, body, next, MATROSKA_TRACK_TYPE)?
            && ebml_uint(input, kind, kind_end)? == 1
        {
            return Ok(true);
        }
        offset = next;
    }
    Err(invalid("too many Matroska tracks"))
}

/// Where the seek head says the track list is, from the start of the segment's body.
fn matroska_tracks_position(
    input: &mut (impl Read + Seek),
    start: u64,
    end: u64,
) -> io::Result<Option<u64>> {
    let mut offset = start;
    for _ in 0..MOST_ITEMS {
        let Some((id, body, next)) = ebml_element(input, offset, end)? else {
            return Ok(None);
        };
        if id == MATROSKA_SEEK
            && let Some((target, target_end)) = ebml_child(input, body, next, MATROSKA_SEEK_ID)?
            && target_end - target == 4
        {
            let mut target_id = [0; 4];
            input.seek(SeekFrom::Start(target))?;
            input.read_exact(&mut target_id)?;
            if u32::from_be_bytes(target_id) == MATROSKA_TRACKS
                && let Some((position, position_end)) =
                    ebml_child(input, body, next, MATROSKA_SEEK_POSITION)?
            {
                return ebml_uint(input, position, position_end).map(Some);
            }
        }
        offset = next;
    }
    Err(invalid("too many Matroska seek entries"))
}

/// The body of the first element of `id` between `start` and `end`, and where it ends.
fn ebml_child(
    input: &mut (impl Read + Seek),
    start: u64,
    end: u64,
    id: u32,
) -> io::Result<Option<(u64, u64)>> {
    let mut offset = start;
    for _ in 0..MOST_ITEMS {
        let Some((found, body, next)) = ebml_element(input, offset, end)? else {
            return Ok(None);
        };
        if found == id {
            return Ok(Some((body, next)));
        }
        offset = next;
    }
    Err(invalid("too many Matroska elements"))
}

/// The element at `offset`: its ID, where its body starts and where it ends. One of unknown
/// size runs to `end`.
fn ebml_element(
    input: &mut (impl Read + Seek),
    offset: u64,
    end: u64,
) -> io::Result<Option<(u32, u64, u64)>> {
    if offset >= end {
        return Ok(None);
    }
    let mut header = [0; 12];
    input.seek(SeekFrom::Start(offset))?;
    let read = read_some(input, &mut header[..12.min((end - offset) as usize)])?;
    let header = &header[..read];
    let id_length = vint_length(header.first(), 4)?;
    let size_length = vint_length(header.get(id_length), 8)?;
    let Some(size) = header.get(id_length..id_length + size_length) else {
        return Err(invalid("Matroska element cut short"));
    };
    let id = header[..id_length]
        .iter()
        .fold(0, |id, byte| id << 8 | u32::from(*byte));
    let marker = 1u64 << (7 * size_length);
    let size = size
        .iter()
        .fold(0, |size, byte| size << 8 | u64::from(*byte))
        & (marker - 1);
    let body = offset + (id_length + size_length) as u64;
    let next = if size == marker - 1 {
        end
    } else {
        body.saturating_add(size).min(end)
    };
    Ok(Some((id, body, next)))
}

/// How many bytes an EBML number starting with `first` takes.
fn vint_length(first: Option<&u8>, most: usize) -> io::Result<usize> {
    let length = first.map_or(9, |first| first.leading_zeros() as usize + 1);
    if length > most {
        return Err(invalid("Matroska number too long"));
    }
    Ok(length)
}

fn ebml_uint(input: &mut (impl Read + Seek), start: u64, end: u64) -> io::Result<u64> {
    let mut bytes = [0; 8];
    let length = end - start;
    if length > 8 {
        return Err(invalid("Matroska number too long"));
    }
    input.seek(SeekFrom::Start(start))?;
    input.read_exact(&mut bytes[..length as usize])?;
    Ok(bytes[..length as usize]
        .iter()
        .fold(0, |value, byte| value << 8 | u64::from(*byte)))
}

/// The streams of an Ogg file open on the pages that begin them, all ahead of their data.
fn ogg_holds_video(input: &mut (impl Read + Seek)) -> io::Result<bool> {
    let mut offset = 0;
    for _ in 0..MOST_ITEMS {
        let mut header = [0; 27];
        input.seek(SeekFrom::Start(offset))?;
        if read_some(input, &mut header)? < header.len() {
            return Ok(false);
        }
        if header[..4] != *b"OggS" {
            return Err(invalid("broken Ogg page"));
        }
        if header[5] & 0x02 == 0 {
            return Ok(false);
        }
        let mut segments = vec![0; usize::from(header[26])];
        input.read_exact(&mut segments)?;
        let body = segments
            .iter()
            .map(|length| u64::from(*length))
            .sum::<u64>();
        let mut packet = [0; 9];
        let read = read_some(input, &mut packet[..9.min(body as usize)])?;
        if OGG_VIDEO
            .iter()
            .any(|magic| packet[..read].starts_with(magic))
        {
            return Ok(true);
        }
        offset += 27 + segments.len() as u64 + body;
    }
    Err(invalid("too many Ogg streams"))
}

fn asf_holds_video(input: &mut (impl Read + Seek)) -> io::Result<bool> {
    let mut header = [0; 30];
    input.seek(SeekFrom::Start(0))?;
    input.read_exact(&mut header)?;
    let size = u64::from_le_bytes(header[16..24].try_into().expect("8 bytes"));
    asf_objects_hold_video(input, 30, size)
}

fn asf_objects_hold_video(
    input: &mut (impl Read + Seek),
    start: u64,
    end: u64,
) -> io::Result<bool> {
    let mut offset = start;
    for _ in 0..MOST_ITEMS {
        let mut header = [0; 24];
        if offset.saturating_add(24) > end {
            return Ok(false);
        }
        input.seek(SeekFrom::Start(offset))?;
        input.read_exact(&mut header)?;
        let size = u64::from_le_bytes(header[16..].try_into().expect("8 bytes"));
        if size < 24 {
            return Err(invalid("ASF object shorter than its header"));
        }
        let next = offset.saturating_add(size).min(end);
        let body = offset + 24;
        let kind: [u8; 16] = header[..16].try_into().expect("16 bytes");
        let holds = match kind {
            ASF_STREAM_PROPERTIES => {
                let mut kind = [0; 16];
                input.read_exact(&mut kind)?;
                kind == ASF_VIDEO
            }
            // Two fields, then the size of the objects that follow.
            ASF_HEADER_EXTENSION => asf_objects_hold_video(input, body + 22, next)?,
            // Its own fields, names and payload extensions, then the stream's properties when
            // it has them here.
            ASF_EXTENDED_STREAM_PROPERTIES => {
                let mut bytes = vec![0; (next - body).min(64 * 1024) as usize];
                input.read_exact(&mut bytes)?;
                bytes.windows(40).any(|object| {
                    object[..16] == ASF_STREAM_PROPERTIES && object[24..40] == ASF_VIDEO
                })
            }
            _ => false,
        };
        if holds {
            return Ok(true);
        }
        offset = next;
    }
    Err(invalid("too many ASF objects"))
}

fn read_some(input: &mut impl Read, buffer: &mut [u8]) -> io::Result<usize> {
    let mut read = 0;
    while read < buffer.len() {
        match input.read(&mut buffer[read..]) {
            Ok(0) => break,
            Ok(count) => read += count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(read)
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn holds(bytes: Vec<u8>) -> bool {
        holds_video_track(&mut Cursor::new(bytes)).expect("track list read")
    }

    fn boxed(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        [&(body.len() as u32 + 8).to_be_bytes()[..], kind, body].concat()
    }

    /// An MP4 file of tracks of these handlers, its movie box after the media.
    fn mp4(handlers: &[&[u8; 4]]) -> Vec<u8> {
        let track = |handler: &[u8; 4]| {
            let handler = boxed(b"hdlr", &[&[0; 8][..], handler, &[0; 13]].concat());
            boxed(
                b"trak",
                &boxed(b"mdia", &[boxed(b"mdhd", &[0; 24]), handler].concat()),
            )
        };
        let tracks = handlers
            .iter()
            .map(|handler| track(handler))
            .collect::<Vec<_>>();
        let media = boxed(b"mdat", &[0; 100_000]);
        [
            boxed(b"ftyp", b"M4A \0\0\0\0"),
            media,
            boxed(b"moov", &tracks.concat()),
        ]
        .concat()
    }

    fn element(id: u32, body: &[u8]) -> Vec<u8> {
        let id = id.to_be_bytes();
        let id = &id[id.iter().position(|byte| *byte != 0).expect("an ID")..];
        [id, &[1], &(body.len() as u64).to_be_bytes()[1..], body].concat()
    }

    /// A Matroska file of tracks of these types, after its first cluster when `late`.
    fn matroska(types: &[u8], late: bool) -> Vec<u8> {
        let entry = |kind: &u8| {
            element(
                MATROSKA_TRACK_ENTRY,
                &element(MATROSKA_TRACK_TYPE, &[*kind]),
            )
        };
        let tracks = element(
            MATROSKA_TRACKS,
            &types.iter().map(entry).collect::<Vec<_>>().concat(),
        );
        let cluster = element(MATROSKA_CLUSTER, &[0; 1000]);
        let seek_head = |position: u64| {
            let target = element(MATROSKA_SEEK_ID, &MATROSKA_TRACKS.to_be_bytes());
            let position = element(MATROSKA_SEEK_POSITION, &position.to_be_bytes());
            element(
                MATROSKA_SEEK_HEAD,
                &element(MATROSKA_SEEK, &[target, position].concat()),
            )
        };
        let segment = if late {
            let position = (seek_head(0).len() + cluster.len()) as u64;
            [seek_head(position), cluster, tracks].concat()
        } else {
            [seek_head(0), tracks, cluster].concat()
        };
        let header = element(0x1a45_dfa3, &element(0x4282, b"webm"));
        [header, element(MATROSKA_SEGMENT, &segment)].concat()
    }

    fn ogg_page(begins: bool, packet: &[u8]) -> Vec<u8> {
        let kind = if begins { 2 } else { 0 };
        [
            &b"OggS\0"[..],
            &[kind],
            &[0; 20],
            &[1, packet.len() as u8],
            packet,
        ]
        .concat()
    }

    #[test]
    fn mp4_video_and_picture_tracks_count_text_tracks_do_not() {
        assert!(holds(mp4(&[b"vide", b"soun"])));
        assert!(holds(mp4(&[b"soun", b"vide"])));
        assert!(!holds(mp4(&[b"soun", b"text", b"soun"])));
    }

    #[test]
    fn matroska_video_tracks_count_wherever_the_track_list_is() {
        assert!(holds(matroska(&[2, 1], false)));
        assert!(holds(matroska(&[1], true)));
        assert!(!holds(matroska(&[2, 0x11], false)));
        assert!(!holds(matroska(&[2], true)));
    }

    #[test]
    fn ogg_video_streams_count_audio_streams_do_not() {
        let vorbis = ogg_page(true, b"\x01vorbis\0\0\0\0");
        let theora = ogg_page(true, b"\x80theora\x03\x02");
        let data = ogg_page(false, b"\x80theora\x03\x02");
        assert!(holds([vorbis.clone(), theora].concat()));
        assert!(!holds([vorbis, data].concat()));
        assert!(!holds(ogg_page(true, b"OpusHead\x01\x02")));
    }

    #[test]
    fn audio_only_formats_hold_no_video() {
        assert!(!holds([&b"fLaC\0\0\0\x22"[..], &[0; 600]].concat()));
        assert!(!holds([&b"ID3\x04\0\0\0\0\0\0"[..], &[0xff; 600]].concat()));
    }
}
