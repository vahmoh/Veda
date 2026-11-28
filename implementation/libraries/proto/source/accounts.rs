// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The accounts service (`accounts`): the people who use this computer,
//! each with an account of their own, and who is signed in.
//!
//! **Accounts.** Each has a user id ([`Account::uid`], POSIX's, from
//! [`FIRST_UID`], never given to another account once used), a login name
//! that names it to the system (its home, `/home/<name>`, and `USER`) and
//! stays as it was made, a full name that people see and that may change,
//! and a type ([`Kind`]): an administrator manages the computer and its
//! accounts, a standard account only itself. The first account, made as
//! the service first starts, is the one Veda had before it had accounts:
//! `user`, user id 1000, home `/home/user`, an administrator.
//!
//! **Passwords** are the service's alone. It keeps a salted Argon2id hash
//! of each in its private directory and gives neither the password nor the
//! hash to anyone; an account may have none, and then anyone at the
//! computer may sign in to it. Wrong passwords count against their account
//! alone, wherever they were given (the lock screen, Settings), and make
//! the next wait.
//!
//! **Sessions.** One account at a time is signed in at the computer's
//! screen: its [`Session`]. The lock screen signs an account in, and
//! unlocks the session's when the screen locked; the desktop shell signs
//! it out. `init` holds the session (`launcher::begin_session`), starts the
//! applications in it as its account, and ends what still runs of it when
//! it ends.
//!
//! **Who may do what**, by identity (`init::ClientIdentity`):
//!
//! | Caller | May |
//! |--------|-----|
//! | Any application | read its own account ([`accounts::Client::me`]) |
//! | The lock screen | list the accounts, sign one in, unlock the session's, hand over the password it kept before accounts |
//! | The desktop shell | list the accounts, read the session, sign it out, watch |
//! | Settings | list the accounts, read the session, watch; change its own account; as an administrator's, every account |
//! | Other system services | read the session, watch |
//!
//! An account changes its own full name freely, and its own password with
//! the one set now. Every other change (another account's, or anyone's
//! type, or making and removing accounts) is an administrator's, who gives
//! their own password with it ([`NewAccount`], `authorization`), so that
//! someone who has an administrator's unlocked computer for a moment cannot
//! make themselves one. The computer keeps an administrator who can sign
//! in: the last one is neither removed, disabled nor made standard.
//!
//! Hashing a password takes a moment on purpose (a fraction of a second,
//! more under emulation), so the service answers the requests that hash
//! once it is done, and [`AccountsLink`] calls it from a background
//! thread, for applications that must not wait.

use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::fmt;

use abi::RawHandle;
use ipc::{enumeration, message, protocol, union};
use runtime::object::{Channel, Event};
use runtime::sync::{Condvar, Mutex};
use zeroize::Zeroize;

/// The user id of the system: `init`, its services and what they start,
/// which run for no account.
pub const SYSTEM_UID: u32 = 0;
/// The first account's user id, and the first an account may have.
pub const FIRST_UID: u32 = 1000;
/// The last user id an account may have (POSIX systems give those above
/// to programs and to directories of accounts on other machines).
pub const LAST_UID: u32 = 59_999;
/// The most accounts a computer keeps.
pub const MAX_ACCOUNTS: usize = 256;
/// The longest login name (bytes, which are ASCII).
pub const MAX_NAME: usize = 32;
/// The longest full name, in characters (and so 256 bytes at most).
pub const MAX_FULL_NAME: usize = 64;
/// The folder of an administrator's home that the files of the accounts it
/// removed, keeping their files, move into, each in a folder of its own.
pub const REMOVED_ACCOUNTS: &str = "Removed accounts";
/// The fewest characters a password has.
pub const MIN_PASSWORD: usize = 4;
/// The most bytes a password has.
pub const MAX_PASSWORD: usize = 256;

// The accounts' user ids are above the system's, and as many as there may
// be accounts.
const _: () = assert!(SYSTEM_UID < FIRST_UID && FIRST_UID < LAST_UID);
const _: () = assert!((LAST_UID - FIRST_UID) as usize >= MAX_ACCOUNTS);

