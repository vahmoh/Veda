// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! A conversation by voice with the agent's language model, heard and
//! spoken on this computer
//! ([MODELS](../../../../documentation/MODELS.md),
//! [AGENT](../../../../documentation/AGENT.md)).
//!
//! [`crate::chat`] holds the conversation with the model: the turns, the
//! functions, what the model has read. Here it is given ears and a voice,
//! where speech is on this computer ([`Speech`]): the models service's
//! listener writes what the user says, and its voice says what the model
//! answers. Nothing of either leaves the computer. Without speech the
//! conversation is in writing, as [`crate::chat`] has it.
//!
//! * **Waking** ([`Agent::talk_wake`]) opens the microphone, turns other
//!   sound down and has the voice and the listener loaded, so that they
//!   are there when the user has said their first words. Woken with
//!   nothing asked (a click, its name alone), the agent greets: a line of
//!   its own, said at once, which no model is asked for.
//! * **The user's turn** ([`Agent::talk_mic`]). The microphone goes
//!   through the echo gate (`::agent::gate`), which tells the agent's own
//!   voice in the room from someone speaking, and a voice detector hears
//!   when someone does. From then on, with the moment before, the sound
//!   goes to the listener ([`crate::ears`]), which decides where the turn
//!   ends (`::agent::turn`). What was said is the user's turn, as what
//!   they write is ([`Agent::chat_turn`]).
//! * **The agent's turn.** The model's answer is said a sentence at a
//!   time as it is written ([`crate::mouth`]), and shown as its line when
//!   it is whole.
//! * **Talking over it** stops the voice at once and drops the answer on
//!   its way; what the model had written of it is its turn, and what was
//!   heard of it is its line. Functions that run go on: the model has
//!   what came of them with what the user said next.
//! * **The end.** A conversation ends when the model ends it, once its
//!   goodbye is said; when nothing was said or done for the time set in
//!   Settings; or when the user sends the agent to sleep. The
//!   conversation with the model is kept a while longer
//!   ([`crate::chat`]): waking the agent soon after carries on with it.
//! * **The user is there** while they talk in a conversation they asked
//!   for, and while the agent's voice answers: the window system hears of
//!   it, so that the screen does not lock in the middle
//!   (`::agent::presence`).

use std::collections::VecDeque;

use ::agent::gate::Verdict;
use ::agent::given::{Kind, Role};
use ::agent::notice;
use ::agent::presence::Presence;
use ::agent::said;
use ::agent::wake;
use ::audio::vad::Vad;
use proto::agent::{AgentState, SAY_MAX, Speaker};
use proto::models::{Failure, Kept, ModelsError, models};
use runtime::println;

use crate::Agent;
use crate::ears::{Ears, Heard};
use crate::mouth::Mouth;
use crate::voice::{MIC_PACKET, MIC_RATE, Voice};

/// A packet of the microphone's (ms).
const PACKET_MS: u32 = 1000 / (MIC_RATE / MIC_PACKET as u32);
/// Someone speaks once the detector has heard speech for this long
/// without a break (ms): a word takes longer, a knock or a cough does
/// not.
const START_MS: u32 = 200;
/// A speaker pauses once the detector has heard none for this long (ms):
/// the judge of a turn's end is asked then.
const PAUSE_MS: u32 = 300;
/// Sound kept from before someone speaks.
const BEFORE: usize = MIC_RATE as usize * 6 / 10;
/// The detector hears the room for this long before anything is taken
/// for speech (ns).
const WARM_UP_NS: u64 = 400_000_000;
/// How often the models service is asked whether speech is here, at most
/// (ns), and how long it may take to say (ns): it answers at once.
const SPEECH_ASK_NS: u64 = 2_000_000_000;
const SPEECH_ANSWER_NS: u64 = 500_000_000;
/// How long the voice and the listener may take to load (ns).
const LOAD_NS: u64 = 120_000_000_000;
/// Woken again within this long of a greeting, the agent does not greet
/// the day again (ns).
const GREETED_NS: u64 = 3_600_000_000_000;

