//! Persistent discovery subprocess. Only URIs and extracted facts cross this boundary.

use std::io::{self, BufRead, BufReader, Read, Write};
#[cfg(not(target_os = "android"))]
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use serde::{Deserialize, Serialize};

use super::{Discoverer, DiscovererResult, Metadata, gst, image_from_info, metadata_from_info};
use crate::{ImageBytes, SourceError};
use audio_processing::ensure_gstreamer_initialized;

#[derive(Serialize, Deserialize)]
struct Request<'a> {
    uri: &'a str,
    picture_index: Option<u32>,
}

#[derive(Serialize, Deserialize)]
pub(super) enum Reply {
    Metadata(Option<Box<Metadata>>),
    TimedOut,
    Image {
        length: usize,
        content_type: Option<String>,
        #[serde(skip)]
        bytes: Vec<u8>,
    },
    Error(String),
    NotFound,
}

#[cfg(not(target_os = "android"))]
pub(super) struct Client {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}

#[cfg(not(target_os = "android"))]
impl Client {
    pub(super) fn start(timeout_seconds: u64) -> io::Result<Self> {
        // Keep using the running build if an update replaced its executable on disk.
        #[cfg(target_os = "linux")]
        let mut command = Command::new("/proc/self/exe");
        #[cfg(not(target_os = "linux"))]
        let mut command = Command::new(std::env::current_exe()?);
        #[cfg(not(test))]
        command
            .arg("--discovery-worker")
            .arg(timeout_seconds.to_string());
        #[cfg(test)]
        command
            .args([
                "--exact",
                "file::discovery::process::tests::worker_process",
                "--nocapture",
            ])
            .env("RUFIN_DISCOVERY_TEST_TIMEOUT", timeout_seconds.to_string());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let output = BufReader::new(child.stdout.take().unwrap());
        let input = child.stdin.take().unwrap();
        let client = Self {
            child,
            input,
            output,
        };
        #[cfg(test)]
        let mut client = client;
        #[cfg(test)]
        {
            // Libtest writes its introduction before entering the worker test.
            let mut line = String::new();
            loop {
                line.clear();
                if client.output.read_line(&mut line)? == 0 {
                    return Err(io::Error::other("Discovery test worker did not start"));
                }
                if line.trim() == "discovery worker ready" {
                    break;
                }
            }
        }
        Ok(client)
    }

    pub(super) fn request(&mut self, uri: &str, picture_index: Option<u32>) -> io::Result<Reply> {
        let input = &mut self.input;
        serde_json::to_writer(&mut *input, &Request { uri, picture_index })?;
        input.write_all(b"\n")?;
        input.flush()?;
        let mut line = String::new();
        if self.output.read_line(&mut line)? == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "Discovery worker exited before returning a result",
            ));
        }
        let mut reply = serde_json::from_str(&line)?;
        if matches!(reply, Reply::TimedOut) {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "Media discovery timed out",
            ));
        }
        if let Reply::Image { length, bytes, .. } = &mut reply {
            bytes.resize(*length, 0);
            self.output.read_exact(bytes)?;
        }
        Ok(reply)
    }
}

#[cfg(not(target_os = "android"))]
impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Run Rufin's private discovery mode before starting the application runtime.
pub fn run_worker(timeout_seconds: u64) -> io::Result<()> {
    let worker = DiscoveryWorker::new(timeout_seconds)?;
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    let mut line = String::new();
    loop {
        line.clear();
        if input.read_line(&mut line)? == 0 {
            return Ok(());
        }
        worker.write_response(&line, &mut output)?;
        output.flush()?;
    }
}

/// A video's streams are known from its parsed caps, so discovery decodes no picture: a device's
/// decoder aborts the process on some files (Android's MediaCodec on the emulator's VP9) and is
/// shared with playback. Ranks are the process's, and an Android process holds several workers.
fn unranked_video_decoders() -> &'static [gst::ElementFactory] {
    static DECODERS: std::sync::OnceLock<Vec<gst::ElementFactory>> = std::sync::OnceLock::new();
    DECODERS.get_or_init(|| {
        use gst::prelude::*;
        let decoders = gst::ElementFactory::factories_with_type(
            gst::ElementFactoryType::DECODER | gst::ElementFactoryType::MEDIA_VIDEO,
            gst::Rank::MARGINAL,
        );
        for decoder in &decoders {
            decoder.set_rank(gst::Rank::NONE);
        }
        decoders.into_iter().collect()
    })
}

