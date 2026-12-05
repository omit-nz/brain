//! Voice notes becoming words: a synthetic Ogg Opus tone, encrypted as WhatsApp's own, served by
//! a fake CDN and heard by a fake `brain meet`.

use std::fs;
use std::io::{self, Cursor};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use async_trait::async_trait;
use brain_index::store::Store;
use brain_index::whatsapp::WaVoice;
use brain_platform::keychain::{Item, KeyError, Keychain};
use brain_whatsapp::Deps;
use brain_whatsapp::hold::{Delete, HeldBy};
#[cfg(unix)]
use brain_whatsapp::voice::Program;
use brain_whatsapp::voice::{Meet, hear, next, transcribe};
use opus_pure::{Application, MAX_PACKET_BYTES, OggOpusWriter, OpusEncoder, OpusHead};
use tokio::sync::mpsc::unbounded_channel;
use whatsapp_rust::handshake::NoiseCertPolicy;
use whatsapp_rust::http::{HttpClient, HttpError, HttpRequest, HttpResponse};
use whatsapp_rust::wacore::download::MediaType;
use whatsapp_rust::wacore::net::StreamingHttpResponse;
use whatsapp_rust::wacore::upload::MediaEncryptor;
use whatsapp_rust::waproto::whatsapp as wa;

use crate::client::Hands;
use crate::fake_server::Network;
use crate::hold::{Chain, GROUP, Home, OTHER, PN};
use crate::lines::{info, keep, lines, linked};

const HOUR: Duration = Duration::from_secs(3600);
const DAY: Duration = Duration::from_secs(86_400);
const SAID: &str = "[voice, 0:01] the heron is late";

/// The CDN: every request gets the same bytes, and is kept.
#[derive(Clone, Default)]
pub(crate) struct Cdn {
    body: Arc<Mutex<Vec<u8>>>,
    asked: Arc<Mutex<Vec<String>>>,
}

impl Cdn {
    pub(crate) fn holding(body: Vec<u8>) -> Cdn {
        let cdn = Cdn::default();
        *cdn.body.lock().unwrap() = body;
        cdn
    }

    pub(crate) fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }
}

#[async_trait]
impl HttpClient for Cdn {
    async fn execute(&self, _: HttpRequest) -> Result<HttpResponse, HttpError> {
        Err(io::Error::other("media is only streamed").into())
    }

    fn supports_streaming(&self) -> bool {
        true
    }

    fn execute_streaming(&self, request: HttpRequest) -> Result<StreamingHttpResponse, HttpError> {
        self.asked.lock().unwrap().push(request.url);
        let body = self.body.lock().unwrap().clone();
        Ok(StreamingHttpResponse::new(200, Box::new(Cursor::new(body))))
    }
}

/// `brain meet`, saying what it is given to say, and keeping what it heard.
pub(crate) struct FakeMeet {
    pub(crate) installed: AtomicBool,
    /// `None` is a run that did not end well.
    says: Mutex<Option<Vec<u8>>>,
    heard: Mutex<Vec<Vec<u8>>>,
    /// A run waits for the next of these, when there is one to wait on.
    held_up: Mutex<Option<mpsc::Receiver<()>>>,
    panics: AtomicBool,
}

impl FakeMeet {
    pub(crate) fn saying(words: Option<&str>) -> FakeMeet {
        FakeMeet {
            installed: AtomicBool::new(true),
            says: Mutex::new(words.map(|w| w.as_bytes().to_vec())),
            heard: Mutex::default(),
            held_up: Mutex::default(),
            panics: AtomicBool::new(false),
        }
    }

    pub(crate) fn runs(&self) -> usize {
        self.heard.lock().unwrap().len()
    }

    /// Its runs from now end only once told to.
    pub(crate) fn hold_up(&self) -> mpsc::Sender<()> {
        let (end, ended) = mpsc::channel();
        *self.held_up.lock().unwrap() = Some(ended);
        end
    }

    pub(crate) fn panic(&self) {
        self.panics.store(true, Ordering::SeqCst);
    }
}

impl Meet for FakeMeet {
    fn installed(&self) -> bool {
        self.installed.load(Ordering::SeqCst)
    }

