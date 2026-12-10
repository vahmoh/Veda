// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! `accounts` — the accounts service: the people who use this computer,
//! their passwords, and who is signed in (`proto::accounts`).
//!
//! * **The accounts** are its database (`accounts::database`), kept in its
//!   private directory with every account's wrong passwords ([`store`]):
//!   read as it starts, and at every change made in a copy, written whole,
//!   read back, then taken. A database that is there but cannot be read
//!   lets no account sign in, and is left as it is, for whoever repairs it.
//! * **The first start** makes the database of the first account, the one
//!   Veda had before it had accounts; the lock screen then hands over the
//!   password it kept, if it kept one (`accounts::adopt`), before anyone
//!   signs in.
//! * **Passwords** are checked and hashed on a thread of its own
//!   ([`hasher`]); the requests that need it are answered once it is done,
//!   one at a time for each program and for each account. Wrong ones count
//!   against the account they were of, and make its next wait
//!   (`accounts::throttle`).
//! * **Who may ask what** is `accounts::policy`'s, by the identity the
//!   registry gives each connection.
//! * **Sessions** are `init`'s to hold (`launcher::begin_session`): this
//!   service begins one as the lock screen signs an account in, and ends it
//!   as the shell signs it out; started again, it asks `init` for the one
//!   on.
//! * **Homes**: an account's is made with the folders every home has as the
//!   account is made, and again as it signs in if it went; it is removed
//!   with the account, or moved into the administrator's who removed it.
//! * **The places every account's programs share** (`/tmp`, `/dev/shm`)
//!   are emptied as a session ends, and again before the next begins, so
//!   that no account finds what another's programs left there.
//! * **Watchers** (the shell, the lock screen, Settings) hear when the
//!   accounts and the session change (`accounts::watch`).
//! * **The log** says who signed in and out, every wrong password, and
//!   every change of an account and who made it: the computer's record of
//!   what was done with its accounts. Passwords and their records stay out
//!   of it.
//! * **Without a lock screen** (`no-lock-screen`, from `init`), it signs the
//!   administrator in itself as it starts, as no one else could.

mod hasher;
mod store;

use abi::{WaitItem, signals};
use accounts::database::{Checked, Credential, Database, Entry};
use accounts::password::{Record, acceptable};
use accounts::policy::{self, Ask, Caller, Change};
use accounts::throttle::{Throttle, Throttles};
use ipc::{Decode, Encode};
use proto::accounts::{
    ACCOUNT_EVENT, Account, AccountError, AccountEvent, FIRST_UID, Kind, NewAccount, Session, accounts as protocol,
    method,
};
use proto::init::{ClientIdentity, SessionUser, launcher};
use runtime::object::{Channel, Message};
use runtime::println;
use zeroize::Zeroizing;

use hasher::{Done, Hasher, Job};
use store::{Found, Store};

/// Connections to the service: in all, and from one process.
const MAX_CLIENTS: usize = 32;
const MAX_CLIENTS_EACH: usize = 4;
/// Requests waiting for the hasher, from all programs (each has one at a
/// time).
const MAX_WAITING: usize = 16;
/// Channels that hear of changes.
const MAX_WATCHERS: usize = 16;
/// How long the service waits for `init`'s answers.
const LAUNCHER_TIMEOUT_NS: u64 = 10_000_000_000;
/// How often it tries again to read a database the file system did not
/// give.
const RETRY_NS: u64 = 5_000_000_000;

/// The Unix time, in seconds.
fn unix_s() -> u64 {
    runtime::time::unix_time_ns() / 1_000_000_000
}

/// A connection to the service.
struct Client {
    /// Its number (connections come and go).
    id: u64,
    channel: Channel,
    who: ClientIdentity,
    /// A request of its is with the hasher: it makes one at a time.
    busy: bool,
}

/// A request answered once the hasher is done, as asked.
enum Deferred {
    SignIn {
        uid: u32,
        password: Zeroizing<String>,
    },
    Unlock {
        password: Zeroizing<String>,
    },
    /// `account` without its password, which is `password`.
    Create {
        authorization: Zeroizing<String>,
        account: NewAccount,
        password: Zeroizing<String>,
    },
    Remove {
        authorization: Zeroizing<String>,
        uid: u32,
        keep_files: bool,
    },
    SetPassword {
        uid: u32,
        authorization: Zeroizing<String>,
        new: Zeroizing<String>,
    },
    SetKind {
        authorization: Zeroizing<String>,
        uid: u32,
        kind: Kind,
    },
    SetDisabled {
        authorization: Zeroizing<String>,
        uid: u32,
        disabled: bool,
    },
}

