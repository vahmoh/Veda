// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What *Install Veda* decides without its window: the ways it offers for
//! a disk and the one it proposes, the room Veda takes beside what is
//! there, the picture of a disk, what a password for the files lacks, and
//! what it says before it changes a disk and after.
//!
//! The application proposes only what loses nothing. Where the one way
//! left is to erase a disk that holds something, it proposes none: the
//! person chooses that, and confirms it.

use encryption::password;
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

/// What is still to do before a password is taken.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hint {
    pub text: String,
    /// Whether it is a mistake, and not only unfinished.
    pub is_mistake: bool,
}

/// What `password`, typed a second time as `again`, still lacks to be the
/// one the files are encrypted with.
pub fn password_hint(password: &str, again: &str) -> Option<Hint> {
    let hint = |text: &str, is_mistake| Some(Hint { text: text.into(), is_mistake });
    if password.is_empty() {
        return hint("Type a password.", false);
    }
    if let Err(unfit) = password::check(password) {
        return hint(&unfit.to_string(), unfit != password::Unfit::TooShort);
    }
    match password.strip_prefix(again) {
        Some("") => None,
        Some(_) => hint("Type the same password again.", false),
        None => hint("The two passwords are not the same.", true),
    }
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
mod tests {
    use proto::installer::Table;

    use super::*;

    fn part(owner: Owner, label: &str, size: u64, new: bool) -> Part {
        Part { owner, label: label.into(), name: String::new(), start: 0, size, new }
    }

    /// A PC as it comes: Windows on the whole disk but `free` at its end.
    fn windows_pc(free: u64) -> Disk {
        let mut parts = vec![
            part(Owner::Firmware, "EFI system partition", 100 * MIB, false),
            part(Owner::Windows, "Windows", 200 * GIB, false),
            part(Owner::Windows, "Windows recovery", 600 * MIB, false),
        ];
        if free > 0 {
            parts.push(part(Owner::Free, "Free space", free, false));
        }
        let size = parts.iter().map(|p| p.size).sum();
        Disk {
            id: "S4EWNX0N".into(),
            model: "Samsung SSD 980".into(),
            size,
            table: Table::Gpt,
            parts,
            systems: vec!["Windows".into()],
            bitlocker: false,
            beside: (free >= 8 * GIB).then_some(Room { least: 8 * GIB, most: free }),
            beside_why: if free >= 8 * GIB {
                String::new()
            } else {
                "The disk has no free space of the 8.0 GB Veda needs. Shrink a partition in Windows first.".into()
            },
            whole: true,
            whole_why: String::new(),
            renew: false,
            renew_why: String::new(),
            token: 77,
        }
    }

    fn empty_disk() -> Disk {
        Disk {
            id: "QM00001".into(),
            model: String::new(),
            size: 64 * GIB,
            table: Table::None,
            parts: vec![part(Owner::Free, "Free space", 64 * GIB, false)],
            systems: Vec::new(),
            bitlocker: false,
            beside: None,
            beside_why: "The disk is not divided into partitions.".into(),
            whole: true,
            whole_why: String::new(),
            renew: false,
            renew_why: String::new(),
            token: 5,
        }
    }

    #[test]
    fn sizes_and_systems_read_as_people_say_them() {
        assert_eq!(size(0), "0 MB");
        assert_eq!(size(1), "1 MB");
        assert_eq!(size(600 * MIB), "600 MB");
        assert_eq!(size(GIB), "1.0 GB");
        assert_eq!(size(238 * GIB + 512 * MIB), "238.5 GB");
        let names = |names: &[&str]| listed(&names.iter().map(|n| n.to_string()).collect::<Vec<_>>());
        assert_eq!(names(&[]), "");
        assert_eq!(names(&["Windows"]), "Windows");
        assert_eq!(names(&["Windows", "Linux"]), "Windows and Linux");
        assert_eq!(names(&["Windows", "Linux", "Veda"]), "Windows, Linux and Veda");
    }

    #[test]
    fn only_what_loses_nothing_is_proposed() {
        // Free space beside Windows: there.
        let pc = windows_pc(60 * GIB);
        assert_eq!(proposed(&pc), Some(Mode::Beside));
        let offered = ways(&pc);
        assert_eq!(offered.iter().map(|w| w.mode).collect::<Vec<_>>(), [Mode::Beside, Mode::Whole]);
        assert_eq!(offered[0].title, "Install Veda beside Windows");
        assert!(offered.iter().all(|w| w.offered));
        assert!(offered[1].detail.contains("lost"));

        // No free space: erasing Windows is never proposed, and the way
        // that cannot be taken says why.
        let full = windows_pc(0);
        assert_eq!(proposed(&full), None);
        let offered = ways(&full);
        assert!(!offered[0].offered);
        assert!(offered[0].detail.contains("Shrink a partition in Windows"));
        assert!(offered[1].offered);

        // A disk that holds nothing: the whole of it.
        let empty = empty_disk();
        assert_eq!(proposed(&empty), Some(Mode::Whole));
        assert!(ways(&empty)[1].detail.contains("holds nothing"));
        assert_eq!(ways(&empty)[0].title, "Install Veda in the free space");

        // A Veda that is there: anew, with its files, before a second one.
        let mut veda = windows_pc(60 * GIB);
        veda.systems.push("Veda".into());
        veda.renew = true;
        assert_eq!(proposed(&veda), Some(Mode::Renew));
        let offered = ways(&veda);
        assert_eq!(offered.iter().map(|w| w.mode).collect::<Vec<_>>(), [Mode::Renew, Mode::Beside, Mode::Whole]);
        assert_eq!(offered[1].title, "Install Veda beside Windows");
        // One that is damaged says why it cannot be installed anew.
        veda.renew = false;
        veda.renew_why = "The Veda on this disk has no home partition.".into();
        assert_eq!(proposed(&veda), Some(Mode::Beside));
        assert_eq!(ways(&veda)[0].detail, "The Veda on this disk has no home partition.");
        assert!(!ways(&veda)[0].offered);

        // Among several disks, the first that loses nothing; a lone disk
        // is shown whatever it offers.
        assert_eq!(proposed_disk(&[full.clone(), empty.clone(), pc.clone()]), Some(1));
        assert_eq!(proposed_disk(std::slice::from_ref(&full)), Some(0));
        assert_eq!(proposed_disk(&[full.clone(), full.clone()]), None);
        assert_eq!(proposed_disk(&[]), None);
    }

    #[test]
    fn the_room_for_veda_is_between_the_least_and_the_most() {
        let room = Room { least: 8 * GIB, most: 60 * GIB + 300 * MIB };
        assert_eq!(proposed_space(&room), room.most);
        assert_eq!(space_at(&room, 0.0), room.least);
        assert_eq!(space_at(&room, -1.0), room.least);
        assert_eq!(space_at(&room, 1.0), room.most);
        assert_eq!(space_at(&room, 7.0), room.most);
        assert_eq!(space_at(&room, f32::NAN), room.most);
        // Whole gigabytes in between.
        for step in 1..100 {
            let space = space_at(&room, step as f32 / 100.0);
            assert!((room.least..=room.most).contains(&space));
            assert_eq!(space % GIB, 0, "{step}");
            assert!((fraction_of(&room, space) - step as f32 / 100.0).abs() < 0.03, "{step}");
        }
        assert_eq!(fraction_of(&room, room.most), 1.0);
        assert_eq!(fraction_of(&room, 0), 0.0);
        // Free space that is just enough.
        let tight = Room { least: 8 * GIB, most: 8 * GIB };
        assert_eq!((space_at(&tight, 0.5), fraction_of(&tight, 8 * GIB)), (8 * GIB, 1.0));
        // A room the wrong way round is no reason to ask for less than is
        // needed.
        let odd = Room { least: 8 * GIB, most: GIB };
        assert_eq!((space_at(&odd, 0.5), proposed_space(&odd)), (8 * GIB, 8 * GIB));
    }

    #[test]
    fn a_request_names_the_disk_as_it_was_shown() {
        let pc = windows_pc(60 * GIB);
        let asked = request(&pc, Mode::Beside, 20 * GIB, true);
        assert_eq!(
            asked,
            Request { disk: "S4EWNX0N".into(), mode: Mode::Beside, space: 20 * GIB, first: true, token: 77 }
        );
        // Never more or less than the disk has room for.
        assert_eq!(request(&pc, Mode::Beside, 900 * GIB, false).space, 60 * GIB);
        assert_eq!(request(&pc, Mode::Beside, 0, false).space, 8 * GIB);
        assert_eq!(request(&pc, Mode::Whole, 20 * GIB, false).space, 0);
    }

    #[test]
    fn a_password_is_taken_once_it_is_typed_twice() {
        let hint = |password, again| password_hint(password, again).map(|hint| (hint.text, hint.is_mistake));
        let unfinished = |text: &str| Some((text.to_string(), false));
        let mistake = |text: &str| Some((text.to_string(), true));
        assert_eq!(hint("", ""), unfinished("Type a password."));
        assert_eq!(hint("", "anything"), unfinished("Type a password."));
        assert_eq!(hint("seven c", ""), unfinished("Type at least 8 characters."));
        assert_eq!(hint("seven c", "seven c"), unfinished("Type at least 8 characters."));
        assert_eq!(hint("eight ch", ""), unfinished("Type the same password again."));
        assert_eq!(hint("eight ch", "eight c"), unfinished("Type the same password again."));
        assert_eq!(hint("eight ch", "eight ch"), None);
        for again in ["eight cH", "eight ch ", "x"] {
            assert_eq!(hint("eight ch", again), mistake("The two passwords are not the same."), "{again}");
        }
        assert!(hint("passwörter", "passwörter").is_some_and(|(_, is_mistake)| is_mistake));
        // Whatever it takes the installer takes too, and nothing else.
        let long = "a".repeat(password::MOST);
        assert_eq!(hint(&long, &long), None);
        let longer = "a".repeat(password::MOST + 1);
        assert_eq!(hint(&longer, &longer), mistake("Type at most 128 characters."));

        assert!(makes_home(Mode::Beside) && makes_home(Mode::Whole) && !makes_home(Mode::Renew));
    }

    #[test]
    fn a_disks_picture_shows_its_small_parts_too() {
        let pc = windows_pc(60 * GIB);
        let drawn = picture(&pc.parts);
        assert_eq!(drawn.len(), 4);
        // The whole picture, without gaps.
        assert_eq!(drawn[0].start, 0.0);
        for pair in drawn.windows(2) {
            assert!((pair[0].start + pair[0].width - pair[1].start).abs() < 1e-5);
        }
        let end = drawn[3].start + drawn[3].width;
        assert!((end - 1.0).abs() < 1e-4, "{end}");
        // 100 MB of 260 GB can still be seen.
        assert!(drawn[0].width > 0.01, "{}", drawn[0].width);
        assert!(drawn[1].width > 0.7);
        assert_eq!(drawn[3].owner, Owner::Free);
        assert!(picture(&[]).is_empty());
        assert!(picture(&[part(Owner::Free, "Free space", 0, false)]).is_empty());

        // What it shows, each kind once.
        let mut after = pc.parts.clone();
        after.pop();
        after.push(part(Owner::Veda, "Veda", 2 * GIB, true));
        after.push(part(Owner::Veda, "Veda's home", 50 * GIB, true));
        after.push(part(Owner::Veda, "Veda's language models", 8 * GIB, true));
        let lines = legend(&after);
        let labels: Vec<&str> = lines.iter().map(|l| l.label.as_str()).collect();
        assert_eq!(
            labels,
            ["EFI system partition", "Windows", "Windows recovery", "Veda", "Veda's home", "Veda's language models"]
        );
        assert!(lines[3].new && !lines[1].new);
        let two = legend(&[part(Owner::Linux, "Linux", GIB, false), part(Owner::Linux, "Linux", 3 * GIB, false)]);
        assert_eq!(two, [Legend { owner: Owner::Linux, label: "Linux".into(), size: 4 * GIB, new: false }]);
    }

    #[test]
    fn erasing_what_a_disk_holds_is_asked_for_in_so_many_words() {
        let pc = windows_pc(60 * GIB);
        let beside = confirmation(&pc, Mode::Beside, 20 * GIB);
        assert!(!beside.erases);
        assert_eq!(beside.action, "Install");
        assert!(beside.text.contains("20.0 GB") && beside.text.contains("Samsung SSD 980"), "{}", beside.text);
        assert!(beside.text.contains("Nothing that is on the disk is changed"));

        let whole = confirmation(&pc, Mode::Whole, 0);
        assert!(whole.erases);
        assert_eq!((whole.title.as_str(), whole.action), ("Erase the disk?", "Erase and install"));
        assert!(whole.text.contains("lost, for good: Windows"), "{}", whole.text);

        // A disk that holds data of no system Veda knows is erased no less.
        let mut data = pc.clone();
        data.systems.clear();
        assert!(confirmation(&data, Mode::Whole, 0).erases);
        // One that holds nothing is not.
        let empty = confirmation(&empty_disk(), Mode::Whole, 0);
        assert!(!empty.erases);
        assert!(empty.text.contains("Disk of 64.0 GB"), "{}", empty.text);

        let anew = confirmation(&pc, Mode::Renew, 0);
        assert!(!anew.erases && anew.text.contains("are kept"));
    }

    #[test]
    fn an_installation_tells_how_far_it_is_and_what_comes_next() {
        let stages = [Stage::Preparing, Stage::Copying, Stage::Checking, Stage::Finishing, Stage::Done];
        let mut last = 0.0;
        for stage in stages {
            assert!(!stage_text(stage).is_empty());
            for done in [0, 50, 100] {
                let now = done_fraction(stage, done, 100);
                assert!(now >= last && now <= 1.0, "{stage:?} {done}: {now} after {last}");
                last = now;
            }
        }
        assert_eq!(last, 1.0);
        assert_eq!(done_fraction(Stage::Copying, 5, 0), 0.02);
        assert_eq!(done_fraction(Stage::Copying, 500, 100), done_fraction(Stage::Copying, 100, 100));
        assert!(stage_text(Stage::Finishing).contains("do not switch the computer off"));

        let alone = Outcome { systems: Vec::new(), first: true, grub: false, home: GIB, models: 0, encrypted: false };
        let told = finished(&alone);
        assert_eq!(told.len(), 2);
        assert_eq!(told[0], "When the computer starts again, it starts Veda.");
        assert!(told[1].contains("Leave the USB stick in"));
        let told = finished(&Outcome { encrypted: true, ..alone });
        assert!(told[1].contains("asks for the password of your files each time it starts"));
        assert_eq!(told.len(), 3);

        let beside = Outcome {
            systems: vec!["Windows".into(), "Linux".into()],
            first: true,
            grub: true,
            home: 1,
            models: 1,
            encrypted: false,
        };
        let told = finished(&beside);
        assert!(told[0].contains("choose Windows and Linux instead"), "{}", told[0]);
        assert!(told[2].contains("sudo sh /boot/efi/EFI/veda/add-to-grub.sh"));

        let last_of_all = Outcome { first: false, grub: false, ..beside };
        let told = finished(&last_of_all);
        assert!(told[0].contains("goes on starting Windows and Linux as before"), "{}", told[0]);
        assert_eq!(told.len(), 2);
    }
}
