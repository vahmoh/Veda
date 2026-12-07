// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The Graphics cards page: NVIDIA's cards in this computer, NVIDIA's driver
//! for them, and the GPU VM in which programs compute on them, through the
//! compute service (`proto::compute`).
//!
//! * **The cards**: what each is, where it is on the PCI bus, whether
//!   NVIDIA's driver drives it, whether the screen is on it, and its memory
//!   once the driver has started it.
//! * **NVIDIA's driver**: not here, being fetched, or here. It is NVIDIA's
//!   own software, under NVIDIA's licence, and no part of Veda: an
//!   administrator has the service fetch it from NVIDIA, and removes it.
//! * **The GPU VM**: running, off, or why it does not run here.
//!
//! **The agreement.** Nothing is fetched before the person at the computer
//! has been shown where NVIDIA publishes its licence, and has chosen "I
//! agree, fetch it" ([`GraphicsPage::agreement`]): that is the one way to
//! [`Change::Fetch`], which tells the service that the licence was read and
//! agreed to. It is the person's own act. The keyboard starts on Cancel in
//! the dialog, a key held down presses nothing in it, and nothing the voice
//! agent may ask of Settings opens it or answers it (`crate::control`).
//!
//! The service is asked from a thread of its own ([`Link`]), again each
//! second while the driver is being fetched or removed and every few
//! seconds otherwise, so that the page never waits on it, and shows one line
//! while the service is not there. Fetching takes minutes, and the service
//! answers it only when it has ended: each change waits for its answer on a
//! connection and a thread of its own, and the page shows how the fetching
//! goes from what the service says meanwhile.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};

use proto::accounts::{Kind, accounts};
use proto::compute::{CardStatus, Driver, Status, Support, VmState, compute};
use proto::display::modifiers;
use proto::init::launcher;
use proto::input::keys;
use runtime::object::Event;
use ui::{Align, ButtonKind, Color, Font, Icon, Rect, Ui};

/// How often the page asks the service what there is: while the driver is
/// being fetched or removed, and otherwise.
const BUSY_REFRESH_NS: u64 = 1_000_000_000;
const REFRESH_NS: u64 = 3_000_000_000;
/// How long the compute service and the accounts service may take to say
/// what there is (they answer at once).
const ASK_NS: u64 = 10_000_000_000;
/// How long "Copied" shows on the button that copies the licence's address.
const COPIED_NS: u64 = 2_000_000_000;

const NOT_AVAILABLE: &str = "The compute service is not available.";
/// What a standard account reads in place of the driver's buttons.
const ADMINISTRATOR: &str = "An administrator of this computer fetches the driver and removes it.";
/// What is read in place of the button that fetches the driver where the
/// service would refuse to: the cards and the GPU VM say why.
const NOTHING_TO_DRIVE: &str = "It would have no card to drive on this computer, so it is not fetched.";
/// What the driver is, whatever its state.
const NVIDIAS_OWN: &str = "It is NVIDIA's own software, under NVIDIA's licence, and no part of Veda.";
/// How long the driver stays once it is fetched.
const UNTIL_RESTART: &str = "It is kept in memory until this computer is restarted, and is fetched again after that.";
/// What choosing to fetch says.
const AGREEMENT: &str = "By choosing \u{201c}I agree, fetch it\u{201d} you say that you have read NVIDIA's licence \
                         and that you agree to it.";

// ---- what the page says, and offers ----------------------------------------

/// A change to the driver, which the service answers once it is made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Change {
    /// Fetching it from NVIDIA: the person at the computer has read
    /// NVIDIA's licence and agrees to it.
    Fetch,
    Remove,
}

/// What the driver's card offers under its words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Offer {
    /// Fetching the driver, which asks for the agreement to NVIDIA's
    /// licence first.
    Fetch,
    /// Removing it, which asks first.
    Remove,
    /// How the fetching goes: nothing is offered meanwhile.
    Progress,
    /// That it is being removed.
    Removing,
    /// That an administrator fetches and removes it: the account is not
    /// one's.
    Administrator,
    /// That it is not fetched here: it would have no card to drive.
    NothingToDrive,
}

/// What the page offers of a driver in state `driver`, while change `busy`
/// waits for the service, to an account that is an administrator's or not
/// (`None` while the accounts service has not said: the compute service
/// refuses what the account may not do), on a computer where the driver
/// has something to drive or not (`usable`).
fn offer(driver: Driver, busy: Option<Change>, administrator: Option<bool>, usable: bool) -> Offer {
    match (busy, driver) {
        (Some(Change::Remove), _) => Offer::Removing,
        (Some(Change::Fetch), _) | (None, Driver::Fetching) => Offer::Progress,
        (None, Driver::Absent) if !usable => Offer::NothingToDrive,
        (None, _) if administrator == Some(false) => Offer::Administrator,
        (None, Driver::Absent) => Offer::Fetch,
        (None, Driver::Installed) => Offer::Remove,
    }
}

/// Whether a failure of `change` says nothing any more of a driver in state
/// `driver`: it has been fetched, or removed, since.
fn settled(change: Change, driver: Driver) -> bool {
    matches!((change, driver), (Change::Fetch, Driver::Installed) | (Change::Remove, Driver::Absent))
}

