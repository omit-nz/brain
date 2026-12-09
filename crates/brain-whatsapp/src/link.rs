//! The link as the daemon serves it. A door leaves a request in the store, and only a yes in a
//! window acts on one that widens what brain reads. The client runs while there is an account to
//! connect, and what ends it is kept to be told once.

use std::cell::OnceCell;
use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use brain_index::store::{Kept, Store, Updating};
use brain_index::whatsapp::{HeldBy, WaAccount, WaChat, WaLift, WaRequest, WaState};
use brain_platform::dialog::{Ask, Window, Windows};
use brain_platform::fs::{Privacy, remove, write_atomic};
use brain_platform::keychain::Item;
use jiff::{SignedDuration, Timestamp};
use qrcode::QrCode;
use qrcode::render::svg;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use whatsapp_rust::wacore::store::error::StoreError;

use crate::client::scanned;
use crate::voice::{self, Meet};
use crate::{
    Deps, Ended, Event, NeedsLink, SessionStore, Stop, Why, backoff_delay, hold, quoted, run,
};

const TICK: Duration = Duration::from_millis(100);
/// How often the store is looked at for what was asked.
const LOOK: Duration = Duration::from_secs(1);
/// How long after it was asked for a link may still bring up a window.
const STALE: SignedDuration = SignedDuration::from_secs(600);
/// How long no new chat has to come before the chats are shown: history arrives in pieces.
const QUIET: SignedDuration = SignedDuration::from_secs(30);
/// How long a window of chats or of a hold stays up unanswered.
const LEFT_OPEN: SignedDuration = SignedDuration::from_secs(900);
/// The code to scan, drawn. It holds a secret of the link, so it goes with its window.
const CODE_FILE: &str = "whatsapp-code.svg";

const QUESTION: &str = "brain will read your direct and group chats, what you send and what \
others send you, as your email does, and see that calls came in. It never sends, replies or marks \
anything read, though people who message you may see it delivered while your phone is off. The chats are kept on this computer, where your AI can search them, and the people \
you chat with are not asked. Disappearing messages are kept. You get recent history, not \
everything.\n\n\
Every chat is read unless you keep it out: after the scan you tick the ones to keep out, and you \
can hold any chat later.\n\n\
WhatsApp's terms bar unofficial apps like this one. Your account can be warned, restricted or \
banned, and brain cannot promise otherwise.";
const CODE: &str =
    "On your phone, open WhatsApp, Settings, Linked devices, Link a device, and scan this code.";
const CHATS: &str = "brain reads every chat except those you tick. A ticked chat is not \
recorded, and what brain has of it is deleted. A chat that shows up later is read, and you can \
hold it by asking.";
const NO_CHATS: &str = "brain has found no chats yet. Chats it sees from now on are read, and \
you can hold any of them by asking.";
const NOTICE: &str = "brain keeps your chats from now on. You may want to tell the people you \
chat with. Here is a message you can copy and send yourself; brain never sends it.";
const TO_COPY: &str = "A privacy note: I use brain, an app that keeps our WhatsApp messages on \
my computer, and my AI assistant may read them. If you would like our chat left out, just ask me.";

const LOGGED_OUT: &str =
    "WhatsApp unlinked brain from your phone; chats stop here until you link again.";
/// Said after a logout that left chats stored, since nobody was asked whether to delete them.
const STAYS: &str = " What brain stored of your chats stays: ask to unlink WhatsApp to delete it.";
const ERASE: &str = "brain has unlinked WhatsApp, and it still keeps your chats on this computer: \
every message, the names saved in your address book, the day notes it wrote and what your past AI \
sessions quoted. Delete all of it? Chats you keep out stay kept out, and a link made again starts \
from nothing. Copies brain made of its own records may keep them.";
const REMOVE_ON_PHONE: &str = "brain unlinked WhatsApp here. Your phone may still list it: open \
WhatsApp, Settings, Linked devices, and remove it.";
const UNFINISHED: &str = "linking WhatsApp did not finish";
const SCANNED: &str = "the code window closed after your phone had scanned, so brain kept the \
link; ask to unlink WhatsApp if you do not want it";

