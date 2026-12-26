// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The Veda desktop shell.
//!
//! The shell shows the computer in one of two modes (`proto::shell::Mode`),
//! between which the user switches with Super+A, from the taskbar or the
//! workspace, or by asking the agent ([`Shell::set_mode`]):
//!
//! * **Desktop Mode**, the traditional desktop described below, where the
//!   user works in windows and the agent assists from its window;
//! * **Agentic Mode**, where the user works by talking (or writing) to the
//!   agent: its workspace ([`workspace`]) takes the desktop's and the
//!   taskbar's place, with the conversation, what the agent does and the
//!   applications it works in. The windows on the screen are set aside as
//!   it comes, and return as they were when it goes
//!   (`shell::agentic::staging`).
//!
//! A mode is a view: the same applications run, the same agent answers and
//! the same popups, notifications and questions show in both. The shell
//! remembers each account's (`shell::agentic::prefs`).
//!
//! The shell owns the compositor's shell surfaces:
//!
//! * the **desktop** ([`desktop`]): wallpaper and desktop icons, the Trash
//!   first;
//! * the **taskbar** ([`taskbar`]): start button, the apps kept on it and
//!   running ones, clock;
//! * the **start menu** ([`start`]), **calendar** ([`calendar`]),
//!   **volume** ([`volume`]) and **network** ([`wifi`]) popups, one at a
//!   time ([`Popup`]);
//! * the **volume keys** (Mute, Volume Down and Up), which the window
//!   system gives the shell whichever window has the focus: they change the
//!   volume (`shell_common::volume`), which an indicator above the taskbar
//!   shows for a moment ([`volume::Indicator`]);
//! * **notifications** ([`notify`]);
//! * the voice **agent**'s tray item, window and approval requests
//!   ([`agent`], [`approval`]), and the applications it works in in the
//!   background, which the taskbar leaves out and its window previews
//!   ([`background`]): opening one of them brings that one to the front;
//! * the **firewall**'s questions: whether an application may accept
//!   connections from other machines ([`firewall`]);
//! * **locking the screen** (the start menu's lock), which the window
//!   system does and the lock screen undoes
//!   (`implementation/shell/components/lock`);
//! * **restarting and shutting down** once the applications have closed
//!   ([`power`]).
//!
//! Every surface is a [`ui::Host`] window. Surfaces draw from the shared
//! [`Model`] and request changes as [`Action`]s, which the main loop performs
//! after each round of drawing. The shell also serves the `shell` protocol so
//! applications can change the wallpaper (loaded on a thread of its own, the
//! request answered once it is done) and post notifications (shown as the
//! application's, and only so many). It waits for the services it calls no
//! longer than a few seconds, so that one that hangs does not freeze the
//! desktop.

mod account;
mod agent;
mod approval;
mod apps;
mod background;
mod calendar;
mod chrome;
mod desktop;
mod firewall;
mod notify;
mod power;
mod start;
mod startup;
mod taskbar;
mod tooltip;
mod volume;
mod wifi;
mod workspace;

use abi::{WaitItem, signals};
use gfx::Rect;
use ipc::{Decode, Encode};
use proto::audio::{AudioStatus, audio};
use proto::display::{WindowEvent, WindowInfo, WindowKind, WindowSpec, WindowState};
use proto::fs::Trouble;
use proto::init::{AppInfo, ClientIdentity, TaskEvent, launcher};
use proto::shell::{Mode, ShellError, shell as protocol};
use proto::vfs;
use runtime::object::{Channel, Message, Vmo};
use runtime::println;
use shell::agentic::layout::Layout;
use shell::agentic::prefs::{self, Prefs};
use shell::agentic::staging::Staging;
use shell_common::wallpaper::{self, Loader, Wallpaper};
use ui::window::Display;
use ui::{Host, Icon, Ui};

/// How often the desktop looks whether `~/Desktop` or the Trash changed.
const DESKTOP_POLL_NS: u64 = 1_500_000_000;
/// How often it asks whether something is wrong with everyone's files, and
/// how long it shows what is.
const TROUBLE_POLL_NS: u64 = 10_000_000_000;
const TROUBLE_SHOWN_NS: u64 = 60_000_000_000;
/// How long the agent's window stays after a conversation it opened for
/// is over.
const AGENT_LINGERS_NS: u64 = 3_000_000_000;

/// How long after a popup was dismissed by an outside click a click on its
/// taskbar button still counts as "close" rather than "open again".
pub const DISMISS_GRACE_NS: u64 = 250_000_000;

/// How long the shell waits for an answer from the window system, the
/// launcher or the file system before it carries on without one.
const SERVICE_TIMEOUT_NS: u64 = 10_000_000_000;
/// ... and from the audio service.
const AUDIO_TIMEOUT_NS: u64 = 2_000_000_000;
/// How often the shell looks at the volume, which others set too (the
/// agent, the volume keys on the lock screen), so that the taskbar shows
/// it as it is.
const AUDIO_POLL_NS: u64 = 2_000_000_000;
/// How long writing the home folder to disk before the power goes may take.
const SYNC_TIMEOUT_NS: u64 = 120_000_000_000;
/// How often the shell asks for the accounts service while it is away.
const ACCOUNTS_RETRY_NS: u64 = 2_000_000_000;
/// How long an application in the background that the user closed has to
/// close before it is brought to the front, where what it asks shows.
const CLOSE_WAIT_NS: u64 = 1_500_000_000;
/// How long a window is in the background before the shell shows it there
/// (the agent's window, the taskbar's mark): one that comes to the front at
/// once (the agent started it for an action the user is to see, without
/// knowing that yet) never flashes in the agent's window.
const BACKGROUND_SETTLE_NS: u64 = 600_000_000;

/// Connections to the shell's service: in all, and from one process.
const MAX_CLIENTS: usize = 32;
const MAX_CLIENTS_EACH: usize = 4;
/// Notifications a process may post in a period.
const NOTES_PER_PERIOD: u32 = 5;
const NOTE_PERIOD_NS: u64 = 10_000_000_000;

/// `shell::set_wallpaper`'s method number: the shell answers it once the
/// picture is loaded, rather than as the protocol's `dispatch` would, at
/// once.
const SET_WALLPAPER: u32 = 1;

/// The taskbar's popups (one is open at a time).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PopupKind {
    Start,
    Calendar,
    Volume,
    Wifi,
    /// The workspace's power menu (Agentic Mode).
    Power,
}

/// A request from a shell surface, performed by the main loop.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// Starts an installed application with arguments.
    Launch(String, Vec<String>),
    /// Raises, restores and focuses a window (out of the background, if it
    /// is there).
    Activate(u32),
    Minimize(u32),
    /// Asks a window of an application in the background to close.
    CloseWindow(u32),
    /// Shows the applications in the background as previews, or as a list.
    SetPreviews(bool),
    /// Opens a popup (closing the one open), or closes it if it is open.
    TogglePopup(PopupKind),
    ClosePopup(PopupKind),
    /// Turns the Wi-Fi radio on or off.
    WifiRadio(bool),
    WifiScan,
    /// Joins a Wi-Fi network: `security` is that of the network chosen from
    /// the list (`None` for a hidden one), so that the password never goes
    /// to an open impostor of the same name.
    WifiConnect {
        ssid: Vec<u8>,
        security: Option<net::wifi::Security>,
        password: Option<String>,
        auto: bool,
        hidden: bool,
    },
    WifiDisconnect,
    /// Opens the network page of Settings.
    OpenNetworkSettings,
    /// Opens or closes the agent's window.
    ToggleAgent,
    CloseAgent,
    /// Starts or ends a conversation with the agent.
    AgentWake,
    AgentSleep,
    /// The user's answer to an approval request.
    AgentDecide {
        id: u64,
        allow: bool,
        always: bool,
    },
    /// Turns the agent's microphone off (or on).
    AgentMute(bool),
    /// The user's turn in the conversation with the agent, typed.
    AgentSay(String),
    /// Stops the agent in what it says and does.
    AgentInterrupt,
    /// Whether the agent answers aloud.
    AgentVoice(bool),
    /// Shows the computer in a mode (see the module's documentation).
    SetMode(Mode),
    /// The user's answer to the firewall's question about an application:
    /// where it may accept connections from (`None`: nowhere).
    FirewallAnswer {
        app: String,
        from: Option<net::Scope>,
    },
    /// Sets the master volume (0..=1) and mute state.
    SetVolume(f32, bool),
    /// A volume key, whose Volume Down and Up move the volume this many
    /// percent (`shell_common::volume`).
    VolumeKey(shell_common::volume::Key, u32),
    /// Minimises every window, or restores them if the desktop is showing.
    ShowDesktop,
    /// Locks the screen.
    Lock,
    /// Restarts or shuts down (`power::REBOOT`, `power::SHUTDOWN`) once
    /// the applications have closed.
    Power(u32),
    NextWallpaper,
    /// Re-reads the desktop folder.
    RefreshDesktop,
    /// Moves an item of the desktop to the Trash.
    Trash(String),
    /// Moves an item of the desktop into a folder.
    MoveInto(String, String),
}

/// State shared by all shell surfaces.
pub struct Model {
    pub screen: Rect,
    /// The mode the shell shows.
    pub mode: Mode,
    pub apps: Vec<AppInfo>,
    /// Application windows (normal and borderless) on the screen, bottom
    /// to top.
    pub windows: Vec<WindowInfo>,
    /// The windows of the applications the agent works in in the
    /// background (headless), the most recent last, and since when each has
    /// been there.
    pub background: Vec<WindowInfo>,
    pub background_since: Vec<(u32, u64)>,
    /// Whether the agent's window shows them as previews (or as a list).
    pub previews: bool,
    pub wallpaper: Wallpaper,
    /// Incremented whenever the wallpaper changes.
    pub wallpaper_generation: u64,
    /// The pictures the system comes with, which the desktop's may be
    /// chosen among.
    pub wallpapers: Vec<String>,
    /// The audio system's state (`None` without the audio service).
    pub audio: Option<AudioStatus>,
    /// The Wi-Fi state (`None` without the Wi-Fi service).
    pub wifi: Option<net::wifi::WlanStatus>,
    /// Wi-Fi networks in range.
    pub wifi_networks: Vec<net::wifi::NetworkInfo>,
    /// The last failed connection attempt: SSID and why.
    pub wifi_error: Option<(Vec<u8>, String)>,
    /// A wired interface is connected, and how to describe it.
    pub wired_up: bool,
    pub wired_label: String,
    /// The popup that is open.
    pub popup: Option<PopupKind>,
    /// The popup an outside click dismissed last, and when (see
    /// [`DISMISS_GRACE_NS`]).
    pub dismissed: Option<(PopupKind, u64)>,
    /// The taskbar button under the pointer, for its tooltip.
    pub tip: Option<tooltip::Tip>,
    /// The voice agent's state.
    pub agent: agent::AgentModel,
    /// The firewall's questions waiting for the user's answer, the oldest
    /// first.
    pub firewall: Vec<net::FirewallQuestion>,
    /// The account signed in, whose desktop it is (`None`: no one is).
    pub account: Option<account::Signed>,
    pub actions: Vec<Action>,
}

