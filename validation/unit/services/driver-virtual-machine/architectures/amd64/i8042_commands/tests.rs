// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `driver_virtual_machine::architecture::i8042_commands` (AMD64).

use super::*;

#[test]
fn nothing_reaches_the_output_port_or_pulses_its_lines() {
    for c in 0..=u8::MAX {
        let mut k = Controller::new();
        if k.command(c) {
            assert_ne!(c, command::WRITE_OUTPUT);
            assert!(!command::PULSE.contains(&c), "{c:#x}");
            assert_ne!(k.data(), Next::Parameter(command::WRITE_OUTPUT));
        }
    }
    assert!(!allowed(0xFE) && !allowed(0xD1) && !allowed(0xDD) && !allowed(0xDF));
}

#[test]
fn a_dropped_command_changes_nothing() {
    // The sequence the filter once let through: a command that awaits
    // the output port's byte, given; one dropped meanwhile; the byte.
    // Now neither is given, and the byte is the keyboard's.
    let mut k = Controller::new();
    assert!(!k.command(command::WRITE_OUTPUT));
    assert!(!k.command(0xFE));
    assert_eq!(k.data(), Next::Keyboard);
    // A parameter awaited stays awaited across a dropped command.
    assert!(k.command(command::WRITE_CONFIG));
    assert!(!k.command(command::WRITE_OUTPUT));
    assert_eq!(k.data(), Next::Parameter(command::WRITE_CONFIG));
    assert_eq!(k.data(), Next::Keyboard);
}

#[test]
fn linux_drives_the_controller_as_it_does_on_a_pc() {
    let mut k = Controller::new();
    // Reading and writing the configuration byte, the self-test.
    for c in [command::READ_CONFIG, command::SELF_TEST, command::KBD_TEST, command::AUX_TEST] {
        assert!(k.command(c));
        assert_eq!(k.next(), Next::Keyboard);
    }
    assert!(k.command(command::WRITE_CONFIG));
    assert_eq!(k.data(), Next::Parameter(command::WRITE_CONFIG));
    // The mouse: through the controller, loopback tests, multiplexing.
    for c in [command::AUX_SEND, command::AUX_LOOP, command::KBD_LOOP, 0x90, 0x93] {
        assert!(k.command(c));
        assert_eq!(k.data(), Next::Parameter(c));
    }
    // A multiplexer's port prefix, then a command for that port.
    assert!(k.command(0x91));
    assert!(k.command(command::AUX_ENABLE));
    assert_eq!(k.data(), Next::Keyboard);
    assert!(k.command(command::KBD_DISABLE) && k.command(command::KBD_ENABLE) && k.command(command::AUX_DISABLE));
}