/// What the agent knows of speech on this computer.
#[derive(Default)]
pub(crate) struct Speech {
    service: Option<models::Client>,
    /// The voice and the listener are here, and the agent uses them.
    here: bool,
    next_ask: u64,
    /// When the agent last greeted the day.
    greeted: Option<u64>,
}

impl Speech {
    /// Asks the models service whether the voice and the listener are
    /// here, and this computer runs them.
    fn ask(&mut self) -> bool {
        if self.service.is_none() {
            self.service = proto::connect(models::NAME).ok().map(models::Client::new);
        }
        let Some(service) = &self.service else { return false };
        service.set_timeout(SPEECH_ANSWER_NS);
        match service.speech() {
            Ok(speech) => speech.usable && speech.kept == Kept::Here,
            // A late answer is not taken for the next one's.
            Err(_) => {
                self.service = None;
                false
            }
        }
    }
}

/// A conversation by voice (see the module's documentation).
pub(crate) struct Talk {
    started_ns: u64,
    presence: Presence,
    vad: Vad,
    /// For how long the detector has heard speech without a break (ms).
    speech_ms: u32,
    /// The sound of the moment before someone speaks.
    before: VecDeque<i16>,
    /// The user's turn being heard.
    ears: Option<Ears>,
    mouth: Mouth,
    /// The answer the model has written whole and the voice is still
    /// saying: its line is whole on the screen once it is said.
    saying: Option<String>,
    last_activity_ns: u64,
    /// The model ended the conversation: it is over once its goodbye is
    /// said.
    ending: bool,
}

impl Talk {
    fn new(now: u64, attended: bool) -> Talk {
        let mut vad = Vad::new(MIC_RATE);
        vad.set_timing(START_MS, PAUSE_MS);
        Talk {
            started_ns: now,
            presence: Presence::new(attended),
            vad,
            speech_ms: 0,
            before: VecDeque::with_capacity(BEFORE),
            ears: None,
            mouth: Mouth::default(),
            saying: None,
            last_activity_ns: now,
            ending: false,
        }
    }

    /// When it began.
    pub(crate) fn started_ns(&self) -> u64 {
        self.started_ns
    }

    /// The answer whose line waited for the voice, if one did: the
    /// conversation is over, and the line is whole.
    pub(crate) fn said_whole(&mut self) -> Option<String> {
        self.saying.take()
    }

    /// What to wait on besides the microphone and the voice's stream.
    pub(crate) fn handles(&self) -> Vec<(abi::RawHandle, u32)> {
        let mut handles = self.mouth.handles();
        if let Some(ears) = &self.ears {
            handles.extend(ears.handles());
        }
        handles
    }

    /// When to look again though nothing was signalled.
    pub(crate) fn deadline(&self) -> Option<u64> {
        let ears = self.ears.as_ref().and_then(Ears::deadline);
        [ears, self.mouth.deadline()].into_iter().flatten().min()
    }

    /// The microphone was closed: the turn being heard is not heard out.
    pub(crate) fn deaf(&mut self) {
        self.ears = None;
        self.speech_ms = 0;
        self.before.clear();
    }
}

/// Has the voice and the listener loaded, on a thread of its own: by the
/// time the user has said their first words, they are there.
fn load() {
    let started = runtime::thread::Builder::new().name("speech").spawn(|| {
        let Ok(channel) = proto::connect(models::NAME) else { return };
        let service = models::Client::new(channel);
        service.set_timeout(LOAD_NS);
        match service.load_speech() {
            Ok(Ok(())) => {}
            Ok(Err(failure)) => println!("the voice and the listener were not loaded: {failure}"),
            Err(_) => println!("the models service did not load the voice and the listener in time"),
        }
    });
    if started.is_err() {
        println!("cannot start a thread to load the voice and the listener");
    }
}

impl Agent {
    /// Whether conversations are by voice: speech is on this computer.
    pub(crate) fn spoken(&self) -> bool {
        self.speech.here
    }