/// The window that is up.
enum Pane {
    Question,
    Code,
    /// The chats as listed, closed at `until` when nobody answers.
    Chats {
        ids: Vec<i64>,
        until: Timestamp,
    },
    Notice,
    /// Whether to delete what brain has of these held chats; closed at `until` as a no.
    Delete {
        chats: Vec<Vec<u8>>,
        until: Timestamp,
    },
    /// Whether to end these holds; closed at `until` as a no.
    Lift {
        lifts: Vec<WaLift>,
        until: Timestamp,
    },
    /// Whether to delete every chat brain stored, once unlinked; closed at `until` as a no.
    Erase {
        until: Timestamp,
    },
}

impl Pane {
    fn until(&self) -> Option<Timestamp> {
        match self {
            Pane::Chats { until, .. }
            | Pane::Delete { until, .. }
            | Pane::Lift { until, .. }
            | Pane::Erase { until } => Some(*until),
            Pane::Question | Pane::Code | Pane::Notice => None,
        }
    }
}

/// The client, on a thread of its own.
struct Running {
    stop: Stop,
    events: UnboundedReceiver<Event>,
    thread: JoinHandle<anyhow::Result<Ended>>,
}

impl Running {
    /// Waits for the client's thread to end.
    fn join(self) -> anyhow::Result<Ended> {
        self.thread
            .join()
            .unwrap_or_else(|_| Err(anyhow::anyhow!("WhatsApp stopped unexpectedly")))
    }
}

struct Link {
    deps: Deps,
    /// The one connection the service looks by, opened by the first look that finds a store.
    store: OnceCell<Kept<Rc<Store>>>,
    windows: Arc<dyn Windows>,
    vault: PathBuf,
    window: Option<(Pane, Box<dyn Window>)>,
    client: Option<Running>,
    meet: Arc<dyn Meet>,
    /// The voice note being heard, on a thread of its own.
    hearing: Option<JoinHandle<anyhow::Result<()>>>,
    /// Why a link being made was closed, until what is stored can say whether the phone had
    /// scanned. No client is made for it meanwhile.
    closed: Option<String>,
    /// WhatsApp said it removed this device, or that it had.
    confirmed: bool,
    /// The chats are to be shown, once their count has stood since the time.
    review: Option<(usize, Timestamp)>,
    /// Whether they were to be shown already, for this link.
    offered: bool,
    /// How many times something failed, and when it is next tried.
    failures: u32,
    retry: Option<Timestamp>,
    /// When the window that holds up what a hold has to ask was first seen up.
    busy_since: Option<Timestamp>,
    /// When the unlink last seen was asked.
    unlinking: Option<Timestamp>,
    /// The failure last told, so one that stays is told once.
    told: String,
}

/// Serves the link of the account in `deps.data`, for the notes folder `vault`, until `stop`.
pub fn serve(
    deps: Deps,
    windows: Arc<dyn Windows>,
    meet: Arc<dyn Meet>,
    vault: PathBuf,
    stop: Stop,
) -> anyhow::Result<()> {
    let mut link = Link {
        deps,
        store: OnceCell::new(),
        windows,
        vault,
        window: None,
        client: None,
        meet,
        hearing: None,
        closed: None,
        confirmed: false,
        review: None,
        offered: false,
        failures: 0,
        retry: None,
        busy_since: None,
        unlinking: None,
        told: String::new(),
    };
    // A daemon that died left its code behind.
    link.close();
    let mut looked: Option<Instant> = None;
    while !stop.asked() {
        let look = looked.is_none_or(|at| at.elapsed() >= LOOK);
        if look {
            looked = Some(Instant::now());
        }
        // A store that is not there yet is waited for.
        if let Err(e) = link.turn(look)
            && !e.is::<Updating>()
        {
            link.failed(e);
        }
        thread::sleep(TICK);
    }
    link.close();
    link.stop_client();
    Ok(())
}

impl Link {
    fn turn(&mut self, look: bool) -> anyhow::Result<()> {
        self.hear()?;
        self.answered()?;
        if look {
            self.look()?;
        }
        Ok(())
    }

