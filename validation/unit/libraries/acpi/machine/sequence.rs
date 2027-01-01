// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Tests of sequences: supplied, delivered and single elements, vacancies and rows.

use acpi::Error;
use acpi::device::configuration::bridge::RegisterUpdate;
use acpi::device::processor::coordination::{Coordination, SharedDomain};
use acpi::machine::object::Object;
use acpi::machine::sequence::{Rows, Sequence};

use crate::{declares, duplicate};

fn numbers<'data>(objects: &'data [Object<'data>]) -> Sequence<'data, u32> {
    Object::from(objects).read().unwrap()
}

#[test]
fn supplied_and_delivered_elements_are_equal() {
    let objects = [Object::Integer(1), Object::Integer(2), Object::Integer(3)];
    let delivered = numbers(&objects);
    let supplied = Sequence::new(&[1, 2, 3]);
    assert_eq!(delivered, supplied);
    assert_eq!(supplied, Sequence::from([1, 2, 3].as_slice()));
    assert_ne!(delivered, Sequence::new(&[1, 2]));
    assert_ne!(delivered, Sequence::new(&[1, 2, 4]));
    assert_eq!(delivered.length(), 3);
    assert_eq!(delivered.get(2), Some(Ok(3)));
    assert_eq!(delivered.get(3), None);
    assert_eq!(supplied.get(3), None);
    assert_eq!(format!("{delivered:?}"), "[Ok(1), Ok(2), Ok(3)]");
    assert!(Sequence::<u32>::default().is_empty());
    declares! {
        Sequence<'_, u32>: supplied,
        Sequence<'_, u32>: Sequence::default(),
    }
}

#[test]
fn iterators_know_how_much_is_left() {
    let sequence = Sequence::new(&[5_u32, 6, 7]);
    let mut elements = sequence.iter();
    assert_eq!(elements.len(), 3);
    assert_eq!(elements.next(), Some(Ok(5)));
    let copy = elements.clone();
    assert_eq!(elements.size_hint(), (2, Some(2)));
    assert_eq!(elements.nth(1), Some(Ok(7)));
    assert_eq!(elements.next(), None);
    assert_eq!(elements.next(), None);
    assert_eq!(copy.len(), 2);
    assert_eq!(format!("{copy:?}"), "[Ok(6), Ok(7)]");
    let mut total = 0;
    for element in &sequence {
        total += element.unwrap();
    }
    for element in sequence {
        total += element.unwrap();
    }
    assert_eq!(total, 36);
}

#[test]
fn vacancies_at_the_end_are_dropped() {
    let mut objects = [Object::Uninitialized; 6];
    objects[0] = Object::Integer(1);
    objects[2] = Object::Integer(3);
    let sequence = numbers(&objects);
    assert_eq!(sequence.length(), 3);
    assert_eq!(sequence.get(0), Some(Ok(1)));
    assert_eq!(sequence.get(1), Some(Err(Error::UninitializedValue)));
    assert_eq!(sequence.get(2), Some(Ok(3)));
    assert!(numbers(&[Object::Uninitialized; 3]).is_empty());
}

#[test]
fn a_lone_object_is_a_sequence_of_one() {
    let sequence: Sequence<'_, u32> = Object::Integer(9).read().unwrap();
    assert_eq!(sequence, Sequence::new(&[9]));
    assert_eq!(sequence.length(), 1);
    assert_eq!(sequence.get(0), Some(Ok(9)));
    assert_eq!(sequence.get(1), None);
    let nothing = Object::Uninitialized.read::<Sequence<'_, u32>>();
    assert_eq!(nothing, Err(Error::UninitializedValue));
    let domain = SharedDomain {
        domain: 2,
        coordination: Coordination::Hardware,
        processor_count: 4,
    };
    let flat = [5, 0, 2, 0xFE, 4].map(Object::from);
    let flat = Object::from(flat.as_slice());
    assert_eq!(flat.read(), Ok(Sequence::new(&[domain])));
    let wrapped = [flat];
    assert_eq!(
        Object::from(wrapped.as_slice()).read(),
        Ok(Sequence::new(&[domain]))
    );
    let domains = [domain, domain];
    declares! {
        Sequence<'_, SharedDomain>: Sequence::new(&domains),
    }
}

#[test]
fn rows_take_several_objects_each() {
    let updates = [
        RegisterUpdate { mask: 1, value: 2 },
        RegisterUpdate { mask: 3, value: 4 },
    ];
    let objects = [1, 2, 3, 4, 5].map(Object::from);
    let rows: Rows<'_, RegisterUpdate> = Object::from(objects.as_slice()).read().unwrap();
    assert_eq!(rows, Rows::new(&updates));
    assert_eq!(rows.length(), 2);
    assert_eq!(rows.get(2), None);
    assert_eq!(rows.iter().len(), 2);
    assert!(Rows::<RegisterUpdate>::default().is_empty());
    let lone = Object::Integer(1).read::<Rows<'_, RegisterUpdate>>();
    assert_eq!(lone, Err(Error::UnexpectedType));
    declares! {
        Rows<'_, RegisterUpdate>: Rows::new(&updates),
    }
}

#[test]
fn rows_without_columns_are_never_there() {
    let objects = [1, 2].map(Object::from);
    let rows: Rows<'_, [u32; 0]> = Object::from(objects.as_slice()).read().unwrap();
    assert!(rows.is_empty());
    assert_eq!(rows.iter().next(), None);
}

#[test]
fn elements_of_the_wrong_kind_only_spoil_themselves() {
    let objects = [Object::from("text"), Object::Integer(2)];
    let sequence = numbers(&objects);
    let elements: Vec<_> = sequence.iter().collect();
    assert_eq!(elements, [Err(Error::UnexpectedType), Ok(2)]);
}

#[test]
fn clones_are_equal() {
    let sequence = Sequence::new(&[1_u32, 2, 3]);
    assert_eq!(duplicate(&sequence), sequence);
    let rows = Rows::<RegisterUpdate>::default();
    assert_eq!(duplicate(&rows), rows);
}
