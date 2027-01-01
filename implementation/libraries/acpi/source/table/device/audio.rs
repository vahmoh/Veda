// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The audio link table (NHLT), which describes microphones and codecs behind signal processors.

use crate::foundation::bits::enumeration;
use crate::foundation::identifier::UniversallyUniqueIdentifier;
use crate::foundation::list::List;
use crate::foundation::record::{Span, record};
use crate::table::system::header::Description;

record! {
    pub struct AudioLinks<'data> {
        let count: u8 = endpoints,
        endpoints: List<'data, AudioEndpoint<'data>>[count],
        let length: u32 = configuration,
        configuration: &'data [u8][length],
    }
}

impl<'data> Description<'data> for AudioLinks<'data> {
    const SIGNATURE: [u8; 4] = *b"NHLT";
    const REVISION: u8 = 1;
}

record! {
    pub struct AudioEndpoint<'data> in Span<u32, 0> {
        _: 4,
        link: AudioLinkKind,
        instance: u8,
        vendor: u16,
        device: u16,
        revision: u16,
        subsystem: u32,
        kind: u8,
        direction: AudioDirection,
        virtual_bus: u8,
        let length: u32 = configuration,
        configuration: &'data [u8][length],
        let format_count: u8 = formats,
        formats: List<'data, AudioFormat<'data>>[format_count],
        devices: Option<AudioDevices<'data>>,
    }
}

enumeration! {
    pub enum AudioLinkKind: u8 {
        HighDefinition = 0,
        SignalProcessor = 1,
        PulseDensity = 2,
        SynchronousSerial = 3,
        SerialLowPower = 4,
        SoundWire = 5,
        UniversalSerialBus = 6,
    }
}

enumeration! {
    pub enum AudioDirection: u8 {
        Render = 0,
        Capture = 1,
    }
}

record! {
    pub struct AudioFormat<'data> {
        tag: u16,
        channels: u16,
        samples_per_second: u32,
        bytes_per_second: u32,
        block_alignment: u16,
        bits_per_sample: u16,
        extension_length: u16,
        valid_bits_per_sample: u16,
        channel_mask: u32,
        subformat: UniversallyUniqueIdentifier,
        let length: u32 = configuration,
        configuration: &'data [u8][length],
    }
}

record! {
    pub struct AudioDevices<'data> {
        let count: u8 = devices,
        devices: List<'data, AudioDevice>[count],
    }
}

record! {
    pub struct AudioDevice {
        identifier: [u8; 16],
        instance: u8,
        port: u8,
    }
}

record! {
    pub struct AudioConfiguration<'data> {
        virtual_slot: u8,
        kind: AudioConfigurationKind,
        array: Option<MicrophoneArrayKind>,
        microphones: Option<Microphones<'data>>,
    }
}

enumeration! {
    pub enum AudioConfigurationKind: u8 {
        Generic = 0,
        MicrophoneArray = 1,
    }
}

enumeration! {
    pub enum MicrophoneArrayKind: u8 {
        SmallLinearPair = 0x0A,
        LargeLinearPair = 0x0B,
        FirstLinearQuartet = 0x0C,
        PlanarQuartet = 0x0D,
        SecondLinearQuartet = 0x0E,
        Vendor = 0x0F,
    }
}

record! {
    pub struct Microphones<'data> {
        let count: u8 = microphones,
        microphones: List<'data, Microphone>[count],
    }
}

record! {
    pub struct Microphone {
        kind: MicrophoneKind,
        panel: MicrophonePanel,
        speaker_distance_millimeters: u16,
        horizontal_offset_millimeters: u16,
        vertical_offset_millimeters: u16,
        low_frequency_fives_of_hertz: u8,
        high_frequency_five_hundreds_of_hertz: u8,
        direction_degrees: i16,
        elevation_degrees: i16,
        first_vertical_degrees: i16,
        last_vertical_degrees: i16,
        first_horizontal_degrees: i16,
        last_horizontal_degrees: i16,
    }
}

enumeration! {
    pub enum MicrophoneKind: u8 {
        Omnidirectional = 0,
        Subcardioid = 1,
        Cardioid = 2,
        Supercardioid = 3,
        Hypercardioid = 4,
        FigureEight = 5,
        Vendor = 7,
    }
}

enumeration! {
    pub enum MicrophonePanel: u8 {
        Top = 0,
        Bottom = 1,
        Left = 2,
        Right = 3,
        Front = 4,
        Rear = 5,
    }
}
