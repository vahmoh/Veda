// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The rules that keep one process from harming others: what the kernel
//! does with handles that travel on channels, how a server answers a request
//! it cannot serve and shares its time among those that ask, what the
//! launcher, the registry and the scheduler let an application do, whose
//! what it leaves running is, who may change how the network is set up, that
//! what is asked of the network has its time however long nothing was, who
//! may change Bluetooth, who may lock and unlock the screen, who may do what
//! with the accounts, who reaches each account's home and the system
//! services' private directories, and who may change the password of
//! encrypted files.

use alloc::string::{String, ToString};
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, Ordering};

use abi::{Error, Rights};
use ipc::{Bytes, Encode, Encoder, FLAG_REQUEST, IpcError, Refusal};
use proto::fs::{FsError, PasswordError, SocketAddress, open_flags, socket_kind};
use proto::launcher;
use proto::password::Password;
use runtime::object::{Channel, Event, Handle, Socket, Vmo};
use runtime::println;

use crate::{TestResult, check, vfs_client};

/// Whether `raw` names nothing in this process's handle table any more.
fn closed(raw: abi::RawHandle) -> bool {
    // SAFETY: the value is only asked about, then forgotten again: nothing
    // is closed twice.
    let h = unsafe { Handle::from_raw(raw) };
    let gone = h.basic_info().err() == Some(Error::BadHandle);
    core::mem::forget(h);
    gone
}

/// A channel write takes its handles whatever happens: a refused one closes
/// them, so that none is left in the table without an owner. No end of a
/// channel may travel on it, nor a channel that could reach it through
/// queued messages (they would keep each other alive for ever).
pub fn test_channel_handles() -> TestResult {
    let err = |e: Error| e.to_string();
    let (a, b) = Channel::create().map_err(err)?;
    let event = Event::create().map_err(err)?;
    let stuck = event.0.duplicate(Some(Rights(Rights::BASIC.0 & !Rights::TRANSFER.0))).map_err(err)?;
    let raw = stuck.raw();
    check(a.write(b"x", vec![stuck]) == Err(Error::AccessDenied), "a handle that may not travel is refused")?;
    check(closed(raw), "the refused write closed it")?;
    let (c, d) = Channel::create().map_err(err)?;
    check(
        a.write(b"x", vec![b.into_handle()]) == Err(Error::NotSupported),
        "a channel's own end may not travel on it",
    )?;
    // c's queue (d's messages to it) gets a's peer... then a's queue may not
    // get c's peer.
    let (e, f) = Channel::create().map_err(err)?;
    d.write(b"x", vec![f.into_handle()]).map_err(err)?;
    check(
        e.write(b"x", vec![c.into_handle()]) == Err(Error::NotSupported),
        "channels that would keep each other alive are refused",
    )?;
    drop((a, d, e, event));
    Ok(())
}

/// A channel's end has one handle at a time, unless the channel was made
/// shared: then several handles (several processes) hold it, each message
/// is read by one of them, and the other end sees `PEER_CLOSED` only once
/// the last of them is closed.
pub fn test_shared_channels() -> TestResult {
    let err = |e: Error| e.to_string();
    let (a, _b) = Channel::create().map_err(err)?;
    check(a.0.duplicate(None).err() == Some(Error::AccessDenied), "a channel's end has one handle")?;
    let mut out = [0u32; 2];
    check(
        runtime::sys::call(abi::nr::CHANNEL_CREATE, [out.as_mut_ptr() as usize, 1 << 7, 0, 0, 0, 0])
            == Err(Error::InvalidArgs),
        "unknown flags are refused",
    )?;
    let (inbox, writer) = Channel::create_shared().map_err(err)?;
    let other = Channel::from_handle(inbox.0.duplicate(None).map_err(err)?);
    writer.write(b"1", vec![]).map_err(err)?;
    writer.write(b"2", vec![]).map_err(err)?;
    let first = inbox.read().map_err(err)?;
    let second = other.read().map_err(err)?;
    check(first.bytes == b"1" && second.bytes == b"2", "each message is read by one holder, in order")?;
    check(inbox.read().err() == Some(Error::ShouldWait) && other.read().err() == Some(Error::ShouldWait), "and once")?;
    // A shared end travels like any other, and stays shared.
    let (c, d) = Channel::create().map_err(err)?;
    c.write(b"", vec![other.into_handle()]).map_err(err)?;
    let moved = d.read().map_err(err)?.handles.pop().map(Channel::from_handle).ok_or("no handle came")?;
    check(moved.0.duplicate(None).is_ok(), "a shared end that travelled may be duplicated")?;
    drop(inbox);
    check(writer.wait(abi::signals::PEER_CLOSED, 0).is_err(), "an end some handle still holds is open")?;
    drop(moved);
    check(writer.wait(abi::signals::PEER_CLOSED, 0).is_ok(), "closing the last handle closes it")?;
    Ok(())
}

/// An end whose write was refused, as the channel has no room for the
/// message, is not writable until something has been read at the other end:
/// whoever waits to write it again waits. Told at once, as there is room for
/// a smaller one, it would ask the kernel without end.
pub fn test_refused_writes() -> TestResult {
    use abi::signals::WRITABLE;
    let err = |e: Error| e.to_string();
    let large = vec![0; abi::CHANNEL_MAX_BYTES];
    let (a, b) = Channel::create().map_err(err)?;
    // One byte, so that large ones do not fill it to the last.
    a.write(b"x", vec![]).map_err(err)?;
    let refused = loop {
        if let Err(e) = a.write(&large, vec![]) {
            break e;
        }
    };
    check(refused == Error::ShouldWait, "a channel holds so much and no more")?;
    check(a.wait(WRITABLE, 0).is_err(), "an end whose write was refused is not writable")?;
    a.write(b"y", vec![]).map_err(|_| "a smaller message has room still")?;
    for _ in 0..2 {
        b.read().map_err(err)?;
    }
    check(a.wait(WRITABLE, 0).is_ok(), "it is once the other end has read")?;
    a.write(&large, vec![]).map_err(|_| "and the message has room".to_string())
}

/// Channels and sockets go however deep they are in one another. Each holds,
/// in what is queued on it, the only handle to the next, so that closing the
/// first closes them all: as many as a program makes, far more than the
/// kernel's stack would hold a call each for. Closed one inside the other,
/// fewer than two hundred of them took the kernel down.
pub fn test_nested_channels() -> TestResult {
    const DEPTH: usize = 20_000;
    let err = |e: Error| e.to_string();
    let gone = |end: &Handle| end.wait(abi::signals::PEER_CLOSED, 0).is_ok();

    let (first, mut last) = Channel::create().map_err(err)?;
    for _ in 0..DEPTH {
        let (inner, writer) = Channel::create().map_err(err)?;
        last.write(b"", vec![inner.into_handle()]).map_err(err)?;
        last = writer;
    }
    check(!gone(&last.0), "a channel queued on others is open")?;
    drop(first);
    check(gone(&last.0), "closing the first channel closes every one it holds")?;

    // Sockets hold handles too, and channels and sockets each other.
    let (first, mut last) = Socket::create().map_err(err)?;
    for _ in 0..DEPTH / 2 {
        let (inner, channel) = Channel::create().map_err(err)?;
        last.write_with(b"x", vec![inner.into_handle()]).map_err(err)?;
        let (inner, socket) = Socket::create().map_err(err)?;
        channel.write(b"", vec![inner.into_handle()]).map_err(err)?;
        last = socket;
    }
    check(!gone(&last.0), "a socket queued on others is open")?;
    drop(first);
    check(gone(&last.0), "closing the first socket closes every one it holds")
}

