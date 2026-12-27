// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `packages::config`.

use super::*;
use crate::keys::SecretKey;

fn key(n: u8) -> PublicKey {
    SecretKey::from_seed(&[n; 32]).public()
}

fn system(name: &str) -> Repository {
    let text = alloc::format!("# {name}\ntitle=The {name} repository\nurl=file:///system/packages\nkey={}\n", key(1));
    system_repository(name, &text).unwrap()
}

fn user(name: &str) -> UserRepository {
    UserRepository {
        name: name.to_string(),
        title: name.to_string(),
        url: Url::parse("https://packages.example.org/veda").unwrap(),
        keys: alloc::vec![key(2)],
        enabled: true,
    }
}

#[test]
fn addresses_are_local_directories_or_web_servers() {
    for (text, shown) in [
        ("file:///system/packages", "file:///system/packages"),
        ("file:///home/user/repo/", "file:///home/user/repo"),
        ("https://packages.vedaos.org/stable/amd64", "https://packages.vedaos.org/stable/amd64"),
        ("http://10.0.2.2:8080/packages", "http://10.0.2.2:8080/packages"),
        ("https://[::1]:8443/x", "https://[::1]:8443/x"),
        ("https://[fe80::1]", "https://[fe80::1]"),
    ] {
        assert_eq!(Url::parse(text).unwrap().to_string(), shown, "{text}");
    }
    for bad in [
        "",
        "ftp://x",
        "file://",
        "file:///",
        "file://relative",
        "file:///a/../b",
        "file:///a//b",
        "file:///home/.private/agent",
        "file:///home/.private",
        "https://",
        "https://user:pw@host/x",
        "https://host/x?y",
        "https://host/#x",
        "https://bad_host/x",
        "https://host:0/x",
        "https://host:99999/x",
        "https://host/a b",
    ] {
        assert!(Url::parse(bad).is_err(), "{bad:?}");
    }
    let image = Url::parse("file:///system/packages").unwrap();
    assert!(image.in_system_image() && !image.is_web());
    assert_eq!(image.join("index.vidx"), "/system/packages/index.vidx");
    assert!(!Url::parse("file:///systemd/x").unwrap().in_system_image());
    let web = Url::parse("https://example.org/r").unwrap();
    assert!(web.is_web() && !web.in_system_image());
    assert_eq!(web.join("index.vidx"), "https://example.org/r/index.vidx");
}

#[test]
fn system_repositories_are_files_of_lines() {
    let r = system("main");
    assert_eq!((r.title.as_str(), r.enabled, r.origin), ("The main repository", true, Origin::System));
    let text = alloc::format!("url=file:///system/packages\nkey={}\nkey={}\nenabled=false\n", key(1), key(3));
    let r = system_repository("two", &text).unwrap();
    assert_eq!((r.title.as_str(), r.keys.len(), r.enabled), ("two", 2, false));
    for (text, why) in [
        (String::from("url=file:///x\n"), "1 to 8 keys"),
        (alloc::format!("key={}\n", key(1)), "gives no url"),
        (alloc::format!("url=file:///x\nurl=file:///y\nkey={}\n", key(1)), "given twice"),
        (alloc::format!("url=file:///x\nkey={}\nkey={}\n", key(1), key(1)), "given twice"),
        (alloc::format!("url=file:///x\nkey={}\ncolour=red\n", key(1)), "has no colour"),
        (String::from("url=file:///x\nkey=ed25519:AAAA\n"), "not a public key"),
        (alloc::format!("url=file:///x\nkey={}\nenabled=yes\n", key(1)), "true or false"),
    ] {
        let e = system_repository("main", &text).unwrap_err();
        assert!(e.to_string().contains(why), "{text}: {e}");
    }
    assert!(system_repository("Main", &alloc::format!("url=file:///x\nkey={}\n", key(1))).is_err());
}

#[test]
fn the_user_adds_to_what_the_image_has() {
    let image = alloc::vec![system("system")];
    let mut config = UserConfig::new();
    config.add(user("extra"), &image).unwrap();
    assert_eq!(config.add(user("extra"), &image), Err(ConfigError::Exists(String::from("extra"))));
    assert_eq!(config.add(user("system"), &image), Err(ConfigError::Exists(String::from("system"))));
    config.set_enabled("system", false, &image).unwrap();
    let (merged, shadowed) = merge(image.clone(), &config);
    let names: Vec<(&str, bool, Origin)> = merged.iter().map(|r| (r.name.as_str(), r.enabled, r.origin)).collect();
    assert_eq!(names, [("system", false, Origin::System), ("extra", true, Origin::User)]);
    assert!(shadowed.is_empty());
    // Enabling it again keeps nothing: the image's word stands.
    config.set_enabled("system", true, &image).unwrap();
    assert!(config.disabled.is_empty() && config.enabled.is_empty());
    assert_eq!(config.remove("system", &image), Err(ConfigError::SystemRepository(String::from("system"))));
    config.remove("extra", &image).unwrap();
    assert_eq!(config.remove("extra", &image), Err(ConfigError::NotFound(String::from("extra"))));
    assert_eq!(config.set_enabled("nothing", true, &image), Err(ConfigError::NotFound(String::from("nothing"))));
}

#[test]
fn a_newer_image_keeps_its_names() {
    // The user added "extra"; a newer image has a repository of that
    // name: the image's is used, the user's left out and said to be.
    let mut config = UserConfig::new();
    config.add(user("extra"), &[]).unwrap();
    config.set_enabled("gone", false, &[system("gone")]).unwrap();
    let (merged, shadowed) = merge(alloc::vec![system("extra"), system("system")], &config);
    let names: Vec<(&str, Origin)> = merged.iter().map(|r| (r.name.as_str(), r.origin)).collect();
    assert_eq!(names, [("extra", Origin::System), ("system", Origin::System)]);
    assert_eq!(shadowed, ["extra"]);
    // What the user changed of a repository the image no longer has
    // changes nothing.
    assert!(merged.iter().all(|r| r.enabled));
}

/// An address may hold what JSON writes with an escape: the
/// configuration the service wrote is still one it can read.
#[test]
fn an_address_json_escapes_reads_back() {
    let mut config = UserConfig::new();
    let mut repository = user("extra");
    repository.url = Url::parse("https://packages.example.org/a\"b").unwrap();
    config.add(repository, &[]).unwrap();
    assert_eq!(UserConfig::parse(&config.to_bytes()).unwrap(), config);
}

#[test]
fn the_users_configuration_is_checked_when_read_back() {
    let mut config = UserConfig::new();
    config.add(user("extra"), &[]).unwrap();
    let bytes = config.to_bytes();
    assert_eq!(UserConfig::parse(&bytes).unwrap(), config);
    let text = String::from_utf8(bytes).unwrap();
    for bad in [
        text.replace("\"format\":1", "\"format\":2"),
        text.replace("\"name\":\"extra\"", "\"name\":\"Extra\""),
        text.replace("https://packages.example.org/veda", "ftp://x"),
        text.replace("\"enabled\":[]", "\"enabled\":[],\"mirrors\":[]"),
    ] {
        assert!(UserConfig::parse(bad.as_bytes()).is_err(), "{bad}");
    }
    let mut twice = config.clone();
    twice.added.push(user("extra"));
    assert!(UserConfig::parse(&twice.to_bytes()).is_err());
}
