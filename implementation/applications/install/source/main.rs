// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Install Veda: puts the Veda that is running on a disk of the computer,
//! beside the systems already there or in their place
//! ([Installing](../../../../documentation/INSTALLING.md)).
//!
//! The window shows each disk as it is and as it would be, and the ways
//! Veda can go on it, with the reason for each way it cannot. It proposes
//! only what loses nothing (its library, `library.rs`, tested on the host,
//! decides that and what it says); a disk is changed after a question
//! that says what happens to it, and one that is erased only after the
//! person has said in so many words that they know. The installer
//! service does the work (`proto::installer`), and goes on with it if
//! this window is closed.
//!
//! It runs where Veda was started to be installed (the boot menu's
//! *Install Veda*), which starts it by itself. Elsewhere there is no
//! installer, and it says how to get there.
//!
//! Whoever wants their files encrypted turns that on, and chooses the
//! password that the computer then asks for as it starts. The window keeps
//! it until Veda is installed, for another try if one fails, and wipes it.
//!
//! Everything works from the keyboard: Up and Down choose the way, Left
//! and Right the room for Veda, Tab the disk, F to put Veda first or not,
//! E to encrypt the files or not, Enter goes on, Esc goes back.

use encryption::password::{self, MOST};
use install::{
    Confirmation, Way, confirmation, disk_name, finished, legend, makes_home, picture, size, stage_text, ways,
};
use proto::input::keys;
use proto::installer::{Disk, Failure, InstallError, Mode, Outcome, Owner, Part, Progress, Stage, installer};
use proto::password::Password;
use ui::{Align, App, ButtonKind, Color, Font, Icon, Rect, Ui, WindowSpec};
use zeroize::Zeroizing;

/// How long the installer may take to answer: it reads every disk before
/// it does.
const ANSWER_NS: u64 = 60_000_000_000;
/// How long the installer may take to appear where Veda was started to be
/// installed, and how often it is looked for.
const APPEAR_NS: u64 = 30_000_000_000;
const LOOK_NS: u64 = 300_000_000;
/// How often an installation under way is asked how far it is.
const POLL_NS: u64 = 250_000_000;

/// The argument the system starts the application with where Veda was
/// started to be installed.
const INSTALLING: &str = "installing";

/// What the window shows.
enum Page {
    /// Looking for the installer, since `since`; then reading the disks
    /// (`reading`), which takes a moment a frame is drawn before.
    Looking {
        since: u64,
        reading: bool,
    },
    /// Veda was not started to be installed.
    Elsewhere,
    Choose,
    Installing,
    Done(Outcome),
    Failed(Failure),
}

/// A question over the window.
enum Dialog {
    Confirm { asked: Confirmation, understood: bool },
    Password(Typed),
    Message { title: &'static str, text: String },
}

/// A password that is being chosen, typed twice.
struct Typed {
    password: Zeroizing<String>,
    again: Zeroizing<String>,
    /// Whether the first field still has to be given the keyboard.
    is_new: bool,
}

impl Typed {
    fn new() -> Typed {
        // Room for all of it from the start: a text that outgrows its
        // memory leaves a copy there.
        let text = || Zeroizing::new(String::with_capacity(2 * MOST));
        Typed { password: text(), again: text(), is_new: true }
    }
}

struct Install {
    service: Option<installer::Client>,
    /// Whether the system started the application to install.
    expected: bool,
    page: Page,
    disks: Vec<Disk>,
    /// The disk chosen, the way, the room for Veda beside what is there,
    /// and whether the computer starts Veda first.
    disk: Option<usize>,
    mode: Option<Mode>,
    space: u64,
    first: bool,
    /// What the files are to be encrypted with, if they are to be.
    password: Option<Zeroizing<String>>,
    /// What the disk would hold, and for which choice that was asked.
    after: Option<Vec<Part>>,
    after_of: Option<(usize, Mode, u64)>,
    dialog: Option<Dialog>,
    progress: Progress,
    next_poll: u64,
    restarting: bool,
    /// Whether the disks have been looked at before (or an installation
    /// followed), in this window.
    looked: bool,
    /// Whether the page has the keyboard this frame: not while a question
    /// is open over it.
    keyboard: bool,
}

/// The colour of a part of a disk's picture, by whose it is.
fn colour(owner: Owner, new: bool) -> Color {
    let colour = match owner {
        Owner::Free => Color::hex(0x3A3A44),
        Owner::Firmware => Color::hex(0x8A8A98),
        Owner::Windows => Color::hex(0x3B9BEB),
        Owner::Linux => Color::hex(0xE9892B),
        Owner::Apple => Color::hex(0xC8C8D2),
        Owner::Veda => Color::hex(0x8B5CF6),
        Owner::Other => Color::hex(0x5F8B74),
    };
    if new { colour.shade(0.12) } else { colour }
}

impl Install {
    fn new(expected: bool) -> Install {
        Install {
            service: None,
            expected,
            page: Page::Looking { since: 0, reading: false },
            disks: Vec::new(),
            disk: None,
            mode: None,
            space: 0,
            first: true,
            password: None,
            after: None,
            after_of: None,
            dialog: None,
            progress: Progress::idle(),
            next_poll: 0,
            restarting: false,
            looked: false,
            keyboard: true,
        }
    }

