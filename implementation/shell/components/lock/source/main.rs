// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! `lock` — the lock screen: the system service that shows it while the
//! screen is locked, signs accounts in and unlocks the session's, and alone
//! unlocks the screen.
//!
//! The window system keeps the lock (`proto::display`): while the screen
//! is locked it draws only this service's windows, and gives the keyboard
//! and the pointer to nothing else. This service watches the lock
//! (`display::watch_lock`) and shows the lock screen ([`view`]) whenever
//! the screen is locked: by the user (Super+L, the start menu), by the
//! agent, as the window system starts, or as an account signs out.
//!
//! * **Who it is for** is the accounts service's to say (`proto::accounts`,
//!   `lock::signin`): with an account signed in, the lock screen asks for
//!   its password and unlocks its session; with none, it signs one in,
//!   letting the user choose when several may. It hears of every change
//!   (`accounts::watch`).
//! * **Passwords** are the accounts service's to check: this service sends
//!   what is typed there ([`link`], from a thread of its own, as checking
//!   takes a moment), and keeps none. Wrong ones count against their
//!   account there, and make its next wait.
//! * **As the window system starts** (with the system, or again after a
//!   crash) it is locked. With no account signed in and one alone that may
//!   sign in, without a password, the lock service signs it in at once, so
//!   that the desktop appears as it would without a lock; likewise a session
//!   whose account has no password is unlocked at once. Otherwise the lock
//!   screen asks.
//! * **The password kept before accounts**, in this service's private
//!   directory ([`store`]), is handed over to the accounts service as this
//!   service starts, then removed: it is the first account's from then on.
//!   Until it is handed over the first account does not sign in, so that no
//!   other password signs it in.
//! * **Locking after a while without input** is the window system's: this
//!   service tells it how long (`display::set_idle_timeout`) whenever it
//!   (re)connects, and whenever that changes: Settings alone reads and
//!   chooses the time, which is kept in the private directory; until one
//!   is chosen, it follows the password of the account signed in
//!   (`lock::idle`).
//! * **Failing safe.** Should this service crash, the window system stays
//!   locked, drawing its own backdrop, until `init` starts it again;
//!   should the window system restart, it starts locked, and this service
//!   reconnects and shows the lock screen again. With the accounts service
//!   away, or the accounts not to be read, no one signs in and nothing is
//!   unlocked.
//! * **The backdrop** is the wallpaper of the account signed in (the
//!   system's, with none), made into the lock screen's ([`backdrop`]) on a
//!   thread of its own: as the service starts, and whenever the screen
//!   locks with another wallpaper chosen since.
//! * **The volume keys**, which the lock screen hears as it hears every
//!   key, set the volume through the audio service as the desktop's do
//!   (`shell_common::volume`).

mod backdrop;
mod link;
mod store;
mod view;

use abi::{WaitItem, signals};
use lock::screen::Phase;
use lock::signin::For;
use proto::accounts::{ACCOUNT_EVENT, Account, AccountError, AccountEvent, LinkError, Session};
use proto::audio::audio;
use proto::display::{LOCK_NOTICE, LockNotice};
use proto::init::ClientIdentity;
use proto::lock::{LockError, LockStatus, lock as protocol};
use runtime::object::{Channel, Message};
use runtime::println;
use shell_common::volume;
use ui::window::Display;
use zeroize::Zeroizing;

use backdrop::{Backdrop, Painter};
use link::{Answer, Ask, Link};
use store::{Legacy, Store};
use view::{Request, View};