impl Model {
    pub fn app(&self, id: &str) -> Option<&AppInfo> {
        self.apps.iter().find(|a| a.id == id)
    }

    /// The windows that have been in the background long enough at `now` to
    /// show there (see [`BACKGROUND_SETTLE_NS`]), the most recent last.
    pub fn settled_background(&self, now: u64) -> Vec<WindowInfo> {
        let since = |id: u32| self.background_since.iter().find(|&&(w, _)| w == id).map_or(0, |&(_, t)| t);
        self.background.iter().filter(|w| now >= since(w.id).saturating_add(BACKGROUND_SETTLE_NS)).cloned().collect()
    }

    /// When the next window in the background will have been there long
    /// enough to show, if one has not yet: what shows it is drawn again
    /// then.
    pub fn background_settles(&self, now: u64) -> Option<u64> {
        self.background_since.iter().map(|&(_, t)| t.saturating_add(BACKGROUND_SETTLE_NS)).filter(|&at| at > now).min()
    }

    pub fn push(&mut self, a: Action) {
        self.actions.push(a);
    }

    /// Whether a press on `kind`'s button at `pressed_at` is the click that
    /// dismissed it, which must not open it again.
    pub fn just_dismissed(&self, kind: PopupKind, pressed_at: u64) -> bool {
        self.dismissed.is_some_and(|(k, at)| k == kind && pressed_at <= at + DISMISS_GRACE_NS)
    }
}

/// What an open popup shows.
enum PopupUi {
    Start(start::StartMenu),
    Calendar(calendar::Calendar),
    Volume(volume::VolumeFlyout),
    Wifi(wifi::WifiFlyout),
    Power(workspace::power::PowerMenu),
}

impl PopupUi {
    fn update(&mut self, ui: &mut Ui, m: &mut Model) {
        match self {
            PopupUi::Start(p) => p.update(ui, m),
            PopupUi::Calendar(p) => p.update(ui, m),
            PopupUi::Volume(p) => p.update(ui, m),
            PopupUi::Wifi(p) => p.update(ui, m),
            PopupUi::Power(p) => p.update(ui, m),
        }
    }
}

/// The open popup: which it is, its window and what it shows.
struct Popup {
    kind: PopupKind,
    host: Host,
    ui: PopupUi,
}

/// The agent's window.
struct AgentWin {
    host: Host,
    ui: agent::AgentWindow,
}

/// Agentic Mode's workspace.
struct WorkspaceWin {
    host: Host,
    ui: workspace::Workspace,
}

/// A connection to the shell's service.
struct Client {
    /// Its number (connections come and go).
    id: u64,
    channel: Channel,
    who: ClientIdentity,
    /// A wallpaper it asked for is being loaded: it asks for one at a time.
    loading: bool,
}

struct Shell {
    display: Display,
    vfs: Option<vfs::Client>,
    /// The files of the desktop and the Trash.
    fs: files::Fs,
    launcher: Option<launcher::Client>,
    model: Model,
    desktop_host: Host,
    desktop: desktop::Desktop,
    /// When to next look whether the desktop's icons are out of date.
    next_desktop_poll: u64,
    /// What is wrong with everyone's files, as the person was told, and when
    /// to next ask.
    trouble: Option<Trouble>,
    next_trouble_poll: u64,
    /// The taskbar, in Desktop Mode; Agentic Mode's workspace takes its
    /// place.
    taskbar_host: Option<Host>,
    taskbar: taskbar::Taskbar,
    workspace: Option<WorkspaceWin>,
    /// What became of the user's windows as Agentic Mode came.
    staging: Staging,
    /// The choices kept for the account signed in: its mode, and whether
    /// the agent answers aloud.
    prefs: Prefs,
    audio: Option<audio::Client>,
    /// When to next look at the audio system's state.
    next_audio_poll: u64,
    /// What the volume keys show.
    indicator: volume::Indicator,
    popup: Option<Popup>,
    /// Wi-Fi events (`None` while the Wi-Fi service is not running).
    wifi_watch: Option<net::wifi::Watcher>,
    /// The firewall's questions (`None` while the network service is not
    /// running).
    firewall_watch: Option<Channel>,
    /// When to next look at the network state (and retry the watcher).
    next_net_poll: u64,
    tooltip: Option<tooltip::Tooltip>,
    notes: notify::Notifications,
    /// Notifications each process posted in the current period: (process,
    /// when the period started, how many).
    note_counts: Vec<(u64, u64, u32)>,
    listener: Option<Channel>,
    clients: Vec<Client>,
    next_client: u64,
    /// The clients with requests waiting (as the last wait found).
    ready: Vec<u64>,
    /// Who sent the request being answered.
    caller: ClientIdentity,
    /// Loads wallpapers (`None` without a thread for it: loaded at once).
    loader: Option<Loader>,
    /// Wallpapers being loaded: the ticket, and the client and request to
    /// answer (`None` for the desktop's own "Next wallpaper").
    loading: Vec<(u64, Option<(u64, u32)>)>,
    next_ticket: u64,
    /// A restart or shutdown waiting for the applications to close.
    power: Option<power::PowerOff>,
    /// Crash reports from the launcher, and news that the installed
    /// applications changed (`launcher::watch`).
    task_events: Option<Channel>,
    /// Windows minimised by "show desktop", restored by the next click.
    hidden_by_show_desktop: Vec<u32>,
    /// Windows in the background the user asked to close, and when each is
    /// brought to the front if it is still there (see [`Shell::check_closing`]).
    closing: Vec<(u32, u64)>,
    /// The agent's interface link (`None` while the agent is not running).
    agent: Option<agent::AgentLink>,
    agent_win: Option<AgentWin>,
    /// The agent's window opened by itself, as a conversation began: when
    /// it closes again, once the conversation is over (else never).
    agent_opened_itself: bool,
    agent_closes_at: u64,
    /// When to try attaching the agent's interface again.
    next_agent_try: u64,
    /// The startup sound, until it has played (at system start only).
    startup: Option<startup::StartupSound>,
    /// The accounts service: who is signed in, and news of it; when to ask
    /// for it again while it is away.
    accounts: account::Accounts,
    next_accounts_try: u64,
}

/// Connects to a service only if it is running: a call to a service that
/// never registers would wait forever.
pub fn connect_running(name: &str) -> Option<Channel> {
    let names = proto::with_registry(|r| r.list()).ok()?.ok()?;
    if names.iter().any(|n| n == name) { proto::connect(name).ok() } else { None }
}

/// A small text file's contents (a setting of the shell's): at most a few
/// hundred bytes of it, if it is there.
fn read_small(vfs: &vfs::Client, path: &str) -> Option<String> {
    const MAX: u64 = 512;
    let (vmo, len) = vfs.read_file(path.into()).ok()?.ok()?;
    let mut bytes = vec![0; len.min(MAX) as usize];
    vmo.read(0, &mut bytes).ok()?;
    String::from_utf8(bytes).ok()
}

/// Replaces a file's contents, creating parent directories as needed.
fn write_file(vfs: &vfs::Client, path: &str, data: &[u8]) -> bool {
    let mut dir = String::new();
    let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    for part in &parts[..parts.len().saturating_sub(1)] {
        dir.push('/');
        dir.push_str(part);
        let _ = vfs.mkdir(dir.clone());
    }
    let Ok(vmo) = Vmo::create(data.len().max(1)) else { return false };
    if vmo.write(0, data).is_err() {
        return false;
    }
    matches!(vfs.write_file(path.into(), vmo, data.len() as u64), Ok(Ok(())))
}

impl Shell {
    /// Loads the wallpaper at `path` (or the procedural one) on the
    /// loader's thread; `asker` is the client and request to answer once it
    /// is done. Without a loader, it is loaded now: the result.
    fn load_wallpaper(&mut self, path: &str, asker: Option<(u64, u32)>) -> Option<Result<(), ShellError>> {
        let (w, h) = (self.model.screen.w, self.model.screen.h);
        let Some(loader) = &self.loader else {
            let result = Wallpaper::open(self.vfs.as_ref(), path, w, h).map(|wp| self.set_wallpaper(wp));
            return Some(result);
        };
        self.next_ticket += 1;
        loader.load(self.next_ticket, path, w, h);
        self.loading.push((self.next_ticket, asker));
        None
    }

    /// Takes the wallpapers the loader has finished: the last becomes the
    /// wallpaper, and those who asked are answered.
    fn take_wallpapers(&mut self) {
        let Some(loader) = &self.loader else { return };
        for done in loader.take() {
            let asker = match self.loading.iter().position(|(t, _)| *t == done.ticket) {
                Some(i) => self.loading.remove(i).1,
                None => None,
            };
            let result = done.result.map(|wp| self.set_wallpaper(wp));
            if let Err(e) = result {
                println!("wallpaper not changed: {:?}", e);
            }
            if let Some((client, txid)) = asker
                && let Some(c) = self.clients.iter_mut().find(|c| c.id == client)
            {
                c.loading = false;
                answer_wallpaper(&c.channel, txid, result);
            }
        }
    }

    fn set_wallpaper(&mut self, wp: Wallpaper) {
        // Remembered for the account signed in: with no one, it is the
        // system's own, for now.
        if let (Some(vfs), Some(a)) = (&self.vfs, &self.model.account) {
            write_file(vfs, &wallpaper::config(&a.home), wp.path.as_bytes());
        }
        self.model.wallpaper = wp;
        self.model.wallpaper_generation += 1;
        self.invalidate_all();
    }

    fn wallpapers(&self) -> Vec<String> {
        let mut list = self.vfs.as_ref().map(wallpaper::list).unwrap_or_default();
        list.push(wallpaper::PROCEDURAL.into());
        list
    }

