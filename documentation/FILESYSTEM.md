<!-- SPDX-FileCopyrightText: © 2026 Vahid Mohammadi -->
<!-- SPDX-License-Identifier: GPL-3.0-only -->

# A home on its disk

**A proposal of 24 December 2026, of which the first [stage](#stages) is
built:** the format's code and its tests, which nothing uses yet. `/home`
still works as [Architecture](ARCHITECTURE.md#storage-and-files) says.

Veda keeps `/home` in memory and writes all of it to the disk at every
save. This document proposes a file system that keeps it on the disk: a
file is read when it is asked for, and a save writes only what changed.

**Contents:** [In short](#in-short) · [Why](#why) · [What it must do](#what-it-must-do) · [What was weighed](#what-was-weighed) · [The format](#the-format) · [Saving](#saving) · [The service](#the-service) · [What stays, and `/tmp`](#what-stays-and-tmp) · [Moving an old home](#moving-an-old-home) · [The installer](#the-installer) · [Damage and security](#damage-and-security) · [What it costs](#what-it-costs) · [Limits](#limits) · [Testing](#testing) · [Stages](#stages) · [To decide](#to-decide) · [The layout in bytes](#the-layout-in-bytes)

## In short

| | Today | With this design |
|---|-------|------------------|
| A home may hold | What fits in the computer's memory, and in half its partition | What fits in its partition |
| Saving a small file writes | The whole home: 542 MB for a home of 542 MB | 32 to 68 KiB, in homes of 0.7 to 70 GB |
| Meanwhile, other programs | Wait: `ls` took up to 2.9 s | Are answered |
| Starting reads | The whole home | 0.3 to 4.7 MB |
| A power cut loses | The last few seconds | The last few seconds |
| Memory taken | The whole home | A cache of 32 to 512 MiB |

The left column is measured, or read from the code. On the right, what is
written and read is measured on the code of [stage 1](#stages). The rest
is what the design sets out to do.

**The recommendation** is a small format of Veda's own, made for this one
job, because no library found does it
([What was weighed](#what-was-weighed)). The danger is plain: a fault in
it can lose files, and nobody else will have met that fault first. So its
tests come before its use. They found faults, and now cut its power
two million times without losing anything that a finished save held
([Testing](#testing)).

Three choices are open: [To decide](#to-decide).

## Why

Measured on Veda 0.2.0 in QEMU, with the disk in the host's memory; a
real disk is slower:

| Home | Saving a file of 3 bytes writes | `sync` takes | `ls` meanwhile | The start reads it in |
|------|-------------------------------|--------------|----------------|-----------------------|
| 542 MB | 542 MB | 1.05 s | 0.85 s | 1.4 s |
| 1,625 MB | 1,625 MB | 3.05 s | 2.9 s | 3.6 s |

* **Wear.** A file of 2 bytes saved once a second for 20 seconds, in a
  home of 1.08 GB, wrote 7.2 GB.
* **Room.** With 2 GB of memory, writing stopped with "no space left" at
  584 MB, while 7.5 GiB were shown free (measured in `/tmp`, which the
  same check guards).
* **A home that does not open.** Copies share their contents in memory
  but not on the disk, so a home can outgrow what the next start can load.
  A file of 325 MB copied seven times left a computer with 2 GB of memory
  at a black screen: the VFS ran out of memory as it started. With 6 GB
  the same disk opened, its files whole.

## What it must do

1. **One moment.** After a power cut, `/home` is as it was at one moment,
   never a mixture of two. The package manager's recovery relies on it
   ([Packages](PACKAGES.md#making-a-change-and-recovering)), and so does
   every program that forgets `fsync`:
   [a study of eleven programs](https://www.usenix.org/conference/osdi14/technical-sessions/presentation/pillai)
   found 60 places where they assume more than file systems promise.
2. **Read on demand**, with a cache of bounded size.
3. **Write what changed**, and no more than a few blocks beside it.
4. **Nobody waits** for another program's disk access.
5. **The disk is not trusted.** What is damaged, or made to do harm, gives
   an error and never ends the VFS, since that ends the system. A home
   that cannot be read is never written.
6. **The `vfs` and `file` protocols stay as they are**, so no program
   changes.
7. **Room in the format from the start** for what Linux's programs expect:
   symbolic and hard links, permission bits, owners, extended attributes
   and files with holes.
8. **An old home moves by itself**, and a move that fails leaves it whole.

## What was weighed

| Way | For | Against |
|-----|-----|---------|
| **A format of Veda's own** (recommended) | Does what the list above asks and nothing else, in some 2,600 lines (stage 1); runs on the VFS's one thread; its rules are borrowed from ZFS and btrfs, where they are long proven | Its code is not proven. Every fault in it is Veda's to find |
| [`redb`](https://docs.rs/redb/5.0.1/redb/) 5.0.1 for names and details, files' contents beside it (second choice) | A maintained database in Rust with a stable format, which builds without `std` and survives power cuts | A commit holds up its caller, so it needs a thread and a lock. The contents, their checksums, free space and sharing would still be Veda's to write. After a crash it walks the whole database, unless each commit is made slower. Its documentation says that opening a damaged database may panic, which would end the VFS |
| [RedoxFS](https://docs.rs/redoxfs/0.9.1/redoxfs/) 0.9.1 | In Rust, copy-on-write, encrypted, MIT | Its interface to the disk has no flush, so a drive with a cache may keep a commit's end and lose its start. It refuses names with `:`, which Linux's programs use. It holds up its caller |
| [Fxfs](https://fuchsia.dev/fuchsia-src/contribute/governance/rfcs/0136_fxfs), Fuchsia's | In Rust, for another system on a capability microkernel | Stands on Fuchsia's own runtime and interfaces; no release as a library was found |
| ext4 | Every tool knows it | Linux's code is GPL-2.0-only, which a GPL-3.0-only program cannot take in. [`ext4plus`](https://docs.rs/ext4plus/0.1.0-rc.2/ext4plus/) says it writes without a journal; [`rsext4`](https://docs.rs/rsext4/0.9.2/rsext4/) does not mention one. ext4 journals names and details, not contents, so it misses point 1; its mode that does both [goes in January 2028](https://docs.kernel.org/admin-guide/ext4.html) |
| btrfs, ZFS | Proven; this design borrows from them | GPL-2.0-only, and CDDL for ZFS: neither can be linked in |
| Linux's file systems, in the driver VM | Proven | The home would need the hypervisor, which not every computer has, and a Linux guest would hold every account's files |
| A log of changes beside today's snapshot | The least work | The home would still have to fit in memory |

None of these libraries was run: this is from their source and
documentation.

## The format

The partition is blocks of 4 KiB:

| Block | Holds |
|-------|-------|
| The first and the last | Two *superblocks*. The newer says where everything is |
| The second | The *guard*: a header of the old format, damaged on purpose. Veda 0.2.0 takes it for a home it cannot read, and never writes the disk |
| The middle one | Zeros, where the old format's second header was |
| One run, anywhere | The maps of free space |
| The others | The tree's nodes and the files' contents |

**One tree** holds everything but large files' contents: a B+tree of
items in the order of their keys. A key is an object's number, the item's
kind, and the rest:

| Kind | The rest of its key | Its value |
|------|---------------------|-----------|
| Details | | What `stat` tells, permission bits, owner and group, links, times in UTC, the number its contents are under |
| Name | The name, in a directory | The object it leads to |
| Small contents | | Up to 1,000 bytes, kept in the tree itself |
| Run of blocks | The first block, in the file | The first block, on the disk, and a CRC-32 for each of up to 32 blocks |
| Attribute | Its name | Its value |
| To clear | An object no name leads to | |
| Shared | The first block of a run | Its length, and how many files use it |

* **Every block is checked by what points to it.** A pointer holds a
  block's place, the save that wrote it and its CRC-32. So a block that
  the drive lost, or put in the wrong place, is noticed. ext4 checks no
  contents.
* **A copy shares its blocks** with the original until either changes, as
  copies share memory today, and now after a restart too.
* **Contents have a number of their own**, so replacing a large file
  whole is one small change.
* **Free space** is a bitmap for each 128 MiB. Each has two places, and a
  save writes the one not in use, so saying what is free never needs a
  free block. In memory the bitmaps take 32 MiB for each TiB. If one
  cannot be read, it is made again from the tree.

## Saving

A save (a *commit*) never writes over what the last one wrote:

1. It writes what changed into free blocks, up to the tree's root.
2. It flushes the drive's cache.
3. It writes the older of the two superblocks.
4. It flushes again. From then on the new state counts.

If one of these fails, be it a flush, all are done again.

Four rules keep this true. The tests break each on purpose, to see that
they notice:

* nothing is written over a block that the last commit uses;
* the superblock follows a flush, and the two take turns;
* a block that a commit lets go is used again only after the *next*
  commit. So the last two commits are both whole on the disk, except
  between a start and its first commit;
* a start flushes before it writes anything: if the drive kept its power,
  what it was given last may be in its cache alone.

The third rule is for drives that do not keep what they say they have. Of
15 SSDs whose power was cut in a study of 2013,
[13 misbehaved](https://www.usenix.org/conference/fast13/technical-sessions/presentation/zheng);
in a test of 2022,
[two of four](https://www.tomshardware.com/news/sk-hynix-sabrent-rocket-ssds-data-loss)
lost data they had flushed. If the newest commit cannot be read, the one
before it is used, and the log says so. It is at once saved again in place of
the newest, so that what was passed over can never come back.

One more rule is for the queue of [stage 3](#stages): two different writes
of one block are never under way together.

Commits come when saves come today: half a second after the last change,
five seconds after the first at most, or at `sync`. Programs that call
`sync` at the same time share one commit.

## The service

**The VFS stays one thread.** An operation first works out its changes,
and only then makes them. If a block it needs is not in memory, it has
changed nothing: the block is asked for, others are served, and the
operation is run again once the block is there. With nothing in memory, a
file is found in four or five such rounds. A connection is not read
further until its request is answered, so its requests stay in order.

This asks two small things of `ipc`: a `dispatch` that can be given the
same message twice, and a request whose answer is taken later. The
launcher already does the second by hand
([Packages](PACKAGES.md#decisions)).

**Long work is done in pieces**, others being served in between:
`read_file`, `write_file`, large copies and clearing large files. A large
copy gets its name at the end, in one step.

**The cache** holds a sixteenth of the memory, 32 MiB at least and 512 MiB
at most, outside the heap so that pages can go back to the kernel. It is
bounded because nothing in Veda yet tells a service that memory is short,
and because Task Manager and the models service would take a large cache
for memory in use. Contents waiting to be written go out early when they
fill a quarter of it, and leave memory once the drive was flushed after
them. A program that writes faster than the disk waits.

**A full disk.** An operation knows the most room it may need before it
changes anything, so a commit cannot run out. A 128th of the disk, 256 MiB
at most, is kept for removals, so that a full disk can be emptied; where
little is left they go in the smallest steps. Moving a file may use half of
that room, and so may cutting one short, which copies its last block. As
nothing is changed in place, a full disk may refuse to change a file that is
already there. ext4 would not.

## What stays, and `/tmp`

Who may reach what, confined connections, loans, locks, shared memory,
`/system` and `/dev` do not change. Nor do these: a removed file stays
readable while it is open, and a confined connection's `sync` returns at
once. Names of Unix sockets stay in memory, as they mean nothing after a
restart.

* **A live system** keeps `/home` and `/tmp` in memory, as today, and so
  does a session whose home cannot be read. Where the home can only be
  read, `/tmp` is in memory.
* **`/tmp` goes on the home's disk**, and is emptied at every start. A
  change there alone starts no commit. The Files application, the trash
  and the browser's uploads rely on `/home` and `/tmp` being one volume,
  and temporary files then take no memory. The price: Architecture
  promises that `/tmp` never reaches the home disk, and it would.
* **The samples** (about 30 MB) are copied into a new home. Which ones it
  was given is kept in `/home/.private`, so that a sample someone deleted
  stays deleted.

## Moving an old home

The first start of a version with this file system moves the home:

1. The old home is read through once and its checksum compared, before
   anything is written: the newest snapshot, or the older if the newest is
   damaged, as today.
2. The new home has to fit in the rest of the partition. If it does not,
   the home stays as it is, in memory, and the log says so.
3. The other snapshot's header is cleared.
4. The old home is read again, as a stream, and each file is written as it
   comes. So a home too large for the computer's memory is moved too.
5. The new home is committed, if the checksum was right again.
6. The guard is written. **From here on the new home counts.**
7. The old home's header is cleared, where the guard did not replace it.
   Its blocks become free with the next commit.

At a start:

| The guard is | An old home | What is used |
|--------------|-------------|--------------|
| there | | The newest commit that is whole; else what can still be read, to be read only; else nothing, and the disk is not written |
| not there | can be restored | The old home, and the move begins again |
| not there | cannot | The new home if a superblock is good, and the guard is written again. If none is, and the second block is still zeros, the disk is new and gets a home. Else nothing, and the disk is not written |

A start does step 7 first if a power cut came before it. A read that
*fails* is never taken for an empty block.

**Going back to 0.2.0** works until the move is done. After it, 0.2.0
finds a home it cannot read, leaves the disk alone, and keeps nothing of
the session. The files are safe but out of its reach, so the release that
does this should say so first.

## The installer

Today a home gets half the room, 64 GiB at most, and can use half of
that, as it keeps two snapshots. With this design the models get a
quarter, 8 to 128 GiB (the whole catalogue takes 99 GiB), and the home the
rest. On a disk given to Veda whole:

| Disk | Home today | Models today | Home then | Models then |
|------|-----------|--------------|-----------|-------------|
| 64 GB | 29 GiB | 29 GiB | 43 GiB | 14 GiB |
| 256 GB | 64 GiB | 171 GiB | 177 GiB | 59 GiB |
| 512 GB | 64 GiB | 410 GiB | 355 GiB | 118 GiB |
| 1 TB | 64 GiB | 864 GiB | 800 GiB | 128 GiB |

A new home partition is also cleared at its end, where the second
superblock goes. Partitions already on a disk stay as they are, so an
installed Veda keeps a home of 64 GiB at most until it is installed anew.

Once the home can hold large files as quickly as the model store does,
the models could be files in it, and there would be no split to get wrong.

## Damage and security

| Found | What happens |
|-------|--------------|
| A block of a file's contents is damaged | Reading that part gives an I/O error; everything else works |
| The last commit is not whole | The one before is used from then on, and the log says so |
| The disk does not give one superblock | The other's commit is used, and the log says that it may be the older one |
| Part of the tree is damaged | What is under it gives an I/O error; everything else works, and the person is told, not the log alone |
| A map of free space is damaged | It is made again from the tree. If the tree is damaged too, the home can only be read |
| Neither superblock is good | The session's home is in memory; the disk is not written |
| A write or a flush fails | The commit is tried again after 30 seconds, as today; what the disk had stays |

CRC-32 finds accidents, not forgeries: whoever can write the disk can
write a home whose checksums are right. So every size, place and order is
checked before it is used, whatever its checksum says.

The home is not encrypted, as today. The superblock has room for the
keys, and encrypting whole blocks would change nothing else here.

## What it costs

Measured on the code of stage 1, in homes made up for it, for one commit
after one change:

| Change | 10,000 files, 0.7 GB | 100,000 files, 6.9 GB | 1,000,000 files, 69.5 GB |
|--------|------|------|------|
| A note of 500 bytes, saved | 32 KiB | 36 KiB | 48 KiB |
| A text of 2,000 bytes, saved | 36 KiB | 40 KiB | 52 KiB |
| The same by a temporary file and a rename | 48 KiB | 56 KiB | 68 KiB |
| Ten such texts in ten directories | 152 KiB | 184 KiB | 256 KiB |
| A line added to a log of 10 MB | 36 KiB | 40 KiB | 44 KiB |
| One page of 4 KiB in a database | 36 KiB | 44 KiB | 44 KiB |
| A new picture of 5 MB | 4,928 KiB | 4,936 KiB | 4,944 KiB |
| A film of 1 GB, copied | 1,740 KiB | 1,748 KiB | 1,752 KiB |
| **Read at the start** | 0.3 MB | 0.7 MB | 4.7 MB |
| **The tree, on the disk** | 5.6 MB | 55.5 MB | 554 MB |

If the maps of free space are damaged, the next start reads the whole tree.

Copying the film took about 25 ms of processor time. Checking contents
costs 0.8 µs a block, 5 GB/s, without special instructions. Both are
from the development machine, not from Veda.

Never writing in place has a price: a file changed in many small places,
as a database is, comes to lie in many pieces, and reading it whole takes
longer. What this cannot say is how long a person waits for a save: that
is mostly the drive's flush, and has to be measured.

## Limits

| What | At most |
|------|---------|
| A home | 24 TiB (and 1 MiB at least) |
| A file | The free room (2 GiB today) |
| A name, a path | 255 and 4,096 bytes, as today |
| Files | The free room: about 550 bytes each, beside large contents |
| A disk's sectors | 512 bytes, as today; the format allows 4,096 |

A home stays as large as it was made, also if its partition grows.

## Testing

The format's tests run on the host with every `cargo automation test`, in
five seconds on 20 cores and twelve on four. They make random changes to a
home and to today's in-memory tree, and the two have to stay the same. The
disk is a program that loses, reorders and tears whatever was not flushed.
For this document more of them ran:

| Tested | Result |
|--------|--------|
| The power cut 2,055,814 times, during 117,127 commits, in 8,000 random histories, a quarter of them on a disk with little room | What was left was always the last finished commit, or the one under way, whole |
| Among them, 8,861 commits with a step that failed, and 4,341 starts of the service alone, the drive keeping its cache | The same |
| 394,384 disks that had lost some of what they said was written, and 169,102 that did not give it once | 173,703 times the commit before was used, and was whole. In the others, what was missing gave an I/O error or was made again. No wrong contents were ever given out |
| Every disk filled at the end, then emptied | A full disk always let files be removed, and every block came free again |
| 32,817 disks damaged at random | I/O errors. What could still be read was right |
| 96,000 homes changed to do harm, their checksums made right | Never a panic, a loop without end or memory without bound |
| Up to six requests at once, each waiting for the disk, in 3,200 runs | Each was answered as if it had been alone |
| 66,103 real files, 1.4 GB, put into a home, and all of them copied there; a tenth of the copies changed; at last all removed | Each file was as it had been. A second reader, written in Python from [the layout below](#the-layout-in-bytes) alone, found the same files, and every block accounted for. In the end every block was free |
| The rules under [Saving](#saving) broken on purpose, in six ways | Noticed each time |
| 237 single faults put into copies of the code, one at a time | 233 noticed. The other four can do no harm: two loosen a check behind which another stands, and two cost only speed or room |

To run them longer, say how many of each, and with which random number to
begin:

```bash
FIRST=1000 HISTORIES=2000 WAITING=1000 FORGED=500 cargo test -p filesystem many_more -- --ignored --nocapture
```

**They found faults.** The worst: once all that came first in a part of
the tree was removed, a name put there later could be lost. A throwaway
model of the format, made before its code, had the same fault, and a
million power cuts there never showed it, because it takes a larger tree
than such homes have. It came to light when faults put in on purpose went
unnoticed. The tree now has tests of its own, with as many levels as a
home of a million files has.

**So did a review** by a second AI, which was given the code and wrote
tests of its own. Three of the faults could lose files: after a flush that
failed, after a start while the drive had kept its power, and when a save
that one start could not read came back at the next. Two could leave a full
disk from which some files could not be removed. All five are fixed, each
with a test. One small thing stays: a directory that once held a path of
nearly 4,096 bytes may refuse to move deeper, though that path is gone.

**What only the model did** is to move homes of the old format: 1,018 of
them, 164 with the newest snapshot damaged, the power cut 105,420 times.
What was left was always the old home or the new one, whole. 0.2.0's own
code found the old home until the move was done, and then left the disk
alone. A move cut short could at first have brought back the older of the
two old snapshots, so that one's header is now cleared first.

**What they do not show:** real drives, speed on Veda, and the VFS around
the format. Links and attributes are not built.

**What it has to pass before it holds anyone's files:**

* today's `persistence.vts`, `packages.vts` and `install-*.vts`,
  unchanged;
* homes larger than the computer's memory;
* homes made by 0.2.0, large and small, moved with the power cut at every
  step;
* a virtual machine switched off again and again as it saves;
* a real computer, its power cut by hand. No simulation replaces this.

## Stages

| Stage | What is built | What a person notices |
|-------|---------------|-----------------------|
| 1, built | The format and its tests, in the VFS's library (`implementation/services/filesystem/source/home`), used by nothing yet | Nothing |
| 2 | The VFS uses it: the cache, the waiting, `/tmp`, the move | A home as large as its partition, quick saves, no more waiting for them |
| 3 | The installer's split; in the NVMe driver a queue, a buffer shared with the VFS, and telling the drive what is free | Large homes on new installations; large files read faster |
| 4 | Links, permission bits, owners and times in the protocol, the POSIX layer and the Linux guests' mounts | More of Linux's programs run |
| 5 | In the kernel, memory it can ask back, and files mapped a page at a time | A cache as large as free memory; large programs start sooner |
| 6 | Encryption | A lost computer does not give its files away |

Stages 1 and 2 close the gap. Each later one stands alone. From stage 2,
[NVIDIA's driver](NVIDIA.md) can stay in the home too. It is now kept in
memory and fetched again after every restart, because `/home` is saved
whole.

## To decide

1. **Whose format?** *Veda's own*, as stage 1 has it, or `redb` for names
   and details. Own code means owning its faults; `redb` means a thread, a
   lock, and much of the work all the same. Nothing uses stage 1 yet, so
   both are still open. Recommended: Veda's own.
2. **Where does `/tmp` go?** *On the home's disk*, or in memory as today.
   In memory it never reaches the disk, but moves between it and the home
   become copies, and the Files application, the trash and the browser
   have to change. Recommended: the disk.
3. **How is a disk divided?** *A quarter for the models*, 8 to 128 GiB, or
   as today. Recommended: the quarter, as most people have more files than
   models.

## The layout in bytes

Numbers are little-endian; those in keys are big-endian, so that the order
of their bytes is their own. A *generation* is a commit's number.

**A superblock:**

| At | Bytes | What |
|----|-------|------|
| 0 | 8 | `VHOMEFS2` |
| 8 | 4 | CRC-32 of the block, with zeros here |
| 12 | 2, 2 | Features a version must know to read it, and to write it |
| 16 | 8 | Generation |
| 24 | 8 | Blocks |
| 32 | 16 | The home's number, at random; both superblocks have the same |
| 48 | 8 | When what it leads to was saved, in nanoseconds of UTC |
| 56 | 8 | The next object's number; none is used twice |
| 64 | 20 | Pointer to the root: block (8), generation (8), CRC-32 (4) |
| 84 | 1 | The root's level, 15 at most |
| 88 | 8 | First block of the maps |
| 96 | 4 | Blocks a bitmap covers: 32,768 |
| 100 | 924 | Zeros, with room for the keys of an encrypted home |
| 1024 | 3072 | For each of up to 384 tables of bitmaps: its CRC-32 (4), which of its two places counts (2), zeros (2) |

**The guard** is `VHOMEFS1`, 16 bytes of 255, which the old format never
writes, then the home's blocks (8): where the last superblock is if the
first cannot be read. It is written last in the first commit. Where it is
still zeros and that commit is not whole, there never was a home.

**The maps** are the tables' two places each, then the bitmaps'. A table
has 512 entries: the bitmap's CRC-32 (4), its free blocks (2), which place
counts (2): 1 or 2, or 0 for a bitmap that was never written, all of whose
blocks are free. A bitmap has a bit for each block, the lowest of the first
byte first, set if the block is in use or past the end.

**A node** has a head of 24 bytes, then where each item is (2 bytes each,
in the order of the keys), then the items from the block's end:

| At | Bytes | What |
|----|-------|------|
| 0 | 1 | Level: 0 for a leaf |
| 2 | 2 | Items |
| 4 | 2 | Where the items begin |
| 6 | 2 | Bytes of removed items |
| 8 | 8 | Generation |
| 16 | 8 | Its own block |

An item is the lengths of its key and value (2, 2), then both: 1,018 bytes
at most with its place, so that four always fit. Above the leaves, a value
is a pointer, and the first key is empty: the node above has what it
stands for.

**A key** is the object (8), the kind (1) and the rest. The root directory
is object 1. *To clear* and *shared* are under object 0.

| Kind | Rest | Value |
|------|------|-------|
| 1 details | | Below |
| 2 name | Name | Object (8), kind of file (1) |
| 3 small contents | | Bytes |
| 4 run | Block in the file (8) | First block (8), a CRC-32 for each block (4 each) |
| 5 attribute | Name | Bytes |
| 6 to clear | Object (8) | |
| 7 shared | First block (8) | Blocks (4), files that use them (4, 2 at least) |

**Details**, 72 bytes: kind of file (1: file 1, directory 2, link 3);
flags (1: contents in the tree 1, a program 2); permission bits (2); links
(4); owner (4); group (4); size (8); blocks (8); changed contents, changed
details and made (8 each, nanoseconds of UTC); the number its contents are
under (8); its directory (8). A directory's size is how many names are in
it. In place of blocks it has how much longer than its own the longest path
in it may be (4), and the bytes of its name (4): so a directory can be moved
without looking through it, and no path in it becomes too long.
