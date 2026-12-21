// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The agent protocols: how the voice agent that lives in Veda reaches
//! applications, and how the desktop and Settings reach the agent.
//!
//! * [`agentapp`]: served by an **application** on a channel it hands the
//!   agent ([`agent::Client::register_app`]). The app describes what it
//!   can do ([`AppAgentInfo`]: actions with typed parameters and a
//!   [`Risk`]), reports what it shows ([`agentapp::Client::state`], JSON)
//!   and runs actions with JSON arguments. Applications built on `ui` get
//!   this by implementing three methods of `ui::App`.
//! * [`agent`] (service `"agent"`): the **agent service**. Every program may
//!   ask for its status and register itself; the desktop shell (and only
//!   the shell, as the registry identifies it) attaches the agent's user
//!   interface — status events, live voice levels for the animation and
//!   approval requests it decides on — and Settings (only Settings)
//!   configures the agent: its name, the language model it thinks with,
//!   the user's keys for the language model services, and the memory the
//!   agent keeps about the user.
//!
//! Approvals are enforced by the agent service, not by the language model:
//! an action with a risk above [`Risk::Routine`] does not run until the
//! user allows it in the shell's interface.
//!
//! **The conversation, for the screen.** The interface also hears the
//! conversation as it goes ([`AgentEvent::Said`]: what the user and the
//! agent say, in words) and what the agent does about it
//! ([`AgentEvent::Step`]: each function call, in plain words, from when it
//! starts to how it ends). Agentic Mode (`proto::shell::Mode`) is made of
//! these: its thread shows them, and the user may answer in writing
//! ([`agent::Client::say`]), stop the agent ([`agent::Client::interrupt`])
//! and choose whether it answers aloud ([`agent::Client::set_voice`]).
//! Lines and steps are numbered from the clock as the agent starts, so that
//! an interface that outlives an agent (or the other way round) can tell
//! what it has shown from what is new.
//!
//! An action also says whether it is for the user to see
//! ([`Presentation`]): the agent starts an application that is not open
//! in the background for one that is not, and brings it to the front for
//! one that is.

use alloc::string::String;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU32, Ordering};

use ipc::{Decode, DecodeError, Decoder, Encode, Encoder, enumeration, message, protocol, union};
use runtime::object::{Channel, Vmo};

enumeration! {
    /// How much an action can affect the user, which decides whether the
    /// agent asks first.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
    pub enum Risk {
        /// Reading, or a routine action that is easy to undo (open, play,
        /// scroll, create): done without asking.
        Routine = 1,
        /// Changes or sends something that matters (overwrite a file, join a
        /// network, run a command): asks unless the user said to always
        /// allow it.
        Sensitive = 2,
        /// Deletes data, discards work or affects the whole system (delete
        /// files, end a task, shut down): always asks.
        Destructive = 3,
    }
}

message! {
    /// One parameter of an action (a JSON-schema property for the language
    /// model).
    #[derive(Debug, Clone, PartialEq)]
    pub struct ParamSpec {
        pub name: String,
        /// `"string"`, `"integer"`, `"number"` or `"boolean"`.
        pub kind: String,
        pub description: String,
        pub required: bool,
        /// Allowed values (empty: any).
        pub choices: Vec<String>,
    }
}

enumeration! {
    /// Whether an action is for the user to see, which decides whether the
    /// application comes to the front for it or may work in the
    /// background.
    ///
    /// An application that is not open when the agent needs it starts in
    /// the background: its windows are headless (see `proto::display`),
    /// and the user can watch it in the agent's window. An application
    /// open on the screen does its work there, as it always does.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Presentation {
        /// The action does its work whether or not anyone watches (it
        /// writes, edits, converts, computes, searches, runs a command,
        /// changes a setting, finds its way to what the application then
        /// describes): it may run in the background. The agent still shows
        /// the application when the user asks to see it.
        Background = 1,
        /// The action exists to put something in front of the user (it
        /// shows a picture or a page, plays a song or a video, goes full
        /// screen, starts a game): the application comes to the front for
        /// it, out of the background if it was there.
        Foreground = 2,
    }
}

