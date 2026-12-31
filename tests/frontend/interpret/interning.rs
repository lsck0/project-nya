//! `crates/frontend/src/interpret/interning.rs`: the walk that interns a constant's value, R-290, and the one form it
//! gives a NaN, R-289.

use frontend::check::Type;
use frontend::database::{Database, name_text};
use frontend::interpret::{Cause, Object, Pointer, Value, value_intern};
use frontend::lang::Scalar;
use fuzz::generate_body::{database_of, declared, named};

use super::constants::program;
use super::memory::pointing;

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

/// Every NaN of an interned value is the canonical one, whatever its bytes were given as, and a NaN's bits in an
/// integer or an unwritten float stay as they are.
#[test]
fn an_interned_value_has_one_nan() {
    let database = database_of(
        "scope main;\n\nconst Mixed := struct { bits: u32; single: f32; double: f64; lanes: f32x3; };\n\n\
         const Holder := struct { to: *Mixed; };\n",
    );
    const PAYLOAD: u32 = 0xffc0_1234;
    const QUIET: u32 = 0x7fc0_0000;
    let mixed = |single: u32, double: u64, lane: u32| {
        let mut bytes = [PAYLOAD.to_le_bytes(), single.to_le_bytes()].concat();
        bytes.extend(double.to_le_bytes());
        bytes.extend([1f32.to_bits(), lane, 0x7f80_0000, PAYLOAD].into_iter().flat_map(u32::to_le_bytes));
        let mut object = Object::written(bytes);
        object.mark(28, 32, false);
        object
    };
    let given = mixed(PAYLOAD, 0xfff0_0000_0000_0001, 0x7f80_0001);
    let interned = mixed(QUIET, 0x7ff8_0000_0000_0000, QUIET);
    let holding = |object: &Object| {
        let to = Object {
            pointers: vec![Pointer { offset: 0, target: 0, object: 1, bytes: 8 }],
            ..Object::written(vec![0; 8])
        };
        Value::new(vec![to, object.clone()])
    };
    let written = |name| named(&database, name);
    let intern = |written: Type, value: Value| value_intern(&database, written, value);
    assert_eq!(intern(written("Mixed"), Value::new(vec![given.clone()])), Ok(Value::new(vec![interned.clone()])));
    assert_eq!(intern(written("Holder"), holding(&given)), Ok(holding(&interned)));
    let bits = Value::of_bytes(&PAYLOAD.to_le_bytes());
    assert_eq!(intern(Type::scalar(Scalar::U32), bits.clone()), Ok(bits.clone()));
    assert_eq!(intern(Type::scalar(Scalar::F32), bits), Ok(Value::of_bytes(&QUIET.to_le_bytes())));
}

/// Each element of a slice is interned as the first is, as far as its storage goes, and a matrix as its lanes are.
#[test]
fn every_element_of_a_slice_and_of_a_matrix_is_interned() {
    const PAYLOAD: u32 = 0xffc0_1234;
    const QUIET: u32 = 0x7fc0_0000;
    let database = program(
        "const Samples := struct { all: Slice(*f32); };\n\nconst Links := struct { all: Slice(**f32); };\n\n\
         const Matrix := struct { all: f32x2x2; };\n",
    );
    let intern = |name: &str, value: Value| value_intern(&database, named(&database, name), value);
    let slice = |count: u64| {
        let mut object = Object::written([0u64.to_le_bytes(), count.to_le_bytes()].concat());
        object.pointers.push(Pointer { offset: 0, target: 0, object: 1, bytes: 8 });
        object
    };
    let floats = |bits: u32, count: usize| Object::written(bits.to_le_bytes().repeat(count));
    for count in [3, u64::MAX] {
        let given = Value::new(vec![slice(count), floats(PAYLOAD, 3)]);
        let interned = Value::new(vec![slice(count), floats(QUIET, 3)]);
        assert_eq!(intern("Samples", given), Ok(interned), "{count} elements");
    }

    let links = |bits: u32, second: Object| {
        let mut starts = Object::written(vec![0; 16]);
        starts.pointers.push(Pointer { offset: 0, target: 0, object: 2, bytes: 8 });
        starts.pointers.push(Pointer { offset: 8, target: 0, object: 3, bytes: 8 });
        Value::new(vec![slice(2), starts, floats(bits, 1), second])
    };
    assert_eq!(intern("Links", links(PAYLOAD, floats(PAYLOAD, 1))), Ok(links(QUIET, floats(QUIET, 1))));
    let Err(Cause::Dangling(Some(path))) = intern("Links", links(PAYLOAD, floats(PAYLOAD, 0))) else {
        panic!("the second element points to nothing")
    };
    assert_eq!(name_text(&database, path), ".all[1]");

    let matrix = |bits: u32| Value::new(vec![floats(bits, 4)]);
    assert_eq!(intern("Matrix", matrix(PAYLOAD)), Ok(matrix(QUIET)));
}