enumeration! {
    /// What an account may do.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub enum Kind {
        /// Manages the computer and its accounts.
        Administrator = 1,
        /// Manages only itself.
        Standard = 2,
    }
}

impl Kind {
    /// Its name for people.
    pub fn label(self) -> &'static str {
        match self {
            Kind::Administrator => "Administrator",
            Kind::Standard => "Standard",
        }
    }
}

enumeration! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum AccountError {
        /// The calling program may not ask that (see the module's table).
        Denied = 1,
        /// Only an administrator may do that.
        NotAdministrator = 2,
        /// No account has that user id (or that login name).
        NotFound = 3,
        /// The password given is not the account's.
        WrongPassword = 4,
        /// Too many wrong passwords were given for the account: none is
        /// taken for a while ([`Account::wait_s`] says how long).
        Throttled = 5,
        /// The new password has fewer than [`MIN_PASSWORD`] characters.
        TooShort = 6,
        /// The new password has more than [`MAX_PASSWORD`] bytes.
        TooLong = 7,
        /// The login name is not one an account may have (see
        /// [`NewAccount::name`]).
        InvalidName = 8,
        /// The login name is the system's (`root`, `system`...).
        ReservedName = 9,
        /// Another account has the login name.
        NameTaken = 10,
        /// The full name is not one an account may have (see
        /// [`NewAccount::full_name`]).
        InvalidFullName = 11,
        /// Another account has the full name, which would make the two
        /// look alike on the lock screen.
        FullNameTaken = 12,
        /// The computer has [`MAX_ACCOUNTS`] accounts, or has given every
        /// user id.
        TooMany = 13,
        /// The change would leave the computer without an administrator
        /// who can sign in.
        LastAdministrator = 14,
        /// The account is disabled: it does not sign in.
        Disabled = 15,
        /// The account is signed in: it is neither removed nor disabled
        /// until it signs out.
        SignedIn = 16,
        /// Another account is signed in.
        SessionActive = 17,
        /// No account is signed in.
        NoSession = 18,
        /// The record of the account's password cannot be read: no
        /// password signs it in until an administrator sets one.
        Damaged = 19,
        /// The calling program has a request of the kind still being
        /// done, or a password of the same account is still being
        /// checked: each is done in turn, so that every wrong one counts
        /// before the next is taken.
        Busy = 20,
        /// The service could not keep the change (its store could not be
        /// written), or could not reach `init` for the session.
        Unavailable = 21,
        /// The request makes no sense now (a password handed over twice).
        Invalid = 22,
    }
}

impl fmt::Display for AccountError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AccountError::Denied => f.write_str("This program may not do that with accounts."),
            AccountError::NotAdministrator => f.write_str("Only an administrator can do that."),
            AccountError::NotFound => f.write_str("There is no such account."),
            AccountError::WrongPassword => f.write_str("The password is not right."),
            AccountError::Throttled => {
                f.write_str("Too many wrong passwords were given. Wait a little, then try again.")
            }
            AccountError::TooShort => write!(f, "The password is too short: use at least {MIN_PASSWORD} characters."),
            AccountError::TooLong => write!(f, "The password is too long: use at most {MAX_PASSWORD} bytes."),
            AccountError::InvalidName => write!(
                f,
                "A login name has 1 to {MAX_NAME} lowercase letters, digits, hyphens and underscores, and starts with a letter."
            ),
            AccountError::ReservedName => f.write_str("That login name is the system's: choose another."),
            AccountError::NameTaken => f.write_str("Another account has that login name."),
            AccountError::InvalidFullName => {
                write!(f, "A full name has 1 to {MAX_FULL_NAME} characters, and no control characters.")
            }
            AccountError::FullNameTaken => f.write_str("Another account has that full name."),
            AccountError::TooMany => f.write_str("This computer has as many accounts as it can keep."),
            AccountError::LastAdministrator => {
                f.write_str("The computer needs an administrator who can sign in: make another account one first.")
            }
            AccountError::Disabled => f.write_str("The account is disabled. An administrator can enable it."),
            AccountError::SignedIn => f.write_str("The account is signed in now: it signs out first."),
            AccountError::SessionActive => f.write_str("Another account is signed in."),
            AccountError::NoSession => f.write_str("No one is signed in."),
            AccountError::Damaged => {
                f.write_str("The account's password cannot be read. An administrator can set a new one.")
            }
            AccountError::Busy => f.write_str("The accounts service is still busy. Try again in a moment."),
            AccountError::Unavailable => f.write_str("The accounts service could not keep the change."),
            AccountError::Invalid => f.write_str("The accounts service cannot do that now."),
        }
    }
}