    fn next_wallpaper(&mut self) {
        let list = self.wallpapers();
        let cur = list.iter().position(|p| *p == self.model.wallpaper.path);
        let next = cur.map_or(0, |i| (i + 1) % list.len());
        if let Some(Err(e)) = self.load_wallpaper(&list[next].clone(), None) {
            println!("wallpaper not changed: {:?}", e);
        }
    }

    /// Draws again what stands for the taskbar: the taskbar itself, or
    /// Agentic Mode's workspace, which shows what its tray does.
    fn invalidate_bar(&mut self) {
        if let Some(h) = &mut self.taskbar_host {
            h.invalidate();
        }
        if let Some(w) = &mut self.workspace {
            w.host.invalidate();
        }
    }

    fn invalidate_all(&mut self) {
        self.desktop_host.invalidate();
        self.invalidate_bar();
        if let Some(p) = &mut self.popup {
            p.host.invalidate();
        }
        self.notes.invalidate_all();
    }

    /// Re-reads the audio system's state, reconnecting if the audio
    /// service was restarted.
    fn refresh_audio(&mut self) {
        if self.audio.is_none() {
            self.audio = connect_running(audio::NAME).map(audio::Client::new);
            if let Some(a) = &self.audio {
                a.set_timeout(AUDIO_TIMEOUT_NS);
            }
        }
        let before = self.model.audio.take();
        self.model.audio = self.audio.as_ref().and_then(|a| a.status().ok());
        if self.model.audio.is_none() {
            self.audio = None;
        }
        if self.model.audio != before {
            self.invalidate_volume();
        }
    }

    /// Looks at the audio system's state every little while.
    fn poll_audio(&mut self) {
        let now = runtime::time::now_ns();
        if now >= self.next_audio_poll {
            self.next_audio_poll = now + AUDIO_POLL_NS;
            self.refresh_audio();
        }
    }

    /// Draws again what shows the volume: the taskbar, the volume control.
    fn invalidate_volume(&mut self) {
        self.invalidate_bar();
        if let Some(p) = &mut self.popup
            && p.kind == PopupKind::Volume
        {
            p.host.invalidate();
        }
    }

    /// A volume key: the volume as it is now (the agent, or the keys on the
    /// lock screen, may have changed it) moves as `shell_common::volume`
    /// says, Volume Down and Up by `step` percent, and the indicator shows
    /// it, unless the volume control is open to show it.
    fn volume_key(&mut self, key: shell_common::volume::Key, step: u32) {
        use shell_common::volume::{Level, press};
        self.refresh_audio();
        if let Some(a) = &self.model.audio {
            let before = Level::new(a.master_volume, a.muted);
            let level = press(before, key, step);
            if level != before {
                println!("volume {level} (the volume keys)");
            }
            self.set_volume(level.volume(), level.muted);
        }
        if self.model.popup != Some(PopupKind::Volume) {
            self.indicator.show(&self.display, self.model.screen, runtime::time::now_ns());
        }
    }

    fn set_volume(&mut self, volume: f32, muted: bool) {
        let Some(a) = &self.audio else { return };
        let volume = volume.clamp(0.0, 1.0);
        let _ = a.set_master(volume, muted);
        if let Some(st) = &mut self.model.audio {
            st.master_volume = volume;
            st.muted = muted;
        }
        self.invalidate_volume();
    }

    fn refresh_windows(&mut self) {
        if let Ok(list) = self.display.list_windows() {
            let apps = list.into_iter().filter(|w| matches!(w.kind, WindowKind::Normal | WindowKind::Borderless));
            (self.model.background, self.model.windows) = apps.partition(|w| w.headless);
            let now = runtime::time::now_ns();
            let background = &self.model.background;
            self.model.background_since.retain(|&(id, _)| background.iter().any(|w| w.id == id));
            for w in background {
                if !self.model.background_since.iter().any(|&(id, _)| id == w.id) {
                    self.model.background_since.push((w.id, now));
                }
            }
        }
        // In Agentic Mode, a window that came on the screen fills the
        // stage (once: `shell::agentic::staging`).
        if self.model.mode == Mode::Agentic {
            for id in self.staging.arrived(&self.model.windows) {
                let _ = self.display.arrange_window(id, proto::display::arrangement::MAXIMIZE);
            }
        }
        self.invalidate_bar();
        if let Some(p) = &mut self.power {
            p.invalidate();
        }
        if let Some(p) = &mut self.agent_win {
            p.host.invalidate();
        }
    }

    fn launch(&mut self, app: &str, args: Vec<String>) {
        // One the agent works in in the background comes to the front, as
        // it is, rather than starting again.
        if args.is_empty()
            && let Some(w) = self.model.background.iter().rev().find(|w| w.app_id == app)
        {
            let _ = self.display.activate_window(w.id);
            return;
        }
        let Some(launcher) = &self.launcher else { return };
        let name = self.model.app(app).map(|a| a.name.clone()).unwrap_or_else(|| app.into());
        match launcher.launch_app(app.into(), args) {
            Ok(Ok(_)) => {}
            Ok(Err(e)) => {
                println!("cannot start {app}: {e}");
                self.post_notification(
                    &format!("Couldn't open {name}"),
                    &format!("The application could not be started: {e}."),
                    "warning",
                );
            }
            Err(e) => println!("launcher unavailable: {}", e),
        }
    }

    /// Shows a notification of the system's: `icon` is an installed
    /// application's id (its tile) or an icon name (see
    /// `ui::Icon::by_name`).
    fn post_notification(&mut self, title: &str, body: &str, icon: &str) {
        let glyph = self.model.app(icon).map(apps::icon_for).or_else(|| Icon::by_name(icon)).unwrap_or(Icon::Info);
        let sender = notify::Sender { tile: (icon, glyph), name: None };
        self.notes.post(&self.display, &self.model, (title, body), sender, notify::LIFETIME_NS);
    }

    /// Whether process `koid` may post another notification now (and
    /// counts it).
    fn note_allowed(&mut self, koid: u64, now: u64) -> bool {
        self.note_counts.retain(|&(_, start, _)| now < start + NOTE_PERIOD_NS);
        match self.note_counts.iter_mut().find(|e| e.0 == koid) {
            Some(e) if e.2 >= NOTES_PER_PERIOD => false,
            Some(e) => {
                e.2 += 1;
                true
            }
            None => {
                self.note_counts.push((koid, now, 1));
                true
            }
        }
    }

    fn popup_spec(title: &str, r: Rect) -> WindowSpec {
        let mut spec = WindowSpec::new(title, r.w as u32, r.h as u32);
        spec.kind = WindowKind::Popup;
        spec.x = r.x;
        spec.y = r.y;
        spec.resizable = false;
        spec.app_id = "shell".into();
        spec
    }

    /// Opens popup `kind`, closing the one open.
    fn open_popup(&mut self, kind: PopupKind) {
        self.close_popup();
        let screen = self.model.screen;
        let (r, title, what) = match kind {
            PopupKind::Start => (start::placement(screen), "Start", "the start menu"),
            PopupKind::Calendar => (calendar::placement(screen), "Calendar", "the calendar"),
            PopupKind::Volume => {
                self.refresh_audio();
                (volume::placement(screen), "Volume", "the volume control")
            }
            PopupKind::Wifi => {
                self.refresh_wifi();
                let _ = net::wifi::scan();
                (wifi::placement(screen), "Network", "the network flyout")
            }
            PopupKind::Power => (workspace::power::size(), "Power", "the power menu"),
        };
        // Without a taskbar to stand over, the tray's flyouts hang from
        // the workspace's status.
        let r = match (self.model.mode, kind) {
            (Mode::Agentic, PopupKind::Calendar | PopupKind::Volume | PopupKind::Wifi) | (_, PopupKind::Power) => {
                workspace::flyout_placement(screen, r)
            }
            _ => r,
        };
        let origin = (r.x, r.y);
        let ui = match kind {
            PopupKind::Start => PopupUi::Start(start::StartMenu::new(origin)),
            PopupKind::Calendar => PopupUi::Calendar(calendar::Calendar::new(origin)),
            PopupKind::Volume => PopupUi::Volume(volume::VolumeFlyout::new(origin)),
            PopupKind::Wifi => PopupUi::Wifi(wifi::WifiFlyout::new(origin)),
            PopupKind::Power => PopupUi::Power(workspace::power::PowerMenu::new(origin)),
        };
        match Host::new(&self.display, Self::popup_spec(title, r)) {
            Ok(host) => {
                self.popup = Some(Popup { kind, host, ui });
                self.model.popup = Some(kind);
                self.invalidate_bar();
            }
            Err(e) => println!("cannot open {what}: {:?}", e),
        }
    }

    /// Closes the popup that is open.
    fn close_popup(&mut self) {
        if self.popup.take().is_some() {
            self.model.popup = None;
            self.invalidate_bar();
        }
    }

    /// Closes popup `kind` if it is the one open.
    fn close_popup_of(&mut self, kind: PopupKind) {
        if self.model.popup == Some(kind) {
            self.close_popup();
        }
    }

    /// Whether approvals show where the conversation is (the agent's
    /// window, or Agentic Mode's workspace) rather than as notifications.
    fn approvals_in_place(&self) -> bool {
        self.agent_win.is_some() || self.workspace.is_some()
    }

    /// The shell's own surfaces as a window of `kind`, the whole screen
    /// wide and `height` high from `y` down.
    fn surface_spec(&self, title: &str, kind: WindowKind, y: i32, height: i32) -> WindowSpec {
        let mut spec = WindowSpec::new(title, self.model.screen.w as u32, height as u32);
        spec.kind = kind;
        spec.x = 0;
        spec.y = y;
        spec.resizable = false;
        spec.app_id = "shell".into();
        spec
    }

    /// Makes the taskbar. Whether there is one.
    fn open_taskbar(&mut self) -> bool {
        if self.taskbar_host.is_some() {
            return true;
        }
        let screen = self.model.screen;
        let spec = self.surface_spec("Taskbar", WindowKind::Panel, screen.h - taskbar::HEIGHT, taskbar::HEIGHT);
        match Host::new(&self.display, spec) {
            Ok(host) => self.taskbar_host = Some(host),
            Err(e) => println!("cannot create the taskbar: {:?}", e),
        }
        self.taskbar_host.is_some()
    }

