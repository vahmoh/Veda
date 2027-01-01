// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The crate root: the complete map of the library and the laws every line of it obeys.

#![no_std]
#![forbid(unsafe_code)]
#![deny(
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::string_slice,
    clippy::todo,
    clippy::unimplemented,
    clippy::unreachable,
    clippy::unwrap_used
)]

pub mod bytecode {
    pub(crate) mod arithmetic;
    pub mod assembly;
    pub mod attribute;
    pub mod decoder;
    pub mod field;
    pub mod length;
    pub mod operation;
    pub mod token;
}

pub mod device {
    pub mod configuration {
        pub mod bridge;
        pub mod capability;
        pub mod dependency;
        pub mod function;
        pub mod interrupt;
        pub mod locality;
        pub mod property;
        pub mod removal;
        pub mod resource;
        pub mod routing;
        pub mod status;
    }

    pub mod display {
        pub mod adapter;
        pub mod output;
    }

    pub mod identity {
        pub mod address;
        pub mod description;
        pub mod identifier;
        pub mod kind;
        pub mod location;
        pub mod notification;
    }

    pub mod platform {
        pub mod bandwidth;
        pub mod bus;
        pub mod clock;
        pub mod event;
        pub mod indicator;
        pub mod inventory;
        pub mod management;
        pub mod port;
    }

    pub mod power {
        pub mod battery;
        pub mod meter;
        pub mod radio;
        pub mod reference;
        pub mod resource;
        pub mod source;
        pub mod state;
    }

    pub mod processor {
        pub mod aggregator;
        pub mod continuous;
        pub mod coordination;
        pub mod idle;
        pub mod performance;
        pub mod quantity;
        pub mod throttling;
    }

    pub mod sensor {
        pub mod button;
        pub mod light;
        pub mod presence;
    }

    pub mod storage {
        pub mod controller;
        pub mod drive;
        pub mod floppy;
        pub mod health;
        pub mod label;
        pub mod scrubbing;
    }

    pub mod thermal {
        pub mod fan;
        pub mod relation;
        pub mod sensor;
        pub mod temperature;
        pub mod zone;
    }

    pub use crate::machine::query::Device;
}

mod execution {
    pub(crate) mod aggregate;
    pub(crate) mod availability;
    pub(crate) mod conversion;
    pub(crate) mod declaration;
    pub(crate) mod engine;
    pub(crate) mod field;
    pub(crate) mod initialization;
    pub(crate) mod loading;
    pub(crate) mod operator;
    pub(crate) mod region;
    pub(crate) mod service;
    pub(crate) mod storage;
    pub(crate) mod synchronization;
}

pub mod foundation {
    pub mod address;
    pub(crate) mod bits;
    pub mod checksum;
    pub mod decimal;
    pub mod error;
    pub mod identifier;
    pub mod layout;
    pub mod list;
    pub mod name;
    pub(crate) mod numeral;
    pub mod platform;
    pub mod reader;
    pub(crate) mod record;
    pub(crate) mod slice;
    pub mod text;
    pub(crate) mod variant;
    pub mod writer;
}

pub mod hardware {
    pub(crate) mod action;
    pub mod bus;
    pub mod channel;
    pub mod clock;
    pub mod control;
    pub mod controller;
    pub mod event;
    pub mod fixed;
    pub mod injection;
    #[cfg(target_has_atomic = "32")]
    pub mod lock;
    pub mod mailbox;
    pub mod map;
    pub mod memory;
    pub mod processor;
    pub mod record;
    pub mod register;
    pub mod signal;
    pub mod sleep;
    pub mod source;
    pub mod timer;
    pub mod watchdog;
}

pub mod language {
    pub mod document {
        pub mod definition;
        pub mod diagnostic;
        pub mod inclusion;
        pub mod program;
    }

    pub(crate) mod grammar {
        pub(crate) mod construct;
        pub(crate) mod field;
        pub(crate) mod resource;
        pub(crate) mod style;
        pub(crate) mod template;
    }

    pub(crate) mod lexicon {
        pub(crate) mod lexeme;
        pub(crate) mod literal;
        pub(crate) mod notation;
        pub(crate) mod predefined;
        pub(crate) mod vocabulary;
    }

    pub(crate) mod semantics {
        pub(crate) mod binding;
        pub(crate) mod constant;
        pub(crate) mod external;
        pub(crate) mod flow;
        pub(crate) mod inspection;
        pub(crate) mod surroundings;
        pub(crate) mod symbol;
        pub(crate) mod typing;
    }

    pub(crate) mod syntax {
        pub(crate) mod builder;
        pub(crate) mod encoder;
        pub(crate) mod lowering;
        pub(crate) mod parser;
        pub(crate) mod printer;
        pub(crate) mod tree;
    }
}

pub mod machine {
    pub(crate) mod collector;
    pub mod declaration;
    pub mod definition;
    pub mod host;
    pub(crate) mod memory;
    pub mod namespace;
    pub mod object;
    pub mod query;
    pub mod sequence;
    pub mod shape;
    pub mod state;
    pub mod task;
    pub(crate) mod value;
}

pub mod resource {
    pub mod address;
    pub mod channel;
    pub mod clock;
    pub mod descriptor;
    pub mod interrupt;
    pub mod pin;
    pub mod range;
    pub mod serial;
    pub mod source;
    pub mod template;
    pub mod vendor;
}

pub mod table {
    pub mod device {
        pub mod audio;
        pub mod battery;
        pub mod channel;
        pub mod counter;
        pub mod embedded;
        pub mod encryption;
        pub mod express;
        pub mod guest;
        pub mod isolation;
        pub mod mapping;
        pub mod remapping;
        pub mod secure;
        pub mod sound;
        pub mod translation;
        pub mod unified;
        pub mod virtualization;
    }

    pub mod diagnosis {
        pub mod action;
        pub mod console;
        pub mod dump;
        pub mod health;
        pub mod injection;
        pub mod node;
        pub mod performance;
        pub mod polling;
        pub mod port;
        pub mod record;
        pub mod serialization;
        pub mod source;
        pub mod status;
        pub mod trigger;
        pub mod watchdog;
    }

    pub mod firmware {
        pub mod alert;
        pub mod boot;
        pub mod data;
        pub mod emulation;
        pub mod fabric;
        pub mod graphic;
        pub mod internet;
        pub mod license;
        pub mod management;
        pub mod program;
        pub mod runtime;
        pub mod service;
    }

    pub mod memory {
        pub mod affinity;
        pub mod attribute;
        pub mod coherent;
        pub mod distance;
        pub mod link;
        pub mod module;
        pub mod persistent;
        pub mod power;
        pub mod proximity;
        pub mod region;
        pub mod reliability;
        pub mod scrubbing;
    }

    pub mod processor {
        pub mod allocation;
        pub mod capability;
        pub mod exception;
        pub mod idle;
        pub mod interrupt;
        pub mod partition;
        pub mod performance;
        pub mod quality;
        pub mod resource;
        pub mod timer;
        pub mod topology;
    }

    pub mod security {
        pub mod alliance;
        pub mod key;
        pub mod launch;
        pub mod measurement;
        pub mod mitigation;
        pub mod module;
        pub mod processor;
        pub mod protection;
    }

    pub mod system {
        pub mod control;
        pub mod directory;
        pub mod fixed;
        pub mod header;
        pub mod pointer;
    }
}

pub use foundation::error::{Error, Result};
pub use foundation::platform::Platform;
pub use language::document::program::Program;
pub use machine::host::Host;
pub use machine::namespace::Node;
pub use machine::object::Object;
pub use machine::state::Machine;
pub use table::system::header::Table;
