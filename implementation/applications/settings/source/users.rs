// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The Users page: the accounts of this computer, through the accounts
//! service (`proto::accounts`).
//!
//! * **Your account**: its full name, which you change freely, and its
//!   password, which you set, change and remove giving the one set now.
//! * **The password for your files**, for an administrator, if everyone's
//!   files are encrypted ([`crate::files_password`]).
//! * **The other accounts**, for an administrator: their types and whether
//!   they are disabled; adding one (a full name, the login name suggested
//!   for it, its type and its password), making one an administrator or a
//!   standard account, setting its password, disabling or enabling it, and
//!   removing it, its files deleted or kept in your home. Each asks for your
//!   password, as the accounts service does, so that someone at your
//!   unlocked computer cannot make an account of their own, nor an
//!   administrator of one.
//!
//! The accounts service hashes passwords slowly on purpose, so the page asks
//! it from a thread of its own ([`AccountsLink`]) and says what it is doing
//! meanwhile. What is typed is wiped from memory once it is sent, and as the
//! page is left. The agent may show the page, and changes nothing on it.

use accounts::names;
use proto::accounts::{
    Account, AccountsLink, AccountsReply, AccountsRequest, Change, Kind, LinkError, MIN_PASSWORD, NewAccount,
    REMOVED_ACCOUNTS,
};
use proto::input::keys;
use ui::{Align, ButtonKind, Color, Font, Icon, MenuItem, Rect, Ui};
use zeroize::Zeroize;

use crate::files_password::FilesPassword;

/// The width of the labels beside the fields, and of the fields.
const LABEL_W: i32 = 150;
const FIELD_W: i32 = 360;

/// What is asked of an account in a dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ask {
    Kind(Kind),
    Disable(bool),
    Remove,
    Password,
}

/// A dialog open over the page.
enum Dialog {
    /// Adding an account.
    Add {
        full_name: String,
        name: String,
        /// The login name was typed, rather than suggested.
        name_typed: bool,
        administrator: bool,
        password: String,
        confirm: String,
        /// Your password.
        mine: String,
        error: Option<String>,
    },
    /// A change of account `uid` (named `full_name`).
    Change {
        uid: u32,
        full_name: String,
        ask: Ask,
        /// Its new password, twice (setting its password).
        new: String,
        confirm: String,
        /// Its files are kept in your home (removing it).
        keep_files: bool,
        mine: String,
        error: Option<String>,
    },
}

impl Dialog {
    /// Wipes the passwords typed in it.
    fn wipe(&mut self) {
        match self {
            Dialog::Add { password, confirm, mine, .. } => {
                password.zeroize();
                confirm.zeroize();
                mine.zeroize();
            }
            Dialog::Change { new, confirm, mine, .. } => {
                new.zeroize();
                confirm.zeroize();
                mine.zeroize();
            }
        }
    }

    fn set_error(&mut self, e: String) {
        match self {
            Dialog::Add { error, .. } | Dialog::Change { error, .. } => *error = Some(e),
        }
    }
}

/// The Users page.
pub struct UsersPage {
    link: Option<AccountsLink>,
    /// Your account, as the accounts service said (`None` until it
    /// answers), and every account (for an administrator).
    me: Option<Result<Account, LinkError>>,
    accounts: Vec<Account>,
    /// Your full name as it is typed, for the account it was taken from.
    full_name: String,
    full_name_of: Option<u32>,
    /// Your password: the one set now, the new one twice.
    current: String,
    new: String,
    confirm: String,
    /// The change waiting for the service, and what the last one came to.
    busy: Option<Change>,
    said: Option<(bool, String)>,
    files_password: FilesPassword,
    dialog: Option<Dialog>,
    /// The dialog's field that takes the keyboard in the next frame; the
    /// page's first password field takes it (as the page is shown, and once
    /// a password is changed).
    focus: Option<&'static str>,
    focus_password: bool,
}

impl UsersPage {
    pub fn new() -> UsersPage {
        let link = AccountsLink::start();
        let mut page = UsersPage {
            link,
            me: None,
            accounts: Vec::new(),
            full_name: String::new(),
            full_name_of: None,
            current: String::new(),
            new: String::new(),
            confirm: String::new(),
            busy: None,
            said: None,
            files_password: FilesPassword::new(),
            dialog: None,
            focus: None,
            focus_password: true,
        };
        page.refresh();
        page
    }