    fn run(&self, pcm: &[u8]) -> io::Result<Option<Vec<u8>>> {
        self.heard.lock().unwrap().push(pcm.to_vec());
        if let Some(ended) = &*self.held_up.lock().unwrap() {
            let _ = ended.recv();
        }
        assert!(!self.panics.load(Ordering::SeqCst), "a hostile note");
        Ok(self.says.lock().unwrap().clone())
    }
}

/// A tone of `seconds` as a voice note holds one: Ogg Opus, mono.
pub(crate) fn tone(seconds: u32) -> Vec<u8> {
    let mut encoder = OpusEncoder::new(16_000, 1, Application::Voip).unwrap();
    let head = OpusHead::for_encoder(&encoder, 16_000);
    let mut writer = OggOpusWriter::new(Vec::new(), head).unwrap();
    let frame: Vec<i16> = (0..320).map(|i| (i % 40) * 200 - 4000).collect();
    let mut packet = vec![0; MAX_PACKET_BYTES];
    for _ in 0..seconds * 50 {
        let len = encoder.encode_s16(&frame, 320, &mut packet).unwrap();
        writer.write_packet(&packet[..len]).unwrap();
    }
    writer.finish().unwrap()
}

/// `packets` packets that say nothing for 120 ms each, in a few bytes.
fn silence(packets: usize) -> Vec<u8> {
    let encoder = OpusEncoder::new(16_000, 1, Application::Voip).unwrap();
    let head = OpusHead::for_encoder(&encoder, 16_000);
    let mut writer = OggOpusWriter::new(Vec::new(), head).unwrap();
    for _ in 0..packets {
        // A SILK packet of two 60 ms frames, both empty.
        writer.write_packet(&[0x1b, 0x02]).unwrap();
    }
    writer.finish().unwrap()
}

/// `plain` as a voice note of `seconds`: what the message says of it, and what the CDN holds.
pub(crate) fn sent(plain: &[u8], seconds: u32) -> (wa::message::AudioMessage, Vec<u8>) {
    let mut encryptor = MediaEncryptor::new(MediaType::Audio).unwrap();
    let mut body = Vec::new();
    encryptor.update(plain, &mut body);
    let sealed = encryptor.finalize(&mut body).unwrap();
    let mut audio = wa::message::AudioMessage::default();
    audio.ptt = Some(true);
    audio.seconds = Some(seconds);
    audio.media_key = Some(sealed.media_key.to_vec());
    audio.direct_path = Some("/v/synthetic-note".into());
    audio.file_sha256 = Some(sealed.file_sha256.to_vec());
    audio.file_enc_sha256 = Some(sealed.file_enc_sha256.to_vec());
    audio.file_length = Some(plain.len() as u64);
    (audio, body)
}

/// A reviewed, linked account with a voice note in a chat, said by `sender`, and the CDN that has
/// its audio.
fn noted_in(chat: &str, sender: &str, plain: &[u8]) -> (Home, Cdn) {
    let (audio, body) = sent(plain, 1);
    let mut message = wa::Message::default();
    message.audio_message = Some(audio).into();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let h = runtime.block_on(async {
        let (h, session) = linked().await;
        keep(&session, info(chat, sender, "v1", "Pat"), message).await;
        h
    });
    h.run("UPDATE wa_account SET reviewed = 1");
    (h, Cdn::holding(body))
}

fn noted(plain: &[u8]) -> (Home, Cdn) {
    noted_in(PN, PN, plain)
}

fn deps(data: &Path, cdn: Arc<dyn HttpClient>, clock: &Hands) -> Deps {
    Deps {
        data: data.to_path_buf(),
        keychain: Arc::new(Chain::new()),
        transport: Arc::new(Network::meeting([])),
        http: cdn,
        version: None,
        certificates: NoiseCertPolicy::Strict,
        clock: Arc::new(clock.clone()),
        events: unbounded_channel().0,
    }
}

fn on(h: &Home, cdn: &Cdn, clock: &Hands) -> Deps {
    deps(h.data.path(), Arc::new(cdn.clone()), clock)
}

/// The next note of `vault`, by a store opened for the asking.
fn next_of(deps: &Deps, meet: &dyn Meet, vault: &str) -> anyhow::Result<Option<WaVoice>> {
    let store = Store::open(&deps.data).unwrap();
    next(&store, meet, vault, deps.clock.now())
}

