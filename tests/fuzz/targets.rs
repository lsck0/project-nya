//! The fuzz targets of `crates/fuzz/src/targets.rs`, each over inputs at the edges of its property.

use std::panic::catch_unwind;
use std::path::Path;

use harness::crash::NotSupported;
use harness::sim::{FileSystem, RealFileSystem};

const HELLO_PATH: &str = "examples/hello/main.nl";

const LEX_INPUTS: &[&[u8]] = &[
    b"",
    b"scope main;\n",
    b"scope main;\n\nconst io := scope \"std/io\";\n\nconst main := fn() {\n    io.print_line(\"hello, world\");\n};\n",
    b"\"unterminated",
    b"'a\nb",
    b"\xff\xfe\x80",
    b"// a comment without a newline",
    b"0x 0b2 1e 1.5e10 99999999999999999999999999999",
    b"\0\r\n\t\xef\xbb\xbf",
    b"[..] [1..=3] a...b :> :=",
];

#[test]
fn lex_target_holds_on_edge_inputs() {
    for input in LEX_INPUTS {
        fuzz::targets::lex(input);
    }
}

#[test]
fn lex_target_holds_on_every_single_byte() {
    for byte in 0..=u8::MAX {
        fuzz::targets::lex(&[byte]);
        fuzz::targets::lex(&[b'a', byte, b'"', byte]);
    }
}

#[test]
fn lex_target_holds_over_every_prefix_of_hello() {
    let hello = RealFileSystem::new().read(Path::new(HELLO_PATH)).expect("hello reads");
    for end in 0..=hello.len() {
        fuzz::targets::lex(&hello[..end]);
    }
}

/// Seeds at the edges: none, the zero seed with every function count, the all-ones seed, and one byte short of a seed.
const CODEGEN_INPUTS: &[&[u8]] =
    &[b"", &[0; 9], &[0, 0, 0, 0, 0, 0, 0, 0, 7], &[0xff; 9], &[0xff; 16], &[1, 2, 3, 4, 5, 6, 7]];

#[test]
fn codegen_target_holds_on_edge_inputs() {
    for input in CODEGEN_INPUTS {
        fuzz::targets::codegen(input);
    }
}

/// Every count byte up to twice the most functions, so the count's wrap is crossed once.
const CODEGEN_COUNT_BYTES: u8 = 16;

#[test]
fn codegen_target_holds_over_every_function_count() {
    for count in 0..CODEGEN_COUNT_BYTES {
        fuzz::targets::codegen(&[0x5a, 0xa5, 0x3c, 0xc3, 0x0f, 0xf0, 0x69, 0x96, count]);
    }
}

#[test]
fn language_item_target_is_not_supported_until_week_4() {
    let payload = catch_unwind(|| fuzz::targets::language_item(b"")).err();
    let phase = payload.as_ref().and_then(|payload| payload.downcast_ref::<NotSupported>());
    assert_eq!(phase, Some(&NotSupported("P0")));
}