/// Something an application can do for the agent.
///
/// It travels as it did before actions said where they run: its
/// [`Presentation`], and whether it [previews](ActionSpec::previews),
/// follow the actions of the [`AppAgentInfo`] it is part of (see there),
/// so that applications and agents of either age understand each other.
#[derive(Debug, Clone, PartialEq)]
pub struct ActionSpec {
    /// A short identifier (`"open_file"`).
    pub name: String,
    /// What it does, for the language model.
    pub description: String,
    pub params: Vec<ParamSpec>,
    pub risk: Risk,
    /// Whether it is for the user to see.
    pub presentation: Presentation,
    /// What a call of it would do depends on its arguments (a command
    /// line), and the application can say it beforehand
    /// ([`agentapp::Client::preview`]): the agent asks before each call,
    /// and the user's consent is asked in those words.
    pub previews: bool,
}

impl Encode for ActionSpec {
    fn encode(self, e: &mut Encoder) {
        self.name.encode(e);
        self.description.encode(e);
        self.params.encode(e);
        self.risk.encode(e);
    }
}

impl Decode for ActionSpec {
    /// Its presentation is [`AppAgentInfo`]'s to give: until then, the
    /// background.
    fn decode(d: &mut Decoder) -> Result<ActionSpec, DecodeError> {
        Ok(ActionSpec {
            name: String::decode(d)?,
            description: String::decode(d)?,
            params: Vec::<ParamSpec>::decode(d)?,
            risk: Risk::decode(d)?,
            presentation: Presentation::Background,
            previews: false,
        })
    }
}

/// What an application offers the agent.
///
/// It is the whole of `agentapp::describe`'s answer, so it can grow at its
/// end: after the fields it had first come its actions' presentations, one
/// each, in order, then whether each previews. An application that does
/// not send them (built before actions said where they run, or what a
/// call would do) has its actions run in the background, asked about as
/// their risk alone says, and an agent that does not read them reads the
/// rest as before.
#[derive(Debug, Clone, PartialEq)]
pub struct AppAgentInfo {
    /// What the app is for, in a sentence.
    pub summary: String,
    pub actions: Vec<ActionSpec>,
    /// The app can describe what it shows ([`agentapp::Client::state`]).
    pub has_state: bool,
}

impl Encode for AppAgentInfo {
    fn encode(self, e: &mut Encoder) {
        let presentations: Vec<Presentation> = self.actions.iter().map(|a| a.presentation).collect();
        let previews: Vec<bool> = self.actions.iter().map(|a| a.previews).collect();
        self.summary.encode(e);
        self.actions.encode(e);
        self.has_state.encode(e);
        presentations.encode(e);
        previews.encode(e);
    }
}

impl Decode for AppAgentInfo {
    fn decode(d: &mut Decoder) -> Result<AppAgentInfo, DecodeError> {
        let summary = String::decode(d)?;
        let mut actions = Vec::<ActionSpec>::decode(d)?;
        let has_state = bool::decode(d)?;
        // An older application's answer ends here.
        if d.remaining() > 0 {
            let presentations = Vec::<Presentation>::decode(d)?;
            for (a, p) in actions.iter_mut().zip(presentations) {
                a.presentation = p;
            }
        }
        // And that of one built before actions said what a call would do.
        if d.remaining() > 0 {
            let previews = Vec::<bool>::decode(d)?;
            for (a, p) in actions.iter_mut().zip(previews) {
                a.previews = p;
            }
        }
        Ok(AppAgentInfo { summary, actions, has_state })
    }
}

message! {
    /// The outcome of an action.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct ActionResult {
        pub ok: bool,
        /// A JSON value when `ok`, otherwise a short explanation.
        pub result: String,
    }
}

message! {
    /// What a call of an action would do, as its application reads it
    /// before it runs: the words the user's consent is asked in.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Preview {
        /// What will happen, in plain words ("Publish v0.1.0 to
        /// example.org/project"); empty: what the action says it does.
        pub title: String,
        /// Exactly what would run or be sent, shown as it is (a command
        /// line); empty: nothing of the kind.
        pub shown: String,
        /// It reaches beyond this computer: it sends something to another
        /// one, or changes something there. The user is asked every time.
        pub beyond: bool,
        /// How much this call can affect the user. It counts where it is
        /// more than the action's own risk, never where it is less.
        pub risk: Risk,
        /// Where the call builds and which programs it starts, as
        /// absolute paths, when that is all that makes it risky: the
        /// Terminal says so of a command line that only compiles and runs
        /// programs given by their path. The user is not asked about such
        /// work in a folder they trust. Empty: nothing of the kind.
        pub work: Vec<String>,
        /// Why the application would not do it (a command line that is
        /// too long, another one that still runs): the user is not asked,
        /// and this is what came of the call. Empty: it would.
        pub refused: String,
    }
}

