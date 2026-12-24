//! `crates/frontend/src/interpret/memory.rs` from outside: the canonical form and encoding of values, R-289, and a
//! constant's interning walk, R-290.

use frontend::check::Type;
use frontend::database::{Database, name_text};
use frontend::interpret::{Cause, Object, Pointer, Value, value_intern};
use frontend::lang::Scalar;
use fuzz::generate_body::{database_of, declared, named};

fn pointing(bytes: usize, pointers: &[(u64, u32, u64)]) -> Object {
    let pointers = pointers.iter().map(|&(offset, object, target)| Pointer { offset, target, object }).collect();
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
    assert_eq!(value.objects()[0].pointers[0], Pointer { offset: 0, target: 0, object: 1 });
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

/// The path of the first `*mut` a constant's value reaches, R-290.
fn writable_path(database: &Database, written: Type, value: &Value) -> Option<String> {
    let Cause::Writable(path) = value_intern(database, written, value.clone()).err()? else {
        panic!("the value points to nothing")
    };
    Some(name_text(database, path).to_owned())
}

const TYPES: &str = "scope main;\n\nconst Node := struct { value: u32; next: *Node; };\n\n\
                     const Holder := struct { count: u8; slot: *mut u32; };\n\n\
                     const Outer := struct { count: u32; holder: *Holder; };\n\n\
                     const Paired := struct { pair: (*mut u32, u32); };\n";

#[test]
fn the_interning_walk_names_the_path_of_a_writing_pointer() {
    let database = database_of(TYPES);
    let named = |name| named(&database, name);
    let circle = Value::new(vec![pointing(16, &[(8, 0, 0)])]);
    assert_eq!(writable_path(&database, named("Node"), &circle), None, "a circle of reading pointers");
    let holder = || pointing(16, &[(8, 2, 0)]);
    let number = || Object::written(vec![0; 4]);
    let held = Value::new(vec![pointing(16, &[(8, 1, 0)]), number()]);
    assert_eq!(writable_path(&database, named("Holder"), &held).as_deref(), Some(".slot"));
    let outer = Value::new(vec![pointing(16, &[(8, 1, 0)]), holder(), number()]);
    assert_eq!(writable_path(&database, named("Outer"), &outer).as_deref(), Some(".holder.*.slot"));
    assert_eq!(writable_path(&database, Type::scalar(Scalar::U8), &Value::of_bytes(&[1])), None);
    let paired = Value::new(vec![pointing(16, &[(0, 1, 0)]), number()]);
    assert_eq!(writable_path(&database, named("Paired"), &paired).as_deref(), Some(".pair.0"));
}

#[test]
fn the_interning_walk_goes_into_a_union_written_in_place() {
    let source = "scope main;\n\nconst f := fn(x: union { a: *mut u32; b; }) -> void {};\n";
    let database = database_of(source);
    let signature = database.declaration_signature(declared(&database, "f").declaration(&database));
    let union = signature.function().expect("`f` is a function").parameters[0];
    // The tag, its first byte, is the variant's index.
    let pointer = Value::new(vec![pointing(16, &[(8, 1, 0)]), Object::written(vec![0; 4])]);
    assert_eq!(writable_path(&database, union, &pointer).as_deref(), Some(".a"));
    let mut bare = [0; 16];
    bare[0] = 1;
    assert_eq!(writable_path(&database, union, &Value::of_bytes(&bare)), None);
}

/// A value is walked once however many fields without bytes or pointers lead to a part, and a pointer that lies before
/// its storage, R-327, reaches nothing.
#[test]
fn the_interning_walk_visits_a_part_once_and_leaves_a_pointer_outside_alone() {
    let mut source = "scope main;\n\nconst T0 := struct { nothing: void; };\n".to_owned();
    for index in 1..=40 {
        let part = index - 1;
        source.push_str(&format!("\nconst T{index} := struct {{ left: T{part}; right: T{part}; }};\n"));
    }
    source.push_str("\nconst Two := struct { first: u64; second: *u32; };\n\nconst To := struct { two: *Two; };\n");
    let database = database_of(&source);
    assert_eq!(writable_path(&database, named(&database, "T40"), &Value::of_bytes(&[])), None);
    let before = Value::new(vec![pointing(8, &[(0, 1, 16u64.wrapping_neg())]), Object::written(vec![0; 16])]);
    assert_eq!(writable_path(&database, named(&database, "To"), &before), None);
    let before = Value::new(vec![pointing(8, &[(0, 1, 8u64.wrapping_neg())]), Object::written(vec![0; 16])]);
    assert_eq!(writable_path(&database, named(&database, "To"), &before), None);
}
