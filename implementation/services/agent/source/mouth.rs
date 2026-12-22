// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The agent's answer, said aloud by the voice on this computer
//! (`proto::models`, [MODELS](../../../../documentation/MODELS.md)).
//!
//! The voice says a sentence at a time, and makes no sound before it has
//! all of the sentence. So an answer is cut into sentences as the
//! language model writes it (`::agent::sentences`), and each is asked of
//! the voice as soon as it is whole ([`Mouth`]): the agent begins to speak
//! while the rest is still being written.
//!
//! * **A sentence ahead.** The next sentences are asked for while one
//!   sounds ([`AHEAD`]), and their sound is taken as it comes, so that
//!   one follows the other without a gap where the voice is as fast as
//!   speech. The voice says them in the order they were asked for.
//! * **Played by the agent's voice stream** ([`crate::voice::Voice`]),
//!   each sentence whole: the stream is told where one ends, so that it
//!   plays out and does not wait for more of it.
//! * **Stopped at once** ([`Mouth::stop`]): what waits is dropped, and the
//!   voice is told to say no more of what it was asked for (its channels
//!   close).
//! * **Heard as far as it has sounded** ([`Mouth::heard`]): the words of
//!   the answer the voice has come to, which is what the screen shows of
//!   it while it is said, and where its line ends if it is cut off.
//! * **A voice that fails** says nothing of that sentence, and the next
//!   is tried; one that is not there (its models were removed) leaves the
//!   answer in writing alone.

use std::collections::VecDeque;

use ::agent::sentences::{self, SENTENCE_BYTES, Sentences};
use abi::{RawHandle, signals};
use proto::models::{ModelsError, SPEAK_BYTES, Sound, Spoken, models};
use runtime::println;

use crate::voice::{VOICE_RATE, Voice};

// The sentences are cut to what the voice takes.
const _: () = assert!(SENTENCE_BYTES <= SPEAK_BYTES);

/// How many sentences are asked of the voice beyond the one that sounds.
const AHEAD: usize = 2;
/// How long the models service may take to say that it will speak (ns):
/// it answers at once.
const ASK_NS: u64 = 2_000_000_000;
/// After the voice had too many sentences waiting, it is asked again
/// this much later (ns).
const RETRY_NS: u64 = 200_000_000;
/// The pieces of sound taken from one sentence in one round of the
/// agent's loop.
const PIECES: usize = 64;
/// How many sentences of what was said before an answer are remembered with
/// it, and how far ahead of what has sounded the voice was about to say it
/// (frames; half a second).
const BEFORE: usize = 2;
const SOON: usize = VOICE_RATE as usize / 2;

/// A sentence asked of the voice.
struct Saying {
    text: String,
    /// It is of the model's answer, not a line of the agent's own.
    answer: bool,
    spoken: Spoken,
    /// Its sound that has come and is not yet given to the stream, and
    /// whether some was.
    sound: Vec<i16>,
    sounds: bool,
    /// All of its sound has come.
    done: bool,
}

/// The agent's answer being said (see the module's documentation).
#[derive(Default)]
pub(crate) struct Mouth {
    service: Option<models::Client>,
    sentences: Sentences,
    /// Sentences not yet asked of the voice, and whether each is of the
    /// model's answer.
    waiting: VecDeque<(String, bool)>,
    asked: VecDeque<Saying>,
    /// What was given to the stream since this answer began, sentence by
    /// sentence, and a little of what came before: the text, its length in
    /// frames, and whether it is of the answer.
    said: Vec<(String, usize, bool)>,
    /// How much of that has been heard, at the most: a voice that waited
    /// goes on from a little before.
    came: usize,
    retry_at: u64,
    /// This answer was stopped: no more of it is said.
    stopped: bool,
    /// The voice is not there: nothing more is asked of it until
    /// something new is to be said.
    mute: bool,
}

impl Mouth {
    /// An answer begins: what is given from now on is its text.
    pub(crate) fn begin(&mut self) {
        self.sentences = Sentences::default();
        // (The end of what was said before may still sound.)
        self.said.drain(..self.said.len().saturating_sub(BEFORE));
        self.said.iter_mut().for_each(|(.., answer)| *answer = false);
        self.came = 0;
        self.stopped = false;
        self.mute = false;
    }

    /// The answer's text so far (or, with `end`, all of it): its
    /// sentences that are whole by now are to be said.
    pub(crate) fn text(&mut self, text: &str, end: bool) {
        if self.stopped || self.mute {
            return;
        }
        while let Some(sentence) = self.sentences.next(text, end) {
            self.waiting.push_back((sentence, true));
        }
    }

    /// A line of the agent's own, to be said after what waits.
    pub(crate) fn say(&mut self, line: &str) {
        // A voice that was not there is tried again.
        self.mute = false;
        let mut sentences = Sentences::default();
        while let Some(sentence) = sentences.next(line, true) {
            self.waiting.push_back((sentence, false));
        }
    }

    /// Something is still to be said, or its sound still to come.
    pub(crate) fn busy(&self) -> bool {
        !self.waiting.is_empty() || !self.asked.is_empty()
    }

    /// The voice is not there, or this answer was stopped: no more of it
    /// is said.
    pub(crate) fn silent(&self) -> bool {
        self.mute || self.stopped
    }

