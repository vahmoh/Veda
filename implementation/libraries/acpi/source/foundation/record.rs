// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Describes records declaratively: one definition reads, writes and derives counts and offsets.

use core::marker::PhantomData;

use crate::foundation::bits::Bits;
use crate::foundation::error::{Error, Result};
use crate::foundation::layout::{Layout, Selected, length, measure, patch, size};
use crate::foundation::list::List;
use crate::foundation::reader::Reader;
use crate::foundation::text::Text;
use crate::foundation::variant::{close_span, open_span};
use crate::foundation::writer::Writer;

macro_rules! record {
    ($visibility:vis struct $name:ident $(<$lifetime:lifetime>)? { $($body:tt)* }) => {
        $crate::foundation::record::record! {
            $visibility struct $name $(<$lifetime>)?
            in $crate::foundation::record::Unbounded { $($body)* }
        }
    };
    (
        $visibility:vis struct $name:ident $(<$lifetime:lifetime>)?
        in $extent:ty { $($body:tt)* }
    ) => {
        $crate::foundation::record::record!(
            @collect [$visibility] [$name $($lifetime)?] [$extent] [] [] $($body)*
        );
    };
    (
        @collect $visibility:tt $name:tt $extent:tt $fields:tt [$($step:tt)*]
        _: $gap:literal, $($rest:tt)*
    ) => {
        $crate::foundation::record::record!(
            @collect $visibility $name $extent $fields [$($step)* (gap $gap)] $($rest)*
        );
    };
    (
        @collect $visibility:tt $name:tt $extent:tt $fields:tt [$($step:tt)*]
        _: align $alignment:literal, $($rest:tt)*
    ) => {
        $crate::foundation::record::record!(
            @collect $visibility $name $extent $fields [$($step)* (align $alignment)] $($rest)*
        );
    };
    (
        @collect $visibility:tt $name:tt $extent:tt $fields:tt [$($step:tt)*]
        _: $kind:ty = $constant:expr, $($rest:tt)*
    ) => {
        $crate::foundation::record::record!(
            @collect $visibility $name $extent $fields
            [$($step)* (constant $kind = $constant)] $($rest)*
        );
    };
    (
        @collect $visibility:tt $name:tt $extent:tt $fields:tt [$($step:tt)*]
        _: $kind:ty where $signature:expr, $($rest:tt)*
    ) => {
        $crate::foundation::record::record!(
            @collect $visibility $name $extent $fields
            [$($step)* (signature $kind = $signature)] $($rest)*
        );
    };
    (
        @collect $visibility:tt $name:tt $extent:tt $fields:tt [$($step:tt)*]
        let $offset:ident: $kind:ty = at $field:ident, $($rest:tt)*
    ) => {
        $crate::foundation::record::record!(
            @collect $visibility $name $extent $fields
            [$($step)* (offset $offset $kind)] $($rest)*
        );
    };
    (
        @collect $visibility:tt $name:tt $extent:tt $fields:tt [$($step:tt)*]
        let $length:ident: $kind:ty = size of $field:ident, $($rest:tt)*
    ) => {
        $crate::foundation::record::record!(
            @collect $visibility $name $extent $fields
            [$($step)* (size $length $kind = $field)] $($rest)*
        );
    };
    (
        @collect $visibility:tt $name:tt $extent:tt $fields:tt [$($step:tt)*]
        let $length:ident: $kind:ty = text of $field:ident, $($rest:tt)*
    ) => {
        $crate::foundation::record::record!(
            @collect $visibility $name $extent $fields
            [$($step)* (text $length $kind = $field)] $($rest)*
        );
    };
    (
        @collect $visibility:tt $name:tt $extent:tt $fields:tt [$($step:tt)*]
        let $selector:ident: $kind:ty = $field:ident, $($rest:tt)*
    ) => {
        $crate::foundation::record::record!(
            @collect $visibility $name $extent $fields
            [$($step)* (selector $selector $kind = $field)] $($rest)*
        );
    };
    (
        @collect $visibility:tt $name:tt $extent:tt [$($fields:tt)*] [$($step:tt)*]
        $field:ident: $kind:ty [$($place:tt)*], $($rest:tt)*
    ) => {
        $crate::foundation::record::record!(
            @collect $visibility $name $extent
            [$($fields)* { $visibility $field $kind [] }]
            [$($step)* (placed $field [$($place)*])]
            $($rest)*
        );
    };
    (
        @collect $visibility:tt $name:tt $extent:tt [$($fields:tt)*] [$($step:tt)*]
        $field:ident: $kind:ty $(= $default:expr)?, $($rest:tt)*
    ) => {
        $crate::foundation::record::record!(
            @collect $visibility $name $extent
            [$($fields)* { $visibility $field $kind [$($default)?] }]
            [$($step)* (field $field)]
            $($rest)*
        );
    };
    (
        @collect [$visibility:vis] [$name:ident $($lifetime:lifetime)?] $extent:tt
        [$({ [$exposure:vis] $field:ident $kind:ty [$($default:expr)?] })*] $steps:tt
    ) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        $visibility struct $name $(<$lifetime>)? {
            $($exposure $field: $kind,)*
        }

        impl$(<$lifetime>)? Default for $name$(<$lifetime>)? {
            fn default() -> Self {
                Self {
                    $($field: $crate::foundation::record::record!(@default $($default)?),)*
                }
            }
        }

        $crate::foundation::record::record!(
            @layout [$name $($lifetime)?] $extent [$($field)*] $steps
        );
    };
    (@default) => { Default::default() };
    (@default $default:expr) => { $default };
    (@layout [$name:ident] $extent:tt $fields:tt $steps:tt) => {
        impl<'data> $crate::foundation::layout::Layout<'data> for $name {
            $crate::foundation::record::record!(@methods 'data $extent $fields $steps);
        }
    };
    (@layout [$name:ident $lifetime:lifetime] $extent:tt $fields:tt $steps:tt) => {
        impl<$lifetime> $crate::foundation::layout::Layout<$lifetime> for $name<$lifetime> {
            $crate::foundation::record::record!(@methods $lifetime $extent $fields $steps);
        }
    };
    (@methods $lifetime:lifetime [$extent:ty] [$($field:ident)*] [$($step:tt)*]) => {
        fn decode(
            reader: &mut $crate::foundation::reader::Reader<$lifetime>,
        ) -> $crate::foundation::error::Result<Self> {
            let mut record = $crate::foundation::record::RecordReader::open::<$extent>(reader)?;
            $($crate::foundation::record::record!(@decode record $step);)*
            record.close::<$extent>(reader);
            Ok(Self { $($field),* })
        }

        fn encode(
            &self,
            writer: &mut $crate::foundation::writer::Writer<'_>,
        ) -> $crate::foundation::error::Result<()> {
            <$extent as $crate::foundation::record::Extent>::write(writer, |writer| {
                let mut record = $crate::foundation::record::RecordWriter::open::<$extent>(writer);
                $($crate::foundation::record::record!(@encode self record $step);)*
                record.close::<$extent>()
            })
        }
    };
    (@decode $record:ident (gap $gap:literal)) => { $record.skip($gap)?; };
    (@decode $record:ident (align $alignment:literal)) => { $record.align($alignment)?; };
    (@decode $record:ident (constant $kind:ty = $constant:expr)) => {
        $record.skip(size_of::<$kind>())?;
    };
    (@decode $record:ident (signature $kind:ty = $signature:expr)) => {
        $record.expect::<$kind>(&$signature)?;
    };
    (@decode $record:ident (offset $offset:ident $kind:ty)) => {
        let $offset = $record.selector::<$kind>()?;
    };
    (@decode $record:ident (size $length:ident $kind:ty = $field:ident)) => {
        let $length = $record.selector::<$kind>()?;
    };
    (@decode $record:ident (text $length:ident $kind:ty = $field:ident)) => {
        let $length = $record.selector::<$kind>()?;
    };
    (@decode $record:ident (selector $selector:ident $kind:ty = $field:ident)) => {
        let $selector = $record.selector::<$kind>()?;
    };
    (@decode $record:ident (field $field:ident)) => { let $field = $record.read()?; };
    (@decode $record:ident (placed $field:ident [at $begin:ident $(.. $end:ident)?])) => {
        let $field = $record.section($begin, 0 $(+ $end)?)?.read()?;
    };
    (@decode $record:ident (placed $field:ident [from $begin:ident])) => {
        let $field = $record.refer($begin).read()?;
    };
    (@decode $record:ident (placed $field:ident [text $length:ident from $begin:ident])) => {
        let $field = $record.text($begin, $length)?;
    };
    (@decode $record:ident (placed $field:ident [$count:tt from $begin:ident])) => {
        let $field = $record.counted($begin, $count)?.select($count)?;
    };
    (@decode $record:ident (placed $field:ident [scattered at $begin:ident])) => {
        let $field = $record.refer($begin).read()?;
    };
    (@decode $record:ident (placed $field:ident [$count:tt scattered at $begin:ident])) => {
        let $field = $record.scatter($begin, $count);
    };
    (@decode $record:ident (placed $field:ident [$count:tt scattered])) => {
        let $field = $record.scatter($record.position()?, $count);
    };
    (@decode $record:ident (placed $field:ident [until $end:ident])) => {
        let $field = $record.until($end)?.read()?;
    };
    (@decode $record:ident (placed $field:ident [within $size:literal])) => {
        let $field = $record.within($size)?.read()?;
    };
    (@decode $record:ident (placed $field:ident [span $length:ident])) => {
        let $field = $record.within($crate::foundation::layout::size($length))?.read()?;
    };
    (@decode $record:ident (placed $field:ident [span $length:ident at $begin:ident])) => {
        let $field = $record.counted($begin, $length)?
            .within($crate::foundation::layout::size($length))?
            .read()?;
    };
    (
        @decode $record:ident
        (placed $field:ident [$selector:tt filling $size:literal before $tail:literal])
    ) => {
        let $field = $record.select_filling($selector, $size, $tail)?;
    };
    (@decode $record:ident (placed $field:ident [$selector:tt within $size:literal])) => {
        let $field = $record.within($size)?.select($selector)?;
    };
    (@decode $record:ident (placed $field:ident [$selector:tt until $end:ident])) => {
        let $field = $record.select_until($selector, $end)?;
    };
    (@decode $record:ident (placed $field:ident [$selector:tt at $begin:ident .. $end:ident])) => {
        let $field = $record.section($begin, $end)?.select($selector)?;
    };
    (@decode $record:ident (placed $field:ident [$count:tt at $begin:ident])) => {
        let $field = $record.counted($begin, $count)?.select($count)?;
    };
    (@decode $record:ident (placed $field:ident [$count:tt .. at $begin:ident])) => {
        let $field = $record.counted($begin, $count)?.select_rest($count);
    };
    (@decode $record:ident (placed $field:ident [$count:tt .. fixed at $begin:ident])) => {
        let $field = $record.fixed($begin, $count)?;
    };
    (@decode $record:ident (placed $field:ident [$count:tt ..])) => {
        let $field = $record.select_rest($count);
    };
    (@decode $record:ident (placed $field:ident [$selector:tt])) => {
        let $field = $record.select($selector)?;
    };
    (@encode $self:ident $record:ident (gap $gap:literal)) => { $record.skip($gap)?; };
    (@encode $self:ident $record:ident (align $alignment:literal)) => {
        $record.align($alignment)?;
    };
    (@encode $self:ident $record:ident (constant $kind:ty = $constant:expr)) => {
        $record.write::<$kind>(&$constant)?;
    };
    (@encode $self:ident $record:ident (signature $kind:ty = $signature:expr)) => {
        $record.write::<$kind>(&$signature)?;
    };
    (@encode $self:ident $record:ident (offset $offset:ident $kind:ty)) => {
        let $offset = $record.offset::<$kind>()?;
    };
    (@encode $self:ident $record:ident (size $length:ident $kind:ty = $field:ident)) => {
        $record.size::<$kind>(&$self.$field)?;
    };
    (@encode $self:ident $record:ident (text $length:ident $kind:ty = $field:ident)) => {
        $record.write(&<$kind>::try_from($self.$field.length())?)?;
    };
    (@encode $self:ident $record:ident (selector $selector:ident $kind:ty = $field:ident)) => {
        let $selector = $record.selector::<$kind>(&$self.$field)?;
    };
    (@encode $self:ident $record:ident (field $field:ident)) => { $record.write(&$self.$field)?; };
    (@encode $self:ident $record:ident (placed $field:ident [scattered at $begin:ident])) => {
        $record.section(&$begin, |writer| writer.write(&$self.$field))?;
    };
    (@encode $self:ident $record:ident (placed $field:ident [from $begin:ident])) => {
        $record.attach(&$begin, $self.$field.is_absent(), |writer| {
            writer.write(&$self.$field)
        })?;
    };
    (
        @encode $self:ident $record:ident
        (placed $field:ident [text $length:ident from $begin:ident])
    ) => {
        $record.attach(
            &$begin,
            $self.$field.length() == 0,
            $crate::foundation::record::unterminated(&$self.$field),
        )?;
    };
    (@encode $self:ident $record:ident (placed $field:ident [$selector:tt from $begin:ident])) => {
        $record.attach(
            &$begin,
            $selector == 0,
            $crate::foundation::record::selected(&$self.$field, $selector),
        )?;
    };
    (
        @encode $self:ident $record:ident
        (placed $field:ident [$selector:tt scattered at $begin:ident])
    ) => {
        $record.section(&$begin, $crate::foundation::record::selected(&$self.$field, $selector))?;
    };
    (
        @encode $self:ident $record:ident
        (placed $field:ident [$count:tt .. fixed at $begin:ident])
    ) => {
        $record.reach(&$self.$field)?;
        $record.section(&$begin, $crate::foundation::record::selected(&$self.$field, $count))?;
    };
    (@encode $self:ident $record:ident (placed $field:ident [within $size:literal])) => {
        $record.add($crate::foundation::record::within($size, |writer| {
            writer.write(&$self.$field)
        }))?;
    };
    (@encode $self:ident $record:ident (placed $field:ident [span $length:ident])) => {
        $record.add(|writer| writer.write(&$self.$field))?;
    };
    (
        @encode $self:ident $record:ident
        (placed $field:ident [span $length:ident at $begin:ident])
    ) => {
        $record.section(&$begin, |writer| writer.write(&$self.$field))?;
    };
    (@encode $self:ident $record:ident (placed $field:ident [until $end:ident])) => {
        $record.add(|writer| writer.write(&$self.$field))?;
    };
    (
        @encode $self:ident $record:ident
        (placed $field:ident [$selector:tt filling $size:literal before $tail:literal])
    ) => {
        $record.fill($size, $tail, $crate::foundation::record::selected(&$self.$field, $selector))?;
    };
    (
        @encode $self:ident $record:ident
        (placed $field:ident [$selector:tt within $size:literal])
    ) => {
        $record.add($crate::foundation::record::within(
            $size,
            $crate::foundation::record::selected(&$self.$field, $selector),
        ))?;
    };
    (
        @encode $self:ident $record:ident
        (placed $field:ident [at $begin:ident $(.. $end:ident)?])
    ) => {
        $record.section(&$begin, |writer| writer.write(&$self.$field))?;
    };
    (
        @encode $self:ident $record:ident
        (placed $field:ident [$selector:tt $(..)? at $begin:ident $(.. $end:ident)?])
    ) => {
        $record.section(&$begin, $crate::foundation::record::selected(&$self.$field, $selector))?;
    };
    (@encode $self:ident $record:ident (placed $field:ident [$selector:tt $($rest:tt)*])) => {
        $record.add($crate::foundation::record::selected(&$self.$field, $selector))?;
    };
}
pub(crate) use record;

