// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Operation regions: how address spaces reach the host, and which function a region belongs to.

use crate::bytecode::attribute::AccessAttribute;
use crate::bytecode::operation::Signature;
use crate::execution::field::{Field, Group, read_bits};
use crate::foundation::address::AddressSpace;
use crate::foundation::error::{Error, Result};
use crate::foundation::identifier::CompressedIdentifier;
use crate::foundation::name::Segment;
use crate::foundation::platform::{Function, Location, Width};
use crate::machine::host::{Direction, Host, Transaction};
use crate::machine::memory::{Link, Memory, index, offset};
use crate::machine::state::Machine;
use crate::machine::value::{Activity, Block, Slot, Value};

const REGION_VALUES: usize = 6;
const ROUTE: usize = 4;
const SHARED_MEMORY: usize = 5;

const REGION: u32 = 0;
const DEVICE: u32 = 1;
const ROOT: u32 = 2;
const PROGRESS: u32 = 3;
const ANSWER: u32 = 4;

const START: u8 = 0;
const IDENTIFY: u8 = 1;
const IDENTIFIED: u8 = 2;
const COMPARE: u8 = 3;
const COMPARED: u8 = 4;
const FIND_SEGMENT: u8 = 5;
const FOUND_SEGMENT: u8 = 6;
const FIND_BUS: u8 = 7;
const FOUND_BUS: u8 = 8;
const FIND_FUNCTION: u8 = 9;
const FOUND_FUNCTION: u8 = 10;
const DESCEND: u8 = 11;
const FOUND_ADDRESS: u8 = 12;
const CROSS_BRIDGE: u8 = 13;
const FIND_SECONDARY_BUS: u8 = 14;

const ABSENT: u8 = 0xFF;
const HEADER_TYPE: u16 = 0x0E;
const SECONDARY_BUS: u16 = 0x19;
const HOST_BRIDGES: [&str; 2] = ["PNP0A03", "PNP0A08"];