    /// The voice is not there.
    pub(crate) fn mute(&self) -> bool {
        self.mute
    }

    /// What says that sound has come.
    pub(crate) fn handles(&self) -> Vec<(RawHandle, u32)> {
        self.asked
            .iter()
            .filter(|saying| !saying.done)
            .map(|saying| (saying.spoken.channel().raw(), signals::READABLE | signals::PEER_CLOSED))
            .collect()
    }

    /// When to go on though nothing was signalled.
    pub(crate) fn deadline(&self) -> Option<u64> {
        (!self.waiting.is_empty() && self.asked.len() <= AHEAD && !self.mute).then_some(self.retry_at)
    }

    /// Asks the voice for the sentences that wait, as far ahead as it is
    /// asked.
    fn ask(&mut self, now: u64) {
        while self.asked.len() <= AHEAD && now >= self.retry_at && !self.mute {
            let Some((sentence, _)) = self.waiting.front() else { return };
            if self.service.is_none() {
                self.service = proto::connect(models::NAME).ok().map(models::Client::new);
                if let Some(service) = &self.service {
                    service.set_timeout(ASK_NS);
                }
            }
            let asked = match &self.service {
                Some(service) => Spoken::ask(service, sentence),
                None => Err(proto::models::Failure::new(ModelsError::Engine, "the models service is not there")),
            };
            match asked {
                Ok(spoken) => {
                    let (text, answer) = self.waiting.pop_front().unwrap_or_default();
                    self.asked.push_back(Saying {
                        text,
                        answer,
                        spoken,
                        sound: Vec::new(),
                        sounds: false,
                        done: false,
                    });
                }
                // It has sentences waiting, ours among them: soon.
                Err(failure) if failure.error == ModelsError::Busy => {
                    self.retry_at = now + RETRY_NS;
                    return;
                }
                Err(failure) => {
                    println!("the voice does not speak: {failure}");
                    // The connection may be a dead one: another is made
                    // for the next answer.
                    self.service = None;
                    self.waiting.clear();
                    self.mute = true;
                    return;
                }
            }
        }
    }

    /// Moves the answer along: asks the voice for what waits, takes the
    /// sound that has come, and gives the stream the sentence whose turn
    /// it is.
    pub(crate) fn poll(&mut self, voice: &mut Voice, now: u64) {
        self.ask(now);
        for saying in &mut self.asked {
            for _ in 0..PIECES {
                if saying.done {
                    break;
                }
                match saying.spoken.poll() {
                    Sound::Piece(bytes) => {
                        saying.sound.extend(bytes.as_chunks::<2>().0.iter().map(|s| i16::from_le_bytes(*s)));
                    }
                    Sound::Done => saying.done = true,
                    Sound::Failed(failure) => {
                        println!("the voice could not say a sentence: {failure}");
                        saying.done = true;
                    }
                    Sound::Nothing => break,
                }
            }
        }
        // In order: the first sentence's sound as it comes, and the next
        // once that one is whole.
        while let Some(saying) = self.asked.front_mut() {
            if !saying.sound.is_empty() {
                voice.speak(&saying.sound);
                match self.said.last_mut().filter(|_| saying.sounds) {
                    Some((_, frames, _)) => *frames += saying.sound.len(),
                    None => self.said.push((saying.text.clone(), saying.sound.len(), saying.answer)),
                }
                saying.sounds = true;
                saying.sound.clear();
            }
            if !saying.done {
                break;
            }
            voice.answer_complete();
            self.asked.pop_front();
        }
        self.ask(now);
    }

    /// Says no more: what waits is dropped, and the voice is told to
    /// leave what it was asked for (the caller stops the stream, of which
    /// `unplayed` frames have not played).
    pub(crate) fn stop(&mut self, unplayed: usize) {
        self.heard(unplayed);
        self.waiting.clear();
        self.asked.clear();
        self.stopped = true;
    }

    /// What of this answer has been heard when `unplayed` frames of what
    /// the stream was given have not played: the words the voice has
    /// come to (`::agent::sentences::heard`), or had when it was stopped. A
    /// line of the agent's own takes its time and is no part of it.
    pub(crate) fn heard(&mut self, unplayed: usize) -> String {
        if !self.stopped {
            self.came = self.came.max(self.given().saturating_sub(unplayed));
        }
        self.words(self.came, false)
    }

    /// The words that the voice has said or was about to say when
    /// `unplayed` frames had not played, of whatever it says.
    pub(crate) fn lately(&self, unplayed: usize) -> String {
        self.words((self.given() + SOON).saturating_sub(unplayed), true)
    }

    /// The frames the stream was given of this answer and of lines beside it.
    fn given(&self) -> usize {
        self.said.iter().map(|(_, frames, _)| frames).sum()
    }

    /// The words in the first `frames` of them: of the answer, or of `all`.
    fn words(&self, frames: usize, all: bool) -> String {
        let text = |text: &String, answer: bool| if answer || all { text.clone() } else { String::new() };
        let said: Vec<(String, usize)> =
            self.said.iter().map(|(said, frames, answer)| (text(said, *answer), *frames)).collect();
        let said: Vec<(&str, usize)> = said.iter().map(|(text, frames)| (text.as_str(), *frames)).collect();
        sentences::heard(&said, frames)
    }
}