ipc::protocol! {
    /// A server whose answers can be too large to send.
    mod big = "systest/big" {
        1 => fn get(len: u32) -> Bytes;
    }
}

struct Big;

impl big::Server for Big {
    fn get(&mut self, len: u32) -> Bytes {
        Bytes(vec![7; len as usize])
    }
}

/// Every request is answered: an answer larger than a channel carries, or a
/// request for a method the server does not know, fails the caller's call
/// rather than leaving it waiting for ever.
pub fn test_ipc_refusals() -> TestResult {
    let (client, server) = Channel::create().map_err(|e| e.to_string())?;
    let serving = runtime::thread::spawn(move || {
        for _ in 0..3 {
            let Ok(msg) = server.read_blocking(runtime::time::deadline_after(runtime::time::Duration::from_secs(10)))
            else {
                return;
            };
            if let Ok(reply) = big::dispatch(&mut Big, msg) {
                let _ = reply.send(&server);
            }
        }
    });
    let c = big::Client::new(client);
    c.set_timeout(10_000_000_000);
    check(c.get(1000).is_ok_and(|b| b.0.len() == 1000), "an answer that fits arrives")?;
    let too_large = c.get(abi::CHANNEL_MAX_BYTES as u32 + 1);
    check(too_large.err() == Some(IpcError::Refused(Refusal::TooLarge)), "an answer too large to send is refused")?;
    let deadline = runtime::time::deadline_after(runtime::time::Duration::from_secs(10));
    let unknown = ipc::call_until(c.channel(), Encoder::with_header(99, 77, FLAG_REQUEST), 77, deadline);
    check(
        unknown.err() == Some(IpcError::Refused(Refusal::UnknownMethod)),
        "a request for an unknown method is refused",
    )?;
    let _ = serving.join();
    Ok(())
}

/// How long a service has to answer where another program could keep it from
/// it: far longer than it takes.
const ANSWERS_WITHIN: runtime::time::Duration = runtime::time::Duration::from_secs(3);

/// Asks service `name`, over a connection of its own, for something every
/// program may ask of it: whether it answers in time.
fn answers(name: &str) -> TestResult {
    let connection = proto::connect(name).map_err(|e| alloc::format!("{name}: {e:?}"))?;
    asks(name, &connection)
}

/// The same, over `connection`.
fn asks(name: &str, connection: &Channel) -> TestResult {
    let deadline = runtime::time::deadline_after(ANSWERS_WITHIN);
    ipc::call_until(connection, question(name, 1)?, 1, deadline).map(|_| ()).map_err(|e| alloc::format!("{name}: {e}"))
}

/// The services every program uses.
const SERVICES: [&str; 4] = [launcher::NAME, proto::vfs::NAME, proto::display::display::NAME, proto::net::net::NAME];

/// The request [`answers`] sends service `name`, one of [`SERVICES`].
fn question(name: &str, txid: u32) -> Result<Encoder, String> {
    match name {
        launcher::NAME => Ok(launcher::request::tasks(txid)),
        proto::vfs::NAME => Ok(proto::vfs::request::stat(txid, "/system".into())),
        proto::display::display::NAME => Ok(proto::display::display::request::screen_info(txid)),
        proto::net::net::NAME => Ok(proto::net::net::request::interfaces(txid)),
        _ => Err(alloc::format!("nothing to ask {name}")),
    }
}

/// What comes with a request is what the request says, or the request is
/// refused: an object of another kind in place of a channel, and a channel's
/// end that its server may not wait on, go no further. A server waits on all
/// its clients in one call, which the kernel refuses for the sake of one such
/// handle: having taken it, it would answer no one any more. So does a program
/// that listens on a Unix socket, to which its clients' ends go.
pub fn test_handles_of_another_kind() -> TestResult {
    use proto::net::net;
    let err = |e: Error| e.to_string();
    // Memory, and an end without the right to wait.
    let memory = || Vmo::create(1).map(Vmo::into_handle);
    let deaf = || {
        let (end, _) = Channel::create_shared()?;
        end.0.duplicate(Some(Rights::IO | Rights::TRANSFER | Rights::DUPLICATE))
    };
    let registry = proto::with_registry(|r| r.clone_registry()).map_err(|e| alloc::format!("{e:?}"))?;
    let registry = registry.map_err(|e| e.to_string())?.map_err(|e| alloc::format!("{e:?}"))?;
    let registry = proto::registry::Client::new(registry);
    let files = vfs_client()?;
    let network = net::Client::new(proto::connect(net::NAME).map_err(|e| alloc::format!("{e:?}"))?);
    let anywhere = "127.0.0.1:0".parse().map_err(|_| "an address")?;
    let refused = Some(IpcError::Refused(Refusal::Malformed));
    for (what, handle) in [("memory", memory().map_err(err)?), ("an end not to wait on", deaf().map_err(err)?)] {
        let given = || handle.duplicate(None).map(Channel::from_handle).map_err(err);
        let listener = registry.register("systest/none".into(), given()?);
        check(listener.err() == refused, &alloc::format!("{what} as a service's listener"))?;
        let at = SocketAddress::abstract_name(b"systest-none".to_vec());
        let inbox = files.bind_socket(at, socket_kind::STREAM, Bytes(Vec::new()), 1, given()?);
        check(inbox.err() == refused, &alloc::format!("{what} as a socket's inbox"))?;
        let socket = network.udp_bind(anywhere, false, given()?);
        check(socket.err() == refused, &alloc::format!("{what} as a socket"))?;
    }
    for kind in [socket_kind::STREAM, socket_kind::SEQPACKET] {
        let at = || SocketAddress::abstract_name(b"systest-listener".to_vec());
        let fs = |e: FsError| e.to_string();
        let (inbox, theirs) = Channel::create().map_err(err)?;
        let bound = files.bind_socket(at(), kind, Bytes(b"\0systest-listener".to_vec()), 1, theirs);
        files.listen_socket(bound.map_err(|e| e.to_string())?.map_err(fs)?).map_err(|e| e.to_string())?.map_err(fs)?;
        let connect = |end: Handle| files.connect_socket(at(), kind, 0, 1, vec![end]).map_err(|e| e.to_string());
        let (a, _b) = Socket::create().map_err(err)?;
        let (c, _d) = Channel::create_shared().map_err(err)?;
        let ends = [("a socket's end", a.into_handle()), ("a channel's end", c.into_handle())];
        let is_right = |i: usize| (i == 0) == (kind == socket_kind::STREAM);
        for (i, (what, end)) in ends.into_iter().enumerate() {
            let deaf = end.duplicate(Some(Rights::IO | Rights::TRANSFER)).map_err(err)?;
            check(connect(deaf)? == Err(FsError::Invalid), &alloc::format!("{what} not to wait on, to type {kind}"))?;
            check(connect(end)?.is_ok() == is_right(i), &alloc::format!("{what}, to a socket of type {kind}"))?;
        }
        let none_after = |inbox: &Channel| matches!(inbox.read(), Err(Error::ShouldWait));
        check(inbox.read().is_ok() && none_after(&inbox), "one connection comes")?;
    }
    for name in SERVICES {
        answers(name)?;
    }
    Ok(())
}