/// How long the service waits for the window system's answers.
const DISPLAY_TIMEOUT_NS: u64 = 5_000_000_000;
/// ... and the audio service's.
const AUDIO_TIMEOUT_NS: u64 = 2_000_000_000;
/// How often it tries to reach the window system while it is away, or to
/// show the lock screen when the window system did not take it.
const RETRY_NS: u64 = 250_000_000;
/// How long a lock screen just opened waits for the wallpaper before its
/// first frame (meanwhile the window system shows its backdrop, or the
/// startup splash), so that it does not appear on the gradient and change
/// under the user's eyes.
const WALLPAPER_WAIT_NS: u64 = 4_000_000_000;
/// How long the wallpaper it replaced is kept, for it to fade out.
const REPLACED_NS: u64 = 1_000_000_000;
/// Connections to the service: in all, and from one process.
const MAX_CLIENTS: usize = 8;
const MAX_CLIENTS_EACH: usize = 2;
/// How soon it asks the accounts service again when it did not answer.
const ASK_AGAIN_NS: u64 = 2_000_000_000;

/// A connection to the service.
struct Client {
    /// Its number (connections come and go).
    id: u64,
    channel: Channel,
    who: ClientIdentity,
}

/// The lock service (see the module's comment).
struct Lock {
    /// The window system (`None` while it is away), the channel it tells
    /// the lock on, and whether the next notice is the first on it.
    display: Option<Display>,
    watch: Option<Channel>,
    first_notice: bool,
    /// The screen is locked, as the window system last said.
    locked: bool,
    screen: (i32, i32),
    /// When to try again to reach the window system, or to show the lock
    /// screen.
    next_try: u64,
    store: Store,
    /// The accounts service, through a thread of its own.
    link: Option<Link>,
    /// The accounts and the session, as it last said, and who the lock
    /// screen is for of them.
    accounts: Vec<Account>,
    session: Option<Session>,
    /// The accounts service has said who is signed in since the service
    /// started.
    heard: bool,
    /// It has not answered since the log said that it is asked again.
    away: bool,
    /// A session ended whose leavings the window system is still to forget
    /// (`display::end_session`); `true` if the lock screen saw it end, to
    /// say so.
    session_left: Option<bool>,
    who: For,
    /// Its news of the accounts and the session.
    news: Option<Channel>,
    /// When to ask it again, after it did not answer.
    ask_again: Option<u64>,
    /// The password kept before accounts is being handed over: nothing signs
    /// in by itself before. What is handed over, kept to hand over again
    /// should the accounts service not have been there to take it.
    adopting: bool,
    legacy: Option<(Zeroizing<String>, String)>,
    /// The window system started locked, and the service decides what to do
    /// (sign in by itself, unlock, or ask) once the accounts are known.
    starting: bool,
    /// How long the user chose the screen waits without input before it
    /// locks (s), if they did; what the window system was told, since it
    /// was last reached.
    idle: Option<u32>,
    told_idle: Option<u32>,
    /// The check the lock screen waits for (its ticket); the sign-in the
    /// service made by itself.
    checking: Option<u64>,
    signing_in: Option<u64>,
    next_ticket: u64,
    painter: Option<Painter>,
    backdrop: Option<Backdrop>,
    /// The backdrop the last one replaced, and when, while it fades out.
    previous: Option<(Backdrop, u64)>,
    view: Option<View>,
    /// The audio service, for the volume keys (`None` until one is
    /// pressed, and while it is away).
    audio: Option<audio::Client>,
    listener: Option<Channel>,
    clients: Vec<Client>,
    next_client: u64,
    /// The clients with requests waiting (as the last wait found).
    ready: Vec<u64>,
}

/// Whether `name` is registered: a connection to a service not registered
/// yet would wait for it.
fn registered(name: &str) -> bool {
    proto::with_registry(|r| r.list()).ok().and_then(|r| r.ok()).is_some_and(|names| names.iter().any(|n| n == name))
}

impl Lock {
    // ---- the window system ----------------------------------------------

