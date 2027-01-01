// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of the error record store against a simulated vault, instruction by instruction.

use acpi::foundation::address::{AddressSpace, GenericAddress};
use acpi::foundation::error::{Error, Result};
use acpi::foundation::list::List;
use acpi::foundation::platform::{Location, Platform, Width};
use acpi::hardware::record::{LogRange, RecordStore};
use acpi::table::diagnosis::action::StepFlags;
use acpi::table::diagnosis::serialization::{
    ErrorSerialization, LogAttributes, SerializationAction, SerializationInstruction,
    SerializationStep,
};

use crate::hardware::fixed::address;
use crate::machine::host::{Gremlin, Simulator};

const ACTION: u64 = 0x1000;
const VALUE: u64 = 0x1008;
const RANGE: u64 = 0x10_0000;
const RANGE_LENGTH: u64 = 0x100;

#[derive(Default)]
struct Vault {
    host: Simulator,
    value: u64,
    operation: u64,
    offset: u64,
    identifier: u64,
    status: u64,
    range: u64,
    patience: u64,
    laziness: u64,
    timings: u64,
    verdict: Option<u64>,
    capacity: usize,
    position: usize,
    records: Vec<(u64, Vec<u8>)>,
}

impl Vault {
    fn with_capacity(capacity: usize) -> Self {
        Self {
            capacity,
            range: RANGE,
            laziness: 5,
            timings: 7 << 32 | 3,
            ..Self::default()
        }
    }

    fn act(&mut self, action: u64) {
        match action {
            0 | 1 | 2 | 11 => self.operation = action,
            3 => self.operation = u64::MAX,
            4 => self.offset = self.value,
            5 => {
                self.patience = self.laziness;
                self.status = self.verdict.unwrap_or_else(|| self.execute());
            }
            6 => {
                self.value = u64::from(self.patience != 0);
                self.patience = self.patience.saturating_sub(1);
            }
            7 => self.value = self.status,
            8 => {
                let record = self.records.get(self.position);
                self.value = record.map_or(u64::MAX, |record| record.0);
                self.position += 1;
            }
            9 => self.identifier = self.value,
            10 => self.value = self.records.len() as u64,
            13 => self.value = self.range,
            14 => self.value = RANGE_LENGTH,
            15 => self.value = 4,
            16 => self.value = self.timings,
            _ => panic!("unexpected action {action}"),
        }
    }

    fn execute(&mut self) -> u64 {
        let start = RANGE + self.offset;
        let found = self
            .records
            .iter()
            .position(|(identifier, _)| *identifier == self.identifier || self.identifier == 0);
        match (self.operation, found) {
            (0, _) if self.records.len() == self.capacity => 1,
            (0, _) => {
                let length = self.host.load(start + 20, 4);
                let length = u32::from_le_bytes(length.try_into().unwrap());
                let record = self.host.load(start, length.into());
                let identifier = u64::from_le_bytes(record[96..104].try_into().unwrap());
                self.records.push((identifier, record));
                0
            }
            (1 | 2, _) if self.records.is_empty() => 4,
            (1 | 2, None) => 5,
            (1, Some(position)) => {
                self.host.store(start, &self.records[position].1);
                0
            }
            (2, Some(position)) => {
                self.records.remove(position);
                0
            }
            _ => 3,
        }
    }
}

impl Platform for Vault {
    fn read(&mut self, location: Location, width: Width) -> Result<u64> {
        match location {
            Location::Memory { address: VALUE } => Ok(self.value),
            _ => self.host.read(location, width),
        }
    }

    fn write(&mut self, location: Location, width: Width, value: u64) -> Result<()> {
        match location {
            Location::Memory { address: ACTION } => self.act(value),
            Location::Memory { address: VALUE } => self.value = value,
            _ => self.host.write(location, width, value)?,
        }
        Ok(())
    }

    fn time(&mut self) -> u64 {
        self.host.time()
    }

    fn idle(&mut self, until: u64) {
        self.host.idle(until);
    }

    fn stall(&mut self, microseconds: u64) {
        self.host.stall(microseconds);
    }
}