impl Deferred {
    /// Decodes the request of method `ordinal`.
    fn decode(ordinal: u32, d: &mut ipc::Decoder) -> Result<Deferred, ipc::DecodeError> {
        let secret = |d: &mut ipc::Decoder| String::decode(d).map(Zeroizing::new);
        let request = match ordinal {
            method::SIGN_IN => Deferred::SignIn { uid: u32::decode(d)?, password: secret(d)? },
            method::UNLOCK => Deferred::Unlock { password: secret(d)? },
            method::CREATE => {
                let authorization = secret(d)?;
                let mut account = NewAccount::decode(d)?;
                // Taken out of the account, to be wiped once hashed.
                let password = Zeroizing::new(core::mem::take(&mut account.password));
                Deferred::Create { authorization, account, password }
            }
            method::REMOVE => {
                Deferred::Remove { authorization: secret(d)?, uid: u32::decode(d)?, keep_files: bool::decode(d)? }
            }
            method::SET_PASSWORD => {
                Deferred::SetPassword { uid: u32::decode(d)?, authorization: secret(d)?, new: secret(d)? }
            }
            method::SET_KIND => {
                Deferred::SetKind { authorization: secret(d)?, uid: u32::decode(d)?, kind: Kind::decode(d)? }
            }
            method::SET_DISABLED => {
                Deferred::SetDisabled { authorization: secret(d)?, uid: u32::decode(d)?, disabled: bool::decode(d)? }
            }
            _ => return Err(ipc::DecodeError::BadTag(ordinal)),
        };
        d.finish()?;
        Ok(request)
    }
}

/// What a request with the hasher is to do once it is done.
enum Pending {
    SignIn { uid: u32 },
    Unlock { uid: u32 },
    Create { actor: u32, checked: Checked },
    Remove { actor: u32, uid: u32, keep_files: bool },
    SetPassword { actor: u32, uid: u32 },
    SetKind { actor: u32, uid: u32, kind: Kind },
    SetDisabled { actor: u32, uid: u32, disabled: bool },
}

impl Pending {
    /// The account whose password the job checks.
    fn actor(&self) -> u32 {
        match self {
            Pending::SignIn { uid } | Pending::Unlock { uid } => *uid,
            Pending::Create { actor, .. }
            | Pending::Remove { actor, .. }
            | Pending::SetPassword { actor, .. }
            | Pending::SetKind { actor, .. }
            | Pending::SetDisabled { actor, .. } => *actor,
        }
    }
}

/// A request with the hasher.
struct Waiting {
    ticket: u64,
    client: u64,
    ordinal: u32,
    txid: u32,
    pending: Pending,
}

/// The answer to a request the hasher was asked for: of its method's type.
enum Reply {
    Session(Result<Session, AccountError>),
    Account(Result<Account, AccountError>),
    Done(Result<(), AccountError>),
}

impl Reply {
    /// `e`, as the answer of method `ordinal`.
    fn refused(ordinal: u32, e: AccountError) -> Reply {
        match ordinal {
            method::SIGN_IN => Reply::Session(Err(e)),
            method::CREATE => Reply::Account(Err(e)),
            _ => Reply::Done(Err(e)),
        }
    }

    /// Sends it, as the answer of request `txid` of method `ordinal`.
    fn send(self, channel: &Channel, ordinal: u32, txid: u32) {
        let mut e = ipc::Encoder::with_header(ordinal, txid, ipc::FLAG_RESPONSE);
        match self {
            Reply::Session(r) => r.encode(&mut e),
            Reply::Account(r) => r.encode(&mut e),
            Reply::Done(r) => r.encode(&mut e),
        }
        let _ = e.send(channel);
    }
}

/// What a request the hasher may be asked for comes to, as it is asked.
enum Step {
    /// Answered at once: nothing is to be hashed.
    Now(Reply),
    /// For the hasher, then.
    Hash(Option<(Record, Zeroizing<String>)>, Option<Zeroizing<String>>, Pending),
}

/// The accounts service (see the module's comment).
struct Service {
    store: Store,
    /// The database, or why there is none to go by: it is damaged (no one
    /// signs in), or was not read yet (tried again).
    db: Result<Database, String>,
    /// When to try again to read the database, if it was not read.
    retry_at: Option<u64>,
    throttles: Throttles,
    /// The session on, as `init` holds it.
    session: Option<Session>,
    launcher: Option<launcher::Client>,
    hasher: Option<Hasher>,
    waiting: Vec<Waiting>,
    next_ticket: u64,
    listener: Option<Channel>,
    clients: Vec<Client>,
    next_client: u64,
    /// The clients with requests waiting (as the last wait found).
    ready: Vec<u64>,
    watchers: Vec<Channel>,
}

impl Service {
    // ---- the database ----------------------------------------------------