message! {
    /// An account as the service tells of it: never its password, nor the
    /// password's hash.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Account {
        /// Its user id, POSIX's: never another account's, now or before.
        pub uid: u32,
        /// Its login name, which names it to the system and does not
        /// change.
        pub name: String,
        /// The name people see, which may change.
        pub full_name: String,
        pub kind: Kind,
        /// Its home directory (`/home/<name>`).
        pub home: String,
        /// A password is set: signing in asks for it.
        pub password: bool,
        /// It is disabled: it does not sign in.
        pub disabled: bool,
        /// Its password's record cannot be read ([`AccountError::Damaged`]).
        pub damaged: bool,
        /// When it was made (Unix time, s; 0: before Veda had accounts).
        pub created: u64,
        /// When it last signed in (Unix time, s; 0: never).
        pub last_sign_in: u64,
        /// Seconds until another password is taken for it (0: one is now).
        pub wait_s: u32,
    }
}

message! {
    /// An account signed in at the computer's screen.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Session {
        /// Its number, which no other session of the system's has had
        /// since it started.
        pub id: u64,
        /// The account's user id.
        pub uid: u32,
    }
}

message! {
    /// An account to make ([`accounts::Client::create`]).
    #[derive(Clone, PartialEq, Eq)]
    pub struct NewAccount {
        /// The name people see: 1 to [`MAX_FULL_NAME`] characters of any
        /// script, without control characters nor those that reorder text;
        /// white space around it is dropped, and runs of it inside made one
        /// space.
        pub full_name: String,
        /// The login name: 1 to [`MAX_NAME`] lowercase ASCII letters,
        /// digits, hyphens and underscores, starting with a letter, and not
        /// one of the system's.
        pub name: String,
        pub kind: Kind,
        /// Its password (empty: none, so anyone may sign in to it).
        pub password: String,
    }
}

impl fmt::Debug for NewAccount {
    /// The password stays out of the log.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NewAccount")
            .field("full_name", &self.full_name)
            .field("name", &self.name)
            .field("kind", &self.kind)
            .field("password", &!self.password.is_empty())
            .finish()
    }
}

union! {
    /// News of the accounts, on the channel [`accounts::Client::watch`]
    /// gives: the watcher asks again for what it shows.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum AccountEvent {
        /// An account was made, changed or removed.
        1 => AccountsChanged {},
        /// A session began or ended.
        2 => SessionChanged {},
    }
}

/// Event ordinal of [`AccountEvent`]s on a watch channel.
pub const ACCOUNT_EVENT: u32 = 1;

