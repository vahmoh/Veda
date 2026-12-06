// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! `gpu` — NVIDIA's cards, in the Terminal: what cards the computer has
//! and whether NVIDIA's driver drives them, fetching that driver from
//! NVIDIA, and running Linux programs that compute on the cards (CUDA's),
//! all through the compute service ([NVIDIA](../../../../documentation/NVIDIA.md)
//! has the whole of it).
//!
//! A program run with `gpu run` is a Linux program in the GPU VM. It has
//! the files of the home the command was started in, and no others: the
//! command hands the service a connection to the file system of its own,
//! narrowed to that home. What the program writes comes to this terminal
//! and what is typed here goes to it, over a channel between the two that
//! the service only hands on; the command ends as the program ends, with
//! its status, and a program whose command is ended (Ctrl-C) is ended
//! too.

use std::io::{BufRead, Read, Write};

use abi::signals;
use gpu::{Command, USAGE, bytes};
use ipc::Bytes;
use proto::compute::stream::{self, Ended, Signal};
use proto::compute::{
    Driver, Failure, PROGRESS, Program, Progress, STREAM_BYTES, Stage, Status, Support, VmState, compute,
};
use proto::fs::{Place, vfs};
use runtime::object::Channel;
use runtime::time::Duration;

/// How long the service may take to answer a question; a program's start
/// (the GPU VM's and the driver's, first) and the fetching take as long as
/// they take.
const ASK_NS: u64 = 30_000_000_000;
/// How long NVIDIA's server may take to send its licence, and the most of
/// it that is shown.
const LICENCE_TIME: Duration = Duration::from_secs(30);
const LICENCE_BYTES: usize = 256 * 1024;

/// The command failed, having said why (status 1).
struct Failed;

fn fail(why: &str) -> Failed {
    eprintln!("gpu: {why}");
    Failed
}

/// The service's answer, or what to say of its failure.
fn answered<T>(r: Result<Result<T, Failure>, ipc::IpcError>) -> Result<T, Failed> {
    match r {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(f)) => Err(fail(&f.to_string())),
        Err(ipc::IpcError::Kernel(abi::Error::TimedOut)) => Err(fail("the compute service did not answer in time")),
        Err(e) => Err(fail(&format!("the compute service failed: {e}"))),
    }
}

fn connect() -> Result<compute::Client, Failed> {
    let channel = proto::connect(compute::NAME).map_err(|_| fail("the compute service is not running"))?;
    let service = compute::Client::new(channel);
    service.set_timeout(ASK_NS);
    Ok(service)
}

/// Whether the user agrees, asked on the terminal.
fn agree(question: &str) -> bool {
    print!("{question} [y/N] ");
    let _ = std::io::stdout().flush();
    let mut line = String::new();
    std::io::stdin().lock().read_line(&mut line).is_ok() && matches!(line.trim(), "y" | "Y" | "yes" | "Yes")
}