/// A service gives each of its clients a turn: while one keeps its
/// connection full of requests, asking faster than it is answered, those of
/// another are answered in time, and new connections taken.
pub fn test_requests_without_end() -> TestResult {
    for name in SERVICES {
        let connect = || proto::connect(name).map_err(|e| alloc::format!("{name}: {e:?}"));
        let (busy, other) = (connect()?, connect()?);
        let request = question(name, 2)?.bytes;
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let asking = runtime::thread::spawn(move || {
            while !stopped.load(Ordering::Relaxed) {
                match busy.write(&request, vec![]) {
                    Ok(()) => {}
                    // Full: room for the answers to what is in it.
                    Err(Error::ShouldWait) => while busy.read().is_ok() {},
                    Err(_) => return,
                }
            }
        });
        // It has as many waiting as the connection holds.
        runtime::time::sleep(runtime::time::Duration::from_millis(50));
        let answered = asks(name, &other).and_then(|()| answers(name));
        stop.store(true, Ordering::Relaxed);
        asking.join().map_err(|e| e.to_string())?;
        answered.map_err(|e| alloc::format!("while another program asks without end, {e}"))?;
    }
    Ok(())
}

/// Datagrams wait in the network service so many at a time, however small: a
/// program that sends them faster than they go finds its socket full. Here
/// they are empty, and for a machine that is not there.
pub fn test_datagrams_without_end() -> TestResult {
    use core::net::{IpAddr, Ipv4Addr, SocketAddr};
    use proto::net::{SocketRequest, net};
    // More than wait in the service, in its stack and on the channel.
    const MANY: usize = 8192;
    let err = |e: Error| e.to_string();
    let network = net::Client::new(proto::connect(net::NAME).map_err(|e| alloc::format!("{e:?}"))?);
    let interfaces = network.interfaces().map_err(|e| e.to_string())?;
    let up = interfaces.iter().filter(|i| i.link_up).flat_map(|i| &i.addresses);
    let ours =
        up.filter_map(|a| if let IpAddr::V4(ip) = a.address { Some(ip) } else { None }).find(|a| !a.is_loopback());
    let Some(ours) = ours else {
        runtime::println!("datagrams without end: the machine has no network");
        return Ok(());
    };
    // QEMU's network has a few machines, at its first addresses.
    let [a, b, c, d] = ours.octets();
    let nobody = SocketAddr::from((Ipv4Addr::new(a, b, c, if d == 77 { 78 } else { 77 }), 9));
    let mut datagram = Encoder::with_header(0, 0, ipc::FLAG_EVENT);
    SocketRequest::SendTo { dest: nobody, data: Bytes(Vec::new()) }.encode(&mut datagram);
    let anywhere = SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0));
    for credit in [true, false] {
        let (socket, theirs) = Channel::create().map_err(err)?;
        let bound = match credit {
            true => network.udp_bind(anywhere, false, theirs),
            false => network.udp_bind_unmetered(anywhere, false, theirs),
        };
        bound.map_err(|e| e.to_string())?.map_err(|e| alloc::format!("{e:?}"))?;
        let mut sent = 0;
        while sent < MANY {
            match socket.write(&datagram.bytes, vec![]) {
                Ok(()) => sent += 1,
                Err(Error::ShouldWait) => {
                    // The service would make room at once if it read on.
                    let soon = runtime::time::deadline_after(runtime::time::Duration::from_millis(200));
                    match socket.wait(abi::signals::WRITABLE, soon) {
                        Ok(_) => {}
                        Err(Error::TimedOut) => break,
                        Err(e) => return Err(err(e)),
                    }
                }
                Err(e) => return Err(err(e)),
            }
        }
        check(sent < MANY, "a socket has so many datagrams waiting and no more")?;
        answers(net::NAME)?;
    }
    Ok(())
}

/// A service that does not take its connections as fast as they come is
/// there still: those its listener has no room for wait at `init`, as many
/// as one program may have there, and are taken after the others, in the
/// order they came.
pub fn test_connections_wait() -> TestResult {
    const SLOW: &str = "systest/slow";
    // More than any listener holds.
    const MANY: usize = 4096;
    let err = |e: Error| e.to_string();
    let soon = || runtime::time::deadline_after(ANSWERS_WITHIN);
    let listener = proto::register(SLOW).map_err(|e| alloc::format!("register {SLOW}: {e:?}"))?;
    let take = || {
        listener.wait(abi::signals::READABLE, soon()).map_err(|e| alloc::format!("no connection came: {e}"))?;
        proto::accept(&listener).ok_or_else(|| "the service's listener closed".to_string())
    };
    let opened: Vec<Channel> = (0..MANY).map_while(|_| proto::connect(SLOW).ok()).collect();
    check(opened.len() < MANY, "a program has so many connections waiting and no more")?;
    let listed = proto::with_registry(|r| r.list()).ok().and_then(Result::ok).unwrap_or_default();
    check(listed.iter().any(|name| name == SLOW), "a service with no room for more connections is there still")?;
    for (n, connection) in opened.iter().enumerate() {
        connection.write(&n.to_le_bytes(), vec![]).map_err(err)?;
    }
    for n in 0..opened.len() {
        let first = take()?.read().map_err(err)?;
        check(first.bytes == n.to_le_bytes(), &alloc::format!("connection {n} of {} in its turn", opened.len()))?;
    }
    // All taken, it is as at first.
    let another = proto::connect(SLOW).map_err(|e| alloc::format!("connect to {SLOW}: {e:?}"))?;
    another.write(b"another", vec![]).map_err(err)?;
    check(take()?.read().map_err(err)?.bytes == b"another", "one that comes once they are taken")
}

/// The service through which what [`test_left_running`]'s application leaves
/// running reports.
const LEFT: &str = "systest/left";

/// What an application started and left running as it ended is the
/// application's still: services know it as they knew the application, with
/// its account; what it asks the launcher to start runs in the application's
/// session; and whoever may end the application ends it. Of no one's, it
/// would outlive its session, and run on in the next one's.
pub fn test_left_running() -> TestResult {
    let s = |e: IpcError| e.to_string();
    let l = launcher::Client::new(proto::connect(launcher::NAME).map_err(|e| alloc::format!("{e:?}"))?);
    let listener = proto::register(LEFT).map_err(|e| alloc::format!("register {LEFT}: {e:?}"))?;
    let deadline = runtime::time::deadline_after(runtime::time::Duration::from_secs(20));
    let heard = || {
        listener.wait(abi::signals::READABLE, deadline).map_err(|e| alloc::format!("no word: {e}"))?;
        proto::accept_with_identity(&listener).ok_or_else(|| "no connection came".to_string())
    };
    let started = l.launch("/system/bin/systest".into(), vec!["leave".into()]).map_err(s)?;
    let app = started.map_err(|e| alloc::format!("launch: {e:?}"))?;
    let (application, of_it) = heard()?;
    check(of_it.koid == app && of_it.app && of_it.uid != 0, "the application's own identity")?;
    // Closed, the application ends.
    drop(application);
    let (left, of_left) = heard()?;
    let gone = || -> Result<bool, String> { Ok(!l.tasks().map_err(s)?.iter().any(|t| t.koid == app)) };
    while !gone()? {
        check(runtime::time::now_ns() < deadline, "the application ends")?;
        runtime::time::sleep(runtime::time::Duration::from_millis(10));
    }
    let outcome = (|| {
        check(of_left == of_it, &alloc::format!("what it left is known as {of_left:?}"))?;
        // Asked now that the application is gone.
        left.write(b"start", vec![]).map_err(|e| e.to_string())?;
        let said = left.read_blocking(deadline).map_err(|e| alloc::format!("nothing said: {e}"))?;
        let koid = said.bytes.as_slice().try_into().map(u64::from_le_bytes).map_err(|_| "what it said")?;
        check(koid != 0, "what the application left may start a program")?;
        let tasks = l.tasks().map_err(s)?;
        check(tasks.iter().any(|t| t.koid == koid && t.is_app), "it is listed, as an application's")?;
        l.kill(app).map_err(s)?.map_err(|e| alloc::format!("ending what the application left: {e:?}"))?;
        left.wait(abi::signals::PEER_CLOSED, deadline).map_err(|_| "ending the application's job ends it")?;
        Ok(())
    })();
    if outcome.is_err() {
        // Closed, it ends by itself.
        drop(left);
    }
    outcome
}