protocol! {
    /// The accounts and the session (see the module's comment for who may
    /// call what). The requests that hash a password are answered once it
    /// is hashed (see [`method`]).
    pub mod accounts = "accounts" {
        /// The caller's own account: the one its session's, as the
        /// application runs in it (`NotFound` for the system's programs).
        1 => fn me() -> Result<Account, AccountError>;
        /// Every account, by user id.
        2 => fn list() -> Result<Vec<Account>, AccountError>;
        /// The session, if an account is signed in.
        3 => fn session() -> Result<Option<Session>, AccountError>;
        /// The lock screen's: signs account `uid` in with its `password`
        /// (any, for an account without one), beginning its session.
        4 => fn sign_in(uid: u32, password: String) -> Result<Session, AccountError>;
        /// The lock screen's: whether `password` is the session account's,
        /// to unlock the screen it locked (`NoSession` if none is signed
        /// in).
        5 => fn unlock(password: String) -> Result<(), AccountError>;
        /// The desktop shell's: ends the session, and with it what still
        /// runs of it.
        6 => fn sign_out() -> Result<(), AccountError>;
        /// An administrator's, through Settings: makes `account`, its home
        /// with it. `authorization` is the administrator's password (empty
        /// if they have none).
        7 => fn create(authorization: String, account: NewAccount) -> Result<Account, AccountError>;
        /// An administrator's: removes account `uid` and its home. With
        /// `keep_files` the home's files move into the administrator's own,
        /// in [`REMOVED_ACCOUNTS`]: a later account of the same login name
        /// never finds them in its home.
        8 => fn remove(authorization: String, uid: u32, keep_files: bool) -> Result<(), AccountError>;
        /// Changes the full name of account `uid`: the caller's own, or as
        /// an administrator's, any.
        9 => fn set_full_name(uid: u32, full_name: String) -> Result<(), AccountError>;
        /// Sets the password of account `uid` (an empty `new` removes it).
        /// For the caller's own account `authorization` is the password set
        /// now; for another's, the administrator's own.
        10 => fn set_password(uid: u32, authorization: String, new: String) -> Result<(), AccountError>;
        /// An administrator's: makes account `uid` of `kind`. It holds from
        /// the account's next session.
        11 => fn set_kind(authorization: String, uid: u32, kind: Kind) -> Result<(), AccountError>;
        /// An administrator's: disables account `uid`, or enables it again.
        12 => fn set_disabled(authorization: String, uid: u32, disabled: bool) -> Result<(), AccountError>;
        /// A channel on which [`AccountEvent`]s arrive.
        13 => fn watch() -> Result<Channel, AccountError>;
        /// The lock screen's, once, as it starts: the password it kept
        /// before Veda had accounts (its record, `$argon2id$...`; empty if
        /// it kept none) and the count of wrong ones given (its record,
        /// `<failures> <until>`), which become the first account's. Until
        /// it is handed over, the first account does not sign in (`Invalid`),
        /// so that no password signs it in before its own is there.
        /// `Invalid` once that account has signed in or had a password set.
        14 => fn adopt(record: String, throttle: String) -> Result<(), AccountError>;
    }
}

/// The method numbers of the requests the service answers once it has
/// hashed a password, rather than as `accounts::dispatch` would, at once.
pub mod method {
    pub const SIGN_IN: u32 = 4;
    pub const UNLOCK: u32 = 5;
    pub const CREATE: u32 = 7;
    pub const REMOVE: u32 = 8;
    pub const SET_PASSWORD: u32 = 10;
    pub const SET_KIND: u32 = 11;
    pub const SET_DISABLED: u32 = 12;

    /// Whether requests of method `ordinal` hash.
    pub fn hashes(ordinal: u32) -> bool {
        matches!(ordinal, SIGN_IN | UNLOCK | CREATE | REMOVE | SET_PASSWORD | SET_KIND | SET_DISABLED)
    }
}

/// How long [`AccountsLink`] waits for an answer: hashing two passwords
/// under emulation takes seconds.
const LINK_TIMEOUT_NS: u64 = 60_000_000_000;

/// Why [`AccountsLink`] got no answer, or the answer it got.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkError {
    /// The accounts service is not running.
    NotRunning,
    /// It stopped answering.
    NotResponding,
    /// It refused.
    Accounts(AccountError),
}

impl fmt::Display for LinkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LinkError::NotRunning => f.write_str("The accounts service is not running."),
            LinkError::NotResponding => f.write_str("The accounts service is not responding."),
            LinkError::Accounts(e) => e.fmt(f),
        }
    }
}

impl From<AccountError> for LinkError {
    fn from(e: AccountError) -> LinkError {
        LinkError::Accounts(e)
    }
}

