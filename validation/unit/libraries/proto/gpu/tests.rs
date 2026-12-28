// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `proto::gpu`.

use super::*;

/// What the driver VM's renderer gives: the fence word in the first
/// page, then a MiB of commands, then the shared area.
fn renderer(shared: u64) -> Areas {
    let commands = 1 << 20;
    Areas {
        command_offset: PAGE,
        command_size: commands,
        shared_offset: PAGE + commands,
        shared_size: shared,
        fence_offset: 0,
    }
}

#[test]
fn the_renderers_layout_is_accepted() {
    let asked = 16 * 1024 * 1024 + 16 * 1024;
    let l = renderer(asked).layout(asked).unwrap();
    assert_eq!(l.fence, 0);
    assert_eq!(l.command, 4096..4096 + (1 << 20));
    assert_eq!(l.shared, 4096 + (1 << 20)..4096 + (1 << 20) + asked as usize);
    assert_eq!(l.size, l.shared.end);
    // Less than the least is rounded up to it.
    assert!(renderer(MIN_SHARED_BYTES).layout(4096).is_some());
}

#[test]
fn areas_outside_the_memory_or_wrapping_are_refused() {
    let asked = 1 << 20;
    // An offset whose end wraps around (the old client mapped a few
    // bytes and wrote its commands far outside them).
    let wrap = Areas { command_offset: u64::MAX - 7, ..renderer(asked) };
    assert_eq!(wrap.layout(asked), None);
    let wrap = Areas { shared_offset: u64::MAX - 15, shared_size: 32, ..renderer(asked) };
    assert_eq!(wrap.layout(asked), None);
    let wrap = Areas { fence_offset: u64::MAX - 7, ..renderer(asked) };
    assert_eq!(wrap.layout(asked), None);
    // An area far beyond the others: the memory would be mostly gap.
    let far = Areas { fence_offset: 1 << 40, ..renderer(asked) };
    assert_eq!(far.layout(asked), None);
    let far = Areas { command_offset: 1 << 40, ..renderer(asked) };
    assert_eq!(far.layout(asked), None);
}

#[test]
fn overlapping_areas_are_refused() {
    let asked = 1 << 20;
    let r = renderer(asked);
    // The fence word inside the commands, or the shared area.
    assert_eq!(Areas { fence_offset: r.command_offset + 64, ..r }.layout(asked), None);
    assert_eq!(Areas { fence_offset: r.shared_offset, ..r }.layout(asked), None);
    // Commands running into the shared area.
    assert_eq!(Areas { command_size: r.command_size + 16, ..r }.layout(asked), None);
    assert_eq!(Areas { shared_offset: r.command_offset, ..r }.layout(asked), None);
}

#[test]
fn misaligned_areas_are_refused() {
    let asked = 1 << 20;
    let r = renderer(asked);
    assert_eq!(Areas { fence_offset: 4, ..r }.layout(asked), None);
    assert_eq!(
        Areas { command_offset: r.command_offset + 2, command_size: r.command_size - 2, ..r }.layout(asked),
        None
    );
    assert_eq!(Areas { shared_offset: r.shared_offset + 8, ..r }.layout(asked), None);
}

#[test]
fn areas_larger_than_allowed_are_refused() {
    let asked = 4 << 20;
    // More shared memory than asked for (rounded to a page)...
    assert_eq!(renderer(asked + PAGE).layout(asked), None);
    assert!(renderer(asked).layout(asked).is_some());
    // ... and more commands than a submission may have.
    let r = renderer(asked);
    let big =
        Areas { command_size: MAX_COMMAND_BYTES + 4, shared_offset: r.command_offset + MAX_COMMAND_BYTES + 4, ..r };
    assert_eq!(big.layout(asked), None);
}
