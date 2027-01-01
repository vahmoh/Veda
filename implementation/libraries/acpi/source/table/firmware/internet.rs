// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The internet boot table (IBFT), which names the network disks that firmware reached.

use core::net::Ipv6Addr;

use crate::foundation::address::PeripheralAddress;
use crate::foundation::bits::{Bits, bits, enumeration};
use crate::foundation::error::{Error, Result};
use crate::foundation::layout::Layout;
use crate::foundation::list::List;
use crate::foundation::reader::Reader;
use crate::foundation::record::{Heap, Scattered, record};
use crate::foundation::text::Text;
use crate::foundation::writer::Writer;
use crate::table::system::header::{Description, HEADER_LENGTH};

const FEWEST_CONNECTIONS: u64 = 2;
const CONTROL_LENGTH: u16 = 10;
const CONNECTION_LENGTH: u16 = 4;

record! {
    pub struct InternetBoot<'data> in Heap<HEADER_LENGTH, 30> {
        _: 12,
        _: [u8; 2] = [1, 1],
        let count: ControlLength = connections,
        _: 1,
        flags: InternetBootFlags,
        _: 2,
        let initiator_offset: u16 = at initiator,
        connections: List<'data, InternetConnection<'data>>[count scattered],
        initiator: Option<InternetInitiator<'data>>[from initiator_offset],
    }
}

impl<'data> Description<'data> for InternetBoot<'data> {
    const SIGNATURE: [u8; 4] = *b"iBFT";
    const SYNONYMS: &'static [[u8; 4]] = &[*b"IBFT", *b"BIFT"];
    const REVISION: u8 = 1;
}

bits! {
    pub struct InternetBootFlags: u8 {
        allows_single_login_only: bool = 0,
    }
}

#[derive(Clone, Copy, Debug)]
struct ControlLength(u16);

impl Layout<'_> for ControlLength {
    fn decode(reader: &mut Reader<'_>) -> Result<Self> {
        reader.read().map(Self)
    }

    fn encode(&self, writer: &mut Writer<'_>) -> Result<()> {
        writer.write(&self.0)
    }
}

impl Bits for ControlLength {
    fn unpack(count: u64) -> Self {
        Self::try_from(count).unwrap_or(Self(u16::MAX))
    }

    fn pack(self) -> Result<u64> {
        let connections = self.0.saturating_sub(CONTROL_LENGTH);
        Ok(connections.div_euclid(CONNECTION_LENGTH).into())
    }
}

impl TryFrom<u64> for ControlLength {
    type Error = Error;

    fn try_from(count: u64) -> Result<Self> {
        u16::try_from(count.max(FEWEST_CONNECTIONS))
            .ok()
            .and_then(|count| count.checked_mul(CONNECTION_LENGTH))
            .and_then(|length| length.checked_add(CONTROL_LENGTH))
            .map(Self)
            .ok_or(Error::ValueOutOfRange)
    }
}

record! {
    pub struct InternetConnection<'data> in Scattered<HEADER_LENGTH, 4> {
        let interface_offset: u16 = at interface,
        let target_offset: u16 = at target,
        interface: Option<InternetInterface<'data>>[from interface_offset],
        target: Option<InternetTarget<'data>>[from target_offset],
    }
}

record! {
    pub struct InternetInitiator<'data> in Scattered<HEADER_LENGTH, 74> {
        _: u8 where 2,
        _: [u8; 3] = [1, 74, 0],
        index: u8,
        flags: InternetInitiatorFlags,
        name_service: Ipv6Addr = Ipv6Addr::UNSPECIFIED,
        location_service: Ipv6Addr = Ipv6Addr::UNSPECIFIED,
        primary_authentication_service: Ipv6Addr = Ipv6Addr::UNSPECIFIED,
        secondary_authentication_service: Ipv6Addr = Ipv6Addr::UNSPECIFIED,
        let name_length: u16 = text of name,
        let name_offset: u16 = at name,
        name: Text<'data>[text name_length from name_offset],
    }
}

bits! {
    pub struct InternetInitiatorFlags: u8 {
        is_valid: bool = 0,
        is_boot_source: bool = 1,
    }
}

record! {
    pub struct InternetInterface<'data> in Scattered<HEADER_LENGTH, 102> {
        _: u8 where 3,
        _: [u8; 3] = [1, 102, 0],
        index: u8,
        flags: InternetInterfaceFlags,
        address: Ipv6Addr = Ipv6Addr::UNSPECIFIED,
        prefix_length: u8,
        origin: AddressOrigin,
        gateway: Ipv6Addr = Ipv6Addr::UNSPECIFIED,
        primary_name_service: Ipv6Addr = Ipv6Addr::UNSPECIFIED,
        secondary_name_service: Ipv6Addr = Ipv6Addr::UNSPECIFIED,
        configuration_service: Ipv6Addr = Ipv6Addr::UNSPECIFIED,
        virtual_network: u16,
        hardware_address: [u8; 6],
        function: PeripheralAddress,
        let host_name_length: u16 = text of host_name,
        let host_name_offset: u16 = at host_name,
        host_name: Text<'data>[text host_name_length from host_name_offset],
    }
}

bits! {
    pub struct InternetInterfaceFlags: u8 {
        is_valid: bool = 0,
        is_boot_source: bool = 1,
        is_global: bool = 2,
    }
}

enumeration! {
    pub enum AddressOrigin: u8 {
        Other = 0,
        Manual = 1,
        WellKnown = 2,
        DynamicConfiguration = 3,
        RouterAdvertisement = 4,
        Unchanged = 15,
    }
}

record! {
    pub struct InternetTarget<'data> in Scattered<HEADER_LENGTH, 54> {
        _: u8 where 4,
        _: [u8; 3] = [1, 54, 0],
        index: u8,
        flags: InternetTargetFlags,
        address: Ipv6Addr = Ipv6Addr::UNSPECIFIED,
        port: u16,
        logical_unit: [u8; 8],
        authentication: InternetAuthentication,
        interface: u8,
        let name_length: u16 = text of name,
        let name_offset: u16 = at name,
        let user_length: u16 = text of user,
        let user_offset: u16 = at user,
        let secret_length: u16 = secret,
        let secret_offset: u16 = at secret,
        let reverse_user_length: u16 = text of reverse_user,
        let reverse_user_offset: u16 = at reverse_user,
        let reverse_secret_length: u16 = reverse_secret,
        let reverse_secret_offset: u16 = at reverse_secret,
        name: Text<'data>[text name_length from name_offset],
        user: Text<'data>[text user_length from user_offset],
        secret: &'data [u8][secret_length from secret_offset],
        reverse_user: Text<'data>[text reverse_user_length from reverse_user_offset],
        reverse_secret: &'data [u8][reverse_secret_length from reverse_secret_offset],
    }
}

bits! {
    pub struct InternetTargetFlags: u8 {
        is_valid: bool = 0,
        is_boot_source: bool = 1,
        uses_authentication_service: bool = 2,
        uses_reverse_authentication_service: bool = 3,
    }
}

enumeration! {
    pub enum InternetAuthentication: u8 {
        None = 0,
        OneWay = 1,
        Mutual = 2,
    }
}