/// The daemon's turn: the next note, heard. `None` when none was due.
fn turn(deps: &Deps, meet: &FakeMeet) -> Option<anyhow::Result<()>> {
    next_of(deps, meet, "v")
        .unwrap()
        .map(|note| hear(deps, meet, &note))
}

/// Each line's voice state, whether the way to its audio is still kept, and its words.
fn voices(h: &Home) -> Vec<String> {
    h.text(
        "SELECT voice || '|' || (media_ref IS NOT NULL) || '|' || coalesce(text, '')
         FROM wa_lines ORDER BY msg_id",
    )
}

const WAITING: &str = "pending|1|[voice, 0:01, not transcribed]";
const GIVEN_UP: &str = "none|0|[voice, 0:01, not transcribed]";

#[test]
fn voice_note_becomes_a_line_with_its_words() {
    let (h, cdn) = noted(&tone(1));
    let meet = FakeMeet::saying(Some("  the heron is late\n"));
    let deps = on(&h, &cdn, &Hands::new());
    h.run("DELETE FROM wa_stale");

    turn(&deps, &meet).unwrap().unwrap();

    assert_eq!(lines(&h), [format!("Pat|Pat|v1|voice|{SAID}")]);
    assert_eq!(voices(&h), [format!("done|0|{SAID}")]);
    // The day is to be written again, once.
    assert_eq!(h.count("wa_stale"), 1);
    // One second of 16 kHz mono, two bytes a sample.
    let heard = meet.heard.lock().unwrap();
    assert_eq!(heard.len(), 1);
    assert_eq!(heard[0].len(), 32_000);
    assert!(heard[0].iter().any(|&b| b != 0), "the tone was lost");
    let asked = cdn.asked();
    assert_eq!(asked.len(), 1);
    assert!(
        asked[0].starts_with("https://mmg.whatsapp.net/v/synthetic-note"),
        "{asked:?}"
    );
}

/// Names the folder the child run below is given as its temporary one.
const WATCHED: &str = "BRAIN_TEST_WATCHED_TEMP";

/// The turn is run in a child whose temporary folder is a new one, with its data folder in it, so
/// that whatever it writes in either, however deep, is seen.
#[test]
fn rust_side_writes_no_audio_to_disk() {
    let temp = tempfile::tempdir().unwrap();
    let child = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "voice::a_turn_under_a_watched_temp_folder",
            "--exact",
            "--ignored",
        ])
        .env(WATCHED, temp.path())
        .env("TMPDIR", temp.path())
        .env("TMP", temp.path())
        .env("TEMP", temp.path())
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&child.stdout);
    let failed = String::from_utf8_lossy(&child.stderr);
    assert!(
        child.status.success() && said.contains("1 passed"),
        "{said}{failed}"
    );
}

#[test]
#[ignore = "run by rust_side_writes_no_audio_to_disk, which gives it its temporary folder"]
fn a_turn_under_a_watched_temp_folder() {
    let Some(watched) = std::env::var_os(WATCHED) else {
        return;
    };
    let temp = std::env::temp_dir();
    assert_eq!(temp, PathBuf::from(watched));
    let ogg = tone(1);
    let (h, cdn) = noted(&ogg);
    assert!(h.data.path().starts_with(&temp));
    let meet = FakeMeet::saying(Some("the heron is late"));
    let before = files(&temp);

    turn(&on(&h, &cdn, &Hands::new()), &meet).unwrap().unwrap();

    assert_eq!(voices(&h), [format!("done|0|{SAID}")]);
    let pcm = meet.heard.lock().unwrap()[0].clone();
    for file in files(&temp) {
        // SQLite makes and removes its own files beside the store as it pleases.
        let sqlite = file.file_name().is_some_and(|name| {
            name.to_string_lossy()
                .starts_with(brain_index::files::STORE)
        });
        assert!(before.contains(&file) || sqlite, "{}", file.display());
        let bytes = fs::read(&file).unwrap();
        for audio in [&ogg[ogg.len() - 64..], &pcm[16_000..16_064]] {
            assert!(
                !bytes.windows(audio.len()).any(|w| w == audio),
                "{}",
                file.display()
            );
        }
    }
}