    fn connect() -> Option<installer::Client> {
        let service = installer::Client::new(proto::connect(installer::NAME).ok()?);
        service.set_timeout(ANSWER_NS);
        Some(service)
    }

    /// Whether `key` was pressed for the page: a press of its own, as a
    /// key held on one page must not go on to answer the next, which may
    /// be the one that writes the disk or restarts the computer.
    fn key(&self, ui: &Ui, key: u16) -> bool {
        self.keyboard && ui.input.pressed(key)
    }

    /// Whether the person is asked which system the computer starts
    /// first: where it will have another beside Veda, on the disk chosen
    /// (unless that is erased) or on another disk.
    fn asks_order(&self) -> bool {
        let beside = self.chosen().is_some_and(|disk| disk.systems.iter().any(|name| name != "Veda"));
        beside && self.mode != Some(Mode::Whole) || self.disks.len() > 1
    }

    /// Whether Veda is to start first: as the person chose where they
    /// were asked, and where Veda is the only system, as it must.
    fn starts_first(&self) -> bool {
        self.first || !self.asks_order()
    }

    /// The disk chosen.
    fn chosen(&self) -> Option<&Disk> {
        self.disks.get(self.disk?)
    }

    /// Chooses disk `index`, with the way and the room proposed for it.
    fn choose(&mut self, index: usize) {
        let Some(disk) = self.disks.get(index) else { return };
        self.disk = Some(index);
        self.mode = install::proposed(disk);
        self.space = disk.beside.as_ref().map_or(0, install::proposed_space);
        self.after = None;
        self.after_of = None;
    }

    /// Reads the computer's disks, or says why they cannot be read.
    fn read_disks(&mut self) {
        let Some(service) = &self.service else { return };
        // An installation that was begun before this window opened is
        // followed from where it is. One that failed or was stopped is
        // shown once, to a window that has not shown it: from then on the
        // disks are looked at again, for another try.
        let first_look = !core::mem::replace(&mut self.looked, true);
        if let Ok(progress) = service.progress()
            && match progress.stage {
                Stage::Idle => false,
                Stage::Failed => first_look,
                _ => true,
            }
        {
            self.progress = progress;
            self.next_poll = 0;
            self.page = Page::Installing;
            return;
        }
        match service.disks() {
            Ok(Ok(disks)) => {
                println!("{} disk(s) to install on", disks.len());
                self.disks = disks;
                self.disk = None;
                self.mode = None;
                if let Some(index) = install::proposed_disk(&self.disks) {
                    self.choose(index);
                }
                self.page = Page::Choose;
            }
            Ok(Err(failure)) => {
                println!("the disks cannot be read: {failure}");
                self.page = Page::Failed(failure);
            }
            Err(e) => self.page = Page::Failed(unanswered(&e)),
        }
    }

    /// Asks what the chosen disk would hold, if the choice changed since
    /// it was last asked.
    fn preview(&mut self, ui: &mut Ui) {
        let (Some(index), Some(mode)) = (self.disk, self.mode) else {
            self.after = None;
            self.after_of = None;
            return;
        };
        if self.after_of == Some((index, mode, self.space)) {
            return;
        }
        self.after_of = Some((index, mode, self.space));
        // The picture is drawn anew with what is learnt here.
        ui.repaint();
        let (Some(service), Some(disk)) = (&self.service, self.disks.get(index)) else { return };
        if !ways(disk).iter().any(|way| way.mode == mode && way.offered) {
            self.after = None;
            return;
        }
        self.after = match service.preview(install::request(disk, mode, self.space, self.starts_first())) {
            Ok(Ok(parts)) => Some(parts),
            // The disk is not as it was shown: it is read again.
            Ok(Err(failure)) if failure.error == InstallError::Changed => {
                self.page = Page::Looking { since: 0, reading: false };
                None
            }
            Ok(Err(failure)) => {
                println!("no picture of the disk with Veda: {failure}");
                None
            }
            Err(e) => {
                println!("no picture of the disk with Veda: {e}");
                None
            }
        };
    }