    fn now(&self) -> Timestamp {
        self.deps.clock.now()
    }

    fn store(&self) -> anyhow::Result<Rc<Store>> {
        let kept = match self.store.get() {
            Some(kept) => kept,
            None => {
                let opened = Kept::new(Rc::new(Store::open(&self.deps.data)?));
                self.store.get_or_init(|| opened)
            }
        };
        Ok(kept.look()?.clone())
    }

    fn tell(&self, event: Event) {
        let _ = self.deps.events.send(event);
    }

    fn failed(&mut self, e: anyhow::Error) {
        let why = format!("{e:#}");
        if why != self.told {
            self.told.clone_from(&why);
            self.tell(Event::Failed(why));
        }
    }

    /// Keeps what the person is to be told of the link.
    fn say(&self, what: &str) -> anyhow::Result<()> {
        let store = self.store()?;
        if store.wa_said()?.unwrap_or_default() != what {
            store.wa_say(what)?;
            if !what.is_empty() {
                self.tell(Event::Said(what.to_string()));
            }
        }
        Ok(())
    }

    /// Whether what failed may be tried again.
    fn due(&self) -> bool {
        self.retry.is_none_or(|at| self.now() >= at)
    }

    /// Puts what failed off, longer each time.
    fn put_off(&mut self) {
        self.failures = self.failures.saturating_add(1);
        let mut random = [0; 4];
        // With no randomness the wait is the shortest of its range.
        let _ = getrandom::fill(&mut random);
        let wait = backoff_delay(self.failures.saturating_add(4), u32::from_le_bytes(random));
        self.retry = Some(self.now() + wait);
    }

    fn show(&mut self, pane: Pane, ask: &Ask<'_>) -> io::Result<()> {
        self.window = Some((pane, self.windows.open(ask)?));
        Ok(())
    }

    /// Closes the window that is up, and with it the code's file.
    fn close(&mut self) {
        self.window = None;
        if let Err(e) = remove(&self.deps.data.join(CODE_FILE)) {
            let e = anyhow::Error::new(e).context("brain could not remove the code to scan");
            self.failed(e);
        }
    }

    fn close_code(&mut self) {
        if matches!(self.window, Some((Pane::Code, _))) {
            self.close();
        }
    }

    /// Passes on what the client tells, and acts on its end.
    fn hear(&mut self) -> anyhow::Result<()> {
        let Some(client) = &mut self.client else {
            return Ok(());
        };
        // Read before the events, so none told before the end is left behind.
        let over = client.thread.is_finished();
        let events: Vec<Event> = std::iter::from_fn(|| client.events.try_recv().ok()).collect();
        for event in events {
            match &event {
                Event::Code(code) => {
                    if let Err(e) = self.draw(code) {
                        self.abandon(&format!("brain could not show the code to scan: {e:#}"))?;
                    }
                }
                Event::Paired => self.close_code(),
                Event::Up => self.up()?,
                Event::SignedOut => self.confirmed = true,
                _ => {}
            }
            self.tell(event);
        }
        if over {
            self.over()?;
        }
        Ok(())
    }

    /// Draws the code into the file its window shows, and opens the window for the first one.
    /// Only a device never paired asks for a code, so no kept session grows too old here.
    fn draw(&mut self, code: &str) -> anyhow::Result<()> {
        let shown = matches!(self.window, Some((Pane::Code, _)));
        // A code nobody is waiting for is not drawn.
        let asked_at = self.store()?.wa_account()?.and_then(|a| a.asked_at);
        if !shown && self.now().duration_since(asked_at.unwrap_or_default()) > STALE {
            return self.abandon(UNFINISHED);
        }
        let drawn = QrCode::new(code)?
            .render::<svg::Color>()
            .min_dimensions(380, 380)
            .build();
        let data = &self.deps.data;
        write_atomic(
            data,
            Path::new(CODE_FILE),
            drawn.as_bytes(),
            Privacy::Private,
        )?;
        if !shown {
            let image = data.join(CODE_FILE);
            let ask = Ask::Image {
                title: "Scan with your phone",
                text: CODE,
                image: &image,
            };
            self.show(Pane::Code, &ask)?;
        }
        Ok(())
    }

