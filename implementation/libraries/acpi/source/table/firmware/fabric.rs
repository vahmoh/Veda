// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The fabric boot table (NBFT), which names the network namespaces that firmware reached.

use core::net::Ipv6Addr;

use crate::foundation::address::PeripheralAddress;
use crate::foundation::bits::{bits, enumeration};
use crate::foundation::error::{Error, Result};
use crate::foundation::layout::patch;
use crate::foundation::list::List;
use crate::foundation::reader::Reader;
use crate::foundation::record::{Extent, Heap, Scattered, record};
use crate::foundation::text::Text;
use crate::foundation::writer::Writer;
use crate::table::firmware::internet::AddressOrigin;
use crate::table::system::header::{Description, HEADER_LENGTH};

const FIXED_LENGTH: usize = 92;

record! {
    pub struct FabricBoot<'data> in FabricHeap {
        _: 8,
        let driver_offset: u32 = at driver_signature,
        let driver_length: u16 = driver_signature,
        minor_revision: u8,
        _: 13,
        _: [u8; 3] = [1, 1, 0],
        _: 1,
        _: [u16; 2] = [64, 1],
        let host_offset: u32 = at host,
        let _host_length: u16 = size of host,
        _: [u8; 2] = [1, 0],
        let interface_offset: u32 = at interfaces,
        _: [u8; 3] = [32, 0, 1],
        let interface_count: u8 = interfaces,
        let namespace_offset: u32 = at namespaces,
        _: [u8; 3] = [128, 0, 1],
        let namespace_count: u8 = namespaces,
        let profile_offset: u32 = at profiles,
        _: [u8; 3] = [64, 0, 1],
        let profile_count: u8 = profiles,
        let discovery_offset: u32 = at discoveries,
        _: [u8; 3] = [32, 0, 1],
        let discovery_count: u8 = discoveries,
        _: 16,
        host: Option<FabricHost<'data>>[scattered at host_offset],
        interfaces: List<'data, FabricInterface<'data>>[
            interface_count scattered at interface_offset
        ],
        namespaces: List<'data, FabricNamespace<'data>>[
            namespace_count scattered at namespace_offset
        ],
        profiles: List<'data, FabricProfile<'data>>[profile_count scattered at profile_offset],
        discoveries: List<'data, FabricDiscovery<'data>>[
            discovery_count scattered at discovery_offset
        ],
        driver_signature: &'data [u8][driver_length from driver_offset],
    }
}

impl<'data> Description<'data> for FabricBoot<'data> {
    const SIGNATURE: [u8; 4] = *b"NBFT";
    const REVISION: u8 = 1;
}

#[derive(Debug)]
struct FabricHeap;

impl Extent for FabricHeap {
    const ORIGIN: usize = HEADER_LENGTH;
    const SIZE: usize = FIXED_LENGTH;

    fn leave<'data>(reader: &mut Reader<'data>, _: Reader<'data>) {
        reader.rest();
    }

    fn write(writer: &mut Writer<'_>, write: impl Fn(&mut Writer<'_>) -> Result<()>) -> Result<()> {
        let start = writer.position();
        let offset = Heap::<HEADER_LENGTH, FIXED_LENGTH>::arrange(writer, write)?;
        let length = writer.position().saturating_sub(start);
        let length = length.saturating_add(HEADER_LENGTH).checked_sub(offset);
        let length = length.ok_or(Error::ValueOutOfRange)?;
        patch(writer, start, &[u32::try_from(offset)?, length.try_into()?])
    }
}

record! {
    pub struct FabricHost<'data> in Scattered<HEADER_LENGTH, 32> {
        _: u8 where 2,
        flags: FabricHostFlags,
        identifier: [u8; 16],
        let name_offset: u32 = at name,
        let name_length: u16 = text of name,
        name: Text<'data>[text name_length from name_offset],
    }
}

