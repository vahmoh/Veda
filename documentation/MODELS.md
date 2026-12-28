<!-- SPDX-FileCopyrightText: © 2026 Vahid Mohammadi -->
<!-- SPDX-License-Identifier: GPL-3.0-only -->

# Language models on this computer

How Veda runs language models itself: which models it offers, how it tells which suit a
computer, how a model gets onto the computer and is kept, the engine it
runs in (on the processors, and on NVIDIA's cards), how the agent thinks
with one, the computer's own voice and its listener, who may do what,
what is not there yet, and the tests.

**Contents:** [Where it stands](#where-it-stands) · [Components](#components) · [For a person](#for-a-person) · [The parts](#the-parts) · [The catalogue](#the-catalogue) · [What suits a computer](#what-suits-a-computer) · [Keeping models](#keeping-models) · [The engine](#the-engine) · [On a graphics card](#on-a-graphics-card) · [The agent](#the-agent) · [Speech](#speech) · [Who may do what](#who-may-do-what) · [What is trusted](#what-is-trusted) · [Limits](#limits) · [Testing](#testing)

## Where it stands

A model is fetched, checked, kept on a disk of its own, run on the
processors and talked with, from the Terminal, from Settings and by the
agent: all of that runs and is tested in QEMU, with a real model
(Qwen3.5 0.8B) and with a stand-in for the engine.

On a graphics card it has run, by hand, on one card: the build machine's
RTX 3060 (a laptop's, 6 GiB), given to QEMU and by Veda to its GPU VM
([NVIDIA](NVIDIA.md#on-a-card)). There NVIDIA's driver started the card,
the engine loaded Qwen3.5 4B onto it (3.4 GiB of the card's memory) and
answered at 51 to 56 tokens a second, where the same engine on the same
card under Linux writes 62. What NVIDIA's driver compiles for the card
the first time is kept ([On a graphics card](#on-a-graphics-card)): the
first load on that computer took 105 to 116 seconds and the first answer
40 more, a later load 39 to 44 seconds, nearly all of it reading the
model into the GPU VM ([Limits](#limits)), and its first answer came at
once. No test repeats this: a test machine has no card. What the tests
repeat is everything around the card: the engine for NVIDIA's cards runs
in the GPU VM beside people's programs with NVIDIA's CUDA libraries
beside it (fetched from NVIDIA and unpacked by Veda), and answers there
on the GPU VM's processors (`verification/real/models-gpu-vm.vts`).

With a model on this computer the agent holds the conversation itself:
it answers what is typed in Agentic Mode, with its tools. With the
computer's own voice and listener, which the live system and what is
installed from it come with, it listens and speaks
too, and nothing of the conversation leaves the computer. By voice it
has run in QEMU with Kokoro and Nemotron themselves and a stand-in for
the language model (`verification/real/agent-voice.vts`): called by its
name, the agent woke four seconds after the first sound, two of them
spent loading the listener; a question was written as it was asked, and
taken as finished half a second after its last word. It has also held a
whole conversation with a service's real language model beside the real
voice and listener (`verification/real/agent-conversation.vts`). With a
language model on this computer beside them it has not been run
([Limits](#limits)).

The computer has a voice and a listener of its own ([Speech](#speech)):
Kokoro speaks and Nemotron hears, both on the processors, from files
that come with the system, or are fetched and
kept as models are. From the Terminal a sentence is said, aloud or into
a file, and a recording is heard word by word as it comes; that runs and
is tested in QEMU with the real models and with stand-ins.

Two models have been fetched and run with the agent, both on the
processors in QEMU:

* **Qwen3.5 4B** acts. With the agent's whole instructions and its
  functions it opened the Calculator, worked out a sum in it, read the
  time from the computer and played music, each with a call that did it
  and a sentence about what came of it. Opening the Calculator and
  playing music are what `verification/real/models-agent-tools.vts`
  checks; the rest was tried by hand. On four of QEMU's processors it
  loads in 9 to 12 seconds and writes 8 tokens a second: where one call
  does it, what is asked for is done 6 to 13 seconds after it is
  written, and the sentence about it follows 2 to 5 seconds later. A
  call that guesses wrongly costs about ten seconds more.
* **Qwen3.5 0.8B** turned out too small for the functions: given them, it
  called them without end and without sense until the agent stopped it.
  So it is not given them, and only converses, at 48 tokens a second.

The other six models of the catalogue (Qwen3.5 2B and 9B, and the larger
families) have not been fetched or run with Veda: that they act is the
catalogue's judgement from the 4B's showing, not a measurement.

## Components

| Path | What it is |
|------|------------|
| `implementation/libraries/proto/source/models.rs` | The protocol of the models service |
| `implementation/services/models/` | The models service: the catalogue, what suits the computer, fetching, the model disk, the engine, NVIDIA's CUDA libraries, the voice and the listener |
| `implementation/ports/llama.cpp/` | The engine: llama.cpp's server, with Veda's patch, built for Veda and for the GPU VM; the voice runs in it too |
| `implementation/ports/transcribe.cpp/` | The listener: transcribe.cpp, with Veda's patch, built for Veda by the engine's build |
| `implementation/applications/model/` | `model`, the Terminal's command |
| `implementation/applications/settings/source/models.rs` | Settings → Agent → Language model, and the voice on Settings → Agent |
| `implementation/services/agent/source/{local,chat}.rs` | The agent's conversation with a model on this computer |
| `implementation/services/compute/`, `implementation/guests/linux/compute/` | The GPU VM, where the engine for a card runs ([NVIDIA](NVIDIA.md)) |
| `automation/source/models.rs`, `speech.rs`, `modeltest.rs` | Building the engines; putting the models of speech in an image; the tests' stand-ins for a model and for the models of speech |
| `verification/modelstand/` | A stand-in for the engine, the voice and the listener, for the tests that need no model's arithmetic |

## For a person

**Settings → Agent → Language model** shows the model Veda suggests for
this computer and those that are here. *Other models* unfolds the rest:
those that run on this computer, and the names of those too large for
it. "Fetch" fetches a model, "Use" has the agent think with it, and the
bin removes it (after asking). Below them are the services whose models
the agent can think with instead ([a service's
model](AGENT.md#a-services-model)). On a computer with a graphics card
of NVIDIA's that models do not run on yet, the page says what is
missing, and offers NVIDIA's CUDA libraries, which it fetches from
NVIDIA once you have said that you have read NVIDIA's licence and agree
to it. *Advanced* has what the computer has to run models with, and what
each model is and needs. The voice and the listener are on the page
before it, **Settings → Agent**: *Voice* says what they are and under
which licences, and that they came with the system. Where they did not,
it fetches them, and *Voice files*, under *Advanced* there,
removes them. `documentation/models.vts` takes the README's picture of
Settings on this page, with Qwen3.5 4B fetched and thought with by the
agent.

Once the agent thinks with a model on this computer, say "Hey Veda" and
talk with it, or open Agentic Mode (Super+A), where you may write to it as
well. It does what its tools do (opens applications, changes settings,
plays music), asks before what needs asking, and stops on Esc. Nothing you
say or write leaves the computer.

Its voice and its listener came with the system if it was started from
`cargo automation iso`'s live system, or installed from it. A system built
without them (`--no-speech`, or `cargo automation run` and `build` as they
are) can fetch them: *Voice* in Settings → Agent, or `model speech fetch`;
964 MiB. Until they are here the agent answers in writing what is written
to it, and its window and its workspace say what is missing, and where to
fetch it.

The Terminal has the same with `model`:

```
model status                    this computer, the engine, and the model Veda suggests
model list                      the models Veda offers, and how each stands here
model fetch [MODEL]             fetch a model (the suggested one, if none is named)
model stop                      stop the fetch under way; what has arrived is kept
model remove MODEL              remove a model's file
model ask [-m MODEL] WORDS...   ask a model one thing
model chat [MODEL]              talk with a model; an empty line or Ctrl-D ends it
model load [MODEL]              load a model now, so that its first answer comes at once
model unload                    stop the engine: its memory is the computer's again
model cuda [--agree]            fetch NVIDIA's CUDA libraries
model cuda remove               remove them
model speech                    the voice and the listener, and how they stand here
model speech fetch              fetch them, where the system came without
model speech remove             remove the files that were fetched
model speech load               start them now, so that the first word comes at once
model say [-o FILE] WORDS...    say something in Veda's voice: aloud, or into a WAV file
model hear FILE                 what the listener hears in a recording, as it hears it
```

## The parts

```
 Settings, model, the agent
          │  proto::models
          ▼
   the models service ──── the catalogue, what suits the computer
      │        │
      │        ├── the fetcher ── HTTPS ──▶ where a model is published
      │        │        └────────────────▶ the model disk (or memory)
      │        │
      │        ├── the engine, one model at a time
      │        │     ├─ on the processors: /system/models/llama-server,
      │        │     │  a program of Veda's with the model and nothing else
      │        │     └─ on a card: the GPU VM's llama-server, a Linux
      │        │        program, with NVIDIA's CUDA libraries
      │        │
      │        ├── the voice: llama-server again, with the voice's model
      │        └── the listener: /system/models/transcribe-stdio, with
      │              the model that hears and the one that judges a turn
      ▼
 the compute service ── the GPU VM (NVIDIA's driver, the card)
```

The service is one program (`models`), started by `init` and restarted
if it ends. It answers every call at once except the ones that take
time, which threads of their own do: fetching (minutes), loading a model
(seconds) and a conversation (as long as the answer). One thing is
fetched at a time, one model is loaded at a time, and one conversation is
answered at a time, with a few waiting their turn. The voice and the
listener have a thread each: one sentence is said at a time, with a few
waiting, and one speaker is listened to at a time.

## The catalogue

The models Veda offers are a list in the service
(`models::catalogue`): the Qwen families, from Qwen3.5 0.8B (537 MiB) for
any computer to Qwen4 35B-A3B for a workstation, each as one GGUF file
with four-bit weights. An entry pins the file: where it is published, its
size and its SHA-256, with its licence, what it takes of memory for each
token of a conversation, how good its answers are among the others, and
whether it is given the agent's tools.
Nothing is fetched that the catalogue does not pin, and a file is not
loaded before all of it has been checked against that SHA-256.

A newer model is a new entry and a new release of Veda: the catalogue is
not fetched from anywhere. That is a choice ([Limits](#limits)).

## What suits a computer

The service looks at the computer when it is asked: its memory and what
is free of it, its processors and the vector instructions they have, and
the graphics card NVIDIA's driver drives with its free memory, which the
compute service knows. From that and the catalogue it says of each model
(`models::fit`):

* **whether it fits.** A model needs its weights, what it keeps of the
  conversation for the room it is given, and what the engine works in:
  free on the card to run there, or free in the computer's memory beside
  what the rest of the system keeps.
* **where it would run.** On the card where all of it fits there; on the
  card and the processors where the card holds a part; else on the
  processors.
* **how fast.** Whole on a card a model answers faster than anyone reads.
  On the processors the pace is the memory's speed over the weights each
  token reads: a small model is quick there and a large one is not.
* **the room for the conversation**: the largest of a few sizes that
  fits, from 8,192 tokens (the agent's instructions and tools take
  several thousand) to 32,768.

Models are then "Runs well", "Slow here" or "Too large", and the best of
those that run well is the one **suggested**: the one that answers best,
and of two as good the one that is whole on the card. A model that does
not fit is not fetched. The figures are estimates made before a model is
here; the engine measures the card when it loads one. What the estimate
must never do is call a model fit that is not.

A card's memory is known only while the GPU VM runs. Before that, a model
planned for a card is given "as many layers as the card holds", and the
service remembers the card's size once the compute service has reported
it.

## Keeping models

A model is a very large file that never changes. It needs nothing of what
a file system does for the files in `/home`, and is not one of a person's
files. So models are kept on **the model disk**, a disk (or partition) the
models service has to itself: an installed Veda's model partition, which
its boot
configuration names by its GUID (`models.disk=`,
[Installing Veda](INSTALLING.md#what-is-on-the-disk)), or the disk whose
serial number is `veda-models`
(`models::store`). Its format is the least that keeps a few such files
safely: an index written twice with a checksum and a count, each file one
run of blocks. A fetch that a power cut or a restart ends goes on from
where it got to, and what was there before is hashed again first. Only a
file whose SHA-256 is the one published is ever marked whole.

A computer without a model disk keeps models in memory: they work, they
count against the memory models run in, and they are gone when it is
switched off. Settings and `model status` say which it is.

Fetching is HTTPS from where the model is published (Hugging Face), with
Veda's own HTTP and TLS, resumed with a range request where a part is
here already.

## The engine

The engine is [llama.cpp](https://github.com/ggml-org/llama.cpp)'s
server, as a port (`implementation/ports/llama.cpp`, release b13104, MIT)
with a patch of Veda's. The patch does four things:

* **No socket.** The server is talked to over its standard input and
  output, one JSON object a line (`--host stdio`,
  `tools/server/server-stdio.h`; `models::wire` on Veda's side). Nothing
  listens anywhere, and nothing but the models service can reach a
  model.
* **Nothing else.** On Veda the engine's first act is to give up the
  file system, every service, and starting programs, for good. It is
  started with three pipes and the model, which is memory it can only
  read. Whatever a model file or a conversation makes llama.cpp do after
  that, it does with nothing.
* **Sound as text.** An answer that is not text (the voice's sound) goes
  out as base64 in the same lines.
* **A faster voice.** The voice's sound is computed in half the time the
  release takes, and is the same sound
  ([what is changed](../implementation/ports/README.md#language-models-and-speech)).

It is built twice for Veda, for processors with AVX2 and for those with
SSE4.2 alone, and the service starts the one the processor can run. The
service does not hand a caller's request to the engine as it came: it is
read as JSON, must be a conversation, keeps only what a conversation is
made of (messages, tools), and the service sets the rest (the model, the
sampling the model's makers suggest, a cap on an answer's length,
thinking off unless asked for).

The engine is started when a model is first asked something and stopped
when nothing has been asked for ten minutes, or when another model is
asked for. `model load` starts it ahead of the first question.

## On a graphics card

NVIDIA's driver is NVIDIA's, and runs in the GPU VM, a Linux virtual
machine the card is given to ([NVIDIA](NVIDIA.md)). So the engine for a
card is a Linux program that runs there: the same llama.cpp, built by the
GPU VM's toolchain with llama.cpp's CUDA backend
(`/system/models/gpu/`, about 90 MiB of the image).

* **Who runs it.** The models service, alone among services, may run a
  program in the GPU VM (`compute::policy::engine`). It runs beside an
  account's programs and as none of them: as a Linux user of its own,
  with its own home (`/run/models`), which is a file system the models
  service serves itself: the engine, NVIDIA's libraries, and the one
  model, read from where models are kept and not to be changed, and one
  folder the engine writes to (below). It gets no account's files, and an
  account's programs do not get its.
* **What NVIDIA's driver compiles is kept.** The CUDA backend is built
  once for every card of NVIDIA's, as code NVIDIA's driver compiles for
  the card it finds: most of a minute when the model is loaded and as
  long again into the first answer. The driver keeps what it compiled in
  a folder it is told the place of, and finds it there the next time.
  That folder is `/run/models/cache`: files in the models service's
  memory (`models::kept`), which the engine reads and writes as any
  others, and one file on the model disk between starts, written when
  the engine has left the folder alone for twenty seconds and when it
  ends (25 MiB for one card). What is in it is the engine's and is read
  only by the next engine; the service bounds it (320 MiB, 2048 files,
  plain names) and takes a file that does not check for none. It goes
  when NVIDIA's libraries are removed. On a computer without a model
  disk it lasts until the computer is switched off.
* **How it is talked to.** Over the job's standard input and output, as
  on the processors: the same lines, behind the same interface
  (`engine::Link`).
* **NVIDIA's CUDA libraries.** The CUDA backend needs three of NVIDIA's
  libraries (`libcudart`, `libcublas`, `libcublasLt`, release 13.2.2).
  They are NVIDIA's own software under
  [NVIDIA's licence](https://docs.nvidia.com/cuda/eula/), and no part of
  Veda: no image has them. An administrator has them fetched from NVIDIA
  (Settings, or `model cuda`), and only after the person at the computer
  has said that they have read that licence and agree to it. The service
  reads NVIDIA's two archives as they arrive (`models::archive`: xz and
  tar, read without unpacking to anywhere), keeps the three libraries on
  the model disk (537 MiB), each checked against a SHA-256 Veda pins, and
  stops reading the larger archive once it has them (about 407 MiB are
  read of 773). Removing them leaves the models.
* **Without them, or without a card,** models run on the processors, by
  Veda's own engine. Settings says why a card is not used.

## The agent

The agent's "language model" setting starts at the provider `local`: a
model on this computer, either one by name or whichever is ready
(`auto`: the one loaded, else the first of those that are here). It is
chosen in Settings → Agent → Language model ("Use"), where a model of a
service's can be chosen instead
([a service's model](AGENT.md#a-services-model)); once the model that was
chosen is removed there, the setting is `auto` again. The agent holds the
conversation itself (`agent::local`, `chat.rs`). With the voice and the listener here ([Speech](#speech)) it
is by voice, on this computer alone
([the agent by voice on this computer](AGENT.md#by-voice-on-this-computer));
without them it is in writing:

* It needs no key and opens no connection to anywhere. In writing it
  does not listen for its name, and keeps the microphone closed. Its status says so (`written`), and the shell offers neither
  the microphone nor the voice then.
* What is typed in Agentic Mode, and what the system tells the agent
  (a notice), is a turn of a conversation the agent keeps itself: its
  instructions, the turns so far (the oldest let go of when they outgrow
  the model's room), and the functions it may call, as OpenAI's chat
  completions have them.
* What the model says is the agent's line on screen and in its memory. A
  function the model calls is run exactly as in a conversation by voice,
  by the same worker, with the same steps on screen, the same approvals,
  and the same refusals when nobody is there to approve; the result goes
  back to the model, which goes on, for at most twelve rounds.
* Esc stops an answer on its way. A conversation nobody has written in
  for ten minutes ends, and the next begins afresh.
* A model the catalogue does not give the tools to (the smallest) only
  converses: it is sent no functions, and short instructions of its own
  that say what it is and that it cannot act on the computer
  (`agent::local::plain`), in place of the agent's, which are thousands
  of tokens about acting. Settings says "converses only" of such a
  model, and "agent's tools" of the others.
* The instructions say how the conversation is held: in writing
  (nothing is spoken or heard, and the agent is no voice), or by voice
  and in writing (what it answers is said aloud a sentence at a time, and
  shown). Marks a model puts around words for emphasis (`*so*`) are taken
  out of what it says, since the conversation shows words as they are
  written.

### Reading ahead

The agent's instructions and its functions are about 4500 tokens. A card
reads them in a moment: the build machine's RTX 3060, with the same
engine under Linux, read 5000 tokens in 2.3 seconds with Qwen3.5 4B, and
wrote 62 tokens a second. The processors do not. The same machine's,
eight threads under Linux, took 80 seconds for those tokens and wrote 12
a second; in Veda on four of QEMU's processors the model read 43 tokens
a second, so the first answer of a conversation came 118 seconds after
the question: 12 to load the model, 103 to read, and 3 to write the
answer.

So the model reads ahead. When the shell shows Agentic Mode, which is
where the user writes, the agent has the model loaded and given the
instructions and the functions, with a conversation of one word that is
answered with one token (`Agent::chat_warm`). The engine keeps what it
has read. What the user writes after that is answered once the model has
read their line: 25 to 51 tokens, and the first answer came in about six
seconds. What they write while the model still reads waits its turn
behind the reading, which is the wait it would have had; the workspace
says "Getting the model ready…" meanwhile (`AgentStatus::preparing`).

The engine can go back in what it has read to a few places only, of
which the start of the user's last turn is one (llama.cpp's context
checkpoints: the state of these models cannot be cut wherever two
conversations happen to differ). Instructions that differ from the ones
read ahead, by as little as their last paragraph, cost 500 tokens and
more of reading again (553 when they were tried so), and a difference
further up costs all of them. The minute in "Right now it is 23:02"
would be such a difference each time. So the instructions of a
conversation in writing hold nothing of the moment:

* What seldom changes comes first (the applications), then what the agent
  knows and how the last conversation went.
* The time and what is on the screen come with each thing the user
  writes, in a line the computer puts before it
  (`[Wednesday 9 December 2026, 23:05. Open windows: Terminal.]`), which
  the instructions tell the model about. Every turn has the time of its
  own moment that way, not that of the conversation's start.
* The instructions are made as things were before the line that begins a
  conversation, so that they are the ones read ahead.

A model that only converses is sent the user's words alone: the smallest
said the line with the time back as if it were its answer. Its
instructions are short enough to be read again, and tell it the time.

## Speech

The computer speaks and hears with three models of Veda's choosing. They
are not a setting: which engine, which model and which voice are fixed,
so that every Veda sounds and hears alike and nobody has to choose.

| | Model | Size | Licence | Runs in |
|---|---|---|---|---|
| The voice | Kokoro 82M, the voice `af_heart` at 0.94 of its pace | 258 MiB (two files) | Apache-2.0 | The engine (llama.cpp's server) |
| The listener | Nemotron Speech Streaming 0.6B, English | 696 MiB | NVIDIA Open Model License | The listener (transcribe.cpp) |
| The end of a turn | Smart Turn v3.2 | 10 MiB | BSD-2-Clause | The listener |

**They come with the system.** `cargo automation iso` puts them in the
image it writes, 964 MiB together, so that the agent hears and speaks from
the first start, without a network and without anything to fetch
(`automation/source/speech.rs`). The build fetches each once, from where it
is published, checks it against the size and SHA-256 Veda pins
(`models::speech`), and keeps it in `target/models/downloads/model`; and
builds the engines first, if they never were. In the system they are
read-only files, in `/system/models/speech`, which are never copied: a
file of the system image is memory already, and the voice and the listener
are handed those very pages, to read and nothing else
([`veda_memory_file_create`](C.md)). An installation has them because it
has the image.

What it costs is memory: the image is in memory from the start to the end,
so a system with speech keeps 964 MiB more of it, whether anyone talks or
not. `--no-speech` leaves them out, for a computer with little memory. The
other commands (`run`, `build`, the scripts) leave them out unless
`--speech` asks for them, so that a start in QEMU stays quick. There is no
speech on ARM64, whose processors the engines are not built for.

**A system without them** has them fetched by an administrator (*Voice* in
Settings → Agent, or `model speech fetch`), from the same places, checked
in the same way, kept where models are kept, and removed together. A live
system has no model disk: there they are in memory, and gone at the next
start. A system built without the engines cannot run them at all. It says
so in `model speech` and in Settings, and the build says so as it leaves
them out.

**Their licences.** Nemotron's is NVIDIA's own and not a free-software
licence. It allows passing the model on, with
[its text](https://www.nvidia.com/en-us/agreements/enterprise-software/nvidia-open-model-license/)
and a notice, and asks whoever uses the model to keep to its terms. So an
image with speech has each model's licence, the notice, and where the
model came from, in `/system/licences/speech`, which Settings shows on its
About page ([Licensing](LICENSING.md)). Whoever passes such an image on
passes the model on, under those terms; `--no-speech` makes an image
without it.

**The voice** is a second engine: the same program that runs language
models, started with the voice's two files as memory and nothing else, on
at most four threads. It is asked for one sentence at a time, of 480 bytes
at most, and answers with the sound: 16-bit samples at 24 kHz, one channel.
The voice makes a third of a second of silence before every sentence and
half a second after it. The service leaves that out, and ends each sentence
with the pause the voice makes between two sentences of one text: 0.3
seconds, or half of that where the text goes on after a comma
(`models::speech::Pace`). What the voice would misread is written out for
it first, as people say it (`models::aloud`): "7:00 AM" is "7 o'clock AM",
"21°C" is "21 degrees Celsius", "main.rs" is "main dot rs". A few sentences
may wait; whoever stops reading a sentence's sound has stopped it. In QEMU
on four processors it loads in 1.8 seconds and then says "Switch my
wallpaper to the dunes." (2.5 seconds of sound) in about 1.5.

**The listener** is
[transcribe.cpp](https://github.com/handy-computer/transcribe.cpp), as a
port (`implementation/ports/transcribe.cpp`, release 0.6.0, MIT) with a
patch of Veda's that adds one program, `transcribe-stdio`, and what is told
below of names and short words. Like the engine it is talked to over its
standard input and output, one JSON object a line, and its first act on
Veda is to give up the file system, every service and starting programs. It
never has the microphone: whoever is heard sends their sound through the
service, 16-bit samples at 16 kHz. It writes what it has heard so far as
the sound comes, with how much of that will not change. Told that the
speaker has paused, it says how likely they have finished, which Smart Turn
judges from the sound itself, and all they have said if they have. The two
are worked out side by side, and the speaker may go on as if nothing had
been asked. Told that this was all, it says the whole.
One speaker is listened to at a time, on two threads. In QEMU it loads in
two seconds and writes each word of a sentence as it is spoken.

The listener's model writes whole sentences well. Four things it does
badly, and the patch makes up for them:

* **Names it does not know.** Of "Hey Veda" it made "Hey Ved" or "How you
  value that". So whoever listens may name a few words to expect, as the
  agent does its own name. Each is followed beside the words, and written in
  their place once it explains the sound nearly as well as they do.
* **The last word.** It writes a word once it has heard what follows it: of
  "the salt, please" it had "the salt, ple" right after the last sound. So it
  is given 0.3 seconds of silence there, and a second after three words or
  fewer.
* **Short words said alone.** For "Stop." or "Wait." it wrote nothing at all
  with one voice in three. So silence counts for less before the first word.
* **Noises.** For a knock, a click or typing it writes "Thank you.". That is
  left out unless it is far likelier than silence, as it is where somebody
  said it.

Both are started when first asked for, or by `model speech load`, and
stopped when nothing has been asked of them for ten minutes. The agent asks
for both while it listens for its name, so they stay. When the service
judges which language model suits the computer, it sets aside the memory
speech takes: 1.8 GiB with both running and their files read, or 0.9 GiB
beside what the image takes where their files came with it. Speech runs
on the processors only.

The agent uses them where it asks its language model itself: its
conversation is then by voice on this computer
([the agent by voice on this computer](AGENT.md#by-voice-on-this-computer)).
`model say` and `model hear` reach them from the command line.

## Who may do what

| | Who |
|---|---|
| Ask what there is (`status`, `list`) | Anyone |
| Fetch, stop a fetch, remove; NVIDIA's CUDA libraries; the voice and the listener | Settings and the Terminal in an administrator's session |
| Talk with a model, load one, stop the engine; speak and be heard | The agent (for whoever is signed in), the Terminal of an account that is signed in, and whoever may fetch |
| Choose the model the agent thinks with | Each account, for itself |
| Run a program in the GPU VM as the engine | The models service alone |

An application may not talk with a model: a model answers one
conversation at a time and takes the computer's memory and its
processors or its card while it does, which is the agent's to spend for
the person.

## What is trusted

* **The catalogue** is trusted: it is part of Veda.
* **A model file** is checked to be the file the catalogue pins, and is
  otherwise not trusted: it is parsed by llama.cpp, in an engine that
  holds nothing but the model.
* **What a model says** is text, and is treated as that. A function it
  calls goes through the agent's approvals like any other
  ([Agent](AGENT.md#consent-and-safety)).
* **The engine's output** is read as untrusted: a line that is not the
  protocol is no answer. So is the listener's, and sound that is not the
  voice's kind of sound is not passed on. Sixteen lines wait to be read at
  most, and the program waits to say the next. One that says nothing of an
  answer for ten minutes, or whose answer nobody wants any more, is told to
  stop, and is ended if it has not fifteen seconds later, whatever else it
  says (`models::patience`): the next to ask would wait for it otherwise.
* **The models of speech** are checked as a model file is, by the build
  when they come with the image, which is trusted as the rest of it is.
  They are parsed by
  programs that hold nothing else. What the listener hears is text, as
  what a model says is.
* **NVIDIA's libraries** are checked to be the ones Veda pins, and run
  only in the GPU VM, which is where NVIDIA's driver already runs.
* **What is fetched** comes over TLS, and is believed only as far as its
  SHA-256.

## Limits

* **One model that acts has been run**, Qwen3.5 4B
  ([Where it stands](#where-it-stands)); for the others the catalogue's
  judgement stands untested. The agent's instructions were written for
  larger models, and a model of a few billion parameters
  follows them less exactly, and errs. In the runs made (three of five
  questions, four of the test's three) the 4B once reached for the
  Terminal where it was asked to use the Calculator (the approval for
  the command was asked for, as it should be), once turned 23:02 into
  "9:02 PM", and once took five calls to play music, guessing an
  action's name and finding the right one in the error that listed
  them. The instructions now tell it to write a time as the computer
  gives it; what a model says remains its own.
* **On the processors the first answer waits for the reading ahead**:
  two minutes on four of QEMU's processors after Agentic Mode opens for
  the first time. The reading is lost, and done again at the next
  question or the next time Agentic Mode opens, when the engine has been
  stopped (after ten minutes with nothing asked) or when the instructions
  have changed: an application installed or first run, something
  remembered, a conversation ended. The workspace says that the model
  is getting ready, and not how long it will be.
* **By voice, the agent has not run with every model on this computer at
  once.** Its conversation by voice is tested with stand-ins for the
  voice and the listener (`verification/ui/agent-voice.vts`), and by hand
  with Kokoro and Nemotron themselves, beside a stand-in for the language
  model (`verification/real/agent-voice.vts`) and beside a real one of
  Anthropic's (`verification/real/agent-conversation.vts`). A language
  model on this computer answering by the real voice has not been run.
* **The voice and the listener share the processors.** Words said over
  an answer are written later while the voice still works on the
  sentences ahead: in QEMU on four processors, two seconds later.
* **Speech is English**, in one voice, on the processors: the listener's
  model hears English alone, and neither runs on a card, so a graphics
  card's driver changes nothing about it.
* **An image with speech takes longer to start.** The loader reads the
  whole image into memory first, and it is some 2.5 times as large with
  the models of speech: from a slow USB stick, the screen shows only a
  thin line that fills as the image is read, for as much longer. It has to
  fit in one free piece of the computer's memory, too.
* **A sentence sounds when it is whole.** The voice makes a sentence's
  sound in one piece, in about half the time it takes to play.
* **The engine on a card has run on one card**, by hand (see
  [Where it stands](#where-it-stands)): no other card of NVIDIA's has
  been tried, nor a model that does not fit the card whole.
* **A card's first load on a computer is slow**, and its first answer:
  NVIDIA's driver compiles the CUDA backend for the card then, some 80
  seconds on an RTX 3060, and again when the driver or the engine
  changes. Later loads find what it compiled
  ([On a graphics card](#on-a-graphics-card)).
* **A card's memory is known once the driver has started it**, which is
  when the first model is loaded there. Until then Veda plans for a card
  of unknown size (the engine puts on it what it holds) and suggests a
  model by the computer's memory; after it, by the card's too, which can
  be another model (on the RTX 3060 with 16 GiB: Qwen3.5 4B before,
  Qwen3.5 9B after, which has not been tried). The size is not
  remembered over a restart.
* **Where a model runs is said as it was planned.** A model loaded
  before the card's size was known, or right after another was unloaded,
  is said to run "on the graphics card and the processor" though the
  engine found room for all of it on the card.
* **No way back to the processors** when the GPU VM does not start: the
  failure is said, and the model does not run until the cause is gone.
* **The model reaches the GPU VM in small reads** (537 MiB in 7.9 s in
  QEMU, 2.9 GiB in 38 s with the card): a model of many gigabytes takes
  correspondingly longer to load, and this is most of what a load on a
  card takes once the driver's work is kept. It is read again for every
  load.
* **The GPU VM's engine is in every image** (about 90 MiB of memory),
  whether or not the computer has a card.
* **An answer appears when it is whole.** The engine makes it token by
  token and the agent takes it so, but the conversation on screen shows a
  line once it is complete: on the processors a long answer is a wait
  with "Thinking…" over it. `model chat` in the Terminal shows it as it
  is made.
* **One conversation at a time**, and one model loaded.
* **The catalogue changes with Veda**, not between releases.
* **x86-64 processors with SSE4.2** at least.

## Testing

On the host (`cargo automation test`): the catalogue, what suits a
computer, the model disk's format and its recovery, the readers of xz and
tar, the folder the engine keeps and its packing, the requests the engine
is sent and how long it is waited for, the agent's conversation
(`agent::local`), the `model` command's arguments, what the voice is asked
and what the listener is told and says (`models::speech`), the sentences
and recordings of `model say` and `model hear`.

In QEMU (`cargo automation script FILE`):

| Script | What it checks |
|--------|----------------|
| `verification/ui/models.vts` | `model` with the stand-in engine: listing, fetching and its resuming, asking, removing |
| `verification/ui/models-speech.vts` | The voice and the listener with stand-ins: nothing said before they are fetched, a sentence said into a file and aloud, the recording heard word by word, a refusal, a voice that ends, the idle stop, removing |
| `verification/ui/models-agent.vts` | The agent with a model on this computer: a typed turn answered in writing, a function called and its result used, the conversation going on, Esc |
| `verification/ui/settings-models.vts` | Settings → Agent → Language model: the models offered, fetching one, "Use" and the agent answering with it, removing it after asking |
| `verification/ui/settings-speech.vts` | Settings → Agent: the voice and the listener, fetching them, the agent finding them, removing them after asking, the agent writing again |
| `verification/ui/models-speech-system.vts` | A live system that came with its voice and its listener (stand-ins), with no network and no model disk: the agent by voice from the start, a sentence said and heard, nothing to fetch, nothing removed |
| `verification/real/models.vts` | The real engine and Qwen3.5 0.8B on the processors |
| `verification/real/models-speech.vts` | The real voice and the real listener on the processors: Kokoro says a sentence, Nemotron hears it word by word, Smart Turn judges its end |
| `verification/real/models-speech-system.vts` | The same in a live system that came with them (`--speech`), from the image's own memory, with no network and no model disk |
| `verification/real/agent-voice.vts` | The agent by voice with the real voice and the real listener (and a stand-in for the language model): called by its name, a question heard and answered aloud, an answer talked over, the quiet end. What the user says is said by the computer's own voice first, kept by the script and played into the microphone |
| `verification/real/agent-conversation.vts` | The same with a real model of Anthropic's: a whole conversation by voice in which nothing is a stand-in ([The agent](AGENT.md#testing)) |
| `verification/real/models-agent.vts` | The agent with Qwen3.5 0.8B: a typed turn answered in writing by the real model, which only converses |
| `verification/real/models-agent-tools.vts` | The agent with Qwen3.5 4B and its functions: the model reads the instructions ahead when Agentic Mode opens, a line written meanwhile waits and is answered, the Calculator is opened and music is played by the model's calls |
| `verification/real/models-gpu-vm.vts` | The GPU VM's engine: NVIDIA's CUDA libraries refused without the agreement, then fetched and unpacked; a model answering in the GPU VM beside a person's program |
| `verification/real/settings-models-cuda.vts` | Settings' question before NVIDIA's CUDA libraries are fetched, which the script does not answer for anyone |

The scripts under `verification/real/` need the engines built
(`cargo automation models`) and the files they fetch on the build
machine (`target/models/downloads/`): the model, the four files of
speech, and for the GPU VM
NVIDIA's archives, which whoever runs the test fetches from NVIDIA under
their own agreement to NVIDIA's licence. `models-gpu-vm.vts` passes
`--agree` on that person's behalf, against the copies they fetched; it
is not run otherwise.

On a card nothing is tested unattended. It is run by hand, on a build
machine whose card is given to QEMU ([NVIDIA](NVIDIA.md#on-a-card)):
`gpu install`, `model cuda`, `model fetch`, `model ask`, then
`model unload` and `model load` again for the load that finds the
driver's work kept. That the engine's folder is written and found again
through the GPU VM has been seen there only.

The options tests give the service on the kernel command line
(`models.source=`, `models.from=`, `models.entry=`, `models.speech=`,
`models.speech-in=`, `models.engine=`, `models.idle=`, `models.in-memory`)
are in `models::options`.
