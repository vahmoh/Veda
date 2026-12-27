<!-- SPDX-FileCopyrightText: © 2026 Vahid Mohammadi -->
<!-- SPDX-License-Identifier: GPL-3.0-only -->

# Bluetooth

How Veda uses Bluetooth: Linux's drivers in the driver VM, Veda's
Bluetooth service and its profiles, headphones' audio, what applications
and the user see, and the tests.

**Contents:** [Components](#components) · [The layers](#the-layers) · [Who may do what](#who-may-do-what) · [Pairing](#pairing) · [Connecting](#connecting) · [Audio](#audio) · [Paired devices on disk](#paired-devices-on-disk) · [Using Bluetooth](#using-bluetooth) · [Adapters](#adapters) · [Testing](#testing) · [Limitations and next steps](#limitations-and-next-steps)

## Components

| Path | What it is |
|------|------------|
| `implementation/guests/linux/bluetooth` | In [the driver VM](DRIVERVM.md): `bluetooth`, Veda's driver for Linux, offers Linux's Bluetooth controllers to the Bluetooth service (`bluetoothdev`) and carries out its commands through Linux's management interface (`mgmt`) and L2CAP sockets |
| `implementation/services/bluetooth` | `bluetooth` (the crate `bluetoothd`), the Bluetooth service (`bluetooth` and `bluetoothdev` protocols): what to pair and connect, pairing's prompts, the keys, the profiles, the audio stream |
| `implementation/libraries/bluetooth` | `bluetooth`: UUIDs, classes of device, extended inquiry responses, SDP (server and client), AVDTP, the A2DP source, the SBC encoder, the paired devices' file, the policies, and the client API applications use |
| `implementation/libraries/proto/source/bluetooth.rs` | the protocols, and who may do what |
| `implementation/applications/settings/source/bluetooth.rs` | Settings → Bluetooth |
| `implementation/applications/terminal/source/btcmds.rs` | the Terminal's `bluetooth` command |
| `implementation/services/agent/source/worker/bluetooth.rs` | the agent's `bluetooth` function |

Bluetooth's specifications are the protocols' sources: the Core
Specification (HCI, L2CAP, SDP, pairing), AVDTP 1.3 and A2DP 1.4.1, whose
Appendix B the SBC encoder is written from. No code of BlueZ's is in
Veda: its reference SBC library made the test vectors the decoder in the
tests checks itself against
(`verification/unit/libraries/bluetooth/testdata/sbc/make.py`).

## The layers

```text
  Settings · Terminal · desktop shell · agent      (the `bluetooth` protocol)
                          │
                bluetooth service ─────────── audio service
        pairing, keys, SDP, AVDTP, A2DP, SBC    (`audiodev`: a wireless output)
                          │  `bluetoothdev`, and a channel per L2CAP channel
  ─────────────────────── driver VM (Linux) ───────────────────────
        Veda's `bluetooth` driver: `mgmt` and L2CAP sockets
        Linux: L2CAP, HCI, the links, the controller's pairing
        btusb, btintel (the controller's firmware)
                          │  USB: the xHCI controller, the driver VM's
                 the Bluetooth controller
```

Linux is the host's lower layers: it drives the controllers (with their
firmware, which most need loaded at every start), keeps the links and
carries L2CAP, and runs the controller's pairing, which makes the link
keys. What decides stays in Veda's service: whether Bluetooth is on, what
to look for, pair with and connect, the answers to pairing's prompts,
which devices may connect, the keys, and every profile above L2CAP.
There is no `bluetoothd` in the guest, and Linux keeps no keys: the
service loads the paired devices' into the controller, and no others,
each time the driver offers it and whenever they change, as Linux takes a
device it has a key of for paired and lets it in.

* **Channels.** Each L2CAP channel is a socket of Linux's in the guest
  and a channel of Veda's in the service, one SDU a message. An SDU
  waits rather than being lost when the other side is full, but for the
  audio's to the link: past a short queue those are dropped, and counted,
  so that what is heard stays close to what is sent.
* **Untrusted.** Everything a device sends is parsed with bounds and
  fails with an error, never a panic: inquiry responses, SDP records,
  AVDTP signals and their fragments. The devices found are bounded too
  (128, the oldest heard going first), as anyone in range can answer an
  inquiry under as many addresses as it likes.
* **Deadlines.** Every call the service makes to the driver has one
  (8 s). A driver that misses it, or whose channel fails, is dropped
  rather than freezing the service; it offers the controller again once
  it works. One thread, around a single wait, runs the service, its
  audio's packets included.
* **Restarts.** If the service exits, `init` starts it again and the
  driver offers the controller to the new one, from a controller switched
  off without channels. Paired devices and the settings are on disk.

## Who may do what

The service knows who opened each connection (the registry's client
identity):