    fn up(&mut self) -> anyhow::Result<()> {
        self.failures = 0;
        // A login ends what had failed, and not that a link was kept past its closed window.
        if self.store()?.wa_said()?.as_deref() != Some(SCANNED) {
            self.say("")?;
        }
        if !self.offered {
            self.offered = true;
            self.review = Some((0, self.now()));
        }
        Ok(())
    }

    /// What follows the end of the client.
    fn over(&mut self) -> anyhow::Result<()> {
        let Some(client) = self.client.take() else {
            return Ok(());
        };
        let ended = client.join();
        self.close_code();
        match ended {
            Ok(Ended::Stopped | Ended::NotLinked) => Ok(()),
            Ok(Ended::NeedsLink) => {
                self.store()?.wa_set_state(WaState::Attention)?;
                self.say("brain has no session for WhatsApp any more; link it again")
            }
            Ok(Ended::LoggedOut) => self.logged_out(),
            Ok(Ended::NotPaired) => self.say(UNFINISHED),
            Ok(Ended::Attention(why)) => {
                self.say(&format!("WhatsApp stopped: {}; link it again", words(why)))
            }
            Err(e) => {
                self.put_off();
                self.say(&format!("{e:#}"))
            }
        }
    }

    /// Stops the client, if one runs, and returns how it ended.
    fn stop_client(&mut self) -> Option<anyhow::Result<Ended>> {
        let client = self.client.take()?;
        client.stop.stop();
        Some(client.join())
    }

    /// Closes a link that is being made. The client is waited for, so that what it holds of a
    /// scan is written, and the next look settles what is left.
    fn abandon(&mut self, why: &str) -> anyhow::Result<()> {
        let ended = self.stop_client();
        self.close();
        self.failed(anyhow::Error::msg(why.to_string()));
        match ended {
            // Logged out just before, so there is no link left to settle.
            Some(Ok(Ended::LoggedOut)) => return self.logged_out(),
            Some(Err(e)) => self.failed(e),
            _ => {}
        }
        self.closed = Some(why.to_string());
        Ok(())
    }

    /// Says the phone unlinked brain, and that what brain stored stays when it did.
    fn logged_out(&self) -> anyhow::Result<()> {
        let stays = if self.store()?.wa_stored()? {
            STAYS
        } else {
            ""
        };
        self.say(&format!("{LOGGED_OUT}{stays}"))
    }

    /// Ends a closed link, and what it stored goes at the next look. A phone that scanned may
    /// list the device, heard of here or not, and only a logout deletes a session, so a scanned
    /// link is kept.
    fn settle(&self, why: &str) -> anyhow::Result<()> {
        if scanned(&self.deps)? {
            return self.say(SCANNED);
        }
        self.store()?.wa_set_state(WaState::Unlinked)?;
        self.say(why)
    }

    /// Acts on the answer of the window that is up.
    fn answered(&mut self) -> anyhow::Result<()> {
        let Some((pane, mut window)) = self.window.take() else {
            return Ok(());
        };
        let answer = match window.answer() {
            Some(answer) => answer,
            None if pane.until().is_some_and(|until| self.now() >= until) => Ok(None),
            None => {
                self.window = Some((pane, window));
                return Ok(());
            }
        };
        match pane {
            Pane::Question => match answer {
                Ok(Some(_)) => self.start_linking(),
                Ok(None) => self.store()?.wa_drop_request(WaRequest::Link),
                Err(e) => self.cannot_ask(&e),
            },
            Pane::Code => {
                let why = answer.err().map(|e| e.to_string());
                let why = why.as_deref().unwrap_or("the code window was closed");
                self.abandon(&format!("linking did not finish: {why}"))
            }
            Pane::Chats { ids, .. } => match answer {
                Ok(Some(ticked)) => {
                    let held: Vec<i64> =
                        ticked.iter().filter_map(|&n| ids.get(n).copied()).collect();
                    if let Err(e) = self.review_ticks(&held) {
                        let words = "brain could not save what you ticked; ask to link again";
                        if let Err(unsaid) = self.say(words) {
                            self.failed(unsaid);
                        }
                        return Err(e);
                    }
                    self.say("")?;
                    self.offer_notice()
                }
                Ok(None) => Ok(()),
                Err(e) => self.say(&format!("brain could not show your chats: {e}")),
            },
            Pane::Notice => match answer {
                Ok(_) => Ok(()),
                Err(e) => self.no_notice(&e),
            },
            Pane::Delete { .. } | Pane::Lift { .. } | Pane::Erase { .. } => {
                self.hold_answered(pane, answer)
            }
        }
    }