/// `systest leave`: the application of [`test_left_running`], which starts
/// a copy that outlives it once the test has heard who it is.
pub fn leave() -> i32 {
    let Ok(report) = proto::connect(LEFT) else { return 1 };
    let long = runtime::time::deadline_after(runtime::time::Duration::from_secs(20));
    let _ = report.wait(abi::signals::PEER_CLOSED, long);
    i32::from(crate::posix::start_copy("left").is_err())
}

/// `systest left`: what it leaves, which waits for the test's word, once
/// the application has ended, to have the launcher start a program, says
/// what came of it, and waits for its end.
pub fn left() -> i32 {
    let Ok(report) = proto::connect(LEFT) else { return 1 };
    let long = runtime::time::deadline_after(runtime::time::Duration::from_secs(20));
    if report.read_blocking(long).is_err() {
        return 1;
    }
    let started = proto::connect(launcher::NAME).ok().and_then(|channel| {
        let l = launcher::Client::new(channel);
        l.launch("/system/bin/systest".into(), vec!["end".into(), "exit".into()]).ok()?.ok()
    });
    let me = runtime::object::process_self_info().map_or(0, |i| i.koid);
    // Its own id if the launcher started what it asked for.
    let _ = report.write(&started.map_or(0, |_| me).to_le_bytes(), vec![]);
    let _ = report.wait(abi::signals::PEER_CLOSED, long);
    0
}

/// The names under which [`test_ended_services`]'s application registers.
const ENDED: [&str; 2] = ["systest/ended", "systest/ended-too"];

/// An application's services end with it, whatever it gave `init` to tell
/// them of connections: here ends of connections whose other ends `init`
/// has, which never close by themselves. Kept, they would soon take all the
/// room there is for programs' services.
pub fn test_ended_services() -> TestResult {
    let s = |e: IpcError| e.to_string();
    let l = launcher::Client::new(proto::connect(launcher::NAME).map_err(|e| alloc::format!("{e:?}"))?);
    let listener = proto::register(LEFT).map_err(|e| alloc::format!("register {LEFT}: {e:?}"))?;
    let deadline = runtime::time::deadline_after(runtime::time::Duration::from_secs(20));
    let registered = || {
        let listed = proto::with_registry(|r| r.list()).ok().and_then(Result::ok).unwrap_or_default();
        ENDED.iter().filter(|name| listed.iter().any(|listed| listed == **name)).count()
    };
    let started = l.launch("/system/bin/systest".into(), vec!["register".into()]).map_err(s)?;
    let app = started.map_err(|e| alloc::format!("launch: {e:?}"))?;
    listener.wait(abi::signals::READABLE, deadline).map_err(|e| alloc::format!("no word: {e}"))?;
    let application = proto::accept(&listener).ok_or_else(|| "no connection came".to_string())?;
    let there = registered();
    // Closed, the application ends.
    drop(application);
    while l.tasks().map_err(s)?.iter().any(|t| t.koid == app) {
        check(runtime::time::now_ns() < deadline, "the application ends")?;
        runtime::time::sleep(runtime::time::Duration::from_millis(10));
    }
    check(there == ENDED.len(), "an application registers services of its own")?;
    check(registered() == 0, "the services of an application that has ended are gone")
}

/// `systest register`: the application of [`test_ended_services`], which
/// registers its services, then ends once the test has seen them. One hears
/// of connections on its end of a connection to `init`, the other on its end
/// of one that waits at `init`, for a service there is none of.
pub fn register() -> i32 {
    let its_own = proto::with_registry(|r| r.clone_registry()).ok().and_then(Result::ok).and_then(Result::ok);
    let waiting = proto::connect("systest/nobody").ok();
    for (name, end) in ENDED.into_iter().zip([its_own, waiting]) {
        let Some(end) = end else { return 1 };
        let _ = proto::with_registry(|r| r.register(name.into(), end));
    }
    let Ok(report) = proto::connect(LEFT) else { return 1 };
    let long = runtime::time::deadline_after(runtime::time::Duration::from_secs(20));
    i32::from(report.wait(abi::signals::PEER_CLOSED, long).is_err())
}

/// What the application started by [`test_application_limits`] reports, one
/// bit per rule that held.
mod verdict {
    pub const KILL_DENIED: u32 = 1;
    pub const WATCH_DENIED: u32 = 2;
    pub const FOREIGN_NAME_DENIED: u32 = 4;
    pub const PRIORITY_DENIED: u32 = 8;
    pub const ALL: u32 = KILL_DENIED | WATCH_DENIED | FOREIGN_NAME_DENIED | PRIORITY_DENIED;
}

/// The service through which that application reports (a name of
/// systest's own, as the registry requires of it).
const VERDICT: &str = "systest/verdict";

/// How long the application's threads spin on every processor, and how long
/// it gives itself to start them all first.
const SPIN_NS: u64 = 2_000_000_000;
const SPIN_START_NS: u64 = 200_000_000;

/// The application's report: the rules that held ([`verdict`]), the
/// highest priority it could give a thread of its own, and when its threads
/// spin on every processor at that priority (monotonic nanoseconds).
struct Report {
    bits: u32,
    priority: u32,
    from: u64,
    until: u64,
}

impl Report {
    fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(24);
        out.extend_from_slice(&self.bits.to_le_bytes());
        out.extend_from_slice(&self.priority.to_le_bytes());
        out.extend_from_slice(&self.from.to_le_bytes());
        out.extend_from_slice(&self.until.to_le_bytes());
        out
    }

    fn decode(b: &[u8]) -> Option<Report> {
        let word = |at: usize| Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?));
        let time = |at: usize| Some(u64::from_le_bytes(b.get(at..at + 8)?.try_into().ok()?));
        Some(Report { bits: word(0)?, priority: word(4)?, from: time(8)?, until: time(16)? })
    }
}

