// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The `bluetooth` command: the switch, devices nearby and paired, pairing
//! (and answering pairing's questions: the Terminal is where the user is,
//! as Settings is), connecting and forgetting devices, the computer's
//! visibility and name, and the service's log. It talks to the Bluetooth
//! service through `bluetooth::client`; every wait is bounded and stops
//! after Ctrl+C.

use bluetooth::client::{
    self, AdapterState, BluetoothEvent, DeviceInfo, DeviceState, PairingAnswer, PairingPrompt, format_address,
};
use runtime::time::Duration;
use terminal_core::screen::{Style, color};

use crate::commands::pad;
use crate::shell::{INTERRUPTED, Io, Shell};

const USAGE: &str = "usage: bluetooth                      status
       bluetooth on | off               switch Bluetooth
       bluetooth scan                   look for devices nearby (10 s)
       bluetooth list                   the paired devices, then those nearby
       bluetooth pair NAME              pair with a device in pairing mode, then connect it
       bluetooth confirm NAME | reject NAME
       bluetooth pin NAME PIN | passkey NAME CODE   answer pairing's question
       bluetooth connect NAME | disconnect NAME | forget NAME
       bluetooth visible on|off         let devices nearby find this computer (3 min)
       bluetooth name NAME              rename the computer
       bluetooth log                    diagnostics";

/// How long a search runs, and how long pairing and connecting are waited
/// for.
const SCAN: Duration = Duration::from_secs(10);
const WAIT_NS: u64 = 40_000_000_000;

fn bt_err(io: &mut Io, e: client::Error) -> i32 {
    let status = io.error("bluetooth", &format!("{e}"));
    if e == client::Error::Unavailable {
        io.hint("The Bluetooth service is not running.");
    }
    status
}

fn state_text(d: &DeviceInfo) -> &'static str {
    match d.state {
        DeviceState::Connected if d.playing => "connected, playing",
        DeviceState::Connected => "connected",
        DeviceState::Connecting => "connecting",
        DeviceState::Disconnecting => "disconnecting",
        DeviceState::Disconnected if d.paired => "paired",
        DeviceState::Disconnected => "",
    }
}

fn print_devices(io: &mut Io, devices: &[DeviceInfo]) {
    if devices.is_empty() {
        io.println("No devices.");
        return;
    }
    io.styled("ADDRESS            SIGNAL   KIND             STATE                NAME\n", Style::DIM);
    for d in devices {
        let signal = if d.in_range && d.rssi != 0 { format!("{} dBm", d.rssi) } else { String::from("-") };
        io.println(&format!(
            "{}  {}{}{}{}",
            format_address(&d.address),
            pad(&signal, 9),
            pad(d.kind.label(), 17),
            pad(state_text(d), 21),
            d.name
        ));
    }
}

/// The device called `name` among those `paired` (or not).
fn device(io: &mut Io, name: Option<&String>, paired: Option<bool>) -> Result<DeviceInfo, i32> {
    let Some(name) = name else {
        return Err(io.error("bluetooth", "which device? (its name, as `bluetooth list` shows it)"));
    };
    let devices = client::devices().map_err(|e| bt_err(io, e))?;
    let candidates: Vec<DeviceInfo> = devices.into_iter().filter(|d| paired.is_none_or(|p| d.paired == p)).collect();
    client::find(&candidates, name).ok_or_else(|| io.error("bluetooth", &format!("no device called {name}")))
}

/// What pairing asks, and how to answer it here.
fn print_prompt(io: &mut Io, name: &str, prompt: PairingPrompt) {
    let code = |p: u32| format!("{:06}", p % 1_000_000);
    match prompt {
        PairingPrompt::Confirm { passkey, just_works: false } => {
            io.println(&format!("Check that {name} shows {}.", code(passkey)));
            io.hint(&format!("Then: bluetooth confirm \"{name}\" (or reject)"));
        }
        PairingPrompt::Confirm { just_works: true, .. } => {
            io.println(&format!("{name} asks to pair with this computer."));
            io.hint(&format!("To pair: bluetooth confirm \"{name}\" (or reject)"));
        }
        PairingPrompt::Pin { .. } => {
            io.println(&format!("{name} asks for its PIN (often 0000 or 1234, or in its manual)."));
            io.hint(&format!("Then: bluetooth pin \"{name}\" PIN"));
        }
        PairingPrompt::Passkey {} => {
            io.println(&format!("{name} shows a six-digit code."));
            io.hint(&format!("Then: bluetooth passkey \"{name}\" CODE"));
        }
        PairingPrompt::Display { passkey, .. } => {
            io.println(&format!("Type {} on {name}, then press Enter there.", code(passkey)));
        }
    }
}

