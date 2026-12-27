// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `agent::given`.

use super::*;

#[test]
fn a_role_is_read_as_it_is_stored() {
    for role in [Role::User, Role::Assistant] {
        assert_eq!(Role::parse(role.as_str()), Some(role));
    }
    assert_eq!(Role::parse("system"), None);
    assert_eq!(Role::parse("User"), None);
}