/// `bytes` as people read them: `512 B`, `12 KiB`, `3.4 MiB`.
pub(crate) fn bytes(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64 / 1024.0;
    let mut unit = "KiB";
    for larger in ["MiB", "GiB", "TiB"] {
        if value < 1024.0 {
            break;
        }
        value /= 1024.0;
        unit = larger;
    }
    if value < 10.0 { format!("{value:.1} {unit}") } else { format!("{value:.0} {unit}") }
}

/// How much of `of` is `done`, for a progress bar (0 to 1).
pub(crate) fn fraction(done: u64, of: u64) -> f32 {
    if of == 0 { 0.0 } else { (done as f64 / of as f64).min(1.0) as f32 }
}

/// `text` with a capital first letter.
pub(crate) fn capitalised(text: &str) -> String {
    let mut rest = text.chars();
    match rest.next() {
        Some(first) => first.to_uppercase().chain(rest).collect(),
        None => String::new(),
    }
}

/// What the service says in words (a failure, a problem) as a sentence of
/// the page's: with a capital first letter, and a full stop if it has no
/// end.
pub(crate) fn sentence(text: &str) -> String {
    let mut out = capitalised(text.trim());
    if !out.is_empty() && !out.ends_with(['.', '!', '?', '\u{2026}']) {
        out.push('.');
    }
    out
}

/// Whether NVIDIA's driver drives a card, in words.
fn support_words(support: Support) -> &'static str {
    match support {
        Support::Driven => "NVIDIA's driver drives it.",
        Support::TooOld => "NVIDIA's driver does not drive it: it is older than the GeForce 16 and RTX 20 series.",
        Support::TooNew => "NVIDIA's driver does not drive it: it is newer than the driver this release of Veda has.",
        Support::Unknown => "It did not say what it is, so whether NVIDIA's driver drives it is not known.",
    }
}

/// What is said of a card under its name: where it is, whether the driver
/// drives it, and whether the screen is on it.
fn card_words(card: &CardStatus) -> String {
    let mut words = format!("At {} on the PCI bus. {}", card.card.address, support_words(card.support));
    if card.card.screen && !card.card.given {
        words.push_str(" The screen is on this card: Veda does not compute on it yet.");
    } else if card.card.screen {
        words.push_str(" The screen is on this card.");
    }
    words
}

/// A card's memory (MiB) and how much of it is in use, once the driver has
/// started the card and says.
fn memory_words(used: u64, memory: u64) -> Option<String> {
    (memory > 0).then(|| format!("{used} MiB of its {memory} MiB of memory in use"))
}

/// The driver's state as its card's title says it.
fn driver_title(driver: Driver, offer: Offer, release: &str) -> String {
    match (offer, driver) {
        (Offer::Progress, _) | (_, Driver::Fetching) => format!("NVIDIA's driver {release} is being fetched"),
        (_, Driver::Installed) => format!("NVIDIA's driver {release} is here"),
        (_, Driver::Absent) => format!("NVIDIA's driver {release} is not here"),
    }
}

/// What is said of the driver under the title: whose it is, where it
/// comes from (`size`: what fetching it takes from NVIDIA, in bytes), and
/// how long it stays: it is kept in memory, so a restart takes it away.
fn driver_words(driver: Driver, offer: Offer, size: u64) -> String {
    match (offer, driver) {
        (Offer::Progress, _) | (_, Driver::Fetching) => {
            format!("{NVIDIAS_OWN} It comes from NVIDIA, and is checked and unpacked once it has arrived.")
        }
        (_, Driver::Installed) => {
            format!("{NVIDIAS_OWN} Programs compute on the card through it. {UNTIL_RESTART}")
        }
        (Offer::NothingToDrive, Driver::Absent) => String::from(NVIDIAS_OWN),
        (_, Driver::Absent) => {
            format!("{NVIDIAS_OWN} It is fetched from NVIDIA: {}. {UNTIL_RESTART}", bytes(size))
        }
    }
}

/// How far the fetching is: for the bar (0 to 1), and in words. The
/// service counts what has arrived of `size`; what follows (checking that
/// it is the file NVIDIA published, unpacking it) it does not count.
fn fetched(done: u64, size: u64) -> (f32, String) {
    if size == 0 {
        (0.0, bytes(done))
    } else if done < size {
        (fraction(done, size), format!("{} of {}", bytes(done), bytes(size)))
    } else {
        (1.0, String::from("It has arrived, and is being checked and unpacked\u{2026}"))
    }
}

/// How many programs run on the card: `no program`, `1 program`.
fn programs_words(programs: u32) -> String {
    match programs {
        0 => String::from("no program"),
        1 => String::from("1 program"),
        n => format!("{n} programs"),
    }
}

/// Whether the service's problem is the GPU VM's, and so said with it.
fn problem_is_the_vm(vm: VmState) -> bool {
    matches!(vm, VmState::Failed | VmState::Unavailable)
}