pub fn cmd_bluetooth(sh: &mut Shell, io: &mut Io, args: &[String]) -> i32 {
    let sub = args.get(1).map(String::as_str).unwrap_or("status");
    match sub {
        "status" => match client::status() {
            Ok(s) => {
                let state = match s.state {
                    AdapterState::NoAdapter => "no adapter",
                    AdapterState::Off => "off",
                    AdapterState::On => "on",
                };
                io.styled("Bluetooth: ", Style::BOLD);
                io.println(state);
                if s.state != AdapterState::NoAdapter {
                    io.println(&format!("  adapter   {} ({})", s.adapter, format_address(&s.address)));
                    io.println(&format!("  name      {}{}", s.name, if s.visible { " (visible)" } else { "" }));
                }
                if !s.audio_device.is_empty() {
                    io.println(&format!("  sound     plays on {}", s.audio_device));
                }
                0
            }
            Err(e) => bt_err(io, e),
        },
        "on" | "off" => match client::set_powered(sub == "on") {
            Ok(()) => {
                io.println(if sub == "on" { "Bluetooth is on." } else { "Bluetooth is off." });
                0
            }
            Err(e) => bt_err(io, e),
        },
        "scan" => {
            if let Err(e) = client::discover(true) {
                return bt_err(io, e);
            }
            io.styled("Looking for devices nearby\u{2026}\n", Style::DIM);
            let end = runtime::time::now_ns() + SCAN.as_nanos() as u64;
            while runtime::time::now_ns() < end {
                if sh.interrupted() {
                    let _ = client::discover(false);
                    return INTERRUPTED;
                }
                runtime::time::sleep(Duration::from_millis(200));
            }
            let _ = client::discover(false);
            match client::devices() {
                Ok(d) => {
                    print_devices(io, &d.into_iter().filter(|d| !d.paired && d.in_range).collect::<Vec<_>>());
                    0
                }
                Err(e) => bt_err(io, e),
            }
        }
        "list" | "devices" => match client::devices() {
            Ok(d) => {
                print_devices(io, &d);
                0
            }
            Err(e) => bt_err(io, e),
        },
        "pair" => {
            let d = match device(io, args.get(2), None) {
                Ok(d) => d,
                Err(code) => return code,
            };
            let events = client::Watcher::new().ok();
            if let Err(e) = client::pair(d.id) {
                return bt_err(io, e);
            }
            io.styled(&format!("Pairing with {}\u{2026}\n", d.name), Style::DIM);
            let end = runtime::time::now_ns() + WAIT_NS;
            while runtime::time::now_ns() < end {
                if sh.interrupted() {
                    return INTERRUPTED;
                }
                let Some(w) = &events else {
                    runtime::time::sleep(Duration::from_millis(200));
                    continue;
                };
                match w.next(Duration::from_millis(200)) {
                    Ok(Some(BluetoothEvent::PairingPrompt { device, name, prompt })) if device == d.id => {
                        print_prompt(io, &name, prompt);
                        return 0;
                    }
                    Ok(Some(BluetoothEvent::PairingDone { device, failure: None, .. })) if device == d.id => {
                        io.styled(&format!("Paired with {}", d.name), Style::fg(color::BRIGHT_GREEN));
                        io.println(".");
                        return 0;
                    }
                    Ok(Some(BluetoothEvent::PairingDone { device, failure: Some(f), .. })) if device == d.id => {
                        return io.error("bluetooth", &format!("could not pair with {}: {f}", d.name));
                    }
                    Ok(_) => {}
                    Err(e) => return bt_err(io, e),
                }
            }
            io.error("bluetooth", "no answer yet; 'bluetooth list' shows the progress")
        }
        "confirm" | "reject" | "pin" | "passkey" => {
            let d = match device(io, args.get(2), None) {
                Ok(d) => d,
                Err(code) => return code,
            };
            let answer = match (sub, args.get(3)) {
                ("confirm", _) => PairingAnswer::Accept {},
                ("reject", _) => PairingAnswer::Reject {},
                ("pin", Some(pin)) => PairingAnswer::Pin { pin: pin.clone() },
                ("passkey", Some(code)) => match code.parse::<u32>() {
                    Ok(passkey) if code.len() == 6 => PairingAnswer::Passkey { passkey },
                    _ => return io.error("bluetooth", "a passkey is six digits"),
                },
                _ => return io.error("bluetooth", &format!("{sub}: what is the answer? (bluetooth {sub} NAME VALUE)")),
            };
            match client::answer(d.id, answer) {
                Ok(()) => 0,
                Err(e) => bt_err(io, e),
            }
        }
        "connect" | "disconnect" | "forget" => {
            let d = match device(io, args.get(2), Some(true)) {
                Ok(d) => d,
                Err(code) => return code,
            };
            let r = match sub {
                "connect" => client::connect(d.id),
                "disconnect" => client::disconnect(d.id),
                _ => client::forget(d.id),
            };
            if let Err(e) = r {
                return bt_err(io, e);
            }
            if sub == "forget" {
                io.println(&format!("Forgot {}.", d.name));
                return 0;
            }
            if sub == "disconnect" {
                io.println(&format!("Disconnecting {}.", d.name));
                return 0;
            }
            io.styled(&format!("Connecting {}\u{2026}\n", d.name), Style::DIM);
            let end = runtime::time::now_ns() + WAIT_NS;
            while runtime::time::now_ns() < end {
                if sh.interrupted() {
                    return INTERRUPTED;
                }
                match client::devices() {
                    Ok(list) => match list.iter().find(|x| x.id == d.id).map(|x| x.state) {
                        Some(DeviceState::Connected) => {
                            io.styled(&format!("Connected to {}", d.name), Style::fg(color::BRIGHT_GREEN));
                            io.println(".");
                            return 0;
                        }
                        Some(DeviceState::Connecting) => {}
                        _ => {
                            return io.error(
                                "bluetooth",
                                &format!("could not connect {}; 'bluetooth log' says why", d.name),
                            );
                        }
                    },
                    Err(e) => return bt_err(io, e),
                }
                runtime::time::sleep(Duration::from_millis(200));
            }
            io.error("bluetooth", "no answer yet; 'bluetooth list' shows the progress")
        }
        "visible" => {
            let on = match args.get(2).map(String::as_str) {
                Some("on" | "yes" | "1") => true,
                Some("off" | "no" | "0") => false,
                _ => return io.error("bluetooth", "usage: bluetooth visible on|off"),
            };
            match client::set_visible(on) {
                Ok(()) => 0,
                Err(e) => bt_err(io, e),
            }
        }
        "name" => {
            let name = args[2..].join(" ");
            if !client::valid_name(name.trim()) {
                return io.error("bluetooth", "a name is 1 to 248 bytes of printable text");
            }
            match client::set_name(name.trim()) {
                Ok(()) => 0,
                Err(e) => bt_err(io, e),
            }
        }
        "log" | "diag" | "diagnostics" => match client::diagnostics() {
            Ok(d) => {
                let c = d.counters;
                io.println(&format!(
                    "searches {}, pairings {} (failed {}), connections {} (failed {})",
                    c.discoveries, c.pairings, c.pairing_failures, c.connections, c.connection_failures
                ));
                io.println(&format!(
                    "audio packets {}, dropped {}, bitrate changes {}, frames of silence {}",
                    c.media_packets, c.media_dropped, c.bitrate_changes, c.underruns
                ));
                if let Some(s) = d.stream {
                    io.println(&format!(
                        "{}: {}, {} kb/s{}",
                        s.device,
                        s.codec,
                        s.bitrate_kbps,
                        if s.streaming { "" } else { " (suspended)" }
                    ));
                }
                for e in d.log {
                    io.styled(&format!("[{:>6}.{:03}] ", e.time_ms / 1000, e.time_ms % 1000), Style::DIM);
                    io.println(&e.message);
                }
                0
            }
            Err(e) => bt_err(io, e),
        },
        "help" | "-h" | "--help" => {
            io.println(USAGE);
            0
        }
        other => {
            io.error("bluetooth", &format!("unknown command '{other}'"));
            io.hint(USAGE);
            2
        }
    }
}