    /// Has the next [`Agent::speech_check`] ask, however lately the last
    /// did.
    pub(crate) fn speech_changed(&mut self) {
        self.speech.next_ask = 0;
    }

    /// Looks whether speech is on this computer: the agent's instructions
    /// and the interface say so.
    pub(crate) fn speech_check(&mut self, now: u64) {
        if now < self.speech.next_ask {
            return;
        }
        self.speech.next_ask = now + SPEECH_ASK_NS;
        let here = self.voice.is_some() && self.speech.ask();
        if here == self.speech.here {
            return;
        }
        self.speech.here = here;
        if here {
            println!("speech is on this computer: conversations are by voice");
        } else {
            println!("no speech on this computer: the agent answers in writing");
        }
        // The instructions say whether the user is heard.
        self.prompt_stale = true;
        self.publish();
    }

    /// Wakes the agent for a conversation by voice, or goes on with the
    /// one there is: `attended` if the user asked for it.
    pub(crate) fn talk_wake(&mut self, reason: &str, attended: bool) {
        let now = runtime::time::now_ns();
        let given = core::mem::take(&mut self.on_wake);
        let begins = self.talk.is_none();
        match &mut self.talk {
            Some(talk) => {
                if attended {
                    talk.presence.ask();
                }
                talk.last_activity_ns = now;
            }
            None => {
                println!("waking ({reason})");
                self.listener = None;
                self.rest_at = None;
                // Music and other sound play quieter during the
                // conversation, so that the agent hears the user (and the
                // user the agent).
                if let Some(v) = &mut self.voice {
                    v.duck_others(true);
                    if !self.muted && !v.open_mic() {
                        println!("listening without a microphone");
                    }
                }
                self.talk = Some(Talk::new(now, attended));
                load();
                self.set_state(AgentState::Listening, "");
            }
        }
        if begins && attended && given.is_empty() {
            self.greet(now);
        }
        for (text, kind) in given {
            // What is asked after the goodbye carries the conversation on.
            if let Some(talk) = &mut self.talk {
                talk.ending = false;
            }
            // What the user writes takes the place of what the agent was
            // saying, as talking over it does.
            if kind == Kind::Users && self.talk_hush() {
                println!("typed over: voice stopped");
                self.talk_cut();
            }
            self.chat_turn(&text, kind);
        }
    }

    /// Stops what the agent says in a conversation by voice, here and
    /// now. Whether it was saying something.
    pub(crate) fn talk_hush(&mut self) -> bool {
        let Some(talk) = &mut self.talk else { return false };
        let saying = talk.mouth.busy();
        talk.mouth.stop();
        let speaking = self.voice.as_ref().is_some_and(Voice::speaking);
        if let Some(v) = &mut self.voice
            && speaking
        {
            v.stop_speaking();
        }
        saying || speaking
    }

    /// Greets the user: a line of the agent's own, which no model is
    /// asked for. The next conversation with the model knows of it as it
    /// knows what was said before (`Agent::prompt_before`).
    fn greet(&mut self, now: u64) {
        let lately = self.speech.greeted.is_some_and(|at| now.saturating_sub(at) < GREETED_NS);
        let line = wake::greeting(crate::worker::hour(), lately);
        if !lately {
            self.speech.greeted = Some(now);
        }
        println!("greets the user");
        self.talk_line(line);
    }

    /// A line of the agent's own in a conversation by voice: shown, kept
    /// and said.
    pub(crate) fn talk_line(&mut self, line: &str) {
        println!("agent: {}", said::said(line));
        let unix = runtime::time::unix_time_ns() / 1_000_000_000;
        self.shared.lock().memory.add_turn(Role::Assistant, line, unix);
        self.said(line);
        self.talk_say(line);
    }

    /// Has the voice say `line`, where a conversation by voice is on and
    /// the agent answers aloud.
    pub(crate) fn talk_say(&mut self, line: &str) {
        if let Some(talk) = &mut self.talk
            && self.voice_on
        {
            talk.mouth.say(line);
        }
    }

