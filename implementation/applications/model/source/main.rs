// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! `model` — the language models that run on this computer, in the
//! Terminal: what the computer has to run them with, which models fit it
//! and which Veda suggests, fetching and removing them, and talking with
//! one, all through the models service
//! ([MODELS](../../../../documentation/MODELS.md) has the whole of it).
//!
//! Fetching and removing are an administrator's to do; anyone signed in
//! may talk with a model that is here. A model's answer is written as it
//! comes; what it thinks before it answers is written dimmed, where the
//! terminal can.
//!
//! Control-C stops what the command is doing, in order: an answer is
//! stopped where it is (and a conversation goes on from the next
//! question), a fetch is stopped with what has arrived kept, and the
//! command ends with the status of a program that was interrupted.

use std::io::{BufRead, IsTerminal, Write};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use model::{Command, Piece, Turn, USAGE, bar, bytes, request};
use proto::models::{
    Answer, Cuda, Engine, Failure, Fit, Kept, Model, PROGRESS, Placement, Progress, Said, Stage, Status, Store, models,
};
use runtime::object::Channel;

/// How long the service may take to answer a question; fetching a model
/// and loading one take as long as they take.
const ASK_NS: u64 = 30_000_000_000;

/// How often a wait looks whether the command was interrupted.
const LOOK_NS: u64 = 100_000_000;
/// The status of a program that Control-C ended.
const INTERRUPTED: i32 = 130;

/// What the command is doing, for whoever interrupts it.
const IDLE: u8 = 0;
const ANSWERING: u8 = 1;
const FETCHING: u8 = 2;
static DOING: AtomicU8 = AtomicU8::new(IDLE);
/// Control-C came while an answer or a fetch was under way.
static STOPPED: AtomicBool = AtomicBool::new(false);

/// Has Control-C (and the other signals that end a program) stop what
/// the command is doing: an answer is left where it is, a fetch is
/// stopped by the service, and anything else ends the command. The
/// signals are kept from every thread of the command and waited for by
/// one of their own, so none of them ends a wait or a call elsewhere.
fn watch_signals() {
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
            match DOING.load(Ordering::Acquire) {
                ANSWERING => STOPPED.store(true, Ordering::Release),
                FETCHING => {
                    STOPPED.store(true, Ordering::Release);
                    // The fetch is the service's: it is asked to stop it,
                    // on a connection of this thread's own.
                    if let Ok(channel) = proto::connect(models::NAME) {
                        let service = models::Client::new(channel);
                        service.set_timeout(ASK_NS);
                        let _ = service.stop_fetch();
                    }
                }
                _ => std::process::exit(INTERRUPTED),
            }
        }
    });
}

/// The command failed, having said why (status 1), or was interrupted.
struct Failed;

fn fail(why: &str) -> Failed {
    eprintln!("model: {why}");
    Failed
}

/// The service's answer, or what to say of its failure.
fn answered<T>(r: Result<Result<T, Failure>, ipc::IpcError>) -> Result<T, Failed> {
    match r {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(f)) => Err(fail(&f.to_string())),
        Err(ipc::IpcError::Kernel(abi::Error::TimedOut)) => Err(fail("the models service did not answer in time")),
        Err(e) => Err(fail(&format!("the models service failed: {e}"))),
    }
}

fn connect() -> Result<models::Client, Failed> {
    let channel = proto::connect(models::NAME).map_err(|_| fail("the models service is not running"))?;
    let service = models::Client::new(channel);
    service.set_timeout(ASK_NS);
    Ok(service)
}