    /// Asks again for your account and every account.
    fn refresh(&mut self) {
        if let Some(l) = &self.link {
            l.send(AccountsRequest::Me);
            l.send(AccountsRequest::List);
        }
    }

    /// Signalled when the accounts service has answered.
    pub fn wait_handle(&self) -> Option<abi::RawHandle> {
        self.link.as_ref().map(AccountsLink::event_handle)
    }

    /// The same for the file system service, which changes the password for
    /// your files.
    pub fn files_wait_handle(&self) -> Option<abi::RawHandle> {
        self.files_password.wait_handle()
    }

    /// Takes the services' answers.
    pub fn poll(&mut self) {
        self.files_password.poll();
        let Some(link) = &self.link else { return };
        let mut again = false;
        for reply in link.take() {
            match reply {
                AccountsReply::Me(me) => {
                    if let Ok(a) = &me
                        && self.full_name_of != Some(a.uid)
                    {
                        self.full_name = a.full_name.clone();
                        self.full_name_of = Some(a.uid);
                    }
                    self.me = Some(me);
                }
                AccountsReply::List(Ok(list)) => self.accounts = list,
                // A standard account lists no one: nothing to show.
                AccountsReply::List(Err(_)) | AccountsReply::Session(_) => {}
                AccountsReply::Changed { change, uid, result } => {
                    self.busy = None;
                    again = true;
                    self.changed(change, uid, result);
                }
            }
        }
        if again {
            self.refresh();
        }
    }

    /// A change came to `result`.
    fn changed(&mut self, change: Change, uid: Option<u32>, result: Result<(), LinkError>) {
        let whose = |page: &UsersPage| {
            uid.and_then(|u| page.accounts.iter().find(|a| a.uid == u))
                .map_or_else(String::new, |a| a.full_name.clone())
        };
        let mine = uid.is_some() && uid == self.me.as_ref().and_then(|m| m.as_ref().ok()).map(|a| a.uid);
        match result {
            Err(e) => match &mut self.dialog {
                Some(d) => d.set_error(e.to_string()),
                None => self.said = Some((false, e.to_string())),
            },
            Ok(()) => {
                if let Some(mut d) = self.dialog.take() {
                    d.wipe();
                }
                let name = whose(self);
                let text = match change {
                    Change::FullName => String::from("Your full name is changed."),
                    Change::Password if mine => {
                        self.focus_password = true;
                        String::from("Your password is changed.")
                    }
                    Change::Password => format!("{name}'s password is set."),
                    Change::Create => String::from("The account is added. It signs in at the lock screen."),
                    Change::Remove => String::from("The account is removed."),
                    Change::Kind => format!("{name}'s account is changed. It holds from its next sign-in."),
                    Change::Disabled => format!("{name}'s account is changed."),
                    Change::SignOut => String::new(),
                };
                self.said = Some((true, text));
            }
        }
    }

    /// The page is left: what was typed goes (and the first password field
    /// has the keyboard when it is shown again).
    pub fn leave(&mut self) {
        self.focus_password = true;
        self.current.zeroize();
        self.new.zeroize();
        self.confirm.zeroize();
        self.files_password.leave();
        if let Some(mut d) = self.dialog.take() {
            d.wipe();
        }
    }

    /// Asks the service for `request`, a change.
    fn send(&mut self, request: AccountsRequest, change: Change) {
        let Some(link) = &self.link else { return };
        link.send(request);
        self.busy = Some(change);
        self.said = None;
    }

    // ---- the page ------------------------------------------------------------