/// Shared extraction used inside the desktop worker and Android discovery service.
pub struct DiscoveryWorker {
    discoverer: Discoverer,
    /// The video decoders playback may plug, which discovery itself never plugs.
    video_decoders: &'static [gst::ElementFactory],
}

impl DiscoveryWorker {
    pub fn new(timeout_seconds: u64) -> io::Result<Self> {
        ensure_gstreamer_initialized().map_err(io::Error::other)?;
        Ok(Self {
            discoverer: Discoverer::new(gst::ClockTime::from_seconds(timeout_seconds))
                .map_err(io::Error::other)?,
            video_decoders: unranked_video_decoders(),
        })
    }

    pub fn request(&self, request: &str) -> io::Result<Vec<u8>> {
        let mut output = Vec::new();
        self.write_response(request, &mut output)?;
        Ok(output)
    }

    fn write_response(&self, request: &str, mut output: impl Write) -> io::Result<()> {
        let request: Request<'_> = serde_json::from_str(request)?;
        let info = self.discoverer.discover_uri(request.uri).ok();
        let response = match (info, request.picture_index) {
            (Some(info), _) if info.result() == DiscovererResult::Timeout => Reply::TimedOut,
            (Some(info), Some(index)) => match image_from_info(&info, self.video_decoders, index) {
                Ok(ImageBytes {
                    bytes,
                    content_type,
                }) => Reply::Image {
                    length: bytes.len(),
                    content_type,
                    bytes,
                },
                Err(SourceError::NotFound) => Reply::NotFound,
                Err(error) => Reply::Error(error.to_string()),
            },
            (Some(info), None) => {
                Reply::Metadata(metadata_from_info(&info, self.video_decoders).map(Box::new))
            }
            (None, _) => Reply::Metadata(None),
        };
        serde_json::to_writer(&mut output, &response)?;
        output.write_all(b"\n")?;
        if let Reply::Image { bytes, .. } = response {
            output.write_all(&bytes)?;
        }
        Ok(())
    }
}

#[cfg(target_os = "android")]
pub trait DiscoverySession: Send {
    fn request(&mut self, request: &str) -> io::Result<Vec<u8>>;
}

#[cfg(target_os = "android")]
pub trait DiscoveryHost: Send + Sync {
    fn start(&self, timeout_seconds: u64) -> io::Result<Box<dyn DiscoverySession>>;
}

#[cfg(target_os = "android")]
static HOST: std::sync::OnceLock<std::sync::Arc<dyn DiscoveryHost>> = std::sync::OnceLock::new();

#[cfg(target_os = "android")]
pub fn install_discovery_host(host: std::sync::Arc<dyn DiscoveryHost>) {
    let _ = HOST.set(host);
}

#[cfg(target_os = "android")]
pub(super) struct Client {
    session: Box<dyn DiscoverySession>,
}

#[cfg(target_os = "android")]
impl Client {
    pub(super) fn start(timeout_seconds: u64) -> io::Result<Self> {
        let host = HOST
            .get()
            .ok_or_else(|| io::Error::other("Android discovery host is not initialized"))?;
        Ok(Self {
            session: host.start(timeout_seconds)?,
        })
    }

    pub(super) fn request(&mut self, uri: &str, picture_index: Option<u32>) -> io::Result<Reply> {
        let request = serde_json::to_string(&Request { uri, picture_index })?;
        let response = self.session.request(&request)?;
        let mut response = BufReader::new(response.as_slice());
        let mut line = String::new();
        if response.read_line(&mut line)? == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "Discovery service exited before returning a result",
            ));
        }
        let mut reply: Reply = serde_json::from_str(&line)?;
        if matches!(reply, Reply::TimedOut) {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "Media discovery timed out",
            ));
        }
        if let Reply::Image { length, bytes, .. } = &mut reply {
            bytes.resize(*length, 0);
            response.read_exact(bytes)?;
        }
        Ok(reply)
    }
}

#[cfg(all(test, not(target_os = "android")))]
mod tests {
    use std::fs;
    use std::io::Write;

