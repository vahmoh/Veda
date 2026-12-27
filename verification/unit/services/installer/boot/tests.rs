// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `installer::boot`.

use super::*;

fn guid(text: &str) -> Guid {
    Guid::parse(text).unwrap()
}

#[test]
fn the_boot_configuration_names_the_partitions() {
    let home = guid("4606ea6e-27fc-401e-88d6-7cd5b30cce85");
    let models = guid("7ce58c75-2b09-4d19-bc29-9898e54b5137");
    assert_eq!(
        boot_config(&Carried::default(), &home, None),
        "# Veda boot configuration (read by the UEFI loader)\n\
         cmdline=home=4606ea6e-27fc-401e-88d6-7cd5b30cce85\n"
    );
    let carried = Carried::parse(
        ["installer", "install.resolution=1920x1080", "install.words=tz=+01:00,,log=debug,two words"].into_iter(),
    );
    assert_eq!(carried.resolution, Some((1920, 1080)));
    assert_eq!(
        boot_config(&carried, &home, Some(&models)),
        "# Veda boot configuration (read by the UEFI loader)\n\
         resolution=1920x1080\n\
         cmdline=home=4606ea6e-27fc-401e-88d6-7cd5b30cce85 models.disk=7ce58c75-2b09-4d19-bc29-9898e54b5137 \
         tz=+01:00 log=debug\n"
    );
    // What cannot be read is left out, not guessed.
    assert_eq!(Carried::parse(["install.resolution=wide", "install.words="].into_iter()), Carried::default());
}

#[test]
fn the_command_line_fits_the_loader() {
    // The loader takes 256 bytes (bootinfo::CMDLINE_MAX): the two GUIDs
    // leave room for more than a hundred of other words.
    let g = guid("4606ea6e-27fc-401e-88d6-7cd5b30cce85");
    let text = boot_config(&Carried::default(), &g, Some(&g));
    let line = text.lines().find_map(|l| l.strip_prefix("cmdline=")).unwrap();
    assert!(line.len() < 100, "{}", line.len());
}

#[test]
fn the_loader_configuration_says_where_the_system_is() {
    let system = guid("ef57b965-1e27-455e-9068-216b2553ef67");
    let text = loader_config(&system, true, 0x9F3A_61C2_D4E8_B570);
    let value = |key: &str| {
        text.lines().filter(|l| !l.starts_with('#')).find_map(|l| l.strip_prefix(key)?.strip_prefix('=')).unwrap()
    };
    assert_eq!(value("system"), "ef57b965-1e27-455e-9068-216b2553ef67");
    assert_eq!(value("order"), "first");
    assert_eq!(value("menu"), "5");
    assert_eq!(value("installation"), "9f3a61c2d4e8b570");
    assert!(loader_config(&system, false, 1).contains("\norder=last\n"));

    // The loader reads what is written here.
    let read = bootorder::Installed::parse(&text).unwrap();
    assert_eq!(read.system.0, system.0);
    assert!(read.first);
    assert_eq!((read.menu, read.installation), (MENU_SECONDS, 0x9F3A_61C2_D4E8_B570));
    let read = bootorder::Installed::parse(&loader_config(&system, false, 7)).unwrap();
    assert_eq!((read.first, read.installation), (false, 7));
}

#[test]
fn grub_is_told_the_partition_and_the_loader() {
    assert_eq!(grub_uuid(0x1A2B_00CD), "1A2B-00CD");
    let entry = grub_entry(&Names::AMD64, 0xCAFE_F00D);
    assert!(entry.starts_with("menuentry 'Veda' "));
    assert!(entry.contains("\tsearch --no-floppy --fs-uuid --set=root CAFE-F00D\n"));
    assert!(entry.contains("\tchainloader /EFI/veda/vedax64.efi\n"));
    assert!(entry.ends_with("}\n"));
    assert!(grub_entry(&Names::ARM64, 1).contains("\tchainloader /EFI/veda/vedaaa64.efi\n"));
    // Every file is in Veda's directory, but the path firmware falls
    // back to.
    for path in [Names::AMD64.loader, Names::ARM64.loader, LOADER_CONFIG, GRUB_ENTRY, GRUB_SCRIPT, README_PATH] {
        assert!(path.starts_with("EFI/veda/"), "{path}");
    }
}

/// The script, run by the host's `sh` on directories of the test's
/// own: it writes GRUB's menu script, which prints the entry as it is
/// on the EFI system partition, and takes it out again.
#[test]
fn the_script_adds_the_entry_and_takes_it_out() {
    use std::process::Command;
    let root = std::env::temp_dir().join(format!("veda-grub-script-{}", std::process::id()));
    let (esp, scripts) = (root.join("EFI/veda"), root.join("etc/grub.d"));
    std::fs::create_dir_all(&esp).unwrap();
    std::fs::create_dir_all(&scripts).unwrap();
    let entry = grub_entry(&Names::AMD64, 0xCAFE_F00D);
    std::fs::write(esp.join("grub.cfg"), &entry).unwrap();
    std::fs::write(esp.join("add-to-grub.sh"), grub_script()).unwrap();
    let run = |args: &[&str]| {
        Command::new("sh")
            .arg(esp.join("add-to-grub.sh"))
            .args(args)
            .env("VEDA_GRUB_SCRIPTS", &scripts)
            .output()
            .expect("the host has sh")
    };

    let added = run(&[]);
    assert!(added.status.success(), "{}", String::from_utf8_lossy(&added.stderr));
    let target = scripts.join("25_veda");
    // GRUB runs every script of the directory and takes what it prints.
    let printed = Command::new("sh").arg(&target).output().unwrap();
    assert!(printed.status.success());
    assert_eq!(String::from_utf8_lossy(&printed.stdout), entry);
    // Adding again changes nothing; removing takes the script away.
    assert!(run(&[]).status.success());
    assert_eq!(String::from_utf8_lossy(&Command::new("sh").arg(&target).output().unwrap().stdout), entry);
    assert!(run(&["remove"]).status.success());
    assert!(!target.exists());

    // Without the entry beside it, or without GRUB's directory, it says
    // so and writes nothing.
    std::fs::remove_file(esp.join("grub.cfg")).unwrap();
    let missing = run(&[]);
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("grub.cfg is missing"));
    assert!(!target.exists());
    std::fs::remove_dir_all(&scripts).unwrap();
    assert!(!run(&[]).status.success());
    std::fs::remove_dir_all(&root).unwrap();
}