/// Every file under `dir`.
fn files(dir: &Path) -> Vec<PathBuf> {
    fs::read_dir(dir)
        .unwrap()
        .flat_map(|entry| {
            let path = entry.unwrap().path();
            if path.is_dir() {
                files(&path)
            } else {
                vec![path]
            }
        })
        .collect()
}

#[test]
fn no_meet_means_a_not_transcribed_line_then_a_later_fetch_from_media_ref_fills_it_once() {
    let (h, cdn) = noted(&tone(1));
    let meet = FakeMeet::saying(Some("the heron is late"));
    meet.installed.store(false, Ordering::SeqCst);
    let clock = Hands::new();
    let deps = on(&h, &cdn, &clock);

    for _ in 0..5 {
        assert!(turn(&deps, &meet).is_none());
        clock.advance(DAY);
    }
    assert_eq!(voices(&h), [WAITING]);
    assert!(
        cdn.asked().is_empty(),
        "audio fetched with no one to hear it"
    );

    meet.installed.store(true, Ordering::SeqCst);
    h.run("DELETE FROM wa_stale");
    turn(&deps, &meet).unwrap().unwrap();
    assert_eq!(voices(&h), [format!("done|0|{SAID}")]);
    clock.advance(DAY);
    assert!(turn(&deps, &meet).is_none());
    assert_eq!((cdn.asked().len(), meet.runs()), (1, 1));
    assert_eq!(h.count("wa_stale"), 1);
}

#[test]
fn a_corrupt_opus_stream_is_a_line_not_a_crash() {
    let ogg = tone(1);
    // Its headers, then noise where the packets were.
    let mut broken = ogg.clone();
    for byte in &mut broken[ogg.len() / 2..] {
        *byte ^= 0x5a;
    }
    // A stream that reads, with a packet the decoder refuses: a count of no frames.
    let encoder = OpusEncoder::new(16_000, 1, Application::Voip).unwrap();
    let head = OpusHead::for_encoder(&encoder, 16_000);
    let mut refused = OggOpusWriter::new(Vec::new(), head).unwrap();
    refused
        .write_packet_with_duration(&[0x1b, 0x00], 960)
        .unwrap();
    let refused = refused.finish().unwrap();
    for plain in [b"not an ogg stream at all".to_vec(), broken, refused] {
        let (h, cdn) = noted(&plain);
        let meet = FakeMeet::saying(Some("made up"));
        let heard = turn(&on(&h, &cdn, &Hands::new()), &meet).unwrap();
        assert!(heard.is_err());
        assert_eq!(voices(&h), [WAITING]);
        assert_eq!(meet.runs(), 0);
    }
}

#[test]
fn a_note_is_tried_three_times_a_while_apart_then_given_up() {
    let (h, cdn) = noted(&tone(1));
    // An older meet, or no on-device model: it does not end well.
    let meet = FakeMeet::saying(None);
    let clock = Hands::new();
    let deps = on(&h, &cdn, &clock);

    assert!(turn(&deps, &meet).unwrap().is_err());
    clock.advance(HOUR - Duration::from_secs(1));
    assert!(turn(&deps, &meet).is_none());
    clock.advance(Duration::from_secs(1));
    assert!(turn(&deps, &meet).unwrap().is_err());
    clock.advance(DAY - Duration::from_secs(1));
    assert!(turn(&deps, &meet).is_none());
    clock.advance(Duration::from_secs(1));
    assert!(turn(&deps, &meet).unwrap().is_err());
    assert_eq!(voices(&h), [WAITING]);

    h.run("DELETE FROM wa_stale");
    assert!(turn(&deps, &meet).is_none());
    assert_eq!(voices(&h), [GIVEN_UP]);
    // Nothing a note shows changed.
    assert_eq!(h.count("wa_stale"), 0);
    clock.advance(DAY);
    assert!(turn(&deps, &meet).is_none());
    assert_eq!((meet.runs(), cdn.asked().len()), (3, 3));
}

#[test]
fn a_way_to_the_audio_the_session_key_does_not_open_fetches_nothing() {
    let (h, cdn) = noted(&tone(1));
    h.run("UPDATE wa_lines SET media_ref = zeroblob(64)");
    let meet = FakeMeet::saying(Some("made up"));
    let heard = turn(&on(&h, &cdn, &Hands::new()), &meet).unwrap();
    let why = format!("{:#}", heard.unwrap_err());
    assert!(why.contains("does not open"), "{why}");
    assert!(cdn.asked().is_empty());
    assert_eq!(meet.runs(), 0);
}

