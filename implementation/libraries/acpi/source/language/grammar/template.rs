// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Resource macros in context: arguments in the tree become finished descriptors.

use core::fmt::{self, Write};

use crate::bytecode::operation::Operation;
use crate::foundation::error::{Error, Result};
use crate::foundation::layout::wide;
use crate::foundation::name::Segment;
use crate::foundation::reader::Reader;
use crate::foundation::slice::padded;
use crate::language::document::diagnostic::{Outcome, Problem};
use crate::language::grammar::construct;
use crate::language::grammar::resource::{
    Arguments, Content, Field, List, Macro, is_end_of_dependents, macro_at, recognize,
};
use crate::language::lexicon::literal::{Characters, quote};
use crate::language::syntax::parser::Parser;
use crate::language::syntax::printer::{Digits, LINE, Printer, ROW, Written, buffer_columns};
use crate::language::syntax::tree::{Cell, Finished, Kind, Node, Tree};
use crate::resource::descriptor;
use crate::resource::template::END;

impl Parser<'_, '_> {
    pub(crate) fn close_resource(&mut self, node: Node, kind: Kind) -> Outcome<Node> {
        match kind {
            Kind::Macro(index) => {
                macro_at(index).map_or(Ok(node), |entry| self.close_macro(node, entry))
            }
            Kind::Template => self.close_template(node),
            _ => self.close_connection(node),
        }
    }

    fn close_macro(&mut self, node: Node, entry: &Macro) -> Outcome<Node> {
        let label = self.label(node, entry)?;
        self.check_source(node, entry)?;
        let position = self.tree.position(node);
        let descriptor = self.tree.add_data(position, |tree, writer| {
            let arguments = gather(tree, node, entry)?;
            entry.assemble(&arguments, |bytes| writer.append(bytes))
        })?;
        let is_choice =
            entry.list == List::Descriptors || is_end_of_dependents(self.tree.bytes(descriptor));
        let parent = self.tree.parent(node).filter(|_| is_choice);
        if parent.is_some_and(|parent| matches!(self.tree.kind(parent), Kind::Macro(_))) {
            return Err(self.tree.problem(node, Problem::MisplacedTerm));
        }
        if entry.list == List::Descriptors {
            self.tree.insert_before(node, descriptor);
            let first = self.tree.child(node, entry.fields.len());
            let mut next = first;
            while let Some(dependent) = next {
                next = self.tree.next(dependent);
                self.tree.insert_before(node, dependent);
            }
            let last = self.tree.previous(node).unwrap_or(descriptor);
            self.tree.remove(node);
            return Ok(last);
        }
        self.tree.remove(node);
        self.tree.settle(node, descriptor);
        self.tree.set_value(node, label);
        Ok(self.attach(node))
    }

    fn filled(&self, node: Node, entry: &Macro, content: Content, kind: Kind) -> Option<Node> {
        let mut fields = entry.fields.iter();
        let position = fields.position(|field| field.content == content)?;
        let argument = self.tree.child(node, position)?;
        (self.tree.kind(argument) == kind).then_some(argument)
    }

    fn check_source(&self, node: Node, entry: &Macro) -> Outcome<()> {
        let has_index = entry
            .fields
            .iter()
            .any(|field| field.content == Content::Index);
        let index = self.filled(node, entry, Content::Index, Kind::Integer);
        let source = self.filled(node, entry, Content::Source, Kind::Text);
        let lonely = source.filter(|_| has_index && index.is_none());
        lonely.map_or(Ok(()), |source| {
            Err(self.tree.problem(source, Problem::TooFewArguments))
        })
    }

    fn label(&self, node: Node, entry: &Macro) -> Outcome<u64> {
        let Some(name) = self.filled(node, entry, Content::Name, Kind::Name) else {
            return Ok(0);
        };
        let path = self.tree.path(name);
        let label = path.lone_segment();
        let label = label.ok_or_else(|| self.tree.problem(name, Problem::InvalidName))?;
        Ok(u32::from_le_bytes(label.bytes()).into())
    }

    fn close_template(&mut self, node: Node) -> Outcome<Node> {
        let position = self.tree.position(node);
        let descriptors = self.tree.children(node);
        let length = descriptors
            .map(|descriptor| self.tree.bytes(descriptor).len())
            .fold(END.len(), usize::saturating_add);
        let count = self.tree.add_leaf(Kind::Integer, wide(length), position)?;
        match self.tree.first(node) {
            Some(first) => self.tree.insert_before(first, count),
            None => self.tree.append(node, count),
        }
        let end = self.tree.add_leaf(Kind::Data, 0, position)?;
        self.tree.append(node, end);
        self.tree.extend(end, &END)?;
        self.tree.set_kind(node, Kind::Operation(Operation::Buffer));
        Ok(node)
    }