const SERIAL_HEADER: usize = 2;
const LONGEST_MANAGEMENT_BLOCK: usize = 32;
const LONGEST_SERIAL_BLOCK: usize = 255;
const MANAGEMENT_MESSAGE: usize = 66;
const RUNTIME_REQUEST: usize = 26;
const FIXED_HARDWARE_REQUEST: usize = 256;

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Route {
    function: Function,
    is_bridged: bool,
    is_severed: bool,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Region {
    pub(crate) space: AddressSpace,
    pub(crate) address: u64,
    pub(crate) length: u64,
    pub(crate) node: Slot,
    pub(crate) route: Option<Route>,
}

impl Region {
    pub(crate) const fn is_exchanged(&self) -> bool {
        matches!(
            self.space,
            AddressSpace::SystemManagementBus
                | AddressSpace::IntelligentPlatformManagement
                | AddressSpace::GeneralPurposePins
                | AddressSpace::GenericSerialBus
                | AddressSpace::PlatformCommunicationsChannel
                | AddressSpace::PlatformRuntimeMechanism
                | AddressSpace::FixedHardware
        )
    }

    pub(crate) fn needs_route(&self, is_searched: bool) -> bool {
        let belongs_to_function = matches!(
            self.space,
            AddressSpace::PeripheralConfiguration | AddressSpace::BaseAddressRegister
        );
        belongs_to_function
            && self
                .route
                .is_none_or(|route| route.is_bridged && !is_searched)
    }

    pub(crate) fn is_severed(&self) -> bool {
        self.route.is_some_and(|route| route.is_severed)
    }

    pub(crate) const fn widest_access(&self) -> Width {
        match self.space {
            AddressSpace::SystemPort | AddressSpace::PeripheralConfiguration => Width::DoubleWord,
            AddressSpace::EmbeddedController | AddressSpace::RealTimeClockMemory => Width::Byte,
            _ => Width::QuadWord,
        }
    }

    pub(crate) fn location(&self, displacement: u64, width: Width) -> Result<Location> {
        if displacement >= self.length {
            return Err(Error::IndexOutOfBounds);
        }
        let address = self
            .address
            .checked_add(displacement)
            .ok_or(Error::IndexOutOfBounds)?;
        let register = |value: u64| u16::try_from(value).map_err(|_| Error::IndexOutOfBounds);
        let function = self.route.unwrap_or_default().function;
        let location = match self.space {
            AddressSpace::SystemMemory => Location::Memory { address },
            AddressSpace::SystemPort => Location::Port { address },
            AddressSpace::PeripheralConfiguration => Location::Configuration {
                function,
                offset: register(address)?,
            },
            AddressSpace::BaseAddressRegister => Location::BaseAddressRegister {
                function,
                register: register(self.address)?,
                offset: displacement,
            },
            AddressSpace::EmbeddedController => Location::EmbeddedController { address },
            AddressSpace::RealTimeClockMemory => Location::RealTimeClockMemory { address },
            space => Location::Other { space, address },
        };
        let is_reachable = location.fits(width);
        is_reachable
            .then_some(location)
            .ok_or(Error::IndexOutOfBounds)
    }
}

fn pack(route: Route) -> Value {
    let Function {
        segment,
        bus,
        device,
        function,
    } = route.function;
    let [low, high] = segment.to_le_bytes();
    let (is_bridged, is_severed) = (route.is_bridged.into(), route.is_severed.into());
    let bytes = [function, device, bus, 0, low, high, is_bridged, is_severed];
    Value::Integer {
        value: u64::from_le_bytes(bytes),
    }
}

const fn unpack(value: u64) -> Route {
    let [function, device, bus, _, low, high, is_bridged, is_severed] = value.to_le_bytes();
    Route {
        function: Function {
            segment: u16::from_le_bytes([low, high]),
            bus,
            device,
            function,
        },
        is_bridged: is_bridged != 0,
        is_severed: is_severed != 0,
    }
}

impl Memory<'_> {
    pub(crate) fn allocate_region(&mut self) -> Result<Block> {
        self.allocate_values(REGION_VALUES)
    }

    pub(crate) fn region(&self, block: Block) -> Region {
        let [space, address, length, node, route] = self.elements(block);
        let [space, ..] = space.number().to_le_bytes();
        Region {
            space: space.into(),
            address: address.number(),
            length: length.number(),
            node: node.slot(),
            route: (route != Value::Uninitialized).then(|| unpack(route.number())),
        }
    }

    pub(crate) fn set_region(&mut self, block: Block, region: &Region) {
        let values = [
            Value::Integer {
                value: u8::from(region.space).into(),
            },
            Value::Integer {
                value: region.address,
            },
            Value::Integer {
                value: region.length,
            },
            Value::Alias { slot: region.node },
            region.route.map_or(Value::Uninitialized, pack),
        ];
        for (position, value) in values.into_iter().enumerate() {
            self.set_element(block, position, value).unwrap_or_default();
        }
    }

    fn enclosing_device(&mut self, slot: Slot) -> Slot {
        let mut current = slot;
        while let Some(candidate) = current.present() {
            self.charge(1);
            if candidate == Slot::ROOT {
                break;
            }
            if self.object(candidate) == Value::Device {
                return candidate;
            }
            current = self.neighbor(candidate, Link::Parent);
        }
        Slot::NONE
    }

    fn next_device_towards(&mut self, ancestor: Slot, node: Slot) -> Slot {
        let mut nearest = Slot::NONE;
        let mut current = self.enclosing_device(node);
        while current != Slot::NONE && current != ancestor {
            nearest = current;
            current = self.enclosing_device(self.neighbor(current, Link::Parent));
        }
        nearest
    }
}

