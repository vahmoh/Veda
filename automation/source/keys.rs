// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Keys for language model services in a system image, for development and
//! testing: `--anthropic-key FILE` and `--openai-key FILE` have the agent
//! know the key that FILE holds from the first start (`agent::keys`), on a
//! live system too, which keeps nothing that is typed in Settings.
//!
//! In the running system the agent alone reads it. But the image is not
//! encrypted: whoever has it has the key, as does whoever has a stick it
//! was written to or a disk it was installed on. So:
//!
//! * Only an option puts a key in an image, for that build alone. None is
//!   looked for in the environment or in a usual place: no image has a key
//!   that its builder forgot about.
//! * The option names a file, as a command line is no place for a secret:
//!   other programs see it, and the shell keeps it.
//! * The build says each time that the image has the key, and never what
//!   it is, and the images it writes are for their user alone to read
//!   ([`Keys::guard`]).

use std::path::{Path, PathBuf};

use ::agent::keys;
use ::agent::think::Service;

use crate::util::{self, Result};

/// The keys an image is to have: the file that holds each service's, if
/// one was named, in the order of [`Service::ALL`].
#[derive(Clone, Default)]
pub struct Keys([Option<PathBuf>; Service::ALL.len()]);

/// The option that names the file with `service`'s key.
fn option(service: Service) -> String {
    format!("--{}-key", service.id())
}

/// Where the file at `path` of the running system is in the image.
fn in_image(path: &str) -> &str {
    path.strip_prefix("/system/").unwrap_or(path)
}

/// The key that `file` holds for `service`, or what is wrong, which never
/// says what is in the file.
fn key_in(service: Service, file: &Path) -> Result<String> {
    let option = option(service);
    let text = std::fs::read_to_string(file).map_err(|e| match file.to_str() {
        // (What is no path is not shown: it may be the key.)
        Some(given) if service.valid_key(given) && !given.contains('/') => {
            format!("{option} takes the name of a file that holds the key, not the key: there is no such file here")
        }
        _ => format!("{option}: reading {}: {e}", file.display()),
    })?;
    keys::read(service, &text).ok_or_else(|| {
        format!("{option}: {} holds no key: the key alone is expected in it, on one line", file.display())
    })
}

impl Keys {
    /// The image is to have the key for `service` that `file` holds.
    pub fn set(&mut self, service: Service, file: PathBuf) {
        self.0[service as usize] = Some(file);
    }

    /// The services whose keys the image is to have.
    fn given(&self) -> impl Iterator<Item = Service> {
        Service::ALL.into_iter().filter(|&s| self.0[s as usize].is_some())
    }

    /// Those services by their names; `None` if there are none.
    pub fn named(&self) -> Option<String> {
        let named: Vec<_> = self.given().map(|s| s.name()).collect();
        (!named.is_empty()).then(|| named.join(" and "))
    }

    /// The options another command needs for an image with the same keys,
    /// after its own words: a blank before each, and `FILE` for the file.
    pub fn options(&self) -> String {
        self.given().map(|s| format!(" {} FILE", option(s))).collect()
    }

    /// The image's files with them, and the key nobody made, which the tests
    /// have the agent take for one of them ([`keys::TESTS`]).
    pub fn image_files(&self) -> Result<Vec<(String, Vec<u8>)>> {
        let folder = in_image(keys::WITH_SYSTEM);
        let tests = format!("{folder}/{}/{}", keys::TESTS, keys::file(Service::Anthropic));
        let mut files = vec![(tests, keys::TESTS_KEY.as_bytes().to_vec())];
        for service in Service::ALL {
            if let Some(file) = &self.0[service as usize] {
                files.push((format!("{folder}/{}", keys::file(service)), key_in(service, file)?.into_bytes()));
            }
        }
        Ok(files)
    }

    /// Held while an image is written: what has a key in it is made for this
    /// user alone to read.
    pub fn guard(&self) -> Option<util::Private> {
        self.named().map(|_| util::Private::begin())
    }