    /// Reaches the window system, if it is away, and watches the lock.
    fn connect_display(&mut self, now: u64) {
        if self.display.is_some() || now < self.next_try {
            return;
        }
        self.next_try = now + RETRY_NS;
        if !registered(proto::display::display::NAME) {
            return;
        }
        let Ok(display) = ui::window::connect() else { return };
        display.set_timeout(DISPLAY_TIMEOUT_NS);
        let Ok(info) = display.screen_info() else { return };
        let Ok((ours, theirs)) = Channel::create() else { return };
        if !matches!(display.watch_lock(theirs), Ok(Ok(()))) {
            println!("the window system does not tell the lock to this service");
            return;
        }
        let (w, h) = (info.width as i32, info.height as i32);
        self.screen = (w, h);
        if self.backdrop.as_ref().is_none_or(|b| b.size() != (w, h)) {
            self.backdrop = Some(Backdrop::gradient(w, h));
        }
        self.display = Some(display);
        self.watch = Some(ours);
        self.first_notice = true;
        // A window system that restarted knows nothing of it.
        self.told_idle = None;
        self.tell_idle_timeout();
        self.forget_session();
        // Ready before the screen is first locked.
        self.refresh_backdrop();
    }

    /// How long the screen waits without input before it locks (s; 0:
    /// never).
    fn idle_timeout(&self) -> u32 {
        lock::idle::timeout(self.idle, self.who.session_password())
    }

    /// The home of the account signed in, whose wallpaper the backdrop is.
    fn session_home(&self) -> Option<&str> {
        let uid = self.session?.uid;
        self.accounts.iter().find(|a| a.uid == uid).map(|a| a.home.as_str())
    }

    /// Tells the window system how long the screen waits without input
    /// before it locks, unless it was told so already.
    fn tell_idle_timeout(&mut self) {
        let seconds = self.idle_timeout();
        let Some(display) = &self.display else { return };
        if self.told_idle == Some(seconds) {
            return;
        }
        match display.set_idle_timeout(seconds) {
            Ok(Ok(())) => {
                self.told_idle = Some(seconds);
                println!("{}", idle_said(seconds));
            }
            Ok(Err(e)) => println!("the window system did not take the time to lock after: {:?}", e),
            Err(e) => println!("the window system did not answer: {}", e),
        }
    }

    /// Has the window system forget what a session that ended left with it
    /// (the clipboard), if one did: now, or once it is reached again.
    fn forget_session(&mut self) {
        let Some(said) = self.session_left else { return };
        let Some(display) = &self.display else { return };
        match display.end_session() {
            Ok(result) => {
                self.session_left = None;
                match result {
                    Ok(()) if said => println!("the session ended: the window system forgot what it left"),
                    Ok(()) => {}
                    Err(e) => println!("the window system did not forget the session: {e:?}"),
                }
            }
            Err(e) => println!("the window system did not answer: {e}"),
        }
    }

    /// The window system went away (it is restarting): what was shown on
    /// it is gone, and the service reaches it again once it is back. It
    /// comes back locked.
    fn lost_display(&mut self) {
        println!("the window system went away");
        self.view = None;
        self.watch = None;
        self.display = None;
        self.checking = None;
        self.locked = true;
        self.next_try = 0;
    }

    /// Takes the window system's notices of the lock.
    fn take_notices(&mut self, now: u64) {
        let Some(ch) = &self.watch else { return };
        let mut notices = Vec::new();
        let gone = loop {
            match ch.read() {
                Ok(msg) => {
                    if let Ok((LOCK_NOTICE, LockNotice::Changed { locked })) = ipc::decode_event::<LockNotice>(msg) {
                        notices.push(locked);
                    }
                }
                Err(abi::Error::ShouldWait) => break false,
                Err(_) => break true,
            }
        };
        for locked in notices {
            self.lock_changed(locked, now);
        }
        if gone {
            self.lost_display();
        }
    }

    /// The screen is now `locked`, or not.
    fn lock_changed(&mut self, locked: bool, now: u64) {
        let first = core::mem::replace(&mut self.first_notice, false);
        self.locked = locked;
        if !locked {
            // Unlocked by this service: the lock screen goes, but as it
            // fades out over the desktop.
            if self.view.as_ref().is_some_and(|v| !matches!(v.phase(), Phase::Fading | Phase::Gone)) {
                self.view = None;
            }
            return;
        }
        // As the window system starts, what to do is decided once the
        // accounts are known.
        if first {
            self.starting = true;
            return self.start(now);
        }
        println!("the screen is locked");
        self.show_or_relock(now);
    }