    /// Makes Agentic Mode's workspace, and tells the window system its
    /// stage. Whether there is one.
    fn open_workspace(&mut self) -> bool {
        let screen = self.model.screen;
        let spec = self.surface_spec("Workspace", WindowKind::Workspace, 0, screen.h);
        let mut host = match Host::new(&self.display, spec) {
            Ok(host) => host,
            Err(e) => {
                println!("cannot create the workspace: {:?}", e);
                return false;
            }
        };
        // It paints every pixel itself: its backdrop.
        host.clear = false;
        let stage = Layout::window_stage(screen);
        let area = proto::display::Rect::new(stage.x, stage.y, stage.w.max(0) as u32, stage.h.max(0) as u32);
        if !matches!(self.display.set_stage(host.window.id, area), Ok(Ok(()))) {
            println!("the window system gave the workspace no stage: windows have the screen");
        }
        self.workspace = Some(WorkspaceWin { host, ui: workspace::Workspace::new() });
        true
    }

    /// Shows the computer in `mode` (see the module's documentation), and
    /// remembers it for the account signed in.
    fn set_mode(&mut self, mode: Mode) {
        if self.model.mode == mode {
            return;
        }
        self.show_mode(mode);
        if self.model.mode == mode {
            self.prefs.mode = mode;
            self.save_prefs();
        }
    }

    /// Shows the computer in `mode`, without remembering it.
    fn show_mode(&mut self, mode: Mode) {
        if self.model.mode == mode {
            return;
        }
        self.close_popup();
        self.tooltip = None;
        self.model.tip = None;
        match mode {
            Mode::Agentic => self.enter_agentic(),
            Mode::Desktop => self.leave_agentic(),
        }
        if self.model.mode != mode {
            return;
        }
        println!("the shell shows the {} mode", mode.name());
        if let Some(a) = &self.agent {
            a.set_mode(mode);
            a.set_window_open(self.approvals_in_place());
        }
        self.invalidate_all();
    }

    /// Agentic Mode comes: the windows on the screen are set aside, and
    /// the workspace takes the taskbar's place. Should the window system
    /// make no workspace, the desktop stays.
    fn enter_agentic(&mut self) {
        self.close_agent();
        if !self.open_workspace() {
            return;
        }
        self.refresh_windows();
        for id in self.staging.enter(&self.model.windows) {
            let _ = self.display.minimize_window(id);
        }
        self.hidden_by_show_desktop.clear();
        self.taskbar_host = None;
        self.model.mode = Mode::Agentic;
        // Approvals show in the conversation there.
        self.notes.remove_approvals(self.model.screen);
        self.refresh_windows();
    }

    /// The desktop returns: the taskbar takes the workspace's place, and
    /// the windows come back as they were.
    fn leave_agentic(&mut self) {
        // The taskbar before the workspace goes: windows are then fitted
        // once, to the desktop's work area.
        self.open_taskbar();
        self.workspace = None;
        self.model.mode = Mode::Desktop;
        self.refresh_windows();
        let back = self.staging.leave(&self.model.windows);
        for id in back.restore {
            let _ = self.display.arrange_window(id, proto::display::arrangement::RESTORE);
        }
        for id in back.activate {
            let _ = self.display.activate_window(id);
        }
        // What waits for the user's consent shows as notifications again.
        for req in self.model.agent.approvals.clone() {
            self.notes.post_approval(&self.display, &self.model, &req);
        }
        self.refresh_windows();
    }

    /// Keeps the choices of the account signed in.
    fn save_prefs(&self) {
        if let (Some(vfs), Some(a)) = (&self.vfs, &self.model.account) {
            write_file(vfs, &prefs::path(&a.home), self.prefs.format().as_bytes());
        }
    }

    /// The choices kept for the account whose home is `home` (a new
    /// account's, with none signed in).
    fn read_prefs(vfs: Option<&vfs::Client>, home: Option<&str>) -> Prefs {
        match (vfs, home) {
            (Some(v), Some(h)) => read_small(v, &prefs::path(h)).map_or_else(Prefs::default, |t| Prefs::parse(&t)),
            _ => Prefs::default(),
        }
    }

    fn open_agent(&mut self) {
        self.close_popup();
        let r = agent::placement(self.model.screen);
        let mut spec = WindowSpec::new(self.model.agent.name(), r.w as u32, r.h as u32);
        // A panel: it stays above the windows the agent opens or the user
        // works in, without taking the keyboard from them.
        spec.kind = WindowKind::Panel;
        spec.x = r.x;
        spec.y = r.y;
        spec.resizable = false;
        spec.app_id = "agent".into();
        match Host::new(&self.display, spec) {
            Ok(host) => {
                self.agent_win = Some(AgentWin { host, ui: agent::AgentWindow::new() });
                self.model.agent.window_open = true;
                // Approvals now appear in the window.
                self.notes.remove_approvals(self.model.screen);
                if let Some(a) = &self.agent {
                    a.set_window_open(true);
                    // Opening the agent means wanting to talk.
                    if !self.model.agent.active() {
                        a.wake();
                    }
                }
            }
            Err(e) => println!("cannot open the agent's window: {:?}", e),
        }
    }

    fn close_agent(&mut self) {
        if self.agent_win.take().is_none() {
            return;
        }
        self.model.agent.window_open = false;
        if let Some(a) = &self.agent {
            a.set_window_open(false);
        }
        for req in self.model.agent.approvals.clone() {
            self.notes.post_approval(&self.display, &self.model, &req);
        }
    }

    /// Attaches the agent's interface and takes its events.
    fn check_agent(&mut self) {
        let now = runtime::time::now_ns();
        if self.agent.is_none() && now >= self.next_agent_try {
            self.next_agent_try = now + 2_000_000_000;
            self.agent = agent::AgentLink::connect();
            if let Some(a) = &self.agent {
                a.set_window_open(self.approvals_in_place());
                a.set_mode(self.model.mode);
                a.set_voice(self.prefs.voice);
            }
        }
        let Some(link) = &self.agent else { return };
        let (voice, mic) = link.levels();
        let (v0, m0) = self.model.agent.levels;
        let smooth = |old: f32, new: f32| if new > old { new } else { old * 0.75 + new * 0.25 };
        self.model.agent.levels = (smooth(v0, voice), smooth(m0, mic));
        let Some(events) = link.take_events() else {
            // The agent service went away; it will be restarted. What it
            // was doing is over.
            self.agent = None;
            self.model.agent.status = None;
            self.model.agent.approvals.clear();
            self.model.agent.thread.agent_gone();
            self.notes.remove_approvals(self.model.screen);
            self.invalidate_bar();
            return;
        };
        let changed = !events.is_empty();
        let mut called = false;
        for ev in events {
            match ev {
                proto::agent::AgentEvent::Status { status } => self.model.agent.set_status(status, now),
                proto::agent::AgentEvent::Approval { request } => {
                    if !self.model.agent.approvals.iter().any(|r| r.id == request.id) {
                        if !self.approvals_in_place() {
                            self.notes.post_approval(&self.display, &self.model, &request);
                        }
                        self.model.agent.approvals.push(request);
                    }
                }
                proto::agent::AgentEvent::Said { line } => {
                    self.model.agent.thread.said(line);
                }
                proto::agent::AgentEvent::Step { step } => {
                    self.model.agent.thread.step(step);
                }
                proto::agent::AgentEvent::Timers { timers } => {
                    println!("the agent keeps {} timer(s)", timers.len());
                    self.model.agent.timers = timers;
                }
                proto::agent::AgentEvent::Called {} => called = true,
                proto::agent::AgentEvent::ApprovalDone { id } => {
                    self.model.agent.approvals.retain(|r| r.id != id);
                    self.notes.remove_approval(id, self.model.screen);
                }
            }
        }
        self.follow_conversation(called, now);
        // The orb is redrawn when something changed, and keeps moving
        // while the agent talks or listens (the wait wakes us for that).
        if changed || self.model.agent.active() || self.model.agent.settling(now) {
            self.invalidate_bar();
        }
        if changed && let Some(p) = &mut self.agent_win {
            p.host.invalidate();
        }
    }

    /// On the desktop the agent's window opens by itself when the agent
    /// hears its name (`called`), and a window that did closes a moment
    /// after the conversation is over, unless something waits there for
    /// the user's answer.
    fn follow_conversation(&mut self, called: bool, now: u64) {
        if called && self.model.mode == Mode::Desktop && self.agent_win.is_none() {
            println!("the agent's window opens: its name was said");
            self.open_agent();
            self.agent_opened_itself = self.agent_win.is_some();
        }
        if !self.agent_opened_itself {
            return;
        }
        if self.model.agent.active() || !self.model.agent.approvals.is_empty() {
            self.agent_closes_at = u64::MAX;
        } else if self.agent_closes_at == u64::MAX {
            self.agent_closes_at = now + AGENT_LINGERS_NS;
        } else if now >= self.agent_closes_at {
            println!("the agent's window closes: the conversation is over");
            self.agent_opened_itself = false;
            self.agent_closes_at = u64::MAX;
            self.close_agent();
        }
    }

    fn invalidate_network(&mut self) {
        self.invalidate_bar();
        if let Some(p) = &mut self.popup
            && p.kind == PopupKind::Wifi
        {
            p.host.invalidate();
        }
    }

    /// Re-reads the Wi-Fi status and the networks in range.
    fn refresh_wifi(&mut self) {
        match net::wifi::status() {
            Ok(s) => {
                self.model.wifi = Some(s);
                self.model.wifi_networks = net::wifi::networks().unwrap_or_default();
            }
            Err(_) => {
                self.model.wifi = None;
                self.model.wifi_networks.clear();
                self.wifi_watch = None;
            }
        }
        self.invalidate_network();
    }

    /// Looks at the wired network, and (re)connects to the Wi-Fi service's
    /// events if needed. Runs every few seconds.
    fn poll_network(&mut self) {
        let now = runtime::time::now_ns();
        if now < self.next_net_poll {
            return;
        }
        // Every second while the Wi-Fi or the network service is away (it
        // may be restarting), otherwise every five.
        let away = self.wifi_watch.is_none() || self.firewall_watch.is_none();
        self.next_net_poll = now + if away { 1_000_000_000 } else { 5_000_000_000 };
        let (up, label) = match net::interfaces() {
            Ok(list) => match list
                .iter()
                .find(|i| i.kind == net::InterfaceKind::Ethernet && i.link_up && !i.gateways.is_empty())
            {
                Some(i) => (true, format!("Wired: {} connected", i.name)),
                None => (false, String::new()),
            },
            Err(_) => (false, String::new()),
        };
        if (up, &label) != (self.model.wired_up, &self.model.wired_label) {
            self.model.wired_up = up;
            self.model.wired_label = label;
            self.invalidate_network();
        }
        if self.wifi_watch.is_none() && net::wifi::available() {
            self.wifi_watch = net::wifi::Watcher::new().ok();
            self.refresh_wifi();
        }
        if self.firewall_watch.is_none()
            && let Ok(ch) = net::watch_firewall()
        {
            // The questions waiting come first on it: those known before
            // may have been settled meanwhile.
            self.firewall_watch = Some(ch);
            self.model.firewall.clear();
            self.notes.show_questions(&self.display, &self.model);
        }
    }