fn status(service: &models::Client) -> Result<(), Failed> {
    let s: Status = answered(service.status().map(Ok))?;
    let h = &s.hardware;
    let vectors = if h.vectors.is_empty() { String::new() } else { format!(", {}", h.vectors) };
    println!("Processor  {} ({} processors{vectors})", h.processor, h.processors);
    println!("Memory     {}, {} free", bytes(h.memory), bytes(h.free));
    if h.card.is_empty() {
        println!("Card       none that NVIDIA's driver drives");
    } else {
        let memory = if h.card_memory > 0 { format!(", {} of memory", bytes(h.card_memory)) } else { String::new() };
        println!("Card       {}{memory}", h.card);
        if !h.card_note.is_empty() {
            println!("           {}", h.card_note);
        }
    }
    match s.cuda {
        Cuda::Unneeded => {}
        Cuda::Absent => println!("CUDA       NVIDIA's libraries are not here (`model cuda` fetches them)"),
        Cuda::Fetching => println!("CUDA       NVIDIA's libraries are being fetched"),
        Cuda::Here => println!("CUDA       NVIDIA's libraries {} are here ({})", s.cuda_release, bytes(s.cuda_size)),
    }
    let wherein = if h.store == Store::Disk { "the model disk" } else { "memory (this computer has no model disk)" };
    println!("Models     kept on {wherein}: {} free", bytes(h.store_free));
    if !s.usable {
        println!("The engine that runs models is not part of this system.");
    }
    match s.engine {
        Engine::Off => println!("Engine     off: it starts when a model is asked something"),
        Engine::Loading => println!("Engine     loading {}", s.loaded),
        Engine::Ready => {
            println!("Engine     {} is loaded {}, with room for {} tokens", s.loaded, s.placement, s.window)
        }
    }
    if !s.fetching.is_empty() {
        println!("Fetching   {}", s.fetching);
    }
    if s.best.is_empty() {
        println!("None of Veda's models runs well on this computer.");
    } else {
        println!("Suggested  {}", s.best);
    }
    if !s.problem.is_empty() {
        println!("{}", s.problem);
    }
    Ok(())
}

fn list(service: &models::Client) -> Result<(), Failed> {
    let all: Vec<Model> = answered(service.list().map(Ok))?;
    for m in &all {
        let kept = match m.kept {
            Kept::Here => "here".to_string(),
            Kept::Fetching => format!("fetching, {} of {}", bytes(m.done), bytes(m.size)),
            Kept::Partial => format!("{} of {} here", bytes(m.done), bytes(m.size)),
            Kept::Absent => "not fetched".to_string(),
        };
        let fit = match m.fit {
            Fit::Best => "suggested",
            Fit::Good => "runs well",
            Fit::Slow => "runs slowly",
            Fit::TooLarge => "too large",
        };
        println!("{:<18} {:>8}  {fit}; {kept}", m.id, bytes(m.size));
        println!("    {} ({}, {}). {}", m.name, m.quantisation, m.licence, m.summary);
        println!("    {}", m.why);
    }
    Ok(())
}

/// The model to use where none is named: the one loaded, else the best
/// of those that are here.
fn chosen(service: &models::Client, id: Option<String>) -> Result<String, Failed> {
    if let Some(id) = id {
        return Ok(id);
    }
    let s: Status = answered(service.status().map(Ok))?;
    if !s.loaded.is_empty() {
        return Ok(s.loaded);
    }
    let all: Vec<Model> = answered(service.list().map(Ok))?;
    // The list has the suggestion first, then those that run well.
    match all.iter().find(|m| m.kept == Kept::Here && m.fit != Fit::TooLarge) {
        Some(m) => Ok(m.id.clone()),
        None if s.best.is_empty() => Err(fail("no model is here, and none of Veda's runs well on this computer")),
        None => Err(fail(&format!("no model is here: `model fetch` fetches {}", s.best))),
    }
}

/// Runs a fetch, showing how it goes; a fetch that Ctrl-C stopped ends
/// the command.
fn watched<T>(
    service: &models::Client,
    run: impl FnOnce(&models::Client, Option<Channel>) -> Result<Result<T, Failure>, ipc::IpcError>,
) -> Result<Result<Result<T, Failure>, ipc::IpcError>, Failed> {
    let (ours, theirs) = Channel::create().map_err(|_| fail("no channel for the progress"))?;
    let shows = std::io::stderr().is_terminal();
    let watching = std::thread::spawn(move || {
        let mut last = String::new();
        loop {
            let message = match ours.read() {
                Ok(message) => message,
                Err(abi::Error::ShouldWait) => {
                    let readable = abi::signals::READABLE | abi::signals::PEER_CLOSED;
                    if ours.wait(readable, abi::DEADLINE_INFINITE).is_err() {
                        break;
                    }
                    continue;
                }
                Err(_) => break,
            };
            let Ok((PROGRESS, p)) = ipc::decode_event::<Progress>(message) else { continue };
            let what = if p.stage == Stage::Verify { "checking" } else { "fetching" };
            let line = format!("{what} {} {} of {}", bar(p.done, p.total, 30), bytes(p.done), bytes(p.total));
            if shows && line != last {
                eprint!("\r{line}   ");
                let _ = std::io::stderr().flush();
                last = line;
            }
        }
        if shows && !last.is_empty() {
            eprintln!();
        }
    });
    service.set_timeout(0);
    DOING.store(FETCHING, Ordering::Release);
    let result = run(service, Some(theirs));
    DOING.store(IDLE, Ordering::Release);
    let _ = watching.join();
    if STOPPED.load(Ordering::Acquire) {
        eprintln!("The fetch is stopped; what has arrived is kept.");
        std::process::exit(INTERRUPTED);
    }
    Ok(result)
}