impl Machine<'_> {
    pub(crate) fn begin_function_search(&mut self, region: Value) -> Result<()> {
        self.begin(Activity::Location, Signature::default(), self.record.limit)?;
        self.push(region);
        Ok(())
    }

    fn progress(&self) -> Route {
        unpack(self.operand(PROGRESS).number())
    }

    fn query_child(&mut self, device: Slot, name: [u8; 4], answered: u8, absent: u8) -> Result<()> {
        self.truncate(ANSWER);
        let child = self.memory.search_child(device, Segment::literal(name));
        let Some(slot) = child.map(|slot| self.memory.target(slot)) else {
            self.record.stage = absent;
            return Ok(());
        };
        self.record.stage = answered;
        if matches!(self.memory.object(slot), Value::Method { .. }) {
            self.call_with(slot, core::iter::empty())
        } else {
            self.deliver_node(slot)
        }
    }

    pub(crate) fn find_function(&mut self, host: &mut dyn Host) -> Result<()> {
        let device = self.slot_operand(DEVICE);
        let root = self.slot_operand(ROOT);
        match self.record.stage {
            START => {
                self.start_search();
                Ok(())
            }
            IDENTIFY => self.query_child(device, *b"_HID", IDENTIFIED, COMPARE),
            COMPARE => self.query_child(device, *b"_CID", COMPARED, START),
            IDENTIFIED | COMPARED => {
                self.compare_identifier(device);
                Ok(())
            }
            FIND_SEGMENT => self.query_child(root, *b"_SEG", FOUND_SEGMENT, FIND_BUS),
            FIND_BUS => self.query_child(root, *b"_BBN", FOUND_BUS, FIND_FUNCTION),
            FIND_FUNCTION => self.query_child(root, *b"_ADR", FOUND_FUNCTION, DESCEND),
            FOUND_SEGMENT | FOUND_BUS | FOUND_FUNCTION | FOUND_ADDRESS => self.record_answer(),
            DESCEND => self.descend(device),
            CROSS_BRIDGE | FIND_SECONDARY_BUS => self.cross_bridge(host),
            _ => Err(Error::InvalidInstruction),
        }
    }

    fn start_search(&mut self) {
        let block = self.block_operand(REGION);
        let start = match self.operand(DEVICE) {
            Value::Alias { slot } if self.operand_count() > 1 => slot,
            _ => self.memory.region(block).node,
        };
        let device = self
            .memory
            .enclosing_device(self.memory.neighbor(start, Link::Parent));
        self.truncate(1);
        self.push(Value::Alias { slot: device });
        self.push(Value::Alias { slot: Slot::NONE });
        self.push(pack(Route::default()));
        self.record.stage = if device == Slot::NONE {
            DESCEND
        } else {
            IDENTIFY
        };
    }

    fn compare_identifier(&mut self, device: Slot) {
        if self.is_host_bridge(self.operand(ANSWER)) {
            self.set_operand(ROOT, Value::Alias { slot: device });
            self.record.stage = FIND_SEGMENT;
        } else {
            self.record.stage = if self.record.stage == IDENTIFIED {
                COMPARE
            } else {
                START
            };
        }
    }

    fn is_host_bridge(&mut self, identifier: Value) -> bool {
        if let Value::Package { block } = identifier {
            self.memory.charge(self.memory.count(block));
        }
        let matches_one = |value: Value| match value {
            Value::Integer { value } => HOST_BRIDGES.iter().any(|name| {
                CompressedIdentifier::parse(name)
                    .is_ok_and(|bridge| u64::from(bridge.value()) == value)
            }),
            Value::String { block } => HOST_BRIDGES
                .iter()
                .any(|name| self.memory.bytes(block) == name.as_bytes()),
            _ => false,
        };
        if let Value::Package { block } = identifier {
            (0..self.memory.count(block))
                .filter_map(|position| self.memory.element(block, position))
                .any(matches_one)
        } else {
            matches_one(identifier)
        }
    }

    fn record_answer(&mut self) -> Result<()> {
        let value = self.convert_to_integer(self.operand(ANSWER))?;
        let [low, high, ..] = value.to_le_bytes();
        let route = self.progress();
        let known = route.function;
        let (function, stage) = match self.record.stage {
            FOUND_SEGMENT => (
                Function {
                    segment: u16::from_le_bytes([low, high]),
                    ..known
                },
                FIND_BUS,
            ),
            FOUND_BUS => (Function { bus: low, ..known }, FIND_FUNCTION),
            FOUND_FUNCTION => (known.at(value)?, DESCEND),
            _ => (known.at(value)?, CROSS_BRIDGE),
        };
        self.set_operand(PROGRESS, pack(Route { function, ..route }));
        self.record.stage = stage;
        Ok(())
    }

    fn descend(&mut self, device: Slot) -> Result<()> {
        let next = self.next_device(device);
        if next == Slot::NONE {
            return self.finish_search();
        }
        self.set_operand(DEVICE, Value::Alias { slot: next });
        self.query_child(next, *b"_ADR", FOUND_ADDRESS, DESCEND)
    }

    fn next_device(&mut self, device: Slot) -> Slot {
        let region = self.memory.region(self.block_operand(REGION));
        self.memory.next_device_towards(device, region.node)
    }

    fn cross_bridge(&mut self, host: &mut dyn Host) -> Result<()> {
        if self.next_device(self.slot_operand(DEVICE)) == Slot::NONE {
            return self.finish_search();
        }
        let function = self.progress().function;
        if self.record.stage == CROSS_BRIDGE {
            let offset = HEADER_TYPE;
            let header = host.read(Location::Configuration { function, offset }, Width::Byte)?;
            let [header, ..] = header.to_le_bytes();
            return match header & 0x7F {
                _ if header == ABSENT => self.sever(function),
                1 | 2 => {
                    self.record.stage = FIND_SECONDARY_BUS;
                    Ok(())
                }
                _ => self.finish_search(),
            };
        }
        let offset = SECONDARY_BUS;
        let bus = host.read(Location::Configuration { function, offset }, Width::Byte)?;
        let [bus, ..] = bus.to_le_bytes();
        if bus == 0 {
            return self.sever(function);
        }
        let route = Route {
            function: Function {
                bus,
                device: 0,
                function: 0,
                ..function
            },
            is_bridged: true,
            is_severed: false,
        };
        self.set_operand(PROGRESS, pack(route));
        self.record.stage = DESCEND;
        Ok(())
    }

    fn sever(&mut self, function: Function) -> Result<()> {
        let route = Route {
            function,
            is_bridged: true,
            is_severed: true,
        };
        self.set_operand(PROGRESS, pack(route));
        self.finish_search()
    }

    fn finish_search(&mut self) -> Result<()> {
        let (block, route) = (self.block_operand(REGION), self.operand(PROGRESS));
        self.memory.set_element(block, ROUTE, route)?;
        self.finish(Value::Nothing)
    }

    pub(crate) fn exchange(
        &mut self,
        field: &Field,
        source: Option<Value>,
        host: &mut dyn Host,
    ) -> Result<Value> {
        let (Value::Region { block }, Some(region)) = (field.group.target, &field.region) else {
            return Err(Error::UnexpectedType);
        };
        let (group, start, length) = (&field.group, field.offset, field.length);
        if region.space == AddressSpace::PlatformCommunicationsChannel {
            return self.exchange_shared_memory((block, region), (start, length), source, host);
        }
        let direction = if source.is_some() {
            Direction::Write
        } else {
            Direction::Read
        };
        let is_pins = region.space == AddressSpace::GeneralPurposePins;
        let distance = if is_pins {
            u64::from(start.saturating_sub(group.start))
        } else {
            u64::from(start / 8)
        };
        let address = region.address.checked_add(distance);
        let address = address.ok_or(Error::IndexOutOfBounds)?;
        let size = exchange_size(region, group, length).max(match source {
            Some(Value::Buffer { block } | Value::String { block }) => self.memory.length(block),
            _ => 0,
        });
        let buffer = self.memory.allocate_bytes(size)?;
        if let Some(source) = source {
            self.write_buffer_field(buffer, 0, offset(size).saturating_mul(8), source)?;
        }
        let connection = if let Value::Buffer { block } = group.connection {
            block
        } else {
            Block::NONE
        };
        let node = self.memory.node(region.node);
        let (connection, bytes) = self.memory.disjoint(connection, buffer);
        host.exchange(Transaction {
            region: node,
            space: region.space,
            direction,
            address,
            offset: start / 8,
            bits: length,
            attribute: group.access.attribute,
            access_length: group.access.length,
            connection,
            buffer: bytes,
        })?;
        let is_wide = index(length) > self.integer_width().saturating_mul(8);
        Ok(if !is_pins || (is_wide && source.is_none()) {
            Value::Buffer { block: buffer }
        } else if source.is_some() {
            Value::Nothing
        } else {
            Value::Integer {
                value: read_bits(self.memory.bytes(buffer), 0, length),
            }
        })
    }

    fn exchange_shared_memory(
        &mut self,
        (block, region): (Block, &Region),
        (start, length): (u32, u32),
        source: Option<Value>,
        host: &mut dyn Host,
    ) -> Result<Value> {
        let memory = self.shared_memory(block, region.length)?;
        let end = index(start.saturating_add(length).div_ceil(8));
        if end > self.memory.length(memory) {
            return Err(Error::IndexOutOfBounds);
        }
        let Some(source) = source else {
            return self.read_buffer_field(memory, (start, length), false);
        };
        self.write_buffer_field(memory, start, length, source)?;
        let node = self.memory.node(region.node);
        host.exchange(Transaction {
            region: node,
            space: region.space,
            direction: Direction::Write,
            address: region.address,
            offset: start / 8,
            bits: length,
            attribute: AccessAttribute::Normal,
            access_length: 0,
            connection: &[],
            buffer: self.memory.bytes_mut(memory),
        })?;
        Ok(Value::Nothing)
    }

    fn shared_memory(&mut self, region: Block, length: u64) -> Result<Block> {
        if let Some(Value::Buffer { block }) = self.memory.element(region, SHARED_MEMORY) {
            return Ok(block);
        }
        let size = usize::try_from(length).map_err(|_| Error::MemoryExhausted)?;
        let memory = self.memory.allocate_bytes(size)?;
        self.memory
            .set_element(region, SHARED_MEMORY, Value::Buffer { block: memory })?;
        Ok(memory)
    }
}

fn exchange_size(region: &Region, group: &Group, length: u32) -> usize {
    let access_length = usize::from(group.access.length);
    match region.space {
        AddressSpace::SystemManagementBus => SERIAL_HEADER.saturating_add(LONGEST_MANAGEMENT_BLOCK),
        AddressSpace::IntelligentPlatformManagement => MANAGEMENT_MESSAGE,
        AddressSpace::PlatformRuntimeMechanism => RUNTIME_REQUEST,
        AddressSpace::FixedHardware => FIXED_HARDWARE_REQUEST,
        AddressSpace::GenericSerialBus => {
            SERIAL_HEADER.saturating_add(match group.access.attribute {
                AccessAttribute::Quick => 0,
                AccessAttribute::SendReceive | AccessAttribute::Byte => 1,
                AccessAttribute::Word | AccessAttribute::ProcessCall => 2,
                AccessAttribute::Bytes
                | AccessAttribute::RawBytes
                | AccessAttribute::RawProcessBytes => access_length,
                _ => LONGEST_SERIAL_BLOCK,
            })
        }
        _ => index(length.div_ceil(8)),
    }
}