    /// Shows the lock screen, or shows it again resting if it was going.
    fn show_or_relock(&mut self, now: u64) {
        match &mut self.view {
            Some(v) if matches!(v.phase(), Phase::Unlocking | Phase::Fading | Phase::Gone) => v.relock(now),
            Some(_) => {}
            None => self.show(now),
        }
        self.refresh_backdrop();
    }

    /// As the window system starts locked, once the accounts are known and
    /// the password kept before them handed over: signs the one account
    /// without a password in, unlocks a session whose account has none, or
    /// shows the lock screen.
    fn start(&mut self, now: u64) {
        if !self.starting || self.adopting || self.who == For::Unknown {
            return;
        }
        self.starting = false;
        if let Some(uid) = self.who.automatic() {
            let ticket = self.ticket();
            self.signing_in = Some(ticket);
            if let Some(link) = &self.link {
                link.ask(Ask::SignIn { ticket, uid, password: Zeroizing::new(String::new()) });
            }
            return;
        }
        if let For::Unlock(p) = &self.who
            && !p.password
        {
            let ticket = self.ticket();
            self.signing_in = Some(ticket);
            if let Some(link) = &self.link {
                link.ask(Ask::Unlock { ticket, password: Zeroizing::new(String::new()) });
            }
            return;
        }
        println!("the screen is locked");
        self.show_or_relock(now);
    }

    /// A ticket for a check.
    fn ticket(&mut self) -> u64 {
        self.next_ticket += 1;
        self.next_ticket
    }

    /// Shows the lock screen (the window system draws its own backdrop
    /// until it has drawn itself).
    fn show(&mut self, now: u64) {
        let Some(display) = &self.display else { return };
        let (w, h) = self.screen;
        match View::open(display, w, h, self.who.clone()) {
            Ok(v) => self.view = Some(v),
            Err(e) => {
                println!("cannot show the lock screen: {:?}", e);
                self.next_try = now + RETRY_NS;
            }
        }
    }

    /// Unlocks the screen. It is unlocked as the window system answers (its
    /// notice follows): nothing is shown again before that.
    fn unlock(&mut self, why: &str) {
        let Some(display) = &self.display else { return };
        match display.unlock() {
            Ok(Ok(())) => {
                self.locked = false;
                println!("unlocked ({why})");
            }
            Ok(Err(e)) => println!("the window system did not unlock the screen: {:?}", e),
            Err(e) => println!("the window system did not answer: {}", e),
        }
    }

    /// Asks for the backdrop of the wallpaper chosen now, if it is not the
    /// one shown.
    fn refresh_backdrop(&mut self) {
        if let Some(p) = &self.painter {
            p.refresh(self.screen.0, self.screen.1, self.backdrop.as_ref(), self.session_home());
        }
    }

    // ---- the accounts -----------------------------------------------------

    /// Takes the accounts service's answers.
    fn take_answers(&mut self, now: u64) {
        let Some(link) = &self.link else { return };
        for answer in link.take() {
            match answer {
                Answer::Adopted(result) => self.adopted(result, now),
                Answer::Accounts(Ok((accounts, session))) => self.accounts_are(accounts, session, now),
                Answer::Accounts(Err(e)) => {
                    self.who_is(For::Unknown, now);
                    self.unanswered(&e, now);
                }
                Answer::Watching(Ok(news)) => self.news = Some(news),
                Answer::Watching(Err(e)) => self.unanswered(&e, now),
                Answer::SignedIn { ticket, result } => self.answered(ticket, result.map(|_| ()), now),
                Answer::Unlocked { ticket, result } => self.answered(ticket, result, now),
            }
        }
    }