/// The GPU VM's state in words, with why where it does not run.
fn vm_words(vm: VmState, programs: u32, problem: &str) -> String {
    let with_why = |state: &str| {
        let why = sentence(problem);
        if why.is_empty() { String::from(state) } else { format!("{state} {why}") }
    };
    match vm {
        VmState::Running => format!("Running, with {} on the card.", programs_words(programs)),
        VmState::Off => String::from("Off. It starts with the first program."),
        VmState::Failed => with_why("It did not start."),
        VmState::Unavailable => with_why("Not available on this computer."),
    }
}

/// What is wrong that the cards do not say: why the page's last change was
/// not made (`failed`), and the service's problem, unless the GPU VM's card
/// says it or it is the same.
fn problems(failed: Option<&str>, vm: VmState, problem: &str) -> Vec<String> {
    let mut all: Vec<String> = failed.map(String::from).into_iter().collect();
    let problem = sentence(problem);
    if !problem.is_empty() && !problem_is_the_vm(vm) && !all.iter().any(|f| f.eq_ignore_ascii_case(&problem)) {
        all.push(problem);
    }
    all
}

/// What the agreement says before the licence's address (`size`: what is
/// fetched, in bytes).
fn agreement_words(size: u64) -> String {
    format!(
        "The driver is NVIDIA's own software, not Veda's and not free software. It is fetched from NVIDIA to this \
         computer ({}), and used under NVIDIA's licence, which NVIDIA publishes at:",
        bytes(size)
    )
}

/// What removing the driver does, said before it is done.
fn removal_words(programs: u32) -> String {
    let now = match programs {
        0 => String::from("none runs now"),
        1 => String::from("1 program runs now"),
        n => format!("{n} programs run now"),
    };
    format!(
        "Removing it stops the GPU VM and every program on the card: {now}. The driver can be fetched from NVIDIA \
         again."
    )
}

/// Whether `address` is one the Browser opens.
pub(crate) fn web_address(address: &str) -> bool {
    address.starts_with("https://") || address.starts_with("http://")
}

// ---- the service -----------------------------------------------------------

/// What the page asks of the compute service.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Request {
    /// The cards, the driver and the GPU VM as they are (and, of the
    /// accounts service, whether the account is an administrator's, until
    /// it has said).
    Status,
    /// Where NVIDIA publishes its licence.
    Licence,
}

enum Reply {
    /// The compute service is not there, or did not answer.
    Unavailable,
    Status(Status),
    /// Whether the account Settings runs as is an administrator's.
    Administrator(bool),
    Licence(String),
    /// A change was made, or why it was not.
    Changed(Change, Result<(), String>),
}

/// Talks to the compute service from threads of its own, so that the page
/// never waits on it: one that asks what there is, and one for each change
/// to the driver, which waits for its answer however long it takes.
struct Link {
    requests: Sender<Request>,
    replies: Receiver<Reply>,
    /// Where the threads put their answers.
    answers: Sender<Reply>,
    /// A status waits to be asked for: another would only repeat it.
    status_queued: Arc<AtomicBool>,
    /// Signalled when answers are waiting.
    event: Event,
}

impl Link {
    fn start() -> Option<Link> {
        let event = Event::create().ok()?;
        let signal = Event::from_handle(event.0.duplicate(None).ok()?);
        let (requests, todo) = mpsc::channel();
        let (answers, replies) = mpsc::channel();
        let status_queued = Arc::new(AtomicBool::new(false));
        let (queued, theirs) = (status_queued.clone(), answers.clone());
        std::thread::Builder::new()
            .name("compute-link".into())
            .spawn(move || worker(todo, theirs, &queued, signal))
            .ok()?;
        Some(Link { requests, replies, answers, status_queued, event })
    }

    fn ask(&self, request: Request) {
        // Statuses pile up while the service is slow to answer.
        if request == Request::Status && self.status_queued.swap(true, Ordering::AcqRel) {
            return;
        }
        let _ = self.requests.send(request);
    }

    /// Has the service make `change`, on a connection and a thread of its
    /// own; `false` if the thread could not be started. The answer comes
    /// as [`Reply::Changed`].
    fn change(&self, change: Change) -> bool {
        let Ok(handle) = self.event.0.duplicate(None) else { return false };
        let (signal, answers) = (Event::from_handle(handle), self.answers.clone());
        std::thread::Builder::new()
            .name("compute-change".into())
            .spawn(move || {
                let _ = answers.send(Reply::Changed(change, make(change)));
                let _ = signal.signal();
            })
            .is_ok()
    }

    fn take(&self) -> Vec<Reply> {
        // Cleared first: what is answered meanwhile signals it again.
        let _ = self.event.clear();
        self.replies.try_iter().collect()
    }
}

/// Whether service `name` is registered (a connection to one that is not
/// would wait for it).
pub(crate) fn registered(name: &str) -> bool {
    proto::with_registry(|r| r.list()).ok().and_then(Result::ok).is_some_and(|names| names.iter().any(|n| n == name))
}

/// A connection to the compute service, if it is there.
fn connect() -> Option<compute::Client> {
    if !registered(compute::NAME) {
        return None;
    }
    proto::connect(compute::NAME).ok().map(compute::Client::new)
}