    /// Acts on the answer about a hold, or about what an unlink left. A window that could not ask
    /// is a no: nothing is destroyed or read again. What came of it is kept before the answer
    /// ends the ask, so whoever sees the ask gone can read it.
    fn hold_answered(
        &self,
        pane: Pane,
        answer: io::Result<Option<Vec<usize>>>,
    ) -> anyhow::Result<()> {
        if let Err(why) = &answer {
            self.say(&format!("brain could not ask you in a window: {why}"))?;
        }
        let yes = matches!(answer, Ok(Some(_)));
        let store = self.store()?;
        match pane {
            Pane::Delete { chats, .. } => store.wa_answer_delete(&chats, yes, self.now()),
            Pane::Lift { lifts, .. } => store.wa_answer_lift(&lifts, yes),
            Pane::Erase { .. } => store.wa_answer_erase(yes, self.now()),
            Pane::Question | Pane::Code | Pane::Chats { .. } | Pane::Notice => Ok(()),
        }
    }

    /// Holds what was ticked, as a hold of the person's own does.
    fn review_ticks(&self, ticked: &[i64]) -> anyhow::Result<()> {
        let store = self.store()?;
        let session = self.deps.keychain.get(Item::Session)?;
        let names = hold::names_key(&*self.deps.keychain, &store, false)?;
        hold::review(&store, &names, &session, ticked, self.now())
    }

    /// Ends a request. What came of it is kept first, so whoever sees the request gone
    /// can read it.
    fn finish(&self, request: WaRequest, why: &str) -> anyhow::Result<()> {
        self.say(why)?;
        self.store()?.wa_drop_request(request)
    }

    fn cannot_ask(&self, why: &io::Error) -> anyhow::Result<()> {
        let why = format!("brain could not ask you in a window: {why}");
        self.finish(WaRequest::Link, &why)
    }

    /// The yes in the window: the keys are made, and the account is linked anew or again.
    fn start_linking(&mut self) -> anyhow::Result<()> {
        if let Err(e) = self.keys() {
            return self.finish(WaRequest::Link, &format!("{e:#}"));
        }
        // What a link before this one came to is gone before the yes ends the ask.
        self.say("")?;
        // The store starts nothing unless a link is still asked for.
        self.store()?.wa_start_linking(self.now())?;
        self.offered = false;
        self.failures = 0;
        self.retry = None;
        // A close still to be settled was of the link before this one.
        self.closed = None;
        Ok(())
    }

    /// Makes the keys that are not there, and drops a stored session they do not open.
    fn keys(&self) -> anyhow::Result<()> {
        let session = self.deps.keychain.make(Item::Session)?;
        let store = self.store()?;
        let names = hold::names_key(&*self.deps.keychain, &store, true)?;
        match SessionStore::new(Store::open(&self.deps.data)?, session, names) {
            Err(StoreError::Database(e)) if e.is::<NeedsLink>() => store.wa_forget()?,
            opened => drop(opened?),
        }
        Ok(())
    }

    fn offer_notice(&mut self) -> anyhow::Result<()> {
        let ask = Ask::Offer {
            title: "WhatsApp is linked",
            text: NOTICE,
            yes: "Copy",
            copy: TO_COPY,
        };
        match self.show(Pane::Notice, &ask) {
            Ok(()) => Ok(()),
            Err(e) => self.no_notice(&e),
        }
    }

    fn no_notice(&self, why: &io::Error) -> anyhow::Result<()> {
        self.say(&format!("brain could not show the message to copy: {why}"))
    }