pub(crate) trait Extent {
    const ORIGIN: usize = 0;
    const SIZE: usize = 0;

    fn surroundings<'data>(_: &Reader<'data>) -> Option<Reader<'data>> {
        None
    }

    fn open<'data>(reader: &mut Reader<'data>) -> Result<Reader<'data>> {
        Ok(reader.clone())
    }

    fn leave<'data>(reader: &mut Reader<'data>, content: Reader<'data>) {
        *reader = content;
    }

    fn write(writer: &mut Writer<'_>, write: impl Fn(&mut Writer<'_>) -> Result<()>) -> Result<()> {
        write(writer)
    }

    fn close(_: &mut Writer<'_>, _: usize) -> Result<()> {
        Ok(())
    }
}

#[derive(Debug)]
pub(crate) struct Unbounded;

impl Extent for Unbounded {}

#[derive(Debug)]
pub(crate) struct Body<const ORIGIN: usize = 0>;

impl<const ORIGIN: usize> Extent for Body<ORIGIN> {
    const ORIGIN: usize = ORIGIN;

    fn leave<'data>(reader: &mut Reader<'data>, _: Reader<'data>) {
        reader.rest();
    }
}

#[derive(Debug)]
pub(crate) struct Span<Length, const POSITION: usize>(PhantomData<Length>);

