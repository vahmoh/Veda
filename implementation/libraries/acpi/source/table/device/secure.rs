// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The secure devices table (SDEV), which lists secure devices and what proves them.

use crate::foundation::address::PeripheralStep;
use crate::foundation::bits::bits;
use crate::foundation::error::Result;
use crate::foundation::layout::patch;
use crate::foundation::list::List;
use crate::foundation::reader::Reader;
use crate::foundation::record::{Body, record};
use crate::foundation::text::Text;
use crate::foundation::variant::{Frame, close_span, open_span, tagged};
use crate::foundation::writer::Writer;
use crate::table::system::header::Description;

const FLAGS_POSITION: usize = 1;
const LENGTH_POSITION: usize = 2;
const COMPONENTS_FLAG: u8 = 2;

record! {
    pub struct SecureDevices<'data> {
        devices: List<'data, SecureDevice<'data>>,
    }
}

impl<'data> Description<'data> for SecureDevices<'data> {
    const SIGNATURE: [u8; 4] = *b"SDEV";
    const REVISION: u8 = 1;
}

tagged! {
    pub enum SecureDevice<'data> in SecureFrame {
        Namespace(SecureNamespaceDevice<'data>) = 0x0000,
        Express(SecureExpressDevice<'data>) = 0x0001,
        ProvenNamespace(ProvenNamespaceDevice<'data>) = 0x0200,
    }
}

struct SecureFrame;

impl SecureFrame {
    fn open<'data>(reader: &mut Reader<'data>) -> Result<(u64, Reader<'data>)> {
        let [kind, flags] = reader.clone().read()?;
        let kind = u16::from_le_bytes([kind, flags & COMPONENTS_FLAG]);
        Ok((kind.into(), open_span::<u16>(reader, LENGTH_POSITION)?))
    }

    fn close(writer: &mut Writer<'_>, start: usize, kind: u64) -> Result<()> {
        let kind = u16::try_from(kind)?;
        let [kind, components] = kind.to_le_bytes();
        let position = start.saturating_add(FLAGS_POSITION);
        let flags = writer.written().get(position).copied().unwrap_or_default();
        patch(writer, start, &[kind, flags | components])?;
        close_span::<u16>(writer, start, LENGTH_POSITION)
    }
}

bits! {
    pub struct SecureDeviceFlags: u8 {
        can_be_handed_off: bool = 0,
    }
}

record! {
    pub struct SecureNamespaceDevice<'data> in Body {
        _: 1,
        flags: SecureDeviceFlags,
        _: 2,
        let path_offset: u16 = at path,
        let path_length: u16 = path,
        let vendor_offset: u16 = at vendor,
        let vendor_length: u16 = vendor,
        path: Text<'data>[path_length at path_offset],
        vendor: &'data [u8][vendor_length at vendor_offset],
    }
}

record! {
    pub struct ProvenNamespaceDevice<'data> in Body {
        _: 1,
        flags: SecureDeviceFlags,
        _: 2,
        let path_offset: u16 = at path,
        let path_length: u16 = path,
        let vendor_offset: u16 = at vendor,
        let vendor_length: u16 = vendor,
        let component_offset: u16 = at components,
        let component_length: u16 = size of components,
        path: Text<'data>[path_length at path_offset],
        components: List<'data, SecureComponent<'data>>[span component_length at component_offset],
        vendor: &'data [u8][vendor_length at vendor_offset],
    }
}

record! {
    pub struct SecureExpressDevice<'data> in Body {
        _: 1,
        flags: SecureDeviceFlags,
        _: 2,
        segment: u16,
        start_bus: u16,
        let path_offset: u16 = at path,
        let path_length: u16 = size of path,
        let vendor_offset: u16 = at vendor,
        let vendor_length: u16 = vendor,
        path: List<'data, PeripheralStep>[span path_length at path_offset],
        vendor: &'data [u8][vendor_length at vendor_offset],
    }
}

tagged! {
    pub enum SecureComponent<'data> in Frame<u8, 1, u16> {
        Identity(IdentityComponent<'data>) = 0,
        Memory(MemoryComponent) = 1,
    }
}

record! {
    pub struct IdentityComponent<'data> in Body {
        _: 4,
        let hardware_offset: u16 = at hardware_identifier,
        let hardware_length: u16 = hardware_identifier,
        let subsystem_offset: u16 = at subsystem_identifier,
        let subsystem_length: u16 = subsystem_identifier,
        hardware_revision: u16,
        has_hardware_revision: bool,
        has_class: bool,
        class: [u8; 3],
        hardware_identifier: Text<'data>[hardware_length at hardware_offset],
        subsystem_identifier: Text<'data>[subsystem_length at subsystem_offset],
    }
}

record! {
    pub struct MemoryComponent {
        _: 8,
        address: u64,
        length: u64,
    }
}