/// An application may not end the system's processes, hear of crashes,
/// register a name that is not its own, or keep the system's services from
/// the processors (which the scheduler gives to the highest-priority
/// threads ready): a copy of systest started through the launcher, as
/// applications are, tries the first three on a restartable service (the
/// audio service, so that a broken rule costs only a restart), to raise a
/// thread above NORMAL, the services' priority, and to make a process that
/// may, and reports what was refused. Then it spins a thread on every
/// processor, as high as it could raise one, while the window system and
/// init must go on answering.
pub fn test_application_limits() -> TestResult {
    use proto::display::display;
    let s = |e: IpcError| e.to_string();
    let l = launcher::Client::new(proto::connect(launcher::NAME).map_err(|e| alloc::format!("{e:?}"))?);
    let koid_of = |name: &str| -> Result<Option<u64>, String> {
        Ok(l.tasks().map_err(s)?.iter().find(|t| t.name == name).map(|t| t.koid))
    };
    let Some(audio) = koid_of("audio")? else {
        println!("application limits: no audio service; skipped");
        return Ok(());
    };
    // Up before the application spins: the calls made then are answers
    // alone.
    let d = display::Client::new(proto::connect(display::NAME).map_err(|e| alloc::format!("{e:?}"))?);
    d.screen_info().map_err(s)?;
    let listener = proto::register(VERDICT).map_err(|e| alloc::format!("register {VERDICT}: {e:?}"))?;
    let app = l
        .launch("/system/bin/systest".into(), vec!["limits".into(), audio.to_string()])
        .map_err(s)?
        .map_err(|e| alloc::format!("launch: {e:?}"))?;
    println!("application limits: started a copy of systest as an application (process {app})");
    let deadline = runtime::time::deadline_after(runtime::time::Duration::from_secs(20));
    listener.wait(abi::signals::READABLE, deadline).map_err(|e| alloc::format!("no report: {e}"))?;
    let report = proto::accept(&listener).ok_or("the application did not connect")?;
    let msg = report.read_blocking(deadline).map_err(|e| alloc::format!("no verdict: {e}"))?;
    let r = Report::decode(&msg.bytes).ok_or("a malformed verdict")?;
    // Calls to both made and answered while its threads spin on every
    // processor: none, if they keep the services from them.
    let until = r.until.min(deadline);
    runtime::time::sleep_until(r.from.min(until));
    let mut answered = 0;
    while runtime::time::now_ns() < until {
        if d.screen_info().is_ok() && l.tasks().is_ok() && runtime::time::now_ns() < until {
            answered += 1;
        }
    }
    println!(
        "application limits: its threads spun at priority {} on every processor; the window system and init \
         answered {answered} times meanwhile",
        r.priority
    );
    check(r.bits & verdict::KILL_DENIED != 0, "an application may not end a system service")?;
    check(r.bits & verdict::WATCH_DENIED != 0, "an application may not hear of crashes")?;
    check(r.bits & verdict::FOREIGN_NAME_DENIED != 0, "an application may not register another's name")?;
    check(
        r.bits & verdict::PRIORITY_DENIED != 0,
        "an application may not raise a thread above NORMAL, nor make a process that may",
    )?;
    check(answered > 0, "the window system and init answer while an application spins on every processor")?;
    check(koid_of("audio")? == Some(audio), "the audio service still runs as it did")
}

/// Only Settings changes how the network is set up (its interfaces, its
/// DNS servers, its firewall), and only Settings and the Terminal read the
/// firewall: the network service refuses them to a system service, as to
/// any other program.
pub fn test_network_configuration() -> TestResult {
    use proto::net::{FirewallConfig, IpConfig, NetError, Scope, net};
    let c = net::Client::new(proto::connect(net::NAME).map_err(|e| alloc::format!("{e:?}"))?);
    let refused = |r: Result<Result<(), NetError>, IpcError>| r == Ok(Err(NetError::PermissionDenied));
    check(
        matches!(c.firewall(), Ok(Err(NetError::PermissionDenied))),
        "the firewall's settings are refused to a service",
    )?;
    check(
        matches!(c.firewall_log(), Ok(Err(NetError::PermissionDenied))),
        "the firewall's log is refused to a service",
    )?;
    let off = FirewallConfig { enabled: false, ..FirewallConfig::default() };
    check(refused(c.set_firewall(off)), "a service may not turn the firewall off")?;
    // The questions about applications that listen, and their answers, are
    // the desktop shell's.
    check(
        matches!(c.firewall_questions(), Ok(Err(NetError::PermissionDenied))),
        "the firewall's questions are refused to a service",
    )?;
    let (_ours, theirs) = Channel::create().map_err(|e| alloc::format!("{e:?}"))?;
    check(refused(c.watch_firewall(theirs)), "a service may not hear the firewall's questions")?;
    check(
        refused(c.answer_firewall("systest".into(), Some(Scope::Anywhere {}))),
        "a service may not answer the firewall's questions",
    )?;
    check(
        refused(c.set_dns_servers(vec!["192.0.2.53".parse().map_err(|_| "an address")?])),
        "a service may not change the DNS servers",
    )?;
    check(refused(c.configure("lo".into(), IpConfig::Dhcp {})), "a service may not configure an interface")
}

/// The time a connection may take starts when it is asked for, not when the
/// network service last had something to do: one that may take two seconds
/// is made after two and a half in which nobody asked for anything.
pub fn test_connection_after_a_rest() -> TestResult {
    use proto::net::{NetError, SocketEvent, TcpOptions, net};
    let e = |e: IpcError| alloc::format!("the network service: {e}");
    let refused = |e: NetError| alloc::format!("the network service refuses: {e:?}");
    let pair = || Channel::create().map_err(|e| e.to_string());
    let c = net::Client::new(proto::connect(net::NAME).map_err(|e| alloc::format!("{e:?}"))?);
    let (_listener, theirs) = pair()?;
    let any = "127.0.0.1:0".parse().map_err(|_| "an address")?;
    let here = c.tcp_listen(any, false, 1, TcpOptions::default(), theirs).map_err(e)?.map_err(refused)?;
    runtime::time::sleep(runtime::time::Duration::from_millis(2500));
    let (connection, theirs) = pair()?;
    let options = TcpOptions { connect_timeout_ms: 2000, ..TcpOptions::default() };
    c.tcp_connect(here, options, theirs).map_err(e)?.map_err(refused)?;
    let deadline = runtime::time::deadline_after(runtime::time::Duration::from_secs(10));
    let news = connection.read_blocking(deadline).map_err(|e| alloc::format!("no news of the connection: {e}"))?;
    match ipc::decode_event::<SocketEvent>(news).map_err(e)?.1 {
        SocketEvent::Connected { .. } => Ok(()),
        other => Err(alloc::format!("the connection: {other:?}")),
    }
}

/// Bluetooth is the user's: a program that is not one of their tools
/// (Settings, the Terminal), the desktop shell or the agent sees its status
/// and the devices, without the addresses that identify the computer and
/// them, and changes nothing. It may not switch Bluetooth, look for
/// devices, pair, connect, disconnect or forget one, answer pairing's
/// questions, make the computer visible, rename it, or read the
/// diagnostics: each is refused before the service looks for an adapter or
/// a device, so the answers are the same with and without them.
pub fn test_bluetooth_rights() -> TestResult {
    use proto::bluetooth::{BluetoothError, PairingAnswer, bluetooth};
    let c = bluetooth::Client::new(proto::connect(bluetooth::NAME).map_err(|e| alloc::format!("{e:?}"))?);
    // A service that is not there fails the test rather than hanging it.
    c.set_timeout(10_000_000_000);
    let e = |e: IpcError| alloc::format!("the Bluetooth service: {e}");
    let status = c.status().map_err(e)?;
    check(status.address == [0; 6], "the adapter's address is hidden from a program")?;
    let devices = c.devices().map_err(e)?;
    check(devices.iter().all(|d| d.address == [0; 6]), "the devices' addresses are hidden from a program")?;
    let refused = |r: Result<Result<(), BluetoothError>, IpcError>| matches!(r, Ok(Err(BluetoothError::Denied)));
    check(refused(c.set_powered(false)), "a program may not switch Bluetooth off")?;
    check(refused(c.discover(true)), "a program may not look for devices")?;
    // Whether there is a device 1 or not.
    check(refused(c.pair(1)), "a program may not pair with a device")?;
    check(refused(c.connect(1)), "a program may not connect a device")?;
    check(refused(c.disconnect(1)), "a program may not disconnect a device")?;
    check(refused(c.forget(1)), "a program may not forget a device")?;
    check(refused(c.set_auto_connect(1, false)), "a program may not choose which devices connect by themselves")?;
    check(refused(c.answer(1, PairingAnswer::Accept {})), "a program may not answer pairing's questions")?;
    check(refused(c.set_visible(true)), "a program may not make the computer visible")?;
    check(refused(c.set_name("systest".into())), "a program may not rename the computer")?;
    check(
        matches!(c.diagnostics(), Ok(Err(BluetoothError::Denied))),
        "Bluetooth's diagnostics are refused to a program",
    )
}

