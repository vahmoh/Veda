<!-- SPDX-FileCopyrightText: © 2026 Vahid Mohammadi -->
<!-- SPDX-License-Identifier: GPL-3.0-only -->

<div align="center">

# Veda

**The Agentic-Native Operating System**

An operating system written in Rust, with an agent built into the system: use it as a desktop, or hand it the screen.

[![License: GPL-3.0-only](https://img.shields.io/badge/license-GPL--3.0--only-blue)](LICENSE)
[![Written in Rust](https://img.shields.io/badge/written%20in-Rust-b7410e?logo=rust&logoColor=white)](documentation/RUST.md)
[![Runs on x86-64 PCs and QEMU, and on ARM64 in QEMU](https://img.shields.io/badge/runs%20on-x86--64%20PCs%20%26%20QEMU%2C%20ARM64%20in%20QEMU-555)](#quick-start)

[Two modes](#two-modes) · [Screenshots](#screenshots) · [Quick start](#quick-start) · [Make an app agentic](#make-an-app-agentic) · [Architecture](#architecture) · [Documentation](#documentation)

</div>

Veda 0.2.0 on film, under four minutes, about an operating system whose
agent works with the Wi-Fi off:

[![Veda 0.2.0: The Local LLMs, on YouTube: the Wi-Fi turned off and Veda still answering in a voice made on the computer, a reminder set by talking to it, and a bug in the scheduler found, fixed and tested](documentation/images/film.jpg)](https://www.youtube.com/watch?v=W1jP7KZsgck)

Say *"Hey Veda, switch my wallpaper to the dunes"* and it is done. The agent
works in every application through the same code as your keyboard and
mouse, and asks you before anything that is hard to undo. Everything here
is Rust, from the UEFI bootloader and the microkernel to the window system
and the applications.

<table>
  <tr>
    <td width="33%" valign="top"><b>An agent in the system</b><br>A service from boot that wakes when you say its name. Its model, its voice and even its name are settings.</td>
    <td width="33%" valign="top"><b>Actions, not screen scraping</b><br>Applications declare typed actions that run the same code as the keyboard and mouse. The built-in ones offer more than 100.</td>
    <td width="33%" valign="top"><b>Consent the model cannot skip</b><br>The system holds sensitive and destructive actions until you allow them, and only the desktop shell can answer.</td>
  </tr>
  <tr>
    <td width="33%" valign="top"><b>A microkernel in Rust</b><br>Capabilities, SMP, and services in user space that restart by themselves. Applications get Rust's standard library.</td>
    <td width="33%" valign="top"><b>Linux's drivers, contained</b><br>Linux drives the hardware in a VM on Veda's own hypervisor, held in by the IOMMU and restarted if it crashes.</td>
    <td width="33%" valign="top"><b>A complete desktop</b><br>Accounts for everyone who shares the computer, a compositing window system, a lock screen, screensavers, a web browser on WebKit, OpenGL ES 3.0, GCC and curl in the Terminal, WPA3 Wi-Fi and a firewall that asks first.</td>
  </tr>
</table>

## Two modes

<table>
  <tr>
    <td><p align="center"><b>Desktop Mode</b><br>You work in windows; the agent assists from its corner.</p><img src="documentation/images/desktop.png" alt="Veda in Desktop Mode: the wallpaper, desktop icons and the taskbar, with the agent's window open and thinking over live previews of the Text Editor, where it wrote a Rust program, and Photos, both working in the background"></td>
  </tr>
  <tr>
    <td><p align="center"><b>Agentic Mode</b><br>You say or type what you want; the agent has the screen.</p><img src="documentation/images/agentic.png" alt="Veda in Agentic Mode, with the same request: at the left the agent's ring, the request typed to it, each thing it did as a ticked step and its answer, over the field to write in; at the right the stage, with the Text Editor live and large, showing the Rust program it wrote, and Photos under it; a shelf of both at the foot, and the time, network, sound, power and the way back to the desktop at the top right"></td>
  </tr>
</table>

The two pictures above are the same request, *"Write a Rust program that
counts the words in a text file, and tell me which of my photos you like
best"*, on the same system. **Super+A** switches between them, and so does
asking; nothing closes, and your windows come back as you left them.

| | Desktop Mode | Agentic Mode |
|---|---|---|
| **You** | open, arrange and use applications | talk, or type: whatever you type is written to the agent |
| **The agent** | answers from its window when called, and works in applications in the background | has the screen: what you both said, each thing it does as a step, and the applications it does it in, live |
| **Applications** | windows you arrange | one in front on a stage, filling it; the rest wait on a shelf or work for the agent |
| **Stopping it** | talk over it | talk over it, press Escape, or type |
| **Consent** | asked in its window, or a notification | asked in the conversation, where the step waits |

In either mode the agent asks before anything that is hard to undo, and
only the shell's own buttons answer. [Agentic Mode](documentation/AGENTIC.md)
describes the workspace and how it is built.

## Screenshots

<table>
  <tr>
    <td width="50%"><p align="center"><b>Browser</b></p><img src="documentation/images/browser.png" alt="The Browser showing Veda's website, www.vedaos.org: the ring glowing over its starry sky, an aurora flowing below the name and what Veda is"></td>
    <td width="50%"><p align="center"><b>Text Editor</b></p><img src="documentation/images/editor.png" alt="The Text Editor showing a Rust program with syntax highlighting"></td>
  </tr>
  <tr>
    <td><p align="center"><b>Photos</b></p><img src="documentation/images/photos.png" alt="Photos showing a library of eight pictures"></td>
    <td><p align="center"><b>Music</b></p><img src="documentation/images/music.png" alt="Music playing a song, with cover art and a spectrum visualiser"></td>
  </tr>
  <tr>
    <td><p align="center"><b>Files</b></p><img src="documentation/images/files.png" alt="Files showing pictures as thumbnails, with the Trash in its sidebar"></td>
    <td><p align="center"><b>Videos</b></p><img src="documentation/images/videos.png" alt="Videos playing an aurora timelapse, a picture from further on above its seek bar"></td>
  </tr>
  <tr>
    <td><p align="center"><b>Settings</b></p><img src="documentation/images/settings-models.png" alt="Settings on the page of the agent's language model: the one Veda suggests for this computer, which is here and is the one the agent thinks with, and the others it can fetch"></td>
    <td><p align="center"><b>Paint</b></p><img src="documentation/images/paint.png" alt="Paint with a synthwave sunset open, white stars drawn in its sky and Hello, Veda! written over it"></td>
  </tr>
  <tr>
    <td><p align="center"><b>Calculator</b></p><img src="documentation/images/calculator.png" alt="The Calculator in Scientific mode showing the golden ratio"></td>
    <td><p align="center"><b>Terminal</b></p><img src="documentation/images/gcc.png" alt="The Terminal, where GCC names an undeclared variable in a C program"></td>
  </tr>
  <tr>
    <td><p align="center"><b>Interceptor</b></p><img src="documentation/images/interceptor.png" alt="Interceptor: a chase at sunset on a road through the trees of the hills"></td>
    <td><p align="center"><b>Unlocking</b></p><img src="documentation/images/lock-password.png" alt="The lock screen asking for the password over the wallpaper blurred: the user's picture in Veda's ring, the password half typed"></td>
  </tr>
</table>

## Quick start

Veda builds on an x86-64 Linux machine with KVM. Install
[Rust](https://rustup.rs) and the build tools:

<details>
<summary>Packages on Debian and Ubuntu</summary>

```bash
sudo apt install qemu-system-x86 qemu-system-gui qemu-system-modules-opengl ovmf \
  build-essential bc curl rsync m4 flex bison meson ninja-build cmake nasm \
  libgmp-dev libmpfr-dev libmpc-dev python3 python3-mako python3-packaging python3-yaml
```

</details>

The driver VM also needs KVM's nested virtualization (`kvm_intel nested=1`,
or `kvm_amd nested=1` on AMD's processors);
see [how to turn it on](documentation/DRIVERVM.md#building).

Then build Veda and boot it:

```bash
cargo automation doctor      # check the tools
cargo automation toolchain   # once, about half an hour: GCC, musl, Rust and curl for Veda
cargo automation linux       # once: the driver VM's Linux and Mesa, the GPU VM's C library
cargo automation web         # once, an hour or more (optional): WebKit, for the browser
cargo automation python      # once, a few minutes (optional): Python, its standard library
cargo automation models      # once, some minutes (optional): the engines that run language models and speech
cargo automation run         # build Veda and boot it in QEMU
```

The agent thinks, listens and speaks on the computer itself. Fetch a
language model in **Settings → Agent → Language model** (Veda suggests
the one that suits the computer), then say **"Hey Veda"**, click the ring
on the taskbar or press **Super+Space**, and talk; or press **Super+A** for
Agentic Mode and write. The live system comes with the voice and the
listener. `cargo automation run` leaves them out to start quickly: add
`--speech`, or fetch them in **Settings → Agent**. Try *"Play Neon
Horizon"*, *"Show me the lighthouse photo, full screen"* or *"Delete the
City Lights photo"* (it asks you first).

**With a service's model:** the agent can think with a model of
Anthropic's or OpenAI's instead, with your own key for it, in
**Settings → Agent → Language model**. Only the conversation's words go
to the service: what you say is still heard, and what the agent says
still spoken, on the computer. See [The agent](documentation/AGENT.md)
and [Language models](documentation/MODELS.md). To test without typing the
key at every start, build an image that has it:
`cargo automation iso --anthropic-key FILE`. Whoever has that image has the
key, so [use one made for this](documentation/AGENT.md#a-key-that-comes-with-the-system).

**On a PC:** `cargo automation iso` writes a live system for a USB stick
(about 3.8 GB with the voice and the listener, which the first one fetches
and builds the engines for; `--no-speech` leaves them out).
Start it in UEFI mode, with VT-x and VT-d (AMD-V and AMD-Vi on AMD's
processors) on and Secure Boot off, and choose **Try without installing** in
its boot menu. It runs from memory and leaves the PC's disks alone; see
[what it supports](documentation/DRIVERVM.md#status).
**Install Veda** in the same menu puts it on the PC's disk, on its own or
beside Windows and Linux, which it leaves as they are; its loader offers
the other systems, and GRUB's menu can start it. See
[Installing Veda](documentation/INSTALLING.md).

**On ARM64:** add `--architecture arm64` to any command, on any build
machine. It needs `qemu-system-arm` and `qemu-efi-aarch64`, and builds its
own toolchain ([Developing](documentation/DEVELOPING.md#architectures)).

## Make an app agentic

Agent support is part of the `ui` toolkit. An application describes its
actions, reports its state and performs actions; `ui::run` registers it
with the agent service and answers the agent between frames:

```rust
use ui::agent::{self, Action, AppAgentInfo, Risk, Value, arg_path, arg_str, json, show_path};

impl ui::App for Notes {
    fn update(&mut self, ui: &mut ui::Ui) { /* ... */ }

    fn agent_info(&self) -> Option<AppAgentInfo> {
        Some(agent::info(
            "A notes app: one note per file in ~/Notes.",
            vec![
                Action::new("add_line", "Adds a line at the end of the note shown")
                    .param("text", "string", "The line", true)
                    .build(),
                Action::new("delete_note", "Deletes a note for good")
                    .param("path", "string", "The note's file, such as ~/Notes/Ideas.txt", true)
                    .risk(Risk::Destructive)
                    .build(),
            ],
        ))
    }

    fn agent_state(&self) -> Value {
        json!({ "note": self.title.as_str(), "lines": self.lines.len() })
    }

    fn agent_invoke(&mut self, action: &str, args: &Value) -> Result<Value, String> {
        match action {
            "add_line" => { self.append(arg_str(args, "text")?); Ok(json!({ "lines": self.lines.len() })) }
            "delete_note" => {
                let path = arg_path(args, "path")?;
                self.delete(&path).map_err(|e| format!("{} could not be deleted: {e}", show_path(&path)))?;
                Ok(json!({ "deleted": show_path(&path) }))
            }
            other => Err(format!("Notes has no action called {other}")),
        }
    }
}
```

Declare each action's risk and run it through the same code as the keyboard
and mouse: consent, memory and the conversation are the system's job. An
application the agent needs that is not open works in the background,
previewed in the agent's window, unless the action is for the user to see
(`.foreground()`). The
[full guide](documentation/AGENT.md#making-an-application-agent-compatible)
covers the rest.

## Architecture

| Layer | What it is |
|-------|------------|
| **Kernel** | A capability-based microkernel: isolation, scheduling, memory and IPC, on SMP with tickless timers |
| **Services** | Drivers, the file system, the accounts, the window system, audio, networking and the agent, in user space; `init` restarts them if they fail |
| **Drivers** | Veda drives its own disks; Linux drives the rest in the [driver VM](documentation/DRIVERVM.md), on Veda's hypervisor |
| **Graphics** | A compositing window system, the immediate-mode `ui` toolkit, and OpenGL ES 3.0 on the GPU through Mesa or in software |
| **Shell** | The desktop with its taskbar and start menu, and Agentic Mode's workspace: two views of the same running system |
| **Programs** | Rust's standard library, and C with GCC 16 and musl, over `posix`, a POSIX layer in Rust; static or dynamically linked, loading shared libraries at run time; and Linux's programs as they were built, on glibc or musl, through Linux compatibility |
| **Network** | IPv4 and IPv6, TLS 1.3, WPA3 Wi-Fi, and a firewall in stealth mode by default |
| **Bluetooth** | Pairing, and headphones and speakers that play the computer's sound (A2DP), on Linux's drivers |

Where a proven library exists, Veda uses it: smoltcp, rustls, RustCrypto,
FFmpeg, dav1d, glam, WPE WebKit and [more](documentation/DEPENDENCIES.md).

## Testing

```bash
cargo automation test        # unit tests on the host, then integration tests inside Veda
cargo automation test --ui   # plus the GUI and agent scripts
```

The scripts click through the desktop and the applications, and break
things on purpose (Linux's drivers crash, a cable is pulled, services are
killed) to check that Veda recovers by itself. In the agent's scripts the
script plays the language model, so they are offline, deterministic and
free.

## Documentation

| Guide | Covers |
|-------|--------|
| [The agent](documentation/AGENT.md) | How the agent works, consent, memory, and agent-compatible applications |
| [Agentic Mode](documentation/AGENTIC.md) | The workspace where you work by talking or typing to the agent: the conversation, its steps, the stage, and how it is built |
| [Accounts](documentation/ACCOUNTS.md) | Several people on one computer: accounts, passwords, signing in and out, homes, and who may do what |
| [Architecture](documentation/ARCHITECTURE.md) | How the system fits together |
| [The file system](documentation/FILESYSTEM.md) | How `/home` is kept on its disk: the format, saving, links and permissions, encryption, moving an older home, and how it is tested |
| [Installing Veda](documentation/INSTALLING.md) | Installing on a disk, alone or beside Windows and Linux: starting the computer afterwards, encrypting your files, GRUB, what is on the disk, how a disk is written safely, and the limits |
| [The driver VM](documentation/DRIVERVM.md) | The hypervisor, the IOMMU and Linux's drivers |
| [NVIDIA's cards and CUDA](documentation/NVIDIA.md) | NVIDIA's driver in a virtual machine of its own, fetching it, and running programs on a card; what works and what is still to come |
| [Language models](documentation/MODELS.md) | Models that run on this computer: which suit it, fetching and keeping them, the engine on the processors and on NVIDIA's cards, the agent in writing, and the computer's own voice and listener |
| [Networking](documentation/NETWORKING.md) | The network and Wi-Fi services, the firewall and TLS |
| [Bluetooth](documentation/BLUETOOTH.md) | The Bluetooth service, pairing, headphones' audio, and Linux's drivers below them |
| [The web browser](documentation/BROWSER.md) | The browser, WebKit's port to Veda, and how pages are drawn |
| [C on Veda](documentation/C.md) and [Rust on Veda](documentation/RUST.md) | Programs, the POSIX layer and the toolchains |
| [Linking and loading](documentation/LINKING.md) | Static and dynamically linked programs, shared libraries, and loading them at run time from C, C++, Rust and Python |
| [Linux programs](documentation/LINUX.md) | Running Linux's programs as they were built: Linux compatibility, foreign mode, Linux roots, and the limits |
| [Python on Veda](documentation/PYTHON.md) | Python, its standard library, and CPython's port |
| [curl on Veda](documentation/CURL.md) | The `curl` command and libcurl: transfers by URL over HTTP/2 and TLS, in the Terminal and in C programs |
| [Packages](documentation/PACKAGES.md) | Installing software with `pkg`: the package manager, signed repositories, and changes that survive the power going |
| [Developing](documentation/DEVELOPING.md) | Commands, the system image and writing applications |
| [Libraries](documentation/DEPENDENCIES.md) | What Veda builds on, and what it keeps of its own |
| [Coding conventions](documentation/CODING.md) | How the code is written |

## Contributing

Contributions are welcome. [Contributing](CONTRIBUTING.md) covers how to
propose a change, the standards it meets, and how it is tested and
reviewed.

## License

Veda is free software under the
[GNU General Public License, version 3](LICENSE). Copyright © 2026 Vahid
Mohammadi. Its other parts (its fonts, firmware, toolchains, video
decoder, web engine, Python and the crates its programs are built with)
keep their own licences, whose texts the system carries in
`/system/licences` and Settings shows on its About page; see
[Licensing](documentation/LICENSING.md).
