//! `crates/frontend/src/check/tail_calls.rs`: which calls of a function to itself may take its frame, R-390, as the
//! interpreter and the lowering both read it.

use std::path::Path;

use fuzz::generate_body::declared;
use harness::sim::{FileSystem, RealFileSystem, Seed};

use crate::interpret::constants;

use super::super::check::{errors_of, one_error_on, platform_with_std};

#[test]
fn a_self_call_takes_the_frame_where_a_return_gives_it_and_no_argument_points_into_it() {
    for (last, taken) in [
        ("return f(pointer, value - 1);", 1),
        ("return f(pointer, f(pointer, 0));", 1),
        ("return other(pointer, value);", 0),
        ("return f(pointer, value - 1) + 1;", 0),
        ("let given := f(pointer, value - 1);\n    return given;", 0),
        ("let next: u32 = 1;\n    return f(&next, value - 1);", 0),
    ] {
        let source = format!(
            "const other := fn(pointer: *u32, value: u32) -> u32 {{\n    return value;\n}};\n\n\
             const f := fn(pointer: *u32, value: u32) -> u32 {{\n    if value == 0 {{\n        return 0;\n    }}\n    \
             {last}\n}};\n"
        );
        let database = constants::program(&source);
        let input = database.instance_input(declared(&database, "f")).expect("f checks clean");
        assert_eq!(input.self_tail_calls.len(), taken, "{last}");
    }
}

/// A form whose leading word is `tail`, declared on line 3 after `scope main;` and a blank line.
const TAIL_FORM: &str =
    "scope main;\n\nconst (tail _ twice) := fn(value: u64) -> u64 {\n    return value + value;\n};\n";

/// A use of `TAIL_FORM`'s form.
const TAIL_FORM_USE: &str = "\nconst doubled := fn() -> u64 {\n    let value := tail 3 twice;\n    return value;\n};\n";

#[test]
fn r390_tail_is_reserved_as_if_is() {
    let platform = platform_with_std(Seed(0));
    one_error_on(&platform, TAIL_FORM.as_bytes(), 3, "a form opening at `tail` without `@override_syntax`");
    let overridden =
        format!("{}{TAIL_FORM_USE}", TAIL_FORM.replacen("scope main;\n", "scope main;\n@override_syntax\n", 1));
    let (code, errors) = errors_of(&platform, overridden.as_bytes());
    assert_eq!((code, errors.len()), (0, 0), "`@override_syntax` after the scope line frees `tail`: {errors:?}");
}

const GOLDEN_DIRECTORY: &str = "tests/diagnostics";

/// Each `tail` R-390 refuses at P3: the case, the reason of R-390's list it breaks, the program and the line of its
/// `tail`.
const REFUSED_TAILS: &[(&str, &str, &[u8], u64)] = &[
    ("an operand that is not a call", "call", b"scope main;\n\nconst next := fn(count: u64) -> u64 {\n    return tail count + 1;\n};\n", 4),
    (
        "a `@c_import` callee",
        "convention",
        b"scope main;\n\n@c_import const labs: fn(value: s64) -> s64;\n\nconst magnitude := fn(value: s64) -> s64 {\n    return tail labs(value);\n};\n",
        6,
    ),
    (
        "a `defer` live at the return",
        "cleanup",
        b"scope main;\n\nconst record := fn(digits: *mut u64) {\n    *digits = *digits + 1;\n};\n\nconst countdown := fn(count: u64, digits: *mut u64) -> u64 {\n    defer record(digits);\n    if count == 0 {\n        return 0;\n    }\n    return tail countdown(count - 1, digits);\n};\n",
        12,
    ),
    (
        "a callee of other parameter types",
        "signature",
        b"scope main;\n\nconst widen := fn(count: u32) -> u64 {\n    return u64.(count);\n};\n\nconst forward := fn(count: u32, extra: u32) -> u64 {\n    return tail widen(count);\n};\n",
        8,
    ),
    (
        "a callee of another return type",
        "signature",
        b"scope main;\n\nconst same := fn(count: u32) -> u32 {\n    return count;\n};\n\nconst widened := fn(count: u32) -> u64 {\n    return tail same(count);\n};\n",
        8,
    ),
    (
        "`&` of a local",
        "frame",
        b"scope main;\n\nconst read := fn(place: *u64) -> u64 {\n    return *place;\n};\n\nconst reread := fn(place: *u64) -> u64 {\n    let local: u64 = *place;\n    return tail read(&local);\n};\n",
        9,
    ),
    (
        "`&mut` of a local",
        "frame",
        b"scope main;\n\nconst bump := fn(count: *mut u64) -> u64 {\n    *count += 1;\n    return *count;\n};\n\nconst bump_copy := fn(count: *mut u64) -> u64 {\n    let mut local: u64 = *count;\n    return tail bump(&mut local);\n};\n",
        10,
    ),
    (
        "a slice of a local",
        "frame",
        b"scope main;\n\nconst first := fn(values: Slice(*u64)) -> u64 {\n    return 0;\n};\n\nconst first_of_copy := fn(values: Slice(*u64)) -> u64 {\n    let local: u64[2] = .{ 1, 2 };\n    return tail first(local[..]);\n};\n",
        9,
    ),
    (
        "a local passed as a `*T` receiver",
        "frame",
        b"scope main;\n\nconst Counter := struct {\n    count: u64;\n};\n\nconst Counter.value := fn(counter: *Counter) -> u64 {\n    return counter.count;\n};\n\nconst Counter.copied_value := fn(counter: *Counter) -> u64 {\n    let local: Counter = *counter;\n    return tail local.value();\n};\n",
        13,
    ),
    (
        "`&` of a parameter",
        "frame",
        b"scope main;\n\nconst read := fn(place: *u64, value: u64) -> u64 {\n    return *place + value;\n};\n\nconst read_value := fn(place: *u64, value: u64) -> u64 {\n    return tail read(&value, value);\n};\n",
        8,
    ),
    (
        "a slice of a parameter",
        "frame",
        b"scope main;\n\nconst first := fn(values: u64[2], view: Slice(*u64)) -> u64 {\n    return values[0] + view[0];\n};\n\nconst first_of_own := fn(values: u64[2], view: Slice(*u64)) -> u64 {\n    return tail first(values, values[..]);\n};\n",
        8,
    ),
    (
        "a local passed as a `*T` operand",
        "frame",
        b"scope main;\n\nconst Counter := struct {\n    count: u64;\n};\n\nconst Counter.(-_) := fn(counter: *Counter) -> u64 {\n    return counter.count;\n};\n\nconst Counter.negated_copy := fn(counter: *Counter) -> u64 {\n    let local: Counter = *counter;\n    return tail -local;\n};\n",
        13,
    ),
    (
        "`tail` that is not a `return` operand",
        "position",
        b"scope main;\n\nconst countdown := fn(count: u64) -> u64 {\n    if count == 0 {\n        return 0;\n    }\n    let next := tail countdown(count - 1);\n    return next;\n};\n",
        7,
    ),
];