    /// Turns the encryption of the files on, for which the person chooses a
    /// password first, or off.
    fn encrypt(&mut self, on: bool) {
        self.password = None;
        if on {
            self.dialog = Some(Dialog::Password(Typed::new()));
        } else {
            println!("the files will not be encrypted");
        }
    }

    /// Begins the installation the person confirmed.
    fn start(&mut self) {
        let (Some(service), Some(disk), Some(mode)) = (&self.service, self.chosen(), self.mode) else { return };
        println!("asking for Veda on {} ({mode:?})", disk.id);
        let password = self.password.as_ref().filter(|_| makes_home(mode)).map(|password| Password::new(password));
        let password = match password.transpose() {
            Ok(password) => password,
            Err(e) => {
                let why = format!("There is too little memory to encrypt your files ({e}). Nothing was changed.");
                self.page = Page::Failed(Failure::new(InstallError::Unavailable, why));
                return;
            }
        };
        match service.start(install::request(disk, mode, self.space, self.starts_first()), password) {
            Ok(Ok(())) => {
                self.progress = Progress { stage: Stage::Preparing, stoppable: true, ..Progress::idle() };
                self.next_poll = 0;
                self.looked = true;
                self.page = Page::Installing;
            }
            Ok(Err(failure)) if failure.error == InstallError::Changed => {
                self.dialog = Some(Dialog::Message {
                    title: "The disk has changed",
                    text: String::from("The disk is no longer as it was shown. Look at it again, and choose anew."),
                });
                self.page = Page::Looking { since: 0, reading: false };
            }
            Ok(Err(failure)) => self.page = Page::Failed(failure),
            Err(e) => self.page = Page::Failed(unanswered(&e)),
        }
    }

    /// Asks the installation how far it is.
    fn poll(&mut self, ui: &mut Ui) {
        let now = ui.now();
        if now >= self.next_poll {
            self.next_poll = now + POLL_NS;
            if let Some(Ok(progress)) = self.service.as_ref().map(|service| service.progress()) {
                self.progress = progress;
            }
            match (self.progress.stage, self.progress.outcome.take(), self.progress.failure.take()) {
                (Stage::Done, Some(outcome), _) => {
                    println!("Veda is installed");
                    self.password = None;
                    self.page = Page::Done(outcome);
                }
                (Stage::Failed, _, Some(failure)) => {
                    println!("Veda was not installed: {failure}");
                    self.page = Page::Failed(failure);
                }
                _ => {}
            }
        }
        ui.repaint_at(self.next_poll);
    }

    fn restart(&mut self) {
        let Some(service) = &self.service else { return };
        self.restarting = true;
        println!("asking for the computer to start again");
        if let Ok(Err(failure)) | Err(failure) = service.restart().map_err(|e| unanswered(&e)) {
            self.restarting = false;
            self.dialog = Some(Dialog::Message { title: "The computer did not restart", text: failure.to_string() });
        }
    }

    /// The page's title and what stands under it.
    fn head(ui: &mut Ui, area: Rect, title: &str, text: &str) -> i32 {
        let t = ui.theme().clone();
        ui.label(Rect::new(area.x, area.y, area.w, 36), title, Font::Bold, t.title_size, t.text, Align::Left);
        let used = ui.paragraph(Rect::new(area.x, area.y + 46, area.w, 80), text, t.font_size, t.text_dim);
        area.y + 46 + used + 18
    }

    /// A disk's picture: its parts in their colours.
    fn bar(ui: &mut Ui, r: Rect, parts: &[Part]) {
        let t = ui.theme().clone();
        ui.canvas.fill_rounded_rect(r, t.radius, t.control);
        ui.canvas.save();
        ui.canvas.clip_to(r);
        for stretch in picture(parts) {
            let x = r.x + (stretch.start * r.w as f32) as i32;
            let end = r.x + ((stretch.start + stretch.width) * r.w as f32) as i32;
            // A hair of the background between the parts.
            let part = Rect::new(x, r.y, (end - x - 1).max(1), r.h);
            ui.canvas.fill_rect(part, colour(stretch.owner, stretch.new));
            if stretch.new {
                ui.canvas.fill_rect(Rect::new(part.x, part.bottom() - 3, part.w, 3), Color::WHITE.with_alpha(170));
            }
        }
        ui.canvas.restore();
        ui.canvas.stroke_rounded_rect(r, t.radius, 1.0, t.border_strong);
    }