    /// Does what the store asks for.
    fn look(&mut self) -> anyhow::Result<()> {
        self.serve_account()?;
        self.ask_holds()?;
        self.hear_voice()
    }

    /// Has the next voice note heard, one at a time. Nothing here waits for it, not even a
    /// stop: a fetch and `brain meet` take as long as they take.
    fn hear_voice(&mut self) -> anyhow::Result<()> {
        if let Some(heard) = self.hearing.take_if(|hearing| hearing.is_finished()) {
            heard.join().unwrap_or_else(|_| {
                Err(anyhow::anyhow!("hearing a voice note stopped unexpectedly"))
            })?;
        }
        if self.hearing.is_some() {
            return Ok(());
        }
        let store = self.store()?;
        let Some(vault) = store.vault_id(&self.vault)? else {
            return Ok(());
        };
        let Some(note) = voice::next(&store, &*self.meet, &vault, self.now())? else {
            return Ok(());
        };
        let (deps, meet) = (self.deps.clone(), self.meet.clone());
        self.hearing = Some(thread::spawn(move || voice::hear(&deps, &*meet, &note)));
        Ok(())
    }

    /// Asks, in a window when none is up, what is left to the person: whether to delete what an
    /// unlink left, what brain has of a held chat, or to read one again. Holds are asked with no
    /// account too.
    fn ask_holds(&mut self) -> anyhow::Result<()> {
        if self.window.is_some() {
            let now = self.now();
            self.busy_since.get_or_insert(now);
            return Ok(());
        }
        let store = self.store()?;
        // An unlink closes whatever window is up, so nothing is asked until it is done.
        let asked = store.wa_account()?.and_then(|a| a.request);
        if asked == Some(WaRequest::Unlink) {
            return Ok(());
        }
        let until = self.now() + LEFT_OPEN;
        let chats = store.wa_deletes_asked()?;
        let (pane, title, text, yes) = if asked == Some(WaRequest::Erase) {
            let pane = Pane::Erase { until };
            (
                pane,
                "Delete what brain stored of your chats?",
                ERASE.to_string(),
                "Delete",
            )
        } else if !chats.is_empty() {
            let (chats, hashes): (Vec<Option<WaChat>>, Vec<Vec<u8>>) = chats.into_iter().unzip();
            let listed: Vec<String> = chats
                .iter()
                .map(|chat| match chat {
                    Some(c) => quoted(&c.name, c.group),
                    None => "someone it has no chat with, whose words or notes it still has".into(),
                })
                .collect();
            let text = format!(
                "brain records nothing more from {}. Delete the lines and notes it already has of \
                 them? Copies brain made of its own records may keep them.",
                listed.join(", ")
            );
            let pane = Pane::Delete {
                chats: hashes,
                until,
            };
            (pane, "Delete what brain has of a chat?", text, "Delete")
        } else {
            // What waited behind a window is as old as the window found it.
            let since = self.busy_since.take().unwrap_or_else(|| self.now()) - STALE;
            let lifts = store.wa_lifts(since)?;
            if lifts.is_empty() {
                return Ok(());
            }
            let listed = lifted(&lifts);
            let text = format!(
                "brain keeps {listed} out. Let it read them again from now on? What it deleted \
                 does not come back."
            );
            let pane = Pane::Lift { lifts, until };
            (pane, "Let brain read a chat again?", text, "Read again")
        };
        let ask = Ask::Confirm {
            title,
            text: &text,
            yes,
        };
        match self.windows.open(&ask) {
            Ok(window) => {
                self.window = Some((pane, window));
                Ok(())
            }
            Err(e) => self.hold_answered(pane, Err(e)),
        }
    }

