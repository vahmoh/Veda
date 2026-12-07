// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! A large file read as it arrives, which goes on from where it stopped.
//!
//! NVIDIA's installer is some four hundred megabytes, more than the
//! service holds in memory and more than many connections carry in one
//! go. [`Download`] reads it through `std::io::Read`, for the installer's
//! reader to unpack as it comes, and behind that:
//!
//! - **goes on** when the connection fails or the server stops sending:
//!   it asks the server again for what follows the bytes it has
//!   ([`Origin::open`]), a few times in a row and each after a longer
//!   pause, the count starting again whenever bytes arrive. Nothing is
//!   fetched twice, and nothing is skipped: a server that cannot send the
//!   rest of a file ends the download.
//! - **takes only what was published**: never more bytes than the file's
//!   published size, and a server that offers a file of another size is
//!   refused before a byte of it is used.
//! - **computes the SHA-256** of what it hands out, as it hands it out:
//!   [`Download::verified`] says at the end whether the whole file, to
//!   its last byte, is the one that was published. Until then what was
//!   read is unverified, and its reader treats it so.

use std::io;

use sha2::{Digest, Sha256};

/// How many times in a row a download is taken up again without a byte
/// arriving in between.
pub const TRIES: u32 = 6;

/// Why bytes did not come.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    /// In words, for people.
    pub what: String,
    /// Asking again will not help: the server has no such file, or does
    /// not send the rest of one.
    pub lasting: bool,
}

impl Problem {
    /// One that may pass: the connection failed, the server was slow.
    pub fn passing(what: impl Into<String>) -> Problem {
        Problem { what: what.into(), lasting: false }
    }

    /// One that will not.
    pub fn lasting(what: impl Into<String>) -> Problem {
        Problem { what: what.into(), lasting: true }
    }
}

/// Where a file is fetched from.
pub trait Origin {
    type Body: Body;

    /// Asks for the file from its byte `from` on.
    fn open(&mut self, from: u64) -> Result<Self::Body, Problem>;

    /// Waits before asking again, for the `attempt`-th time in a row
    /// (from 1).
    fn pause(&mut self, attempt: u32);
}

/// A file being sent, from some byte on.
pub trait Body {
    /// How many bytes are to come, where the server said.
    fn length(&self) -> Option<u64>;

    /// Some of them; `Ok(0)` when the server has sent all it will.
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, Problem>;
}

/// A file of `size` bytes being fetched from an [`Origin`].
pub struct Download<O: Origin, T: FnMut(u64)> {
    origin: O,
    body: Option<O::Body>,
    size: u64,
    taken: u64,
    hash: Sha256,
    /// Times in a row it was taken up again with no byte since.
    tries: u32,
    /// Why it ended, if it did before its end.
    problem: Option<String>,
    /// Told how many bytes have arrived, as they do.
    told: T,
}

impl<O: Origin, T: FnMut(u64)> Download<O, T> {
    /// A download of a file published with `size` bytes; `told` hears how
    /// many have arrived.
    pub fn new(origin: O, size: u64, told: T) -> Download<O, T> {
        Download { origin, body: None, size, taken: 0, hash: Sha256::new(), tries: 0, problem: None, told }
    }

    /// A download that goes on from an earlier one: the file's first
    /// `taken` bytes are kept already, and `hash` is the SHA-256 of them
    /// so far, which whoever kept them computed by reading them back. The
    /// server is asked for what follows, and [`Download::verified`]
    /// speaks of the whole file all the same.
    pub fn resumed(origin: O, size: u64, taken: u64, hash: Sha256, told: T) -> Download<O, T> {
        Download { origin, body: None, size, taken: taken.min(size), hash, tries: 0, problem: None, told }
    }

    /// The bytes that have arrived.
    pub fn taken(&self) -> u64 {
        self.taken
    }