    /// What a picture's colours are, in lines of `area`; returns where
    /// they end.
    fn colours(ui: &mut Ui, area: Rect, parts: &[Part]) -> i32 {
        let t = ui.theme().clone();
        let (mut x, mut y) = (area.x, area.y);
        for line in legend(parts) {
            let text = format!("{}  {}", line.label, size(line.size));
            let width = ui.measure(&text, Font::Regular, t.small_size) as i32 + 34;
            if x + width > area.right() && x > area.x {
                x = area.x;
                y += 22;
            }
            ui.canvas.fill_rounded_rect(Rect::new(x, y + 5, 12, 12), 3.0, colour(line.owner, line.new));
            let ink = if line.new { t.text } else { t.text_dim };
            ui.label(Rect::new(x + 18, y, width - 18, 22), &text, Font::Regular, t.small_size, ink, Align::Left);
            x += width;
        }
        y + 22
    }

    /// A choice among several: a ring, filled for the one chosen.
    fn option(ui: &mut Ui, r: Rect, label: &str, title: &str, detail: &str, chosen: bool, offered: bool) -> bool {
        let t = ui.theme().clone();
        let id = ui.id(label);
        let response = ui.interact(id, r);
        if chosen {
            ui.canvas.fill_rounded_rect(r, t.radius, t.selection);
        } else if response.hovered && offered {
            ui.canvas.fill_rounded_rect(r, t.radius, t.control);
        }
        let (cx, cy) = (r.x as f32 + 20.0, r.y as f32 + 20.0);
        ui.canvas.fill_circle(cx, cy, 8.0, if offered { t.border_strong } else { t.border });
        ui.canvas.fill_circle(cx, cy, 6.5, if chosen { t.selection.with_alpha(255) } else { t.bg });
        if chosen {
            ui.canvas.fill_circle(cx, cy, 4.0, t.accent);
        }
        let ink = if offered { t.text } else { t.text_faint };
        ui.label(Rect::new(r.x + 40, r.y + 8, r.w - 52, 24), title, Font::Bold, t.font_size, ink, Align::Left);
        let dim = if offered { t.text_dim } else { t.text_faint };
        ui.paragraph(Rect::new(r.x + 40, r.y + 32, r.w - 52, r.h - 34), detail, t.small_size, dim);
        response.clicked && offered
    }

