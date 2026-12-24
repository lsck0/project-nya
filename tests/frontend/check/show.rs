//! The value of a constant in `-compiler_dump check`, as the literal that would give it.

use harness::sim::Seed;

use super::super::check::{SOURCE_PATH, check_events, platform_with_std};

const DECLARED: &str = "scope main;

const Empty := struct {};
const Numbers := struct { low: s8; wide: u64; flag: b8; single: f32; double: f64; };
const Pair := struct { left: s8; right: u32x2; };
const Choice := union { first; second: Pair; };
const Way := enum open s8 { back = -2; onward = 1; };
const Texts := struct { empty: String; escaped: String; long: String; };
const Named := struct { name: String; pair: *Pair; };

const PAIR: Pair = .{ left = -3, right = .{ 4, 5 } };

";

/// Each constant's type and value beside what the dump shows of it. A number or a text alone is folded into the
/// signature.
#[test]
fn a_value_is_shown_by_its_type() {
    let long = "x".repeat(33);
    let cases = [
        (
            "Numbers",
            ".{ low = -128, wide = 18446744073709551615, flag = true, single = 0.5, double = -2.25 }".to_owned(),
            "Numbers.{ low = -128, wide = 18446744073709551615, flag = true, single = 0.5, double = -2.25 }".to_owned(),
        ),
        ("u32x2", ".{ 4, 5 }".to_owned(), ".{ 4, 5 }".to_owned()),
        ("Empty", ".{}".to_owned(), "Empty.{}".to_owned()),
        ("Pair", ".{ left = -3, right = .{ 4, 5 } }".to_owned(), "Pair.{ left = -3, right = .{ 4, 5 } }".to_owned()),
        ("Choice", ".first".to_owned(), ".first".to_owned()),
        ("Choice", ".second(PAIR)".to_owned(), ".second(Pair.{ left = -3, right = .{ 4, 5 } })".to_owned()),
        ("Way", ".back".to_owned(), ".back".to_owned()),
        ("Way[2]", ".{ .onward, .back }".to_owned(), "Array(Way, 2).{ items = .{ .onward, .back } }".to_owned()),
        (
            "Texts",
            format!(".{{ empty = \"\", escaped = \"a\\nb\", long = \"{long}\" }}"),
            format!("Texts.{{ empty = \"\", escaped = \"a\\nb\", long = \"{}\"... 33 }}", &long[..32]),
        ),
        (
            "Named",
            ".{ name = \"it\", pair = &PAIR }".to_owned(),
            "Named.{ name = \"it\", pair = &Pair.{ left = -3, right = .{ 4, 5 } } }".to_owned(),
        ),
    ];
    for (written, value, shown) in cases {
        let source = format!("{DECLARED}const VALUE: {written} = {value};\n");
        let flags = ["-compiler_dump", "check"];
        let (_, code, events) = check_events(&platform_with_std(Seed(0)), source.as_bytes(), &flags);
        assert_eq!(code, 0, "{written} {value}: {events:?}");
        let event = events.iter().find(|event| event["path"] == SOURCE_PATH && event["name"] == "VALUE");
        assert_eq!(event.expect("`VALUE` has its event")["value"], shown, "{written} {value}");
    }
}

/// The value of a `?*T` is shown by its variant, though its layout has no tag, R-254.
#[test]
fn the_dump_shows_the_variant_of_an_optional_pointer() {
    let source = "scope main;\n\nconst NINE: u32 = 9;\nconst PRESENT: ?*u32 = &NINE;\nconst ABSENT: ?*mut u32 = .none;\n\
                  const NESTED: ??*u32 = .some(.none);\nconst Held := struct { count: u8; found: ?*u32; };\n\
                  const HELD: Held = .{ count = 1, found = &NINE };\n";
    let platform = platform_with_std(Seed(0));
    let (_, code, events) = check_events(&platform, source.as_bytes(), &["-compiler_dump", "check"]);
    assert_eq!(code, 0, "{events:?}");
    let shown = |name: &str| {
        let event = events.iter().find(|event| event["path"] == SOURCE_PATH && event["name"] == name);
        event.unwrap_or_else(|| panic!("`{name}` has its event"))["value"].as_str().unwrap_or_default().to_owned()
    };
    assert_eq!([shown("PRESENT"), shown("ABSENT"), shown("NESTED")], [".some(&9)", ".none", ".some(.none)"]);
    assert!(shown("HELD").contains("found = .some(&9)"), "{}", shown("HELD"));
}
