// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Deliberate hardware errors, planted and triggered through the actions of the injection table.

use crate::foundation::address::AddressSpace;
use crate::foundation::error::{Error, Result};
use crate::foundation::layout::{Layout, wide};
use crate::foundation::list::List;
use crate::foundation::platform::{CacheExtent, Platform};
use crate::foundation::reader::Reader;
use crate::foundation::writer::Writer;
use crate::hardware::action::{Access, Phases};
use crate::hardware::memory;
use crate::table::diagnosis::injection::{
    ComponentError, ComponentKinds, ErrorInjection, ExpressLocation, InjectableErrors,
    InjectionAction, InjectionInstruction, InjectionStatus, InjectionStep, InjectionTarget,
    TargetValidity,
};

const TARGET_LENGTH: usize = 36;
const VENDOR_OFFSET: u64 = 4;
const EXTENSION: u64 = 36;
const COMPONENT_COUNT: u64 = 42;
const COMPONENTS: u64 = 44;
const COMPONENT_LENGTH: usize = 32;
const EXTENSION_HEADER_LENGTH: usize = 8;

const TRIGGER_HEADER_LENGTH: usize = 16;
const STEP_LENGTH: usize = 32;
const MOST_TRIGGER_STEPS: u32 = 1 << 10;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Target {
    pub processor: Option<u32>,
    pub memory: Option<MemoryTarget>,
    pub express: Option<ExpressLocation>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct MemoryTarget {
    pub address: u64,
    pub mask: u64,
}

#[derive(Clone, Copy, Debug)]
pub struct Injector<'data> {
    steps: List<'data, InjectionStep>,
}

impl<'data> Injector<'data> {
    #[must_use]
    pub const fn new(table: &ErrorInjection<'data>) -> Self {
        Self { steps: table.steps }
    }

    pub fn supported(&self, platform: &mut dyn Platform) -> Result<InjectableErrors> {
        self.capabilities(platform, InjectionAction::GetErrorKinds)
            .map(InjectableErrors::from_bits)
    }

    pub fn supported_components(&self, platform: &mut dyn Platform) -> Result<ComponentKinds> {
        self.capabilities(platform, InjectionAction::GetComponentErrorKinds)
            .map(ComponentKinds::from_bits)
    }

    pub fn vendor_address(&self, platform: &mut dyn Platform) -> Result<Option<u64>> {
        let Some(address) = self.target_address()? else {
            return Ok(None);
        };
        let mut offset = [0; size_of::<u32>()];
        memory::read(platform, address.wrapping_add(VENDOR_OFFSET), &mut offset)?;
        let offset = u32::from_le_bytes(offset);
        Ok((offset != 0).then_some(address.wrapping_add(offset.into())))
    }

    pub fn inject(
        &self,
        platform: &mut dyn Platform,
        errors: InjectableErrors,
        target: &Target,
    ) -> Result<()> {
        let errors = errors.to_bits()?;
        self.operate(platform, |platform| match self.target_address()? {
            Some(address) => describe(platform, address, errors, target, false),
            None if *target == Target::default() => self
                .request(platform, InjectionAction::SetErrorKind, errors.into())
                .map(drop),
            None => Err(Error::Unsupported),
        })
    }

    pub fn inject_components(
        &self,
        platform: &mut dyn Platform,
        kinds: ComponentKinds,
        components: &[ComponentError],
        target: &Target,
    ) -> Result<()> {
        let kinds = kinds.to_bits()?;
        self.operate(platform, |platform| {
            let address = self.target_address()?.ok_or(Error::Unsupported)?;
            list_components(platform, address, components)?;
            describe(platform, address, kinds, target, true)
        })
    }

    fn capabilities(&self, platform: &mut dyn Platform, action: InjectionAction) -> Result<u32> {
        Ok(self.request(platform, action, 0)?.try_into()?)
    }

    fn target_address(&self) -> Result<Option<u64>> {
        for step in &self.steps {
            let step = step?;
            let is_target = step.action == InjectionAction::SetErrorKindWithAddress
                && step.instruction == InjectionInstruction::WriteRegister
                && step.register.space == AddressSpace::SystemMemory;
            if is_target {
                return Ok(Some(step.register.address));
            }
        }
        Ok(None)
    }

    fn operate(
        &self,
        platform: &mut dyn Platform,
        select: impl FnOnce(&mut dyn Platform) -> Result<()>,
    ) -> Result<()> {
        self.perform(platform, InjectionAction::BeginOperation, 0)?;
        let outcome = select(platform)
            .and_then(|()| self.execute(platform))
            .and_then(|()| self.trigger(platform));
        let end = self.perform(platform, InjectionAction::EndOperation, 0);
        outcome?;
        end.map(drop)
    }