protocol! {
    /// Served by applications on the channel they registered with the agent.
    pub mod agentapp = "agentapp" {
        1 => fn describe() -> AppAgentInfo;
        /// What the app shows right now, as a JSON value.
        2 => fn state() -> String;
        /// Runs an action with a JSON object of arguments.
        3 => fn invoke(action: String, args: String) -> ActionResult;
        /// What a call of an action that [previews](ActionSpec::previews)
        /// would do with these arguments. Nothing runs.
        4 => fn preview(action: String, args: String) -> Preview;
    }
}

enumeration! {
    /// What the agent is doing.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum AgentState {
        /// Switched off, or not set up: it is to ask a service's model,
        /// and has no key for that service.
        Off = 0,
        /// Not in a conversation; listening for its name if enabled.
        Asleep = 1,
        /// Starting a conversation.
        Waking = 2,
        /// In a conversation; the user's turn.
        Listening = 3,
        /// Working out an answer or running actions.
        Thinking = 4,
        Speaking = 5,
        /// Something is wrong (the model, the network, a key); see
        /// `detail`.
        Error = 6,
    }
}

message! {
    /// The agent's state for the user interface.
    #[derive(Debug, Clone, PartialEq)]
    pub struct AgentStatus {
        pub state: AgentState,
        /// What the agent is called.
        pub name: String,
        /// The agent does not hear the microphone.
        pub muted: bool,
        /// The agent has what it needs to ask its language model:
        /// nothing for one on this computer, the user's key for a
        /// service's.
        pub configured: bool,
        /// Why the agent is off or failing, in plain words.
        pub detail: String,
        /// Waiting approvals.
        pub pending: u32,
        /// The agent answers aloud ([`agent::Client::set_voice`]).
        pub voice: bool,
        /// Speech is not on this computer (documentation/MODELS.md):
        /// the agent answers what is written to it, in writing, and
        /// neither listens nor speaks. The microphone and the voice are
        /// not offered then.
        pub written: bool,
        /// That model is being loaded and is reading the agent's
        /// instructions ahead of the conversation, which on the
        /// processors takes a while: what is written meanwhile is
        /// answered when it has.
        pub preparing: bool,
    }
}

message! {
    /// The agent wants to do something that needs the user's consent.
    #[derive(Debug, Clone, PartialEq)]
    pub struct ApprovalRequest {
        pub id: u64,
        /// Who acts ("Files", "System", the app's name).
        pub app: String,
        /// What will happen, in plain words ("Delete “report.txt”").
        pub action: String,
        /// More detail ("It cannot be restored.").
        pub detail: String,
        pub risk: Risk,
        /// The user may allow this kind of action for good.
        pub allow_always: bool,
        /// Exactly what would run or be sent (a command line), for the
        /// card to show as it is; empty: nothing of the kind.
        pub shown: String,
        /// It reaches beyond this computer.
        pub beyond: bool,
    }
}

enumeration! {
    /// Who said a line of the conversation.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Speaker {
        User = 1,
        Agent = 2,
    }
}

message! {
    /// Something said in the conversation, in words: the user's as speech
    /// recognition heard them (or as they typed them), the agent's as it
    /// speaks them. A line is told as it is being said: again under the
    /// same number as words come, and a last time when it is whole.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Line {
        /// Its number: later lines and steps have greater ones.
        pub id: u64,
        pub speaker: Speaker,
        /// The words so far. A line told again with none is taken away:
        /// nothing came of what began to be said.
        pub text: String,
        /// The user typed it rather than said it.
        pub typed: bool,
        /// More of it is to come, under the same number.
        pub more: bool,
        /// It was cut off where it ends: the user talked over the agent,
        /// or stopped it.
        pub cut: bool,
    }
}

enumeration! {
    /// How far a [`Step`] has come.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum StepState {
        /// Being done.
        Running = 1,
        Done = 2,
        /// It did not work: the step's detail says why.
        Failed = 3,
        /// Held until the user allows it (an [`ApprovalRequest`] asks).
        Waiting = 4,
        /// The user did not allow it.
        Declined = 5,
        /// Dropped before it was done: the user moved on or stopped the
        /// agent, or nobody answered its request in time.
        Cancelled = 6,
    }
}

impl StepState {
    /// Whether the step is over, however it ended.
    pub fn settled(self) -> bool {
        !matches!(self, StepState::Running | StepState::Waiting)
    }
}

