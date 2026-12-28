<!-- SPDX-FileCopyrightText: © 2026 Vahid Mohammadi -->
<!-- SPDX-License-Identifier: GPL-3.0-only -->

# Installing Veda

Veda can be tried from a USB stick without changing the computer, and it
can be installed on the computer's disk: on a new or erased disk, or
**beside the systems already there**, Windows and Linux among them. An
installed Veda has partitions of its own, keeps the person's files across
restarts, and is one of the systems the computer's firmware starts. It
works with GRUB both ways round: Veda's loader offers the other systems,
and GRUB's menu can start Veda.

This document says how to install Veda, how the computer starts
afterwards, what is on the disk, how an installation is made so that the
other systems are safe, what it does not do yet, and why it is built the
way it is. The code is `implementation/libraries/disks` (partition
tables and where an installation goes), `implementation/libraries/bootorder`
(the firmware's boot entries, and what an installation leaves for the
loader), `implementation/services/installer` (the service that installs),
`implementation/applications/install` (its window) and
`implementation/bootloader` (the loader, which tells the firmware of an
installed Veda).

**Contents:** [Installing](#installing) · [Starting the computer afterwards](#starting-the-computer-afterwards) · [Encrypted files](#encrypted-files) · [With GRUB](#with-grub) · [With Windows](#with-windows) · [What is on the disk](#what-is-on-the-disk) · [Removing Veda](#removing-veda) · [How it fits together](#how-it-fits-together) · [How a disk is written](#how-a-disk-is-written) · [The loader and the firmware](#the-loader-and-the-firmware) · [Security](#security) · [Limits](#limits) · [Decisions](#decisions) · [Testing](#testing) · [What comes next](#what-comes-next)

## Installing

**Before.** Save what matters on the computer somewhere else: an
installation changes a disk's partition table, and a backup is the one
protection against every fault at once. To put Veda beside another
system, free space for it with that system's own tool (Windows' *Disk
Management*, *Shrink Volume*; GParted or the installer of a Linux): Veda
moves and shrinks nothing, and installs into space that is free. At
least 7.5 GB are needed in one piece, or 6 GB for a system without
[speech](MODELS.md#speech) (and half a gigabyte more on a disk
without an EFI system partition); with 20 GB and more Veda has a
partition for language models too. Shut the other system down fully (Windows: *Restart*,
not *Shut down*, which hibernates; no hibernated Linux), and if Windows'
disk is encrypted with BitLocker, have its recovery key at hand
([With Windows](#with-windows)).

1. Write the live system to a USB stick (`cargo automation iso`, see
   [Developing](DEVELOPING.md#the-live-system)), and start the computer
   from it in UEFI mode, with Secure Boot off.
2. In the stick's menu, choose **Install Veda**. Veda starts as it does
   to be tried, with the *Install Veda* window open. (*Try without
   installing* starts no disk driver, so that a Veda that is only tried
   cannot touch the computer's disks; *Install Veda* in the applications
   of such a Veda says how to get here.)
3. The window shows each disk as it is and as it would be, and the ways
   Veda can go on it:

   | Way | What happens | Offered when |
   |-----|--------------|--------------|
   | **Install Veda beside** what is there | Veda takes free space of the disk, as much as the slider gives it. Nothing on the disk is changed. | The disk has a sound GUID partition table, 7.5 GB free in one piece (6 GB without speech), and an EFI system partition with room for Veda's loader (or room to make one) |
   | **Install Veda anew, and keep its files** | The system of the Veda on the disk is written again. Its home and its language models are kept. | A Veda is on the disk, whole |
   | **Erase the disk and install Veda** | Everything on the disk is lost. | The disk is large enough |

   A way that is not offered says why. Veda proposes only what loses
   nothing: the free space, or installing anew; erasing has to be chosen.
4. **Start Veda first, with a menu to choose the other systems** (ticked
   at first) makes Veda what the computer starts; without it the computer
   goes on starting what it starts now, and Veda is started from GRUB's
   menu or the firmware's ([With GRUB](#with-grub)).
5. **Encrypt my files** (off at first) keeps your files from whoever
   takes the computer. You choose a password of at least 8 characters,
   which Veda then asks for each time the computer starts. **If you
   forget it, your files are lost** ([Encrypted files](#encrypted-files)).
   Installing anew keeps the files as they are, encrypted or not.
6. **Install…** asks once more, in words that say what happens to the
   disk. A disk that holds anything is erased only after *I know that
   this cannot be undone* is ticked. The installation takes about a
   minute on an NVMe disk. One beside other systems can be stopped until
   Veda's loader is written, and the disk is then as it was; one that
   erases the disk, or writes a Veda anew, runs to its end once begun.
7. **Restart now**, with the stick still in: Veda's loader on the stick
   tells the computer's firmware of the installed Veda and starts it.
   Take the stick out once Veda has started.

The window works from the keyboard: Up and Down choose the way, Left and
Right the room for Veda, Tab the disk, F whether Veda starts first, E
whether the files are encrypted, Enter goes on, Space ticks, Esc goes
back.

A newly installed Veda has one account without a password, as the live
system has; [Accounts](ACCOUNTS.md) says how to give it one and add
others.

## Starting the computer afterwards

The computer's firmware keeps a list of the systems it can start (its
*boot entries*) and their order. An installed Veda is one entry among
them, named **Veda**; the others stay as they are.

* **Veda first.** The firmware starts Veda's loader. If the computer has
  other systems, the loader shows them for five seconds, Veda first:

  ```
  Choose a system to start

   Veda
   Windows Boot Manager
   ubuntu

  Up and Down to choose, Enter to start
  Starting in 5 s
  ```

  Any key stops the countdown. Another system is started by the firmware
  itself, after a restart of a second or two: the loader names it as the
  system to start next, once, and restarts the computer. It is then
  started exactly as if it had been chosen in the firmware's own menu,
  which is what BitLocker and a measured boot expect. The menu lists what
  can be started: an entry whose system is gone (its disk erased or taken
  out) is left out. A computer with Veda alone shows no menu.
* **Veda last.** The computer starts what it did. Veda is started from
  the firmware's boot menu (often F12, F8 or Esc at power-on), or from
  GRUB's menu.

The order can be changed at any time in the firmware's setup, or from
Linux with `efibootmgr -o`, or by installing Veda anew with the box
ticked the other way.

If Veda's loader cannot start Veda (its partition was deleted, say), it
says why for a few seconds and hands the computer back to the firmware,
which goes on with the next system in its order. Veda never leaves a
computer at a prompt it cannot get past.

**If the stick was out at the first restart**, the firmware has not been
told of Veda yet. Start the computer from the stick once more (its loader
does the telling whenever it runs, and its menu then has **Start the Veda
on this computer**), or choose Veda in the firmware's own boot menu, or
add it to GRUB.

## Encrypted files

If you had your files encrypted as you installed Veda, its loader asks
for their password at each start, before anything of the system runs:

```
Your files are encrypted

Type your password, then press Enter.

********

Press Esc to start Veda without your files.
What you save is then in memory, and gone when Veda ends.
```

After a wrong password it asks again. Esc is for whoever only wants to
use the computer: the files on the disk stay as they are. The password of
an [account](ACCOUNTS.md) is another one, which Veda asks for afterwards.

An administrator can change the password in **Settings → Users**, under
**Password for your files**. You type the current one once and the new one
twice, and it takes a moment, however many files there are. If the power
goes meanwhile, one of the two opens your files: try both.

Whoever takes the computer while it is **off**, or its disk, cannot read
your files. Its limits:

* **A forgotten password cannot be reset**, by anybody. The files are
  then lost, but for what was saved somewhere else.
* **A new password does not help against an old copy.** Whoever knows the
  old password and copied the disk while it was still in use can open that
  copy, and with what is in it the files of today too. If that may have
  happened, save the files somewhere else and make a new home
  ([Limits](#limits)).
* **A computer that is on** has the key in its memory, asleep or with its
  screen locked too. Shut it down before you leave it alone.
* **It does not hide** that Veda is on the disk, or how full its home is.
  The system and the language models are not encrypted.
* **It does not notice changes.** Whoever had the computer in their hands
  may have damaged the files, or put another loader in the place of
  Veda's, which keeps the password you type.

## With GRUB

GRUB and Veda's loader are both programs the firmware starts from the EFI
system partition, each in a directory of its own, and neither changes the
other's files.

**Veda's loader starts GRUB**: where Veda is first, its menu has the
entry of the Linux (`ubuntu`, `fedora`, `debian`…), which is GRUB.

**GRUB starts Veda**: Veda's installer leaves an entry for GRUB's menu
and a script that adds it, on the EFI system partition. From the Linux
whose GRUB is to offer Veda:

```sh
sudo sh /boot/efi/EFI/veda/add-to-grub.sh
```

(the partition may be mounted at `/efi` or `/boot` instead). The script
writes one file, `/etc/grub.d/25_veda`, and has GRUB make its menu again
(`update-grub`, or `grub2-mkconfig` where the distribution names it so);
`add-to-grub.sh remove` takes it out again. The entry is:

```
menuentry 'Veda' --class veda --class os {
	insmod part_gpt
	insmod fat
	insmod chain
	search --no-floppy --fs-uuid --set=root 1A2B-3C4D
	chainloader /EFI/veda/vedax64.efi
}
```

It names the EFI system partition by its file system's serial number, so
it holds whichever disk the firmware counts first, and it survives every
update of the Linux's kernel and of GRUB, as files in `/etc/grub.d` do.
Veda's loader sees that another loader started it and shows no menu of
its own: one menu, then Veda.

Veda does not run the script itself, because that would mean writing to
another system's partition. A distribution's `os-prober` does not know
Veda yet, so its installer and `update-grub` do not find Veda by
themselves.

Installing or updating a Linux afterwards may put its GRUB first again
in the firmware's order. Nothing of Veda's is lost: it is started from
GRUB's menu or the firmware's, and the order can be changed back.

## With Windows

Windows' boot manager is another entry of the firmware's, on the same EFI
system partition, and Veda's loader offers it as **Windows Boot Manager**.
Three things are Windows' own:

* **BitLocker.** Where Windows' disk is encrypted (many laptops are, as
  *Device encryption*), Windows may ask for its recovery key the first
  time it starts after the computer's start order changed. The installer
  says so when it sees BitLocker. The key is in the Microsoft account the
  computer was set up with (aka.ms/myrecoverykey); have it before
  installing, or suspend BitLocker in Windows for the next restart.
* **Fast Startup** hibernates Windows when it is shut down. A hibernated
  system expects the disk as it left it: restart Windows instead of
  shutting it down before installing, or turn Fast Startup off.
* **Updates** of Windows now and then put its boot manager first again.
  As with Linux, nothing of Veda's is lost, and the order can be changed
  back.

## What is on the disk

Veda has up to three partitions of its own, each of a type of its own in
the GUID partition table, so that every system and tool sees them as
another system's:

| Partition | Name in the table | Type GUID | Holds |
|-----------|-------------------|-----------|-------|
| System | `Veda` | `EF57B965-1E27-455E-9068-216B2553EF67` | FAT32: `\VEDA\INITRD.IMG` (the whole system but the kernel, read-only), `\VEDA\BOOT.CFG`. Room for two systems, 2 GB at least (about 3.5 GB for a system with speech). |
| Home | `Veda home` | `4606EA6E-27FC-401E-88D6-7CD5B30CCE85` | The home directories, as the file system service keeps them ([Architecture](ARCHITECTURE.md#storage-and-files)). What the other two leave, 4 GB at least. |
| Models | `Veda models` | `7CE58C75-2B09-4D19-BC29-9898E54B5137` | Language models ([Language models](MODELS.md)). A quarter of what the system leaves, 8 to 128 GB; none where the home would then have less than the models. |

On the **EFI system partition**, which every system on the disk shares,
Veda has one directory, as each of them has:

| File | What it is |
|------|------------|
| `\EFI\veda\vedax64.efi` (`vedaaa64.efi` on ARM64) | Veda's loader, with the kernel in it, which the firmware's entry starts |
| `\EFI\veda\LOADER.CFG` | Which partition Veda's system is on (by its GUID), whether Veda starts first, how long its menu waits, and this installation's number |
| `\EFI\veda\grub.cfg`, `add-to-grub.sh` | The entry for GRUB's menu, and the script that adds it |
| `\EFI\veda\README.TXT` | What the directory is, and how to remove Veda |

The loader is also put at `\EFI\BOOT\BOOTX64.EFI`, where firmware looks
when it knows no entry, but only where that file is absent or already a
loader of Veda's: another system's is never replaced. A disk without an
EFI system partition gets one (512 MB, or 1 GB on disks of 64 GB and
more).

The boot configuration names Veda's partitions by their GUIDs
(`home=<GUID>`, `models.disk=<GUID>`), so Veda finds its own whichever
disk the firmware or a driver counts first, and never takes another
disk's partition for its home.

## Removing Veda

From another system: delete the partitions named `Veda`, `Veda home` and
`Veda models` (the space is then free again, to extend a neighbour into),
delete the directory `EFI\veda` on the EFI system partition, and delete
the entry **Veda** from the firmware's list (`efibootmgr -b NNNN -B` on
Linux, `bcdedit /enum firmware` and `/delete` on Windows, or the
firmware's setup). If Veda was added to GRUB, run
`add-to-grub.sh remove` first. `\EFI\veda\README.TXT` says the same on
the disk itself.

## How it fits together

```
  the stick's loader ── "Install Veda" ──▶ Veda, started with `install`
        │                                        │
        │ notes the installation,                ├─ nvme: the computer's disks
        │ and that it starts next                ├─ installer (service): reads the disks,
        │                                        │   plans, writes, reports
        ▼                                        └─ Install Veda (window): shows, asks,
  after the restart: tells the firmware               follows
  of the new Veda, and starts its loader
```

* **The stick's loader** (`implementation/bootloader`) adds `install` to
  the kernel's command line when *Install Veda* is chosen.
* **`init`** then starts the `installer` service, which is in no other
  Veda, and gives it the system image the computer started from: what
  runs is what is installed, byte for byte, with nothing fetched.
  `device-manager` starts the disk driver, which a Veda that is only
  tried never does. The session's home stays in memory.
* **The disk driver** (`nvme`) gives a whole disk to the installer alone
  (`proto::block::may_use`): a disk's sectors are below every file
  system's access rules.
* **The installer** (`implementation/services/installer`) reads each disk
  and says what it holds and which ways Veda can go on it
  (`survey.rs`), decides where an installation goes
  (`disks::layout`), and writes it (`install.rs`), reporting how far it
  is. It answers the *Install Veda* application, in an administrator's
  session, and no other program a person or a package can start
  ([Security](#security)).
* **The window** (`implementation/applications/install`) draws the disk
  as it is and as the installer says it would be, and asks. What it
  proposes and says is in its library (`library.rs`), tested on the host.

The installer's protocol is `proto::installer`: `disks`, `preview` (what
a disk would hold), `start`, `progress`, `cancel`, `restart`. A preview
is computed by the code that installs, so what the picture shows is what
is written.

## How a disk is written

A disk other systems live on must be right at every moment, because the
power can go at any of them. The order of the writes is what makes it so
(`implementation/services/installer/source/install.rs`):

**Beside what is there**, everything is written where nothing is, and the
partition table last:

1. Veda's system partition, a new file system with the system image, into
   free space; then read back and compared with what was to be written.
2. The first sectors of what will be Veda's home and model partitions are
   cleared, so that nothing an older system left in that space is taken
   for a home. If the files are to be encrypted, a new home is put there,
   and read back.
3. A new EFI system partition, if the disk has none, also into free
   space.
4. Veda's loader and its files, into Veda's own directory on the EFI
   system partition: the first write to anything another system uses,
   and one that adds files and changes none of theirs.
5. The partition table, the backup copy first and then the primary
   (`disks::gpt::Table::write`), so that the disk has a whole table at
   every moment. This is when Veda's partitions come to exist. If the
   disk refuses a write of it part way, the table as it was is put back,
   the copy that is not whole first (`Table::put_back`), so that a whole
   one is there throughout that too; then both copies are read back and
   compared with what was written.

Until step 4 the installation can be stopped, and the disk's partitions
and their contents are then exactly what they were: the space written to
is still free space. From step 4 it runs to its end, which takes a
moment.

**On the whole disk** nothing is kept, so the old table goes first: a
disk that loses power part way is an empty disk, not one whose table
names partitions that are half overwritten. **Anew over a Veda** writes
that Veda's system partition and its loader again, and neither its home,
its models nor the table. Cut short, it leaves an image that is not whole,
or not of the build of the loader there: that loader does not start it,
says so, and Veda has to be installed again.

What keeps the installer from harming a disk:

* **It reads before it writes, and refuses what it does not wholly
  understand.** A partition table is changed only if the copy every system
  goes by is whole and passes its checksums, the backup's place is the
  disk's end, the protective MBR is a plain one (a hybrid MBR, as Boot
  Camp made them, is refused), and no partitions overlap
  (`disks::gpt::Table::open_to_change`). The other copy need not be whole
  or the same: a write that the power cut short leaves exactly one copy
  that is, and the installer's own write puts the other right, the whole
  one staying whole until it is. A table damaged in any other way is never
  repaired: the system that uses the disk can do that, knowing what it
  means by it.
* **It writes only where the table says nothing is**, and checks that
  again as it begins: the disk is read anew, and an installation starts
  only if the disk is still what the person was shown (the survey's
  token). Every write is bounded to the span its step was given.
* **The EFI system partition is added to, never rewritten.** Veda's own
  FAT code (`installer::fat`) checks the file system before it touches
  it (its boot sector, its tables' agreement, the directory chains it
  follows) and refuses one with faults or with too little room, saying
  which. It writes new
  clusters and directory entries for Veda's files, keeps both file
  allocation tables and the free-space counts right, and changes no
  other file. It reads and writes FAT32 and FAT16; FAT12, which no
  system makes for a partition this size, is refused.
* **Nothing is moved or shrunk.** Shrinking a file system is the riskiest
  thing an installer does, and each system has a tool that does it
  knowing its own file system. Veda installs into space that is already
  free.
* **A failure says what state the disk is in**: untouched, or as it was
  but for free space, or what to do next. The other systems' entries in
  the firmware are not changed by any of it.

## The loader and the firmware

Veda runs no firmware code once it has started: the kernel never calls
UEFI's runtime services, which on real computers are the least tested
code there is, and which a compromised system could otherwise use to
change how the computer starts. So Veda cannot add its own boot entry
from the installer, as other systems do with `efibootmgr`. **The loader
does it**, while the firmware's boot services are still there
(`implementation/bootloader/source/installed.rs`):

* **Telling the firmware.** Whenever a loader of Veda's runs, the
  stick's or an installed one, it looks for installed Vedas on the
  computer's disks (`\EFI\veda\LOADER.CFG` on an EFI system partition)
  and, for each the firmware has not been told of, makes a boot entry
  (`Boot####`: *Veda*, the partition by its GUID, the loader's file) and
  puts it first or last in `BootOrder`, as the installation asked. An
  entry that starts the same file on the same partition is used again,
  not doubled; one the firmware cannot read is taken for another
  system's, and its number is not used. The installation's number goes
  into a variable of Veda's own (`VedaRegistered`), so this is done
  **once** per installation: an order the person changes afterwards, or
  an entry they delete, stays as they made it.
* **The first restart.** *Install Veda* in the stick's menu notes which
  Vedas the computer has (`VedaInstalling`) and names the stick as what
  the firmware starts next (`BootNext`). After the installation the
  firmware starts the stick's loader again, which finds a Veda that was
  not there before, tells the firmware of it, and starts it at once, with
  no menu.
* **From the stick, an installed Veda starts by its own loader**, after
  an installation as from the stick's menu: the stick's loader has the
  firmware load and start `\EFI\veda\vedax64.efi`, and is done. The two
  can be of different versions, each with its own kernel.
* **Firmware that connects little.** Firmware that starts quickly (and
  OVMF, when told what to start from) connects only the disk it starts
  from. The loader connects the controllers of the computer's disks
  itself before it looks for installed Vedas or for another system's
  loader, and only those: PCI's mass storage class, and SD cards' hosts.
* **The menu** is shown only where Veda is first and the firmware
  started the loader. The loader looks at the program that started it: if
  that one is a file on a disk, as GRUB and the stick's loader are, Veda
  has been chosen there already. The firmware's own boot manager is none.
* **Starting another system** sets `BootNext` and resets the computer,
  instead of loading the other loader from Veda's: the other system then
  sees the computer as the firmware starts it, with the measurements
  (TPM) and the memory map it expects.
* **The password of encrypted files.** The loader reads the first and the
  last block of the home that Veda's configuration names. If the key to
  it is there, locked with a password, it asks for the password
  (`unlock.rs`) and hands the key on: to the kernel, in a page of its own
  that the boot information names, from there to `init`, and from `init`
  to the file system service alone. None of them keeps a copy. The kernel
  also wipes all memory that the firmware used, which can still hold the
  keys that were pressed, before anything else gets it.
* **Failing safely.** An installed loader that cannot start Veda says why
  and returns with an error to what started it. That makes the firmware
  go on with the next entry, and GRUB show its menu again. The stick's
  loader, with nothing to go on to, says what is wrong and stays.

What an installation leaves for the loader (its configuration, and where
its files are) is in the library `bootorder`, which the installer and the
loader share, with the device paths and boot entries that the loader reads
and writes. What the loader alone decides (Veda's place in `BootOrder`,
which installations the firmware has been told of, the password as it is
typed) is in a library of its own
(`implementation/bootloader/source/library.rs`). Both are `no_std` and
allocate nothing, and are tested on the host, with entries as real firmware
writes them. The loader's file carries the words *Veda's loader for UEFI*
(`bootorder::MARK`), by which the installer knows a loader of Veda's at the
removable-media path from another system's; the build fails if they are
missing.

## Security

* **Who may install.** The installer answers the *Install Veda*
  application of the system image, in an administrator's session, and
  the programs the kernel command line asks for (the tests'); who is
  calling is `init`'s word, not the caller's
  (`proto::accept_with_identity`). A program started in the Terminal
  speaks for the Terminal, and a package cannot take a system
  application's name, so neither is the installer's application. The
  installer exists only in a Veda started to install.
* **Whole disks** are given by the disk driver to the installer alone,
  and partitions each to their one user (a home to the file system, the
  models to the models service).
* **Erasing asks twice**, in words that name the disk and what is lost,
  and the second time with a box to tick.
* **What is installed is what runs**: the system image is the one the
  computer started from, already in memory, and the loader, with the
  kernel in it, is a file of that image; nothing is downloaded during an
  installation, and what was written is read back and compared.
* **A key that came with the image** for a language model service, as an
  image for development may have one, is installed with it, on a partition
  that is not encrypted even where the home is: whoever has the disk has
  the key ([The
  agent](AGENT.md#a-key-that-comes-with-the-system)). An image without one
  puts none on the disk.
* **Firmware variables** the loader writes are few and bounded: one boot
  entry, `BootOrder`, `BootNext`, and two small ones of Veda's own under
  its own vendor GUID, visible to boot services only. Everything read
  from the firmware (entries, device paths, the order) is parsed as
  untrusted input, with fixed limits and no allocation.
* **Secure Boot** is not supported yet: Veda's loader is not signed, so
  Secure Boot has to be off, for the stick and for an installed Veda
  ([Limits](#limits)).
* **The home is encrypted only if that was chosen.** Without it, whoever
  has the computer can read the home partition from another system. All
  blocks of an encrypted home but the four that say what it is are
  encrypted with AES-256 in XTS mode, with a key of random bytes made as
  Veda is installed. On the disk that key is locked with the password:
  ChaCha20-Poly1305, under what Argon2id makes of the password with 256 MB
  of memory, which takes a PC about half a second for each guess
  (`implementation/libraries/encryption`). Neither the password nor the
  key reaches a log or the kernel's command line, and each program wipes
  them once it is done with them. What this leaves open is under
  [Encrypted files](#encrypted-files).

## Limits

* **UEFI and GPT only.** Veda starts with UEFI. It installs beside other
  systems on disks with a GUID partition table; a disk with the older
  MBR table can only be erased and taken whole.
* **Secure Boot off.**
* **NVMe disks.** Veda's own disk driver is for NVM Express; SATA, eMMC
  and USB disks are not installed on yet. Intel's RST (RAID) mode hides
  an NVMe disk from every system but Windows: the firmware's setup has
  it as *AHCI/NVMe* instead.
* **Sectors of 512 bytes.** Disks with 4096-byte sectors (few, among
  consumer disks) are refused.
* **Free space is not made.** Veda does not shrink Windows or Linux.
* **Encryption is chosen once**, as Veda is installed: a home that is not
  encrypted cannot be encrypted later. That takes a new home: save the
  files somewhere else, and erase the disk with the installer, or remove
  Veda and install it again.
* **One Veda per disk** is installed anew or beside; a second Veda on the
  same disk is not offered.
* **No updates in place yet.** A newer Veda is installed anew from a
  newer stick, which keeps the home and the models. The system partition
  has room for two systems, for updates that write the new one beside
  the one that runs.
* **`os-prober` does not know Veda**, so GRUB gets Veda's entry from
  `add-to-grub.sh`, by hand, once.
* **Firmware that keeps no variables**, or refuses new entries (a few
  do), is started from its boot menu or the removable-media path; the
  loader says so in its log.
* **Hibernation.** Do not install while another system on the disk is
  hibernated.
* **ARM64** installs the same way, from the same code; the installation
  scripts have run on AMD64 only, where the build machine has a GRUB to
  test with.

## Decisions

* **No shrinking, no moving.** An installer that resizes NTFS or ext4
  takes on the whole of those file systems' consistency, on disks it has
  never seen. Each system ships a tool that does it. The cost is one
  step for the person, in a tool they know.
* **The partition table last.** Writing Veda's partitions into free
  space first means the dangerous moment is one small write that is done
  or not done, with the backup table written first.
* **A FAT writer of Veda's own**, small and strict, instead of a general
  FAT library: it has to refuse more than it accepts, write only what it
  adds, and say why in words a person can act on. A general library
  (`fatfs`) checks it in the tests: every file system Veda writes is
  read by it, and the host's `fsck.vfat` checks the disks of the
  installation scripts.
* **The loader registers Veda**, because Veda runs no firmware code
  after boot. It also makes the entry right on computers where the
  installer could not have known the firmware's view of the disk.
* **`BootNext` and a reset to start another system**, instead of
  chain-loading: a second or two slower, and right for BitLocker, for
  measured boot and for whatever the other loader assumes.
* **GRUB's entry is added from Linux**, by a script the person runs:
  Veda writes to no other system's partition, and `/etc/grub.d` is where
  distributions keep such entries across their updates.
* **Veda's own partition types**, not Linux's or Microsoft's "basic
  data": no other system mounts, checks or "repairs" them, and Veda
  takes nothing for its own that is not.
* **The loader asks for the password**, not the system: one screen, before
  anything else, on every computer the firmware has a keyboard for. The
  files are then there from the first moment of the system, as they are
  without encryption.
* **Installing needs its own start.** A Veda that is tried has no disk
  driver running at all; that is a promise a person can rely on, and
  worth the menu entry.

## Testing

* **`disks`**: tables as real disks have them, damaged ones,
  hybrid MBRs, the layout's arithmetic at its edges, that a changed
  table is written backup first, and that a whole table is there at
  every write of a table and of putting one back.
* **`bootorder`**: device paths and boot entries as firmware
  writes them, malformed ones, the loader's configuration.
* **`bootloader`**, its library: the order's edits, the installations it
  has told the firmware of, that it takes the system image of its own build
  alone, the partition the files are on, the line their password is typed
  on.
* **`installer`**: surveys of disks as Windows and Linux
  leave them; installations on disks in memory, each then read by
  `fatfs` and by Veda's own reader; **a power failure at every write**
  of an installation beside another system, after each of which the
  other system's partitions and files are checked to be what they were
  and the table to be whole; a disk that refuses a write of the table
  and then takes writes again; stopping an installation; the FAT writer
  against faulty and full file systems; a home that is encrypted, which
  only its password opens.
* **`encryption`**: blocks as IEEE 1619's examples and OpenSSL have them;
  locks with a wrong password, with every byte damaged, and with costs
  that no computer could pay; what a password can be.
* **`install`**: what the window proposes, says and asks for
  every kind of disk.
* **In QEMU** (`validation/ui/install-*.vts`, with OVMF, a USB stick
  and an NVMe disk; `requires disk-tools`): a whole disk
  (`install-whole`); beside a Linux with **a real GRUB** built by the
  host's `grub-mkstandalone`, Veda first (`install-beside`: Veda's menu
  starts GRUB, whose menu starts Veda) and GRUB first (`install-grub`);
  erasing a disk a Linux is on, with the firmware's entry of the system
  that is gone (`install-erase`); installing anew over a Veda, keeping
  its home (`install-renew`); encrypting the files, then starting with a
  wrong password, the right one and none (`install-encrypted`), and
  changing the password (`settings-files-password`, which resets the
  computer as soon as that is done: the old one opens nothing); and
  stopping an installation under way, which leaves the disk as it was,
  then installing after all (`install-stop`). After each, the host checks the
  disk: `sgdisk -v` finds no fault with the partition table, `fsck.vfat`
  none with the FAT file systems, and what was Linux's is what it was:
  its partitions where they were, the data the test put at the start,
  the middle and the end of Linux's partition, and its GRUB's files
  (`automation/source/target.rs`).

Not tested by a machine: Windows itself (the tests' disks are laid out as
Windows lays them out, with its partition types and BitLocker's
signature), and the firmware of real computers, which differs in what it
keeps and connects. [Developing](DEVELOPING.md#the-live-system) says how
to run the scripts.

## What comes next

* Signing the loader, and with it the kernel, for Secure Boot.
* Updates in place: the new system's image into the second half of the
  system partition, and its loader beside the one that runs, which stays to
  fall back to.
* SATA and eMMC disks, with their drivers; disks with 4096-byte sectors.
* An `os-prober` rule for Veda, offered to the distributions.
* Encrypting a home that is not.
* An installation from a running, installed Veda onto another disk.