    /// A new answer of the model's begins: its text is given from its
    /// start. The line of the one before it is whole now, though the
    /// voice may still be saying it.
    pub(crate) fn talk_answer_begins(&mut self) {
        let Some(talk) = &mut self.talk else { return };
        talk.mouth.begin();
        if let Some(text) = talk.saying.take() {
            self.answered(&text);
        }
    }

    /// Whether the voice says the answer on its way: its line on the
    /// screen then follows the voice, not the writing.
    pub(crate) fn talk_voices(&self) -> bool {
        self.voice_on && self.talk.as_ref().is_some_and(|talk| !talk.mouth.silent())
    }

    /// The model's answer is whole and reads `text`. Whether its line
    /// waits for the voice, which is still saying it: it is then whole on
    /// the screen once it is said ([`Agent::talk_line_follows`]).
    pub(crate) fn talk_line_later(&mut self, text: &str) -> bool {
        let speaking = self.voice.as_ref().is_some_and(Voice::speaking);
        if !self.talk_voices() {
            return false;
        }
        let Some(talk) = &mut self.talk else { return false };
        if !talk.mouth.busy() && !speaking {
            return false;
        }
        talk.saying = Some(text.to_string());
        true
    }

    /// The answer's line on the screen, as far as the voice has said it:
    /// a word as the voice comes to it, and the whole once all of it is
    /// said, or once the voice says no more of it.
    fn talk_line_follows(&mut self) {
        let unplayed = self.voice.as_ref().map_or(0, Voice::unplayed);
        let speaking = self.voice.as_ref().is_some_and(Voice::speaking);
        let voices = self.talk_voices();
        let answering = self.chat.answering();
        let Some(talk) = &mut self.talk else { return };
        if !voices || !(talk.mouth.busy() || speaking) {
            if let Some(text) = talk.saying.take() {
                self.answered(&text);
            }
            return;
        }
        if answering || talk.saying.is_some() {
            let heard = talk.mouth.heard(unplayed);
            if said::logs_words() && !heard.is_empty() && self.feed.shows(Speaker::Agent) != Some(heard.as_str()) {
                println!("says: {heard}");
            }
            let line = self.feed.growing(Speaker::Agent, &heard);
            self.tell_line(line);
        }
    }

    /// The voice was stopped in an answer the model had written whole:
    /// its line ends where it was heard, and says so.
    pub(crate) fn talk_cut(&mut self) {
        if let Some(talk) = &mut self.talk
            && talk.saying.take().is_some()
        {
            self.cut_line();
        }
    }

    /// Gives the voice the answer as far as the model has written it, or
    /// with `end` all of it.
    pub(crate) fn talk_answer(&mut self, end: bool) {
        if let Some(talk) = &mut self.talk
            && self.voice_on
        {
            talk.mouth.text(self.chat.written(), end);
        }
    }

    /// The model ended the conversation: it is over once the goodbye is
    /// said. Whether a conversation by voice is on.
    pub(crate) fn talk_ending(&mut self) -> bool {
        let Some(talk) = &mut self.talk else { return false };
        println!("the agent ends the conversation once its goodbye is said");
        talk.ending = true;
        true
    }

    /// The state a conversation by voice is in: the user's turn is heard,
    /// or the agent speaks, or thinks, or else listens.
    pub(crate) fn talk_state(&mut self) {
        let Some(talk) = &self.talk else { return };
        let speaking = talk.mouth.busy() || self.voice.as_ref().is_some_and(Voice::speaking);
        let state = if talk.ears.is_some() {
            AgentState::Listening
        } else if speaking {
            AgentState::Speaking
        } else if self.chat.answering() || self.calls_in_flight > 0 {
            AgentState::Thinking
        } else {
            AgentState::Listening
        };
        // An error is shown until the conversation ends for it.
        if self.state != AgentState::Error {
            self.set_state(state, "");
        }
    }