    /// Draws the page in `r`; returns the height used.
    pub fn draw(&mut self, ui: &mut Ui, r: Rect) -> i32 {
        let t = ui.theme().clone();
        let mut y = crate::Settings::page_header(ui, r, "Users", "Who uses this computer, and what each may do.");
        let me = match &self.me {
            None => {
                let text = "Asking the accounts service\u{2026}";
                ui.label(Rect::new(r.x, y, r.w, 24), text, Font::Regular, t.font_size, t.text_dim, Align::Left);
                return y + 40 - r.y;
            }
            Some(Err(e)) => {
                let e = e.to_string();
                ui.icon(Rect::new(r.x, y, 20, 24), Icon::Warning, 16.0, t.warning);
                ui.label(Rect::new(r.x + 30, y, r.w - 30, 24), &e, Font::Regular, t.font_size, t.text_dim, Align::Left);
                if ui.button(Rect::new(r.x, y + 40, 120, 34), "Try again") {
                    self.me = None;
                    self.refresh();
                }
                return y + 90 - r.y;
            }
            Some(Ok(me)) => me.clone(),
        };

        // Your account.
        let card = Rect::new(r.x, y, r.w, 96);
        ui.card(card);
        let badge = Rect::new(card.x + 22, card.y + 24, 48, 48);
        badge_of(ui, badge, me.kind);
        let tx = badge.right() + 18;
        let font = ui.ctx.font(Font::Bold);
        let shown = ui.ctx.text.ellipsize(font, t.font_size + 1.0, &me.full_name, (card.right() - tx - 20) as f32);
        ui.label(
            Rect::new(tx, card.y + 20, card.right() - tx - 20, 24),
            &shown,
            Font::Bold,
            t.font_size + 1.0,
            t.text,
            Align::Left,
        );
        let detail = format!("{} account \u{b7} signs in as {}", me.kind.label(), me.name);
        ui.label(
            Rect::new(tx, card.y + 50, card.right() - tx - 20, 22),
            &detail,
            Font::Regular,
            t.font_size - 1.0,
            t.text_dim,
            Align::Left,
        );
        y = card.bottom() + 28;

        y = self.draw_full_name(ui, r, y, &me);
        y = self.draw_password(ui, r, y, &me);
        y = self.files_password.draw(ui, r, y);

        // Everyone else's, for an administrator.
        y += 10;
        if me.kind == Kind::Administrator {
            y = self.draw_others(ui, r, y, &me);
        } else {
            ui.icon(Rect::new(r.x, y, 20, 24), Icon::Info, 16.0, t.text_faint);
            let note = "An administrator of this computer adds accounts and changes them.";
            ui.paragraph(Rect::new(r.x + 30, y + 3, r.w - 30, 44), note, t.font_size - 1.0, t.text_dim);
            y += 40;
        }
        y + 30 - r.y
    }

    /// Your full name, and the button that keeps it.
    fn draw_full_name(&mut self, ui: &mut Ui, r: Rect, mut y: i32, me: &Account) -> i32 {
        let t = ui.theme().clone();
        crate::Settings::section_heading(ui, r.x, y, r.w, "Your name");
        y += 36;
        let field_w = (r.w - LABEL_W).min(FIELD_W);
        ui.label(Rect::new(r.x, y, LABEL_W, 36), "Full name", Font::Regular, t.font_size, t.text_dim, Align::Left);
        let resp = ui.text_input(
            Rect::new(r.x + LABEL_W, y, field_w, 36),
            "users-full-name",
            &mut self.full_name,
            "The name people see",
        );
        let typed = names::full_name(&self.full_name);
        let changed = typed.as_deref().is_ok_and(|n| n != me.full_name);
        let ready = changed && self.busy.is_none();
        let save = Rect::new(r.x + LABEL_W + field_w + 10, y, 90, 36);
        let kind = if ready { ButtonKind::Primary } else { ButtonKind::Secondary };
        if (ui.button_full(save, None, "Save", kind) || resp.submitted)
            && ready
            && let Ok(full_name) = typed
        {
            self.send(AccountsRequest::SetFullName { uid: me.uid, full_name }, Change::FullName);
        }
        y += 44;
        if !self.full_name.is_empty() && names::full_name(&self.full_name).is_err() {
            note(
                ui,
                r.x + LABEL_W,
                &mut y,
                r.w - LABEL_W,
                false,
                &proto::accounts::AccountError::InvalidFullName.to_string(),
            );
        }
        y + 10
    }