    /// The accounts service is asked again in a while, for `e` (which the
    /// log says once, until it answers).
    fn unanswered(&mut self, e: &LinkError, now: u64) {
        if !self.away {
            println!("the accounts service is asked again: {e}");
        }
        self.away = true;
        self.ask_again = Some(now + ASK_AGAIN_NS);
    }

    /// The accounts service answered the hand-over of the password kept
    /// before accounts: what is kept here goes once it has it.
    fn adopted(&mut self, result: Result<(), LinkError>, now: u64) {
        match result {
            Ok(()) => println!("the password kept before accounts was handed over"),
            // Handed over already: it has its own.
            Err(LinkError::Accounts(AccountError::Invalid)) => {}
            // It was not there yet, or did not answer: handed over again as
            // it is asked again.
            Err(e @ (LinkError::NotRunning | LinkError::NotResponding)) => {
                self.unanswered(&e, now);
                return;
            }
            Err(e) => {
                // Handed over at the next start: until then, the first
                // account waits for it.
                println!("cannot hand over the password kept before accounts: {e}");
                self.legacy = None;
                self.adopting = false;
                return;
            }
        }
        self.store.forget_legacy();
        self.legacy = None;
        self.adopting = false;
    }

    /// The accounts and the session are as the accounts service says.
    fn accounts_are(&mut self, accounts: Vec<Account>, session: Option<Session>, now: u64) {
        let ended = self.session.is_some() && session.is_none();
        // What the session that ended left with the window system goes with
        // it; started again with none on, the lock service cannot tell
        // whether one ended meanwhile, so that goes too.
        let replaced = self.session.is_some_and(|was| session.is_none_or(|s| s.id != was.id));
        if replaced || (!self.heard && session.is_none()) {
            self.session_left = Some(replaced);
        }
        self.heard = true;
        self.away = false;
        let wallpaper = self.session.map(|s| s.uid) != session.map(|s| s.uid);
        self.who_is(For::of(&accounts, session), now);
        self.accounts = accounts;
        self.session = session;
        // Until a time is chosen, it follows the password of the account
        // signed in.
        self.tell_idle_timeout();
        // An account that signs out leaves the screen locked, for the next.
        if ended && !self.locked {
            self.lock_screen();
        }
        self.forget_session();
        if wallpaper {
            self.refresh_backdrop();
        }
        self.start(now);
    }

    /// The lock screen is for `who` from now on.
    fn who_is(&mut self, who: For, now: u64) {
        if let Some(v) = &mut self.view {
            v.set_for(who.clone(), now);
        }
        self.who = who;
    }

    /// Locks the screen (an account signed out).
    fn lock_screen(&mut self) {
        let Some(display) = &self.display else { return };
        match display.lock() {
            Ok(Ok(())) => println!("locked the screen: no one is signed in"),
            other => println!("the window system did not lock the screen: {other:?}"),
        }
    }

    /// The accounts service answered check `ticket`.
    fn answered(&mut self, ticket: u64, result: Result<(), LinkError>, now: u64) {
        if self.signing_in == Some(ticket) {
            self.signing_in = None;
            match result {
                Ok(()) => self.unlock("no password is set"),
                // The lock screen asks, then.
                Err(e) => {
                    println!("cannot sign in or unlock by itself: {e}");
                    self.show_or_relock(now);
                }
            }
            return;
        }
        if self.checking != Some(ticket) {
            return;
        }
        self.checking = None;
        let Some(v) = &mut self.view else { return };
        match result {
            Ok(()) => v.checked(now, true),
            Err(LinkError::Accounts(AccountError::WrongPassword)) => {
                println!("a wrong password");
                v.checked(now, false);
            }
            Err(e) => {
                println!("the password was not taken: {e}");
                v.refused(now, e.to_string());
            }
        }
    }