union! {
    /// What came of a step, for the interface to show under it once it is
    /// done: most steps show nothing but themselves.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum Shown {
        1 => Nothing {},
        /// A few words of its own: a sum and what it comes to ("80 × 15% =
        /// 12"), what was remembered, with a note under them ("Kept on
        /// this computer"). An application's words are the application's:
        /// the interface shows them beside its name.
        2 => Words { text: String, note: String },
        /// The desktop's picture is now the one called `name`: the
        /// interface shows it among the pictures it has itself.
        3 => Wallpaper { name: String },
    }
}

/// The parts of the system that do a step where no application does
/// ([`Step::part`]), which the interface names and gives a tile.
pub mod part {
    pub const SETTINGS: &str = "settings";
    pub const FILES: &str = "files";
    pub const TIMER: &str = "timer";
    pub const MEMORY: &str = "memory";
}

message! {
    /// One thing the agent does for the user (a function it calls), as the
    /// interface shows it. It is told when it starts and again whenever its
    /// state changes, under the same number.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Step {
        /// Its number: later lines and steps have greater ones.
        pub id: u64,
        /// What it does, in a few plain words ("Write word_count.rs").
        pub title: String,
        /// What it acts on ("~/Documents/word_count.rs"), or why it failed.
        pub detail: String,
        /// The application it works in (its id), or empty for the system's
        /// own.
        pub app: String,
        pub state: StepState,
        /// The part of the system that does it ([`part`]), where no
        /// application does and one is worth naming; else empty.
        pub part: String,
        /// What came of it, once it is done.
        pub shown: Shown,
    }
}

message! {
    /// A timer or reminder the agent keeps, as the interface shows it.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct TimerInfo {
        pub id: u64,
        /// What it is for ("Stretch").
        pub label: String,
        /// When it is due, in seconds of the clock timers are kept by
        /// (`runtime::time::unix_time_ns`).
        pub due: u64,
    }
}

union! {
    /// News for the agent's user interface (one-way, on [`UiLink::events`]).
    #[derive(Debug, Clone, PartialEq)]
    pub enum AgentEvent {
        1 => Status { status: AgentStatus },
        2 => Approval { request: ApprovalRequest },
        /// The request was decided (here or elsewhere), cancelled or
        /// expired: stop showing it.
        3 => ApprovalDone { id: u64 },
        /// Something was said. A line the interface has (by its number) is
        /// told again as the interface attaches: the conversation so far.
        4 => Said { line: Line },
        /// The agent started doing something, or a step it told of before
        /// (by its number) came further.
        5 => Step { step: Step },
        /// The timers and reminders that are still to come due, soonest
        /// first: told as one is set, cancelled or comes due, and as the
        /// interface attaches.
        6 => Timers { timers: Vec<TimerInfo> },
        /// The agent heard its name and a conversation begins: on the
        /// desktop the interface shows itself, as it would had the user
        /// opened it.
        7 => Called {},
    }
}

/// Event ordinal of [`AgentEvent`]s.
pub const AGENT_EVENT: u32 = 1;

/// The longest line the user types to the agent ([`agent::Client::say`]),
/// in bytes: a long paragraph, and well within a message.
pub const SAY_MAX: usize = 4000;

message! {
    /// What the shell gets when it attaches the agent's interface.
    #[derive(Debug)]
    pub struct UiLink {
        /// [`AgentEvent`]s.
        pub events: Channel,
        /// A page of [`Live`] values, updated many times a second.
        pub live: Vmo,
    }
}

/// Live values in a shared page: voice levels for the animation. The agent
/// writes, the shell reads (`f32` levels stored as bits).
#[repr(C)]
pub struct Live {
    /// Incremented on every update.
    pub seq: AtomicU32,
    /// Loudness of the agent's voice playing right now (0..=1).
    pub output_level: AtomicU32,
    /// Loudness of the microphone (0..=1).
    pub input_level: AtomicU32,
    /// [`AgentState`] as a number.
    pub state: AtomicU32,
}

impl Live {
    pub fn levels(&self) -> (f32, f32) {
        (
            f32::from_bits(self.output_level.load(Ordering::Relaxed)),
            f32::from_bits(self.input_level.load(Ordering::Relaxed)),
        )
    }

