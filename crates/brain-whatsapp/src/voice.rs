//! Voice notes becoming words. The newest line still waiting has its audio fetched from WhatsApp's
//! media hosts, decoded and given to `brain meet` on this computer, all in memory: no audio is
//! written to disk. The fetch is a plain HTTPS GET with no client and no stanza, so nothing is sent
//! to anyone.

use std::io;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, anyhow, ensure};
use brain_index::store::Store;
use brain_index::whatsapp::WaVoice;
use brain_platform::keychain::Item;
use brain_platform::process::fed;
use jiff::Timestamp;
use opus_pure::{MAX_PACKET_SAMPLES, OggOpusReader, OpusDecoder};
use whatsapp_rust::TokioRuntime;
use whatsapp_rust::download::{DownloadLimits, MediaDownloader};
use whatsapp_rust::http::HttpClient;
use whatsapp_rust::waproto::protobuf::Message as _;
use whatsapp_rust::waproto::whatsapp as wa;

use crate::{Deps, lines, session};

/// The samples a second `brain meet` is given.
const RATE: i32 = 16_000;
/// The most of a voice note that is fetched: its sender says how big it is.
const MOST_BYTES: u64 = 16 * 1024 * 1024;
/// The most of one that is decoded: fifteen minutes.
const MOST_SAMPLES: usize = 15 * 60 * RATE as usize;
/// How long a fetch may take.
const FETCH: Duration = Duration::from_secs(120);
/// How long `brain meet` may take over one note before it is killed.
const HEARING: Duration = Duration::from_secs(300);
/// The most it may write: far more than fifteen minutes of talk.
const MOST_WORDS: u64 = 64 * 1024;

/// `brain meet`, as it is asked for words.
pub trait Meet: Send + Sync {
    /// Whether it is installed, so that no audio is fetched with no one to hear it.
    fn installed(&self) -> bool;

    /// What `brain meet transcribe` writes on stdout when `pcm` is its stdin. `None` when it did
    /// not end well, as an older one or one with no on-device model does not.
    fn run(&self, pcm: &[u8]) -> io::Result<Option<Vec<u8>>>;
}

/// The words of 16 kHz mono samples, or `None` when `meet` gives none.
pub fn transcribe(pcm: &[i16], meet: &dyn Meet) -> anyhow::Result<Option<String>> {
    let bytes: Vec<u8> = pcm.iter().flat_map(|sample| sample.to_le_bytes()).collect();
    let Some(said) = meet.run(&bytes)? else {
        return Ok(None);
    };
    Ok(Some(String::from_utf8(said)?.trim().to_owned()))
}

/// The next voice note of the vault `vault` to hear, counted as tried.
pub fn next(
    store: &Store,
    meet: &dyn Meet,
    vault: &str,
    now: Timestamp,
) -> anyhow::Result<Option<WaVoice>> {
    if !meet.installed() {
        return Ok(None);
    }
    store.wa_voice_next(vault, now)
}

/// Puts the words of `note` on its line.
pub fn hear(deps: &Deps, meet: &dyn Meet, note: &WaVoice) -> anyhow::Result<()> {
    let session = deps.keychain.get(Item::Session)?;
    // The Keychain can sit on a prompt, and a chat held meanwhile has no audio fetched.
    if !Store::open(&deps.data)?.wa_voice_awaited(&note.media_ref)? {
        return Ok(());
    }
    let bound = [b"media", note.msg_id.as_bytes()].concat();
    let audio = session::unseal(&session, &bound, &note.media_ref)
        .context("a voice note's way to its audio does not open")?;
    let audio = wa::message::AudioMessage::decode_from_slice(&audio)?;
    let pcm = fetched(deps.http.clone(), &audio, FETCH)?;
    let words = transcribe(&pcm, meet)?.context("brain meet did not transcribe a voice note")?;
    let line = format!("[voice, {}] {words}", lines::length(audio.seconds));
    Store::open(&deps.data)?.wa_voice_said(&note.media_ref, line.trim_end())
}

/// The samples of the voice note `audio`, fetched within `within`. It blocks, so it is never
/// called on a runtime's worker.
fn fetched(
    http: Arc<dyn HttpClient>,
    audio: &wa::message::AudioMessage,
    within: Duration,
) -> anyhow::Result<Vec<i16>> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()?;
    let media = MediaDownloader::with_default_hosts(http, Arc::new(TokioRuntime));
    let limits = DownloadLimits::new(MOST_BYTES, MOST_BYTES);
    let got = runtime
        .block_on(async { tokio::time::timeout(within, media.download(audio, limits)).await });
    // A read that stalled cannot be stopped, so it is left behind.
    runtime.shutdown_background();
    // Its own words only: the causes under it name the URL, whose path and token are the way to
    // the audio, and what fails here is logged.
    let ogg = got
        .context("fetching a voice note took too long")?
        .map_err(|e| anyhow!("a voice note could not be fetched: {e}"))?;
    decoded(&ogg)
}