    /// Takes the accounts service's news: what changed is asked for again.
    fn take_news(&mut self, now: u64) {
        let Some(news) = &self.news else { return };
        let mut changed = false;
        let gone = loop {
            match news.read() {
                Ok(msg) => changed |= ipc::decode_event::<AccountEvent>(msg).is_ok_and(|(o, _)| o == ACCOUNT_EVENT),
                Err(abi::Error::ShouldWait) => break false,
                Err(_) => break true,
            }
        };
        if gone {
            // It restarted: watched again, as soon as it is back.
            self.news = None;
            self.ask_again = Some(now);
        } else if changed && let Some(link) = &self.link {
            link.ask(Ask::Refresh);
        }
    }

    /// Asks the accounts service again for what it did not answer.
    fn ask_again(&mut self, now: u64) {
        if self.ask_again.is_none_or(|at| now < at) {
            return;
        }
        self.ask_again = None;
        let Some(link) = &self.link else { return };
        if let Some((record, throttle)) = &self.legacy {
            link.ask(Ask::Adopt { record: record.clone(), throttle: throttle.clone() });
        }
        if self.news.is_none() {
            link.ask(Ask::Watch);
        }
        link.ask(Ask::Refresh);
    }

    // ---- the lock screen --------------------------------------------------

    /// Lets the lock screen take its events and draw, and does what it asks.
    fn pump_view(&mut self, now: u64) {
        if self.locked && self.view.is_none() && self.display.is_some() && now >= self.next_try {
            self.show(now);
        }
        if self.previous.as_ref().is_some_and(|(_, since)| now.saturating_sub(*since) >= REPLACED_NS) {
            self.previous = None;
        }
        let (Some(v), Some(backdrop)) = (&mut self.view, &self.backdrop) else { return };
        if self.painter.is_some()
            && backdrop.source.is_none()
            && !v.opened().1
            && now < v.opened().0 + WALLPAPER_WAIT_NS
        {
            return;
        }
        let previous = self.previous.as_ref().map(|(b, since)| (b, *since));
        let requests = v.pump(backdrop, previous);
        if v.closed() {
            return self.lost_display();
        }
        for r in requests {
            match r {
                Request::Check { uid, password } => self.check(uid, password),
                Request::Unlock { password } => {
                    self.unlock(if password { "the password is right" } else { "no password is set" });
                }
                Request::Close => self.view = None,
                Request::Volume(key, step) => self.volume_key(key, step, now),
            }
        }
    }

    /// A volume key on the lock screen at `now`: the volume moves as on the
    /// desktop, Volume Down and Up by `step` percent, and the lock screen
    /// shows it.
    fn volume_key(&mut self, key: volume::Key, step: u32, now: u64) {
        if self.audio.is_none() && registered(audio::NAME) {
            self.audio = proto::connect(audio::NAME).ok().map(audio::Client::new);
            if let Some(a) = &self.audio {
                a.set_timeout(AUDIO_TIMEOUT_NS);
            }
        }
        let level = self.audio.as_ref().and_then(|a| {
            let s = a.status().ok()?;
            let before = volume::Level::new(s.master_volume, s.muted);
            let level = volume::press(before, key, step);
            a.set_master(level.volume(), level.muted).ok()?;
            if level != before {
                println!("volume {level} (the volume keys)");
            }
            Some(level)
        });
        if level.is_none() {
            // Reached again with the next key, once it is back.
            self.audio = None;
        }
        if let Some(v) = &mut self.view {
            v.show_volume(level, now);
        }
    }

    /// The lock screen sends `password` to be checked: as account `uid`'s,
    /// signing it in, or as the session account's, unlocking.
    fn check(&mut self, uid: Option<u32>, password: Zeroizing<String>) {
        let ticket = self.ticket();
        self.checking = Some(ticket);
        let Some(link) = &self.link else {
            self.checking = None;
            if let Some(v) = &mut self.view {
                v.refused(runtime::time::now_ns(), LinkError::NotRunning.to_string());
            }
            return;
        };
        link.ask(match uid {
            Some(uid) => Ask::SignIn { ticket, uid, password },
            None => Ask::Unlock { ticket, password },
        });
    }

