// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The automation scripts' language (`.vts` files): how the machine is to
//! be started, and the steps a script then takes, parsed and checked as a
//! whole before anything is built or booted ([`Script::parse`]), each
//! malformed line reported with its number. `automate` runs the steps.
//!
//! One command per line. Words are separated by spaces; `"..."` quotes a
//! word, and so does `'...'`, which keeps double quotes inside (JSON
//! arguments); `#` outside quotes starts a comment. Numbers are seconds,
//! fractions of the screen (0 to 1, from the top left) or as said:
//!
//! ```text
//! wait-serial "desktop ready" 60   # wait for a log line (timeout in s; see below)
//! wait-serial-count "joined" 3 60  # wait until the text has appeared 3 times since the last checkpoint
//! wait 2                           # sleep
//! shot target/veda/desktop.png [now]  # save a screenshot, once the screen has settled (`now`: at once)
//! expect-same A.png B.png [L T R B]  # fail unless two screenshots are alike (in a region: left, top, right, bottom)
//! expect-different A.png B.png [L T R B]  # fail unless they differ (in a region): something came, moved or went
//! expect-black A.png [L T R B]     # fail unless a screenshot is black (in a region)
//! move 0.5 0.5                     # move the pointer
//! click 0.1 0.97 [BUTTON]          # move, press and release (left, right, middle, wheel-up, wheel-down, ...)
//! drag 0.3 0.3 0.6 0.6             # press at A, move to B, release
//! mouse-down 0.3 0.3 / mouse-up    # press (at a point) and release separately
//! double-click 0.05 0.44           # two quick clicks
//! key ctrl-alt-t                   # press a key combination (QEMU's key codes)
//! key-down alt / key-up alt        # hold or release a single key
//! type "hello world"               # type text (a US keyboard's characters)
//! type-env ANTHROPIC_API_KEY       # type an environment variable (a secret: in neither script nor log)
//! loader-type "hello"              # type text at the boot loader, which asks for a password: `type` waits for Veda's keyboard
//! expect-serial "PASS"             # fail unless the log since the last checkpoint contains the text
//! reject-serial "panic"            # fail if it does
//! reject-serial-count "retry" 3    # fail if it holds the text in 3 lines or more
//! fail-on "PANIC"                  # abort later waits as soon as the text appears (anywhere in the log)
//! reset                            # reboot (disks are kept) until the loader starts; a checkpoint
//! restarted 120                    # wait until the machine has restarted itself and the loader starts; a checkpoint
//! expect-target-sound              # fail unless the target disk's partition table and FAT file systems are sound (the host's sgdisk and fsck.vfat check them)
//! expect-target-kept               # fail unless what was Linux's on the target disk (`target-disk N linux`) is as it was: its partitions, its data, its GRUB
//! checkpoint                       # later waits and expectations see only output from now on
//! link wired off                   # unplug (off) or plug in (on) the wired card's cable
//! qmp device_del '{"id":"kbd2"}'   # a QMP command, such as plugging USB devices in and out
//! expect-stick VEDA/LOGS/0001/VEDA.TXT "desktop ready"  # fail unless a file on the live system's stick contains the text
//! expect-audio                     # fail unless the recorded sound output holds more than silence
//! expect-audio-gapless [20]        # fail if it drops out (digital silence over 20 ms between its first and last sound)
//! mic-say "What time is it?" [6000]  # say it into the microphone in the tests' own voice (peak amplitude), which the stand-in for the listener reads, and wait until said
//! mic-wav FILE                     # play a WAV file (relative to the repository) into the microphone and wait
//! sound-keep [NAME]                # keep what the machine has played since the last sound-keep as NAME (without the quiet at its ends); with no name, forget it
//! mic-kept NAME                    # play what was kept as NAME into the microphone and wait: a sentence the computer's own voice said, as a user's
//! mic-silence 2                    # queue seconds of silence
//! mic-tone 1.5 [6000]              # queue seconds of a voice-like buzz (peak amplitude), for voice detection
//! mic-echo -6 250                  # the machine's sound output comes back into the microphone (gain dB, delay ms)
//! mic-music "Neon Horizon" -6      # a sample track plays into the microphone beside what is queued (gain dB), as music elsewhere in the room would
//! mic-music off                    # stop it (it also stops at its end)
//! ```
//!
//! A script with any of the steps below plays the language model the
//! agent thinks with: the agent asks the script's stand-in for one
//! (thinktest.rs), and what it asks waits there until the script says
//! what the model does. Asked nothing, the agent is given a notice to
//! ask about.
//!
//! ```text
//! agent-connected 120              # wait until the agent asks the script for its turns
//! agent-call open_app '{"app":"editor"}' [60]  # the model calls a function; waits for what comes of it, as the agent tells the model
//! agent-begin open_app '{"app":"editor"}'  # the model calls a function, and the script goes on while it runs
//! agent-begin use_app '{…}' use_app '{…}'   # it calls several in one answer: a name and its arguments each
//! agent-result "opened"            # fail unless what came of the last call contains the text
//! agent-result '"page":"processes","shown":1'  # ... or these JSON members, in one object, in any order
//! agent-text agent "Forty-two."    # the model answers with these words, which ends its turn
//! agent-write "One two three."     # the model answers with these words, a word a second: the script goes on meanwhile
//! agent-speak 4                    # the model answers with sentences the stand-in for the voice takes 4 s to say
//! agent-done                       # the model ends its turn without a word
//! agent-text user "Play some music"  # the user writes this to the agent, which asks the model about it
//! agent-mark                       # later agent-expect looks only at what the agent asks the model from now on
//! agent-expect "it was done" 30    # wait until the agent asks the model something with the text: in its instructions,
//!                                  # in the names of its functions, or in what is new in the conversation
//! ```
//!
//! A wait (`wait-serial`) is satisfied by a line of the serial log once
//! the line is whole (its end has been written), that holds the text after
//! the last `checkpoint` or `reset`, where no earlier wait matched: a wait
//! that follows a repeated action needs a new line, never the one the
//! first action's wait matched. Lines that no wait matched, which an
//! action could find already there, are left behind by a `checkpoint`.
//!
//! How the machine starts, which must be known before it does, any line
//! may say (each once, but for the ones that add up):
//!
//! ```text
//! boot-cmdline "run=settings"      # extra kernel command line (adds up)
//! net none                         # network: ethernet or none
//! nic e1000e                       # QEMU's model of the wired card
//! memory 2048                      # the machine's memory (MiB)
//! acpi-table touchpad              # add a table to the firmware's (automation/source/architectures/*/acpitest.rs; adds up)
//! firmware-variable Name GUID 7 0a0b  # add a variable (attributes, hex data) to the firmware's store (adds up)
//! sound hda                        # the sound card: virtio or hda (hda in a script that resets)
//! audio host                       # the host's loudspeakers and microphone instead of a WAV file (echo on real hardware)
//! audio silent                     # QEMU's silent sound system: the output is not recorded, the input records silence
//! live [writable]                  # boot the live system (`cargo automation iso`) from a USB stick (read-only unless writable)
//! input usb                        # USB keyboard and pointer (see `--input`)
//! usb net                          # QEMU's USB network adapter (CDC Ethernet) on the xHCI controller
//! gpu on                           # QEMU's 3D GPU (`gpu off`: the VGA alone); skipped where QEMU has none
//! nettest local                    # nettest checks the network against a server of the host's (no Internet)
//! model-disk 256                   # the machine has a model disk of 256 MiB, new and empty (without it, models are kept in memory)
//! target-disk 20480 [linux]        # the machine has a disk of 20480 MiB to install Veda on, in place of the home disk: empty, or
//!                                  # (`linux`) as a Linux leaves one, with GRUB on its EFI system partition, started by the firmware
//! web-server                       # the host's web server runs: {web} in the command line, typed text and the agent's calls is its address;
//!                                  # {driver} in the command line is the compute service's options for the stand-in for NVIDIA's installer it serves;
//!                                  # {models} the models service's for the stand-ins for a model and the engine, {speech} for those for speech
//! requires c-toolchain             # only with the C tests (`cargo automation toolchain`); skipped otherwise
//! requires native-toolchain        # only with GCC in the image (the same)
//! requires media                   # only with the media decoder (FFmpeg and dav1d, the same)
//! requires rust-toolchain          # only with the Rust test programs (the same)
//! requires linux-programs          # only with the Linux test programs (the driver VM's toolchain, `cargo automation linux`)
//! requires curl                    # only with curl (the same)
//! requires web                     # only with the browser (`cargo automation web`); skipped otherwise
//! requires python                  # only with Python (`cargo automation python`); skipped otherwise
//! requires models                  # only with the engine that runs language models (`cargo automation models`); skipped otherwise
//! requires disk-tools              # only where the host has sgdisk and GRUB's grub-mkstandalone; skipped otherwise
//! requires native-speed            # only where the processors are not emulated (ARM64's are on a PC); skipped otherwise
//! ```

