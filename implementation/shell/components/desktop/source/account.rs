// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The account signed in, whose desktop the shell shows: its name in the
//! start menu, its desktop folder, its wallpaper and its choices (whether
//! the agent's window previews what works in the background), all in its
//! home. The shell asks the accounts service as it starts and whenever the
//! service says the accounts or the session changed (`accounts::watch`),
//! and follows: another account's desktop takes the last one's place, and
//! with no one signed in, the system's wallpaper shows behind the lock
//! screen.
//!
//! Signing out is the shell's to ask for (Sign out, in the start menu's
//! power menu): the applications are asked to close first, as for a
//! restart (`power`).

use abi::RawHandle;
use proto::accounts::{ACCOUNT_EVENT, AccountEvent, accounts};
use runtime::object::Channel;

/// How long the shell waits for the accounts service's answers.
const TIMEOUT_NS: u64 = 10_000_000_000;

/// The account signed in, as the shell shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signed {
    pub uid: u32,
    pub full_name: String,
    /// Its home directory, where its desktop, wallpaper and choices are.
    pub home: String,
}

impl Signed {
    /// Its desktop folder.
    pub fn desktop(&self) -> String {
        format!("{}/Desktop", self.home)
    }
}

/// The shell's connection to the accounts service, and its news.
#[derive(Default)]
pub struct Accounts {
    client: Option<accounts::Client>,
    news: Option<Channel>,
}

impl Accounts {
    /// Connects, if the accounts service is running, and watches it.
    pub fn connect() -> Accounts {
        let mut a = Accounts::default();
        a.reconnect();
        a
    }

    fn reconnect(&mut self) {
        if self.client.is_some() {
            return;
        }
        let Some(ch) = crate::connect_running(accounts::NAME) else { return };
        let c = accounts::Client::new(ch);
        c.set_timeout(TIMEOUT_NS);
        self.news = c.watch().ok().and_then(|r| r.ok());
        self.client = Some(c);
    }

    /// The account signed in, if one is (and the service says).
    pub fn signed_in(&mut self) -> Option<Signed> {
        self.reconnect();
        let c = self.client.as_ref()?;
        let session = match c.session() {
            Ok(Ok(s)) => s?,
            Ok(Err(_)) => return None,
            Err(_) => {
                self.forget();
                return None;
            }
        };
        let list = c.list().ok()?.ok()?;
        let a = list.into_iter().find(|a| a.uid == session.uid)?;
        Some(Signed { uid: a.uid, full_name: a.full_name, home: a.home })
    }

    /// Signs the account out: its session ends, with what still runs of it.
    pub fn sign_out(&mut self) -> Result<(), String> {
        self.reconnect();
        let c = self.client.as_ref().ok_or("the accounts service is not running")?;
        match c.sign_out() {
            Ok(Ok(())) => Ok(()),
            Ok(Err(e)) => Err(e.to_string()),
            Err(_) => {
                self.forget();
                Err("the accounts service is not responding".into())
            }
        }
    }

    /// Signalled when news comes.
    pub fn news_handle(&self) -> Option<RawHandle> {
        self.news.as_ref().map(Channel::raw)
    }

    /// Takes the news: whether anything changed (or the service went, to
    /// be asked again once it is back).
    pub fn take_news(&mut self) -> bool {
        let Some(news) = &self.news else { return false };
        let mut changed = false;
        loop {
            match news.read() {
                Ok(msg) => changed |= ipc::decode_event::<AccountEvent>(msg).is_ok_and(|(o, _)| o == ACCOUNT_EVENT),
                Err(abi::Error::ShouldWait) => return changed,
                Err(_) => {
                    self.forget();
                    return true;
                }
            }
        }
    }

    /// The service went (it restarts): connected again when next asked.
    fn forget(&mut self) {
        self.client = None;
        self.news = None;
    }

    /// Whether it is connected.
    pub fn connected(&self) -> bool {
        self.client.is_some()
    }
}
