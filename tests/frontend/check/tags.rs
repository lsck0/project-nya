//! Tags, R-073: what stands behind a `#`, where, what is refused, and `meta.tag_find`, which reads one back, R-175.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use harness::sim::{Platform, Seed, SimulatedConsole};

use super::super::check::{
    SOURCE_PATH, assert_names, assert_program_checks, check_error_text, check_events, check_one_error, check_run,
    line_holding, one_error, platform_with_std, primary_of, program_one_error_at, variant,
};
use super::super::meta::{checks_clean, facts_hold};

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
fn tagged_one_error(written: &str, edited: &str) -> (String, u64, String) {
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
        let error = tagged_one_error(volume, edited);
        assert!(error.2.contains(message), "{edited}: {error:?}");
        assert_eq!(error.0, code, "{edited}: {error:?}");
        let is_evaluated = code == "N0048";
        assert!(error.1 == volume_line || is_evaluated, "{edited}: {error:?}, not on line {volume_line}");
    }
}

#[test]
fn a_tag_after_what_it_describes_or_before_nothing_is_one_error() {
    assert_eq!(tagged_one_error("volume: u32 = 8;", "volume: u32 = 8 #LOUD;").0, "N0003");
    assert_eq!(tagged_one_error("plain: u32 = 0;", "plain: u32 = 0;\n    #LOUD").0, "N0003");
}

#[test]
fn a_tag_before_an_alias_or_a_scope_pattern_is_checked_once() {
    let last = "const PICKED: Choice = .second(2);\n";
    let alias = format!("{last}\n#Missing\nconst Limits := Bounds;\n");
    let pattern = format!("{last}\n#Missing\nconst .{{ size_of, align_of }} := scope \"std/meta\";\n");
    for edited in [alias, pattern] {
        let error = tagged_one_error(last, &edited);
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

const TAGGED_SETTINGS: &str = "const Bounds := struct {
    minimum: u32;
    maximum: u32;
};

const Command := struct {
    #tag.Key
    name: String;
    summary: String = \"\";
};

#Command.{ name = \"quit\" }
const command_quit := fn() {};

const NONE_FOUND: Bounds = .{ minimum = 99, maximum = 99 };

const LOUD: Bounds = .{ minimum = 5, maximum = 6 };

const bounds_up_to := fn(maximum: u32 = 1) -> Bounds {
    return .{ minimum = 0, maximum = maximum };
};

const Settings := struct {
    #Bounds.{ minimum = 0, maximum = 10 }
    volume: u32 = 8;

    #bounds_up_to
    muted: u32 = 0;

    #bounds_up_to(4)
    level: u32 = 2;

    #LOUD
    alarm: u32 = 5;
};

@must_use
const volume_clamp := fn(#Bounds.{ minimum = 0, maximum = 10 } volume: u32) -> #Bounds.{ minimum = 0, maximum = 10 } u32 {
    return volume;
};
";

#[test]
fn r073_tags_take_struct_values_constants_and_calls_and_a_misspelt_mark_or_tag_is_undefined() {
    let platform = platform_with_std(Seed(0));
    facts_hold(
        &platform,
        TAGGED_SETTINGS,
        &[
            "meta.tag_find(meta.fields(Settings)[0], Bounds).or(NONE_FOUND).maximum == 10",
            "meta.tag_find(meta.fields(Settings)[1], Bounds).or(NONE_FOUND).maximum == 1",
            "meta.tag_find(meta.fields(Settings)[2], Bounds).or(NONE_FOUND).maximum == 4",
            "meta.tag_find(meta.fields(Settings)[3], Bounds).or(NONE_FOUND).minimum == 5",
            "meta.tag_find(meta.parameters(volume_clamp)[0], Bounds).or(NONE_FOUND).maximum == 10",
            "meta.tag_find(meta.result(volume_clamp), Bounds).or(NONE_FOUND).minimum == 0",
            "meta.tag_find(meta.result(volume_clamp), Bounds).or(NONE_FOUND).maximum == 10",
        ],
    );
    let head = "scope main;\n\nconst meta := scope \"std/meta\";\n\n";
    let mark = format!("{head}{}", TAGGED_SETTINGS.replacen("@must_use", "@must_uze", 1));
    check_one_error(&platform, mark.as_bytes(), "@must_uze", "a misspelt mark is an undefined name");
    let tag = format!(
        "{head}{}",
        TAGGED_SETTINGS.replacen(
            "#Bounds.{ minimum = 0, maximum = 10 }\n",
            "#Bound.{ minimum = 0, maximum = 10 }\n",
            1
        )
    );
    check_one_error(&platform, tag.as_bytes(), "#Bound.{", "a misspelt tag is an undefined name");
    let trailing =
        format!("{head}{}", TAGGED_SETTINGS.replacen("    #LOUD\n    alarm: u32 = 5;", "    alarm: u32 = 5 #LOUD;", 1));
    assert_ne!(trailing, format!("{head}{TAGGED_SETTINGS}"), "the tag moves after its field");
    check_one_error(&platform, trailing.as_bytes(), "alarm: u32 = 5 #LOUD;", "a tag stands before what it annotates");
    let argument = format!("{head}{}", TAGGED_SETTINGS.replacen("@must_use", "@deprecated(1)", 1));
    check_one_error(
        &platform,
        argument.as_bytes(),
        "@deprecated(1)",
        "`@deprecated` takes a `String`, never an integer",
    );
    let body = "const value := fn() -> u32 {\n    return 1;\n};\n";
    checks_clean(&platform, &format!("scope main;\n@single\n\n{body}"), "`@single` follows the scope line");
    let above = format!("@single\nscope main;\n\n{body}");
    check_one_error(&platform, above.as_bytes(), "@single", "`@single` above the scope line is an error");
    let traced = "scope main;\n\nconst total := fn(count: u64) -> u64 {\n    let mut total: u64 = 0;\n    \
                  @trace(\"sum\") {\n        for index in 0..count {\n            total += index;\n        }\n    }\n    \
                  return total;\n};\n";
    checks_clean(&platform, traced, "`@trace` stands before a block");
    let key = format!("{head}{}", TAGGED_SETTINGS.replacen("#tag.Key", "#tag.Kee", 1));
    check_one_error(&platform, key.as_bytes(), "#tag.Kee", "a tag type's key field is marked `#tag.Key`, R-064");
    checks_clean(
        &platform,
        &format!("scope main;\n@override_syntax\n\n{body}"),
        "`@override_syntax` follows the scope line",
    );
    let override_above = format!("@override_syntax\nscope main;\n\n{body}");
    check_one_error(
        &platform,
        override_above.as_bytes(),
        "@override_syntax",
        "`@override_syntax` above the scope line",
    );
}

/// `nya check -format json` over `source` with `arguments` after it, on a platform holding `std/`: the exit code and
/// every event.
fn program_check_events(source: &str, arguments: &[&str]) -> (u8, Vec<serde_json::Value>) {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..platform_with_std(Seed(0)) };
    platform.files.write(Path::new(SOURCE_PATH), source.as_bytes()).expect("the simulated file system writes");
    let mut line: Vec<String> = ["check", SOURCE_PATH, "-format", "json"].map(str::to_owned).to_vec();
    line.extend(arguments.iter().map(|argument| (*argument).to_owned()));
    let code = cli::run(&line, &platform);
    let events = String::from_utf8_lossy(&console.output())
        .lines()
        .map(|line| serde_json::from_str(line).unwrap_or_else(|_| panic!("every line is one JSON event: {line}")))
        .collect();
    (code, events)
}