use std::time::Duration;

use serde_json::Value;

use crate::architecture;
use crate::ovmfvars::{self, Variable};
use crate::qemu::{InputDevices, NetMode};
use crate::qmp;
use crate::util::Result;

/// A script, parsed and checked.
#[derive(Debug, Clone)]
pub struct Script {
    /// How the machine starts.
    pub boot: Boot,
    /// What it does then, each with its line (from one).
    pub steps: Vec<(usize, Step)>,
}

impl Script {
    /// Whether the kernel command line has `{driver}`: the script needs the
    /// stand-in for NVIDIA's installer (`drivertest`).
    pub fn uses_driver(&self) -> bool {
        self.boot.cmdline.iter().any(|arg| arg.contains("{driver}"))
    }

    /// Whether the kernel command line has `{models}`.
    pub fn uses_models(&self) -> bool {
        self.boot.cmdline.iter().any(|arg| arg.contains("{models}"))
    }

    /// `{models}` in the kernel command line is `options`: the models
    /// service's, which name the stand-ins for a model (on the host's web
    /// server) and for the engine.
    pub fn put_models(&mut self, options: &str) {
        for arg in &mut self.boot.cmdline {
            *arg = arg.replace("{models}", options);
        }
    }

    /// Whether the kernel command line has `{speech}`.
    pub fn uses_speech(&self) -> bool {
        self.boot.cmdline.iter().any(|arg| arg.contains("{speech}"))
    }

    /// `{speech}` in the kernel command line is `options`: the models
    /// service's, which name the stand-ins for the models of speech (on
    /// the host's web server), for the voice and for the listener.
    pub fn put_speech(&mut self, options: &str) {
        for arg in &mut self.boot.cmdline {
            *arg = arg.replace("{speech}", options);
        }
    }

    /// `{driver}` in the kernel command line is `options`: the compute
    /// service's, which name the stand-in on the host's web server.
    pub fn put_driver(&mut self, options: &str) {
        for arg in &mut self.boot.cmdline {
            *arg = arg.replace("{driver}", options);
        }
    }

    /// `{web}` in the kernel command line, the text typed, and the agent's
    /// calls and the results expected of them is the host's web server's
    /// `address`.
    pub fn put_web(&mut self, address: &str) {
        for arg in &mut self.boot.cmdline {
            *arg = arg.replace("{web}", address);
        }
        for (_, step) in &mut self.steps {
            match step {
                Step::Type(text) | Step::AgentResult(text) | Step::AgentCall { arguments: text, .. } => {
                    *text = text.replace("{web}", address);
                }
                Step::AgentBegin { arguments, more, .. } => {
                    for text in core::iter::once(arguments).chain(more.iter_mut().map(|(_, arguments)| arguments)) {
                        *text = text.replace("{web}", address);
                    }
                }
                _ => {}
            }
        }
    }
}

/// How a script's machine starts.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Boot {
    /// `boot-cmdline`: the kernel command line's arguments, in order.
    pub cmdline: Vec<String>,
    pub net: Option<NetMode>,
    pub nic: Option<String>,
    /// The machine's memory (MiB).
    pub memory: Option<u32>,
    /// `acpi-table`: the names of `Architecture::acpi_tests`' tables.
    pub acpi_tables: Vec<String>,
    pub firmware_variables: Vec<Variable>,
    /// The sound card: `virtio` or `hda` (`hda` for a script that resets,
    /// whether or not it says so).
    pub sound: Option<String>,
    pub audio: Audio,
    pub live: Option<Live>,
    pub input: Option<InputDevices>,
    pub usb_net: bool,
    /// QEMU's 3D GPU (`Some(true)`), its VGA alone (`Some(false)`).
    pub gpu: Option<bool>,
    /// `nettest local`: nettest checks the network against the host's
    /// server.
    pub nettest_local: bool,
    /// `web-server`: the host's web server runs, which `{web}` names.
    pub web_server: bool,
    /// `model-disk`: the machine has a model disk of so many MiB, new and
    /// empty.
    pub model_disk: Option<u32>,
    /// `target-disk`: the machine has a disk to install Veda on.
    pub target_disk: Option<Target>,
    pub requires: Vec<Requirement>,
}

impl Script {
    /// Whether the script points at parts of the screen, which only a screen
    /// of the size it is laid out for has where it says.
    pub fn is_laid_out(&self) -> bool {
        self.steps.iter().any(|(_, step)| match step {
            Step::Move(_) | Step::Click { .. } | Step::Drag { .. } | Step::MouseDown(_) | Step::DoubleClick(_) => true,
            Step::ExpectSame { region, .. }
            | Step::ExpectDifferent { region, .. }
            | Step::ExpectBlack { region, .. } => *region != SCREEN,
            _ => false,
        })
    }
}

