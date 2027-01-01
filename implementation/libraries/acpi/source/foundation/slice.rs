// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Copies, moves and searches that do whatever is possible, where the core library would panic.

use core::ops::Range;

#[inline]
pub(crate) fn copy<Element: Copy>(source: &[Element], target: &mut [Element]) {
    for (target, source) in target.iter_mut().zip(source) {
        *target = *source;
    }
}

#[inline]
pub(crate) fn padded<const LENGTH: usize>(bytes: &[u8]) -> [u8; LENGTH] {
    let mut padded = [0; LENGTH];
    copy(bytes, &mut padded);
    padded
}

#[inline]
pub(crate) fn relocate<Element: Copy>(
    elements: &mut [Element],
    source: Range<usize>,
    target: usize,
) {
    let count = source.end.checked_sub(source.start);
    let last = count.and_then(|count| elements.len().checked_sub(count));
    if source.end <= elements.len() && last.is_some_and(|last| target <= last) {
        elements.copy_within(source, target);
    }
}

pub(crate) fn length_through<const LENGTH: usize>(
    text: &[u8],
    mark: &[u8; LENGTH],
) -> Option<usize> {
    let position = text.array_windows().position(|window| window == mark)?;
    position.checked_add(LENGTH)
}
