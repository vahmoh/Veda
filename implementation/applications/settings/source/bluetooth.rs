// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The "Bluetooth" page: the switch and the adapter, the computer's name
//! and visibility, the paired devices (connect, disconnect, forget), the
//! devices nearby (pair), pairing's questions, and diagnostics.
//!
//! While the page is shown it looks for devices nearby, and the computer
//! is visible to them if the user turns that on; both end when the page
//! does (they last while this connection to the service asks, as
//! `bluetooth::client` says). Pairing's questions (a code to compare, a
//! PIN) are asked here, and only here or in the Terminal: the service takes
//! the answers from nowhere else.

use bluetooth::client::{
    self, AdapterState, BluetoothDiagnostics, BluetoothEvent, BluetoothStatus, DeviceInfo, DeviceKind, DeviceState,
    PairingAnswer, PairingPrompt, format_address,
};
use ui::{Align, ButtonKind, Color, Font, Icon, Rect, Ui};

/// How often the page re-reads everything while shown, and asks to keep
/// looking for devices (a search lasts two minutes).
const REFRESH_NS: u64 = 1_000_000_000;
const RENEW_NS: u64 = 90_000_000_000;

fn kind_icon(kind: DeviceKind) -> Icon {
    match kind {
        DeviceKind::Headphones => Icon::Headphones,
        DeviceKind::Speaker | DeviceKind::AudioVideo => Icon::Speaker,
        DeviceKind::CarAudio => Icon::Car,
        DeviceKind::Phone => Icon::Phone,
        DeviceKind::Computer => Icon::Monitor,
        DeviceKind::Gamepad => Icon::Gamepad,
        _ => Icon::Bluetooth,
    }
}

/// A six-digit code as it is easiest to compare: `123 456`.
fn code(passkey: u32) -> String {
    let s = format!("{:06}", passkey % 1_000_000);
    format!("{} {}", &s[..3], &s[3..])
}

fn capitalize(s: String) -> String {
    let mut s = s;
    if let Some(c) = s.get_mut(0..1) {
        c.make_ascii_uppercase();
    }
    s
}

/// A question pairing asks, and of which device.
struct Question {
    device: u32,
    name: String,
    prompt: PairingPrompt,
}

pub struct BluetoothPage {
    status: Option<BluetoothStatus>,
    devices: Vec<DeviceInfo>,
    diag: Option<BluetoothDiagnostics>,
    show_diag: bool,
    watch: Option<client::Watcher>,
    refresh_at: u64,
    /// When the search was last asked for.
    searching_since: Option<u64>,
    visible: bool,
    question: Option<Question>,
    /// What the user types for a PIN or a passkey.
    typed: String,
    /// The computer's name, being edited.
    name: String,
    editing_name: bool,
    /// The last failure: the device it concerns and the message.
    error: Option<(u32, String)>,
    dirty: bool,
}

impl BluetoothPage {
    pub fn new() -> BluetoothPage {
        BluetoothPage {
            status: None,
            devices: Vec::new(),
            diag: None,
            show_diag: false,
            watch: None,
            refresh_at: 0,
            searching_since: None,
            visible: false,
            question: None,
            typed: String::new(),
            name: String::new(),
            editing_name: false,
            error: None,
            dirty: false,
        }
    }

    /// The handle to wait on for Bluetooth events, while the page is shown.
    pub fn wait_handle(&self) -> Option<abi::RawHandle> {
        self.watch.as_ref().map(|w| w.handle().raw())
    }

    /// The page is not shown any more: the search and the visibility end,
    /// and events wait until it is shown again.
    pub fn leave(&mut self) {
        if self.searching_since.take().is_some() {
            let _ = client::discover(false);
        }
        if core::mem::take(&mut self.visible) {
            let _ = client::set_visible(false);
        }
        self.watch = None;
        self.refresh_at = 0;
        self.editing_name = false;
    }

    fn on(&self) -> bool {
        self.status.as_ref().is_some_and(|s| s.state == AdapterState::On)
    }