#[test]
fn a_held_chats_audio_is_never_fetched() {
    // The person's hold waiting for a yes leaves the lines; a company hold on a group's sender
    // deletes them, so one that stayed is written back as a hold would never leave it.
    for (chat, sender, by) in [(PN, PN, HeldBy::Person), (GROUP, OTHER, HeldBy::Crm)] {
        let (h, cdn) = noted_in(chat, sender, &tone(1));
        match by {
            HeldBy::Person => drop(h.set("+15550001111", by, Delete::OnAYes)),
            HeldBy::Crm => {
                h.run("INSERT INTO wa_holds(jid_hash, held_by) SELECT sender, 'crm' FROM wa_lines")
            }
        }
        assert_eq!(voices(&h), [WAITING]);
        let meet = FakeMeet::saying(Some("made up"));
        assert!(
            turn(&on(&h, &cdn, &Hands::new()), &meet).is_none(),
            "{chat}"
        );
        assert!(cdn.asked().is_empty(), "{chat}");
    }
    // The person's own hold of someone keeps out their chat, not what they say in a group.
    let (h, cdn) = noted_in(GROUP, OTHER, &tone(1));
    h.set("+15550002222", HeldBy::Person, Delete::OnAYes);
    let meet = FakeMeet::saying(Some("the heron is late"));
    turn(&on(&h, &cdn, &Hands::new()), &meet).unwrap().unwrap();
    assert_eq!(voices(&h), [format!("done|0|{SAID}")]);
}

#[test]
fn only_a_live_line_that_waits_is_fetched() {
    for state in [
        "UPDATE wa_lines SET state = 'edited'",
        "UPDATE wa_lines SET state = 'deleted'",
        "UPDATE wa_lines SET voice = 'done'",
        "UPDATE wa_lines SET voice = 'none'",
    ] {
        let (h, cdn) = noted(&tone(1));
        h.run(state);
        let meet = FakeMeet::saying(Some("made up"));
        assert!(
            turn(&on(&h, &cdn, &Hands::new()), &meet).is_none(),
            "{state}"
        );
    }
}

#[test]
fn only_a_reviewed_linked_account_of_this_vault_has_its_audio_fetched() {
    for account in [
        "UPDATE wa_account SET reviewed = 0",
        "UPDATE wa_account SET state = 'unlinked'",
        "UPDATE wa_account SET state = 'attention'",
        "UPDATE wa_account SET request = 'unlink'",
    ] {
        let (h, cdn) = noted(&tone(1));
        h.run(account);
        let meet = FakeMeet::saying(Some("made up"));
        assert!(
            turn(&on(&h, &cdn, &Hands::new()), &meet).is_none(),
            "{account}"
        );
    }
    // A vault the account is not of, and a chat left from the one it was of before.
    for moved in [
        "UPDATE wa_account SET vault = 'w'",
        "UPDATE wa_chats SET vault = 'w'",
    ] {
        let (h, cdn) = noted(&tone(1));
        h.run("INSERT INTO vaults(id, path, save_folder, made) VALUES ('w', '/w', 'inbox', 0)");
        h.run(moved);
        let meet = FakeMeet::saying(Some("made up"));
        assert!(
            turn(&on(&h, &cdn, &Hands::new()), &meet).is_none(),
            "{moved}"
        );
    }
    let (h, cdn) = noted(&tone(1));
    let meet = FakeMeet::saying(Some("made up"));
    let deps = on(&h, &cdn, &Hands::new());
    assert!(next_of(&deps, &meet, "w").unwrap().is_none());
    // A link asked again changes nothing of what may be heard.
    h.run("UPDATE wa_account SET request = 'linking'");
    assert!(next_of(&deps, &meet, "v").unwrap().is_some());
}

