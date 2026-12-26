<!-- SPDX-FileCopyrightText: © 2026 Vahid Mohammadi -->
<!-- SPDX-License-Identifier: GPL-3.0-only -->

# Accounts

How several people share a Veda computer, each with an account of their
own: what an account is, who answers for what, signing in, locking and
signing out, homes and who reaches them, passwords, who may do what, what
is kept and how it fails, the limits, and the tests.

**Contents:** [Components](#components) · [Accounts](#accounts-1) · [Who answers what](#who-answers-what) · [Sessions](#sessions) · [Homes](#homes) · [Passwords](#passwords) · [Who may do what](#who-may-do-what) · [What is kept](#what-is-kept) · [Computers from before accounts](#computers-from-before-accounts) · [Failing safe](#failing-safe) · [Limits](#limits) · [For programs](#for-programs) · [Testing](#testing) · [Limitations and next steps](#limitations-and-next-steps)

## Components

| Path | What it is |
|------|------------|
| `implementation/services/accounts` | `accounts`, the accounts service: the accounts and their passwords, signing in and out, who may change what (`accounts` protocol). Its library holds what it decides: names, passwords' records, the waits after wrong passwords, the database and its rules, the policy |
| `implementation/libraries/proto/source/accounts.rs` | the protocol, its errors in words people can act on, and `AccountsLink`, which calls the service from a thread of its own |
| `implementation/services/init/source/sessions.rs` | the session at the computer's screen: which account the applications run as, and who begins and ends it |
| `implementation/services/filesystem/source/access.rs` | who reaches each home |
| `implementation/shell/components/lock` | the lock screen, where accounts sign in and sessions unlock (`lock::signin`) |
| `implementation/shell/components/desktop/source/account.rs` | the desktop of the account signed in, and signing out |
| `implementation/applications/settings/source/users.rs` | Settings → Users |

## Accounts

An account is someone who uses the computer:

| Part | What it is |
|------|------------|
| User id | POSIX's (`uid`), from 1000. Never given to another account, even once its own is removed: the database keeps the next one, which only grows, so that what an account leaves behind (a file that records its id, a service's record kept by it) is never taken for a later one's |
| Login name | Its name to the system: 1 to 32 lowercase ASCII letters, digits, hyphens and underscores, starting with a letter, and none of the system's (`root`, `system`, `packages`...). It names the home, `/home/<name>`, and is `USER`. It stays as the account was made |
| Full name | What people see, of any script, 1 to 64 characters, without control characters nor those that reorder text (which would let one name show as another). No two accounts' are the same but for case. It changes as its account likes |
| Type | An *administrator* changes the computer, its software and every account; a *standard* account only itself |
| Password | A salted Argon2id hash of it, or none, when anyone at the computer may sign in to the account |
| Disabled | An administrator may disable an account: it does not sign in until enabled again |

The first account is the one Veda had before it had accounts: `user`, user
id 1000, home `/home/user`, an administrator, called *User* until it says
otherwise.

## Who answers what

Each question has one authority, which nothing else can stand in for:

| Question | Answered by |
|----------|-------------|
| Which accounts there are, and their passwords | the accounts service, alone |
| Whether a password is an account's | the accounts service, which counts the wrong ones |
| Who is signed in at the computer's screen | `init`, which holds the session, on the accounts service's word |
| Which account a process runs as | `init`, as it starts the process: in its identity, which no process forges, and which never changes while it runs |
| Whether a process reaches a file | the VFS, by the identity's account |
| Whether a program may change an account | the accounts service, by the program's identity, its account, that account's type, and that account's password given again |

So the lock screen never sees a password's record, only asks whether what
was typed is right; the VFS never asks the accounts service anything, as
the identity says whose a connection is; and `init` begins a session only
when the accounts service asks it to, having checked who signs in.

## Sessions

One account at a time is signed in at the computer's screen: its session,
a number `init` gives it that no other session has had since the system
started.

1. **The system starts** locked (the window system starts so when the lock
   screen is installed). The accounts service reads its accounts, and asks
   `init` for the session on, as it may have been started again; the lock
   service has it check passwords, and hears of every change
   (`accounts::watch`).