fn decoded(ogg: &[u8]) -> anyhow::Result<Vec<i16>> {
    let mut packets = OggOpusReader::new(ogg)?;
    let mut decoder = OpusDecoder::new(RATE, 1)?;
    let mut frame = [0; MAX_PACKET_SAMPLES];
    let mut pcm = Vec::new();
    while let Some(packet) = packets.read_packet()? {
        let samples = decoder.decode_s16(&packet.data, MAX_PACKET_SAMPLES, &mut frame)?;
        pcm.extend_from_slice(&frame[..samples]);
        ensure!(
            pcm.len() <= MOST_SAMPLES,
            "a voice note is over fifteen minutes"
        );
    }
    Ok(pcm)
}

/// `brain meet` as the program `F` finds, asked each time since it may be installed later.
pub struct Program<F>(pub F);

impl<F: Fn() -> Option<PathBuf> + Send + Sync> Meet for Program<F> {
    fn installed(&self) -> bool {
        (self.0)().is_some()
    }

    fn run(&self, pcm: &[u8]) -> io::Result<Option<Vec<u8>>> {
        let Some(program) = (self.0)() else {
            return Ok(None);
        };
        let mut command = Command::new(program);
        fed(command.arg("transcribe"), pcm, HEARING, MOST_WORDS)
    }
}

#[cfg(test)]
mod tests {
    use std::io::Read;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc;

    use async_trait::async_trait;
    use whatsapp_rust::http::{HttpError, HttpRequest, HttpResponse};
    use whatsapp_rust::wacore::download::MediaType;
    use whatsapp_rust::wacore::net::StreamingHttpResponse;
    use whatsapp_rust::wacore::upload::MediaEncryptor;

    use super::*;

    /// A body that gives nothing until the test ends, or says it gave up waiting for that.
    struct Stalled {
        release: mpsc::Receiver<()>,
        gave_up: Arc<AtomicBool>,
    }

    impl Read for Stalled {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            if self.release.recv_timeout(Duration::from_secs(20))
                == Err(mpsc::RecvTimeoutError::Timeout)
            {
                self.gave_up.store(true, Ordering::SeqCst);
            }
            Ok(0)
        }
    }

    /// A CDN whose one answer is that body.
    struct StalledCdn(Mutex<Option<Stalled>>);

    #[async_trait]
    impl HttpClient for StalledCdn {
        async fn execute(&self, _: HttpRequest) -> Result<HttpResponse, HttpError> {
            Err(io::Error::other("media is only streamed").into())
        }

        fn supports_streaming(&self) -> bool {
            true
        }

        fn execute_streaming(&self, _: HttpRequest) -> Result<StreamingHttpResponse, HttpError> {
            match self.0.lock().unwrap().take() {
                Some(body) => Ok(StreamingHttpResponse::new(200, Box::new(body))),
                None => Err(io::Error::other("only one answer").into()),
            }
        }
    }

    /// What a voice note's message says of its audio.
    fn said() -> wa::message::AudioMessage {
        let mut encryptor = MediaEncryptor::new(MediaType::Audio).unwrap();
        let mut body = Vec::new();
        encryptor.update(b"synthetic", &mut body);
        let sealed = encryptor.finalize(&mut body).unwrap();
        let mut audio = wa::message::AudioMessage::default();
        audio.media_key = Some(sealed.media_key.to_vec());
        audio.direct_path = Some("/v/synthetic-note".into());
        audio.file_sha256 = Some(sealed.file_sha256.to_vec());
        audio.file_enc_sha256 = Some(sealed.file_enc_sha256.to_vec());
        audio.file_length = Some(9);
        audio
    }

    #[test]
    fn a_download_that_stalls_is_left_behind() {
        let (release, released) = mpsc::channel();
        let gave_up = Arc::new(AtomicBool::new(false));
        let cdn = StalledCdn(Mutex::new(Some(Stalled {
            release: released,
            gave_up: gave_up.clone(),
        })));
        let why = fetched(Arc::new(cdn), &said(), Duration::from_millis(100)).unwrap_err();
        assert!(!gave_up.load(Ordering::SeqCst), "it waited for the body");
        assert!(format!("{why:#}").contains("took too long"), "{why:#}");
        drop(release);
    }
}
