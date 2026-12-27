// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What *Install Veda* decides without its window: the ways it offers for
//! a disk and the one it proposes, the room Veda takes beside what is
//! there, the picture of a disk, and what it says before it changes a disk
//! and after.
//!
//! The application proposes only what loses nothing. Where the one way
//! left is to erase a disk that holds something, it proposes none: the
//! person chooses that, and confirms it.

use proto::installer::{Disk, Mode, Outcome, Owner, Part, Request, Room, Stage, Table};

const MIB: u64 = 1 << 20;
const GIB: u64 = 1 << 30;

/// A size as people read it: `23.4 GB`, `512 MB` (of 1024s, as the
/// installer's own words count, and Windows' disk management).
pub fn size(bytes: u64) -> String {
    if bytes >= GIB { format!("{:.1} GB", bytes as f64 / GIB as f64) } else { format!("{} MB", bytes.div_ceil(MIB)) }
}

/// The systems `names` in a sentence: `Windows`, `Windows and Linux`,
/// `Windows, Linux and Veda`.
pub fn listed(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [most @ .., last] => format!("{} and {last}", most.join(", ")),
    }
}

/// A way Veda can go on a disk, or cannot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Way {
    pub mode: Mode,
    pub title: String,
    /// What it does, or why the disk cannot take Veda this way.
    pub detail: String,
    pub offered: bool,
}

/// The ways for `disk`, in the order they are shown: the ones that keep
/// what is there first.
pub fn ways(disk: &Disk) -> Vec<Way> {
    let others: Vec<String> = disk.systems.iter().filter(|name| name.as_str() != "Veda").cloned().collect();
    let beside = Way {
        mode: Mode::Beside,
        title: match others.as_slice() {
            [] => String::from("Install Veda in the free space"),
            others => format!("Install Veda beside {}", listed(others)),
        },
        detail: match &disk.beside {
            Some(_) => String::from("Veda takes free space of the disk. Nothing that is on it is changed."),
            None => disk.beside_why.clone(),
        },
        offered: disk.beside.is_some(),
    };
    let renew = Way {
        mode: Mode::Renew,
        title: String::from("Install Veda anew, and keep its files"),
        detail: if disk.renew {
            String::from(
                "The system of the Veda on this disk is written again. Its home, with your files, and its language \
                 models are kept.",
            )
        } else {
            disk.renew_why.clone()
        },
        offered: disk.renew,
    };
    let whole = Way {
        mode: Mode::Whole,
        title: String::from("Erase the disk and install Veda"),
        detail: if !disk.whole {
            disk.whole_why.clone()
        } else if holds_something(disk) {
            String::from("Everything on the disk is lost, for good.")
        } else {
            String::from("Veda takes the whole disk, which holds nothing.")
        },
        offered: disk.whole,
    };
    // A disk with no Veda says nothing of installing one anew.
    let mut ways = vec![beside, whole];
    if disk.renew || !disk.renew_why.is_empty() {
        ways.insert(0, renew);
    }
    ways
}

/// Whether `disk` holds anything that erasing it would lose: a part that
/// is not free, or a partition table (a damaged one, or the older kind)
/// whatever parts were made out of it. Only a disk known to be empty holds
/// nothing.
pub fn holds_something(disk: &Disk) -> bool {
    matches!(disk.table, Table::Faulty | Table::Mbr) || disk.parts.iter().any(|part| part.owner != Owner::Free)
}

/// The way proposed for `disk`: one that loses nothing. Over a Veda that
/// is there, before a second one beside it; the whole disk only if it
/// holds nothing.
pub fn proposed(disk: &Disk) -> Option<Mode> {
    if disk.renew {
        Some(Mode::Renew)
    } else if disk.beside.is_some() {
        Some(Mode::Beside)
    } else if disk.whole && !holds_something(disk) {
        Some(Mode::Whole)
    } else {
        None
    }
}

/// The disk proposed among `disks`: the first that Veda can go on without
/// losing anything, else the only one there is.
pub fn proposed_disk(disks: &[Disk]) -> Option<usize> {
    disks.iter().position(|disk| proposed(disk).is_some()).or((disks.len() == 1).then_some(0))
}

