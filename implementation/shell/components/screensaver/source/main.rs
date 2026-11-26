// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! `screensaver` — the screensaver: the system service that draws it while
//! the window system shows it, and keeps which one shows and when.
//!
//! The window system decides when the screensaver is on (`proto::display`):
//! once no input has come for the time this service tells it
//! (`display::set_saver_timeout`), unless a window keeps the screen awake,
//! until input comes, which goes no further. This service hears it
//! (`display::watch_saver`), and while it is on draws the screensaver
//! chosen in a window of its own ([`view`]), which the window system fades
//! in over everything (the lock screen too) and out as it ends. The
//! screensavers themselves, and what is decided of them, are
//! `screensaver_core`'s.
//!
//! * **The choice** (which screensaver, a different one each time, how long
//!   the screen waits without input before it starts, and whether the time
//!   shows over it) is Settings' alone to read and change, through the
//!   `screensaver` protocol (`proto::screensaver`), and kept in the
//!   service's private directory ([`store`]). Until the user chooses, the
//!   desktop's ribbons, after ten minutes.
//! * **A preview** (`screensaver::preview`, Settings' alone too) shows one
//!   at once, as it would come on by itself, until input comes: the window
//!   system starts it (`display::start_saver`) and this service shows the
//!   one asked for.
//! * **Failing safe.** The window system starts the screensaver only while
//!   this service is connected: should it crash, the screensaver ends with
//!   its windows, and starts again only once `init` has started the service
//!   again and it has said when. Should the window system restart, the
//!   service reaches it again and tells it the time.

mod store;
mod view;

use abi::{WaitItem, signals};
use proto::display::{SAVER_NOTICE, SaverNotice};
use proto::init::ClientIdentity;
use proto::screensaver::{SHUFFLE, SaverChoice, SaverError, screensaver};
use runtime::object::{Channel, Message};
use runtime::println;
use screensaver_core::choice;
use screensaver_core::noise::Rng;
use ui::window::Display;

use store::Store;
use view::{Fonts, View};

/// How long the service waits for the window system's answers.
const DISPLAY_TIMEOUT_NS: u64 = 5_000_000_000;
/// How often it tries to reach the window system while it is away.
const RETRY_NS: u64 = 500_000_000;
/// Connections to the service: in all, and from one process.
const MAX_CLIENTS: usize = 8;
const MAX_CLIENTS_EACH: usize = 2;

/// A connection to the service.
struct Client {
    id: u64,
    channel: Channel,
    who: ClientIdentity,
}

/// The screensaver service (see the module's comment).
struct Service {
    /// The window system (`None` while it is away), the channel it tells
    /// the screensaver on, the screen's size, and the time it was told
    /// (since it was last reached).
    display: Option<Display>,
    watch: Option<Channel>,
    screen: (i32, i32),
    told: Option<u32>,
    next_try: u64,
    store: Store,
    choice: SaverChoice,
    /// The screensaver is on, as the window system last said.
    on: bool,
    view: Option<View>,
    /// The screensaver a preview asked for, shown as it comes on.
    preview: Option<String>,
    /// The screensaver shown last (shuffle never shows it twice running),
    /// and what draws each one's randomness.
    last: Option<&'static str>,
    rng: Rng,
    /// The time's fonts, read the first time it shows.
    fonts: Option<Fonts>,
    listener: Option<Channel>,
    clients: Vec<Client>,
    next_client: u64,
    ready: Vec<u64>,
}

/// Whether `name` is registered: a connection to a service not registered
/// yet would wait for it.
fn registered(name: &str) -> bool {
    proto::with_registry(|r| r.list()).ok().and_then(|r| r.ok()).is_some_and(|names| names.iter().any(|n| n == name))
}

/// Whether `who` is Settings, which alone reads and changes the screensaver.
fn is_settings(who: &ClientIdentity) -> bool {
    who.app && !who.service && who.name == "settings"
}

/// What the screen does without input for `seconds`, for the log.
fn after_said(seconds: u32) -> String {
    match seconds {
        0 => "the screensaver does not start by itself".into(),
        60 => "the screensaver starts after 1 minute without input".into(),
        s => format!("the screensaver starts after {} minutes without input", s / 60),
    }
}