    fn refresh(&mut self, now: u64) {
        self.dirty = true;
        self.status = client::status().ok();
        if self.status.is_none() {
            self.devices.clear();
            self.watch = None;
            return;
        }
        if self.watch.is_none() {
            self.watch = client::Watcher::new().ok();
        }
        self.devices = client::devices().unwrap_or_default();
        if self.show_diag {
            self.diag = client::diagnostics().ok();
        }
        if !self.editing_name
            && let Some(s) = &self.status
        {
            self.name = s.name.clone();
        }
        // Look for devices while the page is shown and Bluetooth is on.
        let renew = self.searching_since.is_none_or(|t| now.saturating_sub(t) >= RENEW_NS);
        if self.on() && renew && client::discover(true).is_ok() {
            self.searching_since = Some(now);
        }
        if !self.on() {
            self.searching_since = None;
            self.visible = false;
        }
    }

    /// Takes in events and refreshes when due. Returns when to look again.
    pub fn poll(&mut self, now: u64) -> u64 {
        let mut incoming = Vec::new();
        let mut lost = false;
        if let Some(w) = &self.watch {
            loop {
                match w.try_next() {
                    Ok(Some(e)) => incoming.push(e),
                    Ok(None) => break,
                    Err(_) => {
                        lost = true;
                        break;
                    }
                }
            }
        }
        if lost {
            self.watch = None;
        }
        let events = lost || !incoming.is_empty();
        for e in incoming {
            self.event(e);
        }
        if events || now >= self.refresh_at {
            self.refresh(now);
            self.refresh_at = now + REFRESH_NS;
        }
        self.refresh_at
    }

    fn event(&mut self, e: BluetoothEvent) {
        match e {
            BluetoothEvent::PairingPrompt { device, name, prompt } => {
                self.typed.clear();
                self.question = Some(Question { device, name, prompt });
            }
            BluetoothEvent::PairingDone { device, name, failure } => {
                if self.question.as_ref().is_some_and(|q| q.device == device) {
                    self.question = None;
                }
                self.error = failure.map(|f| (device, capitalize(format!("Could not pair with {name}: {f}."))));
            }
            BluetoothEvent::ConnectFailed { device, name, reason } => {
                self.error = Some((device, capitalize(format!("Could not connect {name}: {reason}."))));
            }
            _ => {}
        }
    }

    fn act(&mut self, result: Result<(), client::Error>, device: u32) {
        match result {
            Ok(()) => {
                if self.error.as_ref().is_some_and(|(d, _)| *d == device) {
                    self.error = None;
                }
            }
            Err(e) => self.error = Some((device, capitalize(format!("{e}.")))),
        }
        self.refresh_at = 0;
        self.dirty = true;
    }

    fn card_title(ui: &mut Ui, x: i32, y: i32, w: i32, title: &str) {
        let t = ui.theme().clone();
        ui.label(Rect::new(x, y, w, 24), title, Font::Bold, t.heading_size - 2.0, t.text, Align::Left);
    }

    fn row(ui: &mut Ui, x: i32, y: i32, w: i32, label: &str, value: &str) {
        let t = ui.theme().clone();
        ui.label(Rect::new(x, y, 160, 26), label, Font::Regular, t.font_size, t.text_dim, Align::Left);
        ui.label(Rect::new(x + 170, y, w - 170, 26), value, Font::Regular, t.font_size, t.text, Align::Left);
    }