/// Where a machine's sound goes.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Audio {
    /// The output recorded to a WAV file, no input.
    #[default]
    Recorded,
    /// The host's loudspeakers and microphone.
    Host,
    /// QEMU's silent sound system: an input that records silence at the
    /// card's pace, an output nothing records.
    Silent,
}

/// The live system's stick: read-only or writable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Live {
    ReadOnly,
    Writable,
}

/// What a script needs (`requires`): a part of the toolchain, the browser or
/// Python, or processors that run at their own speed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Requirement {
    /// The C test programs the cross compiler builds.
    CToolchain,
    /// GCC in the image.
    NativeToolchain,
    /// The media decoder.
    Media,
    /// The Rust test programs.
    RustToolchain,
    /// curl, which the toolchain's command builds last.
    Curl,
    /// The browser, with its web engine.
    Web,
    /// Python.
    Python,
    /// The engine that runs language models.
    Models,
    /// The Linux programs that test Linux compatibility, which Linux's
    /// toolchains build (`automation::compatibility`).
    LinuxPrograms,
    /// The machine's processors as fast as the build machine's, which QEMU
    /// runs them on, not emulated: the programs keep deadlines of their own
    /// (an application's start, as the agent waits for it; a call to the
    /// renderer), which emulation misses.
    NativeSpeed,
    /// The host's tools that make a disk as another system leaves one:
    /// `sgdisk` and GRUB's `grub-mkstandalone`.
    DiskTools,
}

impl Requirement {
    /// The part of the toolchain, as `toolchain::built` names it, if it is
    /// one.
    pub fn part(self) -> Option<&'static str> {
        match self {
            Requirement::CToolchain => Some("cross toolchain"),
            Requirement::NativeToolchain => Some("native toolchain"),
            Requirement::Media => Some("media libraries"),
            Requirement::RustToolchain => Some("rust toolchain"),
            Requirement::Curl
            | Requirement::Web
            | Requirement::Python
            | Requirement::Models
            | Requirement::LinuxPrograms
            | Requirement::NativeSpeed
            | Requirement::DiskTools => None,
        }
    }
}

/// A disk to install Veda on: its size (MiB), and what it holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Target {
    pub mib: u32,
    pub layout: Layout,
}

/// What a disk to install on holds at first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    /// Nothing: a new disk.
    Empty,
    /// What a Linux leaves: an EFI system partition with GRUB on it, a
    /// partition of Linux's, and free space; the firmware starts the GRUB.
    Linux,
}

/// A point on the screen, as fractions of its width and height.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

/// A region of the screen: left, top, right and bottom, as fractions.
pub type Region = [f64; 4];

/// The whole screen.
pub const SCREEN: Region = [0.0, 0.0, 1.0, 1.0];

/// What a script does, line by line.
#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    Wait(Duration),
    WaitSerial {
        text: String,
        timeout: Duration,
    },
    WaitSerialCount {
        text: String,
        count: usize,
        timeout: Duration,
    },
    /// A screenshot: its path as the script gives it, and whether it waits
    /// for the screen to settle (otherwise it is of the moment, as a
    /// game's or a video's must be).
    Shot {
        path: String,
        settle: bool,
    },
    ExpectSame {
        first: String,
        second: String,
        region: Region,
    },
    ExpectDifferent {
        first: String,
        second: String,
        region: Region,
    },
    ExpectBlack {
        shot: String,
        region: Region,
    },
    Move(Point),
    Click {
        at: Point,
        button: String,
    },
    Drag {
        from: Point,
        to: Point,
    },
    MouseDown(Point),
    MouseUp,
    DoubleClick(Point),
    Key(String),
    KeyDown(String),
    KeyUp(String),
    Type(String),
    /// Types the value of an environment variable.
    TypeEnv(String),
    /// Types at the boot loader.
    LoaderType(String),
    ExpectSerial(String),
    RejectSerial(String),
    /// Fail if the log since the last checkpoint holds the text in so
    /// many lines.
    RejectSerialCount {
        text: String,
        count: usize,
    },
    FailOn(String),
    Reset,
    /// The machine restarts itself: Veda's boot loader starts again
    /// within the time.
    Restarted(Duration),
    /// The target disk's partition table and FAT file systems are sound.
    ExpectTargetSound,
    /// What was Linux's on the target disk is as it was.
    ExpectTargetKept,
    Checkpoint,
    Link {
        up: bool,
    },
    Qmp {
        command: String,
        arguments: Value,
    },
    ExpectStick {
        path: String,
        text: String,
    },
    ExpectAudio,
    /// The longest silence allowed (ms).
    ExpectAudioGapless(f64),
    /// What to say in the tests' own voice (`testvoice`), and how loud.
    MicSay {
        text: String,
        peak: f64,
    },
    MicWav(String),
    /// The name to keep what the machine has played under, if it is kept.
    SoundKeep(Option<String>),
    MicKept(String),
    MicSilence(f64),
    MicTone {
        secs: f64,
        peak: f64,
    },
    MicEcho {
        gain_db: f64,
        delay_ms: f64,
    },
    /// A sample track (its title, and gain in dB) playing in the room, or
    /// none.
    MicMusic(Option<(String, f64)>),
    AgentConnected(Duration),
    AgentCall {
        name: String,
        arguments: String,
        timeout: Duration,
    },
    /// The model calls a function, and `more` of them (each a name and
    /// its arguments) in the same answer; what comes of them is not
    /// waited for.
    AgentBegin {
        name: String,
        arguments: String,
        more: Vec<(String, String)>,
    },
    AgentResult(String),
    AgentMark,
    AgentExpect {
        text: String,
        timeout: Duration,
    },
    /// The model answers with what takes so many seconds to say.
    AgentSpeak(u32),
    /// The model ends its turn without a word.
    AgentDone,
    /// What the model answers (`agent`), or what the user writes.
    AgentText {
        agent: bool,
        text: String,
    },
    /// What the model answers a word a second, while the script goes on.
    AgentWrite(String),
}