    pub fn set_levels(&self, output: f32, input: f32) {
        self.output_level.store(output.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
        self.input_level.store(input.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
        self.seq.fetch_add(1, Ordering::Release);
    }
}

message! {
    /// The agent's settings (an OS setting, changed in Settings).
    #[derive(Debug, Clone, PartialEq)]
    pub struct AgentConfig {
        pub enabled: bool,
        /// What the agent is called (and answers to).
        pub name: String,
        /// Who has the language model the agent thinks with, and which
        /// model of theirs: this computer (`"local"`, with `"auto"` for
        /// whichever model is ready, or a model's id), or a service
        /// ([`ThinkService::id`], with one of its models).
        pub think_provider: String,
        pub think_model: String,
        /// Listen for its name while asleep.
        pub listen_for_name: bool,
        /// End a conversation after this many seconds of silence.
        pub idle_timeout_s: u32,
    }
}

message! {
    /// Something the agent remembers about the user.
    #[derive(Debug, Clone, PartialEq, Eq, Default)]
    pub struct MemoryItem {
        pub id: u64,
        pub text: String,
        /// `"identity"`, `"person"`, `"preference"`, `"instruction"`,
        /// `"plan"` or `"fact"`.
        pub category: String,
        /// What it is about, in lower case, or nothing.
        pub subject: String,
        /// Where it came from: `"told"` (the agent kept it from what the
        /// user said), `"asked"` (the user asked for it to be remembered)
        /// or `"added"` (the user added or changed it in Settings).
        pub source: String,
        /// The user's words it came from, or nothing.
        pub said: String,
        /// When it was learned and last changed (Unix seconds).
        pub created: u64,
        pub updated: u64,
        /// Its last day ("YYYY-MM-DD"), or nothing.
        pub expires: String,
        /// Always in the agent's mind, and never given way.
        pub pinned: bool,
        /// Used only when a conversation is about it.
        pub sensitive: bool,
        /// What it said before its last change, or nothing.
        pub was: String,
    }
}

message! {
    /// An application the user opens, as the agent counts it.
    #[derive(Debug, Clone, PartialEq, Eq, Default)]
    pub struct HabitItem {
        pub app: String,
        pub count: u32,
        /// Openings by hour of the day (local time), 24 of them.
        pub hours: Vec<u16>,
    }
}

message! {
    /// Everything the agent remembers, and the user's settings for it.
    #[derive(Debug, Clone, PartialEq, Eq, Default)]
    pub struct MemoryOverview {
        /// The memories asked for, the latest first: as many as fit in one
        /// message (see [`agent::Client::memories`]).
        pub items: Vec<MemoryItem>,
        /// How many memories there are in all.
        pub total: u32,
        /// The agent keeps new memories.
        pub learn: bool,
        /// The agent uses what it remembers.
        pub recall: bool,
        /// The agent notes which applications the user opens.
        pub habits: bool,
        /// The applications the user opens most, the most opened first.
        pub apps: Vec<HabitItem>,
        /// The turns of recent conversations kept.
        pub turns: u32,
    }
}

message! {
    /// The user's edit of a memory in Settings.
    #[derive(Debug, Clone, PartialEq, Eq, Default)]
    pub struct MemoryEdit {
        /// The memory, or 0 for a new one.
        pub id: u64,
        pub text: String,
        /// As [`MemoryItem::category`].
        pub category: String,
        /// Its last day ("YYYY-MM-DD"), or nothing.
        pub expires: String,
        pub pinned: bool,
    }
}

message! {
    /// A language model to choose from.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct ModelChoice {
        pub id: String,
        pub name: String,
        /// The service whose model it is ([`ThinkService::id`]).
        pub provider: String,
        /// A short description, if there is one.
        pub detail: String,
    }
}

message! {
    /// A language model service the agent may think with, beside a model
    /// on this computer: asked directly, with the user's own key for it.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct ThinkService {
        /// What [`AgentConfig::think_provider`] calls it (`"anthropic"`,
        /// `"openai"`).
        pub id: String,
        /// What people call it ("Anthropic").
        pub name: String,
        /// The model of it that is asked until the user chooses another.
        pub model: String,
        /// A key for it is stored.
        pub has_key: bool,
        /// The last characters of that key ("…a652"), never the key itself.
        pub key_hint: String,
    }
}

message! {
    /// An action the user allowed for good ("always allow").
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Permission {
        /// `app.action`.
        pub key: String,
        /// How it reads ("Files: rename files").
        pub label: String,
    }
}

