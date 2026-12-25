// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! A change of the password that opens everyone's files as the computer
//! starts, if they are encrypted (`vfs::change_password`).
//!
//! To work out a password takes long and much memory, on purpose. So a
//! thread makes the new lock for the home's key (`filesystem::password`),
//! and everyone is served meanwhile. Then the home gets that lock, and two
//! saves put it in both of its superblocks (`Volume::set_lock`). Only then
//! is the change done, and the password before opens nothing any more.
//!
//! Whoever asked for it hears of that on a channel. If they are gone by
//! then, it goes on to its end all the same.

use alloc::string::String;

use abi::signals;
use encryption::{Lock, RANDOM};
use proto::fs::{PasswordError, password_event};
use runtime::object::{Channel, Thread};
use runtime::println;
use runtime::thread::{Builder, JoinHandle};
use zeroize::Zeroizing;

use filesystem::password;
use filesystem::volume::Volume;

use crate::memory_left;

/// A change under way.
pub struct Change {
    /// Where whoever asked for it hears what came of it, and the account
    /// they are signed in as.
    asker: Channel,
    uid: u32,
    stage: Stage,
}

enum Stage {
    /// The thread that makes the new lock.
    Making(JoinHandle<Result<Lock, PasswordError>>),
    /// The save that has to be on the disk: the home has the lock.
    Saving((u64, u64)),
}

impl Change {
    /// Begins to change the password of a home, for the account `uid`: also
    /// the channel on which it hears of the end.
    pub fn begin(
        home: &Volume,
        uid: u32,
        current: Zeroizing<String>,
        new: Zeroizing<String>,
    ) -> Result<(Change, Channel), PasswordError> {
        let lock = *home.home().lock().ok_or(PasswordError::NotEncrypted)?;
        if home.is_read_only() || home.is_failing() {
            return Err(PasswordError::NotWritable);
        }
        // Memory is found missing only as it is used, and then a program is
        // ended for it.
        if memory_left() < lock.memory() {
            return Err(PasswordError::NoMemory);
        }
        let mut random = [0; RANDOM];
        runtime::object::try_random_bytes(&mut random).map_err(|_| PasswordError::Failed)?;
        let (asker, theirs) = Channel::create().map_err(|_| PasswordError::NoMemory)?;
        let work = move || password::change(&lock, &current, &new, &random);
        let thread = Builder::new().name("password").spawn(work).map_err(|_| PasswordError::NoMemory)?;
        Ok((Change { asker, uid, stage: Stage::Making(thread) }, theirs))
    }

    /// The thread whose end is to be waited for, if one is at work.
    pub fn thread(&self) -> Option<&Thread> {
        match &self.stage {
            Stage::Making(thread) => Some(thread.thread()),
            Stage::Saving(_) => None,
        }
    }

    /// Goes on as far as it can; `None` if that was to its end.
    pub fn go_on(mut self, home: &mut Volume) -> Option<Change> {
        let save = match self.stage {
            Stage::Making(ref thread) if thread.thread().wait(signals::TERMINATED, 0).is_err() => return Some(self),
            Stage::Making(thread) => match thread.join().unwrap_or(Err(PasswordError::Failed)) {
                Ok(lock) => home.set_lock(lock),
                Err(error) => {
                    end(&self.asker, self.uid, Err(error));
                    return None;
                }
            },
            Stage::Saving(save) => save,
        };
        match home.outcome(save) {
            Some(outcome) => {
                end(&self.asker, self.uid, outcome.map_err(|_| PasswordError::NotSaved));
                None
            }
            None => {
                self.stage = Stage::Saving(save);
                Some(self)
            }
        }
    }
}

/// Tells whoever asked for a change what came of it, and the log.
fn end(asker: &Channel, uid: u32, outcome: Result<(), PasswordError>) {
    match outcome {
        Ok(()) => println!("the password of the encrypted files was changed by user {}", uid),
        Err(error) => println!("user {} did not change the password of the encrypted files: {}", uid, error),
    }
    // (They may be gone.)
    let _ = ipc::send_event(asker, password_event::DONE, outcome);
}
