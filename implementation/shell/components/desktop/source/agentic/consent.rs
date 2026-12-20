// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The words of the card that asks the user to allow what the agent
//! wants to do (the shell's `approval`): how a class of risk is called,
//! and how who would act is said with what it acts on. What is asked, and
//! on what, are the agent service's words (`proto::agent::ApprovalRequest`).

use alloc::format;
use alloc::string::String;

use proto::agent::Risk;

/// How a class of risk that is asked about is called on the card, and why
/// it asks. What is routine is not asked about.
pub fn risk_words(risk: Risk) -> Option<(&'static str, &'static str)> {
    match risk {
        Risk::Routine => None,
        Risk::Sensitive => Some(("Sensitive", "It changes or sends something that matters")),
        Risk::Destructive => Some(("Destructive", "It deletes something, discards work or affects the whole computer")),
    }
}

/// Who would act and on what, as the card says it under what is asked:
/// "Files · The current contents will be overwritten."
pub fn who_and_what(app: &str, detail: &str) -> String {
    match (app.trim(), detail.trim()) {
        ("", detail) => detail.into(),
        (app, "") => app.into(),
        (app, detail) => format!("{app} \u{00b7} {detail}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_asked_about_says_how_much_it_matters() {
        assert_eq!(risk_words(Risk::Routine), None);
        assert_eq!(risk_words(Risk::Sensitive).map(|w| w.0), Some("Sensitive"));
        assert_eq!(risk_words(Risk::Destructive).map(|w| w.0), Some("Destructive"));
    }

    #[test]
    fn the_card_says_who_would_act_and_on_what() {
        assert_eq!(who_and_what("Files", "It cannot be restored."), "Files \u{00b7} It cannot be restored.");
        assert_eq!(who_and_what("Terminal", " "), "Terminal");
        assert_eq!(who_and_what("", "It cannot be restored."), "It cannot be restored.");
    }
}