    fn execute(&self, platform: &mut dyn Platform) -> Result<()> {
        let phases = Phases {
            timings: InjectionAction::GetOperationTimings,
            execution: InjectionAction::ExecuteOperation,
            progress: InjectionAction::CheckBusyStatus,
            status: InjectionAction::GetCommandStatus,
        };
        let status = phases.complete(platform, |platform, action| {
            self.perform(platform, action, 0)
        })?;
        match InjectionStatus::from(status) {
            InjectionStatus::Success => Ok(()),
            InjectionStatus::InvalidAccess => Err(Error::ValueOutOfRange),
            _ => Err(Error::DeviceFailure),
        }
    }

    fn trigger(&self, platform: &mut dyn Platform) -> Result<()> {
        let address = self.request(platform, InjectionAction::GetTriggerTable, 0)?;
        let mut header = [0; TRIGGER_HEADER_LENGTH];
        memory::read(platform, address, &mut header)?;
        let [header_length, _, length, count] = <[u32; 4]>::decode(&mut Reader::new(&header))?;
        let mut bytes = [0; STEP_LENGTH];
        let stride = wide(bytes.len());
        let expected = u64::from(count)
            .saturating_mul(stride)
            .saturating_add(header_length.into());
        if count > MOST_TRIGGER_STEPS || expected != u64::from(length) {
            return Err(Error::InvalidStructure { position: 12 });
        }
        let mut address = address.wrapping_add(header_length.into());
        for _ in 0..count {
            memory::read(platform, address, &mut bytes)?;
            let step: InjectionStep = Reader::new(&bytes).read()?;
            if step.action == InjectionAction::TriggerError {
                follow(platform, &step, &mut 0)?;
            }
            address = address.wrapping_add(stride);
        }
        Ok(())
    }

    pub fn perform(
        &self,
        platform: &mut dyn Platform,
        action: InjectionAction,
        input: u64,
    ) -> Result<Option<u64>> {
        let mut value = input;
        let mut has_steps = false;
        for step in &self.steps {
            let step = step?;
            if step.action == action {
                has_steps = true;
                follow(platform, &step, &mut value)?;
            }
        }
        Ok(has_steps.then_some(value))
    }

    fn request(
        &self,
        platform: &mut dyn Platform,
        action: InjectionAction,
        input: u64,
    ) -> Result<u64> {
        self.perform(platform, action, input)?
            .ok_or(Error::Unsupported)
    }
}

fn describe(
    platform: &mut dyn Platform,
    address: u64,
    errors: u32,
    target: &Target,
    has_components: bool,
) -> Result<()> {
    let mut bytes = [0; TARGET_LENGTH];
    memory::read(platform, address, &mut bytes)?;
    let offered: InjectionTarget = Reader::new(&bytes).read()?;
    let memory = target.memory.unwrap_or_default();
    let chosen = InjectionTarget {
        errors,
        vendor_offset: offered.vendor_offset,
        validity: TargetValidity {
            has_processor: target.processor.is_some(),
            has_memory: target.memory.is_some(),
            has_express: target.express.is_some(),
            has_components,
        },
        processor: target.processor.unwrap_or_default(),
        memory_address: memory.address,
        memory_mask: memory.mask,
        express_location: target.express.unwrap_or_default(),
    };
    Writer::new(&mut bytes).write(&chosen)?;
    memory::write(platform, address, &bytes)
}

fn list_components(
    platform: &mut dyn Platform,
    address: u64,
    components: &[ComponentError],
) -> Result<()> {
    let mut header = [0; EXTENSION_HEADER_LENGTH];
    memory::read(platform, address.wrapping_add(EXTENSION), &mut header)?;
    let length = u32::decode(&mut Reader::new(&header))?;
    let count = u16::try_from(components.len()).map_err(|_| Error::InsufficientSpace)?;
    let mut bytes = [0; COMPONENT_LENGTH];
    let stride = wide(bytes.len());
    let needed = u64::from(count).saturating_mul(stride);
    let available = u64::from(length).saturating_sub(COMPONENTS.saturating_sub(EXTENSION));
    if needed > available {
        return Err(Error::InsufficientSpace);
    }
    let mut position = address.wrapping_add(COMPONENTS);
    for component in components {
        Writer::new(&mut bytes).write(component)?;
        memory::write(platform, position, &bytes)?;
        position = position.wrapping_add(stride);
    }
    let position = address.wrapping_add(COMPONENT_COUNT);
    memory::write(platform, position, &count.to_le_bytes())
}

fn follow(platform: &mut dyn Platform, step: &InjectionStep, value: &mut u64) -> Result<()> {
    let access = Access::of(step);
    match step.instruction {
        InjectionInstruction::ReadRegister => *value = access?.read(platform)?,
        InjectionInstruction::ReadRegisterValue => {
            *value = (access?.read(platform)? == step.value).into();
        }
        InjectionInstruction::WriteRegister => access?.write(platform, *value)?,
        InjectionInstruction::WriteRegisterValue => access?.write(platform, step.value)?,
        InjectionInstruction::NoOperation => {}
        InjectionInstruction::FlushCacheLine => platform.flush(CacheExtent::Line {
            address: step.register.address,
        }),
        InjectionInstruction::Unknown(_) => return Err(Error::InvalidInstruction),
    }
    Ok(())
}