    /// The page where the disk and the way are chosen.
    fn choosing(&mut self, ui: &mut Ui, area: Rect) {
        let t = ui.theme().clone();
        let mut y = Install::head(
            ui,
            area,
            "Install Veda",
            "Choose where Veda goes. Nothing on the computer is changed until you have confirmed it.",
        );
        if self.disks.is_empty() {
            ui.paragraph(
                Rect::new(area.x, y, area.w, 80),
                "Veda found no disk to install on. It installs on NVMe disks (the solid-state disks of PCs of the \
                 last years); disks on other connections it does not write to yet.",
                t.font_size,
                t.text,
            );
            return;
        }

        // The disks, if there is a choice of them.
        if self.disks.len() > 1 {
            let mut picked = None;
            for (index, disk) in self.disks.iter().enumerate() {
                let r = Rect::new(area.x, y, area.w, 40);
                let holds = match disk.systems.as_slice() {
                    [] => String::from("no system Veda knows"),
                    systems => install::listed(systems),
                };
                let title = disk_name(disk);
                if Install::option(ui, r, &format!("disk {index}"), &title, &holds, self.disk == Some(index), true) {
                    picked = Some(index);
                }
                y += 44;
            }
            if let Some(index) = picked
                && self.disk != Some(index)
            {
                self.choose(index);
                ui.repaint();
            }
            y += 6;
        }
        let Some(index) = self.disk else {
            ui.paragraph(Rect::new(area.x, y, area.w, 40), "Choose the disk Veda goes on.", t.font_size, t.text_dim);
            return;
        };
        let disk = self.disks[index].clone();

        // The disk as it is, and as it would be.
        if self.disks.len() == 1 {
            let name = disk_name(&disk);
            ui.label(Rect::new(area.x, y, area.w, 22), &name, Font::Bold, t.font_size, t.text, Align::Left);
            y += 28;
        }
        let shown = self.after.clone().unwrap_or_else(|| disk.parts.clone());
        let label = if self.after.is_some() { "With Veda" } else { "Now" };
        ui.label(Rect::new(area.x, y, 80, 26), label, Font::Regular, t.small_size, t.text_dim, Align::Left);
        Install::bar(ui, Rect::new(area.x + 80, y, area.w - 80, 26), &shown);
        y = Install::colours(ui, Rect::new(area.x + 80, y + 32, area.w - 80, 44), &shown) + 10;

        // The ways.
        let offered = ways(&disk);
        let mut picked = None;
        for way in &offered {
            let beside = way.mode == Mode::Beside && self.mode == Some(Mode::Beside) && way.offered;
            let height = if beside { 96 } else { 58 };
            let r = Rect::new(area.x, y, area.w, height);
            let chosen = self.mode == Some(way.mode);
            if Install::option(ui, r, &format!("way {:?}", way.mode), &way.title, &way.detail, chosen, way.offered) {
                picked = Some(way.mode);
            }
            if beside && let Some(room) = &disk.beside {
                let mut at = install::fraction_of(room, self.space);
                let slider = Rect::new(r.x + 40, r.y + 62, r.w - 220, 26);
                if ui.slider(slider, "room for Veda", &mut at, 0.0, 1.0) {
                    self.space = install::space_at(room, at);
                }
                let text = format!("{} for Veda", size(self.space));
                let beside = Rect::new(slider.right() + 14, slider.y, 150, 26);
                ui.label(beside, &text, Font::Bold, t.font_size, t.text, Align::Left);
            }
            y += height + 4;
        }
        if let Some(mode) = picked
            && self.mode != Some(mode)
        {
            self.mode = Some(mode);
            ui.repaint();
        }
        y += 6;

        // How the computer starts afterwards.
        if self.asks_order() {
            let label = "Start Veda first, with a menu to choose the other systems";
            ui.checkbox(Rect::new(area.x, y, area.w, 26), label, &mut self.first);
            y += 32;
        }
        if disk.bitlocker && self.mode != Some(Mode::Whole) {
            ui.icon(Rect::new(area.x, y, 22, 22), Icon::Warning, 18.0, t.warning);
            ui.paragraph(
                Rect::new(area.x + 30, y + 2, area.w - 30, 44),
                "Windows on this disk is encrypted with BitLocker. Once the computer starts differently, Windows may \
                 ask for its recovery key: have it at hand before you go on (aka.ms/myrecoverykey).",
                t.small_size,
                t.text,
            );
        }

        // Go on.
        let chosen = self.mode.and_then(|mode| offered.iter().find(|way| way.mode == mode && way.offered).cloned());
        let button = Rect::new(area.right() - 150, area.bottom() - 40, 150, 40);
        if chosen.as_ref().is_some_and(|way| makes_home(way.mode)) {
            self.encryption(ui, Rect::new(area.x, area.bottom() - 60, button.x - area.x - 24, 60));
        }
        match &chosen {
            Some(way) => {
                let erases = way.mode == Mode::Whole && install::holds_something(&disk);
                let kind = if erases { ButtonKind::Danger } else { ButtonKind::Primary };
                let label = if erases { "Erase…" } else { "Install…" };
                if ui.button_full(button, None, label, kind) || self.key(ui, keys::ENTER) {
                    self.ask(&disk, way);
                    ui.repaint();
                }
            }
            None => {
                let hint = "Choose how Veda is installed.";
                let r = Rect::new(area.x, button.y, area.w, 40);
                ui.label(r, hint, Font::Regular, t.font_size, t.text_faint, Align::Right);
            }
        }
        self.keys(ui, &disk, &offered);
    }

    /// The switch that has the files encrypted, and what comes with it.
    fn encryption(&mut self, ui: &mut Ui, r: Rect) {
        let t = ui.theme().clone();
        let mut on = self.password.is_some() || matches!(self.dialog, Some(Dialog::Password(_)));
        if ui.toggle(Rect::new(r.x, r.y, 42, 22), "encrypt", &mut on) {
            self.encrypt(on);
            ui.repaint();
        }
        let (x, w) = (r.x + 54, r.w - 54);
        ui.label(Rect::new(x, r.y, w, 22), "Encrypt my files", Font::Bold, t.font_size, t.text, Align::Left);
        ui.paragraph(
            Rect::new(x, r.y + 24, w, r.h - 24),
            "You type a password each time the computer starts. Without it nobody can read your files, not even you.",
            t.small_size,
            t.text_dim,
        );
    }

    /// Opens the question before `disk` is changed the way `way`.
    fn ask(&mut self, disk: &Disk, way: &Way) {
        let asked = confirmation(disk, way.mode, self.space);
        println!("asked: {}", asked.title);
        self.dialog = Some(Dialog::Confirm { asked, understood: false });
    }