impl Service {
    // ---- the window system ------------------------------------------------

    /// Reaches the window system, if it is away, and watches the
    /// screensaver.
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
        if !matches!(display.watch_saver(theirs), Ok(Ok(()))) {
            println!("the window system does not tell the screensaver to this service");
            return;
        }
        self.screen = (info.width as i32, info.height as i32);
        self.display = Some(display);
        self.watch = Some(ours);
        self.told = None;
        self.tell_timeout();
    }

    /// Tells the window system how long the screen waits without input
    /// before the screensaver starts, unless it was told so already.
    fn tell_timeout(&mut self) {
        let seconds = self.choice.after_s;
        let Some(display) = &self.display else { return };
        if self.told == Some(seconds) {
            return;
        }
        match display.set_saver_timeout(seconds) {
            Ok(Ok(())) => {
                self.told = Some(seconds);
                println!("{}", after_said(seconds));
            }
            Ok(Err(e)) => println!("the window system did not take the time to start after: {:?}", e),
            Err(e) => println!("the window system did not answer: {}", e),
        }
    }

    /// The window system went away (it is restarting): the window goes,
    /// and the service reaches it again once it is back.
    fn lost_display(&mut self) {
        println!("the window system went away");
        self.view = None;
        self.watch = None;
        self.display = None;
        self.on = false;
        self.next_try = 0;
    }

    /// Takes the window system's notices of the screensaver.
    fn take_notices(&mut self, now: u64) {
        let Some(ch) = &self.watch else { return };
        let mut notices = Vec::new();
        let gone = loop {
            match ch.read() {
                Ok(msg) => {
                    if let Ok((SAVER_NOTICE, SaverNotice::Changed { on })) = ipc::decode_event::<SaverNotice>(msg) {
                        notices.push(on);
                    }
                }
                Err(abi::Error::ShouldWait) => break false,
                Err(_) => break true,
            }
        };
        for on in notices {
            self.changed(on, now);
        }
        if gone {
            self.lost_display();
        }
    }

    /// The screensaver is now `on`, or not.
    fn changed(&mut self, on: bool, now: u64) {
        if on == self.on {
            return;
        }
        self.on = on;
        if !on {
            if let Some(v) = &mut self.view {
                v.end(now);
            }
            println!("the screensaver ends");
            return;
        }
        // On again before the last one went: it goes on.
        if let Some(v) = &mut self.view
            && self.preview.is_none()
        {
            v.resume();
            return;
        }
        self.show(now);
    }

    /// Shows the screensaver: the one a preview asked for, or the one
    /// chosen (a different one each time, for shuffle).
    fn show(&mut self, now: u64) {
        let Some(display) = &self.display else { return };
        let wanted = self.preview.take().unwrap_or_else(|| self.choice.saver.clone());
        let kind = choice::pick(&wanted, self.last, &mut self.rng);
        self.last = Some(kind.id);
        if self.choice.clock && self.fonts.is_none() {
            let (text, roles) = ui::load_fonts();
            self.fonts = Some(Fonts { text, regular: roles[0] });
        }
        let seed = u64::from(self.rng.next_u32()) << 32 | u64::from(self.rng.next_u32());
        self.view = None;
        match View::open(display, self.screen, kind, seed, self.choice.clock, now) {
            Ok(v) => {
                println!("showing {}", kind.id);
                self.view = Some(v);
            }
            Err(e) => {
                // Nothing to show: the screen is not left dark with input
                // taken for nothing.
                println!("cannot show the screensaver: {:?}", e);
                let _ = display.stop_saver();
            }
        }
    }

    /// Lets the window take its events and draw, and closes it once the
    /// screensaver has faded out.
    fn pump_view(&mut self, now: u64) {
        let Some(v) = &mut self.view else { return };
        v.pump(now, self.fonts.as_mut());
        if v.done(now) {
            println!("{} drew {} frames", v.kind().id, v.frames());
            self.view = None;
        }
    }

    // ---- the `screensaver` protocol ----------------------------------------

    /// Accepts connections (as many as allowed) and answers the requests of
    /// the clients that sent any.
    fn serve(&mut self, now: u64) {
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
            let client = self.clients.swap_remove(i);
            let alive = loop {
                match client.channel.read() {
                    Ok(msg) => self.request(&client, msg, now),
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
    fn request(&mut self, client: &Client, msg: Message, now: u64) {
        let settings = is_settings(&client.who);
        match screensaver::dispatch(&mut Call { service: self, settings, now }, msg) {
            Ok(reply) => {
                let _ = reply.send(&client.channel);
            }
            Err(e) => println!("bad request: {}", e),
        }
    }

    // ---- the main loop ------------------------------------------------------

    /// Blocks until the window system, the window or a client needs
    /// attention, or a frame is due.
    fn wait(&mut self) {
        let readable = signals::READABLE | signals::PEER_CLOSED;
        let mut items: Vec<WaitItem> = Vec::new();
        let mut deadline = abi::DEADLINE_INFINITE;
        if let Some(v) = &self.view {
            items.push(WaitItem { handle: v.wait_handle(), signals: readable, ..Default::default() });
            deadline = deadline.min(v.deadline());
        }
        if let Some(w) = &self.watch {
            items.push(WaitItem { handle: w.raw(), signals: readable, ..Default::default() });
        }
        if self.display.is_none() {
            deadline = deadline.min(self.next_try);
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
            self.pump_view(runtime::time::now_ns());
            self.serve(runtime::time::now_ns());
            self.wait();
        }
    }
}

/// A request of a client, who may be Settings.
struct Call<'a> {
    service: &'a mut Service,
    settings: bool,
    now: u64,
}

impl screensaver::Server for Call<'_> {
    fn choice(&mut self) -> Result<SaverChoice, SaverError> {
        if !self.settings {
            return Err(SaverError::Denied);
        }
        Ok(self.service.choice.clone())
    }

    /// Kept first, then told to the window system (now, or once it is
    /// reached again).
    fn choose(&mut self, c: SaverChoice) -> Result<(), SaverError> {
        if !self.settings {
            return Err(SaverError::Denied);
        }
        choice::acceptable(&c)?;
        if self.service.store.set_choice(&c).is_err() {
            println!("cannot keep the choice of screensaver");
            return Err(SaverError::Unavailable);
        }
        println!("chosen: {}, after {} s{}", c.saver, c.after_s, if c.clock { ", with the time" } else { "" });
        self.service.choice = c;
        self.service.tell_timeout();
        Ok(())
    }

    fn preview(&mut self, saver: String) -> Result<(), SaverError> {
        if !self.settings {
            return Err(SaverError::Denied);
        }
        if !choice::known(&saver) {
            return Err(SaverError::Invalid);
        }
        let Some(display) = &self.service.display else { return Err(SaverError::Unavailable) };
        match display.start_saver() {
            Ok(Ok(())) => {
                println!("previewing {}", if saver == SHUFFLE { "a screensaver at random" } else { &saver });
                self.service.preview = Some(saver);
                // The window system's notice follows; shown at once if it is
                // on already.
                if self.service.on {
                    self.service.show(self.now);
                }
                Ok(())
            }
            _ => Err(SaverError::Unavailable),
        }
    }
}

fn main() {
    let store = Store::open();
    let choice = store.choice();
    let listener = proto::register(screensaver::NAME).ok();
    if listener.is_none() {
        println!("cannot register the screensaver service");
    }
    let seed = runtime::time::unix_time_ns() ^ runtime::time::now_ns().rotate_left(17);
    let mut service = Service {
        display: None,
        watch: None,
        screen: (0, 0),
        told: None,
        next_try: 0,
        store,
        choice,
        on: false,
        view: None,
        preview: None,
        last: None,
        rng: Rng::new(seed),
        fonts: None,
        listener,
        clients: Vec::new(),
        next_client: 0,
        ready: Vec::new(),
    };
    println!("ready ({}, after {} s)", service.choice.saver, service.choice.after_s);
    service.run()
}
