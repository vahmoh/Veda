<!-- SPDX-FileCopyrightText: © 2026 Vahid Mohammadi -->
<!-- SPDX-License-Identifier: GPL-3.0-only -->

# Agentic Mode

Veda shows the computer in one of two modes. In **Desktop Mode** you work
in windows, and the agent assists from its corner. In **Agentic Mode** you
work by talking to the agent, aloud or in writing: the screen is the
conversation, what the agent does about it, and the applications it does
it in. The same system runs under both, and switching loses nothing. This
document covers what Agentic Mode is like, how it is built and how it is
tested; [The agent](AGENT.md) covers the agent itself.

**Contents:** [Two modes](#two-modes) · [The workspace](#the-workspace) · [Talking, typing and stopping](#talking-typing-and-stopping) · [Watching the work](#watching-the-work) · [Applications and windows](#applications-and-windows) · [Consent and safety](#consent-and-safety) · [How it is built](#how-it-is-built) · [Testing](#testing) · [Limitations](#limitations)

## Two modes

| | Desktop Mode | Agentic Mode |
|---|---|---|
| You | open, arrange and use applications | say or type what you want |
| The agent | answers from its window in the corner, when called | has the screen: its words, its work and the applications it works in |
| Applications | windows you arrange | on a stage: one in front at a time, the rest waiting or at work |
| The taskbar | start button, applications, tray | none: a shelf of what is open, and the status at the top right |

Switch with **Super+A**, with the button beside the agent's ring on the
taskbar, with **Desktop** at the workspace's top right, or by asking
("give me the desktop", "take over the screen"). A new account starts on
the desktop, and each account comes back to the mode it used last.

A mode is a view. Applications keep running, the conversation goes on,
and popups, notifications and the firewall's questions show in both. The
windows on the screen are **set aside** as Agentic Mode comes (they wait on
the shelf), and **return as they were** when it goes: the same sizes, the
same order, the one that was in front in front.

Agentic Mode comes over 2.8 seconds: the desktop's wallpaper steps back,
blurred and dimmed, and the workspace comes forward out of it. What is
typed meanwhile is taken. The desktop returns at once. When a
conversation is over, the agent's ring takes two seconds to fall asleep.

## The workspace

The workspace moves between three compositions as the conversation and the
work come and go, each a smooth step from the last:

* **Quiet.** Nothing has been said: the agent's ring in the middle of the
  screen, a greeting, the field to write in, and a few things one might
  ask.
* **Talking.** The conversation has the middle of the screen, under a
  smaller ring.
* **Working.** An application is on the stage, or the agent works in one:
  the conversation stands at the left, and the rest of the screen is the
  stage.

Its parts:

| Part | What it is |
|------|------------|
| The ring | The agent, as in its window on the desktop: it breathes while it listens, glows with its voice, and a light runs round it while it thinks. A click wakes it or puts it to sleep, as Super+Space does |
| The thread | What you said (or typed), each thing the agent did about it, and what it answered, in order |
| The field | Whatever you type anywhere on the workspace is written here; Enter says it. Beside it: the agent's voice, the microphone, and one button that says what is written or stops the agent |
| The stage | The application in front, a window like any other; or, with none in front, live pictures of the applications the agent works in (the five it used last), each with what it is doing there under it, and a tick once its work there is done |
| The shelf | Everything open: in front, waiting, or at work for the agent. A click brings one in front, or sends the one in front back to wait |
| The status | The date and time, the network, the sound and the power menu, which open the same flyouts as the taskbar's tray, and the way back to the desktop |

Tapping Super opens the start menu there too, to start an application by
hand.

## Talking, typing and stopping

Voice and writing are equals, and mix freely in one conversation.

* **Talking** is as on the desktop: say the agent's name, click the ring
  or press Super+Space, and talk over it whenever you like.
* **Typing** needs nothing first. The workspace has the keyboard whenever
  no application's window does, and the field has the workspace's: type,
  press Enter, and the agent wakes for what you wrote and takes it as it
  takes what it hears. A typed turn takes the place of what the agent was
  saying, as talking over it does.
* **Stopping**: Escape, or the field's button, whenever the agent is
  thinking, saying or doing something. Its voice stops at once, and what
  it had asked for that has not started is not done. The answer on its
  way is dropped: the language model has what it had said until then as
  its turn, and goes on from your next one. A call that had started runs
  to its end, and the model has what came of it with your next turn. The
  agent then waits, without a word.
* **Without its voice** (the speaker beside the field) the agent answers
  in writing alone, and still listens. The choice is kept for the account.
  Nothing is asked of the computer's voice then.
* **The microphone** (beside it) is the one switch there is: off, the
  agent hears nothing, in a conversation or for its name.

In Agentic Mode the conversation is one thread: a new conversation after a
quiet spell carries on from what is on the screen, where on the desktop
each starts afresh ([How a conversation works](AGENT.md#how-a-conversation-works)).

What is said shows as it is said. Your words appear as the listener
hears them. The agent's answer appears a word at a time: as its voice
comes to each word where it speaks, and as the model writes where it
answers in writing. An answer you stop or talk over ends where it was,
in a dash, and says "Stopped".

## Watching the work

Each function the language model calls shows in the thread as a **step**,
from the moment it is queued:

| Step | Shows as |
|------|----------|
| Running | A spinner |
| Done | A tick |
| Failed | A cross, and why, in a line |
| Waiting | A lock: the agent needs your OK, which the card under the thread asks for |
| Declined, stopped | Dimmed, with which |

A step reads like an item on a list ("Files · Search Pictures for
“lighthouse”", "Text Editor · Save", "Settings · Set the volume to 40%"),
with the application it works in, or the part of the system that does it
(Settings, Files, Timer, Memory), and what it acts on. The words are the
agent service's (`agent::activity`); what they name comes from the call,
and is kept to one short line without the marker of the computer's own
notices, so nothing a call carries can pass for more than a name on the
screen.

A step that is done may show what came of it, under its line:

| What was done | Shows |
|---------------|-------|
| A sum, a conversion | The Calculator's own line on a card ("80×15% = 12"): what an application gives as `summary` |
| Something remembered | The words on a card, and "Kept on this computer" |
| The wallpaper set | The system's pictures in a row, the chosen one marked |

A timer or reminder that is set shows on the shelf, counting down to when
it is due, until it comes due or is cancelled. The shelf shows the three
soonest.

An application the agent works in that is not open runs in the background
([Applications in the background](AGENT.md#applications-in-the-background)),
and the stage shows it **live**: the one the agent is in now large, the
others in a row under it, each with what the agent is doing there. The
window system draws those pictures (mirrors), so the shell never reads an
application's pixels. A click on one brings the application in front,
where it is yours; its close button closes it.

## Applications and windows

One application is in front at a time, and it is a real window: you work
in it directly, with its title bar and its buttons.

* **Coming on the stage.** A window that comes on the screen (you took it
  from the shelf, the agent showed it, you started it) fills the stage,
  once. What you make of it afterwards is yours: restore it, snap it, move
  it.
* **Waiting.** Its minimise button sends it to the shelf, as does a click
  on its pill there.
* **The keyboard** is the window's while it is in front; a click on the
  conversation gives it back to the field.
* **Leaving.** Back on the desktop, windows that filled the stage have
  their own sizes again, and those set aside return in their old order.

## Consent and safety

Nothing about consent changes with the mode ([Consent and safety](AGENT.md#consent-and-safety)):

* **The agent service holds what needs consent**, and only the shell
  answers. In Agentic Mode the request shows as a card at the thread's
  end, where the step that waits for it is, in place of the agent's window
  or a notification; the line under the agent's name says "Waiting for
  you" meanwhile. Its buttons are the shell's: the agent cannot press
  them, and nothing said or typed allows anything.
* **Only the shell** writes to the agent for you, stops it, and turns its
  voice off (`agent::say`, `interrupt`, `set_voice`), recognised by the
  process identity that init attaches to every connection, as for
  approvals.
* **Only the agent** may ask the shell for the other mode, and switching is
  routine: a mode is a view, and you switch back with a key.
* **Only the shell** makes a workspace or names its stage, and the mirrors
  on it are the window system's own pictures.
* **What a typed line is.** It goes to the language model as your turn,
  like what you say, as one line. What the computer tells the agent starts
  with `[System]`, and that marker is taken out of what is typed: a line
  is yours, never the computer's. Consent is the service's to hold in any
  case, whatever the model reads.
* **Behind the lock** the workspace is hidden like every window, and the
  agent neither listens nor talks. Nor does it in another account's
  session ([Accounts](ACCOUNTS.md)): it takes no typed line there, and
  tells that session's shell nothing of the conversation, which it tells
  again once its own account is back at the screen.

## How it is built

Three programs take part, each with what it decides apart from its I/O in
a library tested on the host.

| Where | What |
|-------|------|
| `proto::shell` | `Mode`, and `mode`/`set_mode` |
| `proto::agent` | `Line`, `Step`, the `Said` and `Step` events of the interface's link, and `say`, `interrupt`, `set_voice`, `set_mode` |
| `proto::display` | `WindowKind::Workspace`, `set_stage`, and `WindowEvent::ModeKey` |
| `compositor::workspace` | The workspace in the window system: under every window, the keyboard when none has it, the stage as the work area, the shell's keys |
| `agent::activity`, `agent::feed` | How each call reads as a step; the conversation as the interface is told it, numbered, told once, kept for an interface that attaches later |
| `agent::given` | The turns the language model is given as the user's: what the user wrote or said, told apart from the computer's notices |
| `agent`'s `thread` | The service's side: lines and steps as they happen, typed turns, stopping, the voice, the mode in the instructions |
| `shell::agentic` | The thread, the layout of every composition on any screen, what becomes of windows as the mode comes and goes, the greeting, each account's choices |
| `shell`'s `workspace` | The workspace's window: backdrop, conversation, field, stage and shelf, status and power menu |

* **Stopping.** The agent keeps the conversation itself, so a stop needs
  no word to the language model: the answer on its way is dropped where
  it was, what was said of it is the agent's turn, and the calls that
  wait are taken out of the worker's queue and given an end. A call that
  runs is left to end: its result is the model's, but it asks the user
  nothing. The model is asked nothing more until the user's next turn.
* **The feed.** The agent service tells the shell lines and steps on the
  link it already had for the ring and approvals. Each has a number, from
  the clock as the service starts and greater than the last, and a step is
  told again under its number as it comes further. Either side may start
  again without the other: the service tells a shell that attaches the
  conversation as it stands, and a shell that outlives the service ends
  what was running and joins what the next one tells to the same thread.
* **Told as it is said.** A line is told while it is being said, again
  under its number as its words come, and a last time when it is whole
  (`agent::feed`): what the user says as the listener hears it, and what
  the agent answers as the model writes it or, by voice, as the voice
  comes to each word (the sound of a sentence is taken to be spread over
  its letters: `agent::sentences::heard`). A line says whether more of
  it is to come and whether it was cut off; one that came to nothing (a
  cough the listener made no words of) is told again without words, and
  the shell takes it away. What the user writes is a line as they send
  it, and what the agent says of its own accord (its greeting) a line at
  once. The computer's notices to the agent are never lines.
* **What came of it.** A step that ends well is told with what it shows
  (`proto::agent::Shown`, worked out by `agent::activity::outcome` from
  the call and its result): words, or the name of the desktop's new
  picture, which the shell looks up among the system's own wallpapers and
  draws from its own small copies. The timers still to come due are told
  whole whenever one is set, cancelled or due, and as the shell attaches.
* **The layout** is a function of the screen and of how far the workspace
  is between its compositions, so drawing every step of a transition is
  drawing a layout. Sizes follow the screen's height, as the lock screen's
  do.
* **The stage** is told to the window system once: where windows go does
  not move as the workspace does.
* **Drawing.** The workspace paints its own backdrop (the wallpaper,
  blurred and dimmed, made once a wallpaper) around the places the window
  system draws, measures the thread once for a thread and a width, draws
  only what of it is seen, and presents only what changed.

## Testing

| Tests | What they check | Run by |
|-------|-----------------|--------|
| `cargo test -p shell` | The thread and where a conversation begins in it, the layout on screens from 1024×768 to 4K, staging, the greeting, a timer's countdown, the consent card's words, the choices kept | `cargo automation test` |
| `cargo test -p agent` | Steps' wording and bounds, the feed (numbering, typed and spoken lines, lines that grow, are cut off or come to nothing), the words heard of what the voice says, the turns given, the instructions of each mode | `cargo automation test` |
| `cargo test -p compositor` | The workspace: whose it is, its layer, the keyboard, the stage, the shell's keys | `cargo automation test` |
| `verification/agent/agentic.vts` | The mode in Veda, with the script as the agent's language model: switching, windows set aside and returned, a typed turn, steps, the stage, consent in the thread, stopping, the agent switching, the mode kept across a shell restart | `cargo automation test --ui` |
| `verification/agent/unattended.vts` | A conversation that a notice starts is not the user's until they write in it | `cargo automation test --ui` |
| `verification/agent/results.vts` | What came of a step shown under it (the wallpapers, a sum, a memory), the system's parts named, a timer counting down on the shelf and leaving it | `cargo automation test --ui` |
| `verification/agent/words.vts` | An answer shown as it is written, a word at a time; Escape cutting it off, and its line saying so | `cargo automation test --ui` |
| `verification/agent/together.vts` | Several applications at work at once: a sum there while a command still runs, the Terminal drawing what the command prints, calls into one application in their order, a function of the system's waiting for the applications; the stage's pictures, and the tick on each when its work is done | `cargo automation test --ui` |
| `verification/agent/stop-running.vts` | Escape while a function runs: it runs to its end, and the model has what came of it with the next turn | `cargo automation test --ui` |

The script plays the agent's language model, as in the agent's other
tests ([Testing](AGENT.md#testing)): it writes the user's turns with
`agent-text user "…"` and has the model answer with
`agent-text agent "…"` (`automation/source/script.rs`). The README's two
pictures of the modes come from `documentation/modes.vts`.

## Limitations

* One application is in front at a time; arranging several side by side is
  what Desktop Mode is for.
* The agent serves the computer's first account ([Accounts](ACCOUNTS.md)):
  in another account's session the workspace shows, but the agent neither
  listens nor answers.