    /// Reads the database, or makes the first one: with the system, or
    /// again once the file system says what is there.
    fn load(&mut self, now: u64) {
        self.retry_at = None;
        self.db = match self.store.database() {
            Found::Read(db) => {
                println!("{} account(s)", db.len());
                Ok(db)
            }
            Found::None => {
                let db = Database::first();
                match self.store.set_database(&db) {
                    Ok(()) => {
                        println!("made the first account, {}, as Veda had it before accounts", FIRST_UID);
                        if let Some(first) = db.get(FIRST_UID) {
                            self.store.move_legacy(&first.home());
                        }
                        Ok(db)
                    }
                    Err(_) => {
                        self.retry_at = Some(now + RETRY_NS);
                        Err("the first account could not be kept".into())
                    }
                }
            }
            Found::Damaged(e) => {
                println!("{e}: no account signs in until it is repaired");
                Err(e.to_string())
            }
            Found::Unreadable(e) => {
                println!("cannot read the accounts: {e}: trying again");
                self.retry_at = Some(now + RETRY_NS);
                Err(format!("the accounts could not be read: {e}"))
            }
        };
        self.throttles = self.store.throttles(unix_s());
        self.tell(AccountEvent::AccountsChanged {});
    }

    fn db(&self) -> Result<&Database, AccountError> {
        self.db.as_ref().map_err(|_| AccountError::Unavailable)
    }

    fn entry(&self, uid: u32) -> Result<&Entry, AccountError> {
        self.db()?.get(uid).ok_or(AccountError::NotFound)
    }

    /// Makes a change in a copy of the database, keeps it, then takes it,
    /// and tells the watchers: nothing changes if it cannot be kept.
    fn change<T>(&mut self, f: impl FnOnce(&mut Database) -> Result<T, AccountError>) -> Result<T, AccountError> {
        let mut db = self.db()?.clone();
        let out = f(&mut db)?;
        if self.store.set_database(&db).is_err() {
            println!("cannot keep the change of the accounts");
            return Err(AccountError::Unavailable);
        }
        self.db = Ok(db);
        self.tell(AccountEvent::AccountsChanged {});
        Ok(out)
    }

    /// Keeps the wrong passwords.
    fn keep_throttles(&self) {
        if self.store.set_throttles(&self.throttles).is_err() {
            println!("cannot keep the count of wrong passwords");
        }
    }

    /// The name of account `uid`, for the log.
    fn name(&self, uid: u32) -> String {
        self.entry(uid).map_or_else(|_| format!("account {uid}"), |e| e.name.clone())
    }

    /// Account `uid` as the service tells of it.
    fn account(&self, uid: u32) -> Result<Account, AccountError> {
        let wait = self.throttles.of(uid).wait(unix_s()) as u32;
        Ok(self.entry(uid)?.account(wait))
    }

    // ---- passwords ---------------------------------------------------------

    /// What checks `password` as account `uid`'s: its record (`None`: it
    /// has no password, so any is its), or why none is taken now.
    fn check(
        &self,
        uid: u32,
        password: Zeroizing<String>,
    ) -> Result<Option<(Record, Zeroizing<String>)>, AccountError> {
        let e = self.entry(uid)?;
        if self.throttles.of(uid).wait(unix_s()) > 0 {
            return Err(AccountError::Throttled);
        }
        // One of an account's at a time: each counts before the next is
        // taken, so that the waits hold however many programs ask at once.
        if self.waiting.iter().any(|w| w.pending.actor() == uid) {
            return Err(AccountError::Busy);
        }
        match &e.credential {
            Credential::None => Ok(None),
            Credential::Set(r) => Ok(Some((r.clone(), password))),
            Credential::Damaged(..) => Err(AccountError::Damaged),
        }
    }

    /// A wrong password of account `uid`'s: it counts, and may make the
    /// next wait, which the watchers hear of (the lock screen shows it).
    fn failed(&mut self, uid: u32) {
        let wait = self.throttles.of_mut(uid).failed(unix_s());
        self.keep_throttles();
        if wait > 0 {
            self.tell(AccountEvent::AccountsChanged {});
        }
        let (n, name) = (self.throttles.of(uid).failures(), self.name(uid));
        if wait > 0 {
            println!("a wrong password for {name} ({n} since the right one): the next waits {wait} s");
        } else {
            println!("a wrong password for {name} ({n} since the right one)");
        }
    }

    /// Account `uid`'s password was right: its count starts again, and its
    /// record is kept as `renewed`, if it was made anew.
    fn right(&mut self, uid: u32, renewed: Option<Record>) {
        if self.throttles.of(uid) != Throttle::new() {
            self.throttles.of_mut(uid).succeeded();
            self.keep_throttles();
            self.tell(AccountEvent::AccountsChanged {});
        }
        if let Some(r) = renewed
            && self.change(|db| db.renew(uid, r)).is_ok()
        {
            println!("the password of {} was hashed anew, with stronger parameters", self.name(uid));
        }
    }