    /// Draws the page; returns the height used.
    pub fn draw(&mut self, ui: &mut Ui, r: Rect) -> i32 {
        let t = ui.theme().clone();
        let summary = match &self.status {
            None => String::from("The Bluetooth service is not running."),
            Some(s) => match s.state {
                AdapterState::NoAdapter => String::from("This computer has no Bluetooth adapter Veda can use."),
                AdapterState::Off => String::from("Bluetooth is off."),
                AdapterState::On if !s.audio_device.is_empty() => {
                    format!("On. The computer's sound plays on {}.", s.audio_device)
                }
                AdapterState::On => format!("On. Devices nearby see this computer as \u{201c}{}\u{201d}.", s.name),
            },
        };
        ui.label(Rect::new(r.x, r.y, r.w, 36), "Bluetooth", Font::Bold, t.title_size, t.text, Align::Left);
        ui.label(Rect::new(r.x, r.y + 38, r.w, 22), &summary, Font::Regular, t.font_size, t.text_dim, Align::Left);
        let mut y = r.y + 78;
        if self.question.is_some() {
            y = self.question_card(ui, r.x, y, r.w);
        }
        y = self.adapter_card(ui, r.x, y, r.w);
        if self.on() {
            y = self.devices_card(ui, r.x, y, r.w, true);
            y = self.devices_card(ui, r.x, y, r.w, false);
        }
        if self.status.is_some() {
            y = self.diagnostics_card(ui, r.x, y, r.w);
        }
        if core::mem::take(&mut self.dirty) {
            ui.repaint();
        }
        y - r.y
    }

    fn adapter_card(&mut self, ui: &mut Ui, x: i32, y: i32, w: i32) -> i32 {
        let t = ui.theme().clone();
        let on = self.on();
        let h = if on { 74 + 3 * 30 + 50 } else { 74 };
        let card = Rect::new(x, y, w, h);
        ui.card(card);
        let ix = card.x + 22;
        let iw = card.w - 44;
        let status = match &self.status {
            None => String::from("The Bluetooth service is not running"),
            Some(s) => match s.state {
                AdapterState::NoAdapter => String::from("No Bluetooth adapter"),
                AdapterState::Off => String::from("Off"),
                AdapterState::On if s.discovering => String::from("On \u{2014} looking for devices"),
                AdapterState::On => String::from("On"),
            },
        };
        ui.icon(Rect::new(ix, card.y + 14, 28, 44), Icon::Bluetooth, 22.0, t.accent);
        ui.label(
            Rect::new(ix + 40, card.y + 14, iw - 120, 22),
            "Bluetooth",
            Font::Bold,
            t.font_size,
            t.text,
            Align::Left,
        );
        ui.label(
            Rect::new(ix + 40, card.y + 36, iw - 120, 20),
            &status,
            Font::Regular,
            t.small_size,
            t.text_dim,
            Align::Left,
        );
        if let Some(s) = &self.status
            && s.state != AdapterState::NoAdapter
        {
            let mut switch = s.state == AdapterState::On;
            if ui.toggle(Rect::new(card.right() - 22 - 44, card.y + 25, 44, 22), "settings-bt-power", &mut switch) {
                let r = client::set_powered(switch);
                self.act(r, 0);
                if !switch {
                    self.searching_since = None;
                    self.visible = false;
                }
            }
        }
        if let (true, Some(s)) = (on, self.status.clone()) {
            let mut ry = card.y + 74;
            // The name, which the user may change.
            ui.label(Rect::new(ix, ry, 160, 30), "Name", Font::Regular, t.font_size, t.text_dim, Align::Left);
            let field = Rect::new(ix + 170, ry, (iw - 170 - 110).min(300), 30);
            let resp = ui.text_input(field, "settings-bt-name", &mut self.name, "This computer's name");
            if resp.changed {
                self.editing_name = true;
            }
            let valid = client::valid_name(self.name.trim());
            if self.editing_name
                && (ui.button_full(Rect::new(field.right() + 8, ry, 100, 30), None, "Rename", ButtonKind::Primary)
                    || resp.submitted)
                && valid
            {
                let r = client::set_name(self.name.trim());
                self.editing_name = false;
                self.act(r, 0);
            }
            ry += 36;
            let adapter = if s.address == [0; 6] {
                s.adapter.clone()
            } else {
                format!("{} ({})", s.adapter, format_address(&s.address))
            };
            Self::row(ui, ix, ry, iw, "Adapter", &adapter);
            ry += 30;
            let playing = if s.audio_device.is_empty() { String::from("\u{2014}") } else { s.audio_device.clone() };
            Self::row(ui, ix, ry, iw, "Sound plays on", &playing);
            ry += 34;
            ui.label(
                Rect::new(ix, ry, iw - 60, 26),
                "Let devices nearby find this computer and ask to pair",
                Font::Regular,
                t.font_size,
                t.text,
                Align::Left,
            );
            let mut visible = s.visible;
            if ui.toggle(Rect::new(card.right() - 22 - 44, ry + 2, 44, 22), "settings-bt-visible", &mut visible) {
                let r = client::set_visible(visible);
                self.visible = visible && r.is_ok();
                self.act(r, 0);
            }
        }
        card.bottom() + 20
    }