enumeration! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum AgentError {
        /// This program may not do that (the interface calls are for the
        /// shell, the configuration calls for Settings).
        Denied = 1,
        NotFound = 2,
        /// An invalid setting.
        BadConfig = 3,
        /// The language model service asked could not be reached.
        Network = 4,
        /// No key for it is set.
        NoKey = 5,
        /// It refused the key.
        BadKey = 6,
        Busy = 7,
        /// What was to be remembered holds a secret (a password, a card
        /// number...), which the agent never keeps.
        Secret = 8,
        /// The memory holds as many memories as it can, all of them pinned:
        /// one has to be forgotten or unpinned first.
        Full = 9,
    }
}

impl core::fmt::Display for AgentError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            AgentError::Denied => "not allowed",
            AgentError::NotFound => "not found",
            AgentError::BadConfig => "invalid setting",
            AgentError::Network => "the service could not be reached",
            AgentError::NoKey => "no API key is set for the service",
            AgentError::BadKey => "the service did not accept the API key",
            AgentError::Busy => "the agent is busy",
            AgentError::Secret => "it holds a secret, which the agent never remembers",
            AgentError::Full => "the memory is full of pinned memories",
        })
    }
}

protocol! {
    /// The agent service.
    pub mod agent = "agent" {
        /// The agent's state.
        1 => fn status() -> AgentStatus;
        /// An application offers its abilities: `app` is the agent's end of
        /// a channel on which the application serves [`agentapp`].
        2 => fn register_app(app: Channel) -> Result<(), AgentError>;

        /// The shell attaches the agent's interface.
        10 => fn attach_ui() -> Result<UiLink, AgentError>;
        /// The user's answer to an approval request.
        11 => fn decide(id: u64, allow: bool, always: bool) -> Result<(), AgentError>;
        /// Starts a conversation (tray click, shortcut).
        12 => fn wake() -> Result<(), AgentError>;
        /// Ends the conversation.
        13 => fn sleep() -> Result<(), AgentError>;
        /// Whether the agent's window is open (where approvals appear).
        14 => fn set_window_open(open: bool) -> Result<(), AgentError>;
        /// Stops (or resumes) listening to the microphone.
        15 => fn set_muted(muted: bool) -> Result<(), AgentError>;
        /// The user's turn, typed: the agent takes `text` (a line of at most
        /// [`SAY_MAX`] bytes, `BadConfig` for more or for none) as it takes
        /// what it hears, waking for it if it sleeps, and stops speaking if
        /// it was.
        16 => fn say(text: String) -> Result<(), AgentError>;
        /// Stops the agent in what it says and does: its voice at once, and
        /// the calls it has not started. What it had started runs to its
        /// end, as when the user talks over it. The conversation goes on.
        17 => fn interrupt() -> Result<(), AgentError>;
        /// Whether the agent answers aloud. Without its voice it answers in
        /// writing alone ([`AgentEvent::Said`]); it still listens.
        18 => fn set_voice(on: bool) -> Result<(), AgentError>;
        /// The mode the shell shows (`proto::shell`), which the agent's
        /// instructions follow: in Agentic Mode its words and what it does
        /// are on the screen, and the conversation is one thread.
        19 => fn set_mode(mode: crate::shell::Mode) -> Result<(), AgentError>;

        /// Settings: the configuration.
        20 => fn config() -> Result<AgentConfig, AgentError>;
        21 => fn set_config(config: AgentConfig) -> Result<(), AgentError>;
        /// What the agent remembers about the user, and the settings for it:
        /// the memories with ids below `before` (0: from the latest), the
        /// latest first, as many as fit in one message. The next ones are
        /// below the last id given, until none come.
        26 => fn memories(before: u64) -> Result<MemoryOverview, AgentError>;
        27 => fn forget(id: u64) -> Result<(), AgentError>;
        /// Forgets every memory, the habits and the recent conversation.
        28 => fn forget_all() -> Result<(), AgentError>;
        /// Actions the user always allows.
        29 => fn permissions() -> Result<Vec<Permission>, AgentError>;
        30 => fn revoke(key: String) -> Result<(), AgentError>;
        /// Adds a memory (`id` 0) or changes one, as the user wrote it;
        /// returns its id. `Secret` if it holds a secret, `BadConfig` if it
        /// is empty, its category unknown or its date past, `Full` if every
        /// memory kept is pinned.
        31 => fn edit_memory(edit: MemoryEdit) -> Result<u64, AgentError>;
        /// Whether the agent learns, uses what it remembers, and notes
        /// habits.
        32 => fn set_memory_settings(learn: bool, recall: bool, habits: bool) -> Result<(), AgentError>;
        33 => fn forget_habits() -> Result<(), AgentError>;
        /// Forgets the recent conversation.
        34 => fn forget_conversation() -> Result<(), AgentError>;
        /// Settings: the language model services the agent may think with,
        /// and whether a key is stored for each.
        35 => fn services() -> Result<Vec<ThinkService>, AgentError>;
        /// Stores the user's key for a service (an empty key removes it).
        /// `NotFound` for a service there is none of, `BadConfig` for what
        /// is no key.
        36 => fn set_service_key(service: String, key: String) -> Result<(), AgentError>;
        /// The models of a service that the stored key may use (asks the
        /// service): `NoKey` without one, `BadKey` if the service does not
        /// accept it.
        37 => fn service_models(service: String) -> Result<Vec<ModelChoice>, AgentError>;
        /// Settings: the folders the user trusts, as paths. The agent
        /// compiles there, and runs the programs that are there, without
        /// asking.
        38 => fn trusted() -> Result<Vec<String>, AgentError>;
        /// Trusts a folder in the user's home (`~/…`, absolute, or
        /// relative to the home folder) and returns its path as kept.
        /// `NotFound` if there is no such folder, `BadConfig` for the home
        /// folder itself or a place outside it, `Full` with as many
        /// trusted as are kept.
        39 => fn trust(folder: String) -> Result<String, AgentError>;
        /// No longer trusts the folder at this path.
        40 => fn distrust(folder: String) -> Result<(), AgentError>;
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec;
    use alloc::vec::Vec;