    fn close_connection(&mut self, node: Node) -> Outcome<Node> {
        let Some(content) = self.tree.first(node) else {
            return Ok(node);
        };
        match self.tree.kind(content) {
            Kind::Name => (),
            Kind::Data if self.tree.next(content).is_none() => self.tree.extend(content, &END)?,
            _ => {
                let run = self.only_run(content);
                let run = run.ok_or_else(|| self.tree.problem(content, Problem::MisplacedTerm))?;
                self.tree.replace(content, run);
            }
        }
        Ok(node)
    }

    fn only_run(&self, buffer: Node) -> Option<Node> {
        let run = self.tree.last(buffer)?;
        let size = self
            .tree
            .first(buffer)
            .and_then(|size| self.tree.integer(size))?;
        let is_whole = size == u64::try_from(self.tree.bytes(run).len()).ok()?;
        (is_whole && self.tree.is(buffer, Operation::Buffer)).then_some(run)
    }
}

pub(crate) fn read_label(tree: &Tree<'_, impl AsRef<[Cell]>>, descriptor: Node) -> Option<Segment> {
    let value = tree.value(descriptor);
    let [first, second, third, fourth, ..] = value.to_le_bytes();
    Segment::from_bytes([first, second, third, fourth]).ok()
}

fn gather<'tree>(
    tree: &'tree Finished<'_, '_>,
    node: Node,
    entry: &Macro,
) -> Result<Arguments<'tree>> {
    let mut arguments = Arguments::default();
    let mut children = tree.children(node);
    for (field, number) in entry.fields.iter().zip(&mut arguments.numbers) {
        let Some(child) = children.next() else {
            break;
        };
        let text = || (tree.kind(child) == Kind::Text).then(|| tree.characters(child));
        match field.content {
            Content::Number(_) => *number = tree.value(child),
            Content::Index => {
                arguments.index = tree.integer(child).map(u8::try_from).transpose()?;
            }
            Content::Source => arguments.source = text(),
            Content::Label => arguments.label = text(),
            Content::Vendor => {
                let run = tree.last(child);
                arguments.vendor = run.map_or_default(|run| tree.bytes(run));
            }
            Content::Name | Content::Copy(_) => (),
        }
    }
    let Some(run) = children.next() else {
        return Ok(arguments);
    };
    match entry.list {
        List::Lines { width, .. } => {
            for line in tree.bytes(run) {
                let bit = 1_u64.wrapping_shl(u32::from(*line));
                if u32::from(*line) >= width || arguments.lines & bit != 0 {
                    return Err(Error::ValueOutOfRange);
                }
                arguments.lines |= bit;
            }
        }
        _ => arguments.list = tree.bytes(run),
    }
    Ok(arguments)
}

pub(crate) fn split<'tree>(
    tree: &'tree Finished<'_, '_>,
    run: Node,
) -> impl Iterator<Item = Reader<'tree>> {
    let mut rest = Reader::at(tree.bytes(run), tree.position(run));
    core::iter::from_fn(move || {
        let mut ahead = rest.clone();
        let length = match descriptor::open(&mut ahead) {
            Ok(_) => ahead.position().saturating_sub(rest.position()),
            Err(_) => rest.remaining().len(),
        };
        let descriptor = rest.split(length).ok()?;
        (!descriptor.is_empty()).then_some(descriptor)
    })
}

pub(crate) fn descriptors<'tree>(
    tree: &'tree Finished<'_, '_>,
    buffer: Node,
) -> impl Iterator<Item = (Node, Reader<'tree>)> {
    let runs = tree.children(buffer).skip(1);
    runs.flat_map(|run| split(tree, run).map(move |descriptor| (run, descriptor)))
}

pub(crate) fn is_template(tree: &Finished<'_, '_>, buffer: Node) -> bool {
    let mut is_complete = false;
    for (_, descriptor) in descriptors(tree, buffer) {
        let descriptor = descriptor.remaining();
        if is_complete || (descriptor != END && recognize(descriptor).is_none()) {
            return false;
        }
        is_complete = descriptor == END;
    }
    is_complete
}

fn is_implied(
    (field, number): (&Field, u64),
    arguments: &Arguments<'_>,
    label: Option<Segment>,
) -> bool {
    match field.content {
        Content::Number(_) => field.default == Some(number),
        Content::Copy(_) => true,
        Content::Index => arguments.index.is_none(),
        Content::Source => arguments.source.is_none(),
        Content::Label => arguments.label.is_none(),
        Content::Vendor => arguments.vendor.is_empty(),
        Content::Name => label.is_none(),
    }
}