    // ---- sessions ------------------------------------------------------------

    /// `init`'s launcher, connected now if it was not.
    fn launcher(&mut self) -> Result<&launcher::Client, AccountError> {
        if self.launcher.is_none() {
            let l = proto::connect(launcher::NAME).map_err(|_| AccountError::Unavailable)?;
            let l = launcher::Client::new(l);
            l.set_timeout(LAUNCHER_TIMEOUT_NS);
            self.launcher = Some(l);
        }
        self.launcher.as_ref().ok_or(AccountError::Unavailable)
    }

    /// The session `init` holds, as the service starts again.
    fn find_session(&mut self) {
        let Ok(l) = self.launcher() else { return };
        match l.session() {
            Ok(Ok(Some((id, user)))) => {
                println!("{} is signed in (session {id})", user.name);
                self.session = Some(Session { id, uid: user.uid });
            }
            Ok(Ok(None)) => {}
            other => println!("init did not say who is signed in: {other:?}"),
        }
    }

    /// Begins account `uid`'s session, its home made first if it went.
    fn begin_session(&mut self, uid: u32) -> Result<Session, AccountError> {
        if self.session.is_some() {
            return Err(AccountError::SessionActive);
        }
        let e = self.entry(uid)?;
        let user = SessionUser { uid, name: e.name.clone(), home: e.home(), admin: e.kind == Kind::Administrator };
        if !self.store.has_home(&user.home) && self.store.make_home(&user.home).is_ok() {
            println!("made the home of {} again: it was not there", user.name);
        }
        // Emptied as the last session ended; again now, for whatever its
        // programs left as they were ending.
        self.clear_shared();
        let name = user.name.clone();
        let id = match self.launcher()?.begin_session(user) {
            Ok(Ok(id)) => id,
            other => {
                println!("init did not begin the session of {name}: {other:?}");
                self.launcher = None;
                return Err(AccountError::Unavailable);
            }
        };
        let session = Session { id, uid };
        self.session = Some(session);
        if self.change(|db| db.signed_in(uid, unix_s())).is_err() {
            println!("cannot keep when {name} signed in");
        }
        println!("{name} signed in (session {id})");
        self.tell(AccountEvent::SessionChanged {});
        Ok(session)
    }

    /// Ends the session, with what still runs of it.
    fn end_session(&mut self) -> Result<(), AccountError> {
        let s = self.session.ok_or(AccountError::NoSession)?;
        match self.launcher()?.end_session(s.id) {
            // Ended already, as `init` knows.
            Ok(Ok(())) | Ok(Err(proto::init::LaunchError::NotFound)) => {}
            other => {
                println!("init did not end session {}: {other:?}", s.id);
                self.launcher = None;
                return Err(AccountError::Unavailable);
            }
        }
        self.session = None;
        println!("{} signed out (session {})", self.name(s.uid), s.id);
        self.clear_shared();
        self.tell(AccountEvent::SessionChanged {});
        Ok(())
    }

    /// Empties the places every account's programs share (`/tmp`,
    /// `/dev/shm`): with no session on, none of an account's programs runs
    /// to miss what is there.
    fn clear_shared(&self) {
        let removed = self.store.clear_shared();
        if removed > 0 {
            println!("removed {removed} thing(s) a session left in {}", store::SHARED.join(" and "));
        }
    }

    /// With no lock screen to sign in at: signs the computer's first
    /// administrator who can sign in, in.
    fn sign_in_without_lock_screen(&mut self) {
        if self.session.is_some() {
            return;
        }
        // No lock screen hands a password over.
        let nothing = |db: &mut Database| {
            db.adopt_nothing();
            Ok(())
        };
        if self.db().is_ok_and(Database::adoptable) && self.change(nothing).is_err() {
            return println!("cannot keep that no lock screen hands a password over");
        }
        let Ok(db) = self.db() else { return };
        let Some(uid) = db.entries().find(|e| e.kind == Kind::Administrator && e.can_sign_in()).map(|e| e.uid) else {
            return println!("no administrator can sign in, and there is no lock screen");
        };
        if let Err(e) = self.begin_session(uid) {
            println!("cannot sign {} in: {e}", self.name(uid));
        }
    }

    // ---- watchers ----------------------------------------------------------

    /// Tells the watchers `event`. Those that went away are dropped; a full
    /// channel misses it.
    fn tell(&mut self, event: AccountEvent) {
        self.watchers
            .retain(|w| !matches!(ipc::send_event(w, ACCOUNT_EVENT, event.clone()), Err(ipc::IpcError::PeerClosed)));
    }