    fn serve_account(&mut self) -> anyhow::Result<()> {
        // Before the account is read, since this may end the link.
        if self.due()
            && let Some(why) = self.closed.clone()
        {
            match self.settle(&why) {
                Ok(()) => self.closed = None,
                Err(e) => {
                    self.put_off();
                    self.say(&format!("{e:#}"))?;
                }
            }
        }
        let store = self.store()?;
        let Some(mut account) = store.wa_account()? else {
            return Ok(());
        };
        let now = self.now();
        let age = now.duration_since(account.asked_at.unwrap_or_default());
        // Only a link grows old: an unlink narrows what brain reads, whenever it was asked.
        if account.request == Some(WaRequest::Link) && (age > STALE || age.is_negative()) {
            self.close();
            let why = "a request to link was too old to act on; ask again";
            self.finish(WaRequest::Link, why)?;
            account.request = None;
        }
        // A newly asked unlink waits out no earlier failure.
        if account.request == Some(WaRequest::Unlink) && self.unlinking != account.asked_at {
            self.unlinking = account.asked_at;
            self.retry = None;
        }
        let due = self.due();
        if account.request == Some(WaRequest::Unlink) {
            return self.unlink(account.state, due);
        }
        // An account that is unlinked keeps no session, however it came to be unlinked.
        if due
            && account.state == WaState::Unlinked
            && self.client.is_none()
            && !store.wa_session_empty()?
            && let Err(e) = self.forget()
        {
            self.put_off();
            return Err(e);
        }
        if store.vault_id(&self.vault)?.as_ref() != Some(&account.vault) {
            return Ok(());
        }
        if account.request == Some(WaRequest::Link) {
            self.asked(&account)?;
        }
        // A closed link dials nothing before it is settled. The wait the settle was put off for
        // may have ended since it was looked at above.
        if due
            && self.closed.is_none()
            && self.client.is_none()
            && matches!(account.state, WaState::Linked | WaState::Linking)
        {
            self.start();
        }
        self.show_chats(&account)
    }

    /// A link asked for: a window asks, or for an account already linked shows its chats.
    fn asked(&mut self, account: &WaAccount) -> anyhow::Result<()> {
        let store = self.store()?;
        match account.state {
            // Its chats are shown at once, if it has not been told which to keep out.
            WaState::Linked => {
                self.review = Some((store.wa_chats()?.len(), self.now() - QUIET));
                store.wa_drop_request(WaRequest::Link)
            }
            WaState::Linking => store.wa_drop_request(WaRequest::Link),
            WaState::Unlinked | WaState::Attention => {
                if matches!(self.window, Some((Pane::Question, _))) {
                    return Ok(());
                }
                let ask = Ask::Confirm {
                    title: "Link your WhatsApp?",
                    text: QUESTION,
                    yes: "Link",
                };
                match self.show(Pane::Question, &ask) {
                    Ok(()) => Ok(()),
                    Err(e) => self.cannot_ask(&e),
                }
            }
        }
    }

    fn start(&mut self) {
        let (events, told) = unbounded_channel();
        let deps = Deps {
            events,
            ..self.deps.clone()
        };
        let stop = Stop::default();
        let asked = stop.clone();
        self.client = Some(Running {
            stop,
            events: told,
            thread: thread::spawn(move || run(deps, asked)),
        });
    }

    /// Deletes the session's key, then the session. A Keychain that refuses keeps both.
    fn forget(&mut self) -> anyhow::Result<()> {
        self.deps.keychain.delete(Item::Session)?;
        self.store()?.wa_forget()
    }

    /// An unlink asked for: the client signs the device out, and once it has ended the session
    /// and its key go. What brain stored of the chats stays until the person says in a window to
    /// delete it.
    fn unlink(&mut self, state: WaState, due: bool) -> anyhow::Result<()> {
        // A window still up belongs to a link that is not wanted, and so does one closed.
        self.close();
        self.closed = None;
        if let Some(client) = &self.client {
            client.stop.sign_out();
            return Ok(());
        }
        if !due {
            return Ok(());
        }
        // Read while there is a key to read it by. A link still being made is on the phone only
        // once it has scanned, and one that cannot be told of may be.
        let listed = match state {
            WaState::Linking => scanned(&self.deps).unwrap_or(true),
            WaState::Linked | WaState::Attention => true,
            WaState::Unlinked => false,
        };
        if let Err(e) = self.forget() {
            self.put_off();
            return self.say(&format!("{e:#}"));
        }
        let removed = std::mem::take(&mut self.confirmed);
        let words = if listed && !removed {
            REMOVE_ON_PHONE
        } else {
            ""
        };
        self.say(words)?;
        self.store()?.wa_end_unlink(self.now())
    }

