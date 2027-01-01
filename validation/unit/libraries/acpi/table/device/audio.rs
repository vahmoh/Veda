// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the audio link table: endpoints, formats, devices and microphones.

use acpi::foundation::identifier::UniversallyUniqueIdentifier;
use acpi::foundation::list::List;
use acpi::table::device::audio::{
    AudioConfiguration, AudioConfigurationKind, AudioDevice, AudioDevices, AudioDirection,
    AudioEndpoint, AudioFormat, AudioLinkKind, AudioLinks, Microphone, MicrophoneArrayKind,
    MicrophoneKind, MicrophonePanel, Microphones,
};

use crate::{assert_encoding, assert_table, codes, encode, seal, wire};

const SUBFORMAT: UniversallyUniqueIdentifier =
    UniversallyUniqueIdentifier::new(0x0000_0001_0000_0010_8000_00AA_0038_9B71);

fn encoded_format() -> Vec<u8> {
    wire![
        [0xFFFE_u16, 2].map(u16::to_le_bytes).concat(),
        48_000_u32,
        384_000_u32,
        [8_u16, 32, 22, 24].map(u16::to_le_bytes).concat(),
        3_u32,
        [
            1_u8, 0, 0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xAA, 0, 0x38, 0x9B, 0x71
        ],
        4_u32,
        b"blob",
    ]
}

#[test]
fn endpoints_offer_formats() {
    let formats = [AudioFormat {
        tag: 0xFFFE,
        channels: 2,
        samples_per_second: 48_000,
        bytes_per_second: 384_000,
        block_alignment: 8,
        bits_per_sample: 32,
        extension_length: 22,
        valid_bits_per_sample: 24,
        channel_mask: 3,
        subformat: SUBFORMAT,
        configuration: b"blob",
    }];
    let devices = [AudioDevice {
        identifier: *b"INT34C2_AUDIO___",
        instance: 1,
        port: 2,
    }];
    let endpoints = [
        AudioEndpoint {
            link: AudioLinkKind::PulseDensity,
            instance: 0,
            vendor: 0x8086,
            device: 0xAE20,
            revision: 1,
            subsystem: 2,
            kind: 1,
            direction: AudioDirection::Capture,
            virtual_bus: 0,
            configuration: &[0, 1, 0x0A],
            formats: List::new(&formats),
            devices: None,
        },
        AudioEndpoint {
            link: AudioLinkKind::SynchronousSerial,
            devices: Some(AudioDevices {
                devices: List::new(&devices),
            }),
            ..AudioEndpoint::default()
        },
    ];
    let content = wire![
        2_u8,
        75_u32,
        [2_u8, 0],
        [0x8086_u16, 0xAE20, 1].map(u16::to_le_bytes).concat(),
        2_u32,
        [1_u8, 1, 0],
        3_u32,
        [0_u8, 1, 0x0A],
        1_u8,
        encoded_format(),
        43_u32,
        [3_u8, 0],
        [0_u8; 13],
        0_u32,
        0_u8,
        1_u8,
        b"INT34C2_AUDIO___",
        [1_u8, 2],
        5_u32,
        b"large",
    ];
    let expected = AudioLinks {
        endpoints: List::new(&endpoints),
        configuration: b"large",
    };
    assert_table(&expected, &seal(*b"NHLT", 1, &content));
}

#[test]
fn configurations_grow_with_their_kind() {
    let microphones = [Microphone {
        kind: MicrophoneKind::Cardioid,
        panel: MicrophonePanel::Front,
        speaker_distance_millimeters: 1,
        horizontal_offset_millimeters: 2,
        vertical_offset_millimeters: 3,
        low_frequency_fives_of_hertz: 4,
        high_frequency_five_hundreds_of_hertz: 5,
        direction_degrees: -180,
        elevation_degrees: 180,
        first_vertical_degrees: -8,
        last_vertical_degrees: 8,
        first_horizontal_degrees: -10,
        last_horizontal_degrees: 10,
    }];
    let generic = AudioConfiguration {
        virtual_slot: 3,
        kind: AudioConfigurationKind::Generic,
        array: None,
        microphones: None,
    };
    assert_encoding(&generic, &[3, 0]);
    let array = AudioConfiguration {
        kind: AudioConfigurationKind::MicrophoneArray,
        array: Some(MicrophoneArrayKind::PlanarQuartet),
        ..generic
    };
    assert_encoding(&array, &[3, 1, 0x0D]);
    let vendor = AudioConfiguration {
        array: Some(MicrophoneArrayKind::Vendor),
        microphones: Some(Microphones {
            microphones: List::new(&microphones),
        }),
        ..array
    };
    let bytes = wire![
        [3_u8, 1, 0x0F, 1, 2, 4],
        [1_u16, 2, 3].map(u16::to_le_bytes).concat(),
        [4_u8, 5],
        [-180_i16, 180, -8, 8, -10, 10]
            .map(i16::to_le_bytes)
            .concat(),
    ];
    assert_encoding(&vendor, &bytes);
    assert_eq!(encode(&vendor).len(), 26);
}

#[test]
fn every_name_has_its_code() {
    codes! {
        AudioLinkKind: u8 {
            HighDefinition = 0,
            SignalProcessor = 1,
            PulseDensity = 2,
            SynchronousSerial = 3,
            SerialLowPower = 4,
            SoundWire = 5,
            UniversalSerialBus = 6,
        }
        MicrophoneArrayKind: u8 {
            SmallLinearPair = 0x0A,
            LargeLinearPair = 0x0B,
            FirstLinearQuartet = 0x0C,
            PlanarQuartet = 0x0D,
            SecondLinearQuartet = 0x0E,
            Vendor = 0x0F,
        }
        MicrophoneKind: u8 {
            Omnidirectional = 0,
            Subcardioid = 1,
            Cardioid = 2,
            Supercardioid = 3,
            Hypercardioid = 4,
            FigureEight = 5,
            Vendor = 7,
        }
        MicrophonePanel: u8 {
            Top = 0,
            Bottom = 1,
            Left = 2,
            Right = 3,
            Front = 4,
            Rear = 5,
        }
    }
}