    // ---- the protocol --------------------------------------------------------

    /// Accepts connections (as many as allowed) and answers the requests of
    /// the clients that sent any.
    fn serve(&mut self) {
        if let Some(l) = &self.listener {
            while let Some((channel, who)) = proto::accept_with_identity(l) {
                let own = self.clients.iter().filter(|c| c.who.koid == who.koid).count();
                if self.clients.len() >= MAX_CLIENTS || own >= MAX_CLIENTS_EACH {
                    println!("{} has too many connections; one refused", who.name);
                    continue;
                }
                self.next_client += 1;
                self.ready.push(self.next_client);
                self.clients.push(Client { id: self.next_client, channel, who, busy: false });
            }
        }
        for id in core::mem::take(&mut self.ready) {
            let Some(i) = self.clients.iter().position(|c| c.id == id) else { continue };
            let mut client = self.clients.swap_remove(i);
            let alive = loop {
                match client.channel.read() {
                    Ok(msg) => self.request(&mut client, msg),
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
    fn request(&mut self, client: &mut Client, msg: Message) {
        if let Ok(h) = ipc::Header::parse(&msg.bytes)
            && method::hashes(h.ordinal)
        {
            return self.deferred(client, msg);
        }
        match protocol::dispatch(&mut Call { service: self, who: &client.who }, msg) {
            Ok(reply) => {
                let _ = reply.send(&client.channel);
            }
            Err(e) => println!("bad request from {}: {}", client.who.name, e),
        }
    }

    /// A request that may need the hasher: answered at once, or parked
    /// until it is done ([`Service::take_hashed`]).
    fn deferred(&mut self, client: &mut Client, mut msg: Message) {
        let decoded = ipc::open(&mut msg).and_then(|(h, mut d)| Ok((h, Deferred::decode(h.ordinal, &mut d)?)));
        let (header, request) = match decoded {
            Ok(v) => v,
            Err(_) => {
                if let Ok(h) = ipc::Header::parse(&msg.bytes) {
                    let _ = ipc::refuse(&client.channel, h, ipc::Refusal::Malformed);
                }
                return;
            }
        };
        let (ordinal, txid) = (header.ordinal, header.txid);
        let refuse = |e| Reply::refused(ordinal, e).send(&client.channel, ordinal, txid);
        if client.busy {
            return refuse(AccountError::Busy);
        }
        if self.waiting.len() >= MAX_WAITING || self.hasher.is_none() {
            return refuse(AccountError::Unavailable);
        }
        match self.start(&client.who, request) {
            Ok(Step::Now(reply)) => reply.send(&client.channel, ordinal, txid),
            // Nothing to check nor to hash (an administrator without a
            // password): done at once.
            Ok(Step::Hash(None, None, pending)) => {
                let done = Done { ticket: 0, right: true, hashed: None, renewed: None };
                self.finish(pending, ordinal, done).send(&client.channel, ordinal, txid);
            }
            Ok(Step::Hash(check, hash, pending)) => {
                self.next_ticket += 1;
                let ticket = self.next_ticket;
                if let Some(h) = &self.hasher {
                    h.give(Job { ticket, check, hash });
                }
                self.waiting.push(Waiting { ticket, client: client.id, ordinal, txid, pending });
                client.busy = true;
            }
            Err(e) => refuse(e),
        }
    }

    /// The account the caller `who` runs as, if it may manage accounts.
    fn actor(&self, who: &ClientIdentity) -> Result<&Entry, AccountError> {
        if !policy::may(&Caller::of(who), Ask::Manage) {
            return Err(AccountError::Denied);
        }
        self.entry(who.uid).map_err(|_| AccountError::Denied)
    }

    /// What `request` from `who` comes to, as it is asked: checked as far as
    /// it can be before the hasher.
    fn start(&mut self, who: &ClientIdentity, request: Deferred) -> Result<Step, AccountError> {
        let caller = Caller::of(who);
        match request {
            Deferred::SignIn { uid, password } => {
                if !policy::may(&caller, Ask::SignIn) {
                    return Err(AccountError::Denied);
                }
                if self.session.is_some() {
                    return Err(AccountError::SessionActive);
                }
                if self.entry(uid)?.disabled {
                    return Err(AccountError::Disabled);
                }
                // Not before the lock screen has handed over its password.
                if self.db()?.awaits_password(uid) {
                    println!("{} waits for the lock screen's password: not signed in", self.name(uid));
                    return Err(AccountError::Invalid);
                }
                match self.check(uid, password)? {
                    None => Ok(Step::Now(Reply::Session(self.begin_session(uid)))),
                    check => Ok(Step::Hash(check, None, Pending::SignIn { uid })),
                }
            }
            Deferred::Unlock { password } => {
                if !policy::may(&caller, Ask::Unlock) {
                    return Err(AccountError::Denied);
                }
                let uid = self.session.ok_or(AccountError::NoSession)?.uid;
                match self.check(uid, password)? {
                    None => Ok(Step::Now(Reply::Done(Ok(())))),
                    check => Ok(Step::Hash(check, None, Pending::Unlock { uid })),
                }
            }
            Deferred::Create { authorization, account, password } => {
                let actor = self.actor(who)?;
                policy::may_change(actor, None, Change::Create)?;
                let checked = self.db()?.check_new(&account)?;
                if !password.is_empty() {
                    acceptable(&password)?;
                }
                let actor = actor.uid;
                let check = self.check(actor, authorization)?;
                let new = (!password.is_empty()).then_some(password);
                Ok(Step::Hash(check, new, Pending::Create { actor, checked }))
            }
            Deferred::Remove { authorization, uid, keep_files } => {
                let actor = self.actor(who)?;
                policy::may_change(actor, Some(uid), Change::Remove)?;
                if self.session.is_some_and(|s| s.uid == uid) {
                    return Err(AccountError::SignedIn);
                }
                // Refused now what would be refused then.
                self.db()?.clone().remove(uid)?;
                let actor = actor.uid;
                let check = self.check(actor, authorization)?;
                Ok(Step::Hash(check, None, Pending::Remove { actor, uid, keep_files }))
            }
            Deferred::SetPassword { uid, authorization, new } => {
                let actor = self.actor(who)?;
                policy::may_change(actor, Some(uid), Change::Password)?;
                self.entry(uid)?;
                if !new.is_empty() {
                    acceptable(&new)?;
                }
                let actor = actor.uid;
                let check = self.check(actor, authorization)?;
                let new = (!new.is_empty()).then_some(new);
                Ok(Step::Hash(check, new, Pending::SetPassword { actor, uid }))
            }
            Deferred::SetKind { authorization, uid, kind } => {
                let actor = self.actor(who)?;
                policy::may_change(actor, Some(uid), Change::Kind)?;
                self.db()?.clone().set_kind(uid, kind)?;
                let actor = actor.uid;
                let check = self.check(actor, authorization)?;
                Ok(Step::Hash(check, None, Pending::SetKind { actor, uid, kind }))
            }
            Deferred::SetDisabled { authorization, uid, disabled } => {
                let actor = self.actor(who)?;
                policy::may_change(actor, Some(uid), Change::Disabled)?;
                if disabled && self.session.is_some_and(|s| s.uid == uid) {
                    return Err(AccountError::SignedIn);
                }
                self.db()?.clone().set_disabled(uid, disabled)?;
                let actor = actor.uid;
                let check = self.check(actor, authorization)?;
                Ok(Step::Hash(check, None, Pending::SetDisabled { actor, uid, disabled }))
            }
        }
    }

    /// Takes what the hasher has done, and answers the requests it was for.
    fn take_hashed(&mut self) {
        let Some(hasher) = &self.hasher else { return };
        for done in hasher.take() {
            let Some(i) = self.waiting.iter().position(|w| w.ticket == done.ticket) else { continue };
            let w = self.waiting.remove(i);
            let reply = self.finish(w.pending, w.ordinal, done);
            if let Some(c) = self.clients.iter_mut().find(|c| c.id == w.client) {
                c.busy = false;
                reply.send(&c.channel, w.ordinal, w.txid);
            }
        }
    }

    /// Finishes `pending`, a request of method `ordinal`, as `done` says.
    /// A program that went meanwhile is not answered, but what it asked for
    /// is done: its password was given.
    fn finish(&mut self, pending: Pending, ordinal: u32, done: Done) -> Reply {
        let actor = pending.actor();
        if !done.right {
            self.failed(actor);
            return Reply::refused(ordinal, AccountError::WrongPassword);
        }
        self.right(actor, done.renewed);
        let hashed = match done.hashed {
            None => None,
            Some(Ok(r)) => Some(r),
            Some(Err(e)) => {
                println!("cannot hash a new password: {e}");
                return Reply::refused(ordinal, AccountError::Unavailable);
            }
        };
        let now = unix_s();
        let by = self.name(actor);
        match pending {
            Pending::SignIn { uid } => Reply::Session(self.begin_session(uid)),
            Pending::Unlock { uid } => {
                println!("{} unlocked the screen", self.name(uid));
                Reply::Done(Ok(()))
            }
            Pending::Create { checked, .. } => {
                let kind = checked.kind;
                // What is there already is no new account's: set aside,
                // before the account is made. An account is never made
                // over files that cannot be (a removed account's, which
                // the new one of its name would then own).
                let home = accounts::database::home_of(&checked.name);
                // (An account that took the name meanwhile keeps its home:
                // `create` below refuses the name.)
                let free = self.db().is_ok_and(|db| db.by_name(&checked.name).is_none());
                if free && self.store.has_home(&home) {
                    match self.store.set_aside(&home) {
                        Ok(to) => println!("{home} was there before its account: set aside as {to}"),
                        Err(_) => {
                            println!("{home} is there and cannot be set aside: no account is made over it");
                            return Reply::refused(ordinal, AccountError::Unavailable);
                        }
                    }
                }
                let made = self.change(|db| db.create(checked, hashed, now));
                Reply::Account(made.and_then(|uid| {
                    let home = self.entry(uid)?.home();
                    if self.store.make_home(&home).is_err() {
                        println!("the home of the new account could not be made: it is made as it signs in");
                    }
                    println!("{by} made the {} account {} (user {uid})", kind.label().to_lowercase(), self.name(uid));
                    self.account(uid)
                }))
            }
            Pending::Remove { uid, keep_files, .. } => {
                let into = self.entry(actor).map(Entry::home);
                Reply::Done(self.change(|db| db.remove(uid)).map(|gone| {
                    self.throttles.forget(uid);
                    self.keep_throttles();
                    let home = gone.home();
                    // Kept: into the administrator's home, or failing that
                    // set aside; never deleted, and never left where a later
                    // account of its name would find it.
                    let kept = match into {
                        Ok(into) if keep_files => self.store.move_home(&home, &into, &gone.name).ok(),
                        _ => None,
                    };
                    let kept = kept.or_else(|| {
                        let removed = !keep_files && self.store.remove_home(&home).is_ok();
                        if removed { None } else { self.store.set_aside(&home).ok() }
                    });
                    match kept {
                        Some(to) => println!("{by} removed the account {} (its files moved to {to})", gone.name),
                        None if self.store.has_home(&home) => println!(
                            "{by} removed the account {}; its files could be neither moved nor removed, and are left \
                             at {home}, where no account of its name is made over them",
                            gone.name
                        ),
                        None => println!("{by} removed the account {} and its files", gone.name),
                    }
                }))
            }
            Pending::SetPassword { uid, .. } => {
                let set = hashed.is_some();
                Reply::Done(self.change(|db| db.set_password(uid, hashed, now)).map(|()| {
                    // A new password clears the wrong ones given for the old.
                    if self.throttles.of(uid) != Throttle::new() {
                        self.throttles.of_mut(uid).succeeded();
                        self.keep_throttles();
                    }
                    let whose = self.name(uid);
                    println!("{by} {} the password of {whose}", if set { "set" } else { "removed" });
                }))
            }
            Pending::SetKind { uid, kind, .. } => Reply::Done(self.change(|db| db.set_kind(uid, kind)).map(|()| {
                let what = if kind == Kind::Administrator { "an administrator" } else { "a standard account" };
                println!("{by} made {} {what}", self.name(uid));
            })),
            Pending::SetDisabled { uid, disabled, .. } => {
                Reply::Done(self.change(|db| db.set_disabled(uid, disabled)).map(|()| {
                    println!("{by} {} the account {}", if disabled { "disabled" } else { "enabled" }, self.name(uid));
                }))
            }
        }
    }

    // ---- the main loop -------------------------------------------------------

    /// Blocks until a client, the hasher or a retry needs attention.
    fn wait(&mut self) {
        let readable = signals::READABLE | signals::PEER_CLOSED;
        let mut items: Vec<WaitItem> = Vec::new();
        let deadline = self.retry_at.unwrap_or(abi::DEADLINE_INFINITE);
        if let Some(h) = &self.hasher {
            items.push(WaitItem { handle: h.event_handle(), signals: signals::SIGNALED, ..Default::default() });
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
            if self.retry_at.is_some_and(|t| now >= t) {
                self.load(now);
            }
            self.take_hashed();
            self.serve();
            self.wait();
        }
    }
}

/// A request answered at once, of a client `who`.
struct Call<'a> {
    service: &'a mut Service,
    who: &'a ClientIdentity,
}

impl Call<'_> {
    fn may(&self, ask: Ask) -> Result<(), AccountError> {
        if policy::may(&Caller::of(self.who), ask) { Ok(()) } else { Err(AccountError::Denied) }
    }
}

impl protocol::Server for Call<'_> {
    fn me(&mut self) -> Result<Account, AccountError> {
        self.may(Ask::Me)?;
        self.service.account(self.who.uid)
    }

    fn list(&mut self) -> Result<Vec<Account>, AccountError> {
        self.may(Ask::List)?;
        let db = self.service.db()?;
        let now = unix_s();
        Ok(db.entries().map(|e| e.account(self.service.throttles.of(e.uid).wait(now) as u32)).collect())
    }

    fn session(&mut self) -> Result<Option<Session>, AccountError> {
        self.may(Ask::Session)?;
        Ok(self.service.session)
    }

    /// Not reached: `Service::deferred` answers these.
    fn sign_in(&mut self, _uid: u32, _password: String) -> Result<Session, AccountError> {
        Err(AccountError::Unavailable)
    }

    /// Not reached either.
    fn unlock(&mut self, _password: String) -> Result<(), AccountError> {
        Err(AccountError::Unavailable)
    }

    fn sign_out(&mut self) -> Result<(), AccountError> {
        self.may(Ask::SignOut)?;
        self.service.end_session()
    }

    /// Not reached either.
    fn create(&mut self, _authorization: String, _account: NewAccount) -> Result<Account, AccountError> {
        Err(AccountError::Unavailable)
    }

    /// Not reached either.
    fn remove(&mut self, _authorization: String, _uid: u32, _keep_files: bool) -> Result<(), AccountError> {
        Err(AccountError::Unavailable)
    }

    /// A full name changes with no password: it is what people see, which
    /// gives no one more than they had.
    fn set_full_name(&mut self, uid: u32, full_name: String) -> Result<(), AccountError> {
        let actor = self.service.actor(self.who)?;
        policy::may_change(actor, Some(uid), Change::FullName)?;
        let by = actor.name.clone();
        self.service.change(|db| db.set_full_name(uid, &full_name))?;
        println!("{by} changed the full name of {}", self.service.name(uid));
        Ok(())
    }

    /// Not reached either.
    fn set_password(&mut self, _uid: u32, _authorization: String, _new: String) -> Result<(), AccountError> {
        Err(AccountError::Unavailable)
    }

    /// Not reached either.
    fn set_kind(&mut self, _authorization: String, _uid: u32, _kind: Kind) -> Result<(), AccountError> {
        Err(AccountError::Unavailable)
    }

    /// Not reached either.
    fn set_disabled(&mut self, _authorization: String, _uid: u32, _disabled: bool) -> Result<(), AccountError> {
        Err(AccountError::Unavailable)
    }

    fn watch(&mut self) -> Result<Channel, AccountError> {
        self.may(Ask::Watch)?;
        let watchers = &mut self.service.watchers;
        watchers.retain(|w| !w.wait(signals::PEER_CLOSED, 0).is_ok_and(|s| s & signals::PEER_CLOSED != 0));
        if watchers.len() >= MAX_WATCHERS {
            return Err(AccountError::Unavailable);
        }
        let (ours, theirs) = Channel::create().map_err(|_| AccountError::Unavailable)?;
        watchers.push(ours);
        Ok(theirs)
    }

    /// The lock screen's password from before accounts, once.
    fn adopt(&mut self, record: String, throttle: String) -> Result<(), AccountError> {
        self.may(Ask::Adopt)?;
        let record = Zeroizing::new(record);
        let now = unix_s();
        self.service.change(|db| db.adopt(&record, now))?;
        self.service.throttles.set(FIRST_UID, Throttle::parse(&throttle, now));
        self.service.keep_throttles();
        let name = self.service.name(FIRST_UID);
        match self.service.entry(FIRST_UID).map(|e| &e.credential) {
            Ok(Credential::None) => println!("the lock screen kept no password: {name} has none"),
            Ok(Credential::Damaged(..)) => println!("the lock screen's password became {name}'s, but cannot be read"),
            _ => println!("the lock screen's password became {name}'s"),
        }
        Ok(())
    }
}

fn main() {
    let no_lock_screen = std::env::args().any(|a| a == "no-lock-screen");
    let store = Store::open();
    let hasher = Hasher::start();
    if hasher.is_none() {
        println!("cannot start the hasher: no password can be checked");
    }
    let listener = proto::register(protocol::NAME).ok();
    if listener.is_none() {
        println!("cannot register the accounts service");
    }
    let mut service = Service {
        store,
        db: Err("not read yet".into()),
        retry_at: None,
        throttles: Throttles::new(),
        session: None,
        launcher: None,
        hasher,
        waiting: Vec::new(),
        next_ticket: 0,
        listener,
        clients: Vec::new(),
        next_client: 0,
        ready: Vec::new(),
        watchers: Vec::new(),
    };
    service.load(runtime::time::now_ns());
    service.find_session();
    if no_lock_screen {
        service.sign_in_without_lock_screen();
    }
    println!("ready");
    service.run()
}