bits! {
    pub struct FabricHostFlags: u8 {
        is_valid: bool = 0,
        has_configured_identifier: bool = 1,
        has_configured_name: bool = 2,
        priority: FabricPriority = 3..=4,
    }
}

enumeration! {
    pub enum FabricPriority: u8 {
        Unspecified = 0,
        Unselected = 1,
        Selected = 2,
    }
}

record! {
    pub struct FabricInterface<'data> in Scattered<HEADER_LENGTH, 32> {
        _: u8 where 3,
        index: u8,
        flags: FabricFlags,
        transport: FabricTransport,
        _: 12,
        let details_offset: u32 = at details,
        let _details_length: u16 = size of details,
        details: Option<FabricInterfaceDetails<'data>>[from details_offset],
    }
}

bits! {
    pub struct FabricFlags: u8 {
        is_valid: bool = 0,
    }
}

enumeration! {
    pub enum FabricTransport: u8 {
        TransmissionControl = 3,
    }
}

record! {
    pub struct FabricInterfaceDetails<'data> in Scattered<HEADER_LENGTH, 128> {
        _: u8 where 7,
        _: u8 = 1,
        transport: FabricTransport,
        _: u8 = 1,
        interface: u16,
        flags: FabricInterfaceFlags,
        function: PeripheralAddress,
        segment: u16,
        hardware_address: [u8; 6],
        virtual_network: u16,
        origin: AddressOrigin,
        address: Ipv6Addr = Ipv6Addr::UNSPECIFIED,
        prefix_length: u8,
        gateway: Ipv6Addr = Ipv6Addr::UNSPECIFIED,
        _: 1,
        route_metric: u16,
        primary_name_service: Ipv6Addr = Ipv6Addr::UNSPECIFIED,
        secondary_name_service: Ipv6Addr = Ipv6Addr::UNSPECIFIED,
        configuration_service: Ipv6Addr = Ipv6Addr::UNSPECIFIED,
        let host_name_offset: u32 = at host_name,
        let host_name_length: u16 = text of host_name,
        host_name: Text<'data>[text host_name_length from host_name_offset],
    }
}

bits! {
    pub struct FabricInterfaceFlags: u8 {
        is_valid: bool = 0,
        is_global_route: bool = 1,
        is_dynamically_configured: bool = 2,
    }
}

record! {
    pub struct FabricNamespace<'data> in Scattered<HEADER_LENGTH, 128> {
        _: u8 where 4,
        index: u16,
        flags: FabricNamespaceFlags,
        transport: FabricTransport,
        transport_flags: FabricTransportFlags,
        discovery: u8,
        _: 1,
        let address_offset: u32 = at address,
        let address_length: u16 = address,
        let service_offset: u32 = at service,
        let service_length: u16 = text of service,
        port: u16,
        namespace: u32,
        identifier_kind: FabricIdentifierKind,
        identifier: [u8; 16],
        profile: u8,
        primary_interface: u8,
        _: 1,
        let secondary_offset: u32 = at secondary_interfaces,
        let secondary_length: u16 = secondary_interfaces,
        let name_offset: u32 = at name,
        let name_length: u16 = text of name,
        let extension_offset: u32 = at extension,
        let _extension_length: u16 = size of extension,
        address: &'data [u8][address_length from address_offset],
        service: Text<'data>[text service_length from service_offset],
        secondary_interfaces: &'data [u8][secondary_length from secondary_offset],
        name: Text<'data>[text name_length from name_offset],
        extension: Option<FabricNamespaceExtension<'data>>[from extension_offset],
    }
}

impl FabricNamespace<'_> {
    #[must_use]
    pub fn internet_address(&self) -> Option<Ipv6Addr> {
        <[u8; 16]>::try_from(self.address).ok().map(Ipv6Addr::from)
    }
}

bits! {
    pub struct FabricNamespaceFlags: u16 {
        is_valid: bool = 0,
        is_not_bootable: bool = 1,
        has_profile: bool = 2,
        has_dynamic_root_path: bool = 3,
        has_extension: bool = 4,
        has_separate_discovery: bool = 5,
        is_discovered: bool = 6,
        availability: FabricAvailability = 7..=8,
    }
}