    /// Says that the image has them.
    pub fn say(&self) {
        if let Some(named) = self.named() {
            util::status(
                "Note",
                format!(
                    "the image holds your key for {named}, and is not encrypted: whoever has the image, a stick \
                     it is written to or a disk it is installed on has the key"
                ),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "sk-made-up-0123456789-abcdefghij";

    /// A directory of the test's own, gone with it.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Folder {
            let dir = std::env::temp_dir().join(format!("automation-keys-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            Folder(dir)
        }

        fn with(&self, name: &str, text: &str) -> PathBuf {
            std::fs::write(self.0.join(name), text).unwrap();
            self.0.join(name)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// The build puts a key where the agent looks for it, as it reads it.
    #[test]
    fn a_key_goes_where_the_agent_looks_for_it() {
        let folder = Folder::new("where");
        let mut given = Keys::default();
        assert!(given.named().is_none() && given.guard().is_none() && given.options().is_empty());
        // Without one, an image has the tests' alone, which the agent takes
        // for none that came with the system unless it is told to.
        let tests = keys::folder(Some(keys::TESTS)).unwrap();
        let usual = keys::folder(None).unwrap();
        let without = given.image_files().unwrap();
        assert_eq!(without.len(), 1);
        assert!(tests.starts_with(&usual) && without[0].0.starts_with(in_image(&tests)));

        given.set(Service::OpenAi, folder.with("openai", &format!("{KEY}-2\n")));
        assert_eq!(given.named().as_deref(), Some("OpenAI"));
        given.set(Service::Anthropic, folder.with("anthropic", &format!("{KEY}\n")));
        assert_eq!(given.named().as_deref(), Some("Anthropic and OpenAI"));
        assert_eq!(given.options(), " --anthropic-key FILE --openai-key FILE");
        let files = given.image_files().unwrap();
        assert_eq!(files.len(), 3);
        for (service, key) in [(Service::Anthropic, KEY.to_string()), (Service::OpenAi, format!("{KEY}-2"))] {
            let path = format!("{usual}/{}", keys::file(service));
            let (_, data) = files.iter().find(|(at, _)| at == in_image(&path)).expect(&path);
            let text = std::str::from_utf8(data).unwrap();
            assert_eq!(keys::counts(service, None, Some(text)), Some(key));
        }
    }

    /// What is wrong is said with the option and the file, and without what
    /// may be a key.
    #[test]
    fn what_is_no_key_is_refused_and_not_shown() {
        let folder = Folder::new("refused");
        let refused = |file: PathBuf| {
            let mut given = Keys::default();
            given.set(Service::Anthropic, file);
            given.image_files().unwrap_err()
        };
        let error = refused(folder.0.join("absent"));
        assert!(error.starts_with("--anthropic-key: reading ") && error.contains("absent"), "{error}");
        for text in ["", "short", &format!("export ANTHROPIC_API_KEY={KEY}"), &format!("{KEY}\n{KEY}\n")] {
            let error = refused(folder.with("wrong", text));
            assert!(error.contains("wrong holds no key") && !error.contains(KEY), "{error}");
        }
        // The key itself, where its file's name belongs.
        let error = refused(PathBuf::from(KEY));
        assert!(error.contains("not the key") && !error.contains(KEY), "{error}");
    }

    /// What is written while an image with a key is, others cannot read.
    #[test]
    fn an_image_with_a_key_is_its_users_alone() {
        use std::os::unix::fs::PermissionsExt;
        let folder = Folder::new("guard");
        let mut given = Keys::default();
        given.set(Service::Anthropic, folder.with("key", KEY));
        let [part, image] = ["part", "image"].map(|name| folder.0.join(name));
        // Of an earlier build without a key, which anyone may read.
        for file in [&part, &image] {
            std::fs::write(file, b"without").unwrap();
            std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o644)).unwrap();
        }
        {
            let _guard = given.guard();
            util::write_atomically(&part, b"with a key").unwrap();
            let mut pieces = crate::image::pieces::Pieces::new(10);
            pieces.put(0, &b"with a key"[..]);
            pieces.write(&image).unwrap();
        }
        for file in [&part, &image] {
            let mode = std::fs::metadata(file).unwrap().permissions().mode();
            assert_eq!((std::fs::read(file).unwrap().as_slice(), mode & 0o777), (&b"with a key"[..], 0o600));
        }
    }
}