fn status(service: &compute::Client) -> Result<(), Failed> {
    let s: Status = answered(service.status().map(Ok))?;
    if s.cards.is_empty() {
        println!("This computer has no graphics card of NVIDIA's.");
    }
    for c in &s.cards {
        let verdict = match c.support {
            Support::Driven => "NVIDIA's driver drives it",
            Support::TooOld => "too old for NVIDIA's driver (older than the GeForce 16 and RTX 20 series)",
            Support::TooNew => "newer than the driver this release of Veda has",
            Support::Unknown => "it did not say what it is",
        };
        println!("{}  {}: {verdict}", c.card.address, c.name);
        if c.card.screen && !c.card.given {
            println!("         The screen is on this card: Veda does not compute on it yet.");
        } else if c.card.screen {
            println!("         The screen is on this card.");
        }
        if c.memory > 0 {
            println!("         {} MiB of its {} MiB of memory in use", c.used, c.memory);
        }
    }
    let driver = match s.driver {
        Driver::Installed => format!("NVIDIA's driver {} is here.", s.release),
        Driver::Fetching => {
            format!("NVIDIA's driver {} is being fetched: {} of {}.", s.release, bytes(s.done), bytes(s.size))
        }
        Driver::Absent if !s.usable => {
            format!("NVIDIA's driver {} is not here, and would have no card to drive on this computer.", s.release)
        }
        Driver::Absent => format!(
            "NVIDIA's driver {} is not here: `gpu install` fetches it from NVIDIA ({}).",
            s.release,
            bytes(s.size)
        ),
    };
    println!("{driver}");
    let programs = match s.programs {
        0 => String::from("no program"),
        1 => String::from("1 program"),
        n => format!("{n} programs"),
    };
    match s.vm {
        VmState::Running => println!("The GPU VM is running, with {programs} on the card."),
        VmState::Off => println!("The GPU VM is off: it starts with the first program."),
        VmState::Failed => println!("The GPU VM did not start."),
        VmState::Unavailable => println!("No GPU VM runs on this computer."),
    }
    if !s.problem.is_empty() {
        println!("{}", s.problem);
    }
    Ok(())
}

/// NVIDIA's licence, as NVIDIA's server has it, on the terminal; where it
/// cannot be fetched, where to read it.
fn licence(service: &compute::Client) -> Result<(), Failed> {
    let address = answered(service.licence().map(Ok))?;
    match web::http::get(&address, LICENCE_TIME, LICENCE_BYTES).and_then(web::http::Response::ok) {
        Ok(response) => {
            println!("{}", response.text().trim_end());
            println!("\n({address})");
            Ok(())
        }
        Err(e) => {
            println!("NVIDIA's licence for the driver is at {address}");
            Err(fail(&format!("it could not be fetched to show here: {e}")))
        }
    }
}

/// Shows how the fetching goes, from the service's events, until the
/// service lets go of its end.
fn show_progress(events: Channel) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let mut last = (Stage::Fetch, u64::MAX);
        loop {
            match events.read() {
                Ok(message) => {
                    let Ok((PROGRESS, p)) = ipc::decode_event::<Progress>(message) else { continue };
                    // A line for each tenth of the fetching, and one for
                    // each stage after it.
                    let tenth = p.done.saturating_mul(10).checked_div(p.total).unwrap_or(0);
                    if (p.stage, tenth) == last {
                        continue;
                    }
                    last = (p.stage, tenth);
                    match p.stage {
                        Stage::Fetch => println!("Fetched {} of {}", bytes(p.done), bytes(p.total)),
                        Stage::Verify => println!("It is the file NVIDIA published."),
                        Stage::Unpack if p.done == 0 => println!("Putting the files in place"),
                        Stage::Unpack => {}
                    }
                }
                Err(abi::Error::ShouldWait) => {
                    if events.wait(signals::READABLE | signals::PEER_CLOSED, abi::DEADLINE_INFINITE).is_err() {
                        return;
                    }
                }
                Err(_) => return,
            }
        }
    })
}

fn install(service: &compute::Client, agreed: bool) -> Result<(), Failed> {
    let s: Status = answered(service.status().map(Ok))?;
    if s.driver == Driver::Installed {
        println!("NVIDIA's driver {} is here already.", s.release);
        return Ok(());
    }
    if !agreed {
        let address = answered(service.licence().map(Ok))?;
        println!(
            "The driver is NVIDIA's own software, not Veda's and not free software. It is fetched\n\
             from NVIDIA ({}) to this computer, and used under NVIDIA's licence:\n\
             \n  {address}\n\n\
             `gpu licence` shows it here. The driver is kept in memory until this computer is\n\
             restarted, and is fetched again after that.",
            bytes(s.size)
        );
        if !agree("Have you read NVIDIA's licence, and do you agree to it?") {
            println!("Nothing was fetched.");
            return Ok(());
        }
    }
    let (ours, theirs) = Channel::create().map_err(|_| fail("no channel for the progress"))?;
    let shower = show_progress(ours);
    service.set_timeout(0);
    let installed = answered(service.install(true, Some(theirs)));
    let _ = shower.join();
    installed?;
    println!("NVIDIA's driver {} is here until this computer is restarted.", s.release);
    println!("`gpu run PROGRAM` runs a program on the card.");
    Ok(())
}