    /// Takes the firewall's notices: questions to ask, and those settled.
    fn check_firewall(&mut self) {
        let Some(ch) = &self.firewall_watch else { return };
        let mut notices = Vec::new();
        let gone = loop {
            match net::next_firewall_notice(ch) {
                Ok(Some(n)) => notices.push(n),
                Ok(None) => break false,
                Err(_) => break true,
            }
        };
        if !gone && notices.is_empty() {
            return;
        }
        if gone {
            // The network service went away, and its questions with it.
            self.firewall_watch = None;
            self.model.firewall.clear();
        }
        for n in notices {
            match n {
                net::FirewallNotice::Asked { question } => {
                    if !self.model.firewall.iter().any(|q| q.app == question.app) {
                        self.model.firewall.push(question);
                    }
                }
                net::FirewallNotice::Settled { app } => self.model.firewall.retain(|q| q.app != app),
            }
        }
        self.notes.show_questions(&self.display, &self.model);
    }

    /// Handles Wi-Fi events: status changes, finished scans, failures.
    fn check_wifi(&mut self) {
        let Some(w) = &self.wifi_watch else { return };
        let mut events = Vec::new();
        let gone = loop {
            match w.try_next() {
                Ok(Some(ev)) => events.push(ev),
                Ok(None) => break false,
                Err(_) => break true,
            }
        };
        if gone {
            self.wifi_watch = None;
            self.model.wifi = None;
            self.model.wifi_networks.clear();
            self.invalidate_network();
        }
        for ev in events {
            match ev {
                net::wifi::WlanEvent::StatusChanged { status } => {
                    let changed_network = self.model.wifi.as_ref().map(|s| (s.state, s.ssid.clone()))
                        != Some((status.state, status.ssid.clone()));
                    if status.state == net::wifi::ConnState::Connected {
                        self.model.wifi_error = None;
                    }
                    self.model.wifi = Some(status);
                    if changed_network {
                        self.model.wifi_networks = net::wifi::networks().unwrap_or_default();
                    }
                    self.invalidate_network();
                }
                net::wifi::WlanEvent::ScanDone {} => {
                    self.model.wifi_networks = net::wifi::networks().unwrap_or_default();
                    self.invalidate_network();
                }
                net::wifi::WlanEvent::ConnectFailed { ssid, name, reason } => {
                    let why = format!("{reason}");
                    let mut msg = why.clone();
                    if let Some(c) = msg.get_mut(0..1) {
                        c.make_ascii_uppercase();
                    }
                    self.model.wifi_error = Some((ssid.0, msg));
                    if self.model.popup != Some(PopupKind::Wifi) {
                        self.post_notification(
                            &format!("Couldn't connect to {name}"),
                            &format!("Because {why}."),
                            "wifi",
                        );
                    }
                    self.invalidate_network();
                }
            }
        }
    }

    fn wifi_connect(
        &mut self,
        ssid: Vec<u8>,
        security: Option<net::wifi::Security>,
        password: Option<String>,
        auto: bool,
        hidden: bool,
    ) {
        self.model.wifi_error = None;
        let opts = net::wifi::ConnectOptions { security, save: true, auto_connect: auto, hidden };
        if let Err(e) = net::wifi::connect_with(&ssid, password.as_deref(), &opts) {
            let mut msg = format!("{e}");
            if let Some(c) = msg.get_mut(0..1) {
                c.make_ascii_uppercase();
            }
            self.model.wifi_error = Some((ssid, msg));
        }
        self.invalidate_network();
    }

    fn show_desktop(&mut self) {
        let visible: Vec<u32> =
            self.model.windows.iter().filter(|w| w.state != WindowState::Minimized).map(|w| w.id).collect();
        if visible.is_empty() {
            for id in core::mem::take(&mut self.hidden_by_show_desktop) {
                let _ = self.display.activate_window(id);
            }
        } else {
            for &id in &visible {
                let _ = self.display.minimize_window(id);
            }
            self.hidden_by_show_desktop = visible;
        }
    }

    /// Shows, replaces or hides the taskbar tooltip.
    fn update_tooltip(&mut self) {
        let popup_open = self.popup.is_some();
        let due =
            self.model.tip.as_ref().filter(|t| !popup_open && runtime::time::now_ns() >= t.since + tooltip::DELAY_NS);
        match due {
            Some(tip) => {
                if self.tooltip.as_ref().map(|t| t.label()) != Some(tip.label.as_str()) {
                    self.tooltip = tooltip::Tooltip::open(&self.display, self.model.screen, tip);
                }
            }
            None => self.tooltip = None,
        }
        if let Some(t) = &mut self.tooltip {
            t.pump();
        }
    }

    // ---- main loop ----------------------------------------------------------

    /// Lets every surface process its events and draw.
    fn pump(&mut self) {
        let now = runtime::time::now_ns();
        let Shell { model, desktop_host, desktop, taskbar_host, taskbar, popup, notes, .. } = self;
        let desktop_events = desktop_host.pump(|ui| desktop.update(ui, model));
        let appearing = desktop_events.iter().any(|e| matches!(e, WindowEvent::Appearing {}));
        let mut windows_changed = false;
        // What the window system tells the shell comes to its taskbar, or
        // to its workspace while that has the screen.
        let mut told = Vec::new();
        if let Some(host) = taskbar_host {
            told.extend(host.pump(|ui| taskbar.update(ui, model)));
        }
        if let Some(w) = &mut self.workspace {
            w.ui.sync(&w.host.window.display, w.host.window.id, model, now);
            told.extend(w.host.pump(|ui| w.ui.update(ui, model)));
        }
        for ev in told {
            match ev {
                WindowEvent::WindowsChanged {} => windows_changed = true,
                WindowEvent::StartMenuKey {} => model.push(Action::TogglePopup(PopupKind::Start)),
                WindowEvent::AgentKey {} => model.push(Action::ToggleAgent),
                WindowEvent::ModeKey {} => model.push(Action::SetMode(model.mode.other())),
                WindowEvent::VolumeKey { code, modifiers, .. } => {
                    if let Some(key) = shell_common::volume::Key::of(code) {
                        model.push(Action::VolumeKey(key, shell_common::volume::step(modifiers)));
                    }
                }
                _ => {}
            }
        }
        if let Some(p) = &mut self.agent_win {
            let shown = model.settled_background(now);
            p.ui.sync(&p.host.window.display, p.host.window.id, &shown, model.previews);
            let events = p.host.pump(|ui| p.ui.update(ui, model));
            if p.host.window.closed
                || p.host.close_requested
                || events.iter().any(|e| matches!(e, WindowEvent::CloseRequested {}))
            {
                model.push(Action::CloseAgent);
            }
        }
        if let Some(p) = popup {
            let events = p.host.pump(|ui| p.ui.update(ui, model));
            // Closed by a click outside it (or by the window system).
            if p.host.window.closed || events.iter().any(|e| matches!(e, WindowEvent::CloseRequested {})) {
                model.dismissed = Some((p.kind, now));
                model.push(Action::ClosePopup(p.kind));
            } else if p.host.close_requested {
                model.push(Action::ClosePopup(p.kind));
            }
        }
        notes.pump(model);
        self.indicator.pump(&self.model, now);
        if windows_changed {
            self.refresh_windows();
        }
        if appearing && let Some(s) = &mut self.startup {
            s.appearing(self.audio.as_ref(), now);
        }
    }