    /// Shows the chats of a new link, once history has stopped bringing new ones.
    fn show_chats(&mut self, account: &WaAccount) -> anyhow::Result<()> {
        let Some((seen, since)) = self.review else {
            return Ok(());
        };
        if account.state != WaState::Linked || account.reviewed || self.window.is_some() {
            return Ok(());
        }
        let chats = self.store()?.wa_chats()?;
        let now = self.now();
        if chats.len() != seen {
            self.review = Some((chats.len(), now));
            return Ok(());
        }
        if now.duration_since(since) < QUIET {
            return Ok(());
        }
        self.review = None;
        let ids = chats.iter().map(|c| c.id).collect();
        let items: Vec<String> = chats
            .into_iter()
            .map(|c| quoted(&c.name, c.group))
            .collect();
        let ask = if items.is_empty() {
            Ask::Confirm {
                title: "Keep any chats out of brain?",
                text: NO_CHATS,
                yes: "Start reading",
            }
        } else {
            Ask::Pick {
                title: "Keep any chats out of brain?",
                text: CHATS,
                yes: "Done",
                items: &items,
            }
        };
        let pane = Pane::Chats {
            ids,
            until: now + LEFT_OPEN,
        };
        match self.show(pane, &ask) {
            Ok(()) => Ok(()),
            Err(e) => self.say(&format!("brain could not show your chats: {e}")),
        }
    }
}

/// What a window about unholds says brain keeps out. A chat brain deleted has no name to show,
/// so those are counted, and an address that has nothing to be called by says nothing.
fn lifted(lifts: &[WaLift]) -> String {
    let mut all = Vec::new();
    for (by, whose) in [
        (HeldBy::Person, ""),
        (HeldBy::Crm, " (kept out for your company's records)"),
    ] {
        let of_one: Vec<&WaLift> = lifts.iter().filter(|lift| lift.by == by).collect();
        if of_one.is_empty() {
            continue;
        }
        let mut chats: Vec<String> = of_one
            .iter()
            .filter_map(|lift| lift.name.as_deref())
            .map(|name| quoted(name, false))
            .collect();
        // One ask of a number covers both its addresses. Numbers that end alike are asked apart.
        let numbers: BTreeSet<(&str, &str)> = of_one
            .iter()
            .filter(|lift| lift.name.is_none())
            .filter_map(|lift| Some((lift.tail.as_deref()?, lift.at.as_str())))
            .collect();
        chats.extend(
            numbers
                .iter()
                .map(|(tail, _)| format!("the number ending {tail}")),
        );
        let deleted = of_one
            .iter()
            .filter(|lift| lift.gone && lift.tail.is_none())
            .count();
        match deleted {
            0 => {}
            1 => chats.push("a chat it deleted".to_string()),
            n => chats.push(format!("{n} chats it deleted")),
        }
        if chats.is_empty() {
            chats.push("a chat".to_string());
        }
        all.extend(chats.into_iter().map(|chat| format!("{chat}{whose}")));
    }
    all.join(", ")
}

fn words(why: Why) -> String {
    match why {
        Why::Replaced => "another client took this one's place".into(),
        Why::UserAgent => "WhatsApp refused what brain says it is".into(),
        Why::Outdated => "WhatsApp no longer takes this version".into(),
        Why::Locked => "WhatsApp locked the account".into(),
        Why::Refused(Some(code)) => format!("WhatsApp refused the connection, {code}"),
        Why::Refused(None) => "WhatsApp ended the connection".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_reason_to_link_anew_is_said_in_words() {
        for (why, said) in [
            (Why::Replaced, "another client took this one's place"),
            (Why::UserAgent, "WhatsApp refused what brain says it is"),
            (Why::Outdated, "WhatsApp no longer takes this version"),
            (Why::Locked, "WhatsApp locked the account"),
            (
                Why::Refused(Some(418)),
                "WhatsApp refused the connection, 418",
            ),
            (Why::Refused(None), "WhatsApp ended the connection"),
        ] {
            assert_eq!(words(why), said);
        }
    }
}