enumeration! {
    pub enum FabricAvailability: u8 {
        Unspecified = 0,
        Available = 1,
        Unavailable = 2,
    }
}

bits! {
    pub struct FabricTransportFlags: u16 {
        is_valid: bool = 0,
        requires_header_digest: bool = 1,
        requires_data_digest: bool = 2,
    }
}

enumeration! {
    pub enum FabricIdentifierKind: u8 {
        None = 0,
        ExtendedUnique = 1,
        GloballyUnique = 2,
        UniversallyUnique = 3,
    }
}

record! {
    pub struct FabricNamespaceExtension<'data> in Scattered<HEADER_LENGTH, 18> {
        _: u8 where 9,
        _: u8 = 1,
        namespace: u16,
        flags: FabricNamespaceExtensionFlags,
        controller: u16,
        queue_size: u16,
        let root_path_offset: u32 = at root_path,
        let root_path_length: u16 = text of root_path,
        root_path: Text<'data>[text root_path_length from root_path_offset],
    }
}

bits! {
    pub struct FabricNamespaceExtensionFlags: u32 {
        is_valid: bool = 0,
        has_configured_queue_size: bool = 1,
    }
}

record! {
    pub struct FabricProfile<'data> in Scattered<HEADER_LENGTH, 64> {
        _: u8 where 5,
        index: u8,
        flags: FabricProfileFlags,
        secret_flags: FabricSecretFlags,
        _: 1,
        let algorithm_offset: u32 = at channel_algorithms,
        let algorithm_length: u16 = channel_algorithms,
        let protocol_offset: u32 = at authentication_protocols,
        let protocol_length: u16 = authentication_protocols,
        let cipher_offset: u32 = at ciphers,
        let cipher_length: u16 = ciphers,
        let group_offset: u32 = at groups,
        let group_length: u16 = groups,
        let hash_offset: u32 = at hash_functions,
        let hash_length: u16 = hash_functions,
        let secret_offset: u32 = at secret_path,
        let secret_length: u16 = text of secret_path,
        channel_algorithms: &'data [u8][algorithm_length from algorithm_offset],
        authentication_protocols: &'data [u8][protocol_length from protocol_offset],
        ciphers: &'data [u8][cipher_length from cipher_offset],
        groups: &'data [u8][group_length from group_offset],
        hash_functions: &'data [u8][hash_length from hash_offset],
        secret_path: Text<'data>[text secret_length from secret_offset],
    }
}

bits! {
    pub struct FabricProfileFlags: u16 {
        is_valid: bool = 0,
        authentication: FabricRequirement = 1..=2,
        authentication_policy: FabricPolicy = 3..=4,
        secure_channel: FabricRequirement = 5..=6,
        secure_channel_policy: FabricPolicy = 7..=8,
        restricts_ciphers: bool = 9,
        restricts_groups: bool = 10,
        restricts_hash_functions: bool = 11,
    }
}

enumeration! {
    pub enum FabricRequirement: u8 {
        Unsupported = 0,
        Optional = 1,
        Required = 2,
    }
}

enumeration! {
    pub enum FabricPolicy: u8 {
        Absent = 0,
        Driver = 1,
        Administrator = 2,
    }
}

bits! {
    pub struct FabricSecretFlags: u8 {
        is_management_interface_address: bool = 1,
    }
}

record! {
    pub struct FabricDiscovery<'data> in Scattered<HEADER_LENGTH, 32> {
        _: u8 where 6,
        flags: FabricFlags,
        index: u8,
        interface: u8,
        profile: u8,
        _: 1,
        let address_offset: u32 = at address,
        let address_length: u16 = text of address,
        let name_offset: u32 = at name,
        let name_length: u16 = text of name,
        address: Text<'data>[text address_length from address_offset],
        name: Text<'data>[text name_length from name_offset],
    }
}
