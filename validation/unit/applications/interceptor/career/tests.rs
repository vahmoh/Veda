// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `interceptor::career`.

use super::*;
use crate::world::World;

#[test]
fn stars_follow_the_time() {
    let m = &MISSIONS[0];
    let fast = Outcome::new(Ending::Busted, 50.0, 3, 0.1, 50.0, m.stars);
    let slow = Outcome::new(Ending::TakenDown, 100.0, 8, 0.5, 50.0, m.stars);
    let later = Outcome::new(Ending::TakenDown, 300.0, 8, 0.5, 50.0, m.stars);
    let lost = Outcome::new(Ending::Escaped, 80.0, 2, 0.5, 50.0, m.stars);
    assert_eq!([fast.stars, slow.stars, later.stars, lost.stars], [3, 2, 1, 0]);
    assert!(fast.score > slow.score && slow.score > later.score && later.score > lost.score);
}

#[test]
fn a_save_reads_back_and_opens_missions() {
    let mut save = Save::default();
    assert!(save.unlocked(0) && !save.unlocked(1));
    let o = Outcome::new(Ending::Busted, 70.0, 2, 0.2, 40.0, MISSIONS[0].stars);
    assert!(save.record(0, &o));
    // A worse result is not kept.
    assert!(!save.record(0, &Outcome::new(Ending::TakenDown, 200.0, 2, 0.2, 40.0, MISSIONS[0].stars)));
    save.settings.units = Units::Mph;
    save.settings.view = View::Bonnet;
    save.settings.music = 0.25;
    save.settings.stats = Stats::Off;
    save.settings.fullscreen = false;
    let back = Save::parse(&save.to_text());
    assert_eq!(back.best[0].map(|b| b.stars), Some(2));
    assert_eq!(back.settings, save.settings);
    // A save from before shows the frame rate unless it showed the
    // statistics, and starts full screen.
    let old = Save::parse("stats off\nfullscreen off\n").settings;
    assert_eq!((old.stats, old.fullscreen), (Stats::Fps, true));
    assert_eq!(Save::parse("stats on\n").settings.stats, Stats::Detailed);
    assert!(back.unlocked(1) && !back.unlocked(2));
    // Garbage is ignored: a volume that is not a number among it.
    let odd = Save::parse("mission 99 3 1 1\nmission 1 7 10 10\neffects loud\nunits furlongs\n");
    assert_eq!(odd, Save::default());
    for v in ["nan", "NaN", "inf", "-infinity"] {
        let s = Save::parse(&format!("effects {v}\nmusic {v}\n")).settings;
        assert_eq!((s.effects, s.music), (Settings::default().effects, Settings::default().music), "{v}");
    }
    assert_eq!(Save::parse("music 7\neffects -1\n").settings.music, 1.0);
}

#[test]
fn missions_start_on_their_roads() {
    let world = World::new();
    let road = &world.road;
    for section in [Section::City, Section::Hills, Section::Tunnel, Section::Coast, Section::Bridge, Section::Port] {
        let len = road.samples().iter().filter(|x| x.section == section).count() as f32 * road.spacing();
        std::println!("{section:?}: from {:.0} m, {len:.0} m long", section_start(road, section));
    }
    for m in &MISSIONS {
        let s = road.wrap(section_start(road, m.section) + m.at);
        std::println!("{}: starts at {s:.0} m ({:?})", m.name, road.at(s).section);
        assert!(m.stars[0] < m.stars[1]);
    }
    assert_eq!((clock(65.34), minutes(65.94)), (String::from("1:05.3"), String::from("1:05")));
}