    /// Your password: the one set now, the new one twice.
    fn draw_password(&mut self, ui: &mut Ui, r: Rect, mut y: i32, me: &Account) -> i32 {
        let t = ui.theme().clone();
        let heading = if me.password { "Change your password" } else { "Set a password" };
        crate::Settings::section_heading(ui, r.x, y, r.w, heading);
        y += 36;
        let field_w = (r.w - LABEL_W).min(FIELD_W);
        let row = |y: i32| (Rect::new(r.x, y, LABEL_W, 36), Rect::new(r.x + LABEL_W, y, field_w, 36));
        let mut submitted = false;
        let mut focused = None;
        let fields: &[&str] = if me.password {
            &["users-current", "users-new", "users-confirm"]
        } else {
            &["users-new", "users-confirm"]
        };
        if self.dialog.is_none() && core::mem::take(&mut self.focus_password) {
            ui.focus_text_input(fields[0]);
        }
        if me.password {
            let (l, f) = row(y);
            ui.label(l, "Current password", Font::Regular, t.font_size, t.text_dim, Align::Left);
            let resp = ui.password_input(f, "users-current", &mut self.current, "The password set now", false);
            focused = focused.or(resp.focused.then_some(0));
            submitted |= resp.submitted;
            y += 46;
        }
        let (l, f) = row(y);
        ui.label(l, "New password", Font::Regular, t.font_size, t.text_dim, Align::Left);
        let placeholder = format!("At least {MIN_PASSWORD} characters");
        let resp = ui.password_input(f, "users-new", &mut self.new, &placeholder, false);
        focused = focused.or(resp.focused.then_some(fields.len() - 2));
        submitted |= resp.submitted;
        y += 46;
        let (l, f) = row(y);
        ui.label(l, "Confirm", Font::Regular, t.font_size, t.text_dim, Align::Left);
        let resp = ui.password_input(f, "users-confirm", &mut self.confirm, "The new password again", false);
        focused = focused.or(resp.focused.then_some(fields.len() - 1));
        submitted |= resp.submitted;
        y += 50;
        // Tab goes from field to field.
        if let Some(i) = focused
            && ui.input.key(keys::TAB)
        {
            ui.focus_text_input(fields[(i + 1) % fields.len()]);
        }

        let problem = password_problem(&self.new, &self.confirm).or_else(|| {
            (me.password && !self.new.is_empty() && self.current.is_empty())
                .then(|| "Type the current password too.".into())
        });
        let busy = self.busy.is_some();
        let ready = !busy && me.wait_s == 0 && problem.is_none() && !self.new.is_empty();
        let label = match (busy, me.password) {
            (true, _) => "Saving\u{2026}",
            (false, true) => "Change password",
            (false, false) => "Set password",
        };
        let set = Rect::new(r.x + LABEL_W, y, 170, 38);
        let kind = if ready { ButtonKind::Primary } else { ButtonKind::Secondary };
        let clicked = ui.button_full(set, Some(Icon::Check), label, kind);
        if ready && (clicked || submitted) {
            let request = AccountsRequest::SetPassword {
                uid: me.uid,
                authorization: core::mem::take(&mut self.current),
                new: core::mem::take(&mut self.new),
            };
            self.confirm.zeroize();
            self.send(request, Change::Password);
            println!("users: changing the password of {}", me.name);
        }
        if me.password {
            let remove = if set.right() + 12 + set.w <= r.right() {
                Rect::new(set.right() + 12, y, set.w, set.h)
            } else {
                y += set.h + 10;
                Rect::new(set.x, y, set.w, set.h)
            };
            let can = !busy && me.wait_s == 0 && !self.current.is_empty();
            let kind = if can { ButtonKind::Danger } else { ButtonKind::Secondary };
            if ui.button_full(remove, Some(Icon::Trash), "Remove password", kind) && can {
                let request = AccountsRequest::SetPassword {
                    uid: me.uid,
                    authorization: core::mem::take(&mut self.current),
                    new: String::new(),
                };
                self.new.zeroize();
                self.confirm.zeroize();
                self.send(request, Change::Password);
                println!("users: removing the password of {}", me.name);
            }
        }
        y += 52;
        let said = if me.wait_s > 0 {
            Some((false, format!("Too many wrong passwords were given. Try again in {} s.", me.wait_s)))
        } else if let Some(p) = problem {
            Some((false, p))
        } else {
            self.said.clone()
        };
        if let Some((ok, text)) = said {
            note(ui, r.x + LABEL_W, &mut y, r.w - LABEL_W, ok, &text);
        }
        if me.wait_s > 0 {
            ui.repaint_at(ui.now() + 1_000_000_000);
        }
        y
    }