/// A request [`AccountsLink`] makes: the protocol's methods but `watch`
/// and the lock screen's.
pub enum AccountsRequest {
    Me,
    List,
    Session,
    SignOut,
    Create { authorization: String, account: NewAccount },
    Remove { authorization: String, uid: u32, keep_files: bool },
    SetFullName { uid: u32, full_name: String },
    SetPassword { uid: u32, authorization: String, new: String },
    SetKind { authorization: String, uid: u32, kind: Kind },
    SetDisabled { authorization: String, uid: u32, disabled: bool },
}

impl AccountsRequest {
    /// Wipes the passwords it carries.
    fn wipe(&mut self) {
        match self {
            AccountsRequest::Create { authorization, account } => {
                authorization.zeroize();
                account.password.zeroize();
            }
            AccountsRequest::SetPassword { authorization, new, .. } => {
                authorization.zeroize();
                new.zeroize();
            }
            AccountsRequest::Remove { authorization, .. }
            | AccountsRequest::SetKind { authorization, .. }
            | AccountsRequest::SetDisabled { authorization, .. } => authorization.zeroize(),
            AccountsRequest::Me
            | AccountsRequest::List
            | AccountsRequest::Session
            | AccountsRequest::SignOut
            | AccountsRequest::SetFullName { .. } => {}
        }
    }
}

/// What a change asked through [`AccountsLink`] was.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    SignOut,
    Create,
    Remove,
    FullName,
    Password,
    Kind,
    Disabled,
}

/// An answer from [`AccountsLink`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AccountsReply {
    Me(Result<Account, LinkError>),
    List(Result<Vec<Account>, LinkError>),
    Session(Result<Option<Session>, LinkError>),
    /// A change: what it was, which account it was of (the new one's, for
    /// [`Change::Create`]), and whether it was made.
    Changed {
        change: Change,
        uid: Option<u32>,
        result: Result<(), LinkError>,
    },
}

impl AccountsRequest {
    /// The answer to it when the service gives none.
    fn unanswered(&self, e: LinkError) -> AccountsReply {
        use AccountsRequest as R;
        let (change, uid) = match self {
            R::Me => return AccountsReply::Me(Err(e)),
            R::List => return AccountsReply::List(Err(e)),
            R::Session => return AccountsReply::Session(Err(e)),
            R::SignOut => (Change::SignOut, None),
            R::Create { .. } => (Change::Create, None),
            R::Remove { uid, .. } => (Change::Remove, Some(*uid)),
            R::SetFullName { uid, .. } => (Change::FullName, Some(*uid)),
            R::SetPassword { uid, .. } => (Change::Password, Some(*uid)),
            R::SetKind { uid, .. } => (Change::Kind, Some(*uid)),
            R::SetDisabled { uid, .. } => (Change::Disabled, Some(*uid)),
        };
        AccountsReply::Changed { change, uid, result: Err(e) }
    }
}

struct Shared {
    requests: Mutex<VecDeque<AccountsRequest>>,
    wake: Condvar,
    replies: Mutex<Vec<AccountsReply>>,
}

/// Calls the accounts service from a background thread. Requests are
/// answered in order through [`AccountsLink::take`];
/// [`AccountsLink::event_handle`] is signalled when answers are waiting
/// (return it from `App::wait_handles`). The passwords a request carries
/// are wiped from the link's memory once it is sent.
///
/// The worker connects only once the registry lists the service
/// (connecting earlier would wait for it forever) and reconnects after the
/// service restarts.
pub struct AccountsLink {
    shared: Arc<Shared>,
    event: Event,
}

impl AccountsLink {
    /// Starts the worker thread.
    pub fn start() -> Option<AccountsLink> {
        let event = Event::create().ok()?;
        let theirs = Event::from_handle(event.0.duplicate(None).ok()?);
        let shared = Arc::new(Shared {
            requests: Mutex::new(VecDeque::new()),
            wake: Condvar::new(),
            replies: Mutex::new(Vec::new()),
        });
        let s = shared.clone();
        runtime::thread::Builder::new().name("accounts-link").spawn(move || worker(s, theirs)).ok()?;
        Some(AccountsLink { shared, event })
    }

