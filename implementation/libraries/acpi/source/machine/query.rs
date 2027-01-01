// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Queries: predefined objects evaluated by name, with typed arguments and typed answers.

use crate::foundation::bits::Bits;
use crate::foundation::error::Result;
use crate::foundation::name::Segment;
use crate::machine::host::Host;
use crate::machine::namespace::Node;
use crate::machine::object::Object;
use crate::machine::shape::{Elements, Shape, UNKNOWN, pack_known};
use crate::machine::state::Machine;
use crate::machine::value::Value;

pub(crate) trait Argument<'data> {
    fn object(self) -> Result<Object<'data>>;
}

impl<'data, Number: Bits> Argument<'data> for Number {
    fn object(self) -> Result<Object<'data>> {
        self.pack().map(Object::Integer)
    }
}

impl<'data, Number: Bits> Argument<'data> for Option<Number> {
    fn object(self) -> Result<Object<'data>> {
        self.map_or(Ok(UNKNOWN), pack_known).map(Object::Integer)
    }
}

impl<'data> Argument<'data> for &'data [u8] {
    fn object(self) -> Result<Object<'data>> {
        Ok(Object::Buffer(self))
    }
}

impl Machine<'_> {
    pub fn query<'machine, Answer: Shape<'machine>>(
        &'machine mut self,
        host: &mut dyn Host,
        node: Node,
        name: Segment,
        arguments: &[Object<'_>],
    ) -> Result<Option<Answer>> {
        let Some(target) = self.child(node, name) else {
            return Ok(None);
        };
        let task = self.spawn(target, arguments)?;
        let value = match self.conclude_task(host, task)? {
            value @ Value::Integer { .. } if Answer::HOLDS_BYTES => Value::Buffer {
                block: self.with_collection(|machine| machine.convert_to_buffer(value))?,
            },
            Value::NodeReference { slot } => Value::Alias { slot },
            value => value,
        };
        Elements::single(self.memory.view(value)).take().map(Some)
    }

    pub fn query_inherited<'machine, Answer: Shape<'machine>>(
        &'machine mut self,
        host: &mut dyn Host,
        node: Node,
        name: Segment,
    ) -> Result<Option<Answer>> {
        let mut current = node;
        while self.child(current, name).is_none() {
            match self.parent(current) {
                Some(parent) => current = parent,
                None => return Ok(None),
            }
        }
        self.query(host, current, name, &[])
    }
}

macro_rules! interface {
    ($visibility:vis struct $name:ident { $($methods:tt)* }) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        $visibility struct $name {
            node: $crate::machine::namespace::Node,
        }

        impl $name {
            #[must_use]
            pub const fn new(node: $crate::machine::namespace::Node) -> Self {
                Self { node }
            }

            #[must_use]
            pub const fn node(self) -> $crate::machine::namespace::Node {
                self.node
            }
        }

        $crate::machine::query::interface!($name { $($methods)* });
    };
    ($name:ident {
        $(
            $method:ident $(<$lifetime:lifetime $(, $shape:ident)?>)?
            ($($argument:ident: $kind:ty),* $(,)?) $(-> $answer:ty)?
                = $($scope:ident)? $object:literal,
        )*
    }) => {
        impl $name {
            $(
                $crate::machine::query::interface!(
                    @method $method [$($lifetime $(, $shape)?)?] ($($argument: $kind),*)
                    [$($answer)?] [$($scope)?] $object
                );
            )*
        }
    };
    (@method $method:ident $generics:tt $arguments:tt [] $scope:tt $object:literal) => {
        $crate::machine::query::interface!(
            @method $method $generics $arguments [()] $scope $object
        );
    };
    (
        @method $method:ident [$($lifetime:lifetime $(, $shape:ident)?)?]
        ($($argument:ident: $kind:ty),*) [$answer:ty] [] $object:literal
    ) => {
        pub fn $method $(<$lifetime $(, $shape: $crate::machine::shape::Shape<$lifetime>)?>)? (
            self,
            machine: &$($lifetime)? mut $crate::machine::state::Machine<'_>,
            host: &mut dyn $crate::machine::host::Host,
            $($argument: $kind,)*
        ) -> $crate::foundation::error::Result<Option<$answer>> {
            machine.query(
                host,
                self.node(),
                $crate::foundation::name::Segment::literal(*$object),
                &[$($crate::machine::query::Argument::object($argument)?),*],
            )
        }
    };
    (
        @method $method:ident [$($lifetime:lifetime)?] ()
        [$answer:ty] [inherited] $object:literal
    ) => {
        pub fn $method $(<$lifetime>)? (
            self,
            machine: &$($lifetime)? mut $crate::machine::state::Machine<'_>,
            host: &mut dyn $crate::machine::host::Host,
        ) -> $crate::foundation::error::Result<Option<$answer>> {
            machine.query_inherited(
                host,
                self.node(),
                $crate::foundation::name::Segment::literal(*$object),
            )
        }
    };
}
pub(crate) use interface;

interface! {
    pub struct Device {}
}