/// NVIDIA's CUDA libraries: fetched from NVIDIA with the person's own
/// agreement to NVIDIA's licence, said here or with `--agree`.
fn cuda(service: &models::Client, agree: bool) -> Result<(), Failed> {
    let s: Status = answered(service.status().map(Ok))?;
    match s.cuda {
        Cuda::Here => {
            println!("NVIDIA's CUDA libraries {} are here.", s.cuda_release);
            return Ok(());
        }
        Cuda::Fetching => return Err(fail("NVIDIA's CUDA libraries are being fetched")),
        Cuda::Unneeded => {
            return Err(fail("this computer has no graphics card that NVIDIA's CUDA libraries would serve"));
        }
        Cuda::Absent => {}
    }
    println!("Models run on a graphics card of NVIDIA's with NVIDIA's CUDA libraries, release {}.", s.cuda_release);
    println!(
        "They are NVIDIA's, not Veda's: this fetches {} from NVIDIA and keeps {}",
        bytes(s.cuda_fetch),
        bytes(s.cuda_size)
    );
    println!("of them where models are kept, under NVIDIA's licence:");
    println!("  {}", s.cuda_licence);
    let agreed = agree || {
        print!("Have you read NVIDIA's licence, and do you agree to it? [y/N] ");
        let _ = std::io::stdout().flush();
        let mut line = String::new();
        let _ = std::io::stdin().lock().read_line(&mut line);
        matches!(line.trim(), "y" | "Y" | "yes" | "Yes")
    };
    if !agreed {
        println!("Nothing was fetched.");
        return Err(Failed);
    }
    answered(watched(service, |service, progress| service.fetch_cuda(true, progress))?)?;
    println!("NVIDIA's CUDA libraries are here.");
    Ok(())
}

fn fetch(service: &models::Client, id: Option<String>) -> Result<(), Failed> {
    let id = match id {
        Some(id) => id,
        None => {
            let s: Status = answered(service.status().map(Ok))?;
            if s.best.is_empty() {
                return Err(fail("none of Veda's models runs well on this computer: name one (`model list`)"));
            }
            s.best
        }
    };
    let all: Vec<Model> = answered(service.list().map(Ok))?;
    let Some(m) = all.iter().find(|m| m.id == id) else {
        return Err(fail(&format!("there is no model {id} (`model list`)")));
    };
    if m.kept == Kept::Here {
        println!("{} is here already.", m.name);
        return Ok(());
    }
    match m.source.as_str() {
        "" => println!("Fetching {} ({})", m.name, bytes(m.size)),
        source => println!("Fetching {} ({}) from {source}", m.name, bytes(m.size)),
    }
    let id_asked = id.clone();
    answered(watched(service, |service, progress| service.fetch(id_asked, progress))?)?;
    println!("{} is here.", m.name);
    Ok(())
}

/// Has model `id` answer the conversation `turns`, writing the answer as
/// it comes; the answer, for the conversation to go on with, and whether
/// all of it came (`false`: it was interrupted).
fn answer(service: &models::Client, id: &str, turns: &[Turn]) -> Result<(String, bool), Failed> {
    STOPPED.store(false, Ordering::Release);
    DOING.store(ANSWERING, Ordering::Release);
    let said = answer_now(service, id, turns);
    DOING.store(IDLE, Ordering::Release);
    said.map(|text| (text, !STOPPED.load(Ordering::Acquire)))
}