impl Script {
    /// Parses and checks `text`; the error lists every line that is wrong.
    pub fn parse(text: &str) -> Result<Script> {
        let mut boot = Boot::default();
        let mut steps = Vec::new();
        let mut errors = Vec::new();
        // Where each setting that is given once was given.
        let mut given: Vec<(&'static str, usize)> = Vec::new();
        for (index, line) in text.lines().enumerate() {
            let number = index + 1;
            let parsed = words(line).and_then(|words| {
                let mut line = Line { words, at: 1 };
                let Some(command) = line.words.first().cloned() else { return Ok(None) };
                let parsed = line.parse(&command, &mut boot, &mut given, number)?;
                line.end(&command)?;
                Ok(parsed)
            });
            match parsed {
                Ok(Some(step)) => steps.push((number, step)),
                Ok(None) => {}
                Err(e) => errors.push(format!("script line {number}: {e}")),
            }
        }
        // QEMU's virtio sound card keeps the buffers its streams hold across
        // a reset, and completes them once the next start has set the card
        // up again, writing their status into memory that is the next
        // start's by then (QEMU frees them since its 75d28444c7, of
        // September 2026): a machine that is reset has the HD Audio card.
        if steps.iter().any(|(_, s)| matches!(s, Step::Reset | Step::Restarted(_))) {
            match boot.sound.as_deref() {
                None | Some("hda") => boot.sound = Some("hda".into()),
                Some(other) => errors.push(format!(
                    "sound {other}: a script that resets the machine has the HD Audio card (`sound hda`), as \
                     QEMU's virtio sound card completes its buffers from before a reset into the next start's memory"
                )),
            }
        }
        if errors.is_empty() { Ok(Script { boot, steps }) } else { Err(errors.join("\n")) }
    }

    fn any(&self, f: impl Fn(&Step) -> bool) -> bool {
        self.steps.iter().any(|(_, step)| f(step))
    }

    /// Whether the script uses the test microphone.
    pub fn needs_mic(&self) -> bool {
        self.any(|s| {
            matches!(
                s,
                Step::MicSay { .. }
                    | Step::MicWav(_)
                    | Step::MicKept(_)
                    | Step::MicSilence(_)
                    | Step::MicTone { .. }
                    | Step::MicEcho { .. }
                    | Step::MicMusic(_)
            )
        })
    }

    /// Whether the script plays the language model the agent thinks
    /// with.
    pub fn needs_agent(&self) -> bool {
        self.any(|s| {
            matches!(
                s,
                Step::AgentConnected(_)
                    | Step::AgentCall { .. }
                    | Step::AgentBegin { .. }
                    | Step::AgentResult(_)
                    | Step::AgentMark
                    | Step::AgentExpect { .. }
                    | Step::AgentSpeak(_)
                    | Step::AgentDone
                    | Step::AgentText { .. }
                    | Step::AgentWrite(_)
            )
        })
    }

    /// Whether the script needs the machine to itself: the machine's sound
    /// coming back into the microphone (`mic-echo`) must keep in time with
    /// it, as loudspeakers' does, for the echo canceller to take it out,
    /// and machines running beside it put it out of time now and then.
    pub fn alone(&self) -> bool {
        self.any(|s| matches!(s, Step::MicEcho { .. }))
    }

    /// Whether the script resets the machine, which QEMU must then stay up
    /// across.
    pub fn resets(&self) -> bool {
        self.any(|s| matches!(s, Step::Reset | Step::Restarted(_)))
    }

    /// Whether the script types a secret (`type-env`), which the machine
    /// may keep (Settings stores a key on the home disk).
    pub fn types_secret(&self) -> bool {
        self.any(|s| matches!(s, Step::TypeEnv(_)))
    }
}

/// Splits a script line into words: see the module's overview.
fn words(line: &str) -> Result<Vec<String>> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut single = false;
    let mut any = false;
    for c in line.chars() {
        match c {
            '\'' if !quoted => {
                single = !single;
                any = true;
            }
            c if single => cur.push(c),
            '"' => {
                quoted = !quoted;
                any = true;
            }
            '#' if !quoted => break,
            c if c.is_whitespace() && !quoted => {
                if any {
                    out.push(std::mem::take(&mut cur));
                    any = false;
                }
            }
            c => {
                cur.push(c);
                any = true;
            }
        }
    }
    if quoted || single {
        return Err(format!("a quote ({}) is not closed", if quoted { '"' } else { '\'' }));
    }
    if any {
        out.push(cur);
    }
    Ok(out)
}

/// The words of a line, taken one at a time.
struct Line {
    words: Vec<String>,
    at: usize,
}

impl Line {
    fn next(&mut self) -> Option<String> {
        let word = self.words.get(self.at).cloned();
        self.at += 1;
        word
    }

    /// The next word, which must be there.
    fn text(&mut self, what: &str) -> Result<String> {
        self.next().ok_or_else(|| format!("missing {what}"))
    }

    /// The next word, a number.
    fn number(&mut self, what: &str) -> Result<f64> {
        let word = self.text(what)?;
        number(&word, what)
    }

    /// The next word, if there is one, as a number.
    fn optional_number(&mut self, what: &str) -> Result<Option<f64>> {
        match self.next() {
            Some(word) => number(&word, what).map(Some),
            None => Ok(None),
        }
    }

    /// The next word, seconds (`default` if there is none).
    fn seconds(&mut self, default: Option<f64>) -> Result<Duration> {
        let secs = match (self.optional_number("seconds")?, default) {
            (Some(secs), _) | (None, Some(secs)) => secs,
            (None, None) => return Err("missing seconds".into()),
        };
        Duration::try_from_secs_f64(secs).map_err(|_| format!("{secs} is not a time in seconds"))
    }

    /// The next word, a whole number.
    fn count<T: std::str::FromStr>(&mut self, what: &str) -> Result<T> {
        let word = self.text(what)?;
        word.parse().map_err(|_| format!("'{word}' is not {what}"))
    }

    /// The next two words, a point on the screen.
    fn point(&mut self) -> Result<Point> {
        Ok(Point { x: self.fraction("x")?, y: self.fraction("y")? })
    }

    /// The next word, a fraction of the screen.
    fn fraction(&mut self, what: &str) -> Result<f64> {
        let v = self.number(what)?;
        if (0.0..=1.0).contains(&v) {
            Ok(v)
        } else {
            Err(format!("{what} {v} is not a fraction of the screen (0 to 1)"))
        }
    }

    /// The rest of the line: a region (four fractions), or the whole
    /// screen without one.
    fn region(&mut self) -> Result<Region> {
        if self.at >= self.words.len() {
            return Ok(SCREEN);
        }
        let region = [self.fraction("left")?, self.fraction("top")?, self.fraction("right")?, self.fraction("bottom")?];
        if region[0] >= region[2] || region[1] >= region[3] {
            return Err(format!("the region {region:?} is empty (left, top, right, bottom)"));
        }
        Ok(region)
    }

    /// The next word, a value of `known`.
    fn one_of(&mut self, what: &str, known: &[&str]) -> Result<String> {
        let word = self.text(what)?;
        if known.contains(&word.as_str()) {
            Ok(word)
        } else {
            Err(format!("unknown {what} '{word}' ({})", known.join(", ")))
        }
    }

    /// Fails if words are left over.
    fn end(&self, command: &str) -> Result {
        match self.words.get(self.at..).filter(|rest| !rest.is_empty()) {
            Some(rest) => Err(format!("{command}: too many words ({})", rest.join(" "))),
            None => Ok(()),
        }
    }

