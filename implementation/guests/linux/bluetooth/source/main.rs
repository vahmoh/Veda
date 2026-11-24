// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! `bluetooth` — Veda's Bluetooth driver for Linux: the guest's Bluetooth
//! controllers (those Linux's `btusb` drives: Intel's, and others with
//! their firmware), each offered to Veda's Bluetooth service
//! (`bluetoothdev`) as Veda's own drivers offer their devices.
//!
//! Linux is the host's lower layers here: HCI, the links, L2CAP, and the
//! controller's pairing, which makes the keys. On the service's commands
//! (`bluetoothdev_ctl`), through the kernel's management interface
//! (`mgmt`) and L2CAP sockets, it powers the controller, finds devices,
//! pairs, and opens and takes channels; what it reports goes to the
//! service as events. What decides stays in the service: what to pair and
//! connect, the answers to pairing's prompts, which keys to keep (Linux
//! keeps none: the service loads them at every attach), and the profiles
//! above L2CAP. There is no `bluetoothd` in the guest.
//!
//! Each L2CAP channel is a socket of Linux's and a channel of Veda's, one
//! SDU a message. Each controller has a thread, which waits on its sockets
//! and on Veda's handles at once (the bridge's watches), and offers the
//! controller again whenever the service comes back, from a controller
//! switched off without channels. Controllers that come later (USB) are
//! found as they do; one that goes ends its thread, and is served anew if
//! it comes back.

mod controller;
mod l2cap;
mod mgmt;

use std::time::{Duration, Instant};

use abi::signals;
use guest_sys::retry::{self, Backoff, Ended, Served};
use proto::bluetooth::{
    CONTROLLER_EVENT, ControllerEvent, ControllerInfo, bluetoothdev, bluetoothdev_ctl, format_address,
};
use runtime::guest::Watch;
use runtime::object::Channel;
use rustix::event::{PollFd, PollFlags, poll};

use controller::Controller;
use mgmt::{INDEX_NONE, Mgmt, op};

/// How often the guest's controllers are looked for.
const CHECK: Duration = Duration::from_millis(500);
/// How long the loop sleeps at most, and while an SDU waits for the
/// service's channel to have room.
const IDLE_MS: i32 = 1000;
const HOLDING_MS: i32 = 20;
/// The most events kept for a service that does not read them.
const MAX_UNSENT: usize = 4096;

/// The controller, offered to the Bluetooth service.
struct Attachment {
    client: bluetoothdev::Client,
    control: Channel,
}

fn attach(info: &ControllerInfo) -> Result<Attachment, String> {
    let ch = proto::connect(bluetoothdev::NAME).map_err(|e| format!("cannot reach the Bluetooth service: {e:?}"))?;
    let client = bluetoothdev::Client::new(ch);
    let (control, theirs) = Channel::create().map_err(|_| String::from("cannot create a channel"))?;
    match client.attach(info.clone(), theirs) {
        Ok(Ok(())) => Ok(Attachment { client, control }),
        Ok(Err(e)) => Err(format!("the Bluetooth service refused the controller: {e:?}")),
        Err(_) => Err("the Bluetooth service went away".into()),
    }
}

/// The core specification an HCI version is (the assigned numbers').
fn version_name(v: u8) -> &'static str {
    const NAMES: [&str; 15] =
        ["1.0b", "1.1", "1.2", "2.0", "2.1", "3.0", "4.0", "4.1", "4.2", "5.0", "5.1", "5.2", "5.3", "5.4", "6.0"];
    NAMES.get(v as usize).copied().unwrap_or("newer than 6.0")
}

fn present(index: u16) -> bool {
    std::path::Path::new(&format!("/sys/class/bluetooth/hci{index}")).exists()
}

/// Serves controller `index` while it lasts: offered to the Bluetooth
/// service, again whenever the service comes back.
fn serve(index: u16) {
    let name = format!("bluetooth: hci{index}");
    let mut backoff = Backoff::new(Duration::from_secs(1), Duration::from_secs(60));
    let mut c = loop {
        if !present(index) {
            println!("{name}: gone");
            return;
        }
        match Controller::open(index) {
            Ok(c) => break c,
            Err(e) => {
                println!("{name}: cannot use the controller: {e}; trying again");
                backoff.wait();
            }
        }
    };
    println!(
        "{name} ({}, {}): address {}, Bluetooth {}",
        c.info.driver,
        c.info.location,
        format_address(&c.info.address),
        version_name(c.info.version)
    );
    let info = c.info.clone();
    let offer = || {
        let att = attach(&info)?;
        println!("{name}: offered to the Bluetooth service");
        Ok(att)
    };
    let why = retry::sessions(&name, offer, |att| {
        let ended = run(&name, &mut c, &att);
        c.reset();
        ended
    });
    println!("{name}: the controller is gone: {why}");
}