/// Asks the accounts service whether the account Settings runs as is an
/// administrator's: `None` if it gave no answer (it is asked again), and
/// `Some(None)` if it would not say.
pub(crate) fn administrator() -> Option<Option<bool>> {
    if !registered(accounts::NAME) {
        return None;
    }
    let service = accounts::Client::new(proto::connect(accounts::NAME).ok()?);
    service.set_timeout(ASK_NS);
    let me = service.me().ok()?;
    Some(me.ok().map(|account| account.kind == Kind::Administrator))
}

fn worker(todo: Receiver<Request>, replies: Sender<Reply>, status_queued: &AtomicBool, event: Event) {
    let mut service: Option<compute::Client> = None;
    let mut account_asked = false;
    for request in todo {
        if request == Request::Status {
            status_queued.store(false, Ordering::Release);
            if !account_asked && let Some(said) = administrator() {
                account_asked = true;
                if let Some(administrator) = said {
                    let _ = replies.send(Reply::Administrator(administrator));
                }
            }
        }
        if service.is_none() {
            service = connect();
            if let Some(s) = &service {
                s.set_timeout(ASK_NS);
            }
        }
        let answer = service.as_ref().and_then(|s| match request {
            Request::Status => s.status().ok().map(Reply::Status),
            Request::Licence => s.licence().ok().map(Reply::Licence),
        });
        // A connection that did not answer is dropped: the next request
        // makes another.
        if answer.is_none() {
            service = None;
        }
        let _ = replies.send(answer.unwrap_or(Reply::Unavailable));
        let _ = event.signal();
    }
}

/// Makes `change`, waiting for the service's answer as long as it takes
/// (fetching takes minutes).
fn make(change: Change) -> Result<(), String> {
    let Some(service) = connect() else { return Err(NOT_AVAILABLE.into()) };
    let answer = match change {
        // `true`: the person at the computer has read NVIDIA's licence and
        // agrees to it, which is what `Change::Fetch` says. How the
        // fetching goes is read from the service's status.
        Change::Fetch => service.install(true, None),
        Change::Remove => service.remove(),
    };
    match answer {
        Ok(Ok(())) => Ok(()),
        Ok(Err(failure)) => Err(sentence(&failure.to_string())),
        Err(_) => Err(String::from("The compute service stopped answering.")),
    }
}

/// Opens `address` in the Browser.
pub(crate) fn open_in_browser(address: &str) {
    if let Ok(channel) = proto::connect(launcher::NAME) {
        let _ = launcher::Client::new(channel).launch_app("browser".into(), vec![address.into()]);
    }
}

// ---- the page --------------------------------------------------------------

/// What the page asks the person before a change is made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ask {
    /// Whether they have read NVIDIA's licence and agree to it: the driver
    /// is fetched only then.
    Fetch,
    /// Whether the driver is to be removed.
    Remove,
}

impl Ask {
    /// What the page offers while this may be asked.
    fn offer(self) -> Offer {
        match self {
            Ask::Fetch => Offer::Fetch,
            Ask::Remove => Offer::Remove,
        }
    }
}

/// A dialog's two buttons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Choice {
    Cancel,
    Confirm,
}

/// What a dialog came to in a frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Outcome {
    Open,
    Cancelled,
    Confirmed,
}

/// The Graphics cards page.
pub struct GraphicsPage {
    link: Option<Link>,
    /// What the compute service said last (`None` until it answers, and
    /// while it is not there: `unavailable`).
    status: Option<Status>,
    unavailable: bool,
    /// Whether the account is an administrator's (`None` until the accounts
    /// service says).
    administrator: Option<bool>,
    /// Where NVIDIA publishes its licence (`None` until the service says).
    licence: Option<String>,
    /// The change waiting for the service, and why the last one was not
    /// made.
    busy: Option<Change>,
    failed: Option<(Change, String)>,
    /// The question open over the page, and the button of it the keyboard
    /// is on.
    dialog: Option<Ask>,
    choice: Choice,
    /// "Copied" shows on the button that copies the licence's address
    /// until this time.
    copied_until: u64,
    /// When the service is asked again.
    refresh_at: u64,
}

impl GraphicsPage {
    pub fn new() -> GraphicsPage {
        let link = Link::start();
        if let Some(l) = &link {
            l.ask(Request::Status);
        }
        GraphicsPage {
            link,
            status: None,
            unavailable: false,
            administrator: None,
            licence: None,
            busy: None,
            failed: None,
            dialog: None,
            choice: Choice::Cancel,
            copied_until: 0,
            refresh_at: runtime::time::now_ns() + REFRESH_NS,
        }
    }

    /// Signalled when the service has answered.
    pub fn wait_handle(&self) -> Option<abi::RawHandle> {
        self.link.as_ref().map(|l| l.event.raw())
    }

    fn ask(&self, request: Request) {
        if let Some(l) = &self.link {
            l.ask(request);
        }
    }

    /// The driver is being fetched or removed: the page follows it.
    fn changing(&self) -> bool {
        self.busy.is_some() || self.status.as_ref().is_some_and(|s| s.driver == Driver::Fetching)
    }

    /// What the page offers of the driver, once the service has said how
    /// it is.
    fn offer(&self) -> Option<Offer> {
        self.status.as_ref().map(|s| offer(s.driver, self.busy, self.administrator, s.usable))
    }