const COMMAND_TAG: &str = r#"scope main;

const Command := struct {
    #tag.Key
    name: String;
    summary: String = "";
};
"#;

const TAGGED_COMMANDS: &str = r#"
#Command.{ name = "quit", summary = "leave the program" }
const _ := fn() {};

#Command.{ name = "help", summary = "list the commands" }
const _ := fn() {};
"#;

#[test]
fn r064_const_underscore_needs_a_tag_and_a_key_no_other_underscore_of_its_scope_has() {
    let tagged = format!("{COMMAND_TAG}{TAGGED_COMMANDS}");
    assert_program_checks(&tagged, "two tagged `const _` with distinct keys in one scope");
    let equal_keys = variant(&tagged, r#"name = "help""#, r#"name = "quit""#);
    let diagnostic = one_error(&equal_keys, "two `const _` whose key fields are equal, their summaries apart");
    let declarations: Vec<usize> = equal_keys.match_indices("const _ := fn() {};").map(|(offset, _)| offset).collect();
    assert_eq!(declarations.len(), 2, "the program holds two `const _`");
    let second_line = equal_keys[..declarations[1]].matches('\n').count() + 1;
    let line = primary_of(&diagnostic)["line"].as_u64();
    assert_eq!(line, u64::try_from(second_line).ok(), "the error is at the second `const _`");
    assert_names(&diagnostic, declarations[0], "the error names the first `const _`");
    let untagged = format!("{tagged}\nconst _ := 7;\n");
    program_one_error_at(&untagged, "const _ := 7;", "a `const _` without a tag");
}

const COMMAND_RUN: &str = r#"
const meta := scope "std/meta";

const COMMANDS := meta.tagged(Command);

const command_run := fn(name: String) -> b8 {
    unroll for command in COMMANDS {
        if command.tag.name == name {
            command.target();
            return true;
        }
    }
    return false;
};
"#;

/// The stable symbols of every item `nya check` lowers from `source`, read from the `symbol` field of its `codegen`
/// dump, PROJECT_SPEC, Decisions, 2026-12-22, the codegen dump's items.
fn lowered_symbols(source: &str) -> BTreeSet<String> {
    let (code, events) = program_check_events(source, &["-compiler_dump", "codegen"]);
    assert_eq!(code, 0, "the program checks and lowers: {events:?}\n{source}");
    let symbols: BTreeSet<String> = events
        .iter()
        .filter(|event| event["event"] == "dump" && event["stage"] == "codegen")
        .filter_map(|event| event["symbol"].as_str().map(str::to_owned))
        .collect();
    assert!(!symbols.is_empty(), "the codegen dump names the lowered functions: {events:?}");
    symbols
}

#[test]
fn r064_const_underscore_keeps_its_symbol_while_moved_or_its_other_fields_edited() {
    let written = format!("{COMMAND_TAG}{TAGGED_COMMANDS}{COMMAND_RUN}");
    let moved = format!(
        "{COMMAND_TAG}{}{COMMAND_RUN}",
        r#"
#Command.{ name = "help", summary = "print every command" }
const _ := fn() {};

#Command.{ name = "quit", summary = "exit at once" }
const _ := fn() {};
"#
    );
    let renamed = variant(&written, r#"name = "quit""#, r#"name = "exit""#);
    let symbols = lowered_symbols(&written);
    assert_eq!(lowered_symbols(&moved), symbols, "moving a `const _` or editing its summary renames nothing");
    assert_ne!(lowered_symbols(&renamed), symbols, "a changed key field is a changed identity");
}

const ROUTE_TAGGED: &str = r#"
const Route := struct {
    #tag.Key
    name: String;
};

#Command.{ name = "quit", summary = "leave the program" }
const _ := fn() {};

#Route.{ name = "quit" }
const _ := fn() {};

const meta := scope "std/meta";

const COMMANDS := meta.tagged(Command);
const ROUTES := meta.tagged(Route);

const tagged_run := fn() {
    unroll for command in COMMANDS {
        command.target();
    }
    unroll for route in ROUTES {
        route.target();
    }
};
"#;

#[test]
fn r064_const_underscore_identity_holds_the_tag_type_beside_its_key_values() {
    let both = format!("{COMMAND_TAG}{ROUTE_TAGGED}");
    assert_program_checks(&both, "two `const _` of equal key values under two tag types");
    let command_only = variant(&both, "#Route.{ name = \"quit\" }\nconst _ := fn() {};\n", "");
    let (with_route, without_route) = (lowered_symbols(&both), lowered_symbols(&command_only));
    assert!(without_route.is_subset(&with_route), "the route's `const _` renames nothing else: {with_route:?}");
    assert_eq!(with_route.len(), without_route.len() + 1, "the route's `const _` has its own symbol: {with_route:?}");
}

const COMMAND_LABEL: &str = r#"
const Command.label := fn(command: *Command) -> String {
    return command.name;
};
"#;

#[test]
fn r064_a_tag_attaches_label_for_traces_and_crashes_without_changing_the_identity() {
    let labelled = format!("{COMMAND_TAG}{COMMAND_LABEL}{TAGGED_COMMANDS}{COMMAND_RUN}");
    assert_program_checks(&labelled, "a tag type attaching `label` over two tagged `const _`");
    let relabelled = variant(&labelled, "    return command.name;\n", "    return command.summary;\n");
    assert_program_checks(&relabelled, "a `label` reading another field");
    assert_eq!(lowered_symbols(&relabelled), lowered_symbols(&labelled), "a changed label renames nothing");
}

#[test]
fn r210_const_underscore_is_the_one_name_bound_twice_in_a_scope() {
    let tagged = format!("{COMMAND_TAG}{TAGGED_COMMANDS}\nconst LIMIT: u32 = 1;\n");
    assert_program_checks(&tagged, "two `const _` in one file scope");
    let twice = format!("{tagged}const LIMIT: u32 = 2;\n");
    let diagnostic = program_one_error_at(&twice, "const LIMIT: u32 = 2;", "a constant bound twice in one scope");
    let lines: Vec<Option<u64>> = diagnostic["spans"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .map(|span| span["line"].as_u64())
        .collect();
    let first = line_holding(&twice, "const LIMIT: u32 = 1;");
    assert!(lines.contains(&Some(first)), "the error names both declarations: {diagnostic}");
}