    /// The microphone in a conversation by voice: through the echo gate
    /// to the detector, and to the listener while someone speaks.
    pub(crate) fn talk_mic(&mut self) {
        let now = runtime::time::now_ns();
        let packets = self.gated();
        let mut began = false;
        for (verdict, packet, echo_db) in packets {
            // What a listener hears of it: not the agent's own voice.
            let mut heard = Vec::with_capacity(packet.len());
            self.gate_out(verdict, &packet, echo_db, &mut heard);
            let Some(talk) = &mut self.talk else { return };
            // The detector hears the room as it is, the agent's voice in
            // it too: what the gate holds back is not someone speaking.
            let speech = talk.vad.process(&packet).is_speech() && verdict != Verdict::Hold;
            talk.speech_ms = if speech { talk.speech_ms.saturating_add(PACKET_MS) } else { 0 };
            let speaking = talk.vad.speaking() && verdict != Verdict::Hold;
            if let Some(ears) = &mut talk.ears {
                ears.sound(&heard, speaking, now);
                continue;
            }
            for sample in heard {
                if talk.before.len() == BEFORE {
                    talk.before.pop_front();
                }
                talk.before.push_back(sample);
            }
            if talk.speech_ms >= START_MS && now >= talk.started_ns + WARM_UP_NS {
                let before: Vec<i16> = talk.before.drain(..).collect();
                talk.ears = Ears::begin(&before, now);
                match talk.ears {
                    Some(_) => began = true,
                    None => println!("cannot start a thread to hear the user"),
                }
            }
        }
        if began {
            self.talk_user_speaks(now);
        }
    }

    /// The user began to speak: the agent's voice stops at once, and the
    /// answer on its way is dropped.
    fn talk_user_speaks(&mut self, now: u64) {
        let unplayed = self.voice.as_ref().map_or(0, Voice::unplayed);
        let speaking = self.voice.as_ref().is_some_and(Voice::speaking);
        let Some(talk) = &mut self.talk else { return };
        talk.last_activity_ns = now;
        talk.presence.started();
        let answering = self.chat.answering();
        if talk.mouth.busy() || speaking || answering {
            let heard = talk.mouth.heard(unplayed);
            talk.mouth.stop();
            // Talking over the goodbye: the conversation goes on.
            talk.ending = false;
            if let Some(v) = &mut self.voice {
                v.stop_speaking();
            }
            println!("interrupted by the user: voice stopped");
            // Its line ends where it was heard, and says that it was cut
            // off.
            if answering {
                let line = self.feed.growing(Speaker::Agent, &heard);
                self.tell_line(line);
                self.chat_drop("the user talks over it");
                if !heard.is_empty() {
                    let unix = runtime::time::unix_time_ns() / 1_000_000_000;
                    self.shared.lock().memory.add_turn(Role::Assistant, &heard, unix);
                }
            } else {
                self.talk_cut();
            }
        }
        self.set_state(AgentState::Listening, "");
    }

    /// The user's turn is over: what they said is theirs, as what they
    /// write is.
    fn talk_said(&mut self, text: &str, now: u64) {
        // One line, never the computer's: the marker of its notices is
        // taken out of it.
        let text = notice::untrusted_line(text, SAY_MAX);
        if text.is_empty() {
            println!("heard no words");
            self.heard_nothing();
            return;
        }
        println!("user: {}", said::said(&text));
        if let Some(talk) = &mut self.talk {
            talk.last_activity_ns = now;
            talk.ending = false;
            talk.presence.said();
        }
        self.heard_line(&text);
        self.chat_turn(&text, Kind::Users);
    }

    /// What the user said aloud, heard on this computer: their line, kept
    /// as what they write is.
    fn heard_line(&mut self, text: &str) {
        let unix = runtime::time::unix_time_ns() / 1_000_000_000;
        self.shared.lock().memory.add_turn(Role::User, text, unix);
        let line = self.feed.spoken(text);
        self.tell_line(line);
    }