    use lofty::config::WriteOptions;
    use lofty::prelude::{Accessor, TagExt};
    use lofty::tag::{Tag, TagType};

    use super::super::{Reader, read_image_input};
    use crate::file::local::media::read_media;
    use crate::file::media::{MediaRead, Worker};

    #[test]
    #[allow(clippy::exit)] // The subprocess must not append libtest output to its protocol.
    fn worker_process() {
        let Ok(timeout) = std::env::var("RUFIN_DISCOVERY_TEST_TIMEOUT") else {
            return;
        };
        writeln!(std::io::stdout().lock(), "\ndiscovery worker ready").unwrap();
        let result = super::run_worker(timeout.parse().unwrap());
        std::process::exit(if result.is_ok() { 0 } else { 1 });
    }

    #[test]
    fn discovery_survives_worker_exit_and_preserves_metadata_and_artwork() {
        use base64::Engine;

        let directory = tempfile::tempdir().unwrap();
        let audio = directory.path().join("音楽 with spaces.bin");
        let mut frame = vec![0; 417];
        frame[..4].copy_from_slice(&[0xff, 0xfb, 0x90, 0x00]);
        fs::write(&audio, frame.repeat(40)).unwrap();
        let picture = base64::engine::general_purpose::STANDARD.decode(
            "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+aL1sAAAAASUVORK5CYII="
        ).unwrap();
        let mut tag = Tag::new(TagType::Id3v2);
        tag.set_title("A title".into());
        tag.set_artist("An artist".into());
        tag.push_picture(
            lofty::picture::Picture::unchecked(picture.clone())
                .mime_type(lofty::picture::MimeType::Png)
                .pic_type(lofty::picture::PictureType::CoverFront)
                .build(),
        );
        tag.save_to_path(&audio, WriteOptions::new()).unwrap();
        let uri = url::Url::from_file_path(&audio).unwrap();
        let mut reader = Reader::default();
        let mut file = fs::File::open(&audio).unwrap();
        let metadata = reader.read_input(&mut file, uri.as_str()).unwrap().unwrap();
        assert_eq!(metadata.title.as_deref(), Some("A title"));
        assert_eq!(metadata.artist.as_deref(), Some("An artist"));
        let image = read_image_input(
            &mut reader,
            &mut file,
            uri.as_str(),
            metadata.artwork_index.unwrap(),
        )
        .unwrap();
        assert_eq!(image.bytes, picture);
        assert_eq!(image.content_type.as_deref(), Some("image/png"));

        let child = &mut reader.process.as_mut().unwrap().child;
        child.kill().unwrap();
        child.wait().unwrap();
        // Leading junk makes the shared media reader require discovery.
        let mut bytes = vec![0; 32];
        bytes.extend(fs::read(&audio).unwrap());
        fs::write(&audio, bytes).unwrap();
        let mut worker = Worker { discovery: reader };
        assert!(matches!(
            read_media(&mut worker, audio.clone(), None),
            MediaRead::Unreadable
        ));
        assert!(matches!(
            read_media(&mut worker, audio.clone(), None),
            MediaRead::Accepted(_)
        ));

        let text = directory.path().join("license.txt");
        fs::write(&text, b"Creative Commons\nThis is a license, not audio.\n").unwrap();
        // Old GStreamer crashes; fixed versions return a normal rejection.
        let text_result = read_media(&mut worker, text, None);
        assert!(matches!(
            text_result,
            MediaRead::Rejected | MediaRead::Unreadable
        ));
        let audio_result = read_media(&mut worker, audio, None);
        assert!(
            matches!(audio_result, MediaRead::Accepted(_)),
            "Audio after text probe: {audio_result:?}; text probe: {text_result:?}"
        );
    }

