//! Tags, R-073: what stands behind a `#`, where, what is refused, and `meta.tag_find`, which reads one back, R-175.

use std::collections::BTreeMap;

use harness::sim::Seed;

use super::super::check::{SOURCE_PATH, check_error_text, check_events, check_run, platform_with_std};

const TAGGED: &str = "scope main;

const Bounds := struct {
    minimum: u32 = 0;
    maximum: u32;
};

const Marker := struct {};

const Label := struct {
    text: String = \"none\";
    weight: s8 = -3;
};

const Names := struct {
    listed: Slice(*u32);
};

const LOUD: Bounds = .{ minimum = 5, maximum = 6 };

const twice := fn(count: u32) -> u32 {
    return count * 2;
};

const bounds_to := fn(maximum: u32) -> Bounds {
    return .{ maximum = twice(maximum) };
};

const bounds_default := fn() -> Bounds {
    return bounds_to(9);
};

#Marker
#Label.{ text = \"volume\" }
const Settings := struct {
    #Bounds.{ minimum = 1, maximum = 10 }
    volume: u32 = 8;

    #LOUD
    #bounds_to(4)
    alarm: u32 = 5;

    plain: u32 = 0;
};

const Choice := union {
    #Label
    first;
    #Names.{ listed = .{ 4, 5 } }
    second: u32;
};

const PICKED: Choice = .second(2);

#bounds_default
const clamp := fn(#Bounds.{ maximum = 1 + 2 } value: u32) -> #Marker u32 {
    return value;
};
";

/// The value of each tag of a program that checks, by the name the dump gives it, those of one name in source order.
fn tags_dumped(source: &str) -> BTreeMap<String, Vec<String>> {
    let platform = platform_with_std(Seed(0));
    let (_, code, events) = check_events(&platform, source.as_bytes(), &["-compiler_dump", "check"]);
    assert_eq!(code, 0, "{events:?}");
    let mut tags: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for event in events.iter().filter(|event| event["path"] == SOURCE_PATH) {
        let Some(name) = event["name"].as_str().filter(|name| name.starts_with('#')) else { continue };
        let holder = event["holder"].as_str().expect("a tag has the declaration that holds it");
        let value = event["value"].as_str().expect("a tag of a program that checks has a value");
        tags.entry(format!("{holder} {name}")).or_default().push(value.to_owned());
    }
    tags
}

#[test]
fn a_tag_is_a_literal_a_constant_a_call_or_a_bare_name_before_each_thing_it_may_describe() {
    let expected = [
        ("main.Choice #first", vec!["Label.{ text = \"none\", weight = -3 }"]),
        ("main.Choice #second", vec!["Names.{ listed = Slice(*u32).{ start = &4, count = 2 } }"]),
        ("main.Settings #", vec!["Marker.{}", "Label.{ text = \"volume\", weight = -3 }"]),
        ("main.Settings #alarm", vec!["Bounds.{ minimum = 5, maximum = 6 }", "Bounds.{ minimum = 0, maximum = 8 }"]),
        ("main.Settings #volume", vec!["Bounds.{ minimum = 1, maximum = 10 }"]),
        ("main.clamp(u32) -> u32 #", vec!["Bounds.{ minimum = 0, maximum = 18 }"]),
        ("main.clamp(u32) -> u32 #(value)", vec!["Bounds.{ minimum = 0, maximum = 3 }"]),
        ("main.clamp(u32) -> u32 #->", vec!["Marker.{}"]),
    ];
    let expected: BTreeMap<String, Vec<String>> = expected
        .into_iter()
        .map(|(name, values)| (name.to_owned(), values.into_iter().map(str::to_owned).collect()))
        .collect();
    assert_eq!(tags_dumped(TAGGED), expected);
}