    /// Pairing's question: a code to compare, a PIN or passkey to type, a
    /// code to type on the device, or whether to pair at all.
    fn question_card(&mut self, ui: &mut Ui, x: i32, y: i32, w: i32) -> i32 {
        let t = ui.theme().clone();
        let Some(q) = &self.question else { return y };
        let (device, prompt) = (q.device, q.prompt);
        let (title, body) = match prompt {
            PairingPrompt::Confirm { passkey, just_works: false } => (
                format!("Pair with {}?", q.name),
                format!("Check that {} shows {}, then confirm.", q.name, code(passkey)),
            ),
            PairingPrompt::Confirm { just_works: true, .. } => (
                format!("Pair with {}?", q.name),
                format!("{} asks to pair with this computer. Pair only with a device you know.", q.name),
            ),
            PairingPrompt::Pin { secure } => (
                format!("PIN for {}", q.name),
                if secure {
                    format!("Type the 16-digit PIN {} shows.", q.name)
                } else {
                    format!("Type the PIN {} shows, or its manual gives (often 0000 or 1234).", q.name)
                },
            ),
            PairingPrompt::Passkey {} => {
                (format!("Code for {}", q.name), format!("Type the six-digit code {} shows.", q.name))
            }
            PairingPrompt::Display { passkey, entered } => (
                format!("Type {} on {}", code(passkey), q.name),
                format!("Type the code on {}, then press Enter there. {} digits so far.", q.name, entered),
            ),
        };
        let typing = matches!(prompt, PairingPrompt::Pin { .. } | PairingPrompt::Passkey {});
        let card = Rect::new(x, y, w, if typing { 160 } else { 124 });
        ui.card(card);
        let ix = card.x + 22;
        let iw = card.w - 44;
        ui.icon(Rect::new(ix, card.y + 14, 28, 44), Icon::Bluetooth, 22.0, t.accent);
        ui.label(Rect::new(ix + 40, card.y + 14, iw - 40, 24), &title, Font::Bold, t.font_size, t.text, Align::Left);
        ui.label(
            Rect::new(ix + 40, card.y + 40, iw - 40, 22),
            &body,
            Font::Regular,
            t.small_size,
            t.text_dim,
            Align::Left,
        );
        let by = card.bottom() - 50;
        let mut answer = None;
        if typing {
            let field = Rect::new(ix + 40, by - 40, 220, 32);
            let hint = if matches!(prompt, PairingPrompt::Pin { .. }) { "PIN" } else { "Six digits" };
            let resp = ui.text_input(field, "settings-bt-pin", &mut self.typed, hint);
            let typed = self.typed.trim().to_string();
            let fits = match prompt {
                PairingPrompt::Pin { secure } => client::valid_pin(&typed, secure),
                _ => typed.len() == 6 && typed.bytes().all(|b| b.is_ascii_digit()),
            };
            let go = ui.button_full(Rect::new(card.right() - 22 - 220, by, 100, 32), None, "Pair", ButtonKind::Primary);
            if (go || resp.submitted) && fits {
                answer = Some(match prompt {
                    PairingPrompt::Pin { .. } => PairingAnswer::Pin { pin: typed },
                    _ => PairingAnswer::Passkey { passkey: typed.parse().unwrap_or(0) },
                });
            }
        } else if !matches!(prompt, PairingPrompt::Display { .. }) {
            let label =
                if matches!(prompt, PairingPrompt::Confirm { just_works: true, .. }) { "Pair" } else { "Confirm" };
            if ui.button_full(Rect::new(card.right() - 22 - 220, by, 100, 32), None, label, ButtonKind::Primary) {
                answer = Some(PairingAnswer::Accept {});
            }
        }
        if ui.button_full(Rect::new(card.right() - 22 - 110, by, 110, 32), None, "Cancel", ButtonKind::Secondary) {
            answer = Some(PairingAnswer::Reject {});
        }
        if let Some(a) = answer {
            let r = client::answer(device, a);
            self.question = None;
            self.typed.clear();
            self.act(r, device);
        }
        card.bottom() + 20
    }