    fn perform_actions(&mut self) {
        for action in core::mem::take(&mut self.model.actions) {
            match action {
                Action::Launch(app, args) => {
                    self.close_popup_of(PopupKind::Start);
                    self.launch(&app, args);
                }
                Action::Activate(id) => {
                    let _ = self.display.activate_window(id);
                }
                Action::Minimize(id) => {
                    let _ = self.display.minimize_window(id);
                }
                Action::CloseWindow(id) => {
                    let _ = self.display.close_window(id);
                    self.closing.retain(|&(w, _)| w != id);
                    self.closing.push((id, runtime::time::now_ns() + CLOSE_WAIT_NS));
                }
                Action::SetPreviews(on) => {
                    self.model.previews = on;
                    if let (Some(vfs), Some(a)) = (&self.vfs, &self.model.account) {
                        write_file(vfs, &background::config(&a.home), background::config_for(on).as_bytes());
                    }
                    if let Some(p) = &mut self.agent_win {
                        p.host.invalidate();
                    }
                }
                Action::TogglePopup(kind) => {
                    if self.model.popup == Some(kind) {
                        self.close_popup();
                    } else {
                        self.open_popup(kind);
                    }
                }
                Action::ClosePopup(kind) => self.close_popup_of(kind),
                Action::WifiRadio(on) => {
                    let _ = net::wifi::set_radio(on);
                    self.refresh_wifi();
                }
                Action::WifiScan => {
                    let _ = net::wifi::scan();
                    self.refresh_wifi();
                }
                Action::WifiConnect { ssid, security, password, auto, hidden } => {
                    self.wifi_connect(ssid, security, password, auto, hidden)
                }
                Action::WifiDisconnect => {
                    let _ = net::wifi::disconnect();
                    self.refresh_wifi();
                }
                // In Agentic Mode the agent has the screen: its key wakes
                // it, or puts it to sleep.
                Action::ToggleAgent if self.model.mode == Mode::Agentic => {
                    if let Some(a) = &self.agent {
                        if self.model.agent.active() { a.sleep() } else { a.wake() }
                    }
                }
                Action::ToggleAgent => {
                    // Opened or closed by hand, the window is the user's.
                    self.agent_opened_itself = false;
                    self.agent_closes_at = u64::MAX;
                    if self.agent_win.is_some() {
                        self.close_agent();
                    } else {
                        self.open_agent();
                    }
                }
                Action::CloseAgent => self.close_agent(),
                Action::AgentWake => {
                    if let Some(a) = &self.agent {
                        a.wake();
                    }
                }
                Action::AgentSleep => {
                    if let Some(a) = &self.agent {
                        a.sleep();
                    }
                }
                Action::AgentDecide { id, allow, always } => {
                    if let Some(a) = &self.agent {
                        a.decide(id, allow, always);
                    }
                    self.model.agent.approvals.retain(|r| r.id != id);
                    self.notes.remove_approval(id, self.model.screen);
                    self.invalidate_bar();
                }
                Action::AgentMute(muted) => {
                    if let Some(a) = &self.agent {
                        a.set_muted(muted);
                    }
                }
                Action::AgentSay(text) => match self.agent.as_ref().map(|a| a.say(&text)) {
                    Some(Ok(())) => {}
                    Some(Err(why)) => println!("the agent did not take what was typed: {why}"),
                    None => println!("nothing to say it to: the agent is not running"),
                },
                Action::AgentInterrupt => {
                    if let Some(a) = &self.agent {
                        a.interrupt();
                    }
                }
                Action::AgentVoice(on) => {
                    if let Some(a) = &self.agent {
                        a.set_voice(on);
                    }
                    self.prefs.voice = on;
                    self.save_prefs();
                }
                Action::SetMode(mode) => self.set_mode(mode),
                Action::FirewallAnswer { app, from } => {
                    if let Err(e) = net::answer_firewall(&app, from) {
                        // Watched again, the service says which questions
                        // still wait.
                        println!("the firewall did not take the answer about {app}: {e}");
                        self.firewall_watch = None;
                    }
                    self.model.firewall.retain(|q| q.app != app);
                    self.notes.show_questions(&self.display, &self.model);
                }
                Action::OpenNetworkSettings => {
                    self.close_popup_of(PopupKind::Wifi);
                    self.launch("settings", vec![String::from("network")]);
                }
                Action::SetVolume(v, muted) => self.set_volume(v, muted),
                Action::VolumeKey(key, step) => self.volume_key(key, step),
                Action::ShowDesktop => self.show_desktop(),
                Action::Lock => {
                    self.close_popup_of(PopupKind::Start);
                    if !matches!(self.display.lock(), Ok(Ok(()))) {
                        println!("the window system did not lock the screen");
                    }
                }
                Action::Power(what) => {
                    self.close_popup_of(PopupKind::Start);
                    self.begin_power_off(what);
                }
                Action::NextWallpaper => self.next_wallpaper(),
                Action::RefreshDesktop => self.refresh_desktop(),
                Action::Trash(path) => {
                    let Some(home) = self.model.account.as_ref().map(|a| a.home.clone()) else { continue };
                    match files::trash::Trash::of(&home).put(&self.fs, &path) {
                        Ok(_) => println!("moved {} to the Trash", path),
                        Err(e) => {
                            let name = files::path::file_name(&path);
                            let title = format!("Couldn't move “{name}” to the Trash");
                            self.post_notification(&title, &format!("Because {e}."), "files");
                        }
                    }
                    self.refresh_desktop();
                }
                Action::MoveInto(path, dir) => {
                    let name = files::path::file_name(&path).to_string();
                    let to = files::path::join(&dir, &self.fs.unique_name(&dir, &name));
                    match self.fs.move_to(&path, &to) {
                        Ok(()) => println!("moved {} into {}", path, dir),
                        Err(e) => {
                            let into = files::path::display_path(&dir);
                            let title = format!("Couldn't move “{name}” into {into}");
                            self.post_notification(&title, &format!("Because {e}."), "files");
                        }
                    }
                    self.refresh_desktop();
                }
            }
        }
    }

    /// Rebuilds the desktop's icons.
    fn refresh_desktop(&mut self) {
        self.desktop.refresh(&self.model, &self.fs);
        self.desktop_host.invalidate();
    }

    /// Brings the desktop's icons up to date when `~/Desktop` or the Trash
    /// changed (Files, the Terminal and the agent change them too), unless
    /// an icon is being dragged or a menu is open.
    fn poll_desktop(&mut self) {
        let now = runtime::time::now_ns();
        if now < self.next_desktop_poll {
            return;
        }
        self.next_desktop_poll = now + DESKTOP_POLL_NS;
        if !self.desktop.busy() && self.desktop.stale(&self.model, &self.fs) {
            self.refresh_desktop();
        }
    }

    /// Tells whoever is signed in what is wrong with everyone's files, once
    /// it is, for long enough to be seen.
    fn poll_trouble(&mut self) {
        let now = runtime::time::now_ns();
        if self.model.account.is_none() || self.startup.is_some() || now < self.next_trouble_poll {
            return;
        }
        self.next_trouble_poll = now + TROUBLE_POLL_NS;
        let found = self.vfs.as_ref().and_then(|vfs| vfs.trouble().ok()).flatten();
        if core::mem::replace(&mut self.trouble, found) == found {
            return;
        }
        let said = match found {
            None => return,
            Some(Trouble::Locked) => {
                ("Your files are locked", "Nothing you do now is kept. Restart to give the password.")
            }
            Some(Trouble::NotOpened) => {
                ("Your files could not be opened", "The disk is left as it is. Nothing you do now is kept.")
            }
            Some(Trouble::ReadOnly) => {
                ("Your files can only be read", "The disk is damaged or full: they cannot be changed.")
            }
            Some(Trouble::NotSaved) => {
                ("Your files are not being saved", "The disk does not take them. Veda keeps trying.")
            }
            Some(Trouble::Older) => {
                ("The last changes were lost", "The disk lost them as the computer went off. The rest is there.")
            }
        };
        println!("told the person: {}", said.0);
        let sender = notify::Sender { tile: ("warning", Icon::Warning), name: None };
        self.notes.post(&self.display, &self.model, said, sender, TROUBLE_SHOWN_NS);
    }

    /// Accepts connections (as many as allowed) and answers the `shell`
    /// protocol requests of the clients that sent any.
    fn serve(&mut self) {
        if let Some(l) = &self.listener {
            for (channel, who) in proto::accept_waiting(l) {
                let own = self.clients.iter().filter(|c| c.who.koid == who.koid).count();
                if self.clients.len() >= MAX_CLIENTS || own >= MAX_CLIENTS_EACH {
                    // Dropped: the client sees the connection closed.
                    println!("{} has too many connections to the shell; one refused", who.name);
                    continue;
                }
                self.next_client += 1;
                // Its first requests may be waiting already.
                self.ready.push(self.next_client);
                self.clients.push(Client { id: self.next_client, channel, who, loading: false });
            }
        }
        for id in core::mem::take(&mut self.ready) {
            let Some(i) = self.clients.iter().position(|c| c.id == id) else { continue };
            let mut client = self.clients.swap_remove(i);
            self.caller = client.who.clone();
            let alive = ipc::turn(|| client.channel.read().map(|msg| self.request(&mut client, msg)));
            if alive {
                self.clients.push(client);
            }
        }
    }

    /// Answers one request of `client`.
    fn request(&mut self, client: &mut Client, msg: Message) {
        if ipc::Header::of_request(&msg.bytes).is_ok_and(|h| h.ordinal == SET_WALLPAPER) {
            return self.wallpaper_request(client, msg);
        }
        match protocol::dispatch(self, msg) {
            Ok(reply) => {
                let _ = reply.send(&client.channel);
            }
            Err(e) => println!("bad request: {}", e),
        }
    }

    /// `shell::set_wallpaper`: the picture is loaded on the loader's
    /// thread, and the request answered once it is set. A client asks for
    /// one wallpaper at a time: a second request while its first loads is
    /// refused.
    fn wallpaper_request(&mut self, client: &mut Client, mut msg: Message) {
        let decoded = ipc::open(&mut msg).and_then(|(h, mut d)| {
            let path = String::decode(&mut d)?;
            d.finish()?;
            Ok((h, path))
        });
        let (header, path) = match decoded {
            Ok(v) => v,
            Err(_) => {
                if let Ok(h) = ipc::Header::parse(&msg.bytes) {
                    let _ = ipc::refuse(&client.channel, h, ipc::Refusal::Malformed);
                }
                return;
            }
        };
        if client.loading {
            return answer_wallpaper(&client.channel, header.txid, Err(ShellError::Unavailable));
        }
        // The shell reads every home; the program asking, only its own.
        if !wallpaper::may_show(client.who.service, &client.who.home, &path) {
            println!("{} named a picture outside its account's reach for the wallpaper", client.who.name);
            return answer_wallpaper(&client.channel, header.txid, Err(ShellError::NotFound));
        }
        match self.load_wallpaper(&path, Some((client.id, header.txid))) {
            None => client.loading = true,
            Some(result) => answer_wallpaper(&client.channel, header.txid, result),
        }
    }

    /// Restart or Shut down: every application window is asked to close
    /// first (see [`power`]), those in the background too.
    fn begin_power_off(&mut self, what: u32) {
        self.refresh_windows();
        if self.model.windows.is_empty() && self.model.background.is_empty() {
            return self.power_off(what);
        }
        for w in self.model.windows.iter().chain(&self.model.background) {
            let _ = self.display.close_window(w.id);
        }
        self.power = Some(power::PowerOff::new(what, runtime::time::now_ns()));
    }

    /// Follows a restart or shutdown that waits for the applications: on
    /// once none is left (or the user says so), off if the user cancels.
    /// One in the background that is still there when the card shows is
    /// brought to the front, where what it asks (unsaved work) shows.
    fn check_power(&mut self) {
        let Some(p) = &mut self.power else { return };
        let what = p.what;
        if self.model.windows.is_empty() && self.model.background.is_empty() {
            return self.power_off(what);
        }
        if p.waited(runtime::time::now_ns()) {
            for w in &self.model.background {
                let _ = self.display.activate_window(w.id);
            }
        }
        match p.pump(&self.display, &self.model, runtime::time::now_ns()) {
            Some(power::Choice::Force) => self.power_off(what),
            Some(power::Choice::Cancel) => self.power = None,
            None => {}
        }
    }

    /// Writes the home folder to disk and restarts or shuts down.
    fn power_off(&mut self, what: u32) {
        self.power = None;
        if let Some(vfs) = &self.vfs {
            vfs.set_timeout(SYNC_TIMEOUT_NS);
            let _ = vfs.sync();
            vfs.set_timeout(SERVICE_TIMEOUT_NS);
        }
        if what == power::SIGN_OUT {
            return self.sign_out();
        }
        let why = match self.launcher.as_ref().map(|l| l.power(what)) {
            Some(Ok(Ok(()))) => return,
            Some(Ok(Err(e))) => e.to_string(),
            Some(Err(_)) => "the launcher is not responding".to_string(),
            None => "the launcher is not available".to_string(),
        };
        let what = if what == proto::init::power::REBOOT { "restart" } else { "shut down" };
        println!("cannot {what}: {why}");
        self.post_notification(&format!("Couldn't {what}"), &format!("Because {why}."), "warning");
    }