    /// The other accounts, each with a menu of what may be changed, and the
    /// button that adds one.
    fn draw_others(&mut self, ui: &mut Ui, r: Rect, mut y: i32, me: &Account) -> i32 {
        let t = ui.theme().clone();
        crate::Settings::section_heading(ui, r.x, y, r.w - 160, "Other accounts");
        let add = Rect::new(r.right() - 150, y - 6, 150, 34);
        if ui.button_full(add, Some(Icon::Plus), "Add account", ButtonKind::Secondary) && self.dialog.is_none() {
            self.dialog = Some(Dialog::Add {
                full_name: String::new(),
                name: String::new(),
                name_typed: false,
                administrator: false,
                password: String::new(),
                confirm: String::new(),
                mine: String::new(),
                error: None,
            });
            self.focus = Some("add-full-name");
        }
        y += 40;
        let others: Vec<Account> = self.accounts.iter().filter(|a| a.uid != me.uid).cloned().collect();
        if others.is_empty() {
            let text = "No one else has an account on this computer.";
            ui.label(Rect::new(r.x, y, r.w, 24), text, Font::Regular, t.font_size, t.text_dim, Align::Left);
            return y + 34;
        }
        for a in &others {
            let row = Rect::new(r.x, y, r.w, 60);
            ui.card(row);
            let badge = Rect::new(row.x + 14, row.y + 12, 36, 36);
            badge_of(ui, badge, a.kind);
            let tx = badge.right() + 14;
            let text_w = row.right() - tx - 130;
            let font = ui.ctx.font(Font::Bold);
            let name = ui.ctx.text.ellipsize(font, t.font_size, &a.full_name, text_w as f32);
            ui.label(Rect::new(tx, row.y + 10, text_w, 22), &name, Font::Bold, t.font_size, t.text, Align::Left);
            let mut detail = format!("{} \u{b7} {}", a.kind.label(), a.name);
            if a.disabled {
                detail.push_str(" \u{b7} Disabled");
            }
            if a.damaged {
                detail.push_str(" \u{b7} Its password cannot be read");
            }
            ui.label(
                Rect::new(tx, row.y + 32, text_w, 20),
                &detail,
                Font::Regular,
                t.font_size - 1.5,
                t.text_dim,
                Align::Left,
            );
            let change = Rect::new(row.right() - 118, row.y + 13, 104, 34);
            let menu_id = format!("account-{}", a.uid);
            if ui.button_full(change, None, "Change\u{2026}", ButtonKind::Secondary) && self.dialog.is_none() {
                ui.open_context_menu(&menu_id, change.x, change.bottom());
            }
            let kind_item = if a.kind == Kind::Administrator { "Make standard" } else { "Make administrator" };
            let disable_item = if a.disabled { "Enable" } else { "Disable" };
            let items = [
                MenuItem::new(kind_item),
                MenuItem::new("Set password\u{2026}"),
                MenuItem::new(disable_item),
                MenuItem::separator(),
                MenuItem::new("Remove\u{2026}"),
            ];
            let ask = match ui.context_menu(&menu_id, &items) {
                Some(0) => {
                    Some(Ask::Kind(if a.kind == Kind::Administrator { Kind::Standard } else { Kind::Administrator }))
                }
                Some(1) => Some(Ask::Password),
                Some(2) => Some(Ask::Disable(!a.disabled)),
                Some(4) => Some(Ask::Remove),
                _ => None,
            };
            if let Some(ask) = ask {
                self.dialog = Some(Dialog::Change {
                    uid: a.uid,
                    full_name: a.full_name.clone(),
                    ask,
                    new: String::new(),
                    confirm: String::new(),
                    keep_files: true,
                    mine: String::new(),
                    error: None,
                });
                self.focus = Some(if ask == Ask::Password { "change-new" } else { "change-mine" });
            }
            y += 68;
        }
        y
    }

    // ---- the dialogs ---------------------------------------------------------