    #[tokio::test]
    async fn discovery_timeout_does_not_reject_the_next_audio_stream() {
        use std::time::Duration;
        use wiremock::matchers::path;
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        let mut frame = vec![0; 417];
        frame[..4].copy_from_slice(&[0xff, 0xfb, 0x90, 0x00]);
        let bytes = frame.repeat(40);
        Mock::given(path("/slow"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_bytes(bytes.clone())
                    .set_delay(Duration::from_secs(3)),
            )
            .mount(&server)
            .await;
        Mock::given(path("/audio"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_bytes(bytes.clone())
                    .set_delay(Duration::from_secs(2)),
            )
            .mount(&server)
            .await;
        let slow_uri = format!("{}/slow", server.uri());
        let audio_uri = format!("{}/audio", server.uri());
        tokio::task::spawn_blocking(move || {
            let mut reader = Reader::default();
            let network_timeout = reader.timeout_seconds.replace(1);
            let mut input = std::io::Cursor::new(bytes);
            let error = reader.read_input(&mut input, &slow_uri).unwrap_err();
            assert_eq!(error.kind(), std::io::ErrorKind::TimedOut);
            reader.timeout_seconds = network_timeout;
            assert!(reader.read_input(&mut input, &audio_uri).unwrap().is_some());
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn discovery_reads_the_existing_network_stream_uri() {
        use wiremock::matchers::{method, path, query_param};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        let mut frame = vec![0; 417];
        frame[..4].copy_from_slice(&[0xff, 0xfb, 0x90, 0x00]);
        let bytes = frame.repeat(40);
        Mock::given(method("GET"))
            .and(path("/stream"))
            .and(query_param("token", "private-stream"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(bytes.clone()))
            .mount(&server)
            .await;
        let uri = format!("{}/stream?token=private-stream", server.uri());
        tokio::task::spawn_blocking(move || {
            Reader::default().read_input(&mut std::io::Cursor::new(bytes), &uri)
        })
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    }

    /// Writes a Matroska file with one audio stream per `streams` branch, each ending in the
    /// muxer named `mux`.
    fn write_matroska(path: &std::path::Path, streams: &[&str]) {
        use gstreamer_pbutils::gst;
        use gstreamer_pbutils::gst::prelude::*;

        audio_processing::ensure_gstreamer_initialized().expect("initialize GStreamer");
        let line = std::iter::once("matroskamux name=mux ! filesink name=file".to_owned())
            .chain(streams.iter().map(|stream| {
                format!("audiotestsrc num-buffers=40 samplesperbuffer=1536 ! {stream} ! mux.")
            }))
            .collect::<Vec<_>>()
            .join(" ");
        let written = gst::parse::launch(&line).expect("fixture pipeline");
        // Set apart from the launch line, which reads a Windows path's separators as escapes.
        (written.downcast_ref::<gst::Bin>())
            .and_then(|bin| bin.by_name("file"))
            .expect("fixture file sink")
            .set_property("location", path.to_str().expect("fixture path"));
        written
            .set_state(gst::State::Playing)
            .expect("write the fixture");
        let done = written.bus().expect("fixture bus").timed_pop_filtered(
            gst::ClockTime::from_seconds(30),
            &[gst::MessageType::Eos, gst::MessageType::Error],
        );
        assert!(
            matches!(
                done.as_ref().map(|message| message.view()),
                Some(gst::MessageView::Eos(_))
            ),
            "the fixture was not written: {done:?}"
        );
        written
            .set_state(gst::State::Null)
            .expect("close the fixture");
    }

    #[test]
    fn a_surround_stream_after_a_stereo_one_marks_the_track() {
        const STEREO_FLAC: &str = "audio/x-raw,rate=48000,channels=2 ! flacenc";
        const ATMOS_LIKE_EAC3: &str =
            "audio/x-raw,rate=48000,channels=6,channel-mask=(bitmask)0x3f ! avenc_eac3 ! ac3parse";
        let directory = tempfile::tempdir().unwrap();
        let mut worker = Worker {
            discovery: Reader::default(),
        };
        let mut read = |name: &str, streams: &[&str]| {
            let path = directory.path().join(name);
            write_matroska(&path, streams);
            match read_media(&mut worker, path, None) {
                MediaRead::Accepted(track) => track.track.metadata,
                other => panic!("{name} was not read: {other:?}"),
            }
        };

        let two_track = read("two-track.mka", &[STEREO_FLAC, ATMOS_LIKE_EAC3]);
        assert!(
            two_track.surround,
            "an E-AC-3 6-channel second stream is surround"
        );
        // The audio properties still describe the stream that plays, the first one.
        assert_eq!(two_track.audio_properties.channels, Some(2));

        let stereo = read("stereo.mka", &[STEREO_FLAC]);
        assert!(!stereo.surround, "stereo FLAC is not surround");
    }
}