/// `systest limits KOID`: the application side of
/// [`test_application_limits`].
pub fn limits(target: Option<&String>) -> i32 {
    let mut bits = 0;
    let target: u64 = target.and_then(|t| t.parse().ok()).unwrap_or(0);
    if let Ok(ch) = proto::connect(launcher::NAME) {
        let l = launcher::Client::new(ch);
        if l.kill(target) == Ok(Err(proto::init::LaunchError::Denied)) {
            bits |= verdict::KILL_DENIED;
        }
        if matches!(l.watch(), Ok(Err(proto::init::LaunchError::Denied))) {
            bits |= verdict::WATCH_DENIED;
        }
    }
    // The shell's name is a system service's; any name outside systest's own
    // is refused, registered yet or not.
    if proto::register("shell").is_err() && proto::register("not-systest").is_err() {
        bits |= verdict::FOREIGN_NAME_DENIED;
    }
    // The highest priority it may give a thread of its own, and the most a
    // process it makes may have, asking for the most there is.
    let priority = (abi::priority::NORMAL + 1..=abi::priority::REALTIME)
        .rev()
        .find(|&p| runtime::thread::set_priority(p).is_ok())
        .unwrap_or(abi::priority::NORMAL);
    let _ = runtime::thread::set_priority(abi::priority::NORMAL);
    let child = crate::bare_process(abi::priority::REALTIME).and_then(|p| p.info()).map(|i| i.max_priority);
    if priority == abi::priority::NORMAL && child == Ok(abi::priority::NORMAL as u32) {
        bits |= verdict::PRIORITY_DENIED;
    }
    println!("application limits: the rules that held: {bits:#x} of {:#x}", verdict::ALL);
    let Ok(report) = proto::connect(VERDICT) else { return 1 };
    let from = runtime::time::now_ns() + SPIN_START_NS;
    let until = from + SPIN_NS;
    let sent = Report { bits, priority: priority as u32, from, until }.encode();
    if report.write(&sent, Vec::new()).is_err() {
        return 1;
    }
    spin(priority, until);
    // Stay until the verdict is read (the channel's other end closes).
    let _ =
        report.wait(abi::signals::PEER_CLOSED, runtime::time::deadline_after(runtime::time::Duration::from_secs(20)));
    i32::from(bits != verdict::ALL)
}

/// Spins a thread on every processor at `priority` until `until`
/// (monotonic nanoseconds), as a program gone wrong might.
fn spin(priority: usize, until: u64) {
    let cpus = runtime::object::system_info().map_or(1, |i| i.cpu_count.max(1) as usize);
    let spinners: Vec<_> = (0..cpus)
        .filter_map(|_| {
            let spinner = runtime::thread::Builder::new().name("spinner").priority(priority);
            spinner
                .spawn(move || {
                    while runtime::time::now_ns() < until {
                        core::hint::spin_loop();
                    }
                })
                .ok()
        })
        .collect();
    for s in spinners {
        let _ = s.join();
    }
}

/// The lock is the system's: a program may neither lock nor unlock the
/// screen, nor watch the lock, nor choose when it locks by itself (Settings
/// alone may), nor keep the screen awake from a window not its own. On a
/// fresh system the one account has no password, and the lock service signs
/// it in and unlocks the screen the window system starts locked.
pub fn test_the_lock() -> TestResult {
    use proto::display::{DisplayError, display};
    use proto::lock::{LockError, lock};
    let d = display::Client::new(proto::connect(display::NAME).map_err(|e| alloc::format!("{e:?}"))?);
    check(matches!(d.lock(), Ok(Err(DisplayError::Denied))), "a program may not lock the screen")?;
    check(matches!(d.unlock(), Ok(Err(DisplayError::Denied))), "a program may not unlock the screen")?;
    let (_ours, theirs) = Channel::create().map_err(|e| e.to_string())?;
    check(matches!(d.watch_lock(theirs), Ok(Err(DisplayError::Denied))), "a program may not watch the lock")?;
    // Asked for never, which would change nothing on a fresh system were
    // it taken.
    let idle = d.set_idle_timeout(0);
    check(matches!(idle, Ok(Err(DisplayError::Denied))), "a program may not set the idle timeout")?;
    let awake = d.keep_awake(u32::MAX, true);
    check(matches!(awake, Ok(Err(DisplayError::NoSuchWindow))), "a program keeps the screen awake from its windows")?;
    let active = d.user_active();
    check(matches!(active, Ok(Err(DisplayError::Denied))), "a program may not say that the user is there")?;
    let l = lock::Client::new(proto::connect(lock::NAME).map_err(|e| alloc::format!("{e:?}"))?);
    check(matches!(l.idle_timeout(), Ok(Err(LockError::Denied))), "a program may not read when the screen locks")?;
    let idle = l.set_idle_timeout(0);
    check(matches!(idle, Ok(Err(LockError::Denied))), "a program may not choose when the screen locks")?;
    let start = runtime::time::Instant::now();
    loop {
        let s = l.status().map_err(|e| e.to_string())?;
        check(!s.password, "the account signed in has no password on a fresh system")?;
        if !s.locked {
            return Ok(());
        }
        if start.elapsed().as_millis() > 20_000 {
            return Err("the lock service did not unlock the screen".into());
        }
        runtime::time::sleep(runtime::time::Duration::from_millis(100));
    }
}

/// Where the system services' private directories are.
const PRIVATE: &str = "/home/.private";
/// And those for what they do not keep, which is in memory.
const UNKEPT: &str = "/tmp/.private";
/// A place in one of those (there or not, the answer is the same).
const UNKEPT_FILE: &str = "/tmp/.private/compute/driver/record";

/// Files in them: the Wi-Fi service's saved networks (passphrases among
/// them), the Bluetooth service's paired devices (their link keys among
/// them), the firewall's settings, the accounts with their passwords'
/// records, the agent's key for a language model service, and NVIDIA's
/// driver, which the GPU VM runs (there or not, the answer is the same).
const PRIVATE_FILES: [&str; 6] = [
    "/home/.private/wlan/networks",
    "/home/.private/bluetooth/devices",
    "/home/.private/network/firewall",
    "/home/.private/accounts/accounts",
    "/home/.private/agent/anthropic-key",
    "/home/.private/compute/driver/record",
];

/// What a build of the system has for one service alone, in its image: the
/// key that nobody made, which every image has for the tests (`agent::keys`;
/// `validation/ui/agent-system-key.vts` has the agent read it).
const IN_THE_IMAGE: &str = "/system/.private";
const IN_THE_IMAGE_FILE: &str = "/system/.private/agent/tests/anthropic-key";

/// A file of systest's own, which it tries to put among them, and where it
/// tries to take theirs.
const OWN: &str = "/tmp/systest-own";
const TAKEN: &str = "/tmp/systest-taken";

