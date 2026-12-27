// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `settings::new_account`.

use proto::accounts::MIN_PASSWORD;

use super::*;

fn filled_in() -> Form {
    Form {
        full_name: "Alice Lidell".into(),
        name: "alice".into(),
        password: "looking glass".into(),
        confirm: "looking glass".into(),
        mine: "the administrator's".into(),
        ..Form::default()
    }
}

/// The administrator's password and the account asked for.
fn asked(form: &mut Form) -> Option<(String, NewAccount)> {
    match form.request()? {
        AccountsRequest::Create { authorization, account } => Some((authorization, account)),
        _ => None,
    }
}

#[test]
fn an_account_refused_once_is_asked_for_again_with_its_password() {
    let mut form = filled_in();
    let (by, first) = asked(&mut form).unwrap();
    assert_eq!((by.as_str(), first.password.as_str()), ("the administrator's", "looking glass"));
    // The name is taken: another is typed, and one's own password.
    form.error = Some("There is an account with this name.".into());
    assert_eq!(form.mine, "");
    form.name = "alice2".into();
    form.mine = "the administrator's".into();
    let (by, second) = asked(&mut form).unwrap();
    assert_eq!(by, "the administrator's");
    assert_eq!(second, NewAccount { name: "alice2".into(), ..first });
    assert_eq!(form.error, None);
    form.wipe();
    assert_eq!((form.password.as_str(), form.confirm.as_str(), form.mine.as_str()), ("", "", ""));
}

#[test]
fn a_form_is_ready_once_the_names_and_the_password_are_right() {
    assert!(filled_in().ready());
    assert!(!Form::default().ready());
    assert_eq!(Form::default().problem(), None);
    let wrong = |change: &dyn Fn(&mut Form)| {
        let mut form = filled_in();
        change(&mut form);
        assert!(asked(&mut form).is_none());
        form.problem().is_some()
    };
    assert!(!wrong(&|f| f.name.clear()));
    assert!(!wrong(&|f| f.full_name.clear()));
    assert!(wrong(&|f| f.name = "Alice".into()));
    assert!(wrong(&|f| f.confirm = "looking glas".into()));
    assert!(wrong(&|f| f.confirm.clear()));
    assert!(wrong(&|f| f.password.clear()));
    let short = "x".repeat(MIN_PASSWORD - 1);
    assert!(wrong(&|f| (f.password, f.confirm) = (short.clone(), short.clone())));
    // One without a password is asked for by leaving both empty.
    let mut open = filled_in();
    (open.password, open.confirm) = (String::new(), String::new());
    assert_eq!(asked(&mut open).unwrap().1.password, "");
}