    /// Takes the service's answers, and asks it again when due; returns
    /// when to look again.
    pub fn poll(&mut self, now: u64) -> u64 {
        if self.link.is_none() {
            return u64::MAX;
        }
        let mut again = false;
        for reply in self.link.as_ref().map(Link::take).unwrap_or_default() {
            match reply {
                Reply::Unavailable => {
                    if !self.unavailable {
                        println!("graphics cards: the compute service is not available");
                    }
                    self.status = None;
                    self.unavailable = true;
                }
                Reply::Status(status) => {
                    if self.status.as_ref().map(|s| s.driver) != Some(status.driver) {
                        let state = match status.driver {
                            Driver::Absent => "not here",
                            Driver::Fetching => "being fetched",
                            Driver::Installed => "here",
                        };
                        println!("graphics cards: NVIDIA's driver {} is {state}", status.release);
                    }
                    if self.failed.as_ref().is_some_and(|(change, _)| settled(*change, status.driver)) {
                        self.failed = None;
                    }
                    self.status = Some(status);
                    self.unavailable = false;
                }
                Reply::Administrator(administrator) => self.administrator = Some(administrator),
                // Without an address there is no licence to show, and so
                // none to agree to.
                Reply::Licence(address) if address.is_empty() => {}
                Reply::Licence(address) => {
                    println!("graphics cards: NVIDIA's licence is at {address}");
                    self.licence = Some(address);
                }
                Reply::Changed(change, result) => {
                    self.busy = None;
                    // What the service has now is asked at once.
                    again = true;
                    let done = match change {
                        Change::Fetch => "fetched",
                        Change::Remove => "removed",
                    };
                    match result {
                        Ok(()) => println!("graphics cards: NVIDIA's driver is {done}"),
                        Err(why) => {
                            println!("graphics cards: NVIDIA's driver was not {done}: {why}");
                            self.failed = Some((change, why));
                        }
                    }
                }
            }
        }
        // A question the page no longer offers the answer to goes: the
        // service is not there, the driver was fetched or removed from
        // elsewhere, or the account turned out not to be an
        // administrator's.
        if let Some(ask) = self.dialog
            && self.offer() != Some(ask.offer())
        {
            self.dialog = None;
        }
        if self.changing() {
            self.refresh_at = self.refresh_at.min(now + BUSY_REFRESH_NS);
        }
        if again || now >= self.refresh_at {
            self.ask(Request::Status);
            self.refresh_at = now + if self.changing() { BUSY_REFRESH_NS } else { REFRESH_NS };
        }
        self.refresh_at
    }

    /// The page is left: a question it was asking goes unanswered.
    pub fn leave(&mut self) {
        self.dialog = None;
    }

    /// Key `code`, pressed on the page: Enter is the button of the
    /// driver's card, which asks before anything is done.
    pub fn key(&mut self, code: u16) {
        if !matches!(code, keys::ENTER | keys::KPENTER) {
            return;
        }
        match self.offer() {
            Some(Offer::Fetch) => self.open(Ask::Fetch),
            Some(Offer::Remove) => self.open(Ask::Remove),
            _ => {}
        }
    }

    /// Opens the dialog that asks `ask`, with the keyboard on Cancel.
    fn open(&mut self, ask: Ask) {
        if self.dialog.is_some() {
            return;
        }
        self.dialog = Some(ask);
        self.choice = Choice::Cancel;
        self.copied_until = 0;
        match ask {
            Ask::Fetch => {
                println!("graphics cards: asking for the agreement to NVIDIA's licence");
                if self.licence.is_none() {
                    self.ask(Request::Licence);
                }
            }
            Ask::Remove => println!("graphics cards: asking whether to remove NVIDIA's driver"),
        }
    }

    /// Has the service make `change`.
    fn begin(&mut self, change: Change) {
        self.failed = None;
        if self.link.as_ref().is_some_and(|l| l.change(change)) {
            self.busy = Some(change);
            // The page follows it from now.
            self.refresh_at = 0;
            match change {
                Change::Fetch => println!("graphics cards: NVIDIA's licence is agreed to: fetching NVIDIA's driver"),
                Change::Remove => println!("graphics cards: removing NVIDIA's driver"),
            }
        } else {
            self.failed = Some((change, NOT_AVAILABLE.into()));
        }
    }

    // ---- drawing -------------------------------------------------------------