/// Whether the file system refused a request with `Denied`.
fn denied<T>(r: Result<Result<T, FsError>, IpcError>) -> bool {
    matches!(r, Ok(Err(FsError::Denied)))
}

/// The system services' private directories (`/home/.private/<service>`)
/// are theirs alone. An application (as init starts systest) may not look
/// at, read, open, copy, write, replace, move or remove a file in one, nor
/// create a file there or move one in, nor list one: the file system
/// refuses before it looks the path up, whether the file is there or not,
/// and by whatever path. Nor may it list `/home/.private`, make a directory
/// there, or move it or `/home` (which would take the private directories
/// out from under the guard); a listing of `/home` neither shows it nor
/// counts it. The services' private directories in `/tmp`, for what they
/// do not keep, are theirs alone in the same way, and the rest of `/tmp`
/// is everyone's still.
pub fn test_private_directories() -> TestResult {
    let fs = vfs_client()?;
    let s = |e: IpcError| e.to_string();
    let f = |e: FsError| e.to_string();
    let contents = || Vmo::create(4).map_err(|e| e.to_string());
    let refused = |what: &str, at: &str, r: bool| check(r, &alloc::format!("an application may not {what} {at}"));
    let home = fs.read_dir("/home".into()).map_err(s)?.map_err(f)?;
    check(home.iter().any(|e| e.name == "user"), "a listing of /home shows the user's home")?;
    check(!home.iter().any(|e| e.name == ".private"), "a listing of /home does not show .private")?;
    let size = fs.stat("/home".into()).map_err(s)?.map_err(f)?.size;
    check(size == home.len() as u64, "the size of /home is what a listing of it shows")?;
    refused("stat", PRIVATE, denied(fs.stat(PRIVATE.into())))?;
    refused("list", PRIVATE, denied(fs.read_dir(PRIVATE.into())))?;
    refused("make a directory in", PRIVATE, denied(fs.mkdir("/home/.private/systest".into())))?;
    refused("rename", PRIVATE, denied(fs.rename(PRIVATE.into(), TAKEN.into())))?;
    refused("remove", PRIVATE, denied(fs.remove(PRIVATE.into())))?;
    refused("rename", "/home", denied(fs.rename("/home".into(), TAKEN.into())))?;

    fs.write_file(OWN.into(), contents()?, 4).map_err(s)?.map_err(f)?;
    for path in PRIVATE_FILES {
        refused("stat", path, denied(fs.stat(path.into())))?;
        refused("read", path, denied(fs.read_file(path.into())))?;
        refused("open", path, denied(fs.open(path.into(), open_flags::READ)))?;
        refused("open a file connection to", path, denied(fs.open_file(path.into(), open_flags::READ)))?;
        refused("copy", path, denied(fs.copy_file(path.into(), TAKEN.into())))?;
        refused("write", path, denied(fs.write_file(path.into(), contents()?, 4)))?;
        refused("replace", path, denied(fs.replace(OWN.into(), path.into())))?;
        refused("rename", path, denied(fs.rename(path.into(), TAKEN.into())))?;
        refused("remove", path, denied(fs.remove(path.into())))?;
        let dir = path.rsplit_once('/').map_or(PRIVATE, |(dir, _)| dir);
        let planted = alloc::format!("{dir}/planted");
        refused("create a file in", dir, denied(fs.open(planted.clone(), open_flags::WRITE | open_flags::CREATE)))?;
        refused("move a file into", dir, denied(fs.rename(OWN.into(), planted)))?;
        refused("list", dir, denied(fs.read_dir(dir.into())))?;
    }
    // Nor by a path that goes round.
    let round = "/home/user/../.private/wlan/networks";
    refused("read", round, denied(fs.read_file(round.into())))?;

    // The same in /tmp, where what the services do not keep is.
    let tmp = fs.read_dir("/tmp".into()).map_err(s)?.map_err(f)?;
    check(tmp.iter().any(|e| e.name == "systest-own"), "a listing of /tmp shows a program's own file")?;
    check(!tmp.iter().any(|e| e.name == ".private"), "a listing of /tmp does not show .private")?;
    let size = fs.stat("/tmp".into()).map_err(s)?.map_err(f)?.size;
    check(size == tmp.len() as u64, "the size of /tmp is what a listing of it shows")?;
    refused("stat", UNKEPT, denied(fs.stat(UNKEPT.into())))?;
    refused("list", UNKEPT, denied(fs.read_dir(UNKEPT.into())))?;
    refused("make a directory in", UNKEPT, denied(fs.mkdir("/tmp/.private/systest".into())))?;
    refused("rename", UNKEPT, denied(fs.rename(UNKEPT.into(), TAKEN.into())))?;
    refused("remove", UNKEPT, denied(fs.remove(UNKEPT.into())))?;
    refused("replace", UNKEPT, denied(fs.replace(OWN.into(), UNKEPT.into())))?;
    refused("stat", UNKEPT_FILE, denied(fs.stat(UNKEPT_FILE.into())))?;
    refused("read", UNKEPT_FILE, denied(fs.read_file(UNKEPT_FILE.into())))?;
    refused("open", UNKEPT_FILE, denied(fs.open(UNKEPT_FILE.into(), open_flags::READ)))?;
    refused("write", UNKEPT_FILE, denied(fs.write_file(UNKEPT_FILE.into(), contents()?, 4)))?;
    refused("replace", UNKEPT_FILE, denied(fs.replace(OWN.into(), UNKEPT_FILE.into())))?;
    refused("remove", UNKEPT_FILE, denied(fs.remove(UNKEPT_FILE.into())))?;
    let planted = "/tmp/.private/compute/planted";
    refused("create a file in", UNKEPT, denied(fs.open(planted.into(), open_flags::WRITE | open_flags::CREATE)))?;
    refused("move a file into", UNKEPT, denied(fs.rename(OWN.into(), planted.into())))?;
    refused("list", "/tmp/.private/compute", denied(fs.read_dir("/tmp/.private/compute".into())))?;
    let round = "/tmp/../tmp/.private/compute/driver/record";
    refused("read", round, denied(fs.read_file(round.into())))?;
    // The same in the system image, whose other files everyone reads.
    let system = fs.read_dir("/system".into()).map_err(s)?.map_err(f)?;
    check(system.iter().any(|e| e.name == "bin"), "a listing of /system shows its programs")?;
    check(!system.iter().any(|e| e.name == ".private"), "a listing of /system does not show .private")?;
    let size = fs.stat("/system".into()).map_err(s)?.map_err(f)?.size;
    check(size == system.len() as u64, "the size of /system is what a listing of it shows")?;
    for at in [IN_THE_IMAGE, "/system/.private/agent", "/system/.private/agent/tests"] {
        refused("stat", at, denied(fs.stat(at.into())))?;
        refused("list", at, denied(fs.read_dir(at.into())))?;
    }
    for path in [IN_THE_IMAGE_FILE, "/system/bin/../.private/agent/tests/anthropic-key"] {
        refused("stat", path, denied(fs.stat(path.into())))?;
        refused("read", path, denied(fs.read_file(path.into())))?;
        refused("open", path, denied(fs.open(path.into(), open_flags::READ)))?;
        refused("open a file connection to", path, denied(fs.open_file(path.into(), open_flags::READ)))?;
        refused("copy", path, denied(fs.copy_file(path.into(), TAKEN.into())))?;
        refused("write", path, denied(fs.write_file(path.into(), contents()?, 4)))?;
        refused("rename", path, denied(fs.rename(path.into(), TAKEN.into())))?;
        refused("remove", path, denied(fs.remove(path.into())))?;
    }
    // A directory of that name anywhere else in /tmp is a program's own.
    let deeper = "/tmp/systest-deeper/.private";
    fs.mkdir("/tmp/systest-deeper".into()).map_err(s)?.map_err(f)?;
    fs.mkdir(deeper.into()).map_err(s)?.map_err(f)?;
    let inside = fs.read_dir("/tmp/systest-deeper".into()).map_err(s)?.map_err(f)?;
    check(inside.iter().any(|e| e.name == ".private"), "a .private deeper in /tmp is a directory like any other")?;
    fs.remove(deeper.into()).map_err(s)?.map_err(f)?;
    fs.remove("/tmp/systest-deeper".into()).map_err(s)?.map_err(f)?;
    fs.remove(OWN.into()).map_err(s)?.map_err(f)
}