    // ---- the `lock` protocol ----------------------------------------------

    /// Accepts connections (as many as allowed) and answers the requests of
    /// the clients that sent any.
    fn serve(&mut self) {
        if let Some(l) = &self.listener {
            while let Some((channel, who)) = proto::accept_with_identity(l) {
                let own = self.clients.iter().filter(|c| c.who.koid == who.koid).count();
                if self.clients.len() >= MAX_CLIENTS || own >= MAX_CLIENTS_EACH {
                    println!("{} has too many connections; one refused", who.name);
                    continue;
                }
                self.next_client += 1;
                self.ready.push(self.next_client);
                self.clients.push(Client { id: self.next_client, channel, who });
            }
        }
        for id in core::mem::take(&mut self.ready) {
            let Some(i) = self.clients.iter().position(|c| c.id == id) else { continue };
            let mut client = self.clients.swap_remove(i);
            let alive = loop {
                match client.channel.read() {
                    Ok(msg) => self.request(&mut client, msg),
                    Err(abi::Error::ShouldWait) => break true,
                    Err(_) => break false,
                }
            };
            if alive {
                self.clients.push(client);
            }
        }
    }

    /// Answers one request of `client`.
    fn request(&mut self, client: &mut Client, msg: Message) {
        let settings = is_settings(&client.who);
        match protocol::dispatch(&mut Call { lock: self, settings }, msg) {
            Ok(reply) => {
                let _ = reply.send(&client.channel);
            }
            Err(e) => println!("bad request: {}", e),
        }
    }

    // ---- the main loop ------------------------------------------------------

    /// Blocks until the window system, the lock screen, a thread or a client
    /// needs attention.
    fn wait(&mut self) {
        let readable = signals::READABLE | signals::PEER_CLOSED;
        let mut items: Vec<WaitItem> = Vec::new();
        let mut deadline = abi::DEADLINE_INFINITE;
        if let Some(v) = &self.view {
            items.push(v.host().wait_item());
            deadline = deadline.min(v.host().deadline());
        }
        if let Some(w) = &self.watch {
            items.push(WaitItem { handle: w.raw(), signals: readable, ..Default::default() });
        }
        if self.display.is_none() || (self.locked && self.view.is_none()) {
            deadline = deadline.min(self.next_try);
        }
        if let Some(v) = &self.view
            && !v.opened().1
        {
            deadline = deadline.min(v.opened().0 + WALLPAPER_WAIT_NS);
        }
        if let Some(l) = &self.link {
            items.push(WaitItem { handle: l.event_handle(), signals: signals::SIGNALED, ..Default::default() });
        }
        if let Some(n) = &self.news {
            items.push(WaitItem { handle: n.raw(), signals: readable, ..Default::default() });
        }
        if let Some(at) = self.ask_again {
            deadline = deadline.min(at);
        }
        if let Some(p) = &self.painter {
            items.push(WaitItem { handle: p.event_handle(), signals: signals::SIGNALED, ..Default::default() });
        }
        if let Some(l) = &self.listener {
            items.push(WaitItem { handle: l.raw(), signals: readable, ..Default::default() });
        }
        let first_client = items.len();
        for c in &self.clients {
            items.push(WaitItem { handle: c.channel.raw(), signals: readable, ..Default::default() });
        }
        items.truncate(abi::WAIT_MANY_MAX);
        let _ = runtime::object::wait_many(&mut items, deadline);
        for (c, it) in self.clients.iter().zip(items.iter().skip(first_client)) {
            if it.observed & it.signals != 0 {
                self.ready.push(c.id);
            }
        }
    }