impl<Length, const POSITION: usize> Extent for Span<Length, POSITION>
where
    Length: for<'any> Layout<'any> + TryInto<usize> + TryFrom<usize>,
{
    fn open<'data>(reader: &mut Reader<'data>) -> Result<Reader<'data>> {
        open_span::<Length>(reader, POSITION)
    }

    fn leave<'data>(_: &mut Reader<'data>, _: Reader<'data>) {}

    fn close(writer: &mut Writer<'_>, start: usize) -> Result<()> {
        close_span::<Length>(writer, start, POSITION)
    }
}

#[derive(Debug)]
pub(crate) struct Heap<const ORIGIN: usize, const SIZE: usize>;

impl<const ORIGIN: usize, const SIZE: usize> Heap<ORIGIN, SIZE> {
    pub(crate) fn arrange(
        writer: &mut Writer<'_>,
        write: impl Fn(&mut Writer<'_>) -> Result<()>,
    ) -> Result<usize> {
        let mut heap = 0;
        let start = writer.position().checked_sub(ORIGIN);
        writer.nest(start.ok_or(Error::Unsupported)?, |writer| {
            heap = writer.with_heap(write)?;
            Ok(())
        })?;
        Ok(heap)
    }
}

impl<const ORIGIN: usize, const SIZE: usize> Extent for Heap<ORIGIN, SIZE> {
    const ORIGIN: usize = ORIGIN;
    const SIZE: usize = SIZE;