2. **Signing in.** The lock screen offers the accounts that may sign in
   (not disabled), most recently signed in first; with several, the user
   chooses one (Up and Down, Enter, or a click). It sends the password
   typed to the accounts service (`accounts::sign_in`), which checks it on
   a thread of its own, and if it is right asks `init` to begin the
   account's session (`launcher::begin_session`), makes its home again if
   it went, and answers; the lock screen then unlocks the screen. A
   computer with one account and no password signs it in at once, as Veda
   did before it had accounts.
3. **In the session**, what the launcher starts for the shell or the agent
   runs as the session's account, with its `HOME`, `USER` and `LOGNAME`,
   and what an application starts runs as it does. With no session on, the
   launcher starts nothing for a system service (`LaunchError::NoSession`).
   The programs the kernel command line asks for (`run=`, `systest`) start
   in the first session, as its account.
4. **Locking** (Super+L, the start menu, the agent, the idle lock) keeps
   the session: the lock screen asks for its account's password and nothing
   else, and no other account signs in meanwhile (`accounts::unlock`).
5. **Signing out** (the account's menu in the start menu): the shell asks
   every application window to close, as for a restart, writes the files to
   the disk, locks the screen and asks the accounts service to sign out
   (`accounts::sign_out`), which has `init` end the session with every
   process of it (`launcher::end_session`); the lock screen then offers the
   accounts again. The desktop follows the account signed in: its desktop
   folder, its wallpaper and its choices, and the system's wallpaper with no
   one signed in.

A session begins and ends only while the screen is locked, which services
that keep one account's data count on (the agent, below).

## Homes

Each account's home, `/home/<name>`, is its own. A program that runs as an
account reaches that home, and nothing else of `/home` but the installed
packages (`/home/packages`); listings of `/home` show it those two alone,
and the VFS refuses the rest before it looks a path up, so that a refusal
says nothing of what is there. What is or comes to be elsewhere in `/home`
(another account's home, one kept after its account went, a place no one
has yet) is out of reach until it is the program's own: nothing is shared
by being put there. The system's services reach every home, as they act for
whoever is signed in. What a program left running as it ended is still
its account's, and reaches what it did; a program the registry does not
know the lineage of reaches none.

Only the accounts service makes, moves or removes a home, or anything else
directly in `/home`: it makes one, with the folders every home has
(Desktop, Documents, Pictures, Music, Videos), as its account is made, and
again as the account signs in if it went; it removes one with its account,
or moves it, with what it holds, into the home of the administrator who
removed it, in a folder of `Removed accounts`. A home whose files are to be
kept is never deleted: should that move fail, it is set aside as
`/home/<name>.removed`, a name no account's home has, as is whatever is
where a new account's home goes before it is made, so that no account ever
finds another's files in its home. No program removes, moves or replaces
its own home.

The places every account's programs share, `/tmp` and `/dev/shm` (the
temporary files, the shared memory objects), keep nothing from one session
to the next: the accounts service empties them as a session ends, once its
programs have ended, and again before the next begins, so that no account
finds what another's programs left there (a page's upload, a compiler's
scratch files). None of the system's own programs keeps anything there.
Nor does the clipboard outlive its session: the lock screen, hearing that
the session ended, has the window system forget it.