fn remove(service: &compute::Client, yes: bool) -> Result<(), Failed> {
    if !yes && !agree("Remove NVIDIA's driver, and end the programs on the card?") {
        println!("Nothing was removed.");
        return Ok(());
    }
    service.set_timeout(0);
    answered(service.remove())?;
    println!("NVIDIA's driver is removed.");
    Ok(())
}

/// A connection to the file system that reaches `home`, and nothing else:
/// the files of the program.
fn home_files(home: &str) -> Result<Channel, Failed> {
    let channel = proto::connect(vfs::NAME).map_err(|_| fail("the file system is not there"))?;
    let files = vfs::Client::new(channel);
    files.set_timeout(ASK_NS);
    match files.confine(vec![Place { path: home.into(), write: true }]) {
        Ok(Ok(())) => Ok(files.into_channel()),
        Ok(Err(e)) => Err(fail(&format!("the file system did not narrow a connection to {home} ({e})"))),
        Err(e) => Err(fail(&format!("the file system did not answer ({e})"))),
    }
}

/// Sends an event, waiting while the channel is full; `false` once the
/// other end is gone.
fn send<T: ipc::Encode + Clone>(channel: &Channel, ordinal: u32, payload: T) -> bool {
    loop {
        match ipc::send_event(channel, ordinal, payload.clone()) {
            Ok(()) => return true,
            Err(ipc::IpcError::Kernel(abi::Error::ShouldWait)) => {
                if channel.wait(signals::WRITABLE | signals::PEER_CLOSED, abi::DEADLINE_INFINITE).is_err() {
                    return false;
                }
            }
            Err(_) => return false,
        }
    }
}

/// Carries what is typed to the program, until the input ends or the
/// program is gone.
fn feed(stream: std::sync::Arc<Channel>) {
    std::thread::spawn(move || {
        let mut buffer = vec![0u8; STREAM_BYTES];
        let mut input = std::io::stdin().lock();
        loop {
            match input.read(&mut buffer) {
                // A signal ended the wait for input, not the input.
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Ok(0) | Err(_) => {
                    send(&stream, stream::INPUT_END, ());
                    return;
                }
                Ok(n) => {
                    if !send(&stream, stream::INPUT, Bytes(buffer.get(..n).unwrap_or_default().to_vec())) {
                        return;
                    }
                }
            }
        }
    });
}

/// Hands the signals this command is sent on to the program: Control-C
/// interrupts the program, in the GPU VM, and not this command, which
/// goes on to carry what the program says and ends as the program ends.
/// So does the request to end (`SIGTERM`, and `SIGHUP` when the terminal
/// goes). A program that does not end when asked is ended by `gpu stop`,
/// or with this command: closing its window ends both.
///
/// The signals are kept from every thread of the command (those started
/// after this have what the caller has) and waited for by one of their
/// own, so none of them ends a wait or a call anywhere else.
fn hand_signals_on(stream: std::sync::Arc<Channel>) {
    // SAFETY: a set of signals is plain numbers, which the calls fill in;
    // the calls read and write only what they are given.
    let set = unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        for signal in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
            libc::sigaddset(&mut set, signal);
        }
        if libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut()) != 0 {
            return;
        }
        set
    };
    std::thread::spawn(move || {
        loop {
            let mut signal = 0;
            // SAFETY: the call reads the set and writes the signal's number.
            if unsafe { libc::sigwait(&set, &mut signal) } != 0 {
                return;
            }
            let signal = if signal == libc::SIGINT { Signal::Interrupt } else { Signal::Terminate };
            if !send(&stream, stream::SIGNAL, signal) {
                return;
            }
        }
    });
}

