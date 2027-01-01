// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of lists: encoded and decoded ones are alike, and damaged ones end.

use acpi::foundation::error::Error;
use acpi::foundation::list::List;
use acpi::foundation::reader::Reader;
use acpi::table::diagnosis::source::ErrorSources;
use acpi::table::firmware::fabric::FabricBoot;
use acpi::table::system::header::Table;

use crate::{assert_round_trip, duplicate, encode, refuse, seal, wire};

#[test]
fn lists_read_and_write_alike() {
    let bytes = [1, 0, 2, 0, 3, 0];
    let encoded: List<'_, u16> = assert_round_trip(&bytes);
    let elements = [1_u16, 2, 3];
    let supplied = List::new(&elements);
    assert_eq!(encoded, supplied);
    assert_eq!(encode(&supplied), bytes);
    assert_eq!(format!("{supplied:?}"), "[Ok(1), Ok(2), Ok(3)]");
    assert_eq!(format!("{:?}", supplied.iter()), "[Ok(1), Ok(2), Ok(3)]");
    assert_eq!(
        encoded.into_iter().collect::<Result<Vec<_>, _>>(),
        Ok(vec![1, 2, 3])
    );
    assert_eq!((&encoded).into_iter().count(), 3);
    assert!(List::<'_, u16>::default().is_empty());
    assert_ne!(List::from(&elements[..2]), supplied);
}

#[test]
fn damaged_lists_end_with_one_error() {
    let reader = Reader::at(&[1, 0, 2], 10);
    let mut list = List::<'_, u16>::from_reader(&reader).iter();
    assert_eq!(list.next(), Some(Ok(1)));
    assert_eq!(
        list.next(),
        Some(Err(Error::UnexpectedEnd { position: 12 }))
    );
    assert_eq!(list.next(), None);
}

#[test]
fn padding_ends_a_list_quietly() {
    let bytes = [1, 0, 2, 0, 0];
    let list: List<'_, u16> = assert_round_trip(&bytes);
    assert_eq!(list, List::new(&[1, 2]));
    assert!(List::<'_, u16>::from_reader(&Reader::new(&[0])).is_empty());
    assert!(!List::<'_, u16>::from_reader(&Reader::new(&[0, 0])).is_empty());
    assert!(!List::<'_, u16>::from_reader(&Reader::new(&[1])).is_empty());
}

#[test]
fn elements_without_size_cannot_hang_a_list() {
    let reader = Reader::new(&[1, 2, 3]);
    let mut list = List::<'_, [u8; 0]>::from_reader(&reader).iter();
    assert_eq!(
        list.next(),
        Some(Err(Error::InvalidStructure { position: 0 }))
    );
    assert_eq!(list.next(), None);
}

#[test]
fn a_counted_list_never_yields_more_than_its_count() {
    let interrupt = wire![2_u16, 1_u16, 0_u32, 1_u32, 1_u32, 1_u32];
    let content = wire![1_u32, interrupt, interrupt];
    let bytes = seal(*b"HEST", 2, &content);
    let table = Table::<ErrorSources<'_>>::parse(&bytes).unwrap();
    assert_eq!(table.content.sources.iter().count(), 1);
    assert_eq!(encode(&table), bytes);
    let bytes = seal(*b"HEST", 2, &wire![u32::MAX, interrupt]);
    let table = Table::<ErrorSources<'_>>::parse(&bytes).unwrap();
    let sources: Vec<_> = table.content.sources.iter().collect();
    assert_eq!(sources.len(), 2);
    assert_eq!(sources[1], Err(Error::UnexpectedEnd { position: 60 }));
    assert_eq!(encode(&table), bytes);
}

#[test]
fn scattered_elements_are_found_one_by_one() {
    let profile = |index: u8| wire![[5_u8, index], [0_u8; 62]];
    let content = wire![
        [0_u8; 60],
        128_u32,
        [64_u8, 0, 1, 5],
        [0_u8; 24],
        profile(1),
        profile(2),
    ];
    let bytes = seal(*b"NBFT", 1, &content);
    let table = Table::<FabricBoot<'_>>::parse(&bytes).unwrap();
    let mut profiles = table.content.profiles.iter();
    assert_eq!(profiles.next().unwrap().unwrap().index, 1);
    let mut copy = duplicate(&profiles);
    assert_eq!(copy.next().unwrap().unwrap().index, 2);
    let lost = Error::UnexpectedEnd { position: 256 };
    assert_eq!(copy.next(), Some(Err(lost)));
    assert_eq!(copy.next(), None);
    assert_eq!(profiles.count(), 2);
    assert_eq!(refuse(&table), lost);
}

#[test]
fn clones_continue_where_the_original_was() {
    let elements = [1_u16, 2, 3];
    let list = List::new(&elements);
    assert_eq!(duplicate(&list), list);
    let mut iterator = list.iter();
    iterator.next();
    let mut copy = duplicate(&iterator);
    assert_eq!(copy.next(), Some(Ok(2)));
    assert_eq!(iterator.next(), Some(Ok(2)));
}
