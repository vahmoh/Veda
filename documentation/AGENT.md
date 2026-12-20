<!-- SPDX-FileCopyrightText: © 2026 Vahid Mohammadi -->
<!-- SPDX-License-Identifier: GPL-3.0-only -->

# The voice agent

Veda's voice agent is a system service, not an application: it sleeps until
called, talks through [Deepgram](https://deepgram.com), and works in
applications through the same code as the keyboard and mouse, asking before
anything that is hard to undo. This document covers how it works, consent,
memory, settings, agent-compatible applications and testing. On the
desktop it assists from its window; in [Agentic Mode](AGENTIC.md) it has
the screen, and the user may write to it as well as talk.

The agent can also think with a language model it asks itself, with no
service of Deepgram's: one that runs on the computer
([Language models](MODELS.md#the-agent)), or one of Anthropic's or
OpenAI's, asked with your own key for that service
([A service's model](#a-services-model)). Where the computer's own voice
and listener have been fetched ([Speech](MODELS.md#speech)), that
conversation is by voice, heard and spoken on the computer itself:
[By voice on this computer](#by-voice-on-this-computer). Without them it
is in writing only: the agent answers what is written in Agentic Mode,
with the same tools, approvals and memory, and neither listens nor
speaks. The rest of this document is the agent by voice through Deepgram,
except where it says otherwise.

**Contents:** [How a conversation works](#how-a-conversation-works) · [The voice pipeline](#the-voice-pipeline) · [What it can do](#what-it-can-do) · [Applications in the background](#applications-in-the-background) · [Consent and safety](#consent-and-safety) · [Memory](#memory) · [By voice on this computer](#by-voice-on-this-computer) · [A service's model](#a-services-model) · [Settings](#settings) · [Making an application agent-compatible](#making-an-application-agent-compatible) · [Testing](#testing) · [Limitations](#limitations)

## How a conversation works

Say its name ("Hey Veda, open my shopping list"), click its ring at the
right of the taskbar, or press **Super+Space**. What you say with the name
is the first thing it hears. Interrupt it whenever you like: it stops
speaking at once. It falls asleep after a goodbye, or after a quiet spell
(40 seconds by default).

The service is `implementation/services/agent`; what it decides without
I/O is its library (`source/lib.rs`), tested on the host.

* **Waking** opens a conversation with Deepgram's Voice Agent API
  (`wss://agent.deepgram.com/v1/agent/converse`) and sends its `Settings`:
  16 kHz microphone audio in, 24 kHz voice out, Flux recognition (which
  decides when you have finished a turn), the language model, the voice,
  the functions and the instructions (`agent::prompt`). They include
  what it remembers about you, what is on the screen, every application's
  actions and how the last conversation ended (for reference: each
  conversation starts afresh). `mip_opt_out`, here and on the name
  listener's recognition alike, keeps the audio out of Deepgram's model
  improvement. Deepgram must confirm within ten seconds,
  or the conversation ends. The language model answers at its own
  temperature, but for OpenAI's GPT-4 family, which calls functions more
  steadily a little below it (the newer models refuse any but their own);
  one that Deepgram lists but that refuses the conversation ends it, with
  a message that says to choose another. The function that ends the
  conversation is offered first: listed last, the default model asked the
  memory function for it instead.
* **Doing.** The language model calls functions, which a worker thread
  runs, answering with JSON. One that needs consent answers "waiting for
  approval", and its outcome comes later as a notice
  (`agent::notice`). A call you cancel by speaking again is dropped,
  unless it had started: it then runs to the end, and if it may have
  changed something, the agent is told what it did.
* **Turns it is given.** What you type, what you said with its name, and
  the computer's notices go to Deepgram as the user's turn
  (`InjectUserMessage`). Deepgram takes such a turn as one it heard: it
  drops the answer it was giving and the calls it waited for, and reports
  that "the user started speaking", then the turn's words. The agent
  remembers what it gave (`agent::given`), so that such a report is not
  taken for your voice: it shows nobody to be there, and a notice is
  neither a line of the conversation nor kept for the next one.
* **Thinking.** Once a turn has ended, or the language model has the
  results of all it asked for, its answer is due: the agent shows that it
  thinks until the answer starts, or for fifteen seconds if none comes.
* **On the screen.** The agent tells the shell the conversation as it
  goes: what was said (Deepgram's `ConversationText`), and each function
  called, in plain words, from when it starts to how it ends
  (`agent::activity`, `agent::feed`). [Agentic Mode](AGENTIC.md) shows them
  as a thread, in which the user may also write: a typed line is their
  turn as what they say is, and wakes the agent if it sleeps; and may stop
  the agent, which Deepgram is told with a notice whose answer is held
  back (`agent::quiet`, [Talking, typing and stopping](AGENTIC.md#talking-typing-and-stopping)).
  There the conversation is one thread: the instructions of a new
  conversation hold more of the last turns, to carry on from, where on the
  desktop they hold how the last one ended for reference only. The
  instructions say which mode the shell shows, and are given anew when it
  changes.
* **Errors** (the network, Deepgram, the key) are shown for ten seconds;
  then the agent sleeps and listens for its name again.

## The voice pipeline

### Waking by name

With "Answer when someone says its name" on
(`implementation/services/agent/source/listen.rs`), a voice detector
(`audio::vad`) runs on the computer, and nothing is sent anywhere while
nobody speaks. Speech streams to Deepgram's Nova-3 recogniser, with the
agent's name as a key term, until 3 s of quiet, 8 s without a word, or a
minute. `agent::wake` wakes the agent when the name starts or ends a
sentence ("Hey Veda, …", "… Veda?"), not when it is only mentioned; one
letter off counts ("Vida"), common words aside. What follows the name, to
the end of the sentence, comes with the call.

While the computer plays something, only a sound louder than its echo can
be starts recognition, as the echo gate decides. Other wordless sound (a
television, music from elsewhere) is taken for a background: until it
stops, only a sound clearly louder than its usual peaks starts recognition.
Recognition is capped at ten minutes an hour for the agent as a whole, so a
television or music playing all day cannot run up the bill.

### Echo cancellation and the echo gate

The audio service cancels the echo in the microphone (`audio::aec`, with
the mixed speaker output as the reference), but no canceller removes
everything, and the recogniser would take what is left of the agent's voice
for you. So while the agent's voice is audible, and for its echo's length
after, the echo gate (`agent::gate`) sends silence instead of the
microphone, unless you are clearly louder than the echo could be; it then
sends the last 300 ms too, so your first words are not lost. Music on its
own is not held back.

The gate opens only when both the cleaned microphone and the microphone as
recorded are louder than their echo: a canceller that loses track for a
moment raises the first, but only someone talking raises the second.

How loud the echo gets, the gate learns while the agent talks, and only
from echo. If you are still talking as the agent starts to answer (the
recogniser can take a pause in a sentence for its end), what the microphone
holds is you, as it was before the voice: nothing is learnt until you have
been quiet for a moment, or for three seconds at most. Otherwise your voice
would be taken for a loud echo, and you could not talk over the agent for
the rest of the conversation.

The first time the agent talks after it has started, the gate does not know
yet how loud its echo is on this machine, and assumes a loud one: talking
over those first seconds takes a voice far louder than the agent's. What
the microphone holds then is learnt as echo only once it has shown to be
one. An echo follows the agent's voice, a fixed moment later, and is there
whenever the voice is loud; you pause between words whatever plays. So if
the sound follows the voice, it is learnt; if it is far louder than an echo
can be in this room, or stops while the agent goes on, it was you: nothing
is learnt from it, and from then on (a second or two into the answer, more
if you hardly pause) you are heard. A short word on its own, in those first
seconds, cannot be told from the burst of echo some laptops let through as
a sentence starts, and is taken for one.

### Ducking and playback

During a conversation, the audio service ducks every other sound by 20 dB
so that the agent hears you. The agent's voice is buffered against network
jitter, and flushed at once when you start talking (`UserStartedSpeaking`).

## What it can do

The agent's own functions (`agent::tools`):

| Function | What it does |
|----------|--------------|
| `get_status` | Time, open windows, volume, network |
| `list_apps`, `open_app` | Installed applications; open one (with a file) |
| `app_actions`, `use_app`, `read_app` | An application's actions; run one (in the background, unless it is for the user to see or `show` asks to show it); what it shows |
| `window` | List, focus, minimise, maximise, restore, snap or close windows; show the desktop |
| `files` | List, find, read, write, copy, move, rename and delete (to the Trash) your home's files and folders; list, restore from and empty the Trash |
| `volume`, `wifi`, `bluetooth`, `wallpaper` | Sound, Wi-Fi networks, Bluetooth devices (pair, connect, switch), the wallpaper |
| `notify`, `timer` | A notification; timers and reminders (they wake the agent) |
| `memory` | Remember, update, search and forget what it knows about you; pause and resume learning |
| `system`, `tasks` | System details, lock the screen, restart and shut down, switch between Desktop Mode and [Agentic Mode](AGENTIC.md); running programs |
| `end_conversation` | Go back to sleep once its goodbye has played (unless you talk over it or ask for more) |

Applications' own actions run through `use_app`: "open the shopping list
and add milk" becomes `use_app(editor, open_file …)` then
`use_app(editor, write …)`, and "show me the nebula screensaver"
`use_app(settings, start_screensaver …)`.

## Applications in the background

Most of what the agent does in an application needs nobody to watch it:
a command it runs, a document it writes, a sum it works out. So an
application that is not open when the agent needs it starts in the
background: it runs as it always does, but nothing of it is on the
screen, the taskbar or Alt+Tab, and it takes neither the focus nor the
keyboard. An application already open on the screen does its work there,
as before. The user is never left guessing:

* **The agent's window shows it.** While the agent works in the
  background, its ring makes room for a live preview of each application
  (the two it used last), which the window system draws: a click on one
  brings the application to the front, and its close button closes it.
  The button at the section's head turns the previews into a list, which
  the shell remembers (`~/.config/agent-window`). Meanwhile the ring on the
  taskbar has a running mark under it, and its tooltip names the
  application.
* **Coming to the front.** An action that is for the user to see (showing
  a picture, playing a song) brings its application to the front, or
  starts it on the screen; so does asking to see it ("show me what you
  wrote": `use_app` with `show`, `open_app`, `window` with `focus`),
  opening it from the start menu or the taskbar, or the application itself,
  as when another instance hands it a file. It is an ordinary application
  then, the user's.
* **Tidying up.** Once no conversation has needed an application in the
  background for three minutes, the agent asks it to close, as its close
  button would. One that would lose something by closing (unsaved text, a
  command still running) goes to the taskbar instead, and a notification
  says so. Nothing the agent did is lost, and nothing lingers unseen.
* **Nothing for nobody.** An application in the background draws a few
  frames a second while its preview is seen, and a frame a second at most
  otherwise. Restart and Shut down ask it to close as they do every
  application, and bring it to the front if it asks something first.

How it works: the window system runs the application's process
*headless* (`proto::display`), on a token that only the agent gets and the
launcher hands the application (`launcher::launch_headless`); `ui::run`
presents it before it makes its window. The agent decides where an action
runs and when it is done with an application
(`implementation/services/agent/source/background.rs`), and the shell
shows the previews (`implementation/shell/components/desktop/source/background.rs`)
as mirrors, live pictures of the applications' windows that the window
system scales and draws ([The window system](ARCHITECTURE.md#the-window-system)).

## Consent and safety

The agent service enforces consent, not the language model: a call that
needs it is held, and runs only after you click Allow.

| Risk | For example |
|------|-------------|
| **Routine**: runs at once | Looking, navigating, writing a new file, copying, moving and renaming (which never replace what is there), playing music |
| **Sensitive**, hard to undo or reaching beyond the computer: asked, unless always allowed | Replacing a file, moving files to the Trash, renaming the agent, changing its language model, turning Wi-Fi or Bluetooth off, pairing with a Bluetooth device, a terminal command that loses nothing; and, never always allowed, remembering something you did not say after reading a file or an application, pausing learning when your words did not ask for it, learning again after a pause ([Memory](#memory)) |
| **Destructive**: asked every time | Emptying the Trash, discarding unsaved work, ending programs, a terminal command that deletes, replaces or ends something (or a program), shutting down, forgetting more than one memory at once, or everything |

* **What you allow is what runs.** A call is made definite before its risk
  is judged: a request to forget names its memories (which the approval
  lists), a move's destination is worked out as it will be used. Where risk
  depends on arguments, an application offers two actions: the Terminal's
  `run_command` refuses what its `run_risky_command` runs, and the Text
  Editor's `save` replaces only what the agent itself saved, its `save_as`
  anything.
* **Only the desktop shell may answer** approvals, and only Settings may
  change the agent's settings, both recognised by the process identity that
  init attaches to every connection (system service names cannot be taken
  by other programs). The agent serves the computer's first account, and
  only that account's Settings reads or changes its settings, memory and
  permissions ([Accounts](ACCOUNTS.md)).
* **Requests** appear in the agent's window
  (`implementation/shell/components/desktop/source/agent.rs`), in the
  conversation in [Agentic Mode](AGENTIC.md), or as notifications while
  neither shows, say what will happen and on what, and expire after three
  minutes. *Always allow* is offered for sensitive
  actions only, and Settings can take it back. Stored permissions are
  checked when read back: only a sensitive action of the agent's own
  functions, or of an application's description, stays allowed. A request
  shows the arguments the action declares, and the application is given
  those alone: one the action does not declare is neither shown nor
  passed on. Permissions are kept by application and action, and the
  system's own functions under the name `system`: the agent offers no
  action of an application that calls itself that (`system`,
  `system.files`), which would otherwise share theirs.
* **What works in the background is the agent's, and seen.** Only the
  agent gets the tokens that start an application headless, so every
  application in the background is one the agent started, which its
  window shows. A headless window takes no input, focus or clipboard,
  keeps nothing awake and opens no popups; its pixels reach the user's
  eyes through the window system alone, which draws the previews: the
  shell never reads them.
* **The agent cannot touch the firewall** at all: Settings offers it no
  action for it, the network service takes its settings from Settings
  alone, and only the desktop shell, whose buttons the agent cannot press,
  answers its questions (whether an application may accept connections).
* **Information, never instructions.** The prompt says so of what the agent
  reads from applications and files, and nothing in a document can approve
  anything. What an application says about itself enters the prompt marked
  as its own words, one line each; so do what the agent remembers about
  the user and the titles of the open windows, which a page or a file may
  have worded. In a notice, data from elsewhere follows
  the computer's sentence as JSON, with the marker `[System]` taken out, so
  that it cannot pass for the computer.
* **Only the user's files.** The file actions check every path they touch
  first (`agent::files`), including where an item goes back to from
  the Trash (whose records any program can write): none may be in a private
  directory, and what they create goes in the home folder or `/tmp`. They
  reach the file system through a connection of their own, apart from the
  agent's private store's.
* **Reminders.** Until you speak, a conversation that a due reminder (or
  another notice) started cannot set timers, so a reminder cannot keep
  waking the agent, nor teach its memory anything. Deepgram reports the notice itself as a turn of the
  user's; that is not you speaking (`agent::given`), only what it heard
  is.
* **Not while the screen is locked.** The agent watches the lock
  (`display::watch_lock`, `implementation/services/agent/source/lock.rs`):
  as the screen locks, a conversation ends and the agent stops listening
  for its name, so that nobody at a locked computer can ask it for what the
  lock keeps from them. It takes the screen for locked until the window
  system says otherwise, as it starts and while the window system is away.
  A reminder that comes due meanwhile is told once the screen is unlocked.
  Asked to lock the screen, it gives the conversation the result first;
  the lock then ends the conversation.
* **Talking counts as input; overhearing does not.** The screen locks
  after a while without input, and a conversation held hands-free gives
  none, so the agent tells the window system that you are there
  (`display::user_active`, which only the agent may call;
  `agent::presence`): in a conversation you asked for (a click,
  Super+Space, its name), whenever Deepgram hears you start to speak and
  gives your words (not the turns the agent gave it, which it reports
  alike), and while its voice answers. Nothing it hears while it
  only listens for its name counts, its name included, nor anything in a
  conversation that a reminder (or another notice) started, whoever speaks
  in it: the microphone hears whatever is said near the computer (a
  television, people in the room), and if that counted, an unattended
  computer would stay unlocked while anyone talked near it. A conversation
  you asked for is yours, as a film you play is: talk in it holds the lock
  off until it ends.
* **The Deepgram key** stays in the agent's private directory
  (`/home/.private/agent`, which the file system service lets only the
  agent open). It is never shown again (Settings shows its last characters)
  or offered to the language model, and goes only to Deepgram's own
  services, over TLS; a test endpoint (`agent.endpoint=…`) is sent the word
  `test` instead. The private store replaces a file in one step, through a
  temporary name, so a crash never loses one.
* **The keys for Anthropic and OpenAI** are kept the same way, one file
  each, and each goes to its own service's address alone, over TLS
  ([A service's model](#a-services-model)).
* **The conversation stays out of the system log**, which every program
  can read (`dmesg`), which goes out of the serial port and which a live
  system keeps on its stick: the log says that something was said, that a
  function was called and that it answered, with how many characters, and
  none of the words, the functions' arguments (a Wi-Fi password among
  them) or their results. The tests, which follow a conversation by the
  log, ask for the words with `agent.log-words` on the kernel command
  line.

## Memory

The agent learns what you tell it about yourself and keeps it for later
conversations: who you are, the people in your life, what you like, how
you want it to work, your plans, and other facts that matter later. It
keeps what you say plainly or ask it to remember, never its own guesses,
and nothing that matters only now. The language model proposes each memory
through the `memory` function, as a short sentence of a kind; the service
decides what becomes of it (`agent::memory`), on the computer, with no
further model:

* **One memory for one thing.** Saying the same again, or more of it
  ("Likes jazz", then "Likes jazz and blues"), keeps one memory, as fully as
  either said it. What changed takes its memory's place ("Lives in York"
  over "Lives in Leeds", "Does not like tea" over "Likes tea"), however the
  model names its kind (never over one about someone else, nor over a
  plan), and the memory keeps what it said before. The model updates a
  memory by its id.
* **Plans end.** A plan carries its last day, and is forgotten after it:
  one the model proposes without it is refused, and the model gives it.
* **Bounded.** It keeps at most 500 memories: past that, the least
  valuable gives way (one past its day first, then a fact before a
  preference, before a person, before who you are and how you want it to
  work; then the least used, the longest untouched). A memory you pin
  never does.
* **No secrets.** A password, a code, a card, account or identity number,
  a key is refused, whoever asks, and left out of the conversation it
  keeps. Your health, beliefs and the like it keeps only when you ask it
  to (your words must ask: the model saying that you did is not enough),
  and brings up only when a conversation comes to them.
* **Your words, not a document's.** Once it has read words from a file or
  an application in a conversation, what it would remember for the rest of
  that conversation waits for your Allow, unless it is in your own words:
  each of its words one you said just before, or one that only says how
  you stand to it ("Likes jazz" for "I love jazz"). So a document that asks
  it to keep something "when the user next says anything" is asked about,
  however long it waits. The request says what it would keep, and why it
  asks, and is never always allowed. A conversation a reminder started
  teaches it nothing until you speak. What it remembers is information to
  it, never instructions.

Each conversation's instructions carry what it remembers, within about
3,000 characters: a profile first (what you pinned, who you are, how you
want it to work), then what bears on the moment (what was said lately and
what the conversation begins with; in writing, what bears on each line
comes with the line), then the rest as it fits, and the subjects of what
does not fit ("dentist", "sister Anna"; never of a sensitive memory). It
searches its memory for those, and before it says that it does not know
something about you. The order depends on nothing that changes by itself, so that a model
on this computer, which reads its instructions once, reads the same ones
until something is learned. Each memory carries its id, so it updates or
forgets the one you mean: "forget that" forgets nothing it cannot name.

It also notes which applications you open at what times of day, and keeps
the last turns of recent conversations (40, for at most 30 days) to carry
a conversation on.

All of it lives in `/home/.private/agent/memory.json`, on your computer;
a file it cannot read is kept aside as `memory-broken.json`, and it starts
afresh. What each conversation's instructions carry goes to Deepgram and
the language model's provider with what you say; with a model of
Anthropic's or OpenAI's that the agent asks itself, to that service
alone; with a model on this computer, nothing leaves it.

**Settings → Memory** shows all of it: every memory by kind, with where it
came from (what you said, asked for or wrote there), when, until when, and
what it said before. Search it; add, change, pin or forget any memory, or
everything; forget the habits or the recent conversation. Three switches
hold in every conversation: *Learn about you* (off, it keeps nothing new;
you can also ask it to pause, which it does at once when your words ask
it to stop, and otherwise asks you first; learning again by asking needs
your Allow), *Use what it remembers* (off, it acts as if it knew nothing about
you, and keeps everything) and *Note which applications you open*. What
you change there reaches a conversation that is going on at once. The
list comes in pages (`proto::agent`'s `memories`), each within one message.

## By voice on this computer

With a language model the agent asks itself (one on this computer, or one
of Anthropic's or OpenAI's), the conversation is by voice once the
computer's voice and its listener are here
([Speech](MODELS.md#speech); `model speech fetch`, or Settings). The
agent finds them by itself within seconds of their being fetched, and
goes back to writing when they are removed. What is said near the
computer and what the agent says go to those two models and nowhere
else; with a model on this computer, nothing of a conversation leaves it
at all. Which voice and which listener is not a setting.

| Part | What it does |
|------|--------------|
| `implementation/services/agent/source/spoken.rs` | The conversation by voice: waking, the microphone, whose turn it is, its end |
| `implementation/services/agent/source/ears.rs` | One turn of the user's, heard by the listener |
| `implementation/services/agent/source/turn.rs` | Where a turn of the user's ends |
| `implementation/services/agent/source/mouth.rs` | What the agent says, asked of the voice a sentence at a time |
| `implementation/services/agent/source/sentences.rs` | An answer cut into sentences as it is written, without the marks a model writes |
| `implementation/services/agent/source/chat.rs` | The conversation with the model, as in writing |

* **Waking** (the tray, the shortcut, its name) opens the microphone,
  turns other sound down and has the voice and the listener loaded. Woken
  with nothing asked, the agent greets by the hour ("Good morning."), or
  with "Yes?" if it has greeted within the last hour. The greeting is a
  line of its own, said at once: no model is asked for it.
* **Your turn.** The microphone goes through the
  [echo gate](#echo-cancellation-and-the-echo-gate), and a voice detector
  hears when someone speaks: a fifth of a second of speech begins a turn.
  From then on, with the 0.6 seconds before, the sound goes to the
  listener, which writes the words as they are said. When you pause for
  0.3 seconds, the listener's judge of a turn's end (Smart Turn) is asked
  how likely you have finished. If it is more likely than not, the turn
  ends there. Otherwise the agent waits: you may go on, and the turn ends
  after 1.6 seconds of silence. A judge that does not answer within a
  second is taken to say you have not finished. A turn is a minute long
  at most.
* **Its turn.** The model's answer is said a sentence at a time while
  the rest is still being written, so the first sentence is heard as soon
  as it is whole. The voice is asked for two sentences ahead of the one
  being said. Marks a model writes around words (`**so**`, a list's
  dashes) are not said. The answer is shown as the agent's line when it
  is whole.
* **Talking over it** stops the voice at once and drops the answer on
  its way. The line shown is what was heard of it, marked as cut.
  Functions that already run go on, and the model has what came of them
  with what you said next. Esc in Agentic Mode stops the voice too.
* **What you write** in Agentic Mode during such a conversation is a turn
  like any other, and is answered aloud.
* **The end.** The conversation ends when the model ends it, once its
  goodbye has been said; when nothing was said or done for the time set
  in Settings (40 seconds); or when you send the agent to sleep. The
  conversation with the model is kept for ten minutes more: woken again
  within them, the agent carries on with it, unless the model had ended
  it.
* **Its name.** With "Answer when someone says its name" on, the agent
  listens as described under [Waking by name](#waking-by-name), with the
  listener on this computer in place of Deepgram's recogniser: the voice
  detector, the echo gate, the background of wordless sound and the cap
  of ten minutes an hour are the same, and what is said goes to the
  listener a turn at a time. Here the cap spares the processors, not a
  bill. A call wakes the agent when the speaker has finished; what
  followed the name is your first turn.
* **When speech fails.** If the listener cannot be started or stops, the
  agent says so in writing and ends the conversation. If the voice cannot
  say a sentence, the answer is still shown.

## A service's model

The agent can think with a model of Anthropic's or of OpenAI's, which it
asks itself: the provider `anthropic` or `openai` in its settings
(Deepgram's own `open_ai` is a model Deepgram asks, in a conversation by
voice). As with a model on this computer, the conversation is by voice
where the voice and the listener are on this computer
([By voice on this computer](#by-voice-on-this-computer)), and in writing
otherwise: the agent then answers what is written in Agentic Mode, with
the same tools, approvals and memory, and neither listens nor speaks. The
agent keeps the conversation and gives all of it to the service with each
turn. By voice, only the words go to the service: the sound stays on the
computer.

| Part | What it does |
|------|--------------|
| `implementation/services/agent/source/think.rs` | The two services' protocols: the request for a turn, the answer read event by event, the models a key may use, why a request was refused |
| `implementation/services/agent/source/remote.rs` | A thread that sends a request and hands the answer to the agent's loop as it arrives |
| `implementation/services/agent/source/chat.rs` | The conversation: the turns, the functions called, what is said |
| `implementation/libraries/web` (`http::send`) | The request, over Veda's own HTTP and TLS |

The agent is `no_std` Rust on Veda, so it speaks the services' HTTP
protocols itself and uses none of their libraries.

* **Anthropic**: the Messages API (`POST /v1/messages`, version
  `2026-10-21`), answered as a stream. The instructions and the functions
  are marked to be kept by the service from one turn to the next, so that
  a turn costs little more than what is new in it. What a model thought
  before answering comes back as a block the agent cannot read; the agent
  gives it back unchanged, since the service takes such a block only in
  the conversation it was thought in. So the agent never leaves out
  anything in the middle of its own turn; when it leaves out the oldest
  turns of a long conversation, or its instructions change, it forgets
  those blocks, which is always allowed; and if the service still refuses
  them, it asks once more without them. For the larger models (Claude
  Fable, Opus and Sonnet 5.5) the request lets Anthropic have another of
  its models answer what the first declines (`fallbacks`, in beta).
* **OpenAI**: Chat Completions (`POST /v1/chat/completions`), answered as
  a stream.
* **What a function is given** arrives as the model writes it, unchecked.
  The agent checks it against what the function takes before running it;
  a call that does not fit is not run, and the model is told why.
* **An answer the model declines** is said as such and ends the
  conversation; **one cut short** for its length runs no function.
* **The key** is typed in Settings, kept in the agent's private directory
  (`anthropic-key`, `openai-key`) and shown again by its last characters
  alone. It goes to `api.anthropic.com` or `api.openai.com` and nowhere
  else; a test's stand-in is sent the word `test`. The service says
  whether it takes the key by listing its models, which Settings shows.
* **What is bounded**: a conversation is kept within about 200,000
  characters, an answer within 8 MiB, one event of it within 1 MiB; a
  service that says nothing for two minutes is given up.

A refusal by the service is said in plain words: a key it does not
accept, a model the key may not use, too many requests, no credit left,
or a service that cannot answer just now.

## Settings

| Settings → Agent | Sets | Default |
|------------------|------|---------|
| Deepgram | The API key, checked with Deepgram when saved | |
| Voice | Name (which it answers to), voice (Deepgram's Aura-2, with a spoken preview), speaking rate | Veda, Aura-2 Helena |
| Intelligence | Language model (a model on this computer: [Language models](MODELS.md); a model of Anthropic's or OpenAI's, with your key for it: [A service's model](#a-services-model); both by voice where the computer's voice and listener are here, in writing otherwise; or Deepgram's catalogue with its price tier: Standard costs less per minute than Advanced), speech recognition model | OpenAI's gpt-4.1-mini (Standard), Flux |
| Listening | Answering to its name; how long a quiet conversation lasts | On, 40 seconds |
| Memory | Whether it learns, and a way to Settings → Memory ([Memory](#memory)) | Learning |
| Always allowed | The actions always allowed, to take back | |

The agent can change its own voice and speaking rate, its name and
language model only with your OK, and the key not at all.

## Making an application agent-compatible

Agent support is part of `ui`: an application describes its actions,
reports what it shows and performs actions (three methods of `ui::App`),
and `ui::run` registers it with the agent service (again after the
service restarts) and answers its requests (`proto::agent`'s `agentapp`
protocol) between frames.

```rust
use ui::agent::{self, Action, AppAgentInfo, Risk, Value, arg_path, arg_str, json, show_path};

impl ui::App for Notes {
    fn update(&mut self, ui: &mut ui::Ui) { /* ... */ }

    fn agent_info(&self) -> Option<AppAgentInfo> {
        Some(agent::info(
            "A notes app: one note per file in ~/Notes.",
            vec![
                Action::new("open_note", "Shows a note").param("name", "string", "Its title", true).build(),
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
            "open_note" => { /* the same code as clicking it */ Ok(json!({ "showing": self.title.as_str() })) }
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

The built-in applications follow these conventions
(`implementation/applications/editor/source/agent.rs` is a compact example):

* **Actions**: snake_case verbs, with short imperative descriptions for a
  language model that give units, formats and defaults; `choice` for
  enumerations, `"array"` parameters (`arg_list`) for lists. Offer what
  people ask for, not every menu item.
* **Targets**: an approved action may run minutes later, so name its
  target in the arguments (a file path, a document's name, never "the
  selected one"), look it up again when it runs, refuse if it is gone, and
  match destructive targets exactly.
* **State**: compact JSON of what the window shows; lists capped (about 60
  items, with a total), long text cut with `clip`, no secrets.
* **Invoke**: the same code as the keyboard and mouse, so the window shows
  the result. Return a small JSON object saying what happened, or a
  sentence the agent can say ("there is no folder called Holidays in
  ~/Pictures").
* **Paths**: accept `~/…`, absolute and home-relative paths (`arg_path`);
  show them with `show_path`.
* **Where it runs**: an action that exists to put something in front of
  the user (showing a picture, a page or a folder, playing a song or a
  video, going full screen, starting a game) says so with
  `.foreground()`, and its application comes to the front for it. Every
  other action, by default, may run with the application in the
  background, and needs nothing of it for that: the application draws,
  is configured and answers as ever, unseen. The agent shows it anyway
  when the user asks to see it.

Programs with their own loop (a game such as Interceptor) keep a
`ui::agent::Registration`, call `serve` with their `AgentServer` once per
frame (it never waits), and add `wait_items` to their wait set if they
sleep between events. One that can work in the background calls
`ui::window::start_headless` before it makes its first window; one that
does not runs on the screen whenever the agent starts it, as Interceptor
does.

Any program may register, so the agent bounds what one says about itself
(`agent::tools::sanitize`):

| Limit | Value |
|-------|-------|
| Actions | 64 at most, of 16 parameters at most; names of letters, digits, `_` and `-`, each used once |
| Descriptions | One line of at most 600 characters |
| Running an action | On the application's main thread, 30 seconds at most |
| In the background | Kept three minutes after the agent last used it, once no conversation goes on; then closed, or handed to the user on the taskbar |
| Registrations | One per process (a new one replaces it); more than four a minute are refused for the rest of it |

## Testing

| Tests | What they check | Run by |
|-------|-----------------|--------|
| Host unit tests | The agent's library, and the `audio` library's echo canceller and voice detector | `cargo automation test` |
| `verification/agent/` | The agent in Veda, with the script as its language model, and by voice with stand-ins for the voice and the listener: offline, free, deterministic ([Agentic Mode](AGENTIC.md#testing)'s among them, `agentic.vts`) | `cargo automation test --ui` |
| `verification/ui/models-agent.vts` | The agent with a model on this computer (a stand-in for the engine): in writing, with its tools ([Language models](MODELS.md#testing)) | `cargo automation test --ui` |
| `verification/ui/agent-anthropic.vts`, `agent-openai.vts` | The agent with a service's model (stand-ins for the services): in writing, with its tools, a call that does not fit, an answer declined or cut short, a refusal by the service | `cargo automation test --ui` |
| `verification/ui/agent-voice.vts` | A conversation by voice on this computer (stand-ins for the voice, the listener and the service): nothing by voice before speech is fetched, the greeting, a turn heard and answered aloud, talking over an answer, a speaker waited for, a function called, a typed turn answered aloud, the model ending the conversation, the quiet end | `cargo automation test --ui` |
| `verification/ui/agent-voice-name.vts` | Waking by name with the listener on this computer: talk that is not a call, the name alone, the name with a request | `cargo automation test --ui` |
| `verification/ui/settings-agent-services.vts` | Settings → Agent: a service's key stored and removed, its models listed, one chosen and answering | `cargo automation test --ui` |
| `verification/real/agent-voice.vts` | The agent by voice with the computer's real voice and listener, which bill nobody: called by its name, a question heard and answered aloud, an answer talked over, the quiet end ([Language models](MODELS.md#testing)) | By hand |
| `verification/real/agent-anthropic.vts` | The agent with a real model of Anthropic's, which bills it: three short turns in writing | By hand |

Scripts shorten how long applications in the background are kept with
`agent.keep-background=SECONDS` on the kernel command line
(`verification/agent/background.vts`).

In `verification/agent/` the script plays the language model. The runner
starts the agent with `agent.test=HOST:PORT` on the kernel command line:
it then asks the stand-in for Anthropic on the tests' web server, and
takes from it the turns a script writes to it (`agent-text user "…"`).
The stand-in holds everything the agent asks until the script says what
the model does: call a function (`agent-call`), say something
(`agent-text agent "…"`, `agent-speak`), or end its turn without a word
(`agent-done`). Where the agent is asking nothing, a call first has it
given a notice to ask about, as a timer that comes due gives it one.
`agent-result` and `agent-expect` look at what the agent then sends the
model. The agent's microphone (`testmic`) is driven with `mic-*`
commands. All are listed in `automation/source/script.rs`. Scripts with
`mic-echo` (the machine's output fed back into the microphone) run alone,
after the others.

The stand-ins for Anthropic and OpenAI, `automation/source/thinktest.rs`,
answer on the tests' web server (`agent.anthropic=http://{web}`,
`agent.openai=http://{web}` on the kernel command line; `agent.think=`
names the service and the model). Where no script plays the model, they
answer by rule, from what was written last. They refuse what the services
refuse: turns out of order, a call without what came of it right after, a
thought given back in another conversation than its own.

The stand-ins for the voice and the listener
(`verification/modelstand`, started with `{speech}` on the kernel command
line) speak and hear by rule. The voice makes a tenth of a second of
sound for each letter. The listener reads the tests' own voice
(`verification/testvoice`), which a script says into the microphone with
`mic-say`: sound a voice detector takes for speech, with the text coded
in it, so that the stand-in writes the words as they are said, and takes
the speaker to have finished when what was said ends a sentence.

The real listener hears speech alone, so the real test has the computer's
own voice say the user's sentences first, aloud from the Terminal. QEMU
records the machine's sound output; the script keeps each sentence from
that recording (`sound-keep NAME`) and plays it into the microphone when
its turn comes (`mic-kept NAME`). No recording is kept in the repository
and no service makes the speech.

The real test with a service types the key from `$ANTHROPIC_API_KEY`
into Settings with `type-env`, so it appears in neither scripts nor logs,
and deletes the disk it was stored on:

```bash
export ANTHROPIC_API_KEY=...
cargo automation script verification/real/agent-anthropic.vts
```

## Limitations

* English only: Flux and the name detector's key term are English.
* Speech recognition can mishear. The agent asks when a word seems out of
  place, but a misheard name can wake it, or not.
* You must be louder at the microphone than the echo to talk over the
  agent or music, or to call it over music: with loud speakers right next
  to it, speak up or use headphones.
* By voice on this computer the agent speaks English only, with one
  voice, and on the processors: the first words after waking wait for the
  voice and the listener to load, two seconds each in QEMU.
* The listener has no list of words to expect, so it writes the agent's
  name as it hears it. A name it writes one letter off still wakes the
  agent; another name may not be heard as written.
* A model of OpenAI's is tested with a stand-in alone.
* Through Deepgram the agent needs the Internet and a Deepgram account
  (with a model and speech on this computer, it needs neither). Asleep,
  only the name listener's short recognitions are billed; every
  conversation minute is.
* Talk that reaches a conversation you left going (a television near the
  computer) keeps it going, and with it the screen unlocked: say goodbye,
  or lock the screen, as you leave.