/// Runs `file` on the card, and ends as it ends: its status.
fn run(
    service: &compute::Client,
    file: String,
    arguments: Vec<String>,
    set: &[(String, String)],
) -> Result<i32, Failed> {
    let home = std::env::var("HOME").unwrap_or_default();
    let current = std::env::current_dir().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
    let directory = gpu::directory(&current, &home).map_err(|why| fail(&why))?;
    let environment = gpu::environment(std::env::vars(), set);
    let files = home_files(&home)?;
    let (ours, theirs) = Channel::create().map_err(|_| fail("no channel for the program"))?;
    // The GPU VM and the driver start with the first program, which takes
    // some seconds; a person waiting is told so.
    let s: Status = answered(service.status().map(Ok))?;
    if s.vm != VmState::Running && s.driver == Driver::Installed {
        eprintln!("gpu: starting the GPU VM and NVIDIA's driver");
    }
    service.set_timeout(0);
    let program = Program { file, arguments, environment, directory, home, files, stream: theirs };
    // From before the program is started: a Control-C while the GPU VM
    // starts reaches the program as its first event.
    let stream = std::sync::Arc::new(ours);
    hand_signals_on(stream.clone());
    answered(service.run(program))?;
    feed(stream.clone());
    let (mut out, mut err) = (std::io::stdout(), std::io::stderr());
    loop {
        let mut message = match stream.read() {
            Ok(message) => message,
            Err(abi::Error::ShouldWait) => {
                if stream.wait(signals::READABLE | signals::PEER_CLOSED, abi::DEADLINE_INFINITE).is_err() {
                    return Err(fail("the program's end was not told"));
                }
                continue;
            }
            Err(_) => return Err(fail("the GPU VM ended, and the program with it")),
        };
        let Ok((header, mut d)) = ipc::open(&mut message) else { continue };
        match header.ordinal {
            stream::OUTPUT | stream::ERRORS => {
                let Ok(Bytes(bytes)) = <Bytes as ipc::Decode>::decode(&mut d) else { continue };
                let written = if header.ordinal == stream::OUTPUT {
                    out.write_all(&bytes).and_then(|()| out.flush())
                } else {
                    err.write_all(&bytes).and_then(|()| err.flush())
                };
                // The terminal is gone: so is the reason to go on.
                if written.is_err() {
                    return Ok(1);
                }
            }
            stream::ENDED => {
                let Ok(ended) = <Ended as ipc::Decode>::decode(&mut d) else {
                    return Err(fail("the program's end was not told"));
                };
                if !ended.problem.is_empty() {
                    return Err(fail(&ended.problem));
                }
                return Ok(gpu::exit_status(&ended));
            }
            _ => {}
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let command = match Command::parse(&args) {
        Ok(command) => command,
        Err(why) => {
            eprintln!("gpu: {why}\n\n{USAGE}");
            std::process::exit(2);
        }
    };
    let done = match command {
        Command::Help => {
            print!("{USAGE}");
            Ok(0)
        }
        Command::Status => connect().and_then(|s| status(&s)).map(|()| 0),
        Command::Licence => connect().and_then(|s| licence(&s)).map(|()| 0),
        Command::Install { agreed } => connect().and_then(|s| install(&s, agreed)).map(|()| 0),
        Command::Remove { yes } => connect().and_then(|s| remove(&s, yes)).map(|()| 0),
        Command::Stop => connect().and_then(|s| answered(s.stop())).map(|()| {
            println!("The GPU VM is stopped.");
            0
        }),
        Command::Run { file, arguments, set } => connect().and_then(|s| run(&s, file, arguments, &set)),
    };
    std::process::exit(done.unwrap_or(1));
}