    /// The keyboard, where the disk and the way are chosen.
    fn keys(&mut self, ui: &mut Ui, disk: &Disk, offered: &[Way]) {
        let ways: Vec<Mode> = offered.iter().filter(|way| way.offered).map(|way| way.mode).collect();
        let at = self.mode.and_then(|mode| ways.iter().position(|&way| way == mode));
        let mut changed = true;
        if self.key(ui, keys::DOWN) {
            self.mode = ways.get(at.map_or(0, |at| (at + 1).min(ways.len().saturating_sub(1)))).copied().or(self.mode);
        } else if self.key(ui, keys::UP) {
            self.mode = ways.get(at.map_or(0, |at| at.saturating_sub(1))).copied().or(self.mode);
        } else if self.key(ui, keys::TAB) && self.disks.len() > 1 {
            self.choose((self.disk.map_or(0, |index| index + 1)) % self.disks.len());
        } else if self.key(ui, keys::F) && self.asks_order() {
            self.first = !self.first;
        } else if self.key(ui, keys::E) && self.mode.is_some_and(makes_home) {
            self.encrypt(self.password.is_none());
        } else if let (Some(room), Some(Mode::Beside)) = (&disk.beside, self.mode)
            && (self.key(ui, keys::LEFT) || self.key(ui, keys::RIGHT))
        {
            let step = if self.key(ui, keys::LEFT) { -0.05 } else { 0.05 };
            self.space = install::space_at(room, (install::fraction_of(room, self.space) + step).clamp(0.0, 1.0));
        } else {
            changed = false;
        }
        if changed {
            if let Some(mode) = self.mode {
                println!("chosen: {mode:?}, {} for Veda, first: {}", size(self.space), self.starts_first());
            }
            ui.repaint();
        }
    }

    /// The page of an installation under way.
    fn installing(&mut self, ui: &mut Ui, area: Rect) {
        self.poll(ui);
        ui.keep_awake(true);
        let t = ui.theme().clone();
        let progress = self.progress.clone();
        let y = Install::head(ui, area, "Installing Veda", stage_text(progress.stage));
        let part = install::done_fraction(progress.stage, progress.done, progress.total);
        ui.progress(Rect::new(area.x, y + 6, area.w, 10), part);
        if matches!(progress.stage, Stage::Copying | Stage::Checking) && progress.total > 0 {
            let text = format!("{} of {}", size(progress.done.min(progress.total)), size(progress.total));
            let r = Rect::new(area.x, y + 24, area.w, 22);
            ui.label(r, &text, Font::Regular, t.small_size, t.text_dim, Align::Left);
        }
        ui.paragraph(
            Rect::new(area.x, y + 60, area.w, 60),
            "Keep the computer on, and on mains power if it is a laptop. You can go on trying Veda meanwhile.",
            t.font_size,
            t.text_dim,
        );
        let button = Rect::new(area.right() - 150, area.bottom() - 40, 150, 40);
        if progress.stoppable {
            if ui.button(button, "Stop") || self.key(ui, keys::ESC) {
                println!("asking for the installation to stop");
                if let Some(service) = &self.service {
                    let _ = service.cancel();
                }
            }
        } else if progress.stage == Stage::Finishing {
            let r = Rect::new(area.x, button.y, area.w, 40);
            ui.label(r, "It cannot be stopped any more.", Font::Regular, t.font_size, t.text_faint, Align::Right);
        }
    }

    /// The page once Veda is installed.
    fn done(&mut self, ui: &mut Ui, area: Rect, outcome: &Outcome) {
        ui.keep_awake(false);
        let t = ui.theme().clone();
        let mut y = Install::head(ui, area, "Veda is installed", "");
        ui.icon(Rect::new(area.x, y - 14, 28, 28), Icon::Check, 26.0, t.success);
        let mut first = true;
        for line in finished(outcome) {
            let x = if first { area.x + 40 } else { area.x };
            let r = Rect::new(x, y - 10, area.right() - x, 90);
            y += ui.paragraph(r, &line, t.font_size, if first { t.text } else { t.text_dim }) + 16;
            first = false;
        }
        let button = Rect::new(area.right() - 190, area.bottom() - 40, 190, 40);
        if self.restarting {
            ui.label(button, "Restarting…", Font::Regular, t.font_size, t.text_dim, Align::Right);
        } else if ui.button_full(button, Some(Icon::Restart), "Restart now", ButtonKind::Primary)
            || self.key(ui, keys::ENTER)
        {
            self.restart();
            ui.repaint();
        }
    }