impl Printer<'_, '_, '_, '_> {
    pub(crate) fn template(&mut self, buffer: Node) -> Written<bool> {
        let tree = self.tree;
        if !is_template(&tree, buffer) {
            return Ok(false);
        }
        self.write_str("ResourceTemplate () ")?;
        self.open('{', LINE)?;
        let mut is_dependent = false;
        for (run, descriptor) in descriptors(&tree, buffer) {
            let descriptor = descriptor.remaining();
            let Some((entry, arguments)) = recognize(descriptor) else {
                continue;
            };
            let is_start = entry.list == List::Descriptors;
            if is_dependent && (is_start || is_end_of_dependents(descriptor)) {
                self.close('}')?;
                is_dependent = false;
            }
            self.line()?;
            let label = read_label(&tree, run).filter(|_| tree.kind(run) == Kind::Data);
            self.descriptor(entry, &arguments, label)?;
            if is_start {
                self.write_char(' ')?;
                self.open('{', LINE)?;
                is_dependent = true;
            }
        }
        if is_dependent {
            self.close('}')?;
        }
        self.close('}')?;
        Ok(true)
    }

    pub(crate) fn connection(&mut self, node: Node) -> fmt::Result {
        let tree = self.tree;
        let Some(content) = tree.first(node) else {
            return Ok(());
        };
        if tree.kind(content) == Kind::Name {
            return self.name(content);
        }
        let bytes = tree.bytes(content);
        match bytes.strip_suffix(&END).and_then(recognize) {
            Some((entry, arguments)) if entry.list != List::Descriptors => {
                self.descriptor(entry, &arguments, None)
            }
            _ => self.raw(bytes),
        }
    }

    fn raw(&mut self, bytes: &[u8]) -> fmt::Result {
        self.write_str("RawDataBuffer () ")?;
        self.open('{', buffer_columns(bytes.len()))?;
        self.bytes(bytes)?;
        self.close('}')
    }

    fn descriptor(
        &mut self,
        entry: &Macro,
        arguments: &Arguments<'_>,
        label: Option<Segment>,
    ) -> fmt::Result {
        write!(self, "{} (", entry.word)?;
        let fields = entry.fields.iter().zip(arguments.numbers);
        let count = (1..)
            .zip(fields.clone())
            .filter(|(_, argument)| !is_implied(*argument, arguments, label))
            .last()
            .map_or(0, |(count, _)| count);
        for (index, (field, number)) in fields.take(count).enumerate() {
            if index != 0 {
                self.write_str(", ")?;
            }
            self.argument(field, number, arguments, label)?;
        }
        self.write_char(')')?;
        self.values(entry.list, arguments)
    }

    fn text(&mut self, text: Option<&Characters<'_>>) -> fmt::Result {
        quote(text.cloned().unwrap_or_default(), self)
    }

    fn argument(
        &mut self,
        field: &Field,
        number: u64,
        arguments: &Arguments<'_>,
        label: Option<Segment>,
    ) -> fmt::Result {
        if is_implied((field, number), arguments, label) && field.width == 0 {
            return Ok(());
        }
        match field.content {
            Content::Number(vocabulary) => self.number(vocabulary, number),
            Content::Copy(_) => Ok(()),
            Content::Index => {
                let index = arguments.index.map(|index| Digits(index.into()));
                index.map_or(Ok(()), |index| write!(self, "{index}"))
            }
            Content::Source => self.text(arguments.source.as_ref()),
            Content::Label => self.text(arguments.label.as_ref()),
            Content::Vendor => self.raw(arguments.vendor),
            Content::Name => label.map_or(Ok(()), |label| self.segment(label, construct::is_value)),
        }
    }

    fn values(&mut self, list: List, arguments: &Arguments<'_>) -> fmt::Result {
        match list {
            List::Absent | List::Descriptors => return Ok(()),
            List::Lines { width, .. } => {
                self.write_char(' ')?;
                self.open('{', ROW)?;
                for line in 0..width {
                    if arguments.lines.wrapping_shr(line) & 1 != 0 {
                        self.item()?;
                        write!(self, "{line}")?;
                    }
                }
            }
            List::Numbers { bytes } => {
                let width = usize::from(bytes).max(1);
                self.write_char(' ')?;
                self.open('{', buffer_columns(arguments.list.chunks(width).len()))?;
                if width == 1 {
                    self.bytes(arguments.list)?;
                    return self.close('}');
                }
                for value in arguments.list.chunks(width) {
                    self.item()?;
                    write!(self, "{}", Digits(u64::from_le_bytes(padded(value))))?;
                }
            }
        }
        self.close('}')
    }
}