/// What another process may do to a waiting line, and what `voices` then reads of it.
const CHANGES: [(&str, &str); 6] = [
    ("UPDATE wa_lines SET state = 'edited'", WAITING),
    ("UPDATE wa_lines SET state = 'deleted'", WAITING),
    ("UPDATE wa_lines SET voice = 'none'", GIVEN_UP_KEPT),
    (
        "INSERT INTO wa_holds(jid_hash, held_by) SELECT jid_hash, 'person' FROM wa_chats",
        WAITING,
    ),
    (
        "INSERT INTO wa_holds(jid_hash, held_by) SELECT sender, 'crm' FROM wa_lines",
        WAITING,
    ),
    (
        "UPDATE wa_lines SET state = 'edited', text = 'typed instead', voice = 'none',
             media_ref = NULL",
        "none|0|typed instead",
    ),
];

const GIVEN_UP_KEPT: &str = "none|1|[voice, 0:01, not transcribed]";

/// Writes to the store while brain waits on something, as another process may: on the Keychain,
/// which can sit on a prompt, or on `brain meet`, which takes minutes.
struct Meanwhile {
    store: PathBuf,
    sql: &'static str,
}

impl Meanwhile {
    fn new(h: &Home, sql: &'static str) -> Meanwhile {
        let store = h.data.path().join(brain_index::files::STORE);
        Meanwhile { store, sql }
    }

    fn write_it(&self) {
        let store = rusqlite::Connection::open(&self.store).unwrap();
        store.execute_batch(self.sql).unwrap();
    }
}

impl Keychain for Meanwhile {
    fn read(&self, item: Item) -> Result<Vec<u8>, KeyError> {
        self.write_it();
        Chain::new().read(item)
    }

    fn write(&self, item: Item, bytes: &[u8]) -> Result<(), KeyError> {
        Chain::new().write(item, bytes)
    }

    fn delete(&self, item: Item) -> Result<(), KeyError> {
        Chain::new().delete(item)
    }
}

impl Meet for Meanwhile {
    fn installed(&self) -> bool {
        true
    }

    fn run(&self, _: &[u8]) -> io::Result<Option<Vec<u8>>> {
        self.write_it();
        Ok(Some(b"the heron is late".to_vec()))
    }
}

#[test]
fn words_never_land_on_a_line_that_changed_while_it_was_heard() {
    for (change, left) in CHANGES {
        let (h, cdn) = noted(&tone(1));
        let meet = Meanwhile::new(&h, change);
        let deps = on(&h, &cdn, &Hands::new());
        let note = next_of(&deps, &meet, "v").unwrap().unwrap();
        hear(&deps, &meet, &note).unwrap();
        assert_eq!(voices(&h), [left], "{change}");
    }
}

#[test]
fn a_line_that_changed_before_its_audio_was_fetched_has_none_fetched() {
    // An unlink keeps lines, so words already being heard still land; it only fetches no more.
    let unlinking = ("UPDATE wa_account SET request = 'unlink'", WAITING);
    for (change, left) in CHANGES.into_iter().chain([unlinking]) {
        let (h, cdn) = noted(&tone(1));
        let meet = FakeMeet::saying(Some("made up"));
        let mut deps = on(&h, &cdn, &Hands::new());
        let note = next_of(&deps, &meet, "v").unwrap().unwrap();
        deps.keychain = Arc::new(Meanwhile::new(&h, change));
        hear(&deps, &meet, &note).unwrap();
        assert!(cdn.asked().is_empty(), "{change}");
        assert_eq!(meet.runs(), 0, "{change}");
        assert_eq!(voices(&h), [left], "{change}");
    }
}

#[test]
fn an_unlink_keeps_no_way_to_the_audio() {
    let (h, _) = noted(&tone(1));
    h.run(
        "INSERT INTO wa_lines(chat, sender, msg_id, at, day, kind, text, voice)
         SELECT chat, sender, 'v0', at, day, kind, 'heard before', 'done' FROM wa_lines",
    );
    h.run("DELETE FROM wa_stale");
    h.store().wa_forget().unwrap();
    assert_eq!(voices(&h), ["done|0|heard before", GIVEN_UP]);
    assert_eq!(h.count("wa_stale"), 0);
}

#[test]
fn nothing_due_waits_for_no_writer() {
    let (h, cdn) = noted(&tone(1));
    h.run("UPDATE wa_lines SET voice = 'none', media_ref = NULL");
    let writer = h.conn();
    writer.execute_batch("BEGIN IMMEDIATE").unwrap();
    let meet = FakeMeet::saying(Some("made up"));
    let deps = on(&h, &cdn, &Hands::new());
    let (done, told) = mpsc::channel();
    std::thread::spawn(move || done.send(next_of(&deps, &meet, "v").unwrap().is_none()));
    // Waiting for the writer would take the store's whole 30 s.
    assert!(told.recv_timeout(Duration::from_secs(20)).unwrap());
}