    /// Asks the service for `request`; its answer comes through
    /// [`AccountsLink::take`].
    pub fn send(&self, request: AccountsRequest) {
        self.shared.requests.lock().push_back(request);
        self.shared.wake.notify_one();
    }

    /// The answers received so far.
    pub fn take(&self) -> Vec<AccountsReply> {
        let _ = self.event.clear();
        core::mem::take(&mut *self.shared.replies.lock())
    }

    /// Signalled when answers are waiting.
    pub fn event_handle(&self) -> RawHandle {
        self.event.raw()
    }
}

/// True if the accounts service has registered.
fn registered() -> bool {
    match crate::with_registry(|r| r.list()) {
        Ok(Ok(names)) => names.iter().any(|n| n == accounts::NAME),
        _ => false,
    }
}

/// Makes `request` through `c`: its answer, or `None` if the service did
/// not give one.
fn call(c: &accounts::Client, request: &AccountsRequest) -> Option<AccountsReply> {
    use AccountsRequest as R;
    let done = |change, uid, result: Result<(), AccountError>| AccountsReply::Changed {
        change,
        uid,
        result: result.map_err(LinkError::from),
    };
    Some(match request {
        R::Me => AccountsReply::Me(c.me().ok()?.map_err(LinkError::from)),
        R::List => AccountsReply::List(c.list().ok()?.map_err(LinkError::from)),
        R::Session => AccountsReply::Session(c.session().ok()?.map_err(LinkError::from)),
        R::SignOut => done(Change::SignOut, None, c.sign_out().ok()?),
        R::Create { authorization, account } => {
            let made = c.create(authorization.clone(), account.clone()).ok()?;
            let uid = made.as_ref().ok().map(|a| a.uid);
            done(Change::Create, uid, made.map(|_| ()))
        }
        R::Remove { authorization, uid, keep_files } => {
            done(Change::Remove, Some(*uid), c.remove(authorization.clone(), *uid, *keep_files).ok()?)
        }
        R::SetFullName { uid, full_name } => {
            done(Change::FullName, Some(*uid), c.set_full_name(*uid, full_name.clone()).ok()?)
        }
        R::SetPassword { uid, authorization, new } => {
            done(Change::Password, Some(*uid), c.set_password(*uid, authorization.clone(), new.clone()).ok()?)
        }
        R::SetKind { authorization, uid, kind } => {
            done(Change::Kind, Some(*uid), c.set_kind(authorization.clone(), *uid, *kind).ok()?)
        }
        R::SetDisabled { authorization, uid, disabled } => {
            done(Change::Disabled, Some(*uid), c.set_disabled(authorization.clone(), *uid, *disabled).ok()?)
        }
    })
}

fn worker(shared: Arc<Shared>, event: Event) {
    let mut client: Option<accounts::Client> = None;
    loop {
        let mut request = {
            let mut q = shared.requests.lock();
            loop {
                if let Some(r) = q.pop_front() {
                    break r;
                }
                q = shared.wake.wait(q);
            }
        };
        if client.is_none() && registered() {
            client = crate::connect(accounts::NAME).ok().map(accounts::Client::new);
            if let Some(c) = &client {
                c.set_timeout(LINK_TIMEOUT_NS);
            }
        }
        let reply = match &client {
            None => request.unanswered(LinkError::NotRunning),
            Some(c) => match call(c, &request) {
                Some(reply) => reply,
                None => {
                    client = None;
                    request.unanswered(LinkError::NotResponding)
                }
            },
        };
        request.wipe();
        shared.replies.lock().push(reply);
        let _ = event.signal();
    }
}

#[cfg(test)]
mod tests {
    use alloc::string::ToString;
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

    fn account() -> Account {
        Account {
            uid: 1001,
            name: "alice".into(),
            full_name: "Alice Lidell".into(),
            kind: Kind::Standard,
            home: "/home/alice".into(),
            password: true,
            disabled: false,
            damaged: false,
            created: 1_700_000_000,
            last_sign_in: 0,
            wait_s: 30,
        }
    }