    /// The page of an installation that did not come about.
    fn failed(&mut self, ui: &mut Ui, area: Rect, failure: &Failure) {
        ui.keep_awake(false);
        let t = ui.theme().clone();
        let title = if failure.error == InstallError::Cancelled { "Stopped" } else { "Veda was not installed" };
        let mut reason = failure.error.to_string();
        if let Some(first) = reason.get_mut(..1) {
            first.make_ascii_uppercase();
        }
        let y = Install::head(ui, area, title, &format!("{reason}."));
        ui.paragraph(Rect::new(area.x, y, area.w, 160), &failure.detail, t.font_size, t.text);
        let button = Rect::new(area.right() - 190, area.bottom() - 40, 190, 40);
        let again = !matches!(failure.error, InstallError::Denied | InstallError::Unavailable);
        if again && (ui.button(button, "Look at the disks again") || self.key(ui, keys::ENTER)) {
            self.page = Page::Looking { since: 0, reading: false };
            ui.repaint();
        }
    }

    /// The question for the password of the files: whether it is taken, once
    /// there is an answer.
    fn choosing_password(ui: &mut Ui, typed: &mut Typed) -> Option<bool> {
        const FIELDS: [&str; 2] = ["password", "again"];
        ui.modal(500, 282, |ui, card| {
            let t = ui.theme().clone();
            let inner = card.inset(24, 20, 24, 20);
            ui.heading(Rect::new(inner.x, inner.y, inner.w, 26), "Choose a password for your files");
            ui.paragraph(
                Rect::new(inner.x, inner.y + 36, inner.w, 44),
                "Veda asks for it each time the computer starts. If you forget it, your files are lost.",
                t.font_size,
                t.text_dim,
            );
            if core::mem::take(&mut typed.is_new) {
                ui.focus_text_input(FIELDS[0]);
            }
            let mut y = inner.y + 88;
            let mut field = |ui: &mut Ui, label: &str, id: &str, text: &mut String| {
                ui.label(Rect::new(inner.x, y, 110, 34), label, Font::Regular, t.font_size, t.text_dim, Align::Left);
                let field = ui.secret_input(Rect::new(inner.x + 110, y, inner.w - 110, 34), id, text, "");
                // One more than a password can have, to be told of it.
                while text.len() > MOST + 1 {
                    text.pop();
                }
                y += 42;
                field
            };
            let first = field(ui, "Password", FIELDS[0], &mut typed.password);
            let second = field(ui, "Once more", FIELDS[1], &mut typed.again);
            if first.submitted || ui.input.key(keys::TAB) {
                ui.focus_text_input(FIELDS[usize::from(first.focused)]);
            }
            let hint = password::hint(&typed.password, &typed.again);
            if let Some(hint) = &hint {
                let ink = if hint.is_mistake { t.warning } else { t.text_dim };
                let r = Rect::new(inner.x + 110, y, inner.w - 110, 20);
                ui.label(r, &hint.text, Font::Regular, t.small_size, ink, Align::Left);
            }
            let cancel = Rect::new(inner.right() - 100, inner.bottom() - 36, 100, 36);
            let take = Rect::new(cancel.x - 160, cancel.y, 150, 36);
            let kind = if hint.is_none() { ButtonKind::Primary } else { ButtonKind::Secondary };
            let is_asked = ui.button_full(take, None, "Use password", kind) || second.submitted;
            if ui.button(cancel, "Cancel") || ui.input.key(keys::ESC) {
                return Some(false);
            }
            (is_asked && hint.is_none()).then_some(true)
        })
    }