    use ipc::{Decode, Decoder, Encode, Encoder};

    use super::*;

    fn roundtrip<T: Encode + Decode>(v: T) -> T {
        let mut e = Encoder::new();
        v.encode(&mut e);
        let mut d = Decoder::new(&e.bytes, Vec::new());
        let out = T::decode(&mut d).unwrap();
        d.finish().unwrap();
        out
    }

    #[test]
    fn memory_travels_whole() {
        let item = MemoryItem {
            id: 7,
            text: "Likes green tea".into(),
            category: "preference".into(),
            subject: "tea".into(),
            source: "asked".into(),
            said: "remember that I like green tea".into(),
            created: 5,
            updated: 6,
            expires: "2027-01-01".into(),
            pinned: true,
            sensitive: false,
            was: "Likes tea".into(),
        };
        let habit = HabitItem { app: "music".into(), count: 3, hours: vec![0; 24] };
        let overview = MemoryOverview {
            items: vec![item],
            total: 1,
            learn: true,
            recall: false,
            habits: true,
            apps: vec![habit],
            turns: 12,
        };
        assert_eq!(roundtrip(overview.clone()), overview);
        let edit = MemoryEdit {
            id: 0,
            text: "Prefers metric units".into(),
            category: "instruction".into(),
            expires: String::new(),
            pinned: true,
        };
        assert_eq!(roundtrip(edit.clone()), edit);
        assert_eq!(roundtrip(AgentError::Secret), AgentError::Secret);
        assert!(alloc::format!("{}", AgentError::Secret).contains("secret"));
        assert_eq!(roundtrip(AgentError::Full), AgentError::Full);
        assert!(alloc::format!("{}", AgentError::Full).contains("full"));
    }

    #[test]
    fn an_action_says_whether_it_is_for_the_user_to_see() {
        let action = |name: &str, presentation| ActionSpec {
            name: name.into(),
            description: "Shows a picture".into(),
            params: vec![ParamSpec {
                name: "path".into(),
                kind: "string".into(),
                description: "The picture".into(),
                required: true,
                choices: vec![],
            }],
            risk: Risk::Routine,
            presentation,
            previews: presentation == Presentation::Background,
        };
        let info = AppAgentInfo {
            summary: "Photos.".into(),
            actions: vec![action("show_picture", Presentation::Foreground), action("rotate", Presentation::Background)],
            has_state: true,
        };
        assert_eq!(roundtrip(info.clone()), info);
        // What an application built before actions said these things
        // sends ends earlier: its actions run in the background, and none
        // previews.
        let mut e = Encoder::new();
        info.summary.clone().encode(&mut e);
        info.actions.clone().encode(&mut e);
        info.has_state.encode(&mut e);
        let old = AppAgentInfo::decode(&mut Decoder::new(&e.bytes, Vec::new())).unwrap();
        assert!(old.actions.iter().all(|a| a.presentation == Presentation::Background && !a.previews));
        let preview = Preview {
            title: "Publish v0.1.0 to example.org/project".into(),
            shown: "git push origin v0.1.0".into(),
            beyond: true,
            risk: Risk::Sensitive,
            work: vec!["/home/user/Projects/wc".into(), "/home/user/Projects/wc/wc-test".into()],
            refused: "another command still runs".into(),
        };
        assert_eq!(roundtrip(preview.clone()), preview);
        // Values that are neither are refused, as any unknown tag.
        let mut e = Encoder::new();
        3u32.encode(&mut e);
        assert!(Presentation::decode(&mut Decoder::new(&e.bytes, Vec::new())).is_err());
    }