    /// The step `command` stands for, or the boot setting it makes.
    fn parse(
        &mut self,
        command: &str,
        boot: &mut Boot,
        given: &mut Vec<(&'static str, usize)>,
        line: usize,
    ) -> Result<Option<Step>> {
        // A setting given once: where it was, if it was.
        let mut once = |name: &'static str| match given.iter().find(|(n, _)| *n == name) {
            Some((_, first)) => Err(format!("{name} is given on line {first} already")),
            None => {
                given.push((name, line));
                Ok(())
            }
        };
        let step = match command {
            "wait" => Step::Wait(self.seconds(None)?),
            "wait-serial" => Step::WaitSerial { text: self.text("text")?, timeout: self.seconds(Some(60.0))? },
            "wait-serial-count" => {
                let text = self.text("text")?;
                let count = self.count("a count")?;
                Step::WaitSerialCount { text, count, timeout: self.seconds(Some(60.0))? }
            }
            "shot" => {
                let path = self.text("file name")?;
                let settle = match self.next().as_deref() {
                    None => true,
                    Some("now") => false,
                    Some(other) => return Err(format!("shot: '{other}' is not `now`")),
                };
                Step::Shot { path, settle }
            }
            "expect-same" => Step::ExpectSame {
                first: self.text("file name")?,
                second: self.text("file name")?,
                region: self.region()?,
            },
            "expect-different" => Step::ExpectDifferent {
                first: self.text("file name")?,
                second: self.text("file name")?,
                region: self.region()?,
            },
            "expect-black" => Step::ExpectBlack { shot: self.text("file name")?, region: self.region()? },
            "move" => Step::Move(self.point()?),
            "click" => {
                let at = self.point()?;
                let button =
                    if self.at < self.words.len() { self.one_of("button", qmp::BUTTONS)? } else { "left".into() };
                Step::Click { at, button }
            }
            "drag" => Step::Drag { from: self.point()?, to: self.point()? },
            "mouse-down" => Step::MouseDown(self.point()?),
            "mouse-up" => Step::MouseUp,
            "double-click" => Step::DoubleClick(self.point()?),
            "key" => {
                let combo = self.text("keys")?;
                qmp::check_combo(&combo)?;
                Step::Key(combo)
            }
            "key-down" | "key-up" => {
                let key = self.text("key")?;
                if key.contains('-') {
                    return Err(format!("{command} takes one key, not '{key}'"));
                }
                qmp::check_combo(&key)?;
                if command == "key-down" { Step::KeyDown(key) } else { Step::KeyUp(key) }
            }
            "type" | "loader-type" => {
                let text = self.text("text")?;
                if let Some(c) = text.chars().find(|&c| qmp::keys_for(c).is_none()) {
                    return Err(format!("no key types {c:?}"));
                }
                if command == "type" { Step::Type(text) } else { Step::LoaderType(text) }
            }
            "type-env" => Step::TypeEnv(self.text("variable name")?),
            "expect-serial" => Step::ExpectSerial(self.text("text")?),
            "reject-serial" => Step::RejectSerial(self.text("text")?),
            "reject-serial-count" => {
                let text = self.text("text")?;
                Step::RejectSerialCount { text, count: self.count("a count")? }
            }
            "fail-on" => Step::FailOn(self.text("text")?),
            "reset" => Step::Reset,
            "restarted" => Step::Restarted(self.seconds(Some(120.0))?),
            "expect-target-sound" => Step::ExpectTargetSound,
            "expect-target-kept" => Step::ExpectTargetKept,
            "checkpoint" => Step::Checkpoint,
            "link" => {
                self.one_of("card", &["wired"])?;
                let state = self.one_of("state", &["on", "off", "up", "down"])?;
                Step::Link { up: matches!(state.as_str(), "on" | "up") }
            }
            "qmp" => {
                let command = self.text("command")?;
                let arguments = match self.next() {
                    Some(text) => serde_json::from_str::<Value>(&text).map_err(|e| format!("arguments: {e}"))?,
                    None => Value::Object(Default::default()),
                };
                if !arguments.is_object() {
                    return Err("arguments: not a JSON object".into());
                }
                Step::Qmp { command, arguments }
            }
            "expect-stick" => {
                let path = self.text("path")?;
                if path.split('/').any(|p| p.is_empty() || p == "." || p == "..") {
                    return Err(format!("{path} is not a path on the stick (such as VEDA/LOGS/0001/VEDA.TXT)"));
                }
                Step::ExpectStick { path, text: self.text("text")? }
            }
            "expect-audio" => Step::ExpectAudio,
            "expect-audio-gapless" => {
                let limit = self.optional_number("milliseconds")?.unwrap_or(20.0);
                if limit < 0.0 {
                    return Err(format!("{limit} is not a time in milliseconds"));
                }
                Step::ExpectAudioGapless(limit)
            }
            "mic-say" => {
                let text = self.text("text")?;
                if text.is_empty() || text.len() > testvoice::TEXT_BYTES {
                    return Err(format!("one sentence is 1 to {} bytes of text", testvoice::TEXT_BYTES));
                }
                let peak = self.optional_number("peak")?.unwrap_or(6000.0);
                if !(1.0..=32767.0).contains(&peak) {
                    return Err(format!("peak {peak} is not a sample's amplitude (1 to 32767)"));
                }
                Step::MicSay { text, peak }
            }
            "mic-wav" => Step::MicWav(self.text("file")?),
            "sound-keep" => Step::SoundKeep(self.next()),
            "mic-kept" => Step::MicKept(self.text("name")?),
            "mic-silence" => Step::MicSilence(self.seconds(None)?.as_secs_f64()),
            "mic-tone" => {
                let secs = self.seconds(None)?.as_secs_f64();
                let peak = self.optional_number("peak")?.unwrap_or(6000.0);
                if !(0.0..=32767.0).contains(&peak) {
                    return Err(format!("peak {peak} is not a sample's amplitude (0 to 32767)"));
                }
                Step::MicTone { secs, peak }
            }
            "mic-echo" => {
                let gain_db = self.number("gain (dB)")?;
                let delay_ms = self.number("delay (ms)")?;
                if !(0.0..=10_000.0).contains(&delay_ms) {
                    return Err(format!("delay {delay_ms} is not milliseconds (0 to 10000)"));
                }
                Step::MicEcho { gain_db, delay_ms }
            }
            "mic-music" => match self.text("track title")?.as_str() {
                "off" => Step::MicMusic(None),
                title => Step::MicMusic(Some((title.into(), self.optional_number("gain (dB)")?.unwrap_or(0.0)))),
            },
            "agent-connected" => Step::AgentConnected(self.seconds(Some(120.0))?),
            "agent-call" | "agent-begin" => {
                let name = self.text("function name")?;
                let arguments = self.next().unwrap_or_else(|| "{}".into());
                let object = |arguments: &str| serde_json::from_str::<Value>(arguments).is_ok_and(|v| v.is_object());
                if !object(&arguments) {
                    return Err(format!("arguments {arguments}: not a JSON object"));
                }
                if command == "agent-begin" {
                    // More calls of the same answer: a name and its
                    // arguments each.
                    let mut more = Vec::new();
                    while let Some(name) = self.next() {
                        let arguments = self.text(&format!("the arguments of {name}"))?;
                        if !object(&arguments) {
                            return Err(format!("arguments {arguments}: not a JSON object"));
                        }
                        more.push((name, arguments));
                    }
                    Step::AgentBegin { name, arguments, more }
                } else {
                    Step::AgentCall { name, arguments, timeout: self.seconds(Some(60.0))? }
                }
            }
            "agent-result" => Step::AgentResult(self.text("text")?),
            "agent-mark" => Step::AgentMark,
            "agent-expect" => Step::AgentExpect { text: self.text("text")?, timeout: self.seconds(Some(60.0))? },
            "agent-speak" => Step::AgentSpeak(self.count("seconds")?),
            "agent-done" => Step::AgentDone,
            "agent-text" => {
                let agent = match self.text("who said it (user or agent)")?.as_str() {
                    "agent" => true,
                    "user" => false,
                    other => return Err(format!("{other} said nothing: user or agent")),
                };
                Step::AgentText { agent, text: self.text("what was said")? }
            }
            "agent-write" => Step::AgentWrite(self.text("what the model writes")?),
            // How the machine starts.
            "boot-cmdline" => {
                let argument = self.text("arguments")?;
                if argument.trim().is_empty() {
                    return Err("no arguments".into());
                }
                boot.cmdline.push(argument);
                return Ok(None);
            }
            "net" => {
                once("net")?;
                let mode = self.text("mode")?;
                boot.net = Some(NetMode::parse(&mode).ok_or(format!("unknown network '{mode}' (ethernet, none)"))?);
                return Ok(None);
            }
            "nic" => {
                once("nic")?;
                let model = self.text("model")?;
                if model.is_empty() || !model.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
                    return Err(format!("'{model}' is not one of QEMU's network card models (such as e1000e, igb)"));
                }
                boot.nic = Some(model);
                return Ok(None);
            }
            "memory" => {
                once("memory")?;
                let mib: u32 = self.count("a size in MiB")?;
                if mib < 256 {
                    return Err(format!("{mib} MiB is too little for Veda"));
                }
                boot.memory = Some(mib);
                return Ok(None);
            }
            "acpi-table" => {
                let name = self.one_of("ACPI table", architecture::current().acpi_tests.names)?;
                boot.acpi_tables.push(name);
                return Ok(None);
            }
            "firmware-variable" => {
                let (name, guid) = (self.text("name")?, self.text("GUID")?);
                let (attributes, data) = (self.text("attributes")?, self.text("data")?);
                let guid = ovmfvars::guid(&guid).ok_or(format!("{guid} is not a GUID"))?;
                let attributes = u32::from_str_radix(attributes.trim_start_matches("0x"), 16)
                    .map_err(|_| format!("attributes {attributes} are not hex"))?;
                let bytes = hex_bytes(&data).ok_or(format!("data {data} is not hex bytes"))?;
                boot.firmware_variables.push(Variable { name, guid, attributes, data: bytes });
                return Ok(None);
            }
            "sound" => {
                once("sound")?;
                boot.sound = Some(self.one_of("sound card", &["virtio", "hda"])?);
                return Ok(None);
            }
            "audio" => {
                once("audio")?;
                boot.audio = match self.one_of("sound system", &["host", "silent"])?.as_str() {
                    "host" => Audio::Host,
                    _ => Audio::Silent,
                };
                return Ok(None);
            }
            "live" => {
                once("live")?;
                boot.live = Some(match self.next().as_deref() {
                    None => Live::ReadOnly,
                    Some("writable") => Live::Writable,
                    Some(other) => return Err(format!("live: '{other}' is not `writable`")),
                });
                return Ok(None);
            }
            "input" => {
                once("input")?;
                let v = self.text("devices")?;
                boot.input =
                    Some(InputDevices::parse(&v).ok_or(format!("unknown input devices '{v}' (standard, usb)"))?);
                return Ok(None);
            }
            "usb" => {
                once("usb")?;
                self.one_of("USB device", &["net"])?;
                boot.usb_net = true;
                return Ok(None);
            }
            "gpu" => {
                once("gpu")?;
                boot.gpu = Some(self.one_of("GPU", &["on", "off"])? == "on");
                return Ok(None);
            }
            "nettest" => {
                once("nettest")?;
                self.one_of("network checks", &["local"])?;
                boot.nettest_local = true;
                return Ok(None);
            }
            "requires" => {
                let what = self.one_of(
                    "requirement",
                    &[
                        "c-toolchain",
                        "native-toolchain",
                        "media",
                        "rust-toolchain",
                        "curl",
                        "web",
                        "python",
                        "models",
                        "linux-programs",
                        "native-speed",
                        "disk-tools",
                    ],
                )?;
                boot.requires.push(match what.as_str() {
                    "c-toolchain" => Requirement::CToolchain,
                    "native-toolchain" => Requirement::NativeToolchain,
                    "media" => Requirement::Media,
                    "curl" => Requirement::Curl,
                    "web" => Requirement::Web,
                    "python" => Requirement::Python,
                    "models" => Requirement::Models,
                    "linux-programs" => Requirement::LinuxPrograms,
                    "native-speed" => Requirement::NativeSpeed,
                    "disk-tools" => Requirement::DiskTools,
                    _ => Requirement::RustToolchain,
                });
                return Ok(None);
            }
            "web-server" => {
                once("web-server")?;
                boot.web_server = true;
                return Ok(None);
            }
            "model-disk" => {
                once("model-disk")?;
                let mib: u32 = self.count("a size in MiB")?;
                if mib < 16 {
                    return Err(format!("{mib} MiB is too little for a model disk"));
                }
                boot.model_disk = Some(mib);
                return Ok(None);
            }
            "target-disk" => {
                once("target-disk")?;
                let mib: u32 = self.count("a size in MiB")?;
                if mib < 1024 {
                    return Err(format!("{mib} MiB is too little for a disk to install on"));
                }
                let layout = match self.at < self.words.len() {
                    true if self.one_of("layout", &["empty", "linux"])? == "linux" => Layout::Linux,
                    _ => Layout::Empty,
                };
                boot.target_disk = Some(Target { mib, layout });
                return Ok(None);
            }
            other => return Err(format!("unknown command '{other}'")),
        };
        Ok(Some(step))
    }
}