/// The room Veda takes of `room` where the person moved the slider to
/// `fraction` of its length (0 to 1): whole gigabytes between the least
/// and the most, and at its ends exactly those.
pub fn space_at(room: &Room, fraction: f32) -> u64 {
    let (least, most) = (room.least, room.most.max(room.least));
    if fraction >= 1.0 || fraction.is_nan() {
        return most;
    }
    if fraction <= 0.0 {
        return least;
    }
    let wanted = least + ((most - least) as f64 * f64::from(fraction)) as u64;
    (wanted / GIB * GIB).clamp(least, most)
}

/// Where the slider stands for `space` of `room` (0 to 1).
pub fn fraction_of(room: &Room, space: u64) -> f32 {
    let span = room.most.saturating_sub(room.least);
    if span == 0 {
        return 1.0;
    }
    (space.clamp(room.least, room.most) - room.least) as f32 / span as f32
}

/// The room proposed: all of the free space, which nothing else uses.
pub fn proposed_space(room: &Room) -> u64 {
    room.most.max(room.least)
}

/// What is asked of the installer for `disk`.
pub fn request(disk: &Disk, mode: Mode, space: u64, first: bool) -> Request {
    let space = match (mode, &disk.beside) {
        (Mode::Beside, Some(room)) => space.clamp(room.least, room.most.max(room.least)),
        _ => 0,
    };
    Request { disk: disk.id.clone(), mode, space, first, token: disk.token }
}

/// Whether Veda gets a new home this way, which can be encrypted: one that
/// is kept stays as it is.
pub fn makes_home(mode: Mode) -> bool {
    mode != Mode::Renew
}

/// A stretch of a disk's picture: from `start`, `width` wide, both as
/// parts of the whole picture (0 to 1).
#[derive(Debug, Clone, PartialEq)]
pub struct Stretch {
    pub start: f32,
    pub width: f32,
    pub owner: Owner,
    pub new: bool,
}

/// The least a part takes of a disk's picture, so that the small ones
/// (the EFI system partition of a hundred megabytes on a disk of a
/// terabyte) can be seen.
pub const LEAST_STRETCH: f32 = 0.012;

/// The picture of a disk that holds `parts`: a stretch for each, in the
/// order they lie, together the whole of it.
pub fn picture(parts: &[Part]) -> Vec<Stretch> {
    let total: u64 = parts.iter().map(|part| part.size).sum();
    if total == 0 {
        return Vec::new();
    }
    let widths: Vec<f32> =
        parts.iter().map(|part| ((part.size as f64 / total as f64) as f32).max(LEAST_STRETCH)).collect();
    let sum: f32 = widths.iter().sum();
    let mut start = 0.0;
    parts
        .iter()
        .zip(widths)
        .map(|(part, width)| {
            let stretch = Stretch { start, width: width / sum, owner: part.owner, new: part.new };
            start += width / sum;
            stretch
        })
        .collect()
}

/// A line under a disk's picture: whose parts, what they are, and how
/// much of the disk they take together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Legend {
    pub owner: Owner,
    pub label: String,
    pub size: u64,
    pub new: bool,
}

/// What `parts` are, each kind once, in the order they first lie.
pub fn legend(parts: &[Part]) -> Vec<Legend> {
    let mut lines: Vec<Legend> = Vec::new();
    for part in parts {
        match lines.iter_mut().find(|line| line.owner == part.owner && line.label == part.label && line.new == part.new)
        {
            Some(line) => line.size += part.size,
            None => lines.push(Legend { owner: part.owner, label: part.label.clone(), size: part.size, new: part.new }),
        }
    }
    lines
}

/// What the person is asked before a disk is changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Confirmation {
    pub title: String,
    pub text: String,
    /// The button that goes on.
    pub action: &'static str,
    /// Whether it loses what the disk holds: asked for more than a click.
    pub erases: bool,
}

