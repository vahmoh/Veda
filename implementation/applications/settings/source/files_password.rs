// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The password that everyone's files are encrypted with, which the computer
//! asks for as it starts: a row on the Users page, and the dialog that
//! changes it. The row is there if the files are encrypted, and an
//! administrator is signed in.
//!
//! The file system service has the key to the files, and makes the change
//! (`vfs::change_password`). It takes a moment, and says later what came of
//! it: until then the dialog cannot be closed. What is typed is wiped from
//! memory as it closes. What came of it is told in a message of its own,
//! which no one overlooks: if the disk did not take the change, both
//! passwords have to be kept.

use encryption::password::{self, Hint, LEAST, MOST};
use proto::fs::{PasswordError, vfs};
use proto::password::Password;
use runtime::object::Channel;
use ui::{Align, ButtonKind, Font, Icon, Rect, Ui};
use zeroize::{Zeroize, Zeroizing};

use crate::rows::{self, End, Row};

/// How long the file system service may take to answer. It answers at once,
/// unless many ask it for something.
const ASK_NS: u64 = 10_000_000_000;

/// The dialog's fields.
const FIELDS: [&str; 3] = ["files-password", "files-new", "files-again"];

/// The row, and the dialog if it is open.
pub struct FilesPassword {
    /// The file system service, if the password can be changed here.
    service: Option<vfs::Client>,
    dialog: Option<Dialog>,
    /// Where the service says what came of a change, while one is under way.
    change: Option<Channel>,
    /// What came of the last one, until that is read.
    told: Option<Result<(), PasswordError>>,
}

/// What is typed in the dialog.
struct Dialog {
    /// The password now, the new one, and that once more.
    typed: [Zeroizing<String>; 3],
    /// Why it was not changed the last time.
    error: Option<String>,
    /// The field that is to have the keyboard next.
    focus: Option<&'static str>,
}

impl FilesPassword {
    pub fn new() -> FilesPassword {
        let service = proto::connect(vfs::NAME).ok().map(vfs::Client::new);
        let service = service.filter(|service| {
            service.set_timeout(ASK_NS);
            service.may_change_password().unwrap_or(false)
        });
        FilesPassword { service, dialog: None, change: None, told: None }
    }

    /// Readable once there is something to [`poll`](Self::poll).
    pub fn wait_handle(&self) -> Option<abi::RawHandle> {
        self.change.as_ref().map(Channel::raw)
    }

    /// Takes the service's answer, if it is there.
    pub fn poll(&mut self) {
        let Some(change) = &self.change else { return };
        let outcome = match change.read() {
            Ok(message) => ipc::decode_event(message).ok().map(|(_, outcome)| outcome),
            Err(abi::Error::ShouldWait) => return,
            Err(_) => None,
        };
        self.change = None;
        // Without an answer no one knows which of the two it is.
        self.ended(outcome.unwrap_or(Err(PasswordError::NotSaved)));
    }

    /// The page is left: what was typed goes. A change under way goes on.
    pub fn leave(&mut self) {
        self.dialog = None;
    }

    /// Draws the row, from `y`; returns the y below it.
    pub fn draw(&mut self, ui: &mut Ui, r: Rect, y: i32) -> i32 {
        if self.service.is_none() {
            return y;
        }
        let row = Row {
            icon: Some(Icon::Lock),
            title: "Password for your files",
            about: "Veda asks for it each time the computer starts.",
            end: End::Control(104),
            ..Row::default()
        };
        // As far from the section above as from the one below.
        let card = rows::card(ui, r.x, y + 8, r.w, &[row]);
        if ui.button_full(card.places[0], None, "Change\u{2026}", ButtonKind::Secondary) {
            self.dialog = Some(Dialog::new());
        }
        card.bottom + rows::GAP + 2
    }

    /// Draws the dialog over the page, if it is open, or what came of the
    /// last change.
    pub fn overlay(&mut self, ui: &mut Ui) {
        if let Some(outcome) = &self.told {
            let (title, text) = match outcome {
                Ok(()) => (
                    "Password changed",
                    "Type the new one the next time the computer starts. The old one does not open your files any more."
                        .into(),
                ),
                Err(error) => ("Couldn't change the password", error.to_string()),
            };
            if ui.message_box(title, &text, &["OK"]).is_some() {
                self.told = None;
                ui.repaint();
            }
            return;
        }
        let is_busy = self.change.is_some();
        let Some(answer) = self.dialog.as_mut().and_then(|dialog| dialog.draw(ui, is_busy)) else { return };
        if answer {
            self.begin();
        } else {
            self.dialog = None;
        }
        ui.repaint();
    }

    /// Asks for the change that was typed.
    fn begin(&mut self) {
        let (Some(service), Some(dialog)) = (&self.service, &mut self.dialog) else { return };
        let [now, new, _] = &dialog.typed;
        let sent = Password::new(now).and_then(|now| Ok((now, Password::new(new)?)));
        println!("users: changing the password of the encrypted files");
        let answer = match sent {
            Ok((now, new)) => service.change_password(now, new).unwrap_or(Err(PasswordError::NotSaved)),
            Err(_) => Err(PasswordError::NoMemory),
        };
        match answer {
            Ok(change) => (self.change, dialog.error) = (Some(change), None),
            Err(error) => self.ended(Err(error)),
        }
    }

