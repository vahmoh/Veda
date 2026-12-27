// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `interceptor::session`.

use super::*;
use crate::game::STEP;

fn world() -> Arc<World> {
    Arc::new(World::new())
}

#[test]
fn a_mission_counts_down_then_chases_to_a_result() {
    let mut s = Session::new(world(), Mode::Career(0));
    assert!(matches!(s.phase, Phase::Countdown(_)));
    // The cars wait through the countdown, beeping each second.
    let start = s.game.player().vehicle.pos;
    for _ in 0..(COUNTDOWN / STEP) as usize + 2 {
        s.update(STEP);
    }
    assert_eq!(s.phase, Phase::Driving);
    let cues = s.take_cues();
    let beeps = cues.iter().filter(|c| matches!(c, Cue::Count { .. })).count();
    assert_eq!(beeps, 4, "{cues:?}");
    assert!(s.game.player().vehicle.pos.distance(start) < 0.5);
    // The computer drives the player's car after the suspect.
    let target = s.chase.map(|c| c.suspect);
    s.game.set_autopilot(true, target);
    let mut t = 0.0;
    while s.outcome.is_none() && t < 400.0 {
        s.update(1.0 / 30.0);
        t += 1.0 / 30.0;
    }
    let o = s.outcome.expect("the chase never ended");
    std::println!("{o:?}");
    assert!(o.ending.caught(), "{o:?}");
    assert!(matches!(s.phase, Phase::Over(_)));
}

#[test]
fn a_chase_goes_the_same_whatever_the_frames() {
    // The first mission, the computer at the wheel from the countdown:
    // the cars, their drivers and the chase all step at a fixed rate,
    // so frames of any lengths, stalls the game does not catch up on
    // included, play the same chase to the same end.
    let world = world();
    let play = |dts: &dyn Fn(usize) -> f32| {
        let mut s = Session::new(world.clone(), Mode::Career(0));
        let target = s.chase.map(|c| c.suspect);
        s.game.set_autopilot(true, target);
        let (mut i, mut t) = (0, 0.0);
        while s.outcome.is_none() && t < 600.0 {
            let dt = dts(i);
            s.update(dt);
            s.frame(dt);
            (i, t) = (i + 1, t + dt);
        }
        s.outcome.expect("the chase never ended")
    };
    let mut rng = Pcg32::seed_from_u64(11);
    let uneven: Vec<f32> = (0..4096).map(|_| rng.random_range(0.008..0.040)).collect();
    let first = play(&|_| 1.0 / 60.0);
    std::println!("{first:?}");
    // The chase verification/ui/interceptor.vts plays in Veda, the
    // computer taking the wheel during the countdown: the same there
    // (libm's float functions on every target), to its last tenth.
    assert_eq!(
        (first.ending, career::clock(first.time), first.hits),
        (Ending::TakenDown, String::from("1:52.1"), 6),
        "the script's chase ended otherwise: {first:?}"
    );
    assert_eq!(play(&|_| 1.0 / 40.0), first);
    assert_eq!(play(&|i| uneven[i % uneven.len()]), first);
    assert_eq!(play(&|i| if i % 120 == 119 { 0.25 } else { 1.0 / 60.0 }), first);
}

#[test]
fn a_patrol_goes_the_same_whatever_the_frames() {
    // Dispatch's call comes, and its chase ends, at the same step of
    // the game however the frames fall: the patrol's timers follow the
    // game's steps, not the frames.
    let world = world();
    let play = |dts: &dyn Fn(usize) -> f32| {
        let mut s = Session::new(world.clone(), Mode::Patrol { time: TimeOfDay::Day, weather: Weather::Clear });
        s.game.set_autopilot(true, None);
        let (mut i, mut t) = (0, 0.0);
        while s.arrests + s.escapes == 0 && t < 600.0 {
            let dt = dts(i);
            s.update(dt);
            s.frame(dt);
            (i, t) = (i + 1, t + dt);
        }
        let c = s.chase.expect("dispatch never called");
        (c.state, c.time, c.hits, c.gap, s.arrests)
    };
    let mut rng = Pcg32::seed_from_u64(5);
    let uneven: Vec<f32> = (0..4096).map(|_| rng.random_range(0.008..0.040)).collect();
    let first = play(&|_| 1.0 / 60.0);
    std::println!("{first:?}");
    // Frames that do not divide the time to the call, uneven ones, and
    // stalls the game does not catch up on.
    assert_eq!(play(&|_| 0.07), first);
    assert_eq!(play(&|i| uneven[i % uneven.len()]), first);
    assert_eq!(play(&|i| if i % 50 == 49 { 0.25 } else { 1.0 / 60.0 }), first);
}

#[test]
fn backup_joins_the_chase() {
    // "Most Wanted": two units behind the player, in its lanes.
    let s = Session::new(world(), Mode::Career(7));
    let suspect = s.chase.unwrap().suspect;
    let units: Vec<&Car> =
        s.game.cars.iter().filter(|c| matches!(c.role, Role::Police(p) if p.target == suspect)).collect();
    assert_eq!(units.len(), 2);
    let player = s.game.player().place(&s.game.world).0;
    for u in &units {
        let (at, lateral) = u.place(&s.game.world);
        assert!(u.siren && s.game.world.road.delta(at, player) > 15.0 && lateral > 1.0, "{at} {lateral}");
    }
    assert!((units[0].place(&s.game.world).1 - units[1].place(&s.game.world).1).abs() > 2.0);
}

#[test]
fn dispatch_calls_on_patrol() {
    let mut s = Session::new(world(), Mode::Patrol { time: TimeOfDay::Day, weather: Weather::Clear });
    assert!(s.chase.is_none());
    for _ in 0..(14.0 * 30.0) as usize {
        s.update(1.0 / 30.0);
    }
    let chase = s.chase.expect("no call came");
    assert!(chase.on());
    let (text, _) = s.radio.clone().unwrap();
    assert!(text.starts_with("All units"), "{text}");
    let suspect = s.game.car(chase.suspect).expect("the suspect");
    assert!(suspect.vehicle.pos.distance(s.game.player().vehicle.pos) > 100.0);
}

#[test]
fn the_showcase_films_a_chase_and_starts_another() {
    let mut s = Session::new(world(), Mode::Showcase);
    let first = s.chase.unwrap().suspect;
    let mut eyes = Vec::new();
    for _ in 0..(40.0 * 30.0) as usize {
        s.update(1.0 / 30.0);
        s.frame(1.0 / 30.0);
        eyes.push(s.game.camera.eye);
        assert!(s.game.camera.eye.is_finite());
    }
    // The camera cut between shots.
    let cuts = eyes.windows(2).filter(|w| w[0].distance(w[1]) > 8.0).count();
    assert!(cuts >= 3, "{cuts} cuts");
    assert!(s.chase.is_some() && s.radio.is_none());
    let _ = first;
}