    /// Why the download ended before the file did, in words; `None` if it
    /// did not.
    pub fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }

    /// Takes note of `problem` and waits before another try, or ends the
    /// download for good if it is lasting or one too many.
    fn failed(&mut self, problem: Problem) -> io::Result<()> {
        self.body = None;
        if problem.lasting || self.tries >= TRIES {
            self.problem = Some(problem.what.clone());
            return Err(io::Error::other(problem.what));
        }
        self.tries += 1;
        self.origin.pause(self.tries);
        Ok(())
    }

    /// Reads to the file's end what its reader left unread (an archive
    /// ends before its file does), then says whether all of it is the
    /// file published with `sha256`: `Err` in words otherwise.
    pub fn verified(mut self, sha256: &[u8; 32]) -> Result<(), String> {
        let mut rest = [0u8; 16 * 1024];
        loop {
            match io::Read::read(&mut self, &mut rest) {
                Ok(0) => break,
                Ok(_) => {}
                Err(e) => return Err(e.to_string()),
            }
        }
        if self.taken != self.size {
            return Err(format!("{} bytes arrived of {}", self.taken, self.size));
        }
        if self.hash.finalize().as_slice() != sha256 {
            return Err("its SHA-256 is not the one published".into());
        }
        Ok(())
    }
}

