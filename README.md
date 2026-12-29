<!-- SPDX-FileCopyrightText: © 2026 Vahid Mohammadi -->
<!-- SPDX-License-Identifier: GPL-3.0-only -->

<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="documentation/images/veda-dark.svg">
  <img src="documentation/images/veda-light.svg" width="260" alt="Veda">
</picture>

### The Agentic-Native Operating System

An open-source operating system you can talk to, written from scratch in Rust.<br>
Say what you need. Its agent does it in your apps, and asks first when it matters.

<a href="#quick-start"><picture><source media="(prefers-color-scheme: dark)" srcset="documentation/images/download-dark.svg"><img src="documentation/images/download-light.svg" height="44" alt="Download Veda"></picture></a>&nbsp;
<a href="#documentation"><picture><source media="(prefers-color-scheme: dark)" srcset="documentation/images/documentation-dark.svg"><img src="documentation/images/documentation-light.svg" height="44" alt="Documentation"></picture></a>

<br>

[![Veda 0.2.0: The Local LLMs, on YouTube: the Wi-Fi turned off and Veda still answering in a voice made on the computer, a reminder set by talking to it, and a bug in the scheduler found, fixed and tested](documentation/images/film.jpg)](https://www.youtube.com/watch?v=W1jP7KZsgck)

<sub>**Watch the film.** Veda talks with the Wi-Fi off, sets a reminder, and finds, fixes and tests a bug.</sub>

</div>

## Why Veda

An assistant bolted onto a system reads the screen and imitates a mouse. Veda was built around its agent.

- **It works inside your apps.** They tell the agent what they can do, more than 100 actions in all, and each runs the same code as your keyboard and mouse.
- **It stays on your computer.** Veda can listen, think and speak without the Internet, and the sound of your voice never leaves the machine.
- **It asks first.** Whatever is hard to undo waits for your OK. The system enforces that, not the model.
- **It is new all the way down.** Not a Linux distribution: the bootloader, the microkernel, the window system and the apps are Veda's own.

## Quick start

Try it from a USB stick. Veda runs in memory, leaves your disks alone and starts fresh every time. You need a PC with an Intel processor, 8 GB of memory and a 4 GB stick.

1. **Download** [Veda 0.2.0](https://github.com/vahmoh/Veda/releases/download/v0.2.0/veda-0.2.0-amd64.iso) (1.7 GB), and write it to the stick with [balenaEtcher](https://etcher.balena.io). This erases the stick.
2. **Prepare the PC.** In its firmware settings (often F2 or Del as it powers on), turn Secure Boot off, and VT-x and VT-d on.
3. **Start from the stick** (often F12 as the PC powers on), and choose **Try without installing**.
4. **Say hello.** Connect to your network. In **Settings → Language models**, fetch the voice and the model Veda suggests, a few gigabytes in all. Then say **"Hey Veda"**.

To use a model of Anthropic's or OpenAI's instead, enter your own key in **Settings → Agent**.

To keep Veda, choose **Install Veda** in the stick's menu. It goes on the disk [alone or beside Windows and Linux](documentation/INSTALLING.md).

> [!NOTE]
> Support for hardware is young: see [what works](documentation/DRIVERVM.md#status). AMD processors are supported in `main`, and will be in the next release.

<details>
<summary><b>Run it in a virtual machine</b>, on Linux</summary>
<br>

You need an Intel processor, KVM with [nested virtualization](documentation/DRIVERVM.md#building), and QEMU:

```bash
sudo apt install qemu-system-x86 qemu-system-gui ovmf
```

Then, in the folder with the download:

```bash
cp /usr/share/OVMF/OVMF_VARS_4M.fd veda-vars.fd
qemu-system-x86_64 -machine q35,kernel-irqchip=split -accel kvm -cpu max -smp 8 -m 8G \
  -device intel-iommu,intremap=on,eim=on \
  -drive if=pflash,format=raw,unit=0,readonly=on,file=/usr/share/OVMF/OVMF_CODE_4M.fd \
  -drive if=pflash,format=raw,unit=1,file=veda-vars.fd \
  -vga none -device VGA,addr=0x1,xres=1920,yres=1080 \
  -device virtio-tablet-pci,disable-legacy=on,iommu_platform=on \
  -device virtio-rng-pci,disable-legacy=on,iommu_platform=on \
  -netdev user,id=net0 -device virtio-net-pci,netdev=net0,disable-legacy=on,iommu_platform=on \
  -audiodev sdl,id=audio0 \
  -device virtio-sound-pci,audiodev=audio0,streams=2,disable-legacy=on,iommu_platform=on \
  -device qemu-xhci -drive id=stick,if=none,format=raw,readonly=on,file=veda-0.2.0-amd64.iso \
  -device usb-storage,drive=stick,bootindex=0,removable=on
```

</details>

<details>
<summary><b>Build it from source</b>, on Linux</summary>
<br>

You need an x86-64 processor, KVM with [nested virtualization](documentation/DRIVERVM.md#building), [Rust](https://rustup.rs), 40 GB of disk and, on Debian and Ubuntu, these packages:

```bash
sudo apt install qemu-system-x86 qemu-system-gui qemu-system-modules-opengl ovmf \
  build-essential bc curl rsync m4 flex bison meson ninja-build cmake nasm \
  libgmp-dev libmpfr-dev libmpc-dev python3 python3-mako python3-packaging python3-yaml
```

Then build Veda and start it in QEMU:

```bash
git clone https://github.com/vahmoh/Veda.git && cd Veda
cargo automation doctor      # says what is missing
cargo automation toolchain   # once, about half an hour
cargo automation run         # builds Veda and starts it
```

To talk with it, add `--speech --smp 8 --memory 8192` to `run`, and fetch a model in **Settings → Agent → Language model**. [Developing](documentation/DEVELOPING.md#commands) has the other commands: a USB stick of your own build, the web browser, Python and ARM64.

</details>

## Two ways to work

Keep your desktop, or hand over the screen. **Super+A** switches between the two, and nothing closes.

<table>
  <tr>
    <td><p align="center"><b>Desktop Mode</b><br>You work in windows. The agent helps from its corner.</p><img src="documentation/images/desktop.png" alt="Veda in Desktop Mode: the wallpaper, desktop icons and the taskbar, with the agent's window open and thinking over live previews of the Text Editor, where it wrote a Rust program, and Photos, both working in the background"></td>
  </tr>
  <tr>
    <td><p align="center"><b>Agentic Mode</b><br>You say what you want. The agent has the screen, and shows each step.</p><img src="documentation/images/agentic.png" alt="Veda in Agentic Mode, with the same request: at the left the agent's ring, the request typed to it, each thing it did as a ticked step and its answer, over the field to write in; at the right the stage, with the Text Editor live and large, showing the Rust program it wrote, and Photos under it; a shelf of both at the foot, and the time, network, sound, power and the way back to the desktop at the top right"></td>
  </tr>
</table>

Both pictures show one request: *"Write a Rust program that counts the words in a text file, and tell me which of my photos you like best."*

## Just ask

Every one of these is a sentence away.

<table>
  <tr>
    <td width="33%" align="center" valign="top"><img src="documentation/images/photos.png" alt="Photos showing a library of eight pictures"><br><sub><b>Photos</b><br>"Show me the lighthouse photo, full screen."</sub></td>
    <td width="33%" align="center" valign="top"><img src="documentation/images/music.png" alt="Music playing a song, with cover art and a spectrum visualiser"><br><sub><b>Music</b><br>"Play Neon Horizon."</sub></td>
    <td width="33%" align="center" valign="top"><img src="documentation/images/interceptor.png" alt="Interceptor: a chase at sunset on a road through the trees of the hills"><br><sub><b>Interceptor</b><br>"Start a chase at sunset."</sub></td>
  </tr>
  <tr>
    <td align="center" valign="top"><img src="documentation/images/editor.png" alt="The Text Editor showing a Rust program with syntax highlighting"><br><sub><b>Text Editor</b><br>"Write a Rust function that finds primes."</sub></td>
    <td align="center" valign="top"><img src="documentation/images/browser.png" alt="The Browser showing Veda's website, www.vedaos.org: the ring glowing over its starry sky, an aurora flowing below the name and what Veda is"><br><sub><b>Browser</b><br>"Open vedaos.org."</sub></td>
    <td align="center" valign="top"><img src="documentation/images/videos.png" alt="Videos playing an aurora timelapse, a picture from further on above its seek bar"><br><sub><b>Videos</b><br>"Play the aurora timelapse."</sub></td>
  </tr>
  <tr>
    <td align="center" valign="top"><img src="documentation/images/files.png" alt="Files showing pictures as thumbnails, with the Trash in its sidebar"><br><sub><b>Files</b><br>"Show me my Pictures folder."</sub></td>
    <td align="center" valign="top"><img src="documentation/images/gcc.png" alt="The Terminal, where GCC names an undeclared variable in a C program"><br><sub><b>Terminal</b><br>"Compile sum.c."</sub></td>
    <td align="center" valign="top"><img src="documentation/images/paint.png" alt="Paint with a synthwave sunset open, white stars drawn in its sky and Hello, Veda! written over it"><br><sub><b>Paint</b><br>"Write 'Hello, Veda!' across the sunset."</sub></td>
  </tr>
  <tr>
    <td align="center" valign="top"><img src="documentation/images/calculator.png" alt="The Calculator in Scientific mode showing the golden ratio"><br><sub><b>Calculator</b><br>"Work out the golden ratio."</sub></td>
    <td align="center" valign="top"><img src="documentation/images/settings-models.png" alt="Settings on the page of the agent's language model: the one Veda suggests for this computer, ready to fetch, the others folded below it, and Anthropic and OpenAI, each with a button to add a key"><br><sub><b>Settings</b><br>"Show me the language models."</sub></td>
    <td align="center" valign="top"><img src="documentation/images/lock-password.png" alt="The lock screen asking for the password over the wallpaper blurred: the user's picture in Veda's ring, the password half typed"><br><sub><b>Lock screen</b><br>"Lock the screen."</sub></td>
  </tr>
</table>

## Make your app agentic

Say what your app can do, and how much is at stake. Veda adds the voice, the consent and the memory.

```rust
use ui::agent::{self, Action, AppAgentInfo, Risk, Value, arg_str};

impl ui::App for Notes {
    fn update(&mut self, ui: &mut ui::Ui) { /* draws the window */ }

    fn agent_info(&self) -> Option<AppAgentInfo> {
        Some(agent::info(
            "Keeps notes.",
            vec![
                Action::new("add_line", "Adds a line to the note shown")
                    .param("text", "string", "The line", true)
                    .build(),
                Action::new("delete_note", "Deletes a note for good")
                    .param("name", "string", "The note's name", true)
                    .risk(Risk::Destructive) // Veda asks the user first, every time
                    .build(),
            ],
        ))
    }

    fn agent_invoke(&mut self, action: &str, args: &Value) -> Result<Value, String> {
        match action {
            "add_line" => self.add_line(arg_str(args, "text")?),
            "delete_note" => self.delete_note(arg_str(args, "name")?),
            _ => Err(format!("Notes cannot {action}")),
        }
    }
}
```

[Write your first app](documentation/DEVELOPING.md#writing-an-application), or read [how apps and the agent work together](documentation/AGENT.md#making-an-application-agent-compatible).

## Under the hood

<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="documentation/images/architecture-dark.svg">
  <img src="documentation/images/architecture-light.svg" width="760" alt="How Veda is built, from the top: the agent, part of the system, and the applications, each of which tells the agent what it can do; the services (windows, files, network, sound, accounts) and the driver VM, which contains Linux's drivers; the microkernel and hypervisor (isolation, scheduling, memory, messages); x86-64 PCs, and ARM64 in QEMU">
</picture>

</div>

- **A microkernel with capabilities.** A program can use only what it was handed. Services run in user space, and most start again by themselves if they fail.
- **Linux's drivers, contained.** They run in a virtual machine on Veda's own hypervisor, held in by the IOMMU. A driver that crashes takes down that machine, which Veda restarts, and never Veda.
- **A complete desktop.** A compositing window system, OpenGL ES 3.0, a web browser on WebKit, accounts, WPA3 Wi-Fi and a firewall that asks first.
- **Room for your programs.** Rust's standard library, GCC, Python and curl. Some programs built for Linux [run unchanged](documentation/LINUX.md).

[Architecture](documentation/ARCHITECTURE.md) explains how it all fits together.

## Documentation

**Use it**<br>
[Installing](documentation/INSTALLING.md) · [Agent](documentation/AGENT.md) · [Agentic Mode](documentation/AGENTIC.md) · [Language models](documentation/MODELS.md) · [Accounts](documentation/ACCOUNTS.md) · [Packages](documentation/PACKAGES.md) · [Linux programs](documentation/LINUX.md)

**Build for it**<br>
[Developing](documentation/DEVELOPING.md) · [Rust](documentation/RUST.md) · [C](documentation/C.md) · [Python](documentation/PYTHON.md) · [curl](documentation/CURL.md) · [Linking and loading](documentation/LINKING.md) · [Coding conventions](documentation/CODING.md)

**Look inside**<br>
[Architecture](documentation/ARCHITECTURE.md) · [Driver VM](documentation/DRIVERVM.md) · [File system](documentation/FILESYSTEM.md) · [Networking](documentation/NETWORKING.md) · [Bluetooth](documentation/BLUETOOTH.md) · [Browser](documentation/BROWSER.md) · [NVIDIA and CUDA](documentation/NVIDIA.md) · [Libraries](documentation/DEPENDENCIES.md)

## Contributing

Veda is young, and there is room to shape it: AMD support, the agent's memory and faster TLS all arrived as pull requests.

- **Try it, and say how it went.** [Open an issue](https://github.com/vahmoh/Veda/issues/new) with your PC's model and what worked. Reports from real PCs help most of all.
- **Write an app.** [Developing](documentation/DEVELOPING.md#writing-an-application) takes you from an empty crate to the start menu.
- **Improve the system.** Pick an [open issue](https://github.com/vahmoh/Veda/issues), or bring an idea of your own. [Contributing](CONTRIBUTING.md) explains how a change gets in.

## License

Veda is free software under the [GNU General Public License, version 3](LICENSE). Copyright © 2026 Vahid Mohammadi. What others made keeps its own licence: see [Licensing](documentation/LICENSING.md).