    /// What the user is saying, as far as it is heard: their line on the
    /// screen, which grows as they speak.
    fn hears_line(&mut self, words: &str) {
        let line = self.feed.growing(Speaker::User, &notice::untrusted_line(words, SAY_MAX));
        self.tell_line(line);
    }

    /// Nothing came of what the user began to say: the line that grew
    /// with it is taken away.
    fn heard_nothing(&mut self) {
        let line = self.feed.withdraw(Speaker::User);
        self.tell_line(line);
    }

    /// The listener could not hear the user's turn.
    fn talk_deaf(&mut self, failure: &Failure) {
        println!("the user was not heard: {failure}");
        match failure.error {
            // It hears someone else just now (the `model` command).
            ModelsError::Busy => {}
            // The voice and the listener were removed: in writing from
            // now on.
            ModelsError::NoSpeech | ModelsError::Absent => {
                self.speech_changed();
                self.speech_check(runtime::time::now_ns());
                if !self.spoken() {
                    self.end_conversation(None);
                }
            }
            _ => self.end_conversation(Some("I cannot hear you just now: the listener could not be started.")),
        }
    }

    /// Moves a conversation by voice along: what the listener has heard,
    /// what the voice is to say, and what state that leaves it in.
    pub(crate) fn talk_poll(&mut self, now: u64) {
        while let Some(talk) = &mut self.talk {
            let Some(heard) = talk.ears.as_mut().and_then(|ears| ears.poll(now)) else { break };
            match heard {
                Heard::Words(words) => {
                    talk.last_activity_ns = now;
                    if said::logs_words() {
                        println!("hears: {words}");
                    }
                    self.hears_line(&words);
                }
                Heard::Said(text) => {
                    talk.ears = None;
                    self.talk_said(&text, now);
                }
                Heard::Failed(failure) => {
                    talk.ears = None;
                    self.heard_nothing();
                    self.talk_deaf(&failure);
                }
            }
        }
        // The answer, as far as the model has written it.
        if self.chat.answering() {
            self.talk_answer(false);
        }
        let Some(talk) = &mut self.talk else { return };
        if let Some(v) = &mut self.voice {
            talk.mouth.poll(v, now);
        }
        self.talk_line_follows();
        self.talk_state();
    }

    /// Ends a conversation by voice that is over or quiet, and tells the
    /// window system when the user is there.
    pub(crate) fn talk_housekeeping(&mut self, now: u64) {
        let idle_ns = self.config().idle_timeout_s as u64 * 1_000_000_000;
        let speaking = self.voice.as_ref().is_some_and(Voice::speaking);
        let busy = self.chat.answering() || self.calls_in_flight > 0 || !self.approvals.is_empty();
        let Some(talk) = &mut self.talk else { return };
        let saying = speaking || talk.mouth.busy();
        if saying || busy || talk.ears.is_some() {
            talk.last_activity_ns = now;
        }
        let present = talk.presence.tell(now, speaking);
        let over = talk.ending && !saying && !self.chat.answering();
        let quiet = now.saturating_sub(talk.last_activity_ns) > idle_ns;
        if present {
            self.user_active();
        }
        if over {
            self.end_conversation(None);
        } else if quiet {
            println!("quiet for a while; going to sleep");
            self.end_conversation(None);
        }
    }

    /// The agent was called by its name, with `said` from the call on:
    /// what was asked with it is the first thing the user said.
    pub(crate) fn called(&mut self, said: String) {
        let name = self.config().name;
        // Its name alone wakes it, and it greets.
        if wake::addressed(&said, &name).is_some_and(|asked| !asked.is_empty()) && !self.locked {
            let said = notice::untrusted_line(&said, SAY_MAX);
            println!("user: {}", said::said(&said));
            self.heard_line(&said);
            self.on_wake.push((said, Kind::Users));
        }
        self.wake("its name", true);
        // On the desktop its window shows itself, as if it had been opened.
        self.tell_called();
    }
}