    /// Draws the dialog open over the page, if one is.
    pub fn overlay(&mut self, ui: &mut Ui) {
        let Some(mut dialog) = self.dialog.take() else { return self.files_password.overlay(ui) };
        let has_password = self.me.as_ref().and_then(|m| m.as_ref().ok()).is_some_and(|m| m.password);
        let busy = self.busy.is_some();
        let focus = self.focus.take();
        let outcome = match &mut dialog {
            Dialog::Add { .. } => self.add_dialog(ui, &mut dialog, has_password, busy, focus),
            Dialog::Change { .. } => self.change_dialog(ui, &mut dialog, has_password, busy, focus),
        };
        match outcome {
            Outcome::Open => self.dialog = Some(dialog),
            Outcome::Cancelled => dialog.wipe(),
            Outcome::Sent(request, change) => {
                self.send(request, change);
                // Open until the service says: its error shows in it.
                dialog.wipe();
                self.dialog = Some(dialog);
            }
        }
    }

    /// The dialog that adds an account.
    fn add_dialog(
        &mut self,
        ui: &mut Ui,
        dialog: &mut Dialog,
        has_password: bool,
        busy: bool,
        focus: Option<&'static str>,
    ) -> Outcome {
        let Dialog::Add { full_name, name, name_typed, administrator, password, confirm, mine, error } = dialog else {
            return Outcome::Cancelled;
        };
        let accounts = &self.accounts;
        let h = if has_password { 470 } else { 424 };
        ui.modal(480, h, |ui, card| {
            let t = ui.theme().clone();
            let inner = card.inset(24, 20, 24, 20);
            ui.heading(Rect::new(inner.x, inner.y, inner.w, 26), "Add an account");
            if let Some(f) = focus {
                ui.focus_text_input(f);
            }
            let (lw, fw) = (130, inner.w - 130);
            let mut y = inner.y + 44;
            let mut order = vec!["add-full-name", "add-name", "add-password", "add-confirm"];
            let mut focused = None;
            let mut submitted = false;
            let mut field = |ui: &mut Ui,
                             y: &mut i32,
                             label: &str,
                             id: &'static str,
                             value: &mut String,
                             hint: &str,
                             secret: bool| {
                ui.label(Rect::new(inner.x, *y, lw, 34), label, Font::Regular, t.font_size, t.text_dim, Align::Left);
                let r = Rect::new(inner.x + lw, *y, fw, 34);
                let resp = if secret {
                    ui.password_input(r, id, value, hint, false)
                } else {
                    ui.text_input(r, id, value, hint)
                };
                *y += 42;
                if resp.focused {
                    focused = Some(id);
                }
                submitted |= resp.submitted;
                resp
            };
            let resp = field(ui, &mut y, "Full name", "add-full-name", full_name, "As people see it", false);
            if resp.changed && !*name_typed {
                *name = names::suggest(full_name, |n| accounts.iter().any(|a| a.name == n));
            }
            let resp = field(ui, &mut y, "Login name", "add-name", name, "Its name to the system", false);
            if resp.changed {
                *name_typed = !name.is_empty();
            }
            let mut admin = *administrator;
            ui.checkbox(Rect::new(inner.x + lw, y, fw, 30), "An administrator, who changes the computer", &mut admin);
            *administrator = admin;
            y += 38;
            field(ui, &mut y, "Password", "add-password", password, "None: anyone may sign in to it", true);
            field(ui, &mut y, "Confirm", "add-confirm", confirm, "The password again", true);
            if has_password {
                order.push("add-mine");
                field(ui, &mut y, "Your password", "add-mine", mine, "Yours, to allow it", true);
            }
            if let Some(f) = focused
                && ui.input.key(keys::TAB)
                && let Some(i) = order.iter().position(|o| *o == f)
            {
                ui.focus_text_input(order[(i + 1) % order.len()]);
            }
            let problem = names::full_name(full_name)
                .err()
                .filter(|_| !full_name.is_empty())
                .map(|e| e.to_string())
                .or_else(|| names::check_name(name).err().filter(|_| !name.is_empty()).map(|e| e.to_string()))
                .or_else(|| {
                    (!password.is_empty() || !confirm.is_empty()).then(|| password_problem(password, confirm)).flatten()
                });
            let shown = error.clone().or(problem.clone());
            if let Some(text) = &shown {
                ui.paragraph(Rect::new(inner.x, y, inner.w, 40), text, t.font_size - 1.0, t.warning);
            }
            let ready = !busy && problem.is_none() && !full_name.is_empty() && !name.is_empty();
            let by = card.bottom() - 58;
            if ui.button(Rect::new(inner.right() - 140 - 10 - 100, by, 100, 36), "Cancel") || ui.input.key(keys::ESC) {
                return Outcome::Cancelled;
            }
            let label = if busy { "Adding\u{2026}" } else { "Add account" };
            let kind = if ready { ButtonKind::Primary } else { ButtonKind::Secondary };
            let clicked = ui.button_full(Rect::new(inner.right() - 140, by, 140, 36), None, label, kind);
            if (clicked || submitted) && ready {
                *error = None;
                let account = NewAccount {
                    full_name: full_name.clone(),
                    name: name.clone(),
                    kind: if *administrator { Kind::Administrator } else { Kind::Standard },
                    password: core::mem::take(password),
                };
                println!("users: adding the account {}", account.name);
                return Outcome::Sent(
                    AccountsRequest::Create { authorization: core::mem::take(mine), account },
                    Change::Create,
                );
            }
            Outcome::Open
        })
    }