| Who | May |
|-----|-----|
| The device manager (whose drivers, the driver VM's programs among them, speak as it) | offer a controller (`bluetoothdev`) |
| The desktop shell, the agent, Settings, the Terminal | switch Bluetooth, look for devices, pair, connect, disconnect and forget them |
| Settings and the Terminal, where the user is | answer pairing's prompts (a code to compare, a PIN), make the computer visible, rename it, see addresses and diagnostics |
| Every program | see the status and the devices, without addresses |

The agent may start pairing with a device that needs no code, after you
allow it, but never confirm a code. Searches and visibility last while
the connection that asked for them does (two and three minutes at most),
so a program that ends cannot leave the computer visible; nor does
switching Bluetooth off and on, as a controller comes on unseen, also one
that Linux reset by itself. Where a device has said no name, those who may
not see addresses are told of an "Unnamed device", not of its address, and
so are the audio service's clients, by the name of its output. `systest`
checks, inside Veda, that a program is refused all the rest, and that
the paired devices' file is out of every application's reach.

## Pairing

One device is paired at a time, for a minute at most.

* **When the user asks** (Settings, the Terminal, the agent), this side
  pairs, with Secure Simple Pairing and an I/O capability of a display
  and yes or no. A device with nothing to compare (headphones, speakers)
  pairs at once: the user chose it. A code to compare goes to the user in
  Settings or the Terminal. A device that pairs the old way, with a PIN,
  gets `0000` once if it is headphones, a speaker or a car's audio, as
  nearly all of them take; otherwise the user types the PIN it shows. The
  controller takes bonds as long as this side pairs, whatever holds for the
  devices that ask: Linux would make a key for that one link otherwise,
  and the device would be paired with again at every connection.
* **When a device asks**, the answer is no at once, unless the computer
  is visible: then the user is asked, whatever kind of pairing it is. One
  that Linux pairs with by itself then, as a device without buttons or a
  display may have it do, is unpaired at once: nobody said yes to it.
* **Once paired**, the key is kept, with the device's name and class,
  only if it is a bonding key. The device is then allowed to connect by
  itself, asked which services it has (SDP), and connected.
* **Forgetting** a device takes its key away here and from the controller,
  with Bluetooth off too.

## Connecting

Connecting a device asks it first which services it has, unless that is
known: an audio sink, and which AVDTP it speaks. SDP's channel is open
(no security, as SDP's must be); the audio's are encrypted. Then this
side opens AVDTP's signalling channel and sets a stream up: it finds the
sink's endpoints, chooses the SBC configuration, opens the stream (its
media go on a second channel) and starts it. When the device connects by
itself, as paired headphones do when they are switched on, the service
lets it set the stream up, and steps in if it does not within a second
and a half; when both start at once, the sink's setup goes ahead and
this side's gives way.

* **Staying connected.** A link lost out of range is connected again
  after 1, 2, 4, 8, 16, 32 and 60 seconds, then left to come back by
  itself. One the user or the device disconnected is not. When Bluetooth
  comes on, the audio device used last is connected, if it is about.
* **Bluetooth off** ends every link, stream and search; the switch is
  kept across restarts.

## Audio

A connected sink's stream is an output device of the audio service, a
*wireless* one: the audio service plays on the latest wireless output
attached, else on the latest sound card, so the sound moves to headphones
as they connect and back to the speakers as they go. The service takes
the mixed output from the device's ring, codes it into SBC and sends it.

* **The codec.** SBC, which every A2DP sink speaks, at the sink's best:
  48 or 44.1 kHz, joint stereo, 16 blocks, 8 subbands, loudness
  allocation, a bitpool of 53 at most (328 kbit/s at 44.1 kHz, 357 at
  48). Each
  media packet holds as many whole frames as the channel's MTU takes, 15
  at most, after an RTP header.
* **Pacing.** The service sends frames at their rate by its own clock,
  40 ms ahead of it, which fills the sink's buffer as the stream starts;
  after a hold-up it goes on from where it is rather than sending all it
  owes at once. What has been heard is what was sent less what is in
  flight and the sink's delay (its delay reports, AVDTP 1.3's, or a usual
  150 ms), and that is the play position the audio service gives
  players, so their progress and pictures keep time with the sound.
* **The link.** When the link drops audio (the driver counts what it
  drops), the bitpool falls by 8, down to 18 at least, and rises by 4
  once it has not for 10 seconds.
* **Silence.** A stream the mixer has had nothing for in 4 seconds is
  suspended, which lets the sink rest; it starts again when there is
  sound. What the mixer is late with goes as silence.

## Paired devices on disk

