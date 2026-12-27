// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `install`.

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
    assert_eq!(asked, Request { disk: "S4EWNX0N".into(), mode: Mode::Beside, space: 20 * GIB, first: true, token: 77 });
    // Never more or less than the disk has room for.
    assert_eq!(request(&pc, Mode::Beside, 900 * GIB, false).space, 60 * GIB);
    assert_eq!(request(&pc, Mode::Beside, 0, false).space, 8 * GIB);
    assert_eq!(request(&pc, Mode::Whole, 20 * GIB, false).space, 0);
}

/// Only a new home can be encrypted with the password that is typed.
#[test]
fn a_new_home_is_made_unless_one_is_kept() {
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