fn memory(position: u64) -> GenericAddress {
    address(AddressSpace::SystemMemory, 64, position)
}

fn step(
    action: SerializationAction,
    instruction: SerializationInstruction,
    register: GenericAddress,
    value: u64,
) -> SerializationStep {
    SerializationStep {
        action,
        instruction,
        flags: StepFlags::default(),
        register,
        value,
        mask: u64::MAX,
    }
}

fn program() -> Vec<SerializationStep> {
    use SerializationInstruction as Instruction;
    let mut steps = Vec::new();
    for number in (0..=16).filter(|number| *number != 12) {
        let action = SerializationAction::from(number);
        if matches!(number, 4 | 9) {
            steps.push(step(action, Instruction::WriteRegister, memory(VALUE), 0));
        }
        let command = address(AddressSpace::SystemMemory, 32, ACTION);
        steps.push(step(
            action,
            Instruction::WriteRegisterValue,
            command,
            number.into(),
        ));
        match number {
            6 => steps.push(step(
                action,
                Instruction::ReadRegisterValue,
                memory(VALUE),
                1,
            )),
            7 | 8 | 10 | 13..=16 => {
                steps.push(step(action, Instruction::ReadRegister, memory(VALUE), 0));
            }
            _ => {}
        }
    }
    steps
}

fn table(steps: &[SerializationStep]) -> ErrorSerialization<'_> {
    ErrorSerialization {
        steps: List::new(steps),
    }
}

fn record(identifier: u64, length: usize) -> Vec<u8> {
    let mut record: Vec<u8> = (0..length)
        .map(|position| u8::try_from(position % 256).unwrap())
        .collect();
    record[..4].copy_from_slice(b"CPER");
    record[20..24].copy_from_slice(&u32::try_from(length).unwrap().to_le_bytes());
    record[96..104].copy_from_slice(&identifier.to_le_bytes());
    record
}

#[test]
fn records_are_kept_found_and_forgotten() {
    let steps = program();
    let store = RecordStore::new(&table(&steps));
    let mut vault = Vault::with_capacity(2);
    let range = LogRange {
        address: RANGE,
        length: RANGE_LENGTH,
        attributes: LogAttributes {
            is_persistent: false,
            is_slow: true,
        },
    };
    assert_eq!(store.range(&mut vault), Ok(range));
    assert_eq!(store.count(&mut vault), Ok(0));
    assert_eq!(store.next_identifier(&mut vault), Ok(None));
    let mut buffer = [0; 0x100];
    assert_eq!(store.read(&mut vault, None, &mut buffer), Ok(None));
    store.write(&mut vault, &record(11, 128)).unwrap();
    store.write(&mut vault, &record(22, 200)).unwrap();
    assert_eq!(store.count(&mut vault), Ok(2));
    vault.position = 0;
    assert_eq!(store.next_identifier(&mut vault), Ok(Some(11)));
    assert_eq!(store.next_identifier(&mut vault), Ok(Some(22)));
    assert_eq!(store.next_identifier(&mut vault), Ok(None));
    let length = store.read(&mut vault, Some(22), &mut buffer);
    assert_eq!(length, Ok(Some(200)));
    assert_eq!(buffer[..200], record(22, 200));
    assert_eq!(store.read(&mut vault, None, &mut buffer), Ok(Some(128)));
    assert_eq!(buffer[..128], record(11, 128));
    assert_eq!(store.read(&mut vault, Some(33), &mut buffer), Ok(None));
    assert_eq!(store.clear(&mut vault, 11), Ok(true));
    assert_eq!(store.clear(&mut vault, 11), Ok(false));
    assert_eq!(store.count(&mut vault), Ok(1));
    assert_eq!(vault.operation, u64::MAX);
}