/// The code, the line and the message of the one error `edited` has in place of the tag `written` of `TAGGED`.
fn one_error(written: &str, edited: &str) -> (String, u64, String) {
    let source = TAGGED.replacen(written, edited, 1);
    assert_ne!(source, TAGGED, "`{written}` stands in the program");
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    assert_eq!((code, diagnostics.len()), (1, 1), "{edited}: {diagnostics:?}");
    let error = &diagnostics[0];
    let line = error["spans"][0]["line"].as_u64().expect("the error has a line");
    let text = |field: &str| error[field].as_str().unwrap_or_default().to_owned();
    (text("code"), line, text("message"))
}

#[test]
fn a_tag_that_is_no_struct_value_or_stands_nowhere_is_one_error() {
    let volume = "#Bounds.{ minimum = 1, maximum = 10 }\n";
    let line_of = |text: &str| TAGGED[..TAGGED.find(text).expect("the text stands there")].lines().count() as u64 + 1;
    let volume_line = line_of(volume.trim_end()) - 1;
    let cases = [
        ("#Bound.{ maximum = 1 }\n", "N0008", "no type named `Bound`"),
        ("#QUIET\n", "N0008", "no value named `QUIET`"),
        ("#twice(2)\n", "N0017", "a tag is a struct value, and this is of type `u32`"),
        ("#Choice\n", "N0017", "a tag is a struct value, and this is of type `Choice`"),
        ("#PICKED\n", "N0017", "a tag is a struct value, and this is of type `Choice`"),
        ("#Bounds\n", "N0033", "leaves out `maximum`"),
        ("#bounds_to\n", "N0012", "this function takes 1 arguments, given 0"),
        ("#bounds_to(4294967295)\n", "N0048", "overflow"),
    ];
    for (edited, code, message) in cases {
        let error = one_error(volume, edited);
        assert!(error.2.contains(message), "{edited}: {error:?}");
        assert_eq!(error.0, code, "{edited}: {error:?}");
        let is_evaluated = code == "N0048";
        assert!(error.1 == volume_line || is_evaluated, "{edited}: {error:?}, not on line {volume_line}");
    }
}

#[test]
fn a_tag_after_what_it_describes_or_before_nothing_is_one_error() {
    assert_eq!(one_error("volume: u32 = 8;", "volume: u32 = 8 #LOUD;").0, "N0003");
    assert_eq!(one_error("plain: u32 = 0;", "plain: u32 = 0;\n    #LOUD").0, "N0003");
}

#[test]
fn a_tag_before_an_alias_or_a_scope_pattern_is_checked_once() {
    let last = "const PICKED: Choice = .second(2);\n";
    let alias = format!("{last}\n#Missing\nconst Limits := Bounds;\n");
    let pattern = format!("{last}\n#Missing\nconst .{{ size_of, align_of }} := scope \"std/meta\";\n");
    for edited in [alias, pattern] {
        let error = one_error(last, &edited);
        assert_eq!((error.0.as_str(), error.2.as_str()), ("N0008", "no value named `Missing`"), "{edited}");
    }
}

const READ: &str = "
const meta := scope \"std/meta\";

#Label.{ weight = 1 }
#Label.{ weight = 2 }
const Pair := struct(T: type) {
    left: T;
};

const weight_of := fn(value: $T) -> s8 {
    return switch meta.tag_find(T, Label) {
        case .some(label): { label.weight };
        case .none: { 0 };
    };
};

const SETTINGS: s8 = weight_of(Settings.{});
const PAIR: s8 = weight_of(Pair(u8).{ left = 1 });
const CHOICE: s8 = weight_of(PICKED);
const NUMBER: s8 = weight_of(1);
";

/// `meta.tag_find` gives the first tag of the type before the type's declaration, a generic one's at every argument,
/// and `.none` for a type without one, a field's or variant's tag being no tag of the type.
#[test]
fn tag_find_reads_the_first_tag_of_a_type() {
    let platform = platform_with_std(Seed(0));
    let source = format!("{TAGGED}{READ}");
    let (_, code, events) = check_events(&platform, source.as_bytes(), &["-compiler_dump", "check"]);
    assert_eq!(code, 0, "{events:?}");
    let value = |name: &str| {
        let event = events.iter().find(|event| event["path"] == SOURCE_PATH && event["name"] == name);
        event.unwrap_or_else(|| panic!("`{name}` has its event"))["value"].clone()
    };
    assert_eq!([value("SETTINGS"), value("PAIR"), value("CHOICE"), value("NUMBER")], ["-3", "1", "0", "0"]);
}

