//! `nya_native::c_abi`'s answers held to values written by hand, R-303: which bytes of a record each part carries, what
//! tells two C types of one layout apart, and what is refused. `tests/c_abi/classifier.rs` holds generated signatures
//! to the declarations clang writes itself, which name no byte.

use nya_native::c_abi::{
    CField, CSignature, CSignatures, CType, CTypeKind, NONE, Part, PartKind, Passing, PassingKind,
};

const LINUX_X86_64: &str = "x86_64-unknown-linux-gnu";
const LINUX_AARCH64: &str = "aarch64-unknown-linux-gnu";
const LINUX_RISCV64: &str = "riscv64-unknown-linux-gnu";

/// The rows of `scalars`.
const BYTE: u32 = 1;
const INT: u32 = 2;
const LONG: u32 = 3;
const FLOAT: u32 = 4;
const DOUBLE: u32 = 5;
const BOOL: u32 = 6;
/// The first row after them.
const RECORD: u32 = 7;

fn scalars() -> Vec<CType> {
    let scalar = |kind, bytes: u32| CType { kind, align_bytes: bytes, size_bytes: bytes.into(), first: 0, count: 0 };
    vec![
        scalar(CTypeKind::Void, 0),
        scalar(CTypeKind::Unsigned, 1),
        scalar(CTypeKind::Signed, 4),
        scalar(CTypeKind::Signed, 8),
        scalar(CTypeKind::Float, 4),
        scalar(CTypeKind::Float, 8),
        scalar(CTypeKind::Bool, 1),
    ]
}

fn field(type_id: u32, offset_bytes: u64) -> CField {
    CField { offset_bits: offset_bytes * 8, type_id, count: 0, bits: NONE, align_bytes: 0 }
}

/// `RECORD f(RECORD)` over the scalars and one record type of the fields.
fn signatures(kind: CTypeKind, size_bytes: u64, align_bytes: u32, fields: &[CField]) -> CSignatures {
    let mut types = scalars();
    types.push(CType { kind, align_bytes, size_bytes, first: 0, count: fields.len() as u32 });
    CSignatures {
        types,
        fields: fields.to_vec(),
        parameters: vec![RECORD],
        signatures: vec![CSignature { result: RECORD, parameters_start: 0, parameters_count: 1, fixed_count: NONE }],
    }
}

/// How the record is passed and returned, each part as its first byte, kind, bits, lanes and count.
type Crossing = (PassingKind, Vec<(u64, PartKind, u32, u32, u32)>);

fn crossings(signatures: &CSignatures, triple: &str) -> [Crossing; 2] {
    let calls = signatures.classify(triple).expect("a classification");
    let crossing = |passing: Passing| {
        let row = |part: &Part| (part.offset_bytes, part.kind, part.bits, part.lanes, part.count);
        (passing.kind, calls.parts(passing).iter().map(row).collect())
    };
    [crossing(calls.parameters(0)[0]), crossing(calls.result(0))]
}

fn refusal(signatures: &CSignatures, triple: &str) -> String {
    signatures.classify(triple).expect_err("an error").to_string()
}

#[test]
fn each_part_carries_the_bytes_the_abi_names() {
    use PartKind::{Float, Integer};
    use PassingKind::{Direct, Indirect};
    let direct = |parts: &[(u64, PartKind, u32, u32, u32)]| (Direct, parts.to_vec());

    // System V: an eightbyte of two floats is one vector, the next holds the integer.
    let floats_and_int = signatures(CTypeKind::Record, 12, 4, &[field(FLOAT, 0), field(FLOAT, 4), field(INT, 8)]);
    let split = direct(&[(0, Float, 32, 2, 0), (8, Integer, 32, 0, 0)]);
    assert_eq!(crossings(&floats_and_int, LINUX_X86_64), [split.clone(), split]);
    // Win64 passes 12 bytes by address and 8 as an integer.
    let [windows, _] = crossings(&floats_and_int, "x86_64-pc-windows-gnu");
    assert_eq!(windows, (Indirect, vec![]));

    // RV64's hardware float convention flattens a float beside an integer, each at its own offset.
    let int_and_double = signatures(CTypeKind::Record, 16, 8, &[field(INT, 0), field(DOUBLE, 8)]);
    let flattened = direct(&[(0, Integer, 32, 0, 0), (8, Float, 64, 0, 0)]);
    assert_eq!(crossings(&int_and_double, LINUX_RISCV64), [flattened.clone(), flattened]);

    // AAPCS64 passes a homogeneous float aggregate as one array and returns its members, wherever they nest.
    let mut nested = signatures(CTypeKind::Record, 8, 4, &[field(FLOAT, 0), field(FLOAT, 4)]);
    nested.types.push(CType { kind: CTypeKind::Record, align_bytes: 4, size_bytes: 12, first: 2, count: 2 });
    nested.fields.extend([field(FLOAT, 0), CField { count: 1, ..field(RECORD, 4) }]);
    nested.parameters[0] = RECORD + 1;
    nested.signatures[0].result = RECORD + 1;
    let members = [(0, Float, 32, 0, 0), (4, Float, 32, 0, 0), (8, Float, 32, 0, 0)];
    assert_eq!(crossings(&nested, LINUX_AARCH64), [direct(&[(0, Float, 32, 0, 3)]), direct(&members)]);
}

/// `riscv64` passes a union of one member in an integer register and a struct of it in a float's.
#[test]
fn a_union_of_one_member_is_not_a_struct_of_it() {
    let parameter = |kind| crossings(&signatures(kind, 8, 8, &[field(DOUBLE, 0)]), LINUX_RISCV64)[0].1.clone();
    assert_eq!(parameter(CTypeKind::Union), [(0, PartKind::Integer, 64, 0, 0)]);
    assert_eq!(parameter(CTypeKind::Record), [(0, PartKind::Float, 64, 0, 0)]);
}