/// `word` as a number (`what`, for the error).
fn number(word: &str, what: &str) -> Result<f64> {
    word.parse::<f64>().ok().filter(|v| v.is_finite()).ok_or_else(|| format!("'{word}' is not a number ({what})"))
}

/// Hexadecimal digits as bytes, two digits each; none for no digits.
fn hex_bytes(text: &str) -> Option<Vec<u8>> {
    if text.is_empty() || !text.len().is_multiple_of(2) || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).ok()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util;

    fn steps(text: &str) -> Vec<Step> {
        Script::parse(text).unwrap().steps.into_iter().map(|(_, s)| s).collect()
    }

    fn error(text: &str) -> String {
        Script::parse(text).unwrap_err()
    }

    #[test]
    fn words_honour_quotes_and_comments() {
        assert_eq!(words(r#"type "a # b" 'c "d"' e # f"#).unwrap(), ["type", "a # b", r#"c "d""#, "e"]);
        assert_eq!(words(r#"say """#).unwrap(), ["say", ""]);
        assert_eq!(words("   # only a comment").unwrap(), Vec::<String>::new());
        assert!(words(r#"wait-serial "open"#).is_err_and(|e| e.contains('"')));
        assert!(words("qmp x '{").is_err_and(|e| e.contains('\'')));
    }

    #[test]
    fn steps_have_their_lines_and_defaults() {
        let script = Script::parse("# a comment\n\nwait 1.5\nwait-serial \"ready\"\nclick 0.5 0.25 right\n").unwrap();
        assert_eq!(
            script.steps,
            [
                (3, Step::Wait(Duration::from_millis(1500))),
                (4, Step::WaitSerial { text: "ready".into(), timeout: Duration::from_secs(60) }),
                (5, Step::Click { at: Point { x: 0.5, y: 0.25 }, button: "right".into() }),
            ]
        );
        assert_eq!(steps("expect-black a.png"), [Step::ExpectBlack { shot: "a.png".into(), region: SCREEN }]);
        assert_eq!(
            steps("expect-same a.png b.png 0 0 1 0.93"),
            [Step::ExpectSame { first: "a.png".into(), second: "b.png".into(), region: [0.0, 0.0, 1.0, 0.93] }]
        );
        assert_eq!(
            steps("expect-different a.png b.png"),
            [Step::ExpectDifferent { first: "a.png".into(), second: "b.png".into(), region: SCREEN }]
        );
        assert_eq!(steps("link wired off"), [Step::Link { up: false }]);
        assert_eq!(
            steps("mic-say \"What time is it?\"\nmic-say Hello 900"),
            [
                Step::MicSay { text: "What time is it?".into(), peak: 6000.0 },
                Step::MicSay { text: "Hello".into(), peak: 900.0 }
            ]
        );
        assert!(Script::parse(&format!("mic-say {}", "x".repeat(256))).is_err());
        assert!(Script::parse("mic-say Hello").unwrap().needs_mic());
        assert_eq!(
            steps("sound-keep\nsound-keep name\nmic-kept name"),
            [Step::SoundKeep(None), Step::SoundKeep(Some("name".into())), Step::MicKept("name".into())]
        );
        assert!(Script::parse("mic-kept name").unwrap().needs_mic());
        assert!(!Script::parse("sound-keep name").unwrap().needs_mic());
        assert!(Script::parse("mic-kept").is_err_and(|e| e.contains("missing name")));
        assert_eq!(
            steps("mic-music \"Neon Horizon\" -6\nmic-music Rain\nmic-music off"),
            [
                Step::MicMusic(Some(("Neon Horizon".into(), -6.0))),
                Step::MicMusic(Some(("Rain".into(), 0.0))),
                Step::MicMusic(None)
            ]
        );
        assert_eq!(
            steps(r#"agent-call open_app '{"app":"editor"}'"#),
            [Step::AgentCall {
                name: "open_app".into(),
                arguments: r#"{"app":"editor"}"#.into(),
                timeout: Duration::from_secs(60)
            }]
        );
        assert_eq!(
            steps(r#"agent-begin open_app '{"app":"editor"}'"#),
            [Step::AgentBegin { name: "open_app".into(), arguments: r#"{"app":"editor"}"#.into(), more: Vec::new() }]
        );
        assert_eq!(
            steps(r#"agent-begin open_app '{"app":"editor"}' get_status '{}'"#),
            [Step::AgentBegin {
                name: "open_app".into(),
                arguments: r#"{"app":"editor"}"#.into(),
                more: vec![("get_status".into(), "{}".into())]
            }]
        );
        assert_eq!(steps(r#"agent-write "One two.""#), [Step::AgentWrite("One two.".into())]);
    }

    #[test]
    fn malformed_lines_are_refused_with_their_numbers() {
        let cases = [
            ("wait -1", "-1 is not a time"),
            ("wait NaN", "not a number"),
            ("wait inf", "not a number"),
            ("wait-serial \"x\" -5", "-5 is not a time"),
            ("wait-serial", "missing text"),
            ("wait-serial \"x\" 10 more", "too many words"),
            ("wait-serial-count x many", "not a count"),
            ("reject-serial-count x many", "not a count"),
            ("reject-serial-count x", "missing a count"),
            ("click 1.5 0.5", "not a fraction"),
            ("click 0.5 0.5 sideways", "unknown button"),
            ("expect-same a.png b.png 0 0 1", "missing bottom"),
            ("expect-black a.png 0.5 0 0.5 1", "is empty"),
            ("key ctrl-enter", "'enter'"),
            ("key-down altgr", "'altgr' is not one of QEMU's key codes"),
            ("key-up ctrl-alt", "takes one key"),
            ("shot a.png later", "not `now`"),
            ("type \"café\"", "no key types 'é'"),
            ("loader-type \"café\"", "no key types 'é'"),
            ("link wifi off", "unknown card"),
            ("link wired sideways", "unknown state"),
            ("qmp device_del '{\"id\":'", "arguments"),
            ("qmp device_del '[1]'", "not a JSON object"),
            ("agent-call open_app '{nope}'", "not a JSON object"),
            ("expect-stick VEDA/../X \"y\"", "not a path"),
            ("mic-tone 1 40000", "peak"),
            ("mic-say", "missing text"),
            ("mic-say \"\"", "one sentence"),
            ("mic-say hello 0", "peak"),
            ("mic-echo -6", "missing delay"),
            ("mic-music", "missing track title"),
            ("mic-music Rain loud", "not a number"),
            ("net wifi", "unknown network"),
            ("requires gcc", "unknown requirement"),
            ("usb disk", "unknown USB device"),
            ("audio loud", "unknown sound system"),
            ("live sometimes", "not `writable`"),
            ("gpu maybe", "unknown GPU"),
            ("acpi-table battery", "unknown ACPI table"),
            ("firmware-variable A 1234 7 00", "not a GUID"),
            ("firmware-variable A 02f9af02-7734-4233-b43d-93fe5aa35db3 7 0", "not hex bytes"),
            ("memory 64", "too little"),
            ("frobnicate", "unknown command 'frobnicate'"),
            ("say \"open", "not closed"),
        ];
        for (line, why) in cases {
            let e = error(&format!("wait 1\n{line}\n"));
            assert!(e.starts_with("script line 2: ") && e.contains(why), "{line}: {e}");
        }
        // Every wrong line is reported, each with its number.
        let e = error("wait x\nwait 1\nnet none\nnet none\n");
        assert_eq!(e.lines().count(), 2, "{e}");
        assert!(e.contains("script line 1: ") && e.contains("script line 4: net is given on line 3 already"), "{e}");
    }

    #[test]
    fn how_the_machine_starts() {
        let script = Script::parse(
            "boot-cmdline \"run=a\"\nnet none\nnic igb\nmemory 2048\nacpi-table touchpad\nacpi-table nhlt\n\
             firmware-variable A 02f9af02-7734-4233-b43d-93fe5aa35db3 0x7 0a0b\nsound virtio\naudio silent\n\
             live writable\ninput usb\nusb net\ngpu on\nnettest local\nrequires media\n\
             requires native-speed\nrequires curl\nboot-cmdline \"b=c\"\nwait 1\n",
        )
        .unwrap();
        let boot = &script.boot;
        assert_eq!(boot.cmdline, ["run=a", "b=c"]);
        assert_eq!((boot.net, boot.nic.as_deref()), (Some(NetMode::None), Some("igb")));
        assert_eq!(
            (boot.memory, boot.acpi_tables.as_slice()),
            (Some(2048), &["touchpad".to_string(), "nhlt".into()][..])
        );
        assert_eq!(boot.firmware_variables[0].attributes, 7);
        assert_eq!(boot.firmware_variables[0].data, [10, 11]);
        assert_eq!(
            (boot.sound.as_deref(), boot.audio, boot.live),
            (Some("virtio"), Audio::Silent, Some(Live::Writable))
        );
        assert_eq!((boot.input, boot.usb_net, boot.gpu), (Some(InputDevices::Usb), true, Some(true)));
        assert!(boot.nettest_local && !script.needs_agent());
        assert_eq!(boot.requires, [Requirement::Media, Requirement::NativeSpeed, Requirement::Curl]);
        assert_eq!(script.steps.len(), 1);
        assert_eq!(Script::parse("wait 1\n").unwrap().boot, Boot::default());
    }

    #[test]
    fn a_machine_that_is_reset_has_the_hd_audio_card() {
        let sound = |text: &str| Script::parse(text).map(|s| s.boot.sound);
        assert_eq!(sound("wait 1\n"), Ok(None));
        assert_eq!(sound("sound virtio\n"), Ok(Some("virtio".into())));
        assert_eq!(sound("wait 1\nreset\n"), Ok(Some("hda".into())));
        assert_eq!(sound("sound hda\nreset\n"), Ok(Some("hda".into())));
        assert!(sound("sound virtio\nreset\n").is_err_and(|e| e.contains("sound hda")));
        assert!(Script::parse("reset  # and start again\n").unwrap().resets());
        assert!(Script::parse("# reset\n").unwrap().steps.is_empty());
        assert!(Script::parse("reset-later\n").is_err());
    }

    /// A script that installs Veda: the disk it installs on, the restart
    /// the installer asks for, and the host's checks of the disk.
    #[test]
    fn a_script_installs_on_a_target_disk() {
        let script = Script::parse("target-disk 24576 linux\nrestarted 90\nexpect-target-sound\nexpect-target-kept\n");
        let script = script.unwrap();
        assert_eq!(script.boot.target_disk, Some(Target { mib: 24576, layout: Layout::Linux }));
        let steps: Vec<&Step> = script.steps.iter().map(|(_, step)| step).collect();
        let restarted = Step::Restarted(Duration::from_secs(90));
        assert_eq!(steps, [&restarted, &Step::ExpectTargetSound, &Step::ExpectTargetKept]);
        // A machine that restarts itself stays up across it, with the
        // sound card a reset needs.
        assert!(script.resets());
        assert_eq!(script.boot.sound.as_deref(), Some("hda"));

        let empty = Script::parse("target-disk 8192\nrestarted\n").unwrap();
        assert_eq!(empty.boot.target_disk, Some(Target { mib: 8192, layout: Layout::Empty }));
        assert_eq!(empty.steps[0].1, Step::Restarted(Duration::from_secs(120)));
        assert_eq!(Script::parse("target-disk 8192 empty\n").unwrap().boot.target_disk, empty.boot.target_disk);

        for (line, why) in [
            ("target-disk 512", "too little"),
            ("target-disk 8192 windows", "layout"),
            ("target-disk 8192\ntarget-disk 8192", "given on line"),
            ("requires disk-tool", "unknown requirement"),
        ] {
            assert!(Script::parse(&format!("{line}\n")).is_err_and(|e| e.contains(why)), "{line}");
        }
        assert_eq!(Script::parse("requires disk-tools\n").unwrap().boot.requires, [Requirement::DiskTools]);
    }

    #[test]
    fn what_a_script_needs() {
        let script = Script::parse("mic-echo -6 250\nagent-speak 2\ntype-env KEY\n").unwrap();
        assert!(script.needs_mic() && script.needs_agent() && script.alone() && script.types_secret());
        let plain = Script::parse("wait 1\nkey ret\n").unwrap();
        assert!(!plain.needs_mic() && !plain.needs_agent() && !plain.alone() && !plain.types_secret());
        // Music in the room keeps no time with the machine.
        let music = Script::parse("mic-music Rain -6\n").unwrap();
        assert!(music.needs_mic() && !music.alone());
    }

    /// Every script in the repository is one the interpreter runs.
    #[test]
    fn scripts_that_point_at_the_screen_are_laid_out() {
        let laid_out = |text: &str| Script::parse(text).unwrap().is_laid_out();
        assert!(laid_out("click 0.5 0.5\n"));
        assert!(laid_out("shot a.png\nshot b.png\nexpect-same a.png b.png 0 0 0.5 1\n"));
        assert!(!laid_out("key ret\ntype \"hello\"\nshot a.png\nexpect-black a.png\n"));
    }

    #[test]
    fn every_script_in_the_repository_parses() {
        let root = util::workspace_root();
        let mut count = 0;
        for dir in ["verification", "documentation"] {
            for path in util::files_under(&root.join(dir)).unwrap() {
                if path.extension().is_some_and(|e| e == "vts") {
                    let text = std::fs::read_to_string(&path).unwrap();
                    if let Err(e) = Script::parse(&text) {
                        panic!("{}:\n{e}", path.display());
                    }
                    count += 1;
                }
            }
        }
        assert!(count > 50, "only {count} scripts found");
    }
}