#[test]
fn r390_refused_tail_gives_its_golden_error() {
    let platform = platform_with_std(Seed(0));
    let files = RealFileSystem::new();
    let mut codes: Vec<(&str, &str, String)> = Vec::new();
    for (case, reason, source, line) in REFUSED_TAILS {
        let error = one_error_on(&platform, source, *line, case);
        let code = error["code"].as_str().expect("the error has a code").to_owned();
        for extension in ["nl", "expected"] {
            let golden = Path::new(GOLDEN_DIRECTORY).join(format!("{code}.{extension}"));
            assert!(files.exists(&golden), "{case}: `{code}` has its golden {}", golden.display());
        }
        codes.push((case, reason, code));
    }
    // The error names its reason: two cases breaking different rules never share a code.
    for (index, (case, reason, code)) in codes.iter().enumerate() {
        for (other_case, other_reason, other_code) in &codes[index + 1..] {
            if reason != other_reason {
                assert_ne!(code, other_code, "{case} and {other_case} break different rules of R-390");
            }
        }
    }
    let accepted = b"scope main;\n\nconst countdown := fn(count: u64, steps: u64) -> u64 {\n    if count == 0 {\n        return steps;\n    }\n    return tail countdown(count - 1, steps + 1);\n};\n";
    let (code, errors) = errors_of(&platform, accepted);
    assert_eq!((code, errors.len()), (0, 0), "a `tail` meeting every rule checks: {errors:?}");
}

/// `countdown` with its recursive call wrapped in `meta.tail_call` as `WRAPPED_CALL` places it, R-267, R-390.
const PRIMITIVE_SOURCE: &str = "scope main;\n\nconst meta := scope \"std/meta\";\n\nconst record := fn(digits: *mut u64) {\n    *digits = *digits + 1;\n};\n\nconst countdown := fn(count: u64, digits: *mut u64) -> u64 {\n    if count == 0 {\n        return 0;\n    }\nBODY};\n";

/// Where `PRIMITIVE_SOURCE`'s body goes; its first line is line 13.
const PRIMITIVE_BODY: &str = "BODY";

#[test]
fn r390_tail_is_a_std_core_template_over_meta_tail_call() {
    let platform = platform_with_std(Seed(0));
    let core = RealFileSystem::new().read(Path::new("lib/language/core.nl")).expect("language/core.nl reads");
    let core = String::from_utf8(core).expect("language/core.nl is UTF-8");
    assert!(core.contains("const (tail _) := "), "language/core declares the template `(tail _)`, R-268");
    let program = |body: &str| PRIMITIVE_SOURCE.replace(PRIMITIVE_BODY, body);
    let accepted = program("    return meta.tail_call(countdown(count - 1, digits));\n");
    let (code, errors) = errors_of(&platform, accepted.as_bytes());
    assert_eq!((code, errors.len()), (0, 0), "`meta.tail_call` as a `return` operand checks: {errors:?}");
    // Each refusal of the primitive has the code of the same refusal written with `tail`.
    // Each case: its body, `X` standing for the call, and the line of the call.
    let refusals = [
        ("not a `return` operand", "    let next := X;\n    return next;\n", 13),
        ("a `defer` live at the return", "    defer record(digits);\n    return X;\n", 14),
    ];
    for (case, body, line) in refusals {
        let primitive = program(&body.replace('X', "meta.tail_call(countdown(count - 1, digits))"));
        let template = program(&body.replace('X', "tail countdown(count - 1, digits)"));
        let primitive_error = one_error_on(&platform, primitive.as_bytes(), line, case);
        let template_error = one_error_on(&platform, template.as_bytes(), line, case);
        assert_eq!(primitive_error["code"], template_error["code"], "{case}: `tail` is `meta.tail_call` underneath");
    }
}