/// Sends what the service is to hear; false if it went away, or has not
/// read for so long that too much waits. What its channel has no room for
/// waits, in order; the one event the kernel refused is lost (its message
/// and handles are gone), and the channel it brought, if any, is closed, so
/// that nothing waits on it for ever.
fn flush(name: &str, c: &mut Controller, att: &Attachment) -> bool {
    while let Some(event) = c.out.pop_front() {
        let channel = match &event {
            ControllerEvent::ChannelOpened { id, .. } | ControllerEvent::ChannelIncoming { id, .. } => Some(*id),
            _ => None,
        };
        match ipc::send_event(att.client.channel(), CONTROLLER_EVENT, event) {
            Ok(()) => {}
            Err(ipc::IpcError::Kernel(abi::Error::ShouldWait)) => {
                println!("{name}: the Bluetooth service does not keep up; an event is lost");
                if let Some(id) = channel {
                    let _ = bluetoothdev_ctl::Server::close_channel(c, id);
                }
                break;
            }
            Err(_) => return false,
        }
    }
    c.out.len() < MAX_UNSENT
}

/// Serves the service until it goes away ([`Ended::Left`]) or the
/// controller does ([`Ended::Gone`]); an error ends the session (a watch
/// failed).
fn run(name: &str, c: &mut Controller, att: &Attachment) -> Result<Ended, String> {
    let watch = |handle, signals| Watch::new(handle, signals).map_err(|e| format!("cannot watch the service: {e}"));
    let control = watch(att.control.raw(), signals::READABLE | signals::PEER_CLOSED)?;
    let closed = watch(att.client.channel().raw(), signals::PEER_CLOSED)?;
    let failed = |e| format!("a watch failed ({e}); offering the controller again");
    let left = || {
        println!("{name}: the Bluetooth service went away; offering the controller again");
        Ok(Ended::Left)
    };
    let mut woken: Vec<u32> = Vec::new();
    loop {
        // The service's commands, then what Linux reports, then the
        // channels.
        loop {
            match att.control.read() {
                Ok(m) => match bluetoothdev_ctl::dispatch(c, m) {
                    Ok(reply) => {
                        if reply.send(&att.control).is_err() {
                            return left();
                        }
                    }
                    Err(e) => println!("{name}: bad request from the Bluetooth service: {e}"),
                },
                Err(abi::Error::ShouldWait) => break,
                Err(_) => return left(),
            }
        }
        match c.mgmt.events() {
            Ok(events) => events.into_iter().for_each(|m| c.linux_event(m)),
            Err(e) => return Ok(Ended::Gone(format!("its management socket failed: {e}"))),
        }
        if c.gone {
            return Ok(Ended::Gone(String::from("Linux removed it")));
        }
        c.pump(&woken);
        if !flush(name, c, att) {
            return left();
        }
        // Sleep until Linux, the service or a channel has something.
        let timeout = if c.mgmt.has_events() {
            0
        } else if c.holding() {
            HOLDING_MS
        } else {
            IDLE_MS
        };
        let mut fds = vec![
            PollFd::new(&c.mgmt, PollFlags::IN),
            PollFd::new(&control, PollFlags::IN),
            PollFd::new(&closed, PollFlags::IN),
        ];
        for (socket, flags) in c.pollable() {
            fds.push(PollFd::new(socket, flags));
        }
        // The open channels' watches, but of those whose SDU waits for the
        // link: theirs waits until it has gone.
        let mut slots = Vec::with_capacity(c.open.len());
        for o in &c.open {
            if o.to_socket.is_none() {
                slots.push((o.id, fds.len()));
                fds.push(PollFd::new(&o.watch, PollFlags::IN));
            }
        }
        let _ = poll(&mut fds, guest_sys::poll_timeout(timeout).as_ref());
        let ready = |i: usize| fds.get(i).is_some_and(|f| !f.revents().is_empty());
        let (controlled, closing) = (ready(1), ready(2));
        woken = slots.iter().filter(|&&(_, i)| ready(i)).map(|&(id, _)| id).collect();
        drop(fds);
        if closed.take(closing).map_err(failed)?.is_some() {
            return left();
        }
        // Taken: the next poll waits for them again.
        control.take(controlled).map_err(failed)?;
    }
}

fn main() {
    // The controllers served, by index (`hci0`): Linux gives an index again
    // only once the controller that had it is gone.
    let mut served = Served::new(CHECK);
    let mut lister: Option<Mgmt> = None;
    loop {
        if lister.is_none() {
            match Mgmt::open() {
                Ok(m) => lister = Some(m),
                Err(e) => {
                    println!("bluetooth: Linux has no Bluetooth ({e}): nothing to drive");
                    guest_sys::idle();
                }
            }
        }
        let indexes = match lister.as_mut().map(|m| m.call(op::READ_INDEX_LIST, INDEX_NONE, &[])) {
            Some(Ok(Ok(list))) => mgmt::index_list(&list),
            Some(Ok(Err(_))) => Vec::new(),
            _ => {
                lister = None;
                Vec::new()
            }
        };
        // The events every management socket hears: not this one's to
        // handle.
        if let Some(m) = lister.as_mut()
            && m.events().is_err()
        {
            lister = None;
        }
        served.update(indexes.into_iter().map(|i| (i, i)).collect(), Instant::now(), serve);
        std::thread::sleep(CHECK);
    }
}