/// The password that everyone's files are encrypted with is changed in
/// Settings alone. The file system tells any other program that it may not,
/// whether the files are encrypted or not, and refuses it.
pub fn test_files_password() -> TestResult {
    let fs = vfs_client()?;
    check(fs.may_change_password().is_ok_and(|may| !may), "an application is told that it may not")?;
    let [current, new] = ["correct horse battery", "staple 42!"].map(Password::new);
    let answer = fs.change_password(current.map_err(|e| e.to_string())?, new.map_err(|e| e.to_string())?);
    check(matches!(answer, Ok(Err(PasswordError::Denied))), "an application may not change the password of the files")
}

/// Whether the accounts service refused a request with `Denied`.
fn not_allowed<T>(r: Result<Result<T, proto::accounts::AccountError>, IpcError>) -> bool {
    matches!(r, Ok(Err(proto::accounts::AccountError::Denied)))
}

/// The accounts are the accounts service's. A program reads its own account
/// (as init starts systest, the first account's, in the first session), and
/// runs with its `HOME` and `USER`; it may not list the accounts nor read
/// the session, sign anyone in or out, unlock the screen, hand over a
/// password, nor make, change or remove an account: the lock screen, the
/// shell and Settings may, each what is theirs.
pub fn test_accounts() -> TestResult {
    use proto::accounts::{FIRST_UID, Kind, NewAccount, accounts};
    let a = accounts::Client::new(proto::connect(accounts::NAME).map_err(|e| alloc::format!("{e:?}"))?);
    let me = a.me().map_err(|e| e.to_string())?.map_err(|e| e.to_string())?;
    check(me.uid == FIRST_UID && me.name == "user" && me.home == "/home/user", "a program reads its own account")?;
    check(me.kind == Kind::Administrator && !me.password, "the first account is an administrator without a password")?;
    let home = runtime::env::var("HOME");
    check(home.as_deref() == Some("/home/user"), "a program has its account's home as HOME")?;
    check(runtime::env::var("USER").as_deref() == Some("user"), "a program has its account's login name as USER")?;
    check(not_allowed(a.list()), "a program may not list the accounts")?;
    check(not_allowed(a.session()), "a program may not read the session")?;
    check(not_allowed(a.watch()), "a program may not watch the accounts")?;
    check(not_allowed(a.sign_in(FIRST_UID, String::new())), "a program may not sign an account in")?;
    check(not_allowed(a.unlock(String::new())), "a program may not unlock the screen")?;
    check(not_allowed(a.sign_out()), "a program may not sign the account out")?;
    check(not_allowed(a.adopt(String::new(), String::new())), "a program may not hand over a password")?;
    let mallory = NewAccount {
        full_name: "Mallory".into(),
        name: "mallory".into(),
        kind: Kind::Administrator,
        password: "veda1234".into(),
    };
    check(not_allowed(a.create(String::new(), mallory)), "a program may not make an account")?;
    check(not_allowed(a.set_kind(String::new(), FIRST_UID, Kind::Standard)), "a program may not change a type")?;
    let set = a.set_password(FIRST_UID, String::new(), "veda1234".into());
    check(not_allowed(set), "a program may not set a password")?;
    check(not_allowed(a.set_full_name(FIRST_UID, "Mallory".into())), "a program may not rename an account")?;
    check(not_allowed(a.set_disabled(String::new(), FIRST_UID, true)), "a program may not disable an account")?;
    check(not_allowed(a.remove(String::new(), FIRST_UID, false)), "a program may not remove an account")?;
    // And what it was refused changed nothing.
    let after = a.me().map_err(|e| e.to_string())?.map_err(|e| e.to_string())?;
    check(after == me, "what a program was refused changed nothing")
}

/// Each account's home is its own: a program reaches its account's home
/// (`HOME`, `/home/<name>`) and the installed packages, and nothing else of
/// `/home` (another account's home, the first account's for any other, a
/// home kept after its account went, a place no one has yet), which the
/// file system refuses before it looks the path up; a listing of `/home`
/// shows it those two alone. It may not make a home, nor move or remove its
/// own.
pub fn test_homes() -> TestResult {
    let home = runtime::env::var("HOME").ok_or("a program of an account's has a HOME")?;
    let own = home.strip_prefix("/home/").filter(|n| !n.is_empty() && !n.contains('/'));
    let own = own.ok_or_else(|| alloc::format!("{home} is not a home of /home"))?;
    let fs = vfs_client()?;
    let s = |e: IpcError| e.to_string();
    let f = |e: FsError| e.to_string();
    let refused = |what: &str, at: &str, r: bool| check(r, &alloc::format!("a program may not {what} {at}"));
    let listed = fs.read_dir("/home".into()).map_err(s)?.map_err(f)?;
    let mut names: Vec<&str> = listed.iter().map(|e| e.name.as_str()).collect();
    names.sort_unstable();
    let mut expected = vec![own, "packages"];
    expected.sort_unstable();
    check(names == expected, "a listing of /home shows a program its home and the packages alone")?;
    let mut elsewhere = vec!["/home/someone", "/home/someone/Documents/notes.txt", "/home/linux/bin/sh"];
    // The first account's, for another account.
    if own != "user" {
        elsewhere.extend(["/home/user", "/home/user/Documents"]);
    }
    for at in elsewhere {
        refused("look at", at, denied(fs.stat(at.into())))?;
        refused("read", at, denied(fs.read_file(at.into())))?;
        refused("list", at, denied(fs.read_dir(at.into())))?;
    }
    refused("make", "/home/someone", denied(fs.mkdir("/home/someone".into())))?;
    refused("remove", &home, denied(fs.remove(home.clone())))?;
    refused("move", &home, denied(fs.rename(home.clone(), "/tmp/taken".into())))?;
    // Its own it reaches, and changes.
    let file = alloc::format!("{home}/Documents/systest-home.txt");
    fs.write_file(file.clone(), Vmo::create(4).map_err(|e| e.to_string())?, 4).map_err(s)?.map_err(f)?;
    fs.remove(file).map_err(s)?.map_err(f)
}

/// `systest homes`, from a program of any account's (the Terminal's, in a
/// GUI script): [`test_homes`] for that account, its verdict on the log.
pub fn homes() -> i32 {
    match test_homes() {
        Ok(()) => {
            println!("homes of {}: PASS", runtime::env::var("USER").unwrap_or_default());
            0
        }
        Err(e) => {
            println!("homes: FAIL ({e})");
            1
        }
    }
}