/// How `disk` is named to the person: what it says it is, and its size.
pub fn disk_name(disk: &Disk) -> String {
    if disk.model.is_empty() {
        format!("Disk of {}", size(disk.size))
    } else {
        format!("{} ({})", disk.model, size(disk.size))
    }
}

/// The question for installing on `disk` the way `mode`, with `space` for
/// Veda beside what is there.
pub fn confirmation(disk: &Disk, mode: Mode, space: u64) -> Confirmation {
    let name = disk_name(disk);
    match mode {
        Mode::Beside => Confirmation {
            title: String::from("Install Veda?"),
            text: format!(
                "Veda takes {} of the free space on {name}. Nothing that is on the disk is changed.",
                size(space)
            ),
            action: "Install",
            erases: false,
        },
        Mode::Renew => Confirmation {
            title: String::from("Install Veda anew?"),
            text: format!(
                "The system of the Veda on {name} is written again. Its home, with your files, and its language \
                 models are kept."
            ),
            action: "Install",
            erases: false,
        },
        Mode::Whole if holds_something(disk) => Confirmation {
            title: String::from("Erase the disk?"),
            text: match disk.systems.as_slice() {
                [] => format!("Everything on {name} is lost, for good."),
                systems => {
                    format!("Everything on {name} is lost, for good: {}, and every file there.", listed(systems))
                }
            },
            action: "Erase and install",
            erases: true,
        },
        Mode::Whole => Confirmation {
            title: String::from("Install Veda?"),
            text: format!("Veda takes the whole of {name}, which holds nothing."),
            action: "Install",
            erases: false,
        },
    }
}

/// What an installation is doing at `stage`, for the person who waits.
pub fn stage_text(stage: Stage) -> &'static str {
    match stage {
        Stage::Idle => "",
        Stage::Preparing => "Looking at the disk once more. Nothing is changed yet.",
        Stage::Copying => "Writing Veda to the disk.",
        Stage::Checking => "Reading back what was written.",
        Stage::Finishing => "Finishing: do not switch the computer off.",
        Stage::Done => "Veda is installed.",
        Stage::Failed => "Veda was not installed.",
    }
}

/// How much of an installation is done, 0 to 1: its stages one after
/// another, the writing the longest.
pub fn done_fraction(stage: Stage, done: u64, total: u64) -> f32 {
    let part = if total == 0 { 0.0 } else { (done.min(total) as f64 / total as f64) as f32 };
    match stage {
        Stage::Idle | Stage::Failed => 0.0,
        Stage::Preparing => 0.02,
        Stage::Copying => 0.02 + 0.58 * part,
        Stage::Checking => 0.60 + 0.35 * part,
        Stage::Finishing => 0.96,
        Stage::Done => 1.0,
    }
}

/// What the person is told once Veda is installed, a paragraph each.
pub fn finished(outcome: &Outcome) -> Vec<String> {
    let mut lines = Vec::new();
    lines.push(match (outcome.systems.as_slice(), outcome.first) {
        ([], _) => String::from("When the computer starts again, it starts Veda."),
        (systems, true) => format!(
            "When the computer starts, it starts Veda, after a menu in which you can choose {} instead.",
            listed(systems)
        ),
        (systems, false) => format!(
            "The computer goes on starting {} as before. Veda is among the systems its own start-up menu offers \
             (often F12, F9 or Esc as it starts).",
            listed(systems)
        ),
    });
    if outcome.encrypted {
        lines.push(String::from(
            "Veda asks for the password of your files each time it starts. If you forget it, they are lost.",
        ));
    }
    lines.push(String::from(
        "Leave the USB stick in for this restart: Veda's loader on it tells the computer of the Veda on the disk, \
         and starts it. Take the stick out once Veda has started.",
    ));
    if outcome.grub {
        lines.push(String::from(
            "To have Veda in the menu of your Linux as well, run this there, once: \
             sudo sh /boot/efi/EFI/veda/add-to-grub.sh",
        ));
    }
    lines
}

#[cfg(test)]
#[path = "../../../../verification/unit/applications/install/tests.rs"]
mod tests;