    /// The paired devices (`paired`), or those nearby.
    fn devices_card(&mut self, ui: &mut Ui, x: i32, y: i32, w: i32, paired: bool) -> i32 {
        let t = ui.theme().clone();
        let row_h = 56;
        let list: Vec<DeviceInfo> = self
            .devices
            .iter()
            .filter(|d| d.paired == paired)
            // Nearby, the devices that say who they are.
            .filter(|d| paired || d.in_range)
            .cloned()
            .collect();
        if paired && list.is_empty() {
            return y;
        }
        let errors = list.iter().filter(|d| self.error.as_ref().is_some_and(|(e, _)| *e == d.id)).count() as i32;
        let card = Rect::new(x, y, w, 64 + (list.len() as i32 * row_h + errors * 24).max(40) + 12);
        ui.card(card);
        let ix = card.x + 22;
        let iw = card.w - 44;
        Self::card_title(ui, ix, card.y + 16, iw - 60, if paired { "My devices" } else { "Devices nearby" });
        let searching = self.status.as_ref().is_some_and(|s| s.discovering);
        if !paired && searching {
            ui.spinner(card.right() - 22 - 16, card.y + 28, 8.0);
        }
        let mut ry = card.y + 56;
        if list.is_empty() {
            let msg = if searching {
                "Looking for devices\u{2026} Put yours in pairing mode."
            } else {
                "No devices found. Put yours in pairing mode."
            };
            ui.label(Rect::new(ix, ry, iw, 32), msg, Font::Regular, t.font_size, t.text_faint, Align::Left);
        }
        for d in &list {
            let head = Rect::new(ix - 8, ry, iw + 16, row_h);
            let resp = ui.interact(ui.id(&format!("settings-bt-{}", d.id)), head);
            if resp.hovered {
                ui.canvas.fill_rounded_rect(head, t.radius, Color::rgba(255, 255, 255, 8));
            }
            let color = if d.state == DeviceState::Connected { t.accent } else { t.text };
            ui.icon(Rect::new(ix, ry + 10, 28, 36), kind_icon(d.kind), 20.0, color);
            ui.label(
                Rect::new(ix + 40, ry + 7, iw - 300, 22),
                &d.name,
                Font::Regular,
                t.font_size,
                t.text,
                Align::Left,
            );
            let state = if d.pairing {
                String::from("Pairing\u{2026}")
            } else {
                match d.state {
                    DeviceState::Connected if d.playing => String::from("Connected \u{00b7} playing"),
                    DeviceState::Connected => String::from("Connected"),
                    DeviceState::Connecting => String::from("Connecting\u{2026}"),
                    DeviceState::Disconnecting => String::from("Disconnecting\u{2026}"),
                    DeviceState::Disconnected if paired => String::from("Not connected"),
                    DeviceState::Disconnected => {
                        if d.rssi != 0 {
                            format!("{} dBm", d.rssi)
                        } else {
                            String::new()
                        }
                    }
                }
            };
            let sub = if state.is_empty() {
                String::from(d.kind.label())
            } else {
                format!("{} \u{00b7} {}", d.kind.label(), state)
            };
            ui.label(
                Rect::new(ix + 40, ry + 29, iw - 300, 20),
                &sub,
                Font::Regular,
                t.small_size,
                t.text_dim,
                Align::Left,
            );
            let action = Rect::new(ix + iw - 250, ry + 11, 130, 34);
            if d.pairing {
                ui.spinner(action.right() - 16, action.center().1, 8.0);
            } else if !paired {
                if ui.button_full(action, None, "Pair", ButtonKind::Primary) {
                    let r = client::pair(d.id);
                    self.act(r, d.id);
                }
            } else if matches!(d.state, DeviceState::Connected | DeviceState::Connecting) {
                if ui.button_full(action, None, "Disconnect", ButtonKind::Secondary) {
                    let r = client::disconnect(d.id);
                    self.act(r, d.id);
                }
            } else if d.audio && ui.button_full(action, None, "Connect", ButtonKind::Primary) {
                let r = client::connect(d.id);
                self.act(r, d.id);
            }
            if paired
                && ui.button_full(
                    Rect::new(ix + iw - 110, ry + 11, 110, 34),
                    Some(Icon::Trash),
                    "Forget",
                    ButtonKind::Secondary,
                )
            {
                let r = client::forget(d.id);
                self.act(r, d.id);
            }
            ry += row_h;
            if let Some((_, msg)) = self.error.clone().filter(|(e, _)| *e == d.id) {
                ui.label(
                    Rect::new(ix + 40, ry - 6, iw - 40, 22),
                    &msg,
                    Font::Regular,
                    t.small_size,
                    t.danger,
                    Align::Left,
                );
                ry += 24;
            }
        }
        card.bottom() + 20
    }