    fn leave<'data>(reader: &mut Reader<'data>, _: Reader<'data>) {
        reader.rest();
    }

    fn write(writer: &mut Writer<'_>, write: impl Fn(&mut Writer<'_>) -> Result<()>) -> Result<()> {
        Self::arrange(writer, write).map(drop)
    }
}

#[derive(Debug)]
pub(crate) struct Scattered<const ORIGIN: usize, const SIZE: usize>;

impl<const ORIGIN: usize, const SIZE: usize> Extent for Scattered<ORIGIN, SIZE> {
    const ORIGIN: usize = ORIGIN;
    const SIZE: usize = SIZE;

    fn surroundings<'data>(reader: &Reader<'data>) -> Option<Reader<'data>> {
        Some(Reader::at(reader.remaining(), ORIGIN))
    }

    fn open<'data>(reader: &mut Reader<'data>) -> Result<Reader<'data>> {
        let position = reader.position();
        let mut table = Reader::at(reader.remaining(), ORIGIN);
        let start = position.checked_sub(ORIGIN);
        table.skip(start.ok_or_else(|| reader.invalid_structure())?)?;
        let content = table.split(SIZE)?;
        *reader = Reader::at(reader.remaining(), table.position());
        Ok(content)
    }

    fn leave<'data>(_: &mut Reader<'data>, _: Reader<'data>) {}
}

