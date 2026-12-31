//! `-compiler_dump check`: the layout of a declared type and the rows of a body.

use harness::sim::Seed;
use serde_json::json;

use super::super::check::{SOURCE_PATH, check_events, platform_with_std};

/// A declared type's event carries its layout, and a function's every row the lowering reads, R-378: places with their
/// types, blocks, locals, a conversion and the trap site of an operator.
#[test]
fn check_dump_shows_layouts_and_a_body_s_rows() {
    let source = "scope main;\n\nconst Pair := struct { left: u8; right: u64; };\n\n\
                  const reading := fn(at: *u8) -> *u8 {\n    return at;\n};\n\n\
                  const f := fn(pair: Pair, at: *mut u8) -> u64 {\n    let mut held := pair.right;\n    \
                  reading(at);\n    return held + 1;\n};\n";
    let platform = platform_with_std(Seed(0));
    let (_, code, events) = check_events(&platform, source.as_bytes(), &["-compiler_dump", "check"]);
    assert_eq!(code, 0, "{events:?}");
    let of = |name: &str| {
        let found = events.iter().find(|event| event["path"] == SOURCE_PATH && event["name"] == name);
        found.unwrap_or_else(|| panic!("`{name}` has its event: {events:?}"))
    };
    assert_eq!(of("Pair")["layout"], json!({ "size": 16, "align": 8, "offsets": [0, 8] }));
    assert!(of("Pair")["blocks"].is_null() && of("f")["layout"].is_null());
    let f = of("f");
    let local = |written: &str, mutable: bool| json!({ "type": written, "mutable": mutable, "addressed": false });
    assert_eq!(f["locals"], json!([local("Pair", false), local("*mut u8", false), local("u64", true)]));
    let place = |row: &str, written: &str| json!({ "row": row, "type": written });
    assert_eq!(f["places"][0], place("Local(0)", "Pair"));
    assert_eq!(f["places"][1], place("Field { place: 0, index: 1 }", "u64"));
    assert_eq!(f["blocks"], json!([{ "statements": [0, 3], "value": null }]));
    let statements = f["statement_rows"].as_array().expect("the statements' rows");
    assert_eq!(f["statements"], statements.len());
    let expressions = f["expression_rows"].as_array().expect("the expressions' rows");
    assert_eq!(f["expressions"], expressions.len());
    let passed = expressions.iter().find(|row| !row["converted"].is_null()).expect("`at` passes as a `*u8`");
    assert_eq!((&passed["type"], &passed["converted"]), (&"*mut u8".into(), &"*u8".into()));
    let copy_start = source.find("const f").expect("f stands in the source");
    let plus = source.find("+ 1").expect("the sum stands in the source") - copy_start;
    assert!(expressions.iter().any(|row| row["site"] == plus && row["type"] == "u64"), "{expressions:?}");
    assert_eq!(f["callees"][0], "reading");
    assert!(f["waits_for"].is_null());
}

/// A form of a later phase in a program with an error ends no dump: its declaration alone has no event.
#[test]
fn a_dump_passes_over_a_form_of_a_later_phase_beside_an_error() {
    let source = b"scope main;\n\nconst g := fn() -> u32 {\n    @trace(\"traced\") {}\n    return 1;\n};\n\n\
                   const f := fn() -> u32 {\n    return missing;\n};\n";
    for stage in ["check", "names"] {
        let platform = platform_with_std(Seed(0));
        let (_, code, events) = check_events(&platform, source, &["-compiler_dump", stage]);
        assert_eq!(code, 1, "{stage}: {events:?}");
        let dumped = |name: &str| {
            events.iter().any(|event| {
                event["path"] == SOURCE_PATH
                    && (event["name"] == name || event["text"].as_str() == Some(&format!("main.{name}() -> u32")))
            })
        };
        assert_eq!((dumped("g"), dumped("f")), (false, true), "{stage}: {events:?}");
    }
}

/// A body holding a value a later phase brings is dumped with that phase before the program is refused.
#[test]
fn check_dump_names_the_phase_a_body_waits_for() {
    let source = b"scope main;\n\nconst same := fn(x: u32) -> u32 {\n    return x;\n};\n\n\
                   const f := fn() {\n    let x := 3 |> same;\n};\n";
    let platform = platform_with_std(Seed(0));
    let (_, code, events) = check_events(&platform, source, &["-compiler_dump", "check"]);
    let f = events.iter().find(|event| event["path"] == SOURCE_PATH && event["name"] == "f").expect("`f` is dumped");
    assert_eq!((code, &f["waits_for"]), (2, &"P6".into()));
}

/// Control flow's rows: each arm with its patterns and the range of its guard's entries, the loops and labelled blocks,
/// and which of them a jump names, counted in the line and in the trace's counters.
#[test]
fn check_dump_shows_arms_guards_and_jump_targets() {
    let source = "scope main;\n\nconst f := fn(value: u64) -> u64 {\n    let found: u64 = block:out {\n        \
                  loop limit iterations 3 {\n            switch value {\n                \
                  case 1, 2: { break out 5; };\n                case n if n > 7 and let 9 := n: { continue; };\n                \
                  case _: { break; };\n            }\n        }\n        6\n    };\n    return found;\n};\n";
    let platform = platform_with_std(Seed(0));
    let (_, code, events) = check_events(&platform, source.as_bytes(), &["-compiler_dump", "check"]);
    assert_eq!(code, 0, "{events:?}");
    let f =
        events.iter().find(|event| event["path"] == SOURCE_PATH && event["name"] == "f").expect("`f` has its event");
    let arms = f["arms"].as_array().expect("the arms");
    let guards: Vec<&serde_json::Value> = arms.iter().map(|arm| &arm["guards"]).collect();
    assert_eq!(guards, [&json!([0, 0]), &json!([0, 2]), &json!([0, 0])]);
    assert_eq!(arms[0]["patterns"].as_array().map(Vec::len), Some(2));
    let entries: Vec<&str> =
        f["guards"].as_array().expect("the guards").iter().filter_map(|row| row.as_str()).collect();
    assert!(
        matches!(entries.as_slice(), [first, second] if first.starts_with("Condition") && second.starts_with("Let"))
    );
    assert_eq!(f["targets"][0], json!({ "kind": "block" }));
    assert_eq!(f["targets"][1]["kind"], "loop");
    let statements = f["statement_rows"].to_string();
    for jump in ["Break { target: 0, value: Some(", "Continue { target: 1 }", "Break { target: 1, value: None }"] {
        assert!(statements.contains(jump), "{jump}: {statements}");
    }
}