    fn diagnostics_card(&mut self, ui: &mut Ui, x: i32, y: i32, w: i32) -> i32 {
        let t = ui.theme().clone();
        let lines: Vec<String> = match (&self.diag, self.show_diag) {
            (Some(d), true) => {
                let c = &d.counters;
                let mut v = vec![
                    format!(
                        "Searches {} \u{00b7} pairings {} (failed {}) \u{00b7} connections {} (failed {})",
                        c.discoveries, c.pairings, c.pairing_failures, c.connections, c.connection_failures
                    ),
                    format!(
                        "Audio packets {} \u{00b7} dropped {} \u{00b7} bitrate changes {} \u{00b7} frames of silence {}",
                        c.media_packets, c.media_dropped, c.bitrate_changes, c.underruns
                    ),
                ];
                if let Some(s) = &d.stream {
                    let delay = if s.delay_ms > 0 { format!(", {} ms of delay", s.delay_ms) } else { String::new() };
                    v.push(format!(
                        "{}: {}, {} kb/s{}{}",
                        s.device,
                        s.codec,
                        s.bitrate_kbps,
                        delay,
                        if s.streaming { "" } else { " (suspended)" }
                    ));
                }
                if let Some(s) = &d.controller {
                    v.push(format!(
                        "Adapter: {} SDUs sent, {} received, {} dropped, {} channels open",
                        s.sdus_sent, s.sdus_received, s.sdus_dropped, s.channels
                    ));
                }
                for e in d.log.iter().rev().take(14) {
                    v.push(format!("[{:>6}.{:01}] {}", e.time_ms / 1000, (e.time_ms % 1000) / 100, e.message));
                }
                v
            }
            _ => Vec::new(),
        };
        let card = Rect::new(x, y, w, 64 + lines.len() as i32 * 22 + 8);
        ui.card(card);
        let ix = card.x + 22;
        let iw = card.w - 44;
        Self::card_title(ui, ix, card.y + 16, iw - 80, "Bluetooth diagnostics");
        let mut on = self.show_diag;
        if ui.toggle(Rect::new(card.right() - 22 - 44, card.y + 17, 44, 22), "settings-bt-diag", &mut on) {
            self.show_diag = on;
            self.refresh_at = 0;
            self.dirty = true;
        }
        let mut ry = card.y + 52;
        for l in &lines {
            ui.label(Rect::new(ix, ry, iw, 22), l, Font::Regular, t.small_size, t.text_dim, Align::Left);
            ry += 22;
        }
        card.bottom() + 20
    }
}