    /// The dialog that changes another account.
    fn change_dialog(
        &mut self,
        ui: &mut Ui,
        dialog: &mut Dialog,
        has_password: bool,
        busy: bool,
        focus: Option<&'static str>,
    ) -> Outcome {
        let Dialog::Change { uid, full_name, ask, new, confirm, keep_files, mine, error } = dialog else {
            return Outcome::Cancelled;
        };
        let (uid, ask) = (*uid, *ask);
        let (title, text, button) = match ask {
            Ask::Kind(Kind::Administrator) => (
                format!("Make {full_name} an administrator?"),
                String::from("An administrator changes the computer, its software and every account, yours too."),
                "Make administrator",
            ),
            Ask::Kind(Kind::Standard) => (
                format!("Make {full_name} a standard account?"),
                String::from("A standard account changes only itself. It holds from its next sign-in."),
                "Make standard",
            ),
            Ask::Disable(true) => (
                format!("Disable {full_name}'s account?"),
                String::from("It does not sign in until it is enabled again. Its files stay as they are."),
                "Disable",
            ),
            Ask::Disable(false) => {
                (format!("Enable {full_name}'s account?"), String::from("It signs in again."), "Enable")
            }
            Ask::Remove => (
                format!("Remove {full_name}'s account?"),
                String::from("It signs in no more. Its files are deleted with it, unless you keep them."),
                "Remove",
            ),
            Ask::Password => (
                format!("Set {full_name}'s password"),
                String::from("It signs in with this password from now on."),
                "Set password",
            ),
        };
        let mut h = 230;
        if ask == Ask::Password {
            h += 84;
        }
        if ask == Ask::Remove {
            h += 40;
        }
        if has_password {
            h += 42;
        }
        ui.modal(480, h, |ui, card| {
            let t = ui.theme().clone();
            let inner = card.inset(24, 20, 24, 20);
            ui.heading(Rect::new(inner.x, inner.y, inner.w, 26), &title);
            if let Some(f) = focus {
                ui.focus_text_input(f);
            }
            let used =
                ui.paragraph(Rect::new(inner.x, inner.y + 36, inner.w, 44), &text, t.font_size - 0.5, t.text_dim);
            let mut y = inner.y + 36 + used.max(20) + 16;
            let (lw, fw) = (130, inner.w - 130);
            let mut order: Vec<&str> = Vec::new();
            let mut focused = None;
            let mut field = |ui: &mut Ui,
                             y: &mut i32,
                             label: &str,
                             id: &'static str,
                             value: &mut String,
                             hint: &str| {
                ui.label(Rect::new(inner.x, *y, lw, 34), label, Font::Regular, t.font_size, t.text_dim, Align::Left);
                let resp = ui.password_input(Rect::new(inner.x + lw, *y, fw, 34), id, value, hint, false);
                *y += 42;
                if resp.focused {
                    focused = Some(id);
                }
                resp.submitted
            };
            let mut submitted = false;
            if ask == Ask::Password {
                order.extend(["change-new", "change-confirm"]);
                let hint = format!("At least {MIN_PASSWORD} characters");
                submitted |= field(ui, &mut y, "New password", "change-new", new, &hint);
                submitted |= field(ui, &mut y, "Confirm", "change-confirm", confirm, "The new password again");
            }
            if ask == Ask::Remove {
                let label = format!("Keep its files, in your home's {REMOVED_ACCOUNTS}");
                ui.checkbox(Rect::new(inner.x, y, inner.w, 30), &label, keep_files);
                y += 40;
            }
            if has_password {
                order.push("change-mine");
                submitted |= field(ui, &mut y, "Your password", "change-mine", mine, "Yours, to allow it");
            }
            if let Some(f) = focused
                && ui.input.key(keys::TAB)
                && let Some(i) = order.iter().position(|o| *o == f)
            {
                ui.focus_text_input(order[(i + 1) % order.len()]);
            }
            let problem = (ask == Ask::Password).then(|| password_problem(new, confirm)).flatten();
            let problem = problem.or_else(|| (ask == Ask::Password && new.is_empty()).then(String::new));
            if let Some(text) = error.clone().or(problem.clone().filter(|p| !p.is_empty())) {
                ui.paragraph(Rect::new(inner.x, y, inner.w, 40), &text, t.font_size - 1.0, t.warning);
            }
            let ready = !busy && problem.is_none();
            let by = card.bottom() - 58;
            if ui.button(Rect::new(inner.right() - 150 - 10 - 100, by, 100, 36), "Cancel") || ui.input.key(keys::ESC) {
                return Outcome::Cancelled;
            }
            let danger = matches!(ask, Ask::Remove | Ask::Disable(true));
            let kind = match (ready, danger) {
                (false, _) => ButtonKind::Secondary,
                (true, true) => ButtonKind::Danger,
                (true, false) => ButtonKind::Primary,
            };
            let label = if busy { "Saving\u{2026}" } else { button };
            if (ui.button_full(Rect::new(inner.right() - 150, by, 150, 36), None, label, kind) || submitted) && ready {
                *error = None;
                let authorization = core::mem::take(mine);
                let (request, change) = match ask {
                    Ask::Kind(kind) => (AccountsRequest::SetKind { authorization, uid, kind }, Change::Kind),
                    Ask::Disable(disabled) => {
                        (AccountsRequest::SetDisabled { authorization, uid, disabled }, Change::Disabled)
                    }
                    Ask::Remove => {
                        (AccountsRequest::Remove { authorization, uid, keep_files: *keep_files }, Change::Remove)
                    }
                    Ask::Password => {
                        confirm.zeroize();
                        let new = core::mem::take(new);
                        (AccountsRequest::SetPassword { uid, authorization, new }, Change::Password)
                    }
                };
                println!("users: {} the account of user {uid}", button.to_lowercase());
                return Outcome::Sent(request, change);
            }
            Outcome::Open
        })
    }
}