    /// Draws the page in `r`; returns the height used.
    pub fn draw(&mut self, ui: &mut Ui, r: Rect) -> i32 {
        let t = ui.theme().clone();
        let mut y = crate::Settings::page_header(
            ui,
            r,
            "Graphics cards",
            "NVIDIA's cards, NVIDIA's driver for them, and the programs that compute on them.",
        );
        let Some(status) = self.status.clone() else {
            if self.unavailable || self.link.is_none() {
                ui.icon(Rect::new(r.x, y, 20, 24), Icon::Warning, 16.0, t.warning);
                let line = Rect::new(r.x + 30, y, r.w - 30, 24);
                ui.label(line, NOT_AVAILABLE, Font::Regular, t.font_size, t.text_dim, Align::Left);
            } else {
                let wait = "Asking the compute service\u{2026}";
                ui.label(Rect::new(r.x, y, r.w, 24), wait, Font::Regular, t.font_size, t.text_dim, Align::Left);
            }
            return y + 40 - r.y;
        };
        y = draw_cards(ui, r, y, &status.cards);
        y = self.draw_driver(ui, r, y, &status) + 14;
        // What went wrong, where other pages say it.
        let failed = self.failed.as_ref().map(|(_, why)| why.as_str());
        for problem in problems(failed, status.vm, &status.problem) {
            ui.icon(Rect::new(r.x, y, 20, 24), Icon::Warning, 16.0, t.warning);
            let used = ui.paragraph(Rect::new(r.x + 30, y + 3, r.w - 30, 48), &problem, t.font_size - 0.5, t.text);
            y += used.max(24) + 12;
        }
        y = draw_vm(ui, r, y + 6, &status) + 20;
        // How to use it.
        ui.icon(Rect::new(r.x, y, 20, 24), Icon::Info, 16.0, t.text_faint);
        let used = ui.paragraph(
            Rect::new(r.x + 30, y + 3, r.w - 30, 44),
            "Programs are run on the card from the Terminal, with \u{201c}gpu run PROGRAM\u{201d}. They are Linux \
             programs, and run in the GPU VM: a virtual machine of their own, with NVIDIA's driver.",
            t.font_size - 1.0,
            t.text_dim,
        );
        y + used.max(24) + 24 - r.y
    }

    /// The driver's card, from `y`: its state, whose it is, and under them
    /// how the fetching goes, the button the state offers, or who may
    /// change it; returns the y below the card.
    fn draw_driver(&mut self, ui: &mut Ui, r: Rect, y: i32, status: &Status) -> i32 {
        let t = ui.theme().clone();
        let offer = offer(status.driver, self.busy, self.administrator, status.usable);
        let title = driver_title(status.driver, offer, &status.release);
        let words = driver_words(status.driver, offer, status.size);
        let tx = r.x + 22 + 48 + 18;
        let tw = r.right() - tx - 22;
        let size = t.font_size - 1.0;
        let words_h = wrapped_height(ui, &words, size, tw);
        let note = if offer == Offer::NothingToDrive { NOTHING_TO_DRIVE } else { ADMINISTRATOR };
        let note_h = wrapped_height(ui, note, size, tw - 28);
        let below = match offer {
            Offer::Fetch | Offer::Remove | Offer::Removing => 36,
            Offer::Progress => 34,
            Offer::Administrator | Offer::NothingToDrive => note_h.max(24),
        };
        let card = Rect::new(r.x, y, r.w, (46 + words_h + 14 + below + 20).max(96));
        ui.card(card);
        let badge = Rect::new(card.x + 22, card.y + 24, 48, 48);
        badge_of(ui, badge, Icon::Download, status.driver == Driver::Installed);
        ui.label(Rect::new(tx, card.y + 18, tw, 24), &title, Font::Bold, t.font_size + 1.0, t.text, Align::Left);
        ui.paragraph(Rect::new(tx, card.y + 46, tw, words_h), &words, size, t.text_dim);
        let by = card.y + 46 + words_h + 14;
        match offer {
            Offer::Fetch => {
                let button = Rect::new(tx, by, 210, 36);
                if ui.button_full(button, Some(Icon::Download), "Fetch from NVIDIA\u{2026}", ButtonKind::Primary) {
                    self.open(Ask::Fetch);
                }
            }
            Offer::Remove => {
                if ui.button_full(Rect::new(tx, by, 130, 36), Some(Icon::Trash), "Remove", ButtonKind::Danger) {
                    self.open(Ask::Remove);
                }
            }
            // It does nothing meanwhile.
            Offer::Removing => {
                ui.button_full(Rect::new(tx, by, 130, 36), None, "Removing\u{2026}", ButtonKind::Secondary);
            }
            Offer::Progress => {
                let (part, how_far) = fetched(status.done, status.size);
                ui.progress(Rect::new(tx, by + 4, tw.min(360), 6), part);
                let line = Rect::new(tx, by + 14, tw, 20);
                ui.label(line, &how_far, Font::Regular, t.small_size, t.text_dim, Align::Left);
            }
            Offer::Administrator | Offer::NothingToDrive => {
                ui.icon(Rect::new(tx, by, 20, 24), Icon::Info, 16.0, t.text_faint);
                ui.paragraph(Rect::new(tx + 28, by + 3, tw - 28, note_h), note, size, t.text_dim);
            }
        }
        card.bottom()
    }

    // ---- the dialogs ---------------------------------------------------------

    /// Draws the question open over the page, if one is, and does what the
    /// person answers.
    pub fn overlay(&mut self, ui: &mut Ui) {
        let Some(ask) = self.dialog else { return };
        let outcome = match ask {
            Ask::Fetch => self.agreement(ui),
            Ask::Remove => self.removal(ui),
        };
        match (outcome, ask) {
            (Outcome::Open, _) => return,
            (Outcome::Cancelled, Ask::Fetch) => println!("graphics cards: NVIDIA's licence was not agreed to"),
            (Outcome::Cancelled, Ask::Remove) => println!("graphics cards: NVIDIA's driver stays"),
            // The person chose "I agree, fetch it": the one way a fetch
            // begins.
            (Outcome::Confirmed, Ask::Fetch) => self.begin(Change::Fetch),
            (Outcome::Confirmed, Ask::Remove) => self.begin(Change::Remove),
        }
        self.dialog = None;
        // The dialog goes: the next frame is drawn without it.
        ui.repaint();
    }