impl<O: Origin, T: FnMut(u64)> io::Read for Download<O, T> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if let Some(problem) = &self.problem {
            return Err(io::Error::other(problem.clone()));
        }
        let left = self.size - self.taken;
        let room = buf.len().min(usize::try_from(left).unwrap_or(usize::MAX));
        let Some(buf) = buf.get_mut(..room).filter(|buf| !buf.is_empty()) else { return Ok(0) };
        loop {
            let mut body = match self.body.take() {
                Some(body) => body,
                None => match self.origin.open(self.taken) {
                    // A file of another size is another file.
                    Ok(body) if body.length().is_some_and(|length| length != left) => {
                        self.failed(Problem::lasting(
                            "the file the server offers is not the size of the one published",
                        ))?;
                        continue;
                    }
                    Ok(body) => body,
                    Err(problem) => {
                        self.failed(problem)?;
                        continue;
                    }
                },
            };
            match body.read(buf) {
                Ok(0) => self.failed(Problem::passing("the server ended the file early"))?,
                Ok(n) => {
                    let n = n.min(buf.len());
                    self.body = Some(body);
                    self.tries = 0;
                    self.taken += n as u64;
                    self.hash.update(buf.get(..n).unwrap_or_default());
                    (self.told)(self.taken);
                    return Ok(n);
                }
                Err(problem) => self.failed(problem)?,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::io::Read;
    use std::rc::Rc;

    use super::*;

    /// What a server does with one request.
    #[derive(Clone)]
    enum Answer {
        /// Sends the rest of the file, but at most this many bytes of it
        /// before the connection fails.
        Sends(usize),
        /// Says the file is this long, whatever it has.
        Claims(u64),
        /// Does not say how long the file is, and ends it early.
        Ends(usize),
        Refuses(Problem),
    }

    /// A server with a file, a script of answers (the last repeats), and a
    /// note of what it was asked.
    struct Server {
        file: Vec<u8>,
        answers: Vec<Answer>,
        asked: Rc<RefCell<Vec<u64>>>,
        pauses: Rc<RefCell<Vec<u32>>>,
    }

    struct Sending {
        bytes: Vec<u8>,
        at: usize,
        /// Bytes it sends before failing.
        cut: usize,
        length: Option<u64>,
        fails: bool,
    }

    impl Body for Sending {
        fn length(&self) -> Option<u64> {
            self.length
        }

        fn read(&mut self, buf: &mut [u8]) -> Result<usize, Problem> {
            let end = self.bytes.len().min(self.cut);
            if self.at >= end {
                return if self.fails && self.at < self.bytes.len() {
                    Err(Problem::passing("the connection was reset"))
                } else {
                    Ok(0)
                };
            }
            // Seven bytes at a time: reads do not line up with anything.
            let n = buf.len().min(7).min(end - self.at);
            buf[..n].copy_from_slice(&self.bytes[self.at..self.at + n]);
            self.at += n;
            Ok(n)
        }
    }

    impl Origin for Server {
        type Body = Sending;

        fn open(&mut self, from: u64) -> Result<Sending, Problem> {
            let n = self.asked.borrow().len();
            self.asked.borrow_mut().push(from);
            let answer = self.answers.get(n).or(self.answers.last()).cloned().unwrap_or(Answer::Sends(usize::MAX));
            let bytes = self.file[from as usize..].to_vec();
            let length = Some(bytes.len() as u64);
            match answer {
                Answer::Sends(cut) => Ok(Sending { bytes, at: 0, cut, length, fails: true }),
                Answer::Claims(length) => {
                    Ok(Sending { bytes, at: 0, cut: usize::MAX, length: Some(length), fails: false })
                }
                Answer::Ends(cut) => Ok(Sending { bytes, at: 0, cut, length: None, fails: false }),
                Answer::Refuses(problem) => Err(problem),
            }
        }

        fn pause(&mut self, attempt: u32) {
            self.pauses.borrow_mut().push(attempt);
        }
    }

    fn file() -> Vec<u8> {
        (0..10_000u32).map(|i| (i * 31 % 251) as u8).collect()
    }

    fn sha256(bytes: &[u8]) -> [u8; 32] {
        Sha256::digest(bytes).into()
    }

    type Notes = (Rc<RefCell<Vec<u64>>>, Rc<RefCell<Vec<u32>>>);

    /// Fetches the file from a server that answers as scripted: what
    /// arrived and how it ended, and what the server was asked.
    fn fetch(answers: Vec<Answer>, size: u64) -> (Vec<u8>, Result<(), String>, Notes) {
        let (asked, pauses) = (Rc::new(RefCell::new(Vec::new())), Rc::new(RefCell::new(Vec::new())));
        let server = Server { file: file(), answers, asked: asked.clone(), pauses: pauses.clone() };
        let mut told = 0;
        let mut download = Download::new(server, size, |done| {
            assert!(done > told, "progress goes forward");
            told = done;
        });
        let mut arrived = Vec::new();
        let read = download.read_to_end(&mut arrived).map(|_| ()).map_err(|e| e.to_string());
        let ended = read.and_then(|()| download.verified(&sha256(&file())));
        (arrived, ended, (asked, pauses))
    }

    #[test]
    fn a_file_arrives_whole_and_verified() {
        let (arrived, ended, (asked, pauses)) = fetch(vec![Answer::Sends(usize::MAX)], 10_000);
        assert_eq!((arrived, ended), (file(), Ok(())));
        assert_eq!((asked.borrow().as_slice(), pauses.borrow().len()), (&[0][..], 0));
    }

    #[test]
    fn a_download_cut_short_goes_on_where_it_stopped() {
        // The connection fails after 3 000 bytes, then after 10 more, then
        // the server refuses once, then sends the rest.
        let answers = vec![
            Answer::Sends(3_000),
            Answer::Sends(10),
            Answer::Refuses(Problem::passing("no route")),
            Answer::Sends(usize::MAX),
        ];
        let (arrived, ended, (asked, pauses)) = fetch(answers, 10_000);
        assert_eq!((arrived, ended), (file(), Ok(())));
        assert_eq!(asked.borrow().as_slice(), &[0, 3_000, 3_010, 3_010]);
        // The count of tries starts again when bytes arrive.
        assert_eq!(pauses.borrow().as_slice(), &[1, 1, 2]);
    }

    #[test]
    fn a_download_goes_on_from_what_an_earlier_one_kept() {
        let (asked, pauses) = (Rc::new(RefCell::new(Vec::new())), Rc::new(RefCell::new(Vec::new())));
        let server = Server { file: file(), answers: vec![Answer::Sends(usize::MAX)], asked: asked.clone(), pauses };
        let mut kept = Sha256::new();
        kept.update(&file()[..6_000]);
        let mut download = Download::resumed(server, 10_000, 6_000, kept, |_| {});
        assert_eq!(download.taken(), 6_000);
        let mut arrived = Vec::new();
        assert_eq!(download.read_to_end(&mut arrived).ok(), Some(4_000));
        assert_eq!(arrived, file()[6_000..]);
        assert_eq!(download.verified(&sha256(&file())), Ok(()));
        assert_eq!(asked.borrow().as_slice(), &[6_000]);
        // Kept bytes that are not the file's are found out at the end.
        let server = Server { file: file(), answers: vec![], asked, pauses: Rc::default() };
        let mut download = Download::resumed(server, 10_000, 6_000, Sha256::new(), |_| {});
        assert!(download.read_to_end(&mut Vec::new()).is_ok());
        assert_eq!(download.verified(&sha256(&file())), Err("its SHA-256 is not the one published".into()));
    }

    #[test]
    fn a_server_that_ends_early_is_asked_for_the_rest() {
        let (arrived, ended, (asked, _)) = fetch(vec![Answer::Ends(4_000), Answer::Sends(usize::MAX)], 10_000);
        assert_eq!((arrived, ended), (file(), Ok(())));
        assert_eq!(asked.borrow().as_slice(), &[0, 4_000]);
    }

    #[test]
    fn a_download_that_gets_nowhere_ends() {
        let (arrived, ended, (asked, pauses)) = fetch(vec![Answer::Sends(100), Answer::Sends(0)], 10_000);
        assert_eq!(arrived.len(), 100);
        assert_eq!(ended, Err("the connection was reset".to_string()));
        assert_eq!(asked.borrow().len() as u32, 1 + TRIES);
        assert_eq!(pauses.borrow().len() as u32, TRIES);
        // What will not pass is not tried again.
        let (arrived, ended, (asked, pauses)) =
            fetch(vec![Answer::Refuses(Problem::lasting("the server answered 404"))], 10_000);
        assert!(arrived.is_empty());
        assert_eq!(ended, Err("the server answered 404".to_string()));
        assert_eq!((asked.borrow().len(), pauses.borrow().len()), (1, 0));
    }

    #[test]
    fn only_the_file_that_was_published_is_taken() {
        // A server that offers a file of another size.
        let (arrived, ended, _) = fetch(vec![Answer::Claims(12_000)], 10_000);
        assert!(arrived.is_empty());
        assert!(ended.is_err_and(|e| e.contains("not the size")));
        // A file published larger than the server has.
        let (_, ended, _) = fetch(vec![Answer::Ends(usize::MAX)], 10_001);
        assert!(ended.is_err());
        // The right size, and another file's bytes.
        let server = Server {
            file: file(),
            answers: vec![Answer::Sends(usize::MAX)],
            asked: Rc::default(),
            pauses: Rc::default(),
        };
        let download = Download::new(server, 10_000, |_| {});
        assert_eq!(download.verified(&[0; 32]), Err("its SHA-256 is not the one published".to_string()));
        // Never more than was published, whatever the server would send.
        let server = Server {
            file: file(),
            answers: vec![Answer::Ends(usize::MAX)],
            asked: Rc::default(),
            pauses: Rc::default(),
        };
        let mut download = Download::new(server, 5_000, |_| {});
        let mut arrived = Vec::new();
        assert_eq!(download.read_to_end(&mut arrived).ok(), Some(5_000));
        assert_eq!(arrived, file()[..5_000]);
    }

    #[test]
    fn what_a_reader_left_unread_is_verified_too() {
        let server = Server {
            file: file(),
            answers: vec![Answer::Sends(6_000), Answer::Sends(usize::MAX)],
            asked: Rc::default(),
            pauses: Rc::default(),
        };
        let mut download = Download::new(server, 10_000, |_| {});
        let mut head = [0u8; 1_000];
        download.read_exact(&mut head).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(download.taken(), 1_000);
        assert_eq!(download.verified(&sha256(&file())), Ok(()));
    }
}
