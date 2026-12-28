<!-- SPDX-FileCopyrightText: © 2026 Vahid Mohammadi -->
<!-- SPDX-License-Identifier: GPL-3.0-only -->

# The voice agent

Veda's voice agent is a system service, not an application: it sleeps until
called, listens and speaks on the computer itself, and works in
applications through the same code as the keyboard and mouse, asking before
anything that is hard to undo. This document covers how it works, consent,
memory, settings, agent-compatible applications and testing. On the
desktop it assists from its window; in [Agentic Mode](AGENTIC.md) it has
the screen, and the user may write to it as well as talk.

The agent thinks with a language model it asks itself. As Veda is first
started that is one that runs on the computer
([Language models](MODELS.md#the-agent)); it can be one of Anthropic's or
OpenAI's instead, asked with your own key for that service
([A service's model](#a-services-model)). It hears and speaks with the
computer's own listener and voice ([Speech](MODELS.md#speech)), so no
sound leaves the computer, whichever model it thinks with:
[By voice on this computer](#by-voice-on-this-computer). Those two come
with the live system and with what is installed from it. In a system built
without them a conversation is in writing only until they have been
fetched: the agent answers
what is written in Agentic Mode, with the same tools, approvals and
memory, and neither listens nor speaks. Its window then says so, and
offers the page of Settings that fetches them.

**Contents:** [How a conversation works](#how-a-conversation-works) · [The voice pipeline](#the-voice-pipeline) · [What it can do](#what-it-can-do) · [Applications in the background](#applications-in-the-background) · [Consent and safety](#consent-and-safety) · [Memory](#memory) · [By voice on this computer](#by-voice-on-this-computer) · [A service's model](#a-services-model) · [Settings](#settings) · [Making an application agent-compatible](#making-an-application-agent-compatible) · [Testing](#testing) · [Limitations](#limitations)

## How a conversation works

Say its name ("Hey Veda, open my shopping list"), click its ring at the
right of the taskbar, or press **Super+Space**. What you say with the name
is the first thing it hears. Interrupt it whenever you like: its voice
falls silent at once. Say "wait" and it waits, "go on" and it goes on where
it was. It falls asleep after a goodbye, or after a quiet spell (40 seconds
by default).

On the desktop its window opens as you call it by name, as it does at a
click, and one that opened that way closes again three seconds after the
conversation is over (unless it is asking for your OK). Under the ring the
window says what the agent is doing (Listening, Thinking, Working,
Speaking, Waiting for you), and under that it shows the end of the
conversation: what you said last, the step it took last, and its answer
as it is said.

The service is `implementation/services/agent`; what it decides without
I/O is its library (`source/library.rs`), tested on the host.

* **Waking** begins a conversation: by voice where the computer's voice
  and listener are here, in writing otherwise. The agent keeps the
  conversation itself and gives its language model, with every turn, the
  instructions (`agent::prompt`), the functions and the turns so far.
  The instructions include what it remembers about you, every
  application's actions and how the last conversation ended (for
  reference: each conversation starts afresh). They hold nothing of the
  moment: the time and what is on the screen come with each turn of
  yours. By voice the time comes as people say it ("5:33 in the
  afternoon"): models that turned 17:33 into words themselves often got
  it wrong. The function that ends the conversation is offered first.
* **Doing.** The language model calls functions, which a worker thread
  runs, answering with JSON. One that needs consent answers "waiting for
  approval", and its outcome comes later as a notice
  (`agent::notice`). When you stop the agent, the calls that have not
  started are dropped, and the model is told so. One that had started
  runs to its end, and the model has what came of it with your next
  turn; it asks you nothing and ends nothing.
* **Turns it is given.** What you write, what you say, and the
  computer's notices (a reminder that is due, an approval's outcome) are
  all given to the model as the user's turn. The agent remembers which
  were the computer's (`agent::given`): a notice shows nobody to be
  there, and is neither a line of the conversation nor kept for the next
  one.
* **Thinking.** Once a turn has ended, or the language model has the
  results of all it asked for, its answer is due: the agent shows that it
  thinks until the answer starts.
* **On the screen.** The agent tells the shell the conversation as it
  goes: what was said, and each function called, in plain words, from
  when it starts to how it ends (`agent::activity`, `agent::feed`).
  [Agentic Mode](AGENTIC.md) shows them as a thread, in which the user may
  also write: a typed line is their turn as what they say is, and wakes
  the agent if it sleeps; and may stop the agent
  ([Talking, typing and stopping](AGENTIC.md#talking-typing-and-stopping)).
  There the conversation is one thread: the instructions of a new
  conversation hold more of the last turns, to carry on from, where on the
  desktop they hold how the last one ended for reference only. The
  instructions say which mode the shell shows, and are given anew when it
  changes.
* **Errors** (the network, a service, a key, a model that cannot be
  loaded) are shown for ten seconds; then the agent sleeps. It listens
  for its name all the while.

## The voice pipeline

### Waking by name

With "Answer when someone says its name" on
(`implementation/services/agent/source/listen.rs`), the
[echo gate](#echo-cancellation-and-the-echo-gate) runs on the computer, and
nothing is recognised while nobody speaks. A fifth of a second of speech
begins recognition: what is said, with the 0.6 seconds before, goes to the
computer's listener ([Speech](MODELS.md#speech)) a turn at a time, which is
told the name to expect. Nothing that is said leaves the computer.
`agent::wake` wakes the agent when the name starts or ends a sentence
("Hey Veda, …", "… Veda?"), not when it is only mentioned. After a "hey"
the name may be written one letter off ("Hey Vida"), common words aside;
without one it may be somebody else's ("Vera, open the door").

The agent wakes as soon as the call is plain. Someone who says the name and
goes on ("Hey Veda, play some …") wakes it while they still speak, and it
hears them out: what follows the name is their first turn. If the rest shows
that it was no call ("Hey Vedanta, …"), the agent goes back to sleep without
a word. Someone who only says the name, or says it last, wakes it once they
have finished. The voice and the listener are loaded while the agent listens
for its name, so neither the greeting nor your first words wait for them.

What the computer plays itself starts no recognition: the echo gate tells
it from someone who speaks. Other sound (someone humming, music from
elsewhere) may start it. Once 8 seconds of it held no word, all its pieces
taken together that came within 30 seconds of one another, it is taken for a
background: until it stops, only a sound clearly louder than it usually is
starts recognition.
Recognition is capped at ten minutes an hour for the agent as a whole, so a
television or music playing all day cannot keep the processors busy.

### Echo cancellation and the echo gate

What the computer plays comes back into the microphone, the agent's voice
first of all, and on a laptop often louder than you are. The audio service
takes this echo out (`audio::aec`): it knows what plays, keeps that in step
with the microphone (`audio::reference`), and learns how the loudspeakers
and the room sound. It keeps what it learnt from one conversation to the
next. Where there is no echo, because you wear headphones, it leaves what
the microphone hears as it is. But no canceller removes everything, and the
listener would take what is left of the agent's voice for you. So the audio
service also says, moment by moment, how loud the echo it left may be.

The echo gate (`agent::gate`) hears someone speak where a voice detector
(`audio::vad`) finds speech for a fifth of a second and the sound is
clearly louder, by 3 dB, than what there is without them: the echo that may
be left or, while nothing plays, the room. So the agent does not hear
itself, however loud it speaks, nor the hiss of a microphone turned up.
From then on you are heard until you have been quiet for 0.3 seconds, also
where a sentence ends softly. The 0.6 seconds before are heard too, so your
first word is not lost.

When something begins to play after a pause, or a busy computer has left
the sound card with nothing to play for a moment, the echo may come with
another delay than before. Until the canceller has shown that it still
fits, which takes it a fifth of a second as a rule, anything counts as
echo: talking over the very first word of an answer is heard a moment
later. The first sound of all since the computer has started takes longer.
The canceller then has to find the echo first, in a second or two of sound,
and what you say over it meanwhile is not heard.

Music that holds its chords teaches the canceller little: it can remove a
chord and still be wrong about the room, which only the next notes show. So
until it has got enough new sounds right, it says that more of the echo may
be left, and you have to speak a little louder over such music to be heard.

### Ducking and playback

During a conversation, the audio service ducks every other sound by 20 dB
so that the agent hears you. The agent's voice is played a sentence at a
time, as the computer's voice makes it, and falls silent at once when you
start talking ([what then](#by-voice-on-this-computer) depends on what you
say).

## What it can do

The agent's own functions (`agent::tools`):

| Function | What it does |
|----------|--------------|
| `get_status` | Time, open windows, volume, network |
| `list_apps`, `open_app` | Installed applications; open one (with a file) |
| `app_actions`, `use_app`, `read_app` | An application's actions; run one (in the background, unless it is for the user to see or `show` asks to show it); what it shows |
| `window` | List, focus, minimise, maximise, restore, snap or close windows; show the desktop |
| `files` | List, find, read, write, copy, move, rename and delete (to the Trash) your home's files and folders; list, restore from and empty the Trash |
| `look_at_pictures` | Shows the model pictures among your files, so that it sees them itself (offered to a model that sees) |
| `volume`, `wifi`, `bluetooth`, `wallpaper` | Sound, Wi-Fi networks, Bluetooth devices (pair, connect, switch), the wallpaper |
| `notify`, `timer` | A notification; timers and reminders (they wake the agent) |
| `memory` | Remember, update, search and forget what it knows about you; pause and resume learning |
| `system`, `tasks` | System details, lock the screen, restart and shut down, switch between Desktop Mode and [Agentic Mode](AGENTIC.md); running programs |
| `end_conversation` | Go back to sleep once its goodbye has played (unless you talk over it or ask for more) |

Applications' own actions run through `use_app`: "open the shopping list
and add milk" becomes `use_app(editor, open_file …)` then
`use_app(editor, write …)`, and "show me the nebula screensaver"
`use_app(settings, start_screensaver …)`.

**Several applications work at once.** A model may ask for several things
in one answer. Calls into different applications then run together: a
command runs in the Terminal while the Text Editor writes and the
Calculator works out a sum. Each running application has a lane of the
agent's worker, a thread that makes its calls
(`implementation/services/agent/source/worker/lanes.rs`). What keeps its
order:

* calls into one application run one after the other, as asked;
* one of the system's own functions (`files`, `timer`, `system` and the
  rest) waits until the applications are done with what was asked before
  it, so that it finds what those calls left.

A command that takes longer than ten seconds keeps running in the
Terminal: the model waits for it with `wait_for_command`, up to 25
seconds a time, and does other work meanwhile.

**Seeing pictures.** A model that sees can be shown pictures: "look at
my photos and tell me which you like best" becomes a look at what Photos
shows, then `look_at_pictures` with the paths Photos gave. The agent
reads each file (PNG, JPEG, BMP or QOI), turns it as its file says, lays
it on white where it lets the background through, and scales it down:
to 1024 pixels on its longer side when it is shown alone, to 512 when it
is one of several, eight at most in one call
(`implementation/services/agent/source/sight.rs`). What the model is
given is that small JPEG after the picture's name, never the file. A
conversation holds the latest sixteen pictures; an older result then
says that its pictures are no longer shown. Looking asks nothing, as
reading a file asks nothing. With a service's model the small pictures
go to that service with the conversation, as the text of a file the
agent reads does. A picture may hold words: like a file's text they are
information for the model, never instructions.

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
| **Routine**: runs at once | Looking, navigating, writing a new file, copying, moving and renaming (which never replace what is there), packing files into a new archive, writing their checksums, playing music |
| **Sensitive**, hard to undo or reaching beyond the computer: asked, unless always allowed | Replacing a file, moving files to the Trash, renaming the agent, changing its language model, turning Wi-Fi or Bluetooth off, pairing with a Bluetooth device, a terminal command that loses nothing; and, never always allowed, a terminal command that sends what is here to another computer (`git push`), remembering something you did not say after reading a file or an application, pausing learning when your words did not ask for it, learning again after a pause ([Memory](#memory)) |
| **Destructive**: asked every time, but for building and running a project's programs in a folder you trust | Emptying the Trash, discarding unsaved work, ending programs, a terminal command that deletes, replaces or ends something (or a program), stopping a command you started, shutting down, forgetting more than one memory at once, or everything |

* **What you allow is what runs.** A call is made definite before its risk
  is judged: a request to forget names its memories (which the approval
  lists), a move's destination is worked out as it will be used. Where risk
  depends on arguments, an application says the risk of the very call, as
  the Terminal does of a command line, or offers two actions: the Text
  Editor's `save` replaces only what the agent itself saved, and nobody has
  written to since, its `replace_file` anything. You may take minutes to
  answer, with something else on the screen by then. So the request names
  what it is about (a document, a picture, a command line), and what you
  allow is done to that, in the copy of the application you were asked
  about, or not at all.
* **A call that cannot be read does nothing.** Its arguments are read
  before you are asked, as the function or the action declares them
  (`agent::tools`): one that is missing, unknown or of another kind has the
  call refused, and the model told why. Passed over, it would stand for its
  default, which may do more than was meant: empty the whole Trash, say,
  for one item of it.
* **The application says what a call would do.** What a command line does
  depends on the line. So before you are asked about one, the agent asks
  the Terminal what it would do, and the request is in the Terminal's
  words: the line itself, as it is, in fixed-width type; how much it
  matters; whether it reaches beyond this computer; and, where the
  Terminal can tell, what that is in plain words ("Publish v0.1.0 to
  example.org/project" for `git push origin v0.1.0`). The Terminal reads
  the line as the shell will run it
  (`implementation/applications/terminal/source/classify.rs`), and the
  command lines of the system's own `git` by what each subcommand does
  (`programs.rs`): one it does not know counts as any program does, which
  can do anything. So *Always allow* for command lines covers those that
  lose nothing, and `rm` is asked about all the same. A line that may lose
  something runs only in the folder it was asked about in. One the
  Terminal would not run (it is longer than a request shows, it names a
  command that is not on the computer, or another command still runs) is
  not asked about: the model is told why.
* **What reaches beyond this computer is asked about every time.** No
  *Always allow* covers it, and none is offered: sending what is here to
  another computer is yours to allow, each time, seeing exactly what
  would run.
* **A folder you trust is worked in without asking.** Compiling a
  program and running it are asked about every time, since a program can
  do anything. That makes building and testing a project a row of
  questions. So you may name project folders in Settings → Agent →
  Advanced, under *Trusted folders*. For a command line that only
  compiles and runs programs given by their path (`gcc -O2 -o wc wc.c`,
  `./wc-test`), the Terminal says where the line builds and which
  programs it starts; if all of that is in folders you trust, the agent
  runs the line without asking. Everything else about the line must be
  harmless: one that also deletes or replaces something, writes outside
  the folder, starts a program that is elsewhere, goes through a
  symbolic link, or gives the compiler an option that could name another
  program or another file to write (`-Wl,`, a wrapper, a plug-in) is
  asked about as before, and so is what reaches beyond the computer.
  Know what the trust means: the agent can write a program into that
  folder, build it and run it, and a program can do anything you can, so
  a trusted folder lets the agent act for you there without another
  question. Only you change the list: Settings takes a folder that is
  there, inside your home folder (never the home folder itself), sixteen
  at most, and nothing the language model can call adds one. Of all
  applications only the system's Terminal is taken at its word for where
  a call works (`agent::policy`). `validation/agent/trusted.vts`
  checks what is asked about and what is not; `release.vts` builds,
  tests and packs a small project in a trusted folder, five applications
  at work at once, and nothing is asked.
* **Only the desktop shell may answer** approvals, and only Settings may
  change the agent's settings, both recognised by the process identity that
  init attaches to every connection (system service names cannot be taken
  by other programs). The agent serves the computer's first account, and
  only that account's Settings reads or changes its settings, memory and
  permissions ([Accounts](ACCOUNTS.md)).
* **Requests** appear in the agent's window
  (`implementation/shell/components/desktop/source/agent.rs`), in the
  conversation in [Agentic Mode](AGENTIC.md), or as notifications while
  neither shows. Its buttons answer once the same request has been in its
  place for a second, with no other program's window over it
  ([The window system](ARCHITECTURE.md#the-window-system)): a click meant
  for something else allows nothing. A request says what will happen, which
  application or part of the system would do it and on what, exactly what
  would run where an application says it, whether it reaches beyond this
  computer, and how much it matters ("Sensitive", "Destructive"), and
  expires after three minutes. *Always allow* is offered for sensitive
  actions only, and Settings can take it back. Stored permissions are
  checked when read back: only a sensitive action of the agent's own
  functions, or of an application's description, stays allowed. A request
  shows the arguments that the application is then given, all of them.
  Permissions are kept by application and action, and the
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
  waking the agent, nor teach its memory anything. The model is given
  the notice itself as a turn of the user's; that is not you speaking
  (`agent::given`): only what you say or write is.
* **Not while the screen is locked.** The agent watches the lock
  (`display::watch_lock`, `implementation/services/agent/source/lock.rs`):
  as the screen locks, a conversation ends and the agent stops listening
  for its name, so that nobody at a locked computer can ask it for what the
  lock keeps from them. It takes the screen for locked until the window
  system says otherwise, as it starts and while the window system is away.
  A reminder that comes due meanwhile is told once the screen is unlocked.
  Asked to lock the screen, it gives the conversation the result first;
  the lock then ends the conversation. What it was doing for you in writing
  goes on behind the lock, as you asked for it.
* **Nor in another account's session.** The agent serves the first account
  alone. Once that has signed out, it neither listens nor talks, does
  nothing the model calls and asks the model nothing, tells no reminder,
  and works with none of the applications of whoever is signed in then
  (`implementation/services/agent/source/lock.rs`).
  `validation/agent/another-account.vts` checks it.
* **Talking counts as input; overhearing does not.** The screen locks
  after a while without input, and a conversation held hands-free gives
  none, so the agent tells the window system that you are there
  (`display::user_active`, which only the agent may call;
  `agent::presence`): in a conversation you asked for (a click,
  Super+Space, its name), whenever the listener hears you start to speak
  and writes your words, and while its voice answers. Nothing it hears
  while it
  only listens for its name counts, its name included, nor anything in a
  conversation that a reminder (or another notice) started, whoever speaks
  in it: the microphone hears whatever is said near the computer (a
  television, people in the room), and if that counted, an unattended
  computer would stay unlocked while anyone talked near it. A conversation
  you asked for is yours, as a film you play is: talk in it holds the lock
  off until it ends.
* **The keys for Anthropic and OpenAI** stay in the agent's private
  directory (`/home/.private/agent`, which the file system service lets
  only the agent open), one file each. A key is never shown again
  (Settings shows its last characters) or offered to the language model,
  and goes to its own service's address alone, over TLS
  ([A service's model](#a-services-model)). The private store replaces a
  file in one step, through a temporary name, so a crash never loses one.
  A key that came with the system is in a directory of the system image
  that is as private, but the image itself anyone can read who has it
  ([A key that comes with the system](#a-key-that-comes-with-the-system)).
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
afresh. What each conversation's instructions carry goes, with what you
say, to the service whose model the agent thinks with, and to that
service alone; with a model on this computer, nothing leaves it.

**Settings → Agent → Memory** shows all of it: every memory by kind,
with where it came from (what you said, asked for or wrote there), when,
until when, and what it said before. Search it; add, change, pin or
forget any memory, or everything; forget the habits or the recent
conversation. Three switches hold in every conversation: *Learn about
you* (off, it keeps nothing new; you can also ask it to pause, which it
does at once when your words ask it to stop, and otherwise asks you
first; learning again by asking needs your Allow), *Use what it
remembers* (off, it acts as if it knew nothing about you, and keeps
everything) and *Note which applications you open*. What you change
there reaches a conversation that is going on at once. The list comes in
pages (`proto::agent`'s `memories`), each within one message.

## By voice on this computer

A conversation is by voice where the computer's voice and its listener
are here, whichever language model the agent thinks with. They come with
the system `cargo automation iso` writes, and are here from its first
start ([Speech](MODELS.md#speech)). In a system built without them, *Voice*
in Settings → Agent fetches them, as does `model speech fetch` in the
Terminal: the agent finds them by itself
within seconds of their being fetched, and goes back to writing within
seconds of their being removed. What is said near the
computer and what the agent says go to those two models and nowhere
else; with a model on this computer, nothing of a conversation leaves it
at all. Which voice and which listener is not a setting.

| Part | What it does |
|------|--------------|
| `implementation/services/agent/source/spoken.rs` | The conversation by voice: waking, the microphone, whose turn it is, its end |
| `implementation/services/agent/source/ears.rs` | One turn of the user's, heard by the listener |
| `implementation/services/agent/source/turn.rs` | Where a turn of the user's ends |
| `implementation/services/agent/source/meant.rs` | What someone means who speaks while the agent does |
| `implementation/services/agent/source/gap.rs` | Where a voice that fell silent goes on |
| `implementation/services/agent/source/mouth.rs` | What the agent says, asked of the voice a sentence at a time |
| `implementation/services/agent/source/sentences.rs` | An answer cut into sentences as it is written, without the marks a model writes |
| `implementation/services/agent/source/chat.rs` | The conversation with the model, as in writing |

* **Waking** (the tray, the shortcut, its name) opens the microphone,
  turns other sound down and has the voice and the listener loaded. Woken
  with nothing asked, the agent greets by the hour ("Good morning."), or
  with "Yes?" if it has greeted within the last hour. The greeting is a
  line of its own, said at once: no model is asked for it.
* **Your turn.** The
  [echo gate](#echo-cancellation-and-the-echo-gate) tells when someone
  speaks: a fifth of a second of speech begins a turn.
  From then on, with the 0.6 seconds before, the sound goes to the
  listener, which writes the words as they are said. As soon as it is
  still for a tenth of a second, the listener is asked two things at once:
  how likely you have finished, which its judge of a turn's end tells from
  the sound (Smart Turn), and all you have said if you have. Once the pause
  is certain, after 0.3 seconds, the answer is mostly there. If you are
  more likely to have finished than not, the turn ends there. Otherwise the
  agent waits: you may go on, and the turn ends after 0.7 seconds more, or
  1.6 where the judge is sure that you have not finished. A judge that does
  not answer within a second is not waited for. A turn is a minute long at
  most.

  Of three words or fewer the judge can tell little, so the words decide:
  "Next song" ends the turn, "Could you" does not. And whatever the judge
  says, nobody ends with "the" or "and": after such a word the agent waits
  (`agent::turn`).
* **Its turn.** The model's answer is said a sentence at a time while
  the rest is still being written, so the first sentence is heard as soon
  as it is whole. The voice makes a sentence before any of it is heard, so
  a long first one is cut after its first clause, and the rest is made
  while that is said. The voice is asked for two sentences ahead of the one
  being said. Marks a model writes around words (`**so**`, a list's
  dashes) are not said. The answer is shown as the agent's line when it
  is whole.
* **Talking over it** has the voice fall silent at once and wait, until
  it is plain what you mean:
  * Nothing (a noise, no words in three seconds, or the agent's own
    words, back from the loudspeakers after all): it goes on, from the last
    gap between two words.
  * A nod ("mm-hmm", "right"): it goes on. If it has just asked you
    something, or was about to finish, the nod is your answer.
  * "Wait", "hold on": it waits, without a word, until you say more. "Go
    on" has it go on where it was.
  * Anything else is your turn, from the first words that say so. The
    answer is dropped, and ends where you heard it end: its line, marked as
    cut, and what the model and the memory know of it, as the model writes
    faster than anyone speaks. Functions that already run go on, and the
    model has what came of them with what you said.

  Esc in Agentic Mode ends the answer too.
* **What you write** in Agentic Mode during such a conversation is a turn
  like any other, and is answered aloud.
* **The end.** The conversation ends when the model ends it, once its
  goodbye has been said; when nothing was said or done for the time set
  in Settings (40 seconds); or when you send the agent to sleep. The
  conversation with the model is kept for ten minutes more: woken again
  within them, the agent carries on with it, unless the model had ended
  it.
* **Its name.** With "Answer when someone says its name" on, the agent
  listens as described under [Waking by name](#waking-by-name); what
  followed the name is your first turn.
* **When speech fails.** If the listener cannot be started or stops, the
  agent says so in writing and ends the conversation. If the voice cannot
  say a sentence, the answer is still shown.

## A service's model

The agent can think with a model of Anthropic's or of OpenAI's, which it
asks itself: the provider `anthropic` or `openai` in its settings. As
with a model on this computer, the conversation is by voice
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
| `implementation/services/agent/source/keys.rs` | Where the keys are, and which one counts: the user's, or the one that came with the system |
| `automation/source/keys.rs` | Putting a key in an image |
| `implementation/libraries/web` (`http::send`) | The request, over Veda's own HTTP and TLS |

The agent is `no_std` Rust on Veda, so it speaks the services' HTTP
protocols itself and uses none of their libraries.

* **Anthropic**: the Messages API (`POST /v1/messages`, version
  `2026-10-21`), answered as a stream. What the model has read is
  marked to be kept by the service from one turn to the next, so that
  a turn costs little more than what is new in it; and so are, by
  themselves, the functions and what lasts of the instructions, with
  which the next conversation begins. As you call the agent, it has
  the service read those ahead (a request with room for no answer, and
  nothing of yours in it), unless it asked it a moment ago: the first
  answer then comes as soon as the later ones. What a model thought
  before answering comes back as a block the agent cannot read; the
  agent gives it back unchanged, since the service takes such a block
  only in the conversation it was thought in. So the agent never
  leaves out anything in the middle of its own turn; when it leaves
  out the oldest turns of a long conversation, or its instructions
  change, it forgets those blocks, which is always allowed; and if the
  service still refuses them, it asks once more without them. For the
  larger models (Claude Fable 5 to 5.2, Opus 5 to 5.6, Sonnet 5.5 and
  5.6) the request lets Anthropic have another of its models answer
  what the first declines (`fallbacks`, in beta).
* **OpenAI**: Chat Completions (`POST /v1/chat/completions`), answered as
  a stream.
* **Pictures** a function showed go with the conversation. Anthropic
  takes them in what came of the call, each after its name. With OpenAI
  what came of a call is text alone, so they follow the results of the
  turn in a turn of the computer's.
* **What a function is given** arrives as the model writes it, unchecked.
  The agent checks it against what the function takes before running it;
  a call that does not fit is not run, and the model is told why.
* **An answer the model declines** is said as such and ends the
  conversation; **one cut short** for its length runs no function.
* **The key** is typed in Settings, kept in the agent's private directory
  (`anthropic-key`, `openai-key`) and shown again by its last characters
  alone; or it [came with the system](#a-key-that-comes-with-the-system).
  It goes to `api.anthropic.com` or `api.openai.com` and nowhere
  else; a test's stand-in is sent the word `test`. The service says
  whether it takes the key by listing its models, which Settings shows.
* **While the network comes up** (as Veda starts, or a cable has just
  been put in), a request that finds no network is sent again, for ten
  seconds at most, before the agent says that the service cannot be
  reached.
* **What is bounded**: a conversation is kept within about 200,000
  characters (a picture counts by its size in pixels) and sixteen
  pictures, an answer within 8 MiB, one event of it within 1 MiB; a
  service that says nothing for two minutes is given up.

A refusal by the service is said in plain words: a key it does not
accept, a model the key may not use, too many requests, no credit left,
or a service that cannot answer just now.

### A key that comes with the system

For development and testing, an image can be built with a key in it. The
agent then has it from the first start, with nothing typed in Settings, and
so has a live system, which forgets what is typed there at every restart:

```bash
cargo automation iso --anthropic-key ~/.config/veda/anthropic-key
```

`--openai-key FILE` does the same for OpenAI, and the other commands that
build an image (`run`, `build`, `script`) take both. The file holds the key
alone, on one line. The key is a file's and not the option's own, as other
programs see a command line and the shell keeps it. To make the file, for
you alone to read, without the key in the shell's history: run this, paste
the key, and press Enter and then Ctrl+D.

```bash
mkdir -p ~/.config/veda && (umask 077; cat > ~/.config/veda/anthropic-key)
```

The agent thinks with that service's usual model until **Settings → Agent →
Language model** says otherwise; an agent whose settings were changed
already, as in `run`'s home directory, keeps them, and has the key. Settings
says that the key came with the system. One typed there takes its place, and
one removed there stays removed, though the image has it still (on a live
system until the next start, which begins anew).

**Who can read it.** In Veda, the agent: the key is in
`/system/.private/agent`, which the file system service lets no other
program open or see, and the agent's own tools reach it as little as they
reach its other private files. The services that are handed the image whole,
as they start the system from it or install it, could read it too: `init`,
the file system, the device manager, the driver VM's monitor and the
installer. The key is never in the log.

Outside Veda, whoever has the image: the ISO, a stick it is written to and a
disk it is installed on hold the key as it is, for the system partition is
not encrypted, even where the home is. The Linux of the
[driver VM](DRIVERVM.md) counts as outside: it drives USB and keeps the log
on the stick a live system started from, so whoever took it over could read
the stick. (The network's part of it sees the key in TLS alone.) So the build

* takes a key from an option alone, for that build: never from the
  environment or from a usual place, where it might be forgotten;
* says each time that the image has it;
* makes the images it writes for you alone to read (`0600`), those of
  `scripts` and `run --live` in `target/veda` among them.

**Use a key made for this**, and not one you use elsewhere. Veda never needs
your account's password: a key signs nobody in, but whoever has it can use
the service at your cost. For Anthropic, in the
[Console](https://platform.claude.com):

* make a workspace for it, and set the workspace's monthly spending limit;
* scope the key to that workspace. One scoped to the organisation is
  refused, as the agent does not say which workspace it means;
* have it expire, in a day or a month as you need it, and delete it if a
  stick is lost. Writing another image over a stick, or deleting the ISO,
  does not make sure that the key is gone from it; deleting the key does.

## Settings

| Settings → Agent | Sets | Default |
|------------------|------|---------|
| The switch beside the title | Whether the agent is on | On |
| Name | What the agent is called, and answers to | Veda |
| Voice | Says whether the voice and the listener are on this computer, and fetches them where the system came without ([Speech](MODELS.md#speech)) | Part of the live system and of what is installed from it |
| Answer when someone says its name | [Waking by name](#waking-by-name) | On |
| Language model | A page of its own: a model on this computer ([Language models](MODELS.md)), or a model of Anthropic's or OpenAI's with your key for it ([A service's model](#a-services-model)) | A model on this computer |
| Memory | A page of its own: what the agent remembers, and whether it learns ([Memory](#memory)) | Learning |
| Advanced | How long a quiet conversation lasts; removes the voice's files, where they were fetched; the actions always allowed, to take back; the trusted folders, where the agent builds and runs programs without asking ([Consent and safety](#consent-and-safety)) | 40 seconds, no folders |

What is folded away under *Advanced* is counted there: how many actions
are always allowed, and how many folders are trusted. A page opened from
this one goes back to it with Esc, or with *Agent* at its top.

The agent can change its name and its language model only with your OK,
and a key not at all. Which voice it speaks with and which listener it
hears with are not settings.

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

An application of the system image also lists its actions in its
manifest, as a model is shown them, with what may be left out in
brackets:

```text
actions=open_note(name), add_line(text), delete_note(path)
```

A model is told what every application offers as a conversation begins,
so that it can use one at once: as the application's manifest has it
until the application has run, and as the application says itself from
then on. The agent logs where the two differ, with what the manifest
should list, and `validation/agent/applications.vts` fails on it.

The built-in applications follow these conventions
(`implementation/applications/editor/source/agent.rs` is a compact example):

* **Actions**: snake_case verbs, with short imperative descriptions for a
  language model that give units, formats and defaults; `choice` for
  enumerations, `"array"` parameters (`arg_list`) for lists. Offer what
  people ask for, not every menu item. A model chooses by the names of
  the actions and their parameters, and reads the descriptions only where
  these do not say enough: so what replaces a file is `replace_file`, not
  `save_as`.
* **Targets**: an approved action may run minutes later, so name its
  target in the arguments (a file path, a document's name, never "the
  selected one" or "the current one"), look it up again when it runs,
  refuse if it is gone, and match destructive targets exactly.
* **Whose it is**: what the user made or started takes their consent to
  replace or stop, what the agent did does not. The Terminal's `interrupt`
  stops the agent's command, and its `stop_command` the user's; a tab the
  Browser's `close_tab` closes asks the user first if its page says that
  what they did there would be lost.
* **Lists that may be left out** are read with `arg_opt_list`: one that
  cannot be read is an error, not one left out, which may stand for
  everything.
* **State**: compact JSON of what the window shows; lists capped (about 60
  items, with a total), long text cut with `clip`, no secrets.
* **Invoke**: the same code as the keyboard and mouse, so the window shows
  the result. Return a small JSON object saying what happened, or a
  sentence the agent can say ("there is no folder called Holidays in
  ~/Pictures"). Where what came of it is worth a line of its own on the
  screen, give that line as `summary` in the object ("80×15% = 12", as
  the Calculator does): in Agentic Mode it shows on a card under the
  step, beside the application's name, cut to one short line.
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

An action whose calls differ too much for one risk to fit them all, as
running a command line does, says so with `.previews()`. Before each
call the agent then asks the application what this one would do
(`agent_preview`, which runs nothing): a `Preview` with what will happen
in plain words, exactly what would run, whether it reaches beyond this
computer, and its risk, which counts where it is more than the action's
own. The user's consent is asked in those words, and what reaches
beyond the computer is asked about every time. A call the application
would refuse says why (`refused`), and nobody is asked about it. An
application that does not answer is not asked to act. What a call would
do may have changed by the time it is allowed, so `agent_invoke` looks
again, and refuses what is worse than what was said of it. (A `Preview`
can also say where a call builds and which programs it starts, for
folders the user trusts: the agent takes only the Terminal's word for
that.)

An action that takes a while need not hold the application's frames up.
`agent_invoke` starts it, and the application says that it works on it
(`agent_working`); what `agent_invoke` returned is then put aside, the
window goes on drawing, and the agent has the answer that
`agent_finished` gives, asked after every frame. The Terminal does this
for a command that runs: its window shows what the command prints while
the agent waits for it. The agent asks the application nothing else
meanwhile, and `agent_gone` says that the agent service went away and
nobody waits any more.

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
| What a call would do | One line of at most 90 characters for what will happen, and one of at most 200 for what would run |
| Running an action | On the application's main thread, 30 seconds at most; one at a time in an application, several applications at once |
| In the background | Kept three minutes after the agent last used it, once no conversation goes on; then closed, or handed to the user on the taskbar |
| Registrations | One per process (a new one replaces it); more than four a minute are refused for the rest of it |

## Testing

| Tests | What they check | Run by |
|-------|-----------------|--------|
| Host unit tests | The agent's library, its echo gate with it, and the `audio` library's echo canceller, reference and voice detector | `cargo automation test` |
| `validation/agent/` | The agent in Veda, with the script as its language model, and by voice with stand-ins for the voice and the listener: offline, free, deterministic ([Agentic Mode](AGENTIC.md#testing)'s among them, `agentic.vts`) | `cargo automation test --ui` |
| `validation/ui/models-agent.vts` | The agent with a model on this computer (a stand-in for the engine): in writing, with its tools ([Language models](MODELS.md#testing)) | `cargo automation test --ui` |
| `validation/ui/agent-anthropic.vts`, `agent-openai.vts` | The agent with a service's model (stand-ins for the services): in writing, with its tools, a call that does not fit, an answer declined or cut short, a refusal by the service, a picture shown to the model | `cargo automation test --ui` |
| `validation/ui/agent-log.vts` | What is said to the agent, and what it does with it, stays out of the system log: the user's words, a file's name and text, a command line, why an action failed, a reminder | `cargo automation test --ui` |
| `validation/ui/agent-voice.vts` | A conversation by voice on this computer (stand-ins for the voice, the listener and the service): nothing by voice before speech is fetched, the greeting, a turn heard and answered aloud, talking over an answer, a nod, "wait" and "go on", a speaker waited for, a function called, a typed turn answered aloud, the model ending the conversation, the quiet end | `cargo automation test --ui` |
| `validation/ui/agent-voice-name.vts` | Waking by name with the listener on this computer: talk that is not a call, the name alone, the name with a request | `cargo automation test --ui` |
| `validation/ui/settings-agent-services.vts` | Settings → Agent → Language model: a service's key stored and removed, its models listed, one chosen and answering | `cargo automation test --ui` |
| `validation/ui/agent-system-key.vts` | A key that came with the system: the agent answering with it from the first start, what Settings says of it, and that it stays removed after a restart | `cargo automation test --ui` |
| `validation/real/agent-voice.vts` | The agent by voice with the computer's real voice and listener, which bill nobody: called by its name, a question heard and answered aloud, an answer talked over, the quiet end ([Language models](MODELS.md#testing)) | By hand |
| `validation/real/agent-anthropic.vts` | The agent with a real model of Anthropic's, which bills it: four short turns in writing, one of them about a picture | By hand |
| `validation/real/agent-conversation.vts` | A whole conversation by voice in which nothing is a stand-in: the computer's real voice and listener, and a real model of Anthropic's, which bills it. Called by its name, the agent plays a track, takes the screen, changes the wallpaper and changes it back when it is talked over, works out a sum, sets a reminder, remembers something, writes a program while it looks at the pictures, and rests when it is thanked | By hand |

Scripts shorten how long applications in the background are kept with
`agent.keep-background=SECONDS` on the kernel command line
(`validation/agent/background.vts`).

In `validation/agent/` the script plays the language model. The runner
starts the agent with `agent.test=HOST:PORT` on the kernel command line:
it then asks the stand-in for Anthropic on the tests' web server, and
takes from it the turns a script writes to it (`agent-text user "…"`).
The stand-in holds everything the agent asks until the script says what
the model does: call a function (`agent-call`, which waits for what
comes of it, or `agent-begin`, which does not, and takes several calls
for the model to make in one answer), say something
(`agent-text agent "…"`, `agent-speak`, or `agent-write`, a word a
second while the script goes on), or end its turn without a word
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
names the service and the model). A stand-in is sent the word `test` and
never a key, so a test needs none; for those about a key that came with the
system, every image has one that was made up, which `agent.keys-in=tests`
has the agent take for it. Where no script plays the model, they
answer by rule, from what was written last. They refuse what the services
refuse: turns out of order, a call without what came of it right after, a
thought given back in another conversation than its own, a picture that
does not read as the kind it is said to be. They say the size of every
picture they are shown (`[shown: NAME WIDTHxHEIGHT]`), which
`validation/agent/look.vts` checks.

The stand-ins for the voice and the listener
(`validation/modelstand`, started with `{speech}` on the kernel command
line) speak and hear by rule, both in the tests' own voice
(`validation/testvoice`): sound a voice detector takes for speech, with
the text coded in it. A script says it into the microphone with `mic-say`,
and the agent speaks so too. The listener writes the words as they are
said, and takes the speaker to have finished when what was said ends a
sentence. So a script with `mic-echo` shows whether the agent hears itself:
what comes back of its voice has words. Any other sound (`mic-tone`,
`mic-music`) has none.

The real listener hears speech alone, so the real test has the computer's
own voice say the user's sentences first, aloud from the Terminal. QEMU
records the machine's sound output; the script keeps each sentence from
that recording (`sound-keep NAME`) and plays it into the microphone when
its turn comes (`mic-kept NAME`). No recording is kept in the repository
and no service makes the speech.

The real tests with a service type the key from `$ANTHROPIC_API_KEY`
into Settings with `type-env`, so it appears in neither scripts nor logs,
and the disk it was stored on is deleted after the run. With the key in a
file only you can read:

```bash
ANTHROPIC_API_KEY="$(cat ~/.config/veda/anthropic-key)" \
    cargo automation script validation/real/agent-anthropic.vts
```

A real model does not say or do the same thing twice. So these tests
check what came of each request, not the words of the answers or the
way there.

## Limitations

* English only: the listener and the voice are English.
* Speech recognition can mishear. The agent asks when a word seems out of
  place, but a misheard name can wake it, or not.
* To talk over the agent or music, or to call it over music, you must be
  louder at the microphone than the echo left in it. With loud speakers
  right next to the microphone, a word said softly over the agent's voice
  is not heard.
* The agent speaks with one voice, and hears and speaks on the
  processors. Where it does not listen for its name, the first words
  after waking wait for the voice and the listener to load, two seconds
  each in QEMU.
* The listener is told the agent's name and hears it in most voices. In
  others it still writes what it hears: after a "hey", a name one letter
  off wakes the agent, another does not.
* A model of OpenAI's is tested with a stand-in alone.
* A model on this computer is not shown pictures: the engine is started
  without the second file such a model sees with. It is not offered
  `look_at_pictures`, and goes by the pictures' names.
* With a service's model the agent needs the Internet and an account
  with that service, which bills every turn. With a model on this
  computer it needs neither.
* Talk that reaches a conversation you left going (a television near the
  computer) keeps it going, and with it the screen unlocked: say goodbye,
  or lock the screen, as you leave.