    #[test]
    fn the_conversation_travels_as_lines_and_steps() {
        let line = Line {
            id: 7,
            speaker: Speaker::User,
            text: "Play some music".into(),
            typed: true,
            more: false,
            cut: false,
        };
        assert_eq!(roundtrip(AgentEvent::Said { line: line.clone() }), AgentEvent::Said { line });
        let growing =
            Line { id: 8, speaker: Speaker::Agent, text: "Playing".into(), typed: false, more: true, cut: false };
        assert_eq!(roundtrip(AgentEvent::Said { line: growing.clone() }), AgentEvent::Said { line: growing });
        let cut =
            Line { id: 8, speaker: Speaker::Agent, text: "Playing Neon".into(), typed: false, more: false, cut: true };
        assert_eq!(roundtrip(AgentEvent::Said { line: cut.clone() }), AgentEvent::Said { line: cut });
        for state in [
            StepState::Running,
            StepState::Done,
            StepState::Failed,
            StepState::Waiting,
            StepState::Declined,
            StepState::Cancelled,
        ] {
            let step = Step {
                part: part::MEMORY.into(),
                shown: Shown::Words { text: "I ship on Saturdays".into(), note: "Kept on this computer".into() },
                id: 8,
                title: "Write word_count.rs".into(),
                detail: "~/Documents/word_count.rs".into(),
                app: "editor".into(),
                state,
            };
            assert_eq!(roundtrip(AgentEvent::Step { step: step.clone() }), AgentEvent::Step { step });
            // Only a step that is being done, or held for the user, is not over.
            assert_eq!(state.settled(), !matches!(state, StepState::Running | StepState::Waiting));
        }
        for shown in [Shown::Nothing {}, Shown::Wallpaper { name: "Dunes".into() }] {
            assert_eq!(roundtrip(shown.clone()), shown);
        }
        let timers = alloc::vec![TimerInfo { id: 2, label: "Stretch".into(), due: 1_800_000_000 }];
        assert_eq!(roundtrip(AgentEvent::Timers { timers: timers.clone() }), AgentEvent::Timers { timers });
        assert_eq!(roundtrip(AgentEvent::Called {}), AgentEvent::Called {});
        assert_eq!(roundtrip(crate::shell::Mode::Agentic), crate::shell::Mode::Agentic);
    }

    ipc::message! {
        /// An action as applications and agents knew it before actions
        /// said where they run.
        #[derive(Debug, Clone, PartialEq)]
        struct OldAction { name: String, description: String, params: Vec<ParamSpec>, risk: Risk }
    }

    ipc::message! {
        #[derive(Debug, Clone, PartialEq)]
        struct OldInfo { summary: String, actions: Vec<OldAction>, has_state: bool }
    }

    #[test]
    fn applications_and_agents_of_either_age_understand_each_other() {
        let old = OldInfo {
            summary: "Notes.".into(),
            actions: vec![OldAction {
                name: "add_line".into(),
                description: "Adds a line".into(),
                params: vec![],
                risk: Risk::Sensitive,
            }],
            has_state: true,
        };
        // An older application's description: its actions run in the
        // background.
        let mut e = Encoder::new();
        old.clone().encode(&mut e);
        let mut d = Decoder::new(&e.bytes, Vec::new());
        let info = AppAgentInfo::decode(&mut d).unwrap();
        d.finish().unwrap();
        assert_eq!(info.actions[0].name, "add_line");
        assert_eq!((info.actions[0].risk, info.actions[0].presentation), (Risk::Sensitive, Presentation::Background));
        // A newer one, read by an older agent: as it was, what follows left.
        let mut new = info.clone();
        new.actions[0].presentation = Presentation::Foreground;
        let mut e = Encoder::new();
        new.encode(&mut e);
        let mut d = Decoder::new(&e.bytes, Vec::new());
        assert_eq!(OldInfo::decode(&mut d).unwrap(), old);
        assert!(d.remaining() > 0);
    }
}
