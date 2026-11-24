// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! `bluetooth`: the switch, the devices and their connections, through the
//! Bluetooth service. The agent pairs only with what the user names and has
//! put in pairing mode, after the user allowed it (the call is sensitive);
//! a pairing that shows a code waits for the user in Settings, which alone
//! answers it.

use bluetooth::client::{self, AdapterState, BluetoothEvent, DeviceInfo, DeviceState};
use runtime::time::Duration;
use serde_json::{Value, json};

use super::Ctx;

/// How long a search for devices nearby runs, and how long connecting and
/// pairing are waited for.
const SCAN: Duration = Duration::from_secs(8);
const CONNECT: Duration = Duration::from_secs(20);
const PAIR: Duration = Duration::from_secs(40);

fn device_json(d: &DeviceInfo) -> Value {
    json!({
        "name": d.name.as_str(),
        "kind": d.kind.label(),
        "paired": d.paired,
        "connected": d.state == DeviceState::Connected,
        "plays_audio": d.audio,
    })
}

impl Ctx {
    /// `bluetooth`: status, devices, connecting, pairing, the switch.
    pub(super) fn bluetooth(&self, args: &Value) -> Result<Value, String> {
        let err = |e: client::Error| e.to_string();
        let named = |paired: bool| -> Result<DeviceInfo, String> {
            let name = args["device"].as_str().filter(|n| !n.trim().is_empty()).ok_or("which device?")?;
            let devices = client::devices().map_err(err)?;
            let candidates: Vec<DeviceInfo> = devices.into_iter().filter(|d| d.paired == paired).collect();
            client::find(&candidates, name).ok_or_else(|| {
                if paired {
                    format!("no paired device is called {name}")
                } else {
                    format!("no device called {name} is nearby in pairing mode")
                }
            })
        };
        match args["operation"].as_str().unwrap_or("status") {
            "status" => {
                let s = client::status().map_err(err)?;
                let devices = client::devices().unwrap_or_default();
                let paired: Vec<Value> = devices.iter().filter(|d| d.paired).map(device_json).collect();
                Ok(json!({
                    "state": format!("{:?}", s.state).to_lowercase(),
                    "sound_plays_on": s.audio_device.as_str(),
                    "paired_devices": paired,
                }))
            }
            "scan" => {
                client::discover(true).map_err(err)?;
                runtime::time::sleep(SCAN);
                let devices = client::devices().map_err(err)?;
                let _ = client::discover(false);
                let nearby: Vec<Value> =
                    devices.iter().filter(|d| !d.paired && d.in_range).take(20).map(device_json).collect();
                Ok(Value::Array(nearby))
            }
            "connect" => {
                let d = named(true)?;
                client::connect(d.id).map_err(err)?;
                let done = wait_for(CONNECT, |devices| {
                    devices.iter().find(|x| x.id == d.id).is_none_or(|x| x.state != DeviceState::Connecting)
                })
                .map_err(err)?;
                let state = done.iter().find(|x| x.id == d.id).map(|x| x.state);
                Ok(json!({ "device": d.name.as_str(), "connected": state == Some(DeviceState::Connected) }))
            }
            "disconnect" => {
                let d = named(true)?;
                client::disconnect(d.id).map(|_| json!({ "device": d.name.as_str() })).map_err(err)
            }
            "pair" => {
                let d = named(false)?;
                let events = client::Watcher::new().map_err(err)?;
                client::pair(d.id).map_err(err)?;
                let end = runtime::time::deadline_after(PAIR);
                loop {
                    let left = Duration::from_nanos(end.saturating_sub(runtime::time::now_ns()));
                    match events.next(left).map_err(err)? {
                        Some(BluetoothEvent::PairingDone { device, failure, .. }) if device == d.id => {
                            return match failure {
                                None => Ok(json!({ "device": d.name.as_str(), "paired": true })),
                                Some(f) => Err(format!("pairing with {} failed: {f}", d.name)),
                            };
                        }
                        Some(BluetoothEvent::PairingPrompt { device, .. }) if device == d.id => {
                            return Ok(json!({
                                "device": d.name.as_str(),
                                "paired": false,
                                "waiting_for": "the user, to confirm the pairing in Settings, Bluetooth",
                            }));
                        }
                        Some(_) => {}
                        None => return Err(format!("{} did not finish pairing in time", d.name)),
                    }
                }
            }
            "on" => client::set_powered(true).map(|_| Value::Null).map_err(err),
            "off" => client::set_powered(false).map(|_| Value::Null).map_err(err),
            other => Err(format!("unknown Bluetooth operation {other}")),
        }
    }
}

/// Waits until the devices satisfy `done` or `timeout` passes; the last
/// list.
fn wait_for(timeout: Duration, mut done: impl FnMut(&[DeviceInfo]) -> bool) -> Result<Vec<DeviceInfo>, client::Error> {
    let end = runtime::time::deadline_after(timeout);
    loop {
        let devices = client::devices()?;
        let state = client::status().map(|s| s.state).unwrap_or(AdapterState::NoAdapter);
        if done(&devices) || state != AdapterState::On || runtime::time::now_ns() >= end {
            return Ok(devices);
        }
        runtime::time::sleep(Duration::from_millis(200));
    }
}