    /// The agreement to NVIDIA's licence: whose the driver is, where
    /// NVIDIA publishes the licence (to read, copy and open), what agreeing
    /// says, and the two buttons. "I agree, fetch it" answers only once the
    /// licence's address is shown.
    fn agreement(&mut self, ui: &mut Ui) -> Outcome {
        let about = agreement_words(self.status.as_ref().map_or(0, |s| s.size));
        let address = self.licence.clone();
        ui.modal(560, 340, |ui, card| {
            let t = ui.theme().clone();
            let now = ui.now();
            let inner = card.inset(24, 20, 24, 20);
            let size = t.font_size - 0.5;
            ui.heading(Rect::new(inner.x, inner.y, inner.w, 26), "Fetch NVIDIA's driver?");
            let mut y = inner.y + 36;
            y += ui.paragraph(Rect::new(inner.x, y, inner.w, 54), &about, size, t.text_dim).max(20) + 12;
            let (shown, colour) = match &address {
                Some(a) => (a.as_str(), t.text),
                None => ("Asking where NVIDIA's licence is\u{2026}", t.text_faint),
            };
            let field = Rect::new(inner.x, y, inner.w, wrapped_height(ui, shown, size, inner.w - 24) + 20);
            ui.canvas.fill_rounded_rect(field, t.radius, t.control);
            ui.canvas.stroke_rounded_rect(field, t.radius, 1.0, t.border);
            ui.paragraph(field.inset(12, 10, 12, 10), shown, size, colour);
            y = field.bottom() + 8;
            if let Some(a) = &address {
                let label = if now < self.copied_until { "Copied" } else { "Copy address" };
                if ui.button_full(Rect::new(inner.x, y, 150, 32), Some(Icon::Copy), label, ButtonKind::Secondary) {
                    ui.set_clipboard(a);
                    self.copied_until = now + COPIED_NS;
                }
                if now < self.copied_until {
                    ui.repaint_at(self.copied_until);
                }
                let open = Rect::new(inner.x + 160, y, 170, 32);
                if web_address(a) && ui.button_full(open, Some(Icon::Globe), "Open in Browser", ButtonKind::Secondary) {
                    open_in_browser(a);
                }
            }
            y += 32 + 14;
            ui.paragraph(Rect::new(inner.x, y, inner.w, 36), AGREEMENT, size, t.text);
            self.buttons(ui, card, "I agree, fetch it", ButtonKind::Primary, address.is_some())
        })
    }

    /// The question before the driver is removed: what removing it stops.
    fn removal(&mut self, ui: &mut Ui) -> Outcome {
        let words = removal_words(self.status.as_ref().map_or(0, |s| s.programs));
        ui.modal(480, 200, |ui, card| {
            let t = ui.theme().clone();
            let inner = card.inset(24, 20, 24, 20);
            ui.heading(Rect::new(inner.x, inner.y, inner.w, 26), "Remove NVIDIA's driver?");
            ui.paragraph(Rect::new(inner.x, inner.y + 36, inner.w, 60), &words, t.font_size - 0.5, t.text_dim);
            self.buttons(ui, card, "Remove", ButtonKind::Danger, true)
        })
    }

    /// A dialog's two buttons along its bottom, Cancel and `confirm` (of
    /// `kind`; `ready`: it answers), and its keys: Tab and the Left and
    /// Right arrows move the keyboard between the two, Enter and Space
    /// press the one it is on, and Esc cancels. The keyboard starts on
    /// Cancel, and a key held down presses nothing: Enter alone agrees to
    /// nothing and removes nothing.
    fn buttons(&mut self, ui: &mut Ui, card: Rect, confirm: &str, kind: ButtonKind, ready: bool) -> Outcome {
        dialog_buttons(ui, &mut self.choice, card, confirm, kind, ready)
    }
}