#[derive(Debug)]
pub(crate) struct RecordReader<'data> {
    whole: Reader<'data>,
    reader: Reader<'data>,
    origin: usize,
}

impl<'data> RecordReader<'data> {
    pub(crate) fn open<Bounds: Extent>(reader: &mut Reader<'data>) -> Result<Self> {
        let surroundings = Bounds::surroundings(reader);
        let content = Self::new(Bounds::open(reader)?, Bounds::ORIGIN);
        Ok(match surroundings {
            Some(whole) => Self { whole, ..content },
            None => content,
        })
    }

    pub(crate) fn close<Bounds: Extent>(self, reader: &mut Reader<'data>) {
        Bounds::leave(reader, self.reader);
    }

    pub(crate) fn skip(&mut self, gap: usize) -> Result<()> {
        if self.reader.is_empty() {
            Ok(())
        } else {
            self.reader.skip(gap)
        }
    }

    pub(crate) fn align(&mut self, alignment: usize) -> Result<()> {
        let position = self.reader.position();
        let padding = padding(position.saturating_sub(self.whole.position()), alignment);
        self.reader.skip(padding.min(self.reader.remaining().len()))
    }

    pub(crate) fn read<Value: Layout<'data>>(&mut self) -> Result<Value> {
        self.reader.read()
    }

    pub(crate) fn expect<Value: Layout<'data> + PartialEq>(
        &mut self,
        signature: &Value,
    ) -> Result<()> {
        if self.read::<Value>()? == *signature {
            Ok(())
        } else {
            Err(Error::SignatureMismatch)
        }
    }

    pub(crate) fn selector<Value: Layout<'data> + Bits>(&mut self) -> Result<u64> {
        self.read::<Value>().and_then(Bits::pack)
    }

    pub(crate) fn select<Value: Selected<'data>>(&mut self, selector: u64) -> Result<Value> {
        Value::decode_selected(&mut self.reader, selector)
    }

    pub(crate) fn select_rest<Element: Layout<'data> + Copy>(
        &mut self,
        count: u64,
    ) -> List<'data, Element> {
        let elements = List::counted(&self.reader, size(count));
        self.reader.rest();
        elements
    }

    pub(crate) fn select_until<Value: Selected<'data>>(
        &mut self,
        selector: u64,
        end: u64,
    ) -> Result<Value> {
        let mut rest = self.reader.clone();
        self.until(end)?
            .select(selector)
            .or_else(|_| Value::decode_selected(&mut rest, selector))
    }

    pub(crate) fn select_filling<Value: Selected<'data>>(
        &mut self,
        selector: u64,
        size: usize,
        tail: usize,
    ) -> Result<Value> {
        let mut rest = self.reader.clone();
        let length = rest.remaining().len();
        let has_tail = length >= size.saturating_add(tail);
        let mut filled = self.reader.split(if has_tail { size } else { length })?;
        Value::decode_selected(&mut filled, selector).or_else(|_| {
            self.reader.rest();
            Value::decode_selected(&mut rest, selector)
        })
    }

    pub(crate) fn within(&mut self, size: usize) -> Result<Self> {
        let reader = self.reader.split(size)?;
        Ok(Self::new(reader, self.origin))
    }

    pub(crate) fn position(&self) -> Result<u64> {
        Ok(self.reader.position().try_into()?)
    }

    pub(crate) fn refer(&self, begin: u64) -> Reader<'data> {
        let table = if begin == 0 {
            &[]
        } else {
            self.whole.remaining()
        };
        Reader::at(table, size(begin))
    }

    pub(crate) fn scatter<Element>(&self, begin: u64, count: u64) -> List<'data, Element> {
        List::scattered(&self.refer(begin), size(count))
    }

    pub(crate) fn text(&self, begin: u64, length: u64) -> Result<Text<'data>> {
        let bytes = self.counted(begin, length)?.reader.take(size(length))?;
        Ok(Text::new(bytes).until_terminator())
    }

    pub(crate) fn section(&self, begin: u64, end: u64) -> Result<Self> {
        let mut reader = self.whole.clone();
        if begin == 0 {
            return Ok(Self::new(Reader::at(&[], reader.position()), self.origin));
        }
        let start = size(begin).checked_sub(self.origin);
        reader.skip(start.ok_or_else(|| self.whole.invalid_structure())?)?;
        if let Some(length) = end.checked_sub(begin).filter(|length| *length != 0) {
            reader = reader.split(size(length))?;
        }
        Ok(Self::new(reader, self.origin))
    }

    pub(crate) fn counted(&self, begin: u64, count: u64) -> Result<Self> {
        self.section(if count == 0 { 0 } else { begin }, 0)
    }

    pub(crate) fn fixed<Element>(&self, begin: u64, count: u64) -> Result<List<'data, Element>> {
        let elements = self.counted(begin, count)?.reader.remaining();
        let reader = Reader::at(elements, size(begin));
        Ok(List::counted(&reader, size(count)))
    }

    pub(crate) fn until(&mut self, end: u64) -> Result<Self> {
        let start = self.reader.position().saturating_add(self.origin);
        let start = u64::try_from(start.saturating_sub(self.whole.position()))?;
        let length = match end.checked_sub(start) {
            Some(length) => size(length),
            None => self.reader.remaining().len(),
        };
        Ok(Self::new(self.reader.split(length)?, self.origin))
    }

    fn new(reader: Reader<'data>, origin: usize) -> Self {
        Self {
            whole: reader.clone(),
            reader,
            origin,
        }
    }
}