#[test]
fn a_download_over_the_most_bytes_is_refused() {
    let (h, cdn) = noted(&vec![0; 16 * 1024 * 1024 + 1]);
    let meet = FakeMeet::saying(Some("made up"));
    let heard = turn(&on(&h, &cdn, &Hands::new()), &meet).unwrap();
    let why = format!("{:#}", heard.unwrap_err());
    assert!(why.contains("byte budget exceeded"), "{why}");
}

#[test]
fn a_note_over_fifteen_minutes_is_not_heard() {
    // 7500 packets of 120 ms are fifteen minutes.
    for (packets, kept) in [(7500, true), (7501, false)] {
        let (h, cdn) = noted(&silence(packets));
        let meet = FakeMeet::saying(Some("the heron is late"));
        let heard = turn(&on(&h, &cdn, &Hands::new()), &meet).unwrap();
        assert_eq!(heard.is_ok(), kept, "{packets}: {heard:?}");
        assert_eq!(meet.runs(), usize::from(kept));
        if kept {
            assert_eq!(meet.heard.lock().unwrap()[0].len(), 15 * 60 * 32_000);
        }
    }
}

/// A CDN that cannot be reached, whose error names what was asked of it, as an adapter's may.
struct Unreachable;

#[async_trait]
impl HttpClient for Unreachable {
    async fn execute(&self, _: HttpRequest) -> Result<HttpResponse, HttpError> {
        Err(io::Error::other("media is only streamed").into())
    }

    fn supports_streaming(&self) -> bool {
        true
    }

    fn execute_streaming(&self, request: HttpRequest) -> Result<StreamingHttpResponse, HttpError> {
        Err(io::Error::other(format!("no route to {}", request.url)).into())
    }
}

#[test]
fn what_a_failed_fetch_says_does_not_name_the_audio() {
    let (h, _) = noted(&tone(1));
    let meet = FakeMeet::saying(Some("made up"));
    let deps = deps(h.data.path(), Arc::new(Unreachable), &Hands::new());
    let why = turn(&deps, &meet).unwrap().unwrap_err();
    // The path and its token are the way to the audio: a secret, and this is logged.
    assert!(
        !format!("{why:#} {why:?}").contains("synthetic-note"),
        "{why:?}"
    );
    assert_eq!(meet.runs(), 0);
}

#[test]
fn meet_is_given_little_endian_samples_and_its_words_are_trimmed() {
    let meet = FakeMeet::saying(Some("\n two words \n"));
    let words = transcribe(&[1, -2, 256], &meet).unwrap();
    assert_eq!(words.as_deref(), Some("two words"));
    assert_eq!(meet.heard.lock().unwrap()[0], [1, 0, 254, 255, 0, 1]);
    assert_eq!(transcribe(&[1], &FakeMeet::saying(None)).unwrap(), None);
}

#[test]
fn a_note_with_no_words_in_it_says_only_its_length() {
    let (h, cdn) = noted(&tone(1));
    let meet = FakeMeet::saying(Some("\n"));
    turn(&on(&h, &cdn, &Hands::new()), &meet).unwrap().unwrap();
    assert_eq!(voices(&h), ["done|0|[voice, 0:01]"]);
}

// The stand-in is a shell script, so nothing runs a `Program` on Windows CI; `brain meet` is macOS
// only.
#[cfg(unix)]
#[test]
fn brain_meet_is_run_where_it_is_found() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let program = dir.path().join("brain-meet");
    let at = program.clone();
    let meet = Program(move || at.exists().then(|| at.clone()));
    assert!(!meet.installed());
    assert_eq!(meet.run(b"four").unwrap(), None);

    // Says how many bytes it was given, when asked to transcribe and only then.
    let script = "#!/bin/sh\n[ \"$*\" = transcribe ] || exit 2\nwc -c | tr -d ' '\n";
    fs::write(&program, script).unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(meet.installed());
    assert_eq!(meet.run(b"four").unwrap(), Some(b"4\n".to_vec()));
}