    /// Follows the account signed in, as the accounts service says the
    /// accounts or the session changed (and, while it is away, asking now
    /// and then).
    fn check_accounts(&mut self) {
        let now = runtime::time::now_ns();
        let news = self.accounts.take_news();
        let retry = !self.accounts.connected() && now >= self.next_accounts_try;
        if !news && !retry {
            return;
        }
        if retry {
            self.next_accounts_try = now + ACCOUNTS_RETRY_NS;
        }
        let signed = self.accounts.signed_in();
        if signed == self.model.account {
            return;
        }
        let switched = signed.as_ref().map(|a| a.uid) != self.model.account.as_ref().map(|a| a.uid);
        self.model.account = signed;
        if switched {
            self.account_switched();
        }
        self.invalidate_all();
    }

    /// Another account is signed in, or none is: its desktop, wallpaper and
    /// choices take the last one's place (the system's wallpaper, with no
    /// one).
    fn account_switched(&mut self) {
        let home = self.model.account.as_ref().map(|a| a.home.clone());
        match &self.model.account {
            Some(a) => println!("the desktop is {}'s (user {})", a.full_name, a.uid),
            None => println!("no one is signed in: the desktop is the system's"),
        }
        // Whoever signs in is told too what is wrong.
        (self.trouble, self.next_trouble_poll) = (None, 0);
        self.model.previews = match (&self.vfs, &home) {
            (Some(v), Some(h)) => read_small(v, &background::config(h)).is_none_or(|t| background::previews_from(&t)),
            _ => true,
        };
        // Its mode, and whether the agent answers it aloud. The
        // conversation on the screen was the last account's.
        self.prefs = Self::read_prefs(self.vfs.as_ref(), home.as_deref());
        self.model.agent.thread.clear();
        // Nor are the agent's requests for approval, which only the account
        // it serves may answer (it withdraws them as the screen locks), and
        // that account's timers.
        self.model.agent.approvals.clear();
        self.model.agent.timers.clear();
        self.notes.remove_approvals(self.model.screen);
        if self.model.account.is_some() {
            // What the agent keeps for this account it tells an interface
            // that attaches: so the shell's does again. It may be the same
            // account as before, that the accounts service, starting again,
            // says is signed in, of which the agent hears nothing.
            (self.agent, self.next_agent_try) = (None, 0);
        } else if let Some(a) = &self.agent {
            a.set_voice(self.prefs.voice);
        }
        self.show_mode(self.prefs.mode);
        let remembered = self.vfs.as_ref().and_then(|v| wallpaper::remembered(v, home.as_deref()));
        let path =
            remembered.or_else(|| self.wallpapers().into_iter().next()).unwrap_or_else(|| wallpaper::PROCEDURAL.into());
        if path != self.model.wallpaper.path
            && let Some(Err(e)) = self.load_wallpaper(&path, None)
        {
            println!("wallpaper not changed: {:?}", e);
        }
        self.refresh_desktop();
    }

    /// Signs the account out, once its applications have closed: the screen
    /// locks first, so that nothing of its desktop shows as its session
    /// ends, and the lock screen then asks who signs in next.
    fn sign_out(&mut self) {
        if !matches!(self.display.lock(), Ok(Ok(()))) {
            println!("the window system did not lock the screen");
        }
        if let Err(why) = self.accounts.sign_out() {
            println!("cannot sign out: {why}");
            self.post_notification("Couldn't sign out", &format!("Because {why}."), "warning");
        }
    }

    /// Turns the launcher's crash reports into notifications, and takes the
    /// installed applications anew when they changed.
    fn check_tasks(&mut self) {
        let Some(ch) = self.task_events.take() else { return };
        let mut crashed = Vec::new();
        let mut apps_changed = false;
        let alive = loop {
            match ch.read() {
                Ok(msg) => match ipc::decode_event::<TaskEvent>(msg) {
                    Ok((_, TaskEvent::Crashed { name, .. })) => crashed.push(name),
                    Ok((_, TaskEvent::AppsChanged {})) => apps_changed = true,
                    Err(_) => {}
                },
                Err(abi::Error::ShouldWait) => break true,
                Err(_) => break false,
            }
        };
        if alive {
            self.task_events = Some(ch);
        }
        if apps_changed {
            self.refresh_apps();
        }
        for name in crashed {
            let (title, body, icon) = match self.model.app(&name) {
                Some(app) => (
                    app.name.clone(),
                    "It stopped because of an error. You can open it again from the start menu.",
                    app.id.clone(),
                ),
                None => (name, "It stopped because of an error.", String::from("warning")),
            };
            println!("{} closed unexpectedly", title);
            self.post_notification(&format!("{title} closed unexpectedly"), body, &icon);
        }
    }

    /// Brings the windows in the background that the user asked to close,
    /// and that are still there a moment later, to the front: the
    /// application asks something before it closes (unsaved work), which
    /// the user can only answer on the screen.
    fn check_closing(&mut self) {
        let now = runtime::time::now_ns();
        let mut due = Vec::new();
        self.closing.retain(|&(id, at)| {
            if now >= at {
                due.push(id);
            }
            now < at
        });
        for id in due {
            if self.model.background.iter().any(|w| w.id == id) {
                println!("window {id} in the background did not close: brought to the front");
                let _ = self.display.activate_window(id);
            }
        }
    }

    /// Takes the installed applications from the launcher again (packages
    /// added or removed some), for the start menu and the taskbar.
    fn refresh_apps(&mut self) {
        let Some(Ok(mut apps)) = self.launcher.as_ref().map(|l| l.apps()) else { return };
        apps::sort(&mut apps);
        self.model.apps = apps;
        println!("the applications changed ({} apps)", self.model.apps.len());
        self.invalidate_bar();
        if let Some(p) = &mut self.popup {
            p.host.invalidate();
        }
    }

    /// Blocks until a surface, client or timer needs attention.
    fn wait(&mut self) {
        let mut items: Vec<WaitItem> = Vec::new();
        let mut deadline = abi::DEADLINE_INFINITE;
        let mut add_host = |h: &Host, items: &mut Vec<WaitItem>| {
            items.push(h.wait_item());
            deadline = deadline.min(h.deadline());
        };
        add_host(&self.desktop_host, &mut items);
        if let Some(h) = &self.taskbar_host {
            add_host(h, &mut items);
        }
        if let Some(w) = &self.workspace {
            add_host(&w.host, &mut items);
        }
        if let Some(p) = &self.popup {
            add_host(&p.host, &mut items);
        }
        if let Some(p) = &self.agent_win {
            add_host(&p.host, &mut items);
        }
        if let Some(h) = self.power.as_ref().and_then(|p| p.host()) {
            add_host(h, &mut items);
        }
        if let Some(t) = &self.tooltip {
            add_host(t.host(), &mut items);
        }
        if let Some(h) = self.indicator.host() {
            add_host(h, &mut items);
        }
        for h in self.notes.hosts() {
            add_host(h, &mut items);
        }
        deadline = deadline.min(self.notes.deadline()).min(self.indicator.deadline());
        if let Some(p) = &self.power {
            deadline = deadline.min(p.deadline());
        }
        if let (Some(tip), None) = (&self.model.tip, &self.tooltip) {
            deadline = deadline.min(tip.since + tooltip::DELAY_NS);
        }
        if let Some(&(_, at)) = self.closing.iter().min_by_key(|&&(_, at)| at) {
            deadline = deadline.min(at);
        }
        let readable = signals::READABLE | signals::PEER_CLOSED;
        if let Some(l) = &self.listener {
            items.push(WaitItem { handle: l.raw(), signals: readable, ..Default::default() });
        }
        let first_client = items.len();
        for c in &self.clients {
            items.push(WaitItem { handle: c.channel.raw(), signals: readable, ..Default::default() });
        }
        if let Some(l) = &self.loader {
            items.push(WaitItem { handle: l.event_handle(), signals: signals::SIGNALED, ..Default::default() });
        }
        if let Some(c) = &self.task_events {
            items.push(WaitItem { handle: c.raw(), signals: readable, ..Default::default() });
        }
        if let Some(w) = &self.wifi_watch {
            items.push(WaitItem { handle: w.handle().raw(), signals: readable, ..Default::default() });
        }
        if let Some(ch) = &self.firewall_watch {
            items.push(WaitItem { handle: ch.raw(), signals: readable, ..Default::default() });
        }
        if let Some(news) = self.accounts.news_handle() {
            items.push(WaitItem { handle: news, signals: readable, ..Default::default() });
        } else {
            // The accounts service is away: asked again in a moment.
            deadline = deadline.min(runtime::time::now_ns() + ACCOUNTS_RETRY_NS);
        }
        match &self.agent {
            Some(a) => {
                items.push(WaitItem { handle: a.events_handle(), signals: readable, ..Default::default() });
                // The tray's orb moves while the agent talks or listens,
                // and as it falls asleep.
                if self.model.agent.active() || self.model.agent.settling(runtime::time::now_ns()) {
                    deadline = deadline.min(runtime::time::now_ns() + 33_000_000);
                }
            }
            None => deadline = deadline.min(self.next_agent_try),
        }
        if self.agent_closes_at != u64::MAX {
            deadline = deadline.min(self.agent_closes_at);
        }
        deadline = deadline.min(self.next_net_poll).min(self.next_desktop_poll).min(self.next_audio_poll);
        if self.model.account.is_some() && self.startup.is_none() {
            deadline = deadline.min(self.next_trouble_poll);
        }
        if let Some(s) = &self.startup {
            deadline = deadline.min(s.deadline());
        }
        items.truncate(abi::WAIT_MANY_MAX);
        if !self.model.actions.is_empty() {
            deadline = 0;
        }
        let _ = runtime::object::wait_many(&mut items, deadline);
        // The clients to read: those with something to read.
        for (c, it) in self.clients.iter().zip(items.iter().skip(first_client)) {
            if it.observed & it.signals != 0 {
                self.ready.push(c.id);
            }
        }
    }