    /// The service has said what came of the change. What can be put right in
    /// the dialog is said there.
    fn ended(&mut self, outcome: Result<(), PasswordError>) {
        match (outcome, &mut self.dialog) {
            (Err(error), Some(dialog)) if error != PasswordError::NotSaved => dialog.refused(error),
            (outcome, _) => (self.dialog, self.told) = (None, Some(outcome)),
        }
    }
}

impl Dialog {
    fn new() -> Dialog {
        // Room for all of it from the start: a text that outgrows its memory
        // leaves a copy there.
        let typed = core::array::from_fn(|_| Zeroizing::new(String::with_capacity(2 * MOST)));
        Dialog { typed, error: None, focus: Some(FIELDS[0]) }
    }

    /// The password was not changed.
    fn refused(&mut self, error: PasswordError) {
        self.error = Some(error.to_string());
        if error == PasswordError::WrongPassword {
            self.typed[0].zeroize();
            self.focus = Some(FIELDS[0]);
        }
    }

    /// What is still to be typed.
    fn hint(&self) -> Option<Hint> {
        let [now, new, again] = &self.typed;
        let unfinished = |text: &str| Some(Hint { text: text.into(), is_mistake: false });
        if now.is_empty() {
            unfinished("Type the current password.")
        } else if new.is_empty() {
            unfinished("Type the new password.")
        } else {
            password::hint(new, again)
        }
    }

    /// Draws it: whether the password is to be changed, once there is an
    /// answer. There is none while a change is under way.
    fn draw(&mut self, ui: &mut Ui, is_busy: bool) -> Option<bool> {
        ui.modal(480, 338, |ui, card| {
            let t = ui.theme().clone();
            let inner = card.inset(24, 20, 24, 20);
            ui.heading(Rect::new(inner.x, inner.y, inner.w, 26), "Change the password for your files");
            let text = "Veda asks for it each time the computer starts. If you forget it, your files are lost.";
            ui.paragraph(Rect::new(inner.x, inner.y + 36, inner.w, 44), text, t.font_size - 0.5, t.text_dim);
            let mut y = inner.y + 94;
            if is_busy {
                ui.spinner(inner.x + 10, y + 17, 8.0);
                let place = Rect::new(inner.x + 34, y, inner.w - 34, 34);
                ui.label(place, "Changing the password\u{2026}", Font::Regular, t.font_size, t.text, Align::Left);
                return None;
            }
            if let Some(field) = self.focus.take() {
                ui.focus_text_input(field);
            }
            let least = format!("At least {LEAST} characters");
            let words = [
                ("Current password", "What you type as the computer starts"),
                ("New password", &least),
                ("Confirm", "The new password again"),
            ];
            let (mut next, mut is_entered) = (None, false);
            for (i, (label, placeholder)) in words.into_iter().enumerate() {
                let (place, text) = (Rect::new(inner.x, y, 130, 34), &mut self.typed[i]);
                ui.label(place, label, Font::Regular, t.font_size, t.text_dim, Align::Left);
                let place = Rect::new(inner.x + 130, y, inner.w - 130, 34);
                let field = ui.secret_input(place, FIELDS[i], text, placeholder);
                // One more than a password can have, to be told of it.
                while text.len() > MOST + 1 {
                    text.pop();
                }
                if field.changed {
                    self.error = None;
                }
                // Enter makes the change once nothing is missing, and goes on
                // to the next field before that. Tab goes from the last to
                // the first.
                is_entered |= field.submitted;
                if field.focused && ui.input.key(proto::input::keys::TAB) || field.submitted && i < 2 {
                    next = Some(FIELDS[(i + 1) % 3]);
                }
                y += 42;
            }
            if let Some(field) = next {
                ui.focus_text_input(field);
            }
            let hint = self.hint();
            let said = self.error.as_deref().map(|error| (error, true));
            if let Some((text, is_wrong)) = said.or(hint.as_ref().map(|hint| (&hint.text[..], hint.is_mistake))) {
                let ink = if is_wrong { t.warning } else { t.text_dim };
                ui.paragraph(Rect::new(inner.x, y, inner.w, 40), text, t.font_size - 1.0, ink);
            }
            let y = inner.bottom() - 36;
            if ui.button(Rect::new(inner.right() - 270, y, 100, 36), "Cancel") || ui.input.key(proto::input::keys::ESC)
            {
                return Some(false);
            }
            let kind = if hint.is_none() { ButtonKind::Primary } else { ButtonKind::Secondary };
            let change = Rect::new(inner.right() - 160, y, 160, 36);
            let is_asked = ui.button_full(change, None, "Change password", kind) || is_entered;
            (is_asked && hint.is_none()).then_some(true)
        })
    }
}