    #[test]
    fn accounts_say_what_they_are_on_the_wire() {
        assert_eq!(roundtrip(account()), account());
        let session = Session { id: 7, uid: 1001 };
        assert_eq!(roundtrip(session), session);
        let new =
            NewAccount { full_name: "Bob".into(), name: "bob".into(), kind: Kind::Administrator, password: "x".into() };
        assert_eq!(roundtrip(new.clone()), new);
        for event in [AccountEvent::AccountsChanged {}, AccountEvent::SessionChanged {}] {
            assert_eq!(roundtrip(event.clone()), event);
        }
        let refused: Result<Session, AccountError> = Err(AccountError::Throttled);
        assert_eq!(roundtrip(refused), refused);
    }

    #[test]
    fn a_new_accounts_password_stays_out_of_the_log() {
        let new =
            NewAccount { full_name: "Bob".into(), name: "bob".into(), kind: Kind::Standard, password: "secret".into() };
        let shown = alloc::format!("{new:?}");
        assert!(!shown.contains("secret") && shown.contains("bob"), "{shown}");
    }

    #[test]
    fn requests_that_hash_are_answered_apart() {
        for m in [method::SIGN_IN, method::UNLOCK, method::CREATE, method::REMOVE, method::SET_PASSWORD] {
            assert!(method::hashes(m));
        }
        assert!(method::hashes(method::SET_KIND) && method::hashes(method::SET_DISABLED));
        // Those that do not are the protocol's own dispatch's.
        for m in [1, 2, 3, 6, 9, 13, 14] {
            assert!(!method::hashes(m), "{m}");
        }
    }

    #[test]
    fn the_links_copies_of_passwords_are_wiped() {
        let mut r = AccountsRequest::SetPassword { uid: 1000, authorization: "old one".into(), new: "new one".into() };
        r.wipe();
        let AccountsRequest::SetPassword { authorization, new, .. } = &r else { unreachable!() };
        assert!(authorization.is_empty() && new.is_empty());
        let mut r = AccountsRequest::Create {
            authorization: "mine".into(),
            account: NewAccount {
                full_name: "B".into(),
                name: "b".into(),
                kind: Kind::Standard,
                password: "theirs".into(),
            },
        };
        r.wipe();
        let AccountsRequest::Create { authorization, account } = &r else { unreachable!() };
        assert!(authorization.is_empty() && account.password.is_empty() && account.name == "b");
    }

    #[test]
    fn unanswered_requests_say_what_they_were() {
        let r = AccountsRequest::SetKind { authorization: String::new(), uid: 1002, kind: Kind::Standard };
        assert_eq!(
            r.unanswered(LinkError::NotRunning),
            AccountsReply::Changed { change: Change::Kind, uid: Some(1002), result: Err(LinkError::NotRunning) }
        );
        assert_eq!(
            AccountsRequest::List.unanswered(LinkError::NotResponding),
            AccountsReply::List(Err(LinkError::NotResponding))
        );
    }

    #[test]
    fn refusals_say_what_to_do() {
        assert!(AccountError::TooShort.to_string().contains(&MIN_PASSWORD.to_string()));
        assert!(AccountError::TooLong.to_string().contains(&MAX_PASSWORD.to_string()));
        assert!(AccountError::InvalidName.to_string().contains(&MAX_NAME.to_string()));
        assert!(AccountError::InvalidFullName.to_string().contains(&MAX_FULL_NAME.to_string()));
        let e = LinkError::Accounts(AccountError::WrongPassword);
        assert_eq!(e.to_string(), AccountError::WrongPassword.to_string());
        // Every refusal is a sentence.
        for code in 1..=22u32 {
            let mut enc = Encoder::new();
            code.encode(&mut enc);
            let e = AccountError::decode(&mut Decoder::new(&enc.bytes, Vec::new())).unwrap();
            let s = e.to_string();
            assert!(s.ends_with('.') && s.chars().next().unwrap().is_uppercase(), "{s}");
        }
    }

    #[test]
    fn kinds_have_names_for_people() {
        assert_eq!((Kind::Administrator.label(), Kind::Standard.label()), ("Administrator", "Standard"));
    }
}
