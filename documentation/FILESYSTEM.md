<!-- SPDX-FileCopyrightText: © 2026 Vahid Mohammadi -->
<!-- SPDX-License-Identifier: GPL-3.0-only -->

# The file system

Veda keeps everyone's files, `/home`, on the disk in a format of its own.
A file is read when a program asks for it, and a save writes only what
changed. Up to version 0.2.0 all of `/home` was in memory, and every save
wrote all of it.

The code is the VFS's, `implementation/services/filesystem`. Its library
holds the format and the rules, which the host tests; the program around
it serves them. How it fits into the rest of Veda is in
[Architecture](ARCHITECTURE.md#storage-and-files).

**Contents:** [In short](#in-short) · [What it has to do](#what-it-has-to-do) · [What was weighed](#what-was-weighed) · [The format](#the-format) · [Saving](#saving) · [The service](#the-service) · [What is in memory, and `/tmp`](#what-is-in-memory-and-tmp) · [Links, permissions and owners](#links-permissions-and-owners) · [Files that programs map](#files-that-programs-map) · [Moving an older home](#moving-an-older-home) · [The room on a disk](#the-room-on-a-disk) · [Encryption](#encryption) · [Damage and security](#damage-and-security) · [What it costs](#what-it-costs) · [Limits](#limits) · [Testing](#testing) · [Decisions](#decisions) · [The layout in bytes](#the-layout-in-bytes)

## In short

| | Up to 0.2.0 | Now |
|---|-------|------------------|
| A home may hold | What fits in the computer's memory, and in half its partition | What fits in its partition |
| Saving a small file writes | The whole home: 542 MB for a home of 542 MB | 32 to 68 KiB, in homes of 0.7 to 70 GB |
| Meanwhile, other programs | Waited: `ls` took up to 2.9 s | Are answered |
| Starting reads | The whole home | 0.6 to 4.9 MB |
| A power cut loses | The last few seconds | The last few seconds |
| Memory taken | The whole home | A cache of 32 to 512 MiB, and memory that would be idle |

The format is new, and that is its danger: a fault in it can lose files,
and nobody else will have met that fault first. So it was tested before
anything used it, and the tests are most of its code
([Testing](#testing)). **Keep a copy of what you cannot lose**, as on any
computer.

A home made by 0.2.0 moves to this format by itself at the first start
([Moving an older home](#moving-an-older-home)). After that, 0.2.0 cannot
read it any more.

## What it has to do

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
6. **What Linux's programs expect** of files: symbolic links, files of
   several names, permission bits, owners, exact times, and files with
   holes.
7. **An older home moves by itself**, and a move that fails leaves it
   whole.

## What was weighed

| Way | For | Against |
|-----|-----|---------|
| **A format of Veda's own** (chosen) | Does what the list above asks and nothing else, in some 4,700 lines; runs on the VFS's one thread; its rules are borrowed from ZFS and btrfs, where they are long proven | Its code is not proven. Every fault in it is Veda's to find |
| [`redb`](https://docs.rs/redb/5.0.1/redb/) 5.0.1 for names and details, files' contents beside it (second choice) | A maintained database in Rust with a stable format, which builds without `std` and survives power cuts | A commit holds up its caller, so it needs a thread and a lock. The contents, their checksums, free space and sharing would still be Veda's to write. After a crash it walks the whole database, unless each commit is made slower. Its documentation says that opening a damaged database may panic, which would end the VFS |
| [RedoxFS](https://docs.rs/redoxfs/0.9.1/redoxfs/) 0.9.1 | In Rust, copy-on-write, encrypted, MIT | Its interface to the disk has no flush, so a drive with a cache may keep a commit's end and lose its start. It refuses names with `:`, which Linux's programs use. It holds up its caller |
| [Fxfs](https://fuchsia.dev/fuchsia-src/contribute/governance/rfcs/0136_fxfs), Fuchsia's | In Rust, for another system on a capability microkernel | Stands on Fuchsia's own runtime and interfaces; no release as a library was found |
| ext4 | Every tool knows it | Linux's code is GPL-2.0-only, which a GPL-3.0-only program cannot take in. [`ext4plus`](https://docs.rs/ext4plus/0.1.0-rc.2/ext4plus/) says it writes without a journal; [`rsext4`](https://docs.rs/rsext4/0.9.2/rsext4/) does not mention one. ext4 journals names and details, not contents, so it misses point 1; its mode that does both [goes in January 2028](https://docs.kernel.org/admin-guide/ext4.html) |
| btrfs, ZFS | Proven; this format borrows from them | GPL-2.0-only, and CDDL for ZFS: neither can be linked in |
| Linux's file systems, in the driver VM | Proven | The home would need the hypervisor, which not every computer has, and a Linux guest would hold every account's files |
| A log of changes beside the snapshot of 0.2.0 | The least work | The home would still have to fit in memory |

None of these libraries was run: this is from their source and
documentation, in December 2026.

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
| Details | | What `stat` tells: size, permission bits, owner and group, links, times in UTC, and the number its contents are under |
| Name | The name, in a directory | The object it leads to |
| Small contents | | Up to 1,000 bytes, kept in the tree itself; of a symbolic link, the path it holds |
| Run of blocks | The first block, in the file | The first block, on the disk, and a CRC-32 for each of up to 32 blocks |
| To clear | An object no name leads to | |
| Shared | The first block of a run | Its length, and how many files use it |

* **Every block is checked by what points to it.** A pointer holds a
  block's place, the save that wrote it and its CRC-32. So a block that
  the drive lost, or put in the wrong place, is noticed. ext4 checks no
  contents.
* **A copy shares its blocks** with the original until either changes, as
  copies shared memory before, and now after a restart too.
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
before it is used, and the log says so. It is at once saved again in place
of the newest, so that what was passed over can never come back.

One more rule is for the drive, which does what it is given at once in any
order: two different writes of one block are never under way together.

**When.** Half a second after the last change, five seconds after the
first at most, or when a program asks (`sync`, `fsync`). Programs that ask
at the same time share one commit.

## The service

**One thread that waits for nothing.** A request that needs a block which
is not in memory has changed nothing yet. The block is asked of the disk,
others are served, and the request is made again, whole, once the block is
there. With nothing in memory, a file is found in four or five such
rounds. A connection is not read further until its request is answered, so
its requests stay in order.

**Long work is done in pieces**, others being served in between: a file
that is read or written whole, a copy, clearing what was removed. What is
written whole or copied gets its name at the end, in one step, so nobody
finds half of it.

**The disk works on 32 things at once**, of 128 KiB at most each, in
memory that the VFS and the disk's driver share. Eight of them are always
for reads: whoever waits for a file does not wait for a save. A drive that
stops answering is started again by its driver. If the disk still gives no
answer for two minutes, it is not used again until the next start.

**The cache** holds a sixteenth of the computer's memory, 32 MiB at least
and 512 MiB at most. Contents that wait for their save are written early
when they fill a quarter of it, and a program that writes faster than the
disk waits. **A second cache** holds what leaves the first, in up to a
quarter of the memory, 4 GiB at most. The kernel takes that memory back
the moment anyone needs it, and counts it as free, so nobody has less of
it for that.

**The drive is told what is free**, in runs of 32 KiB and more, once a
save no longer needs it. An SSD stays quick that way, and lasts longer.

**A full disk.** An operation knows the most room it may need before it
changes anything, so a commit cannot run out. A 128th of the disk, 256 MiB
at most, is kept for removals, so that a full disk can be emptied; where
little is left they go in the smallest steps. Moving a file may use half of
that room, and so may cutting one short, which copies its last block. As
nothing is changed in place, a full disk may refuse to change a file that is
already there. ext4 would not.

## What is in memory, and `/tmp`

`/system` is the read-only image that Veda started from. `/dev` and its
shared memory objects are in memory, and so are the names of Unix sockets,
which mean nothing after a restart. Until then they take memory wherever
they are, as files kept there do: once that is used up, no more can be
made (`NoSpace`).

* **A live system** keeps `/home` and `/tmp` in memory, and so does a
  session whose home cannot be read. Where the home can only be read,
  `/tmp` is in memory.
* **`/tmp` is on the home's disk**, and is emptied at every start. A
  change there alone starts no save. The Files application, the trash and
  the browser's uploads rely on `/home` and `/tmp` being one volume, and
  temporary files take no memory. The price is that they reach the disk.
* **The samples** (about 30 MB) are copied into a new home. Which ones it
  was given is kept in `/home/.private`, so that a sample someone deleted
  stays deleted.

## Links, permissions and owners

* **Symbolic links** lead where their path says, from their own directory
  on, through 40 of them at most. They lead nobody to what they may not
  reach: each step is checked as if the path had been given without the
  link. A system service, which reaches every home, is led by a link in
  someone's home no further than that person is.
* **A file may have several names**, all alike, in one volume. It is
  there as long as one is left, or it is open.
* **Permission bits, owners and groups** are kept as programs set them,
  and `chmod`, `chown` and `ls -l` show and change them. They decide one
  thing: a program whose bits let nobody run it does not run. Who may
  reach a file is decided by whose home it is in, as
  [before](ARCHITECTURE.md#storage-and-files). A file that nobody gave any
  has the usual ones: 644, or 755 for programs and directories.
* **Times** are kept to the nanosecond: when a file was made, when its
  contents changed, and when anything about it did. When it was last read
  is not kept, as that would make every reading a write.

## Files that programs map

A program that maps a file without writing it is given memory whose pages
the VFS supplies as they are first touched. So a large program or library
starts with what it uses of it, and all who map the same file share the
same memory. The pages stay in memory as long as someone maps the file.

What is written into the file (`write`, `pwrite`, `ftruncate`) shows in
that memory at once, as programs count on that read a file through a
mapping and write it otherwise. Past the file's end it is zeros, and what
a file grows by appears there: the memory is made larger than the file, a
power of two, of which only the pages that are used take any. When a file
is given other contents as a whole, or another file takes its name, those
who have it mapped keep what it had.

Whoever touches such a page waits for the VFS. That is why only the VFS
may make such memory: another program could keep a service waiting that
it hands the memory to. If the disk fails to give a page, the program that
touched it ends, as on other systems.

## Moving an older home

The first start of this version moves a home that 0.2.0 or an older one
made:

1. The old home is read through once and its checksum compared, before
   anything is written: the newest snapshot, or the older if the newest is
   damaged, as 0.2.0 did.
2. The new home has to fit in the rest of the partition. If it does not,
   the disk is left as it is, and the home can only be read, if there is
   memory for it. The log and a notice say so.
3. The other snapshot's header is cleared.
4. The old home is read again, as a stream, and each file is written as it
   comes. So a home too large for the computer's memory is moved too.
5. The new home is saved, if the checksum was right again.
6. The guard is written. **From here on the new home counts.**
7. The old home's header is cleared, where the guard did not replace it.
   Its blocks become free with the next save.

At a start:

| The guard is | An old home | What is used |
|--------------|-------------|--------------|
| there | | The newest commit that is whole; else what can still be read, to be read only; else nothing, and the disk is not written |
| not there | can be restored | The old home, and the move begins again |
| not there | cannot | The new home if a superblock is good and all of the old one came, and the guard is written again. If there never was an old one, and the second block is still zeros, the disk is new and gets a home. Else nothing, and the disk is not written |

A start does step 7 first if a power cut came before it. A read that
*fails* is never taken for an empty block. The move takes about 4 seconds
for each GB, in a virtual machine. Everything waits for it, and the screen
stays black meanwhile. Whoever switches the computer off then loses
nothing: the next start begins again.

**Going back to 0.2.0** works until the move is done. After it, 0.2.0
finds a home it cannot read, leaves the disk alone, and keeps nothing of
the session. The files are safe but out of its reach. **Copy them
somewhere else first if you may want to go back.**

## The room on a disk

The installer gives the language models a quarter of the room, 8 to 128
GiB (the whole catalogue takes 99 GiB), and the home the rest. On a disk
given to Veda whole:

| Disk | Home up to 0.2.0 | Models up to 0.2.0 | Home | Models |
|------|-----------|--------------|-----------|-------------|
| 64 GB | 29 GiB | 29 GiB | 43 GiB | 14 GiB |
| 256 GB | 64 GiB | 171 GiB | 177 GiB | 59 GiB |
| 512 GB | 64 GiB | 410 GiB | 355 GiB | 118 GiB |
| 1 TB | 64 GiB | 864 GiB | 800 GiB | 128 GiB |

A home of 0.2.0 could also use only half of its partition, as it kept two
snapshots. Partitions already on a disk stay as they are, so a Veda
that was installed before keeps a home of 64 GiB at most until its disk is
divided anew.

## Encryption

Whoever installs Veda can have the files encrypted, with a password that
the loader asks for at each start
([Installing Veda](INSTALLING.md#encrypted-files)). Then every block is
encrypted but the two superblocks, the guard and the middle one, with
AES-256 in XTS mode. The two superblocks hold the key, locked with the
password. Whoever has the disk alone sees how large the home is, how much
of it is used and when it was last saved, and nothing else.

An administrator can change the password in Settings. The key stays the
same and is only locked again, so no file has to be encrypted again. Two
saves put the new lock into the two superblocks, one after the other. If
the power goes in between, the old password or the new one opens the home,
or both do, and the next start puts one lock into both superblocks again.
Settings says that the password is changed once both have the new lock.
From then on the old one opens nothing on this disk.

XTS notices no changes: a block that someone changed on the disk comes out
as noise, which its checksum gives away, but whoever has the disk can put
an older state of it back unnoticed.

## Damage and security

| Found | What happens |
|-------|--------------|
| A block of a file's contents is damaged | Reading that part gives an I/O error; everything else works |
| The last save is not whole | The one before is used from then on |
| The disk does not give one superblock | The other's save is used, and the log says that it may be the older one |
| Part of the tree is damaged | What is under it gives an I/O error; everything else works |
| A map of free space is damaged | It is made again from the tree. If the tree is damaged too, the home can only be read |
| Neither superblock is good | The session's home is in memory; the disk is not written |
| A write or a flush fails | The save is tried again after 30 seconds, whole; what the disk had stays |
| The disk or its driver is gone | What is in memory can still be read. Nothing is saved until the next start |

**The person is told**, in a notice on the desktop that stays for a
minute, when the files are locked, could not be opened, can only be read,
are not being saved, or lost the last changes (`vfs::trouble`).

CRC-32 finds accidents, not forgeries: whoever can write the disk can
write a home whose checksums are right. So every size, place and order is
checked before it is used, whatever its checksum says.

## What it costs

One save after one change, measured with the format's code in homes made up
for it:

| Change | 10,000 files, 0.7 GB | 100,000 files, 6.9 GB | 1,000,000 files, 69.5 GB |
|--------|------|------|------|
| A note of 500 bytes, saved | 32 KiB | 36 KiB | 48 KiB |
| A text of 2,000 bytes, saved | 36 KiB | 40 KiB | 52 KiB |
| The same by a temporary file and a rename | 48 KiB | 56 KiB | 68 KiB |
| Ten such texts in ten directories | 152 KiB | 184 KiB | 260 KiB |
| A line added to a log of 10 MB | 36 KiB | 40 KiB | 44 KiB |
| One page of 4 KiB in a database | 36 KiB | 44 KiB | 44 KiB |
| A new picture of 5 MB | 4,928 KiB | 4,936 KiB | 4,944 KiB |
| A film of 1 GB, copied | 1,740 KiB | 1,748 KiB | 1,752 KiB |
| **Read at the start** | 0.6 MB | 1.0 MB | 4.9 MB |
| **The tree, on the disk** | 5.6 MB | 55.5 MB | 555 MB |

If the maps of free space are damaged, the next start reads the whole tree.

Inside Veda, in a virtual machine on a laptop, with one large file in the
home. The first two disks were in the laptop's memory, and the last on its
SSD:

| | 0.2.0, a home of 1.6 GB | Now, 1.6 GB | Now, 4.3 GB, with 2 GB of memory |
|---|---|---|---|
| Written to save a note of 3 bytes | 1,625 MB | 37 KB | 37 KB |
| `sync` after it | 3.05 s | 1 ms | 20 ms |
| `ls` during a save | 2.9 s | 2 ms | 1 ms |
| `ls` while that file is copied | | under 1 ms | 2 ms |
| Read at the start | 1,625 MB | 3.4 MB | 3.8 MB |
| From the disk to the home at the start | 3.6 s | 0.05 s | 0.05 s |

Never writing in place has a price: a file changed in many small places,
as a database is, comes to lie in many pieces, and reading it whole takes
longer.

## Limits

| What | At most |
|------|---------|
| A home | 24 TiB (and 1 MiB at least) |
| A file | The free room |
| A name, a path | 255 and 4,096 bytes |
| Links followed in one path | 40 |
| Files | The free room: about 550 bytes each, beside large contents |
| A disk's sectors | 512 bytes. The format allows 4,096 |

* **No way back.** Once an older home has moved, 0.2.0 cannot read it.
* **Files that are not encrypted** stay so until Veda is installed anew.
* **Who forgets the password** of encrypted files has lost them.
* **A new password does not change the key.** Whoever knows the old password
  and has a copy of the disk from before can still find the key with them,
  and the key opens the files of today too.
* **A home stays as large as it was made**, also if its partition grows.
* **A disk that is gone** (its driver ended, or gave no answer for two
  minutes) stays gone until the next start.
* **A file that is mapped** keeps the pages that were read in memory while
  anyone maps it.
* **When a file was last read** is not kept, nor are attributes with names
  of their own (`xattr`).

## Testing

**With every `cargo automation test`**, on the host: random changes to a
home and to a plain tree in memory, which have to stay the same, on a disk
that is a program and loses, reorders and tears whatever was not flushed.
So are the parts around the format: the cache, requests that wait, several
programs at once, a disk that fails or fills up, links, the move of older
homes, the encryption, and a change of its password, with the power cut at
every write of it. Then the system's own tests, inside Veda.

**The format** was tested longer, once:

| Tested | Result |
|--------|--------|
| The power cut 2,055,814 times, during 117,127 commits, in 8,000 random histories, a quarter of them on a disk with little room | What was left was always the last finished commit, or the one under way, whole |
| Among them, 8,861 commits with a step that failed, and 4,341 starts of the service alone, the drive keeping its cache | The same |
| 394,384 disks that had lost some of what they said was written, and 169,102 that did not give it once | 173,703 times the commit before was used, and was whole. In the others, what was missing gave an I/O error or was made again. No wrong contents were ever given out |
| Every disk filled at the end, then emptied | A full disk always let files be removed, and every block came free again |
| 32,817 disks damaged at random | I/O errors. What could still be read was right |
| 96,000 homes changed to do harm, their checksums made right | Never a panic, a loop without end or memory without bound |
| 66,103 real files, 1.4 GB, put into a home, and all of them copied there; a tenth of the copies changed; at last all removed | Each file was as it had been. A second reader, written in Python from [the layout below](#the-layout-in-bytes) alone, found the same files, and every block accounted for |
| 237 single faults put into copies of the code, one at a time | 233 noticed. The other four can do no harm: two loosen a check behind which another stands, and two cost only speed or room |
| 69 more, put into the requests, the files and the move around the format | 67 noticed. The other two cost only time |

To run them longer, say how many of each, and with which random number to
begin:

```bash
FIRST=1000 HISTORIES=2000 WAITING=1000 FORGED=500 cargo test -p filesystem many_more -- --ignored --nocapture
```

**Inside Veda**, in virtual machines:

| Tested | Result |
|--------|--------|
| The system's own tests, which use the home, links and mapped files | All 86 passed |
| All that Veda wrote to its disk, recorded while its own tests ran and files were copied, moved and removed, the machine reset 12 times in the middle of it | Played back with the power cut 3,885 times, at every flush and between them: always whole, with all that had been saved |
| A home of 0.2.0 moved: 3,625 files and directories, 7 GB | A second reader, written in Python, found every file the same, and its times |
| The machine ended 12 times during that move | Each time the home was whole: the old one, moved at the next start, or the new one |
| 0.2.0 started after a move that was cut off 0.8 MB before its end | It had its home, whole |
| 0.2.0 started on a home that had moved | It left the disk as it was, bit for bit |
| That home moved on a disk that reads and writes 18 MB a second | It took three minutes. Everything else waited for it, and nothing gave up or took its settings for lost |
| A disk of 400 MB filled up, then emptied | A short note could still be saved, files could be removed, and their room came back. A second reader found every block accounted for |
| A disk that refused four writes and a flush | Veda said that files were not being saved, and tried again. Once the disk took them, all of them were there |
| The disk's driver ended while Veda ran (`verification/ui/home-disk-gone.vts`) | The disk was reset, so that it wrote to no memory that had become others'. The files stayed as they were in memory, and Veda said that they were not being saved |
| Veda installed with encrypted files, the password wrong once, then right | Nothing opened, then everything. On the disk, the 7,459 blocks in use were noise, but for the three that say what it is |
| The password of encrypted files changed in Settings, the machine reset at the moment that was done | The old password opened nothing. With the new one the files were there |

**They found faults.** The worst: once all that came first in a part of
the tree was removed, a name put there later could be lost. A throwaway
model of the format, made before its code, had the same fault, and a
million power cuts there never showed it, because it takes a larger tree
than such homes have. It came to light when faults put in on purpose went
unnoticed. The tree now has tests of its own, with as many levels as a
home of a million files has.

**Moving a real home inside Veda** showed another at once. 0.2.0 kept a
sample's copies as a word that says which sample. The move wrote each in
full, so a home with many was too large for the disk, and then for the
memory, and Veda started without files or desktop. Copies of a sample
now share its blocks, and a home that is too large is never loaded beyond
the memory there is.

**So did a review** by a second AI, which was given the code and wrote
tests of its own. Three of the faults could lose files: after a flush that
failed, after a start while the drive had kept its power, and when a save
that one start could not read came back at the next. Two could leave a full
disk from which some files could not be removed. All five are fixed, each
with a test. One small thing stays: a directory that once held a path of
nearly 4,096 bytes may refuse to move deeper, though that path is gone.

**Not tested:** a real computer. Nobody has cut the power of one by hand
while it saved, and no simulation replaces that.

## Decisions

| Decided | Instead of |
|---------|------------|
| A format of Veda's own ([What was weighed](#what-was-weighed)) | `redb` for names and details, with much of the work left all the same |
| `/tmp` on the home's disk | In memory, as before: moves between it and the home would be copies, and the Files application, the trash and the browser would have to change |
| A quarter of the disk for the models, 8 to 128 GiB | A home of 64 GiB at most: most people have more files than models |
| Encryption with a password at the start, asked by the loader | A key in the computer's TPM: Veda has no driver for one, and a stolen computer would start with the files open |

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
| 100 | 28 | Zeros |
| 128 | 256 | The home's key, locked with the password, if it is encrypted: then the features to read it are 1. Else zeros |
| 384 | 640 | Zeros |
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
is object 1. *To clear* and *shared* are under object 0. Kind 5 is not
used: it is kept for attributes with names of their own.

| Kind | Rest | Value |
|------|------|-------|
| 1 details | | Below |
| 2 name | Name | Object (8), kind of file (1) |
| 3 small contents | | Bytes |
| 4 run | Block in the file (8) | First block (8), a CRC-32 for each block (4 each) |
| 6 to clear | Object (8) | |
| 7 shared | First block (8) | Blocks (4), files that use them (4, 2 at least) |

**Details**, 72 bytes: kind of file (1: file 1, directory 2, link 3);
flags (1: contents in the tree 1, a program 2, permission bits given 4);
permission bits (2); links (4); owner (4); group (4); size (8); blocks (8);
changed contents, changed details and made (8 each, nanoseconds of UTC);
the number its contents are under (8); its directory (8). A directory's
size is how many names are in it. In place of blocks it has how much longer
than its own the longest path in it may be (4), and the bytes of its name
(4): so a directory can be moved without looking through it, and no path in
it becomes too long.