#[derive(Debug)]
pub(crate) struct Place<Offset> {
    position: usize,
    offset: PhantomData<Offset>,
}

#[derive(Debug)]
pub(crate) struct RecordWriter<'writer, 'memory> {
    writer: &'writer mut Writer<'memory>,
    start: usize,
    origin: usize,
    size: usize,
    is_ended: bool,
}

impl<'writer, 'memory> RecordWriter<'writer, 'memory> {
    pub(crate) const fn open<Bounds: Extent>(writer: &'writer mut Writer<'memory>) -> Self {
        Self {
            start: writer.position(),
            writer,
            origin: Bounds::ORIGIN,
            size: Bounds::SIZE,
            is_ended: false,
        }
    }

    pub(crate) fn close<Bounds: Extent>(self) -> Result<()> {
        Bounds::close(self.writer, self.start)
    }

    pub(crate) fn skip(&mut self, gap: usize) -> Result<()> {
        self.writer.fill(0, gap)
    }

    pub(crate) fn align(&mut self, alignment: usize) -> Result<()> {
        let length = self.writer.position().saturating_sub(self.start);
        self.skip(padding(length, alignment))
    }

    pub(crate) fn write<'data, Value: Layout<'data>>(&mut self, value: &Value) -> Result<()> {
        if value.is_absent() {
            self.is_ended = true;
            return Ok(());
        }
        self.add(|writer| writer.write(value))
    }