/// `aarch64` passes 16 bytes in an even register pair when a field is aligned by 16, and in any two when the record is.
#[test]
fn a_field_aligned_by_itself_is_not_its_record_aligned() {
    let parameter = |align_bytes| {
        let fields = [CField { align_bytes, ..field(LONG, 0) }, field(LONG, 8)];
        crossings(&signatures(CTypeKind::Record, 16, 16, &fields), LINUX_AARCH64)[0].1.clone()
    };
    assert_eq!(parameter(16), [(0, PartKind::Integer, 128, 0, 0)]);
    assert_eq!(parameter(0), [(0, PartKind::Integer, 64, 0, 2)]);
}

/// A layout clang does not give, a record aligned over 16 bytes by value, an unknown target and a `_Float16` where
/// clang has none are errors that say so.
#[test]
fn what_clang_does_not_pass_is_an_error() {
    let float = field(FLOAT, 0);
    assert!(signatures(CTypeKind::Record, 4, 4, &[float]).classify(LINUX_X86_64).is_ok());
    let refused =
        |size, align, fields: &[CField]| refusal(&signatures(CTypeKind::Record, size, align, fields), LINUX_X86_64);
    let shifted = refused(8, 4, &[field(FLOAT, 4)]);
    assert!(shifted.contains("puts field 0 elsewhere"), "{shifted}");
    let sized = refused(8, 4, &[float]);
    assert!(sized.contains("another size or alignment"), "{sized}");
    let aligned = refused(32, 32, &[float]);
    assert!(aligned.contains("aligned over 16 bytes"), "{aligned}");
    let unknown = refusal(&signatures(CTypeKind::Record, 4, 4, &[float]), "vax-unknown-unknown");
    assert!(unknown.contains("no target"), "{unknown}");
    let mut half = signatures(CTypeKind::Record, 2, 2, &[float]);
    half.types[FLOAT as usize] = CType { align_bytes: 2, size_bytes: 2, ..half.types[FLOAT as usize] };
    assert_eq!(crossings(&half, LINUX_X86_64)[0].1, [(0, PartKind::Float, 16, 0, 0)]);
    let half = refusal(&half, "wasm64-unknown-unknown");
    assert!(half.contains("no C type of its kind"), "{half}");
}

/// A record of the layout of another that C passes otherwise, `{ float a, b; float rest[]; }` say, is an error wherever
/// it lies, never passed as the other.
#[test]
fn a_record_the_rows_cannot_describe_is_an_error() {
    let mut alone = signatures(CTypeKind::Undescribed, 8, 4, &[field(FLOAT, 0), field(FLOAT, 4)]);
    let error = refusal(&alone, LINUX_X86_64);
    assert!(error.contains("what its rows cannot say"), "{error}");
    alone.types.push(CType { kind: CTypeKind::Record, align_bytes: 4, size_bytes: 8, first: 2, count: 1 });
    alone.fields.push(field(RECORD, 0));
    alone.parameters[0] = RECORD + 1;
    alone.signatures[0].result = 0;
    let error = refusal(&alone, LINUX_X86_64);
    assert!(error.contains("what its rows cannot say"), "{error}");
}

/// What clang's semantic analysis would refuse in a source is refused before the shim builds it.
#[test]
fn a_type_c_cannot_declare_is_an_error() {
    let bits = |type_id, bits| CField { bits, ..field(type_id, 0) };
    let fields = [
        ("the record itself", 8, field(RECORD, 0)),
        ("a void field", 8, field(0, 0)),
        ("a field past the end", 8, field(DOUBLE, 8)),
        ("an array past the end", 8, CField { count: u32::MAX, ..field(DOUBLE, 0) }),
        ("a float's bit-field", 8, bits(FLOAT, 7)),
        ("a bit-field wider than its type", 8, bits(INT, 40)),
        ("a bit-field of no width", 8, bits(INT, 0)),
        ("a _Bool of two bits", 8, bits(BOOL, 2)),
        ("an array of bit-fields", 8, CField { count: 2, ..bits(INT, 3) }),
        ("an aligned bit-field", 8, CField { align_bytes: 8, ..bits(INT, 3) }),
        ("a field aligned by 3", 8, CField { align_bytes: 3, ..field(BYTE, 0) }),
        ("a field aligned below its type", 8, CField { align_bytes: 2, ..field(DOUBLE, 0) }),
    ];
    for (name, size, wrong) in fields {
        let error = refusal(&signatures(CTypeKind::Record, size, 8, &[wrong]), LINUX_X86_64);
        assert!(error.contains("is none C declares"), "{name}: {error}");
    }
    for align in [0, 3, 12] {
        let error = refusal(&signatures(CTypeKind::Record, 12, align, &[field(FLOAT, 0)]), LINUX_X86_64);
        assert!(error.contains("no C type has"), "aligned by {align}: {error}");
    }
    for lane in [0, BOOL, RECORD] {
        let mut vector = signatures(CTypeKind::Vector, 16, 16, &[]);
        vector.types[RECORD as usize].first = lane;
        vector.types[RECORD as usize].count = 16;
        let error = refusal(&vector, LINUX_X86_64);
        assert!(error.contains("is none C declares"), "lanes of row {lane}: {error}");
    }
    let mut parameter = signatures(CTypeKind::Record, 4, 4, &[field(FLOAT, 0)]);
    parameter.parameters[0] = RECORD + 1;
    let error = refusal(&parameter, LINUX_X86_64);
    assert!(error.contains("rows its tables do not hold"), "{error}");
}