    /// The question over the window, if one is open.
    fn dialogs(&mut self, ui: &mut Ui) {
        let Some(dialog) = &mut self.dialog else { return };
        let answer = match dialog {
            Dialog::Message { title, text } => ui.message_box(title, text, &["OK"]).map(|_| false),
            Dialog::Password(typed) => Install::choosing_password(ui, typed),
            Dialog::Confirm { asked, .. } if !asked.erases => {
                ui.message_box(&asked.title, &asked.text, &[asked.action, "Cancel"]).map(|picked| picked == 0)
            }
            // A disk is erased by who has said they know it: the button is
            // there once the box is ticked (Space ticks it).
            Dialog::Confirm { asked, understood } => ui.modal(500, 250, |ui, card| {
                let t = ui.theme().clone();
                let inner = card.inset(24, 20, 24, 20);
                ui.heading(Rect::new(inner.x, inner.y, inner.w, 26), &asked.title);
                ui.paragraph(Rect::new(inner.x, inner.y + 38, inner.w, 70), &asked.text, t.font_size, t.text);
                let tick = Rect::new(inner.x, inner.y + 116, inner.w, 26);
                ui.checkbox(tick, "I know that this cannot be undone", understood);
                if ui.input.key(keys::SPACE) {
                    *understood = !*understood;
                    ui.repaint();
                }
                let cancel = Rect::new(inner.right() - 100, inner.bottom() - 36, 100, 36);
                let go = Rect::new(cancel.x - 180, cancel.y, 170, 36);
                let mut answer = None;
                if *understood {
                    if ui.button_full(go, None, asked.action, ButtonKind::Danger) || ui.input.pressed(keys::ENTER) {
                        answer = Some(true);
                    }
                } else {
                    ui.canvas.fill_rounded_rect(go, t.radius, t.control);
                    ui.label(go, asked.action, Font::Bold, t.font_size, t.text_faint, Align::Center);
                }
                if ui.button(cancel, "Cancel") || ui.input.key(keys::ESC) {
                    answer = Some(false);
                }
                answer
            }),
        };
        let Some(go) = answer else { return };
        ui.repaint();
        match self.dialog.take() {
            Some(Dialog::Confirm { .. }) if go => self.start(),
            Some(Dialog::Password(typed)) if go => {
                println!("the files will be encrypted");
                self.password = Some(typed.password);
            }
            _ => {}
        }
    }
}

/// The installer did not answer.
fn unanswered(e: &ipc::IpcError) -> Failure {
    Failure::new(InstallError::Unavailable, format!("The installer did not answer ({e})."))
}

impl App for Install {
    fn update(&mut self, ui: &mut Ui) {
        let area = ui.rect().inset(36, 28, 36, 28);
        let dialog_at_start = self.dialog.is_some();
        // The keyboard is the page's, or the question's over it.
        self.keyboard = !dialog_at_start;
        match &self.page {
            Page::Looking { since, reading } => {
                let (since, reading, now) = (*since, *reading, ui.now());
                let t = ui.theme().clone();
                ui.spinner(area.x + 12, area.y + 18, 10.0);
                let r = Rect::new(area.x + 36, area.y, area.w - 36, 36);
                ui.label(r, "Looking at the computer's disks…", Font::Regular, t.heading_size, t.text, Align::Left);
                if self.service.is_none() {
                    self.service = Install::connect();
                }
                if self.service.is_some() && reading {
                    self.read_disks();
                    ui.repaint();
                } else if self.service.is_some() {
                    // A frame says what is going on before the disks are read.
                    self.page = Page::Looking { since, reading: true };
                    ui.repaint();
                } else if since == 0 {
                    self.page = Page::Looking { since: now, reading: false };
                    ui.repaint();
                } else if !self.expected || now.saturating_sub(since) > APPEAR_NS {
                    self.page = Page::Elsewhere;
                    ui.repaint();
                } else {
                    ui.repaint_at(now + LOOK_NS);
                }
            }
            Page::Elsewhere => {
                let t = ui.theme().clone();
                let y = Install::head(
                    ui,
                    area,
                    "Install Veda",
                    "Veda is installed from a start of its own, which leaves the computer's disks to the installer.",
                );
                ui.paragraph(
                    Rect::new(area.x, y, area.w, 120),
                    "Start the computer from the Veda USB stick again, and choose “Install Veda” in the menu it \
                     starts with. Veda then starts as it did now, with this window open.",
                    t.font_size,
                    t.text,
                );
            }
            Page::Choose => {
                self.choosing(ui, area);
                self.preview(ui);
            }
            Page::Installing => self.installing(ui, area),
            Page::Done(outcome) => {
                let outcome = outcome.clone();
                self.done(ui, area, &outcome);
            }
            Page::Failed(failure) => {
                let failure = failure.clone();
                self.failed(ui, area, &failure);
            }
        }
        // A question opened this frame is shown from the next one.
        if dialog_at_start {
            self.dialogs(ui);
        } else if self.dialog.is_some() {
            ui.repaint();
        }
    }

    /// An installation under way is not left by closing its window: it is
    /// stopped first, or it ends.
    fn close_requested(&mut self) -> bool {
        if matches!(self.page, Page::Installing) {
            self.dialog = Some(Dialog::Message {
                title: "Veda is being installed",
                text: String::from("Stop the installation first, or let it finish."),
            });
            return false;
        }
        true
    }
}

fn main() {
    let expected = std::env::args().any(|arg| arg == INSTALLING);
    let mut spec = WindowSpec::new("Install Veda", 860, 680);
    spec.app_id = "install".into();
    spec.min_width = 720;
    spec.min_height = 620;
    std::process::exit(ui::run(spec, Install::new(expected)));
}