    fn run(&mut self) -> ! {
        loop {
            let now = runtime::time::now_ns();
            self.connect_display(now);
            self.take_notices(now);
            self.take_answers(now);
            self.take_news(now);
            self.ask_again(now);
            if let Some(b) = self.painter.as_ref().and_then(Painter::take) {
                let old = self.backdrop.replace(b);
                if let Some(v) = &mut self.view {
                    // Shown already: the new one fades in over it.
                    if v.opened().1 {
                        self.previous = old.map(|o| (o, now));
                    }
                    v.invalidate();
                }
            }
            self.pump_view(runtime::time::now_ns());
            self.serve();
            self.wait();
        }
    }
}

/// Whether `who` is Settings, which alone changes the lock screen.
fn is_settings(who: &ClientIdentity) -> bool {
    who.app && !who.service && who.name == "settings"
}

/// What the screen does without input for `seconds`, for the log.
fn idle_said(seconds: u32) -> String {
    match seconds {
        0 => "the screen does not lock for want of input".into(),
        60 => "the screen locks after 1 minute without input".into(),
        s if s % 60 == 0 => format!("the screen locks after {} minutes without input", s / 60),
        s => format!("the screen locks after {s} s without input"),
    }
}

/// A request of a client, who may be Settings.
struct Call<'a> {
    lock: &'a mut Lock,
    settings: bool,
}

impl protocol::Server for Call<'_> {
    fn status(&mut self) -> LockStatus {
        LockStatus { password: self.lock.who.session_password(), locked: self.lock.locked }
    }

    fn idle_timeout(&mut self) -> Result<u32, LockError> {
        if !self.settings {
            return Err(LockError::Denied);
        }
        Ok(self.lock.idle_timeout())
    }

    /// Settings' choice is kept first, then told to the window system (now,
    /// or once it is reached again).
    fn set_idle_timeout(&mut self, seconds: u32) -> Result<(), LockError> {
        if !self.settings {
            return Err(LockError::Denied);
        }
        lock::idle::acceptable(seconds)?;
        if self.lock.store.set_idle(seconds).is_err() {
            println!("cannot keep the time the screen locks after");
            return Err(LockError::Unavailable);
        }
        self.lock.idle = Some(seconds);
        self.lock.tell_idle_timeout();
        Ok(())
    }
}

fn main() {
    let store = Store::open();
    let idle = store.idle();
    let link = Link::start();
    if link.is_none() {
        println!("cannot reach the accounts service: no one can sign in");
    }
    // The password kept before accounts is handed over first, or that none
    // was kept: until then, the first account does not sign in.
    let mut legacy = None;
    if let Some(l) = &link {
        legacy = match store.legacy() {
            Legacy::Kept(record, throttle) => Some((record, throttle)),
            Legacy::None => Some((Zeroizing::new(String::new()), String::new())),
            Legacy::Unreadable => {
                println!("cannot read the password kept before accounts: it is handed over later");
                None
            }
        };
        if let Some((record, throttle)) = &legacy {
            l.ask(Ask::Adopt { record: record.clone(), throttle: throttle.clone() });
        }
        l.ask(Ask::Watch);
        l.ask(Ask::Refresh);
    }
    let adopting = legacy.is_some();
    let listener = proto::register(protocol::NAME).ok();
    if listener.is_none() {
        println!("cannot register the lock service");
    }
    let mut lock = Lock {
        display: None,
        watch: None,
        first_notice: true,
        locked: true,
        screen: (0, 0),
        next_try: 0,
        store,
        link,
        accounts: Vec::new(),
        session: None,
        heard: false,
        away: false,
        session_left: None,
        who: For::Unknown,
        news: None,
        ask_again: None,
        adopting,
        legacy,
        starting: false,
        idle,
        told_idle: None,
        checking: None,
        signing_in: None,
        next_ticket: 0,
        painter: Painter::start(),
        backdrop: None,
        previous: None,
        view: None,
        audio: None,
        listener,
        clients: Vec::new(),
        next_client: 0,
        ready: Vec::new(),
    };
    println!("ready");
    lock.run()
}
