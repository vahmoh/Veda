// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the watchdog, whose table drives a simulated countdown.

use acpi::foundation::address::AddressSpace;
use acpi::foundation::error::Error;
use acpi::foundation::list::List;
use acpi::hardware::watchdog::Watchdog;
use acpi::table::diagnosis::watchdog::{
    WatchdogAction, WatchdogActions, WatchdogInstruction, WatchdogOperation, WatchdogStep,
};

use crate::hardware::fixed::address;
use crate::machine::host::{Gremlin, Simulator};

const CONTROL: u64 = 0x60;
const COUNT: u64 = 0x64;

fn step(
    action: WatchdogAction,
    operation: WatchdogOperation,
    port: u64,
    (value, mask): (u32, u32),
) -> WatchdogStep {
    WatchdogStep {
        action,
        instruction: WatchdogInstruction {
            operation,
            is_register_preserved: true,
        },
        register: address(AddressSpace::SystemPort, 32, port),
        value,
        mask,
    }
}

fn steps() -> Vec<WatchdogStep> {
    use WatchdogAction as Action;
    use WatchdogOperation as Operation;
    vec![
        step(Action::SetRunning, Operation::WriteValue, CONTROL, (1, 1)),
        step(Action::SetStopped, Operation::WriteValue, CONTROL, (0, 1)),
        step(Action::QueryRunning, Operation::ReadValue, CONTROL, (1, 1)),
        step(
            Action::Reset,
            Operation::WriteValue,
            COUNT,
            (0, 0x00FF_0000),
        ),
        step(Action::Reset, Operation::WriteValue, CONTROL, (8, 8)),
        step(
            Action::SetCountdown,
            Operation::WriteCountdown,
            COUNT,
            (0, 0x3FF),
        ),
        step(
            Action::QueryCountdown,
            Operation::ReadCountdown,
            COUNT,
            (0, 0x3FF),
        ),
        step(
            Action::QueryCurrentCountdown,
            Operation::ReadCountdown,
            0x68,
            (0, 0x3FF),
        ),
        step(Action::QueryStatus, Operation::ReadValue, CONTROL, (4, 4)),
        step(Action::SetStatus, Operation::WriteValue, CONTROL, (0, 4)),
        step(Action::SetReboot, Operation::Unknown(77), CONTROL, (0, 0)),
    ]
}

fn table(steps: &[WatchdogStep]) -> WatchdogActions<'_> {
    WatchdogActions {
        period_milliseconds: 100,
        minimum_count: 2,
        maximum_count: 0x3FF,
        steps: List::new(steps),
        ..WatchdogActions::default()
    }
}

#[test]
fn the_countdown_is_started_fed_and_stopped() {
    let steps = steps();
    let watchdog = Watchdog::new(&table(&steps));
    let mut host = Simulator::default();
    *host.port(CONTROL) = 0xF0;
    assert_eq!(watchdog.is_running(&mut host), Ok(false));
    watchdog.start(&mut host).unwrap();
    assert_eq!(*host.port(CONTROL), 0xF1);
    assert_eq!(watchdog.is_running(&mut host), Ok(true));
    *host.port(COUNT) = 0xFFFF_FFFF;
    watchdog.restart(&mut host).unwrap();
    assert_eq!(*host.port(COUNT), 0xFF00_FFFF);
    assert_eq!(*host.port(CONTROL), 0xF9);
    watchdog.stop(&mut host).unwrap();
    assert_eq!(*host.port(CONTROL), 0xF8);
}

#[test]
fn timeouts_are_counted_in_periods() {
    let steps = steps();
    let watchdog = Watchdog::new(&table(&steps));
    let mut host = Simulator::default();
    watchdog.set_timeout(&mut host, 30_099).unwrap();
    assert_eq!(*host.port(COUNT), 300);
    assert_eq!(watchdog.timeout(&mut host), Ok(30_000));
    *host.port(0x68) = 12;
    assert_eq!(watchdog.remaining(&mut host), Ok(1200));
    for milliseconds in [0, 199, 102_400, u64::MAX] {
        let outcome = watchdog.set_timeout(&mut host, milliseconds);
        assert_eq!(outcome, Err(Error::ValueOutOfRange));
    }
    let timeless = WatchdogActions {
        period_milliseconds: 0,
        ..table(&steps)
    };
    let outcome = Watchdog::new(&timeless).set_timeout(&mut host, 1000);
    assert_eq!(outcome, Err(Error::ValueOutOfRange));
}

#[test]
fn requests_without_a_countdown_write_zero() {
    let action = WatchdogAction::SetRunning;
    let steps = [step(
        action,
        WatchdogOperation::WriteCountdown,
        COUNT,
        (5, 0x3FF),
    )];
    let mut host = Simulator::default();
    *host.port(COUNT) = 0x7FF;
    Watchdog::new(&table(&steps)).start(&mut host).unwrap();
    assert_eq!(*host.port(COUNT), 0x400);
}

#[test]
fn expiry_is_remembered_until_forgotten() {
    let steps = steps();
    let watchdog = Watchdog::new(&table(&steps));
    let mut host = Simulator::default();
    assert_eq!(watchdog.has_expired(&mut host), Ok(false));
    *host.port(CONTROL) = 6;
    assert_eq!(watchdog.has_expired(&mut host), Ok(true));
    watchdog.forget_expiry(&mut host).unwrap();
    assert_eq!(*host.port(CONTROL), 2);
}

#[test]
fn missing_and_unknown_steps_are_told_apart() {
    let steps = steps();
    let watchdog = Watchdog::new(&table(&steps));
    let mut host = Simulator::default();
    let action = WatchdogAction::SetShutdown;
    assert_eq!(watchdog.perform(&mut host, action, 0), Ok(None));
    let action = WatchdogAction::SetReboot;
    assert_eq!(
        watchdog.perform(&mut host, action, 0),
        Err(Error::InvalidInstruction)
    );
    let bare = Watchdog::new(&table(&[]));
    assert_eq!(bare.start(&mut host), Err(Error::Unsupported));
}

#[test]
fn gremlins_cannot_hold_the_watchdog() {
    let steps = steps();
    let watchdog = Watchdog::new(&table(&steps));
    Gremlin::torment(|gremlin| {
        watchdog.start(gremlin).ok();
        watchdog.is_running(gremlin).ok();
        watchdog.restart(gremlin).ok();
        if let Ok(timeout) = watchdog.timeout(gremlin) {
            assert_eq!(timeout % 100, 0);
            watchdog.set_timeout(gremlin, timeout).ok();
        }
        watchdog.remaining(gremlin).ok();
        watchdog.has_expired(gremlin).ok();
        watchdog.forget_expiry(gremlin).ok();
        watchdog.stop(gremlin).ok();
    });
}
