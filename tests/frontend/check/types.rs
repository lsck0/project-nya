//! Types as signatures write them: pointers and function types equal by their parts, declared types by name.

use frontend::check::{Type, type_name};
use frontend::lang::Scalar;
use harness::sim::Seed;

use super::super::check::{check_run, codes_and_lines, platform_with_std};
use super::super::database::{database_of, declared};

#[test]
fn a_signature_s_types_are_those_of_its_parts() {
    let database = database_of(
        "scope main;\n\nconst Pair := struct { left: u8; };\n\n\
         const f := fn(pointer: *mut Pair, function: fn(value: u8) -> *u8) -> u8 {\n    return 1;\n};\n",
    );
    let signature = database.declaration_signature(declared(&database, "f"));
    let function = signature.function().expect("f is a function");
    let byte = Type::scalar(Scalar::U8);
    let pair = Type::named(&database, declared(&database, "Pair"));
    let pointer = pair.pointer_to(&database, true);
    let callback = Type::function(&database, &[byte], byte.pointer_to(&database, false));
    assert_eq!(function.parameters, [pointer, callback]);
    assert_eq!(type_name(&database, pointer), "*mut Pair");
    assert_eq!(type_name(&database, callback), "fn(u8) -> *u8");
}

#[test]
fn a_mismatch_names_both_types_as_written() {
    let platform = platform_with_std(Seed(0));
    let source = b"scope main;\n\nconst f := fn(call: fn(value: u8) -> b8) -> *u8 {\n    return call;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, source);
    assert_eq!(code, 1, "{diagnostics:?}");
    assert_eq!(codes_and_lines(&diagnostics), [("N0009".to_owned(), 4)]);
    assert_eq!(diagnostics[0]["message"], "expected `*u8`, found `fn(u8) -> b8`");
}