#[test]
fn limits_are_respected() {
    let steps = program();
    let store = RecordStore::new(&table(&steps));
    let mut vault = Vault::with_capacity(1);
    let outcome = store.write(&mut vault, &[0; 0x101]);
    assert_eq!(outcome, Err(Error::InsufficientSpace));
    let longest = record(1, 0x100);
    store.write(&mut vault, &longest).unwrap();
    let mut buffer = [0; 0x100];
    vault.offset = 8;
    let outcome = store.read(&mut vault, Some(1), &mut buffer);
    assert_eq!((outcome, buffer.to_vec()), (Ok(Some(0x100)), longest));
    assert_eq!(vault.offset, 0);
    assert_eq!(store.clear(&mut vault, 1), Ok(true));
    store.write(&mut vault, &record(1, 200)).unwrap();
    let outcome = store.write(&mut vault, &record(2, 200));
    assert_eq!(outcome, Err(Error::InsufficientSpace));
    let outcome = store.read(&mut vault, Some(1), &mut [0; 199]);
    assert_eq!(outcome, Err(Error::InsufficientSpace));
    vault.records[0].1[21] = 0xFF;
    let outcome = store.read(&mut vault, Some(1), &mut [0; 0x100]);
    assert_eq!(outcome, Err(Error::InvalidStructure { position: 0 }));
}

#[test]
fn logs_beyond_the_end_of_memory_are_refused() {
    let steps = program();
    let store = RecordStore::new(&table(&steps));
    for range in [u64::MAX - 20, u64::MAX] {
        let mut vault = Vault {
            range,
            verdict: Some(0),
            ..Vault::with_capacity(1)
        };
        let outcome = store.write(&mut vault, &record(1, 128));
        assert_eq!(outcome, Err(Error::ValueOutOfRange));
        let outcome = store.read(&mut vault, Some(1), &mut [0; 128]);
        assert_eq!(outcome, Err(Error::ValueOutOfRange));
        assert!(vault.host.memory.is_empty());
    }
}

#[test]
fn failures_are_told_apart() {
    let steps = program();
    let store = RecordStore::new(&table(&steps));
    for (verdict, error) in [
        (2, Error::Unsupported),
        (3, Error::DeviceFailure),
        (77, Error::DeviceFailure),
    ] {
        let mut vault = Vault {
            verdict: Some(verdict),
            ..Vault::with_capacity(1)
        };
        assert_eq!(store.write(&mut vault, &record(1, 128)), Err(error));
        assert_eq!(store.read(&mut vault, Some(1), &mut [0; 128]), Err(error));
        assert_eq!(store.clear(&mut vault, 1), Err(error));
    }
}

#[test]
fn a_store_that_never_finishes_is_given_up() {
    let steps = program();
    let store = RecordStore::new(&table(&steps));
    let mut vault = Vault {
        laziness: u64::MAX,
        ..Vault::with_capacity(1)
    };
    let outcome = store.write(&mut vault, &record(1, 128));
    assert_eq!(outcome, Err(Error::TimeExhausted));
    assert_eq!(vault.operation, u64::MAX);
    vault.laziness = 0;
    vault.operation = 77;
    let missing = RecordStore::new(&table(&[]));
    let outcome = missing.write(&mut vault, &record(1, 128));
    assert_eq!(outcome, Err(Error::Unsupported));
}

fn run(
    host: &mut Simulator,
    steps: &[(SerializationInstruction, u64, u64)],
    input: u64,
) -> Result<Option<u64>> {
    let action = SerializationAction::ExecuteOperation;
    let steps: Vec<_> = steps
        .iter()
        .map(|(instruction, position, value)| step(action, *instruction, memory(*position), *value))
        .collect();
    RecordStore::new(&table(&steps)).perform(host, action, input)
}

fn quad_word(host: &Simulator, position: u64) -> u64 {
    u64::from_le_bytes(host.load(position, 8).try_into().unwrap())
}

#[test]
fn variables_are_loaded_combined_and_stored() {
    use SerializationInstruction as Instruction;
    let mut host = Simulator::default();
    host.store(0x100, &7_u64.to_le_bytes());
    host.store(0x108, &5_u64.to_le_bytes());
    let steps = [
        (Instruction::NoOperation, 0, 0),
        (Instruction::LoadFirstVariable, 0x100, 0),
        (Instruction::LoadSecondVariable, 0x108, 0),
        (Instruction::Add, 0, 0),
        (Instruction::StoreFirstVariable, 0x110, 0),
        (Instruction::Subtract, 0, 0),
        (Instruction::StoreFirstVariable, 0x118, 0),
        (Instruction::AddValue, 0x100, 100),
        (Instruction::SubtractValue, 0x108, 6),
        (Instruction::WriteRegister, 0x120, 9),
        (Instruction::WriteRegisterValue, 0x128, 9),
        (Instruction::ReadRegister, 0x100, 9),
    ];
    assert_eq!(run(&mut host, &steps, 0x55), Ok(Some(107)));
    let results = [0x100, 0x108, 0x110, 0x118, 0x120, 0x128].map(|at| quad_word(&host, at));
    assert_eq!(results, [107, u64::MAX, 12, 7_u64.wrapping_neg(), 0x55, 9]);
}