    pub(crate) fn size<'data, Length>(&mut self, value: &impl Layout<'data>) -> Result<()>
    where
        Length: for<'any> Layout<'any> + TryFrom<usize>,
    {
        self.write(&measure::<Length>(length(value)?)?)
    }

    pub(crate) fn selector<'data, Kind>(&mut self, value: &impl Selected<'data>) -> Result<u64>
    where
        Kind: for<'any> Layout<'any> + TryFrom<u64>,
    {
        let selector = value.selector()?;
        let field = Kind::try_from(selector).map_err(|_| Error::ValueOutOfRange)?;
        self.write(&field)?;
        Ok(selector)
    }

    pub(crate) fn offset<Offset>(&mut self) -> Result<Place<Offset>>
    where
        Offset: for<'any> Layout<'any> + Default,
    {
        self.write(&Offset::default())?;
        Ok(Place {
            position: self.writer.position().saturating_sub(size_of::<Offset>()),
            offset: PhantomData,
        })
    }

    pub(crate) fn reach<Element>(&mut self, elements: &List<'_, Element>) -> Result<()> {
        let position = self.position();
        let place = elements.position().unwrap_or(position);
        let gap = place.checked_sub(position);
        self.skip(gap.ok_or(Error::Unsupported)?)
    }

    pub(crate) fn section<Offset>(
        &mut self,
        place: &Place<Offset>,
        write: impl FnOnce(&mut Writer<'memory>) -> Result<()>,
    ) -> Result<()>
    where
        Offset: for<'any> Layout<'any> + TryFrom<usize>,
    {
        let offset = self.position();
        self.add(write)?;
        if self.position() == offset {
            return Ok(());
        }
        patch(self.writer, place.position, &measure::<Offset>(offset)?)
    }

    pub(crate) fn attach<Offset>(
        &mut self,
        place: &Place<Offset>,
        is_absent: bool,
        write: impl FnOnce(&mut Writer<'memory>) -> Result<()>,
    ) -> Result<()>
    where
        Offset: for<'any> Layout<'any> + TryFrom<usize>,
    {
        let written = self.writer.position().saturating_sub(self.start);
        self.skip(self.size.saturating_sub(written))?;
        if is_absent {
            return Ok(());
        }
        let position = self.writer.in_heap(write)?;
        patch(self.writer, place.position, &measure::<Offset>(position)?)
    }

    pub(crate) fn fill(
        &mut self,
        size: usize,
        tail: usize,
        write: impl FnOnce(&mut Writer<'memory>) -> Result<()>,
    ) -> Result<()> {
        let start = self.writer.position();
        self.add(write)?;
        let written = self.writer.position().saturating_sub(start);
        if written >= size.saturating_add(tail) {
            return Err(Error::ValueOutOfRange);
        }
        self.is_ended |= written > size;
        self.skip(size.saturating_sub(written))
    }

    pub(crate) fn add(
        &mut self,
        write: impl FnOnce(&mut Writer<'memory>) -> Result<()>,
    ) -> Result<()> {
        let position = self.writer.position();
        write(self.writer)?;
        if self.is_ended && self.writer.position() != position {
            return Err(Error::ValueOutOfRange);
        }
        Ok(())
    }

    const fn position(&self) -> usize {
        self.writer
            .position()
            .saturating_sub(self.start)
            .saturating_add(self.origin)
    }
}

pub(crate) fn selected<'data>(
    value: &impl Selected<'data>,
    selector: u64,
) -> impl FnOnce(&mut Writer<'_>) -> Result<()> {
    move |writer| {
        if value.selector()? == selector {
            value.encode_selected(writer)
        } else {
            Err(Error::ValueOutOfRange)
        }
    }
}

pub(crate) fn unterminated(text: &Text<'_>) -> impl FnOnce(&mut Writer<'_>) -> Result<()> {
    move |writer| {
        if text.until_terminator() == *text {
            writer.append(text.bytes())
        } else {
            Err(Error::ValueOutOfRange)
        }
    }
}

pub(crate) fn within<'memory>(
    size: usize,
    write: impl FnOnce(&mut Writer<'memory>) -> Result<()>,
) -> impl FnOnce(&mut Writer<'memory>) -> Result<()> {
    move |writer| {
        let start = writer.position();
        write(writer)?;
        let written = writer.position().saturating_sub(start);
        let padding = size.checked_sub(written).ok_or(Error::ValueOutOfRange)?;
        writer.fill(0, padding)
    }
}

fn padding(length: usize, alignment: usize) -> usize {
    length
        .checked_next_multiple_of(alignment)
        .map_or(0, |aligned| aligned.saturating_sub(length))
}