/// What a dialog came to in a frame.
enum Outcome {
    Open,
    Cancelled,
    Sent(AccountsRequest, Change),
}

/// What is wrong with a new password typed twice, if anything.
fn password_problem(new: &str, confirm: &str) -> Option<String> {
    if new.is_empty() && confirm.is_empty() {
        None
    } else if let Err(e) = accounts::password::acceptable(new) {
        Some(e.to_string())
    } else if new != confirm {
        Some("The two new passwords are not the same.".into())
    } else {
        None
    }
}

/// An account's badge: the accent's gradient for an administrator's, grey
/// for a standard one's, with the user's glyph.
fn badge_of(ui: &mut Ui, r: Rect, kind: Kind) {
    let t = ui.theme().clone();
    let (top, bottom) =
        if kind == Kind::Administrator { (t.accent, t.accent2) } else { (Color::hex(0x6E6E7A), Color::hex(0x45454F)) };
    ui.canvas.fill_rounded_rect_gradient(r, r.w as f32 / 2.0, top, bottom);
    ui.icon(r, Icon::User, r.w as f32 * 0.46, Color::WHITE);
}

/// A line of what was done (`ok`) or what is wrong, at `x`, `w` wide, from
/// `y`, which moves below it.
fn note(ui: &mut Ui, x: i32, y: &mut i32, w: i32, ok: bool, text: &str) {
    let t = ui.theme().clone();
    let (icon, color) = if ok { (Icon::Check, t.success) } else { (Icon::Warning, t.warning) };
    ui.icon(Rect::new(x, *y, 20, 24), icon, 16.0, color);
    let used = ui.paragraph(Rect::new(x + 28, *y + 3, w - 28, 48), text, t.font_size - 0.5, t.text);
    *y += used.max(24) + 12;
}