#[test]
fn programs_skip_and_jump() {
    use SerializationInstruction as Instruction;
    let mut host = Simulator::default();
    host.store(0x100, &3_u64.to_le_bytes());
    let countdown = [
        (Instruction::SubtractValue, 0x100, 1),
        (Instruction::AddValue, 0x108, 10),
        (Instruction::SkipNextIfTrue, 0x100, 0),
        (Instruction::GoTo, 0, 0),
        (Instruction::ReadRegister, 0x108, 0),
    ];
    assert_eq!(run(&mut host, &countdown, 0), Ok(Some(30)));
    let forward = [
        (Instruction::GoTo, 0, 2),
        (Instruction::Unknown(99), 0, 0),
        (Instruction::NoOperation, 0, 0),
    ];
    assert_eq!(run(&mut host, &forward, 4), Ok(Some(4)));
    let skip = [(Instruction::SkipNextIfTrue, 0x100, 0)];
    assert_eq!(run(&mut host, &skip, 4), Ok(Some(4)));
}

#[test]
fn hostile_programs_end() {
    use SerializationInstruction as Instruction;
    let mut host = Simulator::default();
    let endless = [
        (Instruction::NoOperation, 0, 0),
        (Instruction::NoOperation, 0, 0),
        (Instruction::AddValue, 0x100, 1),
        (Instruction::GoTo, 0, 0),
    ];
    assert_eq!(run(&mut host, &endless, 0), Err(Error::OperationsExhausted));
    assert_eq!(quad_word(&host, 0x100), (1 << 18) + 1);
    for target in [2, u64::MAX] {
        let lost = [(Instruction::GoTo, 0, target)];
        assert_eq!(run(&mut host, &lost, 0), Err(Error::IndexOutOfBounds));
    }
    let unknown = [(Instruction::Unknown(99), 0, 0)];
    assert_eq!(run(&mut host, &unknown, 0), Err(Error::InvalidInstruction));
    assert_eq!(run(&mut host, &[], 0), Ok(None));
}

#[test]
fn stalls_take_their_time_and_never_add_up_to_a_hang() {
    use SerializationInstruction as Instruction;
    let mut host = Simulator::default();
    let elapsed = |host: &mut Simulator, steps: &[(Instruction, u64, u64)]| {
        let before = host.clock;
        let outcome = run(host, steps, 0);
        (outcome, (host.clock - before) / 10)
    };
    for (asked, granted) in [(0, 1), (1, 1), (50, 50), (1_000_000, 1_000_000)] {
        let stall = [(Instruction::Stall, 0, asked)];
        assert_eq!(elapsed(&mut host, &stall), (Ok(Some(0)), granted));
    }
    for asked in [1_000_001, u64::MAX] {
        let stall = [(Instruction::Stall, 0, asked)];
        assert_eq!(elapsed(&mut host, &stall), (Err(Error::TimeExhausted), 0));
    }
    let sleepless = [(Instruction::Stall, 0, 50), (Instruction::GoTo, 0, 0)];
    let (outcome, duration) = elapsed(&mut host, &sleepless);
    assert_eq!((outcome, duration), (Err(Error::TimeExhausted), 1_000_000));
    let done = [(Instruction::StallWhileTrue, 0x100, 1)];
    assert_eq!(elapsed(&mut host, &done), (Ok(Some(0)), 0));
    host.store(0x108, &20_u64.to_le_bytes());
    let waiting = [
        (Instruction::LoadFirstVariable, 0x108, 0),
        (Instruction::StallWhileTrue, 0x100, 0),
    ];
    let (outcome, duration) = elapsed(&mut host, &waiting);
    assert_eq!((outcome, duration), (Err(Error::TimeExhausted), 1_000_000));
    host.react = Some(|host, location, _| {
        let reads = host.registers.entry("reads".to_owned()).or_insert(0);
        *reads += u64::from(location == (Location::Memory { address: 0x100 }));
        if *reads == 4 {
            host.store(0x100, &[1]);
        }
    });
    assert_eq!(elapsed(&mut host, &waiting), (Ok(Some(0)), 60));
}