/// What the programs of the cycles through tags declare first.
const BOUNDED: &str = "scope main;

const meta := scope \"std/meta\";

const Bounds := struct { maximum: u32; };

const maximum_or := fn(bounds: ?Bounds) -> u32 {
    return switch bounds {
        case .some(found): { found.maximum };
        case .none: { 0 };
    };
};

";

/// A cycle through tags is one error whatever the order of the declarations, R-198: it starts at the tag with the
/// smallest stable key, names each step, and marks the use of each.
#[test]
fn a_cycle_through_tags_is_one_error_that_names_each_step() {
    let settings = "#Bounds.{ maximum = maximum_or(meta.tag_find(Settings, Bounds)) }\n\
                    const Settings := struct { volume: u32; };\n";
    let settings_by_constant = "#Bounds.{ maximum = MAX }\nconst Settings := struct { volume: u32; };\n";
    let maximum = "const MAX := maximum_or(meta.tag_find(Settings, Bounds));\n";
    let first = "#Bounds.{ maximum = maximum_or(meta.tag_find(Second, Bounds)) }\n\
                 const First := struct { volume: u32; };\n";
    let second = "#Bounds.{ maximum = maximum_or(meta.tag_find(First, Bounds)) }\n\
                  const Second := struct { volume: u32; };\n";
    let second_by_constant = "#Bounds.{ maximum = MAX }\nconst Second := struct { volume: u32; };\n";
    let maximum_of_first = "const MAX := maximum_or(meta.tag_find(First, Bounds));\n";
    // The declarations, the start of the one whose tag has the error, and the steps after that tag.
    let programs = [
        (vec![settings], settings, vec!["`Settings`"]),
        (vec![settings_by_constant, maximum], settings_by_constant, vec!["`MAX`", "`Settings`"]),
        (vec![first, second], first, vec!["`Second`", "the tag of `Second`", "`First`"]),
        (
            vec![first, maximum_of_first, second_by_constant],
            first,
            vec!["`Second`", "the tag of `Second`", "`MAX`", "`First`"],
        ),
    ];
    for (declarations, reporting, steps) in programs {
        let reversed = declarations.iter().rev().copied().collect::<String>();
        for written in [declarations.concat(), reversed] {
            let source = format!("{BOUNDED}{written}");
            let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
            assert_eq!((code, diagnostics.len()), (1, 1), "{written}: {diagnostics:?}");
            assert_eq!(diagnostics[0]["code"], "N0041", "{written}");
            let start = source.find(reporting).expect("the program holds the tag");
            let line = source[..start].matches('\n').count() + 1;
            assert_eq!(diagnostics[0]["spans"][0]["line"], line, "{written}");
            assert_eq!(diagnostics[0]["spans"].as_array().map(Vec::len), Some(steps.len() + 1), "{written}");
            let message = diagnostics[0]["message"].as_str().unwrap_or_default();
            assert!(steps.iter().all(|step| message.contains(&format!("needs {step}"))), "{written}: {message}");
        }
    }
}

/// A tag in a function type that stands within a type is held by no declaration, so nothing would read it: it waits.
#[test]
fn a_tag_within_a_nested_function_type_waits_for_its_phase() {
    for declaration in [
        "const each := fn(call: fn(#Missing value: u8)) { };",
        "const each := fn(call: fn(value: u8) -> #Missing u8) { };",
        "const Holder := struct { call: fn(#Missing value: u8); };",
    ] {
        let source = format!("scope main;\n\n{declaration}\n");
        let (code, text) = check_error_text(&platform_with_std(Seed(0)), source.as_bytes());
        assert_eq!((code, text.as_str()), (2, "nya check: not supported yet: P5\n"), "{declaration}");
    }
}