fn answer_now(service: &models::Client, id: &str, turns: &[Turn]) -> Result<String, Failed> {
    service.set_timeout(0);
    let asked = Answer::ask(service, id, &request(turns));
    service.set_timeout(ASK_NS);
    let mut answer = asked.map_err(|f| fail(&f.to_string()))?;
    let mut out = std::io::stdout();
    let dims = out.is_terminal();
    let (mut text, mut thinking, mut end) = (String::new(), false, Piece::default());
    loop {
        match answer.wait(runtime::time::now_ns() + LOOK_NS) {
            // Interrupted: the answer is left where it is, which stops the
            // model too.
            Said::Nothing if STOPPED.load(Ordering::Acquire) => break,
            Said::Nothing => {}
            Said::Done => break,
            Said::Failed(f) => {
                println!();
                return Err(fail(&f.to_string()));
            }
            Said::Piece(json) => {
                let Some(piece) = Piece::read(&json) else { continue };
                if !piece.thinking.is_empty() {
                    if !thinking && dims {
                        let _ = out.write_all(b"\x1b[2m");
                    }
                    thinking = true;
                    let _ = out.write_all(piece.thinking.as_bytes());
                }
                if !piece.text.is_empty() {
                    if thinking {
                        let _ = out.write_all(if dims { b"\x1b[0m\n\n" } else { b"\n\n" });
                        thinking = false;
                    }
                    let _ = out.write_all(piece.text.as_bytes());
                    text.push_str(&piece.text);
                }
                // The terminal is gone: so is the reason to go on.
                if out.flush().is_err() {
                    return Ok(text);
                }
                if piece.tokens.is_some() {
                    end = piece;
                }
            }
        }
    }
    if thinking && dims {
        let _ = out.write_all(b"\x1b[0m");
    }
    println!();
    if let (Some(tokens), Some(rate)) = (end.tokens, end.rate) {
        eprintln!("({tokens} tokens, {rate:.0} a second)");
    }
    Ok(text)
}

fn chat(service: &models::Client, id: &str) -> Result<(), Failed> {
    println!("Talking with {id}. An empty line ends it.");
    let mut turns: Vec<Turn> = Vec::new();
    let stdin = std::io::stdin();
    loop {
        print!("> ");
        let _ = std::io::stdout().flush();
        let mut line = String::new();
        if stdin.lock().read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
            return Ok(());
        }
        turns.push(Turn { role: "user", text: line.trim().to_string() });
        let (said, _) = answer(service, id, &turns)?;
        turns.push(Turn { role: "assistant", text: said });
    }
}

fn load(service: &models::Client, id: &str) -> Result<(), Failed> {
    service.set_timeout(0);
    answered(service.load(id.to_string()))?;
    service.set_timeout(ASK_NS);
    let s: Status = answered(service.status().map(Ok))?;
    let wherein = match s.placement {
        Placement::Card => "on the graphics card",
        Placement::Processor => "on the processor",
        Placement::Shared => "on the graphics card and the processor",
    };
    println!("{id} is loaded {wherein}, with room for {} tokens.", s.window);
    Ok(())
}

fn main() {
    watch_signals();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let command = match Command::parse(&args) {
        Ok(command) => command,
        Err(why) => {
            eprintln!("model: {why}\n\n{USAGE}");
            std::process::exit(2);
        }
    };
    let done = match command {
        Command::Help => {
            print!("{USAGE}");
            Ok(())
        }
        Command::Status => connect().and_then(|s| status(&s)),
        Command::List => connect().and_then(|s| list(&s)),
        Command::Fetch { id } => connect().and_then(|s| fetch(&s, id)),
        Command::Stop => connect().and_then(|s| answered(s.stop_fetch())),
        Command::Remove { id } => {
            connect().and_then(|s| answered(s.remove(id.clone())).map(|()| println!("{id} is removed.")))
        }
        Command::Ask { id, words } => connect().and_then(|s| {
            let id = chosen(&s, id)?;
            let (_, whole) = answer(&s, &id, &[Turn { role: "user", text: words }])?;
            if !whole {
                std::process::exit(INTERRUPTED);
            }
            Ok(())
        }),
        Command::Chat { id } => connect().and_then(|s| chosen(&s, id).and_then(|id| chat(&s, &id))),
        Command::Load { id } => connect().and_then(|s| chosen(&s, id).and_then(|id| load(&s, &id))),
        Command::Unload => connect().and_then(|s| answered(s.unload())).map(|()| println!("The engine is stopped.")),
        Command::Cuda { agree } => connect().and_then(|s| cuda(&s, agree)),
        Command::RemoveCuda => {
            connect().and_then(|s| answered(s.remove_cuda())).map(|()| println!("NVIDIA's CUDA libraries are removed."))
        }
    };
    std::process::exit(if done.is_ok() { 0 } else { 1 });
}