/// A dialog's two buttons and its keys, as [`GraphicsPage`]'s dialogs
/// have them; `choice` is the button the keyboard is on.
pub(crate) fn dialog_buttons(
    ui: &mut Ui,
    choice: &mut Choice,
    card: Rect,
    confirm: &str,
    kind: ButtonKind,
    ready: bool,
) -> Outcome {
    let t = ui.theme().clone();
    let inner = card.inset(24, 20, 24, 20);
    let by = card.bottom() - 58;
    let confirm_at = Rect::new(inner.right() - 170, by, 170, 36);
    let cancel_at = Rect::new(confirm_at.x - 10 - 100, by, 100, 36);
    let mut pressed = None;
    for k in &ui.input.keys {
        let plain = k.modifiers & (modifiers::CTRL | modifiers::ALT) == 0;
        match k.code {
            keys::ESC => pressed = Some(Choice::Cancel),
            keys::TAB if plain => {
                *choice = if *choice == Choice::Cancel { Choice::Confirm } else { Choice::Cancel };
            }
            keys::LEFT => *choice = Choice::Cancel,
            keys::RIGHT => *choice = Choice::Confirm,
            keys::ENTER | keys::KPENTER | keys::SPACE if !k.repeat => pressed = pressed.or(Some(*choice)),
            _ => {}
        }
    }
    let cancelled = ui.button(cancel_at, "Cancel");
    let kind = if ready { kind } else { ButtonKind::Secondary };
    let confirmed = ui.button_full(confirm_at, None, confirm, kind);
    // The button the keyboard is on.
    let on = if *choice == Choice::Cancel { cancel_at } else { confirm_at };
    ui.canvas.stroke_rounded_rect(on.inflate(3), t.radius + 3.0, 1.5, t.border_strong);
    if cancelled || pressed == Some(Choice::Cancel) {
        Outcome::Cancelled
    } else if ready && (confirmed || pressed == Some(Choice::Confirm)) {
        Outcome::Confirmed
    } else {
        Outcome::Open
    }
}

/// The height `text` takes at `size` wrapped to `w`, as [`Ui::paragraph`]
/// draws it.
pub(crate) fn wrapped_height(ui: &Ui, text: &str, size: f32, w: i32) -> i32 {
    let font = ui.ctx.font(Font::Regular);
    let lines = ui.ctx.text.wrap(font, size, text, w.max(1) as f32).len().max(1);
    (lines as f32 * ui.ctx.text.metrics(font, size).line_height) as i32
}

/// A round badge with `icon`: in the accent's gradient where what it
/// stands for is in use (`on`), grey where it is not.
pub(crate) fn badge_of(ui: &mut Ui, r: Rect, icon: Icon, on: bool) {
    let t = ui.theme().clone();
    let (top, bottom) = if on { (t.accent, t.accent2) } else { (Color::hex(0x6E6E7A), Color::hex(0x45454F)) };
    ui.canvas.fill_rounded_rect_gradient(r, r.w as f32 / 2.0, top, bottom);
    ui.icon(r, icon, r.w as f32 * 0.46, Color::WHITE);
}

/// The cards, each in a card of its own, from `y` (one line where the
/// computer has none); returns the y below them.
fn draw_cards(ui: &mut Ui, r: Rect, mut y: i32, cards: &[CardStatus]) -> i32 {
    let t = ui.theme().clone();
    if cards.is_empty() {
        let none = "This computer has no graphics card of NVIDIA's.";
        ui.label(Rect::new(r.x, y, r.w, 24), none, Font::Regular, t.font_size, t.text_dim, Align::Left);
        return y + 34;
    }
    let size = t.font_size - 1.0;
    let tx = r.x + 14 + 36 + 14;
    let tw = r.right() - tx - 18;
    for card in cards {
        let words = card_words(card);
        let words_h = wrapped_height(ui, &words, size, tw);
        let memory = memory_words(card.used, card.memory);
        let row = Rect::new(r.x, y, r.w, (36 + words_h + if memory.is_some() { 44 } else { 0 } + 14).max(60));
        ui.card(row);
        badge_of(ui, Rect::new(row.x + 14, row.y + 12, 36, 36), Icon::Cube, card.support == Support::Driven);
        let font = ui.ctx.font(Font::Bold);
        let name = ui.ctx.text.ellipsize(font, t.font_size, &capitalised(&card.name), tw as f32);
        ui.label(Rect::new(tx, row.y + 10, tw, 22), &name, Font::Bold, t.font_size, t.text, Align::Left);
        ui.paragraph(Rect::new(tx, row.y + 36, tw, words_h), &words, size, t.text_dim);
        if let Some(memory) = memory {
            let my = row.y + 36 + words_h + 6;
            ui.label(Rect::new(tx, my, tw, 20), &memory, Font::Regular, size, t.text_dim, Align::Left);
            ui.progress(Rect::new(tx, my + 26, tw.min(360), 6), fraction(card.used, card.memory));
        }
        y = row.bottom() + 8;
    }
    y + 12
}

/// The GPU VM's card, from `y`: whether it runs, and why where it does
/// not; returns the y below it.
fn draw_vm(ui: &mut Ui, r: Rect, y: i32, status: &Status) -> i32 {
    let t = ui.theme().clone();
    let words = vm_words(status.vm, status.programs, &status.problem);
    let tx = r.x + 22 + 40;
    let tw = r.right() - tx - 22;
    let words_h = wrapped_height(ui, &words, t.small_size, tw);
    let card = Rect::new(r.x, y, r.w, (38 + words_h + 18).max(74));
    ui.card(card);
    let (icon, colour) = if problem_is_the_vm(status.vm) { (Icon::Warning, t.warning) } else { (Icon::Cpu, t.accent) };
    ui.icon(Rect::new(r.x + 22, card.y + 14, 28, 44), icon, 22.0, colour);
    ui.label(Rect::new(tx, card.y + 14, tw, 22), "GPU VM", Font::Bold, t.font_size, t.text, Align::Left);
    ui.paragraph(Rect::new(tx, card.y + 38, tw, words_h), &words, t.small_size, t.text_dim);
    card.bottom()
}
