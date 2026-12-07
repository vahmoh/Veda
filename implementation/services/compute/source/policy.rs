// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Who may do what, as the registry identifies the caller.

use proto::accounts::FIRST_UID;
use proto::init::ClientIdentity;

/// The applications that change the system for a person: the Terminal
/// (whose programs speak for it) and Settings.
const MANAGERS: [&str; 2] = ["terminal", "settings"];

/// Whether `who` may fetch the driver and remove it: the programs the
/// kernel command line asks for, and the Terminal and Settings in an
/// administrator's session, the driver being every account's. Agreeing to
/// NVIDIA's licence is that person's act.
pub fn manages(who: &ClientIdentity) -> bool {
    who.requested || (who.app && !who.service && who.admin && MANAGERS.contains(&who.name.as_str()))
}

/// Whether `who` may run programs on the cards: a program of an account
/// that is signed in, which has a home for the program to run in. The
/// system's own services have none, and ask for nothing here.
pub fn runs(who: &ClientIdentity) -> bool {
    !who.service && who.uid >= FIRST_UID && who.home.starts_with("/home/")
}

/// Whether `who` is the service whose engine runs on the cards for every
/// account: the models service, and no program that calls itself that.
pub fn engine(who: &ClientIdentity) -> bool {
    who.service && !who.app && who.name == proto::compute::ENGINE_SERVICE
}

/// Whether `who` may stop the GPU VM, ending every program on it: whoever
/// manages the driver, and an account whose programs are the only ones
/// running (`others`: some run that are not its own).
pub fn stops(who: &ClientIdentity, others: bool) -> bool {
    manages(who) || (runs(who) && !others)
}

/// Whether a program's name, arguments, environment and directory are
/// within what one message carries to the GPU VM, and name a program at
/// all.
pub fn fits(file: &str, arguments: &[String], environment: &[(String, String)], directory: &str) -> bool {
    use proto::compute::{MAX_ARGUMENT_BYTES, MAX_ARGUMENTS};
    let bytes = file.len()
        + directory.len()
        + arguments.iter().map(String::len).sum::<usize>()
        + environment.iter().map(|(name, value)| name.len() + value.len()).sum::<usize>();
    !file.is_empty()
        && arguments.len() <= MAX_ARGUMENTS
        && environment.len() <= MAX_ARGUMENTS
        && bytes <= MAX_ARGUMENT_BYTES
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_fits_in_one_message() {
        use proto::compute::{MAX_ARGUMENT_BYTES, MAX_ARGUMENTS};
        let words = |n: usize| vec![String::from("x"); n];
        assert!(fits("python3", &words(3), &[("HOME".into(), "/home/ada".into())], "/home/ada"));
        assert!(!fits("", &[], &[], ""));
        assert!(fits("p", &words(MAX_ARGUMENTS), &[], ""));
        assert!(!fits("p", &words(MAX_ARGUMENTS + 1), &[], ""));
        assert!(!fits("p", &[], &vec![(String::new(), String::new()); MAX_ARGUMENTS + 1], ""));
        assert!(fits("p", &["a".repeat(MAX_ARGUMENT_BYTES - 1)], &[], ""));
        assert!(!fits("p", &["a".repeat(MAX_ARGUMENT_BYTES)], &[], ""));
        assert!(!fits("p", &[], &[("N".into(), "v".repeat(MAX_ARGUMENT_BYTES))], ""));
    }

    fn app(name: &str, admin: bool) -> ClientIdentity {
        ClientIdentity {
            koid: 7,
            name: name.into(),
            app: true,
            uid: FIRST_UID,
            home: "/home/ada".into(),
            admin,
            ..ClientIdentity::default()
        }
    }

    #[test]
    fn an_administrator_manages_the_driver_from_settings_or_the_terminal() {
        assert!(manages(&app("settings", true)));
        assert!(manages(&app("terminal", true)));
        assert!(!manages(&app("settings", false)));
        assert!(!manages(&app("browser", true)));
        // A service that calls itself Settings is not Settings.
        assert!(!manages(&ClientIdentity { service: true, ..app("settings", true) }));
        // What the kernel command line asked for is the owner's choice.
        assert!(manages(&ClientIdentity { requested: true, ..app("gputest", false) }));
    }

    #[test]
    fn an_account_runs_programs_and_the_system_does_not() {
        assert!(runs(&app("terminal", false)));
        assert!(runs(&app("anything", false)));
        assert!(!runs(&ClientIdentity { service: true, ..app("agent", true) }));
        assert!(!runs(&ClientIdentity { uid: 0, ..app("terminal", true) }));
        assert!(!runs(&ClientIdentity { home: String::new(), ..app("terminal", true) }));
    }

    #[test]
    fn the_models_service_alone_runs_an_engine() {
        let service =
            |name: &str| ClientIdentity { koid: 3, name: name.into(), service: true, ..ClientIdentity::default() };
        assert!(engine(&service("models")));
        assert!(!engine(&service("agent")));
        // An application that calls itself the models service is not it.
        assert!(!engine(&app("models", true)));
        assert!(!engine(&ClientIdentity { app: true, ..service("models") }));
        // The engine's user is no account's.
        const { assert!(proto::compute::ENGINE_USER > proto::accounts::LAST_UID) };
    }

    #[test]
    fn programs_are_stopped_by_their_own_account_or_an_administrator() {
        assert!(stops(&app("terminal", false), false));
        assert!(!stops(&app("terminal", false), true));
        assert!(stops(&app("terminal", true), true));
        assert!(!stops(&ClientIdentity { service: true, ..app("agent", false) }, false));
    }
}
