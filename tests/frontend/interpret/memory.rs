//! `crates/frontend/src/interpret/memory.rs` from outside: the canonical form and encoding of values, R-289.

use frontend::interpret::{Object, Pointer, Value};

pub(super) fn pointing(bytes: usize, pointers: &[(u64, u32, u64)]) -> Object {
    let pointers =
        pointers.iter().map(|&(offset, object, target)| Pointer { offset, target, object, bytes: 8 }).collect();
    Object { pointers, ..Object::written(vec![0; bytes]) }
}

#[test]
fn a_value_is_numbered_depth_first_and_drops_what_nothing_reaches() {
    // The root points to the last object and then the second, which points on to the third; the fourth is unreached.
    let value = Value::new(vec![
        pointing(16, &[(0, 4, 0), (8, 1, 3)]),
        pointing(8, &[(0, 2, 0)]),
        Object::written(vec![7]),
        Object::written(vec![9]),
        pointing(8, &[(0, 1, 5)]),
    ]);
    let relabelled = Value::new(vec![
        pointing(16, &[(8, 2, 3), (0, 1, 0)]),
        pointing(8, &[(0, 2, 5)]),
        pointing(8, &[(0, 3, 0)]),
        Object::written(vec![7]),
    ]);
    assert_eq!(value, relabelled);
    assert_eq!(value.objects().len(), 4);
    assert_eq!(value.objects()[0].pointers[0], Pointer { offset: 0, target: 0, object: 1, bytes: 8 });
    assert_eq!(value.encode(|_| String::new()), relabelled.encode(|_| String::new()));
}

#[test]
fn a_cycle_ends_and_an_address_or_padding_never_shows() {
    let mut first = pointing(16, &[(0, 0, 8)]);
    first.bytes[3] = 0xaa;
    first.bytes[12] = 0xbb;
    first.mark(12, 13, false);
    let mut second = pointing(16, &[(0, 0, 8)]);
    second.mark(12, 13, false);
    assert_eq!(Value::new(vec![first]), Value::new(vec![second]));
}