#[test]
fn a_table_cannot_ask_for_endless_patience() {
    let steps = program();
    let store = RecordStore::new(&table(&steps));
    for (timings, expected) in [
        (0xFFFF_FFFF, 1),
        (1 << 32, 1),
        (5_000_000 << 32, 5),
        (u64::MAX, 60),
    ] {
        let mut vault = Vault {
            laziness: u64::MAX,
            timings,
            ..Vault::with_capacity(1)
        };
        let outcome = store.write(&mut vault, &record(1, 128));
        assert_eq!(outcome, Err(Error::TimeExhausted));
        assert_eq!(vault.host.clock / 10_000_000, expected, "{timings:#X}");
    }
}

#[test]
fn data_moves_between_bases() {
    use SerializationInstruction as Instruction;
    let mut host = Simulator::default();
    host.store(0x100, &0x4000_u64.to_le_bytes());
    host.store(0x108, &0x6000_u64.to_le_bytes());
    host.store(0x110, &0x20_u64.to_le_bytes());
    host.store(0x118, &11_u64.to_le_bytes());
    host.store(0x4020, b"hello world");
    let steps = [
        (Instruction::SetSourceBase, 0x100, 0),
        (Instruction::SetDestinationBase, 0x108, 0),
        (Instruction::LoadSecondVariable, 0x118, 0),
        (Instruction::MoveData, 0x110, 0),
    ];
    assert_eq!(run(&mut host, &steps, 0), Ok(Some(0)));
    assert_eq!(host.load(0x6020, 11), b"hello world");
    host.store(0x118, &u64::MAX.to_le_bytes());
    assert_eq!(run(&mut host, &steps, 0), Err(Error::ValueOutOfRange));
}

#[test]
fn moves_cannot_add_up_without_end() {
    use SerializationInstruction as Instruction;
    let mut host = Simulator::default();
    host.store(0x100, &0x4000_u64.to_le_bytes());
    host.store(0x108, &1_u64.to_le_bytes());
    host.store(0x110, &(1_u64 << 26).to_le_bytes());
    let steps = [
        (Instruction::SetSourceBase, 0x100, 0),
        (Instruction::SetDestinationBase, 0x100, 0),
        (Instruction::LoadSecondVariable, 0x108, 0),
        (Instruction::MoveData, 0x118, 0),
        (Instruction::LoadSecondVariable, 0x110, 0),
        (Instruction::MoveData, 0x118, 0),
    ];
    assert_eq!(run(&mut host, &steps[..4], 0), Ok(Some(0)));
    assert_eq!(run(&mut host, &steps, 0), Err(Error::ValueOutOfRange));
    host.store(0x108, &[0]);
    host.react = Some(|host, location, _| {
        if matches!(location, Location::Memory { address: 0x4000.. }) {
            host.failure = Some(Error::DeviceFailure);
        }
    });
    let longest = run(&mut host, &steps, 0);
    assert_eq!(longest, Err(Error::DeviceFailure));
}

#[test]
fn gremlins_cannot_hold_the_store() {
    let steps = program();
    let store = RecordStore::new(&table(&steps));
    Gremlin::torment(|gremlin| {
        store.count(gremlin).ok();
        store.next_identifier(gremlin).ok();
        store.write(gremlin, &record(7, 0x90)).ok();
        let mut buffer = [0; 0x100];
        let length = store.read(gremlin, Some(7), &mut buffer);
        assert!(length.is_err() || length.is_ok_and(|length| length <= Some(0x100)));
        store.clear(gremlin, 7).ok();
    });
}
