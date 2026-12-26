// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Inter-process communication: the objects processes talk through.
//!
//! * [`channel`]: messages, with handles that move with them;
//! * [`socket`]: byte streams, with handles that go with the bytes;
//! * [`event`]: a bare signal word, for notification;
//! * [`port`]: where the signals of many objects are waited for at once.
//!
//! A handle queued in a channel or a socket keeps its object alive, so no
//! channel or socket may queue one through which it would reach itself
//! ([`would_cycle`]). They may hold one another as deep as programs like:
//! an endpoint that closes closes the handles queued for it, and so perhaps
//! the endpoints they are the last to, one after another, never one inside
//! the other ([`close_unread`]).

pub mod channel;
pub mod event;
pub mod port;
pub mod socket;

use alloc::collections::BTreeSet;
use alloc::sync::Arc;
use alloc::vec::Vec;

use crate::capability::KObject;
use crate::capability::handle::Handle;
use crate::synchronization::SpinLock;

/// The queues of a channel or a socket, one for each endpoint, as
/// [`close_unread`] sees them.
trait Queues: Send + Sync {
    /// Their place on the list of those to be emptied.
    fn place(&self) -> &Place;
    /// Takes what is queued for the endpoints that have closed, which no one
    /// can read any more, and drops it, with no lock held: the handles in it
    /// may be the last to other endpoints, or to this very channel's or
    /// socket's other one.
    fn drop_unread(&self);
}

/// A place on the list of the queues to be emptied: the queues themselves
/// make the list, so that closing an endpoint takes no memory.
struct Place(SpinLock<Listed>);

enum Listed {
    No,
    /// On the list, before these queues (`None`: the last).
    Before(Option<Arc<dyn Queues>>),
}

impl Place {
    const fn new() -> Place {
        Place(SpinLock::new(Listed::No))
    }
}

/// The queues to be emptied.
struct Unread {
    first: Option<Arc<dyn Queues>>,
    /// Whether they are being emptied: by the call of [`close_unread`] that
    /// put the first of them here.
    emptying: bool,
}

static UNREAD: SpinLock<Unread> = SpinLock::new(Unread { first: None, emptying: false });

/// Closes the handles in `queues` that were queued for an endpoint that has
/// closed, and so on for the endpoints that close with them.
///
/// An endpoint queued on another closes inside the close of that one, and
/// calls this in its turn. Were its queue emptied there and then, each
/// endpoint queued on the one before would take the kernel's stack a few
/// calls deeper, and programs queue them deeper than any stack goes. So the
/// queues of those that close while others are being emptied wait on the list,
/// and the outermost call empties them all, one after another, before it
/// returns.
fn close_unread(queues: Arc<dyn Queues>) {
    {
        let mut unread = UNREAD.lock();
        {
            let mut listed = queues.place().0.lock();
            if matches!(*listed, Listed::Before(_)) {
                // The other endpoint has just closed too: both their queues
                // are emptied when it is their turn.
                return;
            }
            *listed = Listed::Before(unread.first.take());
        }
        unread.first = Some(queues);
        if core::mem::replace(&mut unread.emptying, true) {
            return;
        }
    }
    while let Some(queues) = next_unread() {
        queues.drop_unread();
    }
}

/// Takes the first queues off the list. `None` ends the emptying.
fn next_unread() -> Option<Arc<dyn Queues>> {
    let mut unread = UNREAD.lock();
    let Some(first) = unread.first.take() else {
        unread.emptying = false;
        return None;
    };
    if let Listed::Before(next) = core::mem::replace(&mut *first.place().0.lock(), Listed::No) {
        unread.first = next;
    }
    Some(first)
}

/// How many queued handles [`would_cycle`] looks at before it gives up,
/// refusing the transfer: the safe answer.
const CYCLE_SEARCH_LIMIT: usize = 4096;

/// Whether queuing `handles` in the channel or socket whose queues are
/// `target` (a message on a channel, handles with a socket's bytes) would
/// let it reach itself through what is queued: one of the handles is an
/// endpoint of it, or of another channel or socket whose queues hold
/// (directly, or through yet others' queues) an endpoint of it. Once every
/// process had closed its handles to them, such objects would keep each
/// other alive for ever, with nothing left to read what is queued. A
/// search that would look at more than [`CYCLE_SEARCH_LIMIT`] queued
/// handles answers yes.
pub fn would_cycle(target: *const (), handles: &[Handle]) -> bool {
    let mut seen: BTreeSet<*const ()> = BTreeSet::new();
    let mut pending: Vec<KObject> = Vec::new();
    // Notes an object to search; true if it is the target.
    let mut note = |object: &KObject, pending: &mut Vec<KObject>| -> bool {
        let Some(queues) = object.queues() else { return false };
        if queues == target {
            return true;
        }
        if seen.insert(queues) {
            pending.push(object.clone());
        }
        false
    };
    for h in handles {
        if note(&h.object, &mut pending) {
            return true;
        }
    }
    let mut left = CYCLE_SEARCH_LIMIT;
    while let Some(object) = pending.pop() {
        // One more than there may be, to tell that there are more.
        for queued in object.queued(left + 1) {
            if left == 0 || note(&queued, &mut pending) {
                return true;
            }
            left -= 1;
        }
    }
    false
}