The settings (the switch, the computer's name) and the paired devices
are in `/home/.private/bluetooth/devices`, in the service's private
directory, which the file system opens to no other program. The file is
plain text, one `key=value` a line (`bluetooth::store` has its format);
names and keys are hexadecimal, so any bytes survive and nothing needs
escaping. A new file is written beside the old and takes its place, so a
save cut short leaves the previous one whole, and a damaged file loses
only what is damaged. A link key is a secret (whoever has it can pass
for the computer to the device): the `bluetooth` API never returns it,
it is zeroed in memory when its record goes, and the text written is
zeroed once written.

## Using Bluetooth

* **Settings → Bluetooth**: the switch and the adapter, the computer's
  name and visibility, the paired devices (connect, disconnect, forget)
  and those nearby (pair), pairing's questions, and diagnostics. While
  the page is shown it looks for devices nearby.
* **The Terminal**: `bluetooth` (the status), `bluetooth on` and `off`,
  `scan`, `list`, `pair NAME` (which then connects it), `confirm`,
  `reject`, `pin` and `passkey` (pairing's answers), `connect`,
  `disconnect`, `forget`, `visible on` and `off`, `name`, and `log`. A
  device is named as it calls itself, case and spaces aside, or by a
  part of its name.
* **The agent**: its `bluetooth` function (status, scan, pair, connect,
  disconnect, on, off). Pairing and turning Bluetooth off are asked
  first ([The voice agent](AGENT.md#consent-and-safety)).
* **Applications** use `bluetooth::client`:

  ```rust
  use bluetooth::client;

  client::discover(true)?;
  for d in client::devices()? {
      println!("{} ({}){}", d.name, d.kind.label(), if d.paired { ", paired" } else { "" });
  }
  client::pair(device.id)?;
  ```

  Pairing and connecting happen in the background: the calls return once
  they have started, and how they go shows in `devices` and in a
  `Watcher`'s events, which bring pairing's prompts too.

## Adapters

An adapter works when Linux has its driver (`btusb`, and its vendor's
part: Intel's, Realtek's, MediaTek's...) and the image has its firmware
(`implementation/ports/linux/firmware.txt`). So far that is Intel's
AX211 (USB `8087:0033`, firmware `intel/ibt-0040-0041`), the Bluetooth
half of its Wi-Fi card; another adapter needs its firmware added, and its
vendor's driver if `veda.config` lacks it. Most laptops' adapters are on
USB, which the driver VM has whole, with the controller it is on.

QEMU emulates no adapter. To try Veda's Bluetooth in QEMU, give it this
computer's own (it is this computer's again when QEMU ends):

```bash
cargo automation run --usb-host 8087:0033
```

`lsusb` shows the adapter's numbers; [Developing](DEVELOPING.md#running-in-qemu)
says how to let QEMU open it.

## Testing

| Tests | Cover |
|-------|-------|
| `bluetooth` (host) | SBC: frames decoded by a decoder written from the specification, which decodes BlueZ's reference encoder's frames (`verification/unit/libraries/bluetooth/testdata/sbc`), every configuration, bitpools and signal-to-noise ratios; SDP's server and client against each other, continuation, damaged and hostile records; AVDTP's messages and fragments; the A2DP source against a scripted sink: discovery, configuration, suspending and closing, a stream asked for while the one before ends, a sink that sets the stream up itself, both sides starting at once, rejections, timeouts, the media packets; the paired devices' file, damaged too; the policies; inquiry responses and classes |
| `bluetoothd` (host) | Who may do what; the devices found, their bounds, names and ids; the media clock |
| `guest-bluetooth` (host) | `mgmt`'s messages and Linux's structures, against their sizes and fields; the driver against a stand-in for Linux's end of `mgmt`: a pairing asked for here makes a key to keep, visibility and pairing do not end each other, a controller comes on unseen |
| `systest` (in Veda) | A program may see the status and devices, without addresses, and nothing more; the paired devices' file is out of its reach |
| `verification/ui/settings-bluetooth.vts` | The service starts with the system, the driver finds no adapter in QEMU, the page says so; the service, ended from the Terminal, comes back and the page reconnects |
| `verification/ui/settings.vts` | The Bluetooth page among Settings' pages |
| `verification/real/bluetooth-headphones.vts` | On this computer's adapter (`--usb-host`) and real headphones: finding, pairing, connecting, and a track playing on them for half a minute without a gap; not part of `cargo automation test` |

## Limitations and next steps

* **Profiles.** Headphones and speakers play the computer's sound
  (A2DP, in SBC). Not there yet: their buttons and absolute volume
  (AVRCP), headsets' microphones and calls (HFP), keyboards and mice
  (HID), codecs beyond SBC (AAC, aptX, LDAC), Bluetooth Low Energy's
  devices and LE Audio, and sending files.
* **One adapter**, and one stream: of several headphones connected, the
  latest plays.
* **Keys** are encrypted at rest only where the
  [files](INSTALLING.md#encrypted-files) are, as the Wi-Fi service's
  passphrases.
* **Tests in QEMU** cannot reach a controller: beyond the host tests,
  pairing and audio are tested on real adapters. Next is a virtual
  controller in the driver VM (Linux's `hci_vhci`) with a scripted
  device behind it, so that `cargo automation test` pairs, connects and
  streams too.
