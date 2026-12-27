// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `ui::agent`.

use super::*;

#[test]
fn actions_run_in_the_background_unless_they_are_for_the_user_to_see() {
    let edit = Action::new("write", "Writes text").param("text", "string", "The text", true).build();
    assert_eq!((edit.presentation, edit.risk), (Presentation::Background, Risk::Routine));
    let show = Action::new("show_picture", "Shows a picture").foreground().risk(Risk::Sensitive).build();
    assert_eq!((show.presentation, show.risk), (Presentation::Foreground, Risk::Sensitive));
}

#[test]
fn a_list_that_cannot_be_read_is_not_one_left_out() {
    let read = |args: Value| arg_opt_list(&args, "names");
    for given in [json!({ "names": "a.txt\n\n b.txt " }), json!({ "names": ["a.txt", " b.txt"] })] {
        assert_eq!(read(given), Ok(alloc::vec!["a.txt".to_string(), "b.txt".to_string()]));
    }
    for unsaid in [json!({}), json!({ "names": null }), json!({ "names": " \n" })] {
        assert_eq!(read(unsaid.clone()), Ok(Vec::new()));
        assert!(arg_list(&unsaid, "names").is_err());
    }
    for unclear in [json!({ "names": 5 }), json!({ "names": ["a.txt", 5] }), json!({ "names": { "1": "a" } })] {
        assert!(read(unclear.clone()).is_err(), "{unclear}");
    }
}
