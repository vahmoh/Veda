// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `posix::memfd`.

use super::*;

#[test]
fn flags_are_checked() {
    // HUGETLB, both exec choices, and unknown bits are refused.
    for flags in [mfd::HUGETLB, mfd::NOEXEC_SEAL | mfd::EXEC, 1 << 20] {
        assert_eq!(Memfd::create(b"x", flags).err(), Some(EINVAL), "{flags:#x}");
    }
    assert_eq!(Memfd::create(&[b'n'; MAX_NAME + 1], 0).err(), Some(EINVAL));
}