What is in a home is the account's: its settings (`~/.config`, where each
application keeps its own), its Trash (`~/.local/share/Trash`), its
Terminal history, its Linux root (`~/.linux`, [Linux programs](LINUX.md#a-linux-root)),
its browser's history and downloads.

## Passwords

| What | How |
|------|-----|
| Kept | As a salted Argon2id hash in the PHC string format (19 MiB of memory and two passes, OWASP's choice), which records its parameters: one made with weaker ones is hashed anew the next time it is typed |
| Read back | Checked: only Argon2id 1.3, salted with 16 bytes at least, with parameters within what checking may cost. A record that cannot be read leaves its account unable to sign in, never without a password |
| Checked | On the accounts service's own thread, so that it goes on answering; compared in constant time, and what was typed wiped from memory once checked, in each process it went through |
| New | 4 characters at least, 256 bytes at most |
| Wrong | The first four cost nothing; each after them makes the next wait 30 s, then 1, 5 and 15 minutes. Each account counts its own, wherever they were given (the lock screen, Settings), so that guessing one account's password keeps no other from signing in. An account's are checked one at a time, each counted before the next is taken, so that asking from several programs at once outruns no wait. The count is on the disk: restarting gains nothing |

Every change of an account, but its own full name, goes with a password:
its own password changes with the one set now, and an administrator gives
their own password with every change of another account and with every
change of a type, as `sudo`, polkit and Windows' consent prompt ask again.
Whoever has an unlocked computer for a moment thus cannot change the
password that keeps it, nor make an account of their own, nor an
administrator of one. An account without a password gives an empty one.

## Who may do what

By identity (`init::ClientIdentity`), which carries the process's program,
whether it is a system service, and the account it runs as:

| Who | May |
|-----|-----|
| Any program of an account's | read its own account (`accounts::me`) |
| The lock screen | list the accounts, sign one in, unlock the session, hand over the password it kept before accounts |
| The desktop shell | list the accounts, read the session, watch, sign out |
| Settings | list the accounts, read the session, watch, change its own account; as an administrator's, every account |
| Other system services | read the session, watch |
| `init` | begin and end sessions for the accounts service alone |

And by the account's type:

| Change | Who |
|--------|-----|
| An account's own full name | the account |
| An account's own password | the account, with the one set now |
| Another account's full name | an administrator |
| Making and removing accounts, their types, their passwords, disabling them | an administrator, with their password |
| Installing, removing and updating software, its repositories | an administrator, through the Terminal or Settings ([Packages](PACKAGES.md)) |
| Ending the system's processes (Task Manager, `kill -f`) | an administrator |
| Ending another account's processes | no program of an account's |

The computer keeps an administrator who can sign in: the last one is
neither removed, disabled nor made a standard account. A change of an
account's type holds from its next session, as the identities of the
processes of the one on say what it was as it began. The agent changes no
account.

## What is kept

In the accounts service's private directory, `/home/.private/accounts`,
which no other program reaches:

| File | What it holds |
|------|---------------|
| `accounts` | The database, as JSON of a format number: the next user id, whether the lock screen may still hand over its password, and every account with its password's record |
| `throttle` | Every account's wrong passwords and when the wait they make ends, a line each (`<uid> <failures> <until>`) |

Each is written whole under another name, then put in its place in one
step, so that a crash leaves the old or the new, never half of either; the
database is read back once written, and taken only if it reads as it was
written. A change is made in a copy of the database, kept, then taken:
nothing changes if it cannot be kept. Read back, everything is checked:
the format, the user ids (in range, below the next, each once), the login
names (well formed, each once), the full names, the passwords' records. A
name the system has taken for itself since an account was made does not
keep that account from signing in.

Lookups are by user id and by login name, each in a tree, so that they
cost the logarithm of the accounts there are.

## Computers from before accounts

A computer that ran Veda before accounts keeps everything:

* **The account** is the first, `user`, made as the accounts service first
  starts, its home the one there was (`/home/user`).
* **The password** the lock screen kept is handed over by the lock service
  as it starts (`accounts::adopt`), with its count of wrong ones, and then
  removed from the lock service's private directory. Until it is handed
  over (or the lock screen has said it kept none), the first account does
  not sign in, so that no password signs it in before its own is there; a
  record that cannot be read is handed over as it is, and signs no one in,
  as it unlocked no screen.
* **The Linux root**, `/home/linux`, moves to the first account's
  `~/.linux`, as no account's programs reach anything else of `/home`.
* **Its choices** (wallpaper, the agent window's previews, applications'
  settings) were in `/home/user` already, which is that account's home.

## Failing safe

| What fails | What happens |
|------------|--------------|
| The accounts service crashes | `init` starts it again; it reads its accounts and asks `init` for the session, which outlived it. The session goes on |
| Its database cannot be read (damaged) | No account signs in, and the file is left as it is |
| The file system does not answer as it starts | It asks again every 5 s |
| An account's password record cannot be read | That account does not sign in; an administrator can set a new password |
| The lock service crashes | The screen stays locked until `init` starts it again; it shows the lock screen of the session on |
| The accounts service is away | The lock screen signs no one in and unlocks nothing, and says why |
| The window system restarts | It starts locked; the lock screen asks for the session's password (unlocking at once one without) |
| An application ends and leaves programs running | They are the application's still: they run as its account, count as its processes, and end with the session |
| A program is being started as its session ends | It is not started, or ends with the session |
| An application outlives its session | It starts nothing more: the launcher starts programs only for the session on |

## Limits

| What | Limit |
|------|-------|
| Accounts | 256 on a computer (user ids 1000 to 59999) |
| Login name | 32 bytes |
| Full name | 64 characters |
| Password | 4 characters to 256 bytes |
| The database read | 1 MiB (256 accounts take some 128 KiB) |
| Connections to the service | 32, 4 from one process |
| Requests waiting for the hasher | 16, one from each program at a time |
| Watchers | 16 |
| Accounts the lock screen shows at once | as many as fit, up to 6; the list scrolls for the rest |

## For programs

* **Their account's home** is `HOME`: `files::path::home()` and its folders
  (`files::path::documents()`, `pictures()`...), `files::trash::Trash::mine()`,
  `apps_common::store::config(name)` for an application's settings. No
  program names `/home/user`, which is the first account's alone.
* **Their account itself** (its full name, its type) is
  `accounts::Client::me`.
* **A system service that acts for whoever is signed in** asks the accounts
  service for the session and its account (`session`, `list`) and watches
  them (`watch`), as the shell does; or, if it serves one account, checks
  whose the session is as the screen unlocks, as the agent does.
* **Deciding by account**: a service reads the caller's `uid`, `home` and
  `admin` in its identity.

## Testing

| What | Where |
|------|-------|
| Names, passwords' records, waits, the database's rules and what is kept, the policy | the accounts service's library (`cargo test -p accounts`) |
| Sessions | `init::sessions` (`cargo test -p init`) |
| Who reaches which home | `filesystem::access` (`cargo test -p filesystem`) |
| Who the lock screen is for, choosing an account | `lock::signin`, `lock::screen` (`cargo test -p lock`) |
| The protocol on the wire, refusals that say what to do | `proto::accounts` (`cargo test -p proto`) |
| What a program may ask of the accounts service, and reach of `/home` | `systest`'s *accounts* and *homes* |
| Adding an account, signing out, choosing an account and signing it in, a wrong password counted against it alone, what it reaches, the agent's settings not its to see, what its programs left in `/tmp` and the clipboard going with its session, removing it with its files kept | `verification/ui/accounts.vts` |
| Passwords on the lock screen, the wait, startup with a password, restarts | `verification/ui/lock*.vts` |
| The agent in another account's session: what its model calls waits, nothing is done there or with that account's applications, and a reminder due meanwhile is told once the first account is back | `verification/agent/another-account.vts` |

## Limitations and next steps

* **One session at a time.** Switching account signs the last one out;
  several sessions side by side, switched between without closing
  anything, is next: the window system keeping each session's windows, the
  lock screen offering the others, and each session a `/tmp` of its own.
* **The agent serves the first account alone**, whose settings, keys,
  memory and permissions it keeps: in another account's session it
  neither listens nor talks, does nothing there and works with none of its
  applications, and another account's Settings neither sees nor changes
  what it keeps. Should the first account be removed, the agent serves
  no one, and keeps what it kept for it. An agent of every account's, its
  data in a directory of the account's own and going with it, comes next.
* **POSIX's user database** (`/system/etc/passwd`) names the first account
  alone, and `getuid` says 1000 for every account: programs that go by
  `HOME` and `USER` (most) are right, those that look the account up in the
  database are not yet.
* **To come:** a guest account whose home goes as it signs out; homes each
  encrypted with their account's password (now all are, with one, if that
  was chosen as Veda was
  [installed](INSTALLING.md#encrypted-files)); other ways of signing in
  (PINs, security keys) beside passwords; accounts of a directory of the
  network's; recovering a computer whose last administrator forgot their
  password; network settings and the firewall's for administrators alone.