    /// Runs until the display goes away (the window system stopped); `init`
    /// then restarts the shell along with it. Returns the exit code.
    fn run(&mut self) -> i32 {
        loop {
            self.pump();
            self.update_tooltip();
            let lost = |h: Option<&Host>| h.is_some_and(|h| h.window.closed);
            if self.desktop_host.window.closed
                || lost(self.taskbar_host.as_ref())
                || lost(self.workspace.as_ref().map(|w| &w.host))
            {
                println!("lost the display; exiting");
                return 2;
            }
            self.perform_actions();
            self.serve();
            self.take_wallpapers();
            self.check_power();
            self.check_closing();
            self.check_tasks();
            self.poll_network();
            self.poll_desktop();
            self.poll_trouble();
            self.poll_audio();
            self.check_wifi();
            self.check_firewall();
            self.check_agent();
            self.check_accounts();
            self.play_startup_sound();
            self.wait();
        }
    }

    /// Readies the startup sound once a sound card is there, saying then
    /// that the desktop may appear, and closes its stream once it has
    /// played (it plays as the desktop appears: `pump`).
    fn play_startup_sound(&mut self) {
        if self.startup.is_none() {
            return;
        }
        if self.audio.is_none() {
            self.refresh_audio();
        }
        if let Some(s) = &mut self.startup {
            if s.poll(self.audio.as_ref(), self.vfs.as_ref(), runtime::time::now_ns()) {
                self.desktop_may_appear();
            }
            if self.startup.as_ref().is_some_and(|s| s.done()) {
                self.startup = None;
            }
        }
    }

    /// Tells the window system that what comes with the desktop's first
    /// appearance is ready: the startup sequence may dissolve into it.
    fn desktop_may_appear(&self) {
        if let Ok(Err(e)) = self.display.desktop_ready() {
            println!("the window system does not take the desktop's appearance from the shell: {:?}", e);
        }
    }
}

/// Answers a `shell::set_wallpaper` request.
fn answer_wallpaper(channel: &Channel, txid: u32, result: Result<(), ShellError>) {
    let mut e = ipc::Encoder::with_header(SET_WALLPAPER, txid, ipc::FLAG_RESPONSE);
    result.encode(&mut e);
    let _ = e.send(channel);
}

impl protocol::Server for Shell {
    /// Not reached: `Shell::wallpaper_request` answers these once the
    /// picture is loaded.
    fn set_wallpaper(&mut self, _path: String) -> Result<(), ShellError> {
        Err(ShellError::Unavailable)
    }

    fn wallpaper(&mut self) -> String {
        self.model.wallpaper.path.clone()
    }

    /// A notification from the caller. A system service's shows the tile it
    /// names (the agent's ring); an application's shows that it is the
    /// application's, its tile and its name, whatever it says of itself.
    /// A process posts at most [`NOTES_PER_PERIOD`] in a period.
    fn notify(&mut self, title: String, body: String, icon: String) {
        let who = self.caller.clone();
        if !self.note_allowed(who.koid, runtime::time::now_ns()) {
            println!("{} posts too many notifications; one left out", who.name);
            return;
        }
        if who.service {
            return self.post_notification(&title, &body, &icon);
        }
        let (key, glyph, name) = match self.model.app(&who.name) {
            Some(app) => (app.id.clone(), apps::icon_for(app), app.name.clone()),
            None => {
                let name = if who.name.is_empty() { String::from("A program") } else { who.name.clone() };
                (String::from("program"), Icon::Info, name)
            }
        };
        let sender = notify::Sender { tile: (&key, glyph), name: Some(&name) };
        self.notes.post(&self.display, &self.model, (&title, &body), sender, notify::LIFETIME_NS);
    }

    fn wallpapers(&mut self) -> Vec<String> {
        Shell::wallpapers(self)
    }

    fn window_action(&mut self, window: u32, action: String) -> Result<(), ShellError> {
        if !(self.caller.service && self.caller.name == "agent") {
            return Err(ShellError::Unavailable);
        }
        use proto::display::arrangement;
        let r = match action.as_str() {
            "show_desktop" => {
                self.show_desktop();
                return Ok(());
            }
            "focus" => self.display.activate_window(window),
            "minimize" => self.display.minimize_window(window),
            "close" => self.display.close_window(window),
            "maximize" => self.display.arrange_window(window, arrangement::MAXIMIZE),
            "restore" => self.display.arrange_window(window, arrangement::RESTORE),
            "snap_left" => self.display.arrange_window(window, arrangement::SNAP_LEFT),
            "snap_right" => self.display.arrange_window(window, arrangement::SNAP_RIGHT),
            _ => return Err(ShellError::NotFound),
        };
        match r {
            Ok(Ok(())) => Ok(()),
            _ => Err(ShellError::NotFound),
        }
    }

    fn mode(&mut self) -> Mode {
        self.model.mode
    }

    /// The agent's alone: the user asked it for the other mode. The shell
    /// switches once this request is answered, as its own buttons do.
    fn set_mode(&mut self, mode: Mode) -> Result<(), ShellError> {
        if !(self.caller.service && self.caller.name == "agent") {
            return Err(ShellError::Unavailable);
        }
        self.model.push(Action::SetMode(mode));
        Ok(())
    }
}

fn main() {
    std::process::exit(run());
}

/// Runs the program; its exit code.
fn run() -> i32 {
    let display = match ui::window::connect() {
        Ok(d) => d,
        Err(e) => {
            println!("cannot connect to the display: {:?}", e);
            return 1;
        }
    };
    // The window system answers once the file system has given it its fonts,
    // and that may take minutes to start: it moves a home that an older Veda
    // made. So this first question may take as long as it needs.
    let screen = match display.screen_info() {
        Ok(s) => Rect::new(0, 0, s.width as i32, s.height as i32),
        Err(e) => {
            println!("cannot query the screen: {}", e);
            return 1;
        }
    };
    // From here on a window system, launcher or file system that hangs must
    // not freeze the desktop: calls to them give up after a while.
    display.set_timeout(SERVICE_TIMEOUT_NS);
    let vfs = proto::connect(vfs::NAME).ok().map(vfs::Client::new);
    let launcher = proto::connect(launcher::NAME).ok().map(launcher::Client::new);
    if let Some(c) = &vfs {
        c.set_timeout(SERVICE_TIMEOUT_NS);
    }
    if let Some(c) = &launcher {
        c.set_timeout(SERVICE_TIMEOUT_NS);
    }
    let task_events = launcher.as_ref().and_then(|l| l.watch().ok()).and_then(|r| r.ok());
    let audio = connect_running(audio::NAME).map(audio::Client::new);
    if let Some(a) = &audio {
        a.set_timeout(AUDIO_TIMEOUT_NS);
    }
    let mut apps = launcher.as_ref().and_then(|l| l.apps().ok()).unwrap_or_default();
    apps::sort(&mut apps);

    // The account signed in (none yet, as the system starts), whose
    // wallpaper and desktop show.
    let mut accounts = account::Accounts::connect();
    let signed = accounts.signed_in();
    let home = signed.as_ref().map(|a| a.home.clone());
    let wallpaper = wallpaper::chosen(vfs.as_ref(), home.as_deref(), screen.w, screen.h);

    let mut spec = WindowSpec::new("Desktop", screen.w as u32, screen.h as u32);
    spec.kind = WindowKind::Desktop;
    spec.x = 0;
    spec.y = 0;
    spec.resizable = false;
    spec.app_id = "shell".into();
    let desktop_host = match Host::new(&display, spec) {
        Ok(h) => h,
        Err(e) => {
            println!("cannot create the desktop: {:?}", e);
            return 1;
        }
    };
    let listener = proto::register(protocol::NAME).ok();
    if listener.is_none() {
        println!("cannot register the shell service");
    }
    // Whether the agent's window previews what works in the background, as
    // the user last chose.
    let previews = match (&vfs, &home) {
        (Some(v), Some(h)) => read_small(v, &background::config(h)).is_none_or(|t| background::previews_from(&t)),
        _ => true,
    };
    let model = Model {
        screen,
        mode: Mode::Desktop,
        apps,
        windows: Vec::new(),
        background: Vec::new(),
        background_since: Vec::new(),
        previews,
        wallpaper,
        wallpaper_generation: 0,
        wallpapers: vfs.as_ref().map(wallpaper::list).unwrap_or_default(),
        audio: None,
        wifi: None,
        wifi_networks: Vec::new(),
        wifi_error: None,
        wired_up: false,
        wired_label: String::new(),
        popup: None,
        dismissed: None,
        tip: None,
        agent: agent::AgentModel::default(),
        firewall: Vec::new(),
        account: signed,
        actions: Vec::new(),
    };
    // The mode the account showed last, and whether the agent answers it
    // aloud.
    let prefs = Shell::read_prefs(vfs.as_ref(), home.as_deref());
    let fs = files::Fs::connect();
    if let Some(c) = fs.client() {
        c.set_timeout(SERVICE_TIMEOUT_NS);
    }
    let mut desktop = desktop::Desktop::new();
    desktop.refresh(&model, &fs);
    let mut shell = Shell {
        display,
        vfs,
        fs,
        launcher,
        model,
        desktop_host,
        desktop,
        next_desktop_poll: 0,
        trouble: None,
        next_trouble_poll: 0,
        taskbar_host: None,
        taskbar: taskbar::Taskbar::new(),
        workspace: None,
        staging: Staging::default(),
        prefs,
        audio,
        next_audio_poll: 0,
        indicator: volume::Indicator::new(),
        popup: None,
        wifi_watch: None,
        firewall_watch: None,
        next_net_poll: 0,
        tooltip: None,
        notes: notify::Notifications::new(),
        note_counts: Vec::new(),
        listener,
        clients: Vec::new(),
        next_client: 0,
        ready: Vec::new(),
        caller: ClientIdentity::default(),
        loader: Loader::start(),
        loading: Vec::new(),
        next_ticket: 0,
        power: None,
        agent: None,
        agent_win: None,
        agent_opened_itself: false,
        agent_closes_at: u64::MAX,
        next_agent_try: 0,
        // Started with the system: the startup sound as the desktop appears.
        startup: runtime::env::args()
            .iter()
            .any(|a| a == "startup")
            .then(|| startup::StartupSound::new(runtime::time::now_ns())),
        task_events,
        hidden_by_show_desktop: Vec::new(),
        closing: Vec::new(),
        accounts,
        next_accounts_try: 0,
    };
    // The desktop's taskbar first, so that there is always a way back; then
    // the mode the account left.
    if !shell.open_taskbar() {
        return 1;
    }
    shell.refresh_windows();
    shell.refresh_audio();
    shell.show_mode(shell.prefs.mode);
    // Nothing comes with the desktop but the startup sound.
    if shell.startup.is_none() {
        shell.desktop_may_appear();
    }
    println!("desktop ready ({}x{}, {} apps)", screen.w, screen.h, shell.model.apps.len());
    shell.run()
}
