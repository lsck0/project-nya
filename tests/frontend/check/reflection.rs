//! What `std/meta` tells about a program: a pointer's address, R-327, the description of a type and values whose type
//! is learned at run time, R-225, R-072, and the declarations that carry a tag, R-175.

use std::path::Path;

use harness::sim::Seed;

use super::super::check::{
    SOURCE_PATH, check_error_text, check_run_with, no_diagnostic, one_error_at, platform_with_std, program_built_run,
    with_meta,
};
use super::super::meta::{platform_with_files, run_stdout};
use super::super::session::{executions_added, lsp_session};

/// Fails the check at a constant that calls it with a fact which is false.
const HOLDS: &str = "const holds := fn(fact: b8) -> b8 {
    if fact == false { meta.trap(.unreachable, \"a fact is false\"); }
    return fact;
};
";

/// Builds and runs a program that `declarations` begin and whose `main` traps at the first of `facts` that is false.
fn run_holds(case: &str, declarations: &str, facts: &[String]) {
    let checks: String = facts
        .iter()
        .enumerate()
        .map(|(index, fact)| format!("    if ({fact}) == false {{ meta.trap(.unreachable, \"fact {index}\"); }}\n"))
        .collect();
    let program = with_meta(&format!("{declarations}\npub const main := fn() {{\n{checks}}};\n"));
    let output = program_built_run(case, &program);
    assert_eq!(output.code, Some(0), "{case}: {facts:#?}\n{}", String::from_utf8_lossy(&output.stderr));
}

#[test]
fn an_address_is_the_pointers_bits_at_run_time() {
    let facts = [
        "meta.address(&VALUES[1]) - meta.address(&VALUES[0]) == 4",
        "meta.address(&VALUES[1]) % 4 == 0",
        "meta.address(&WIDE) % 8 == 0",
    ];
    let declarations = "const VALUES: u32[2] = .{ 1, 2 };\nconst WIDE: u64 = 3;";
    run_holds("reflection_address", declarations, &facts.map(str::to_owned));
}

#[test]
fn an_address_is_taken_of_a_pointer_and_never_in_a_constant() {
    let platform = platform_with_std(Seed(0));
    let number = with_meta("const f := fn(count: u32) -> u64 {\n    return meta.address(count);\n};\n");
    let message = one_error_at(&platform, &number, "meta.address(count)");
    assert!(message.contains("pointer"), "{message}");
    assert!(message.contains("u32"), "{message}");
    let constant = with_meta(
        "const VALUE: u32 = 1;\nconst own := fn() -> u64 { return meta.address(&VALUE); };\nconst HELD := own();\n",
    );
    let message = one_error_at(&platform, &constant, "const HELD");
    assert!(message.contains("`address` cannot run at compile time"), "{message}");
    no_diagnostic(
        &platform,
        &with_meta("const f := fn(text: *u8) -> u64 {\n    return meta.address(text);\n};\n"),
        "an address of run time",
    );
}

/// The types described below: marks, tags, a payload, and two structs that point to each other.
const DESCRIBED: &str = "const Bounds := struct { minimum: u32; maximum: u32; };

#Bounds.{ minimum = 1, maximum = 2 }
const Reading := struct {
    #Bounds.{ minimum = 0, maximum = 9 }
    level: u8;
    total: u64;
};

const Shape := union {
    circle: f32;
    square: Reading;
    point;
};

const Color := enum { red; green; };

@opaque pub const Sealed := struct { held: u32; };

const Parent := struct { child: *Child; count: u32; };
const Child := struct { parent: *Parent; other: ?*Child; };

const Stack := struct(T: type, count: u64) { items: T[count]; };

const reading_level := fn(value: meta.Any) -> u8 {
    return if let .some(reading) := meta.cast(Reading, value) { reading.level } else { 255 };
};
";

/// What holds of the descriptions of those types, in a constant and at run time alike.
const DESCRIBED_FACTS: &[&str] = &[
    "meta.type_info(Reading).name == \"main.Reading\"",
    "meta.type_info(Reading).size == 16",
    "meta.type_info(Reading).alignment == 8",
    "meta.type_info(Reading).fields.count == 2",
    "meta.type_info(Reading).fields[1].name == \"total\"",
    "meta.type_info(Reading).fields[1].offset == 8",
    "meta.type_info(Reading).fields[1].type_info.name == \"u64\"",
    "meta.type_info(Reading).tags.count == 1",
    "meta.type_info(Reading).fields[0].tags.count == 1",
    "meta.type_info(Reading).fields[1].tags.count == 0",
    "meta.type_info(Reading).fields[0].tags[0].type_info.name == \"main.Bounds\"",
    "meta.type_info(Reading).variants.count == 0",
    "described_name(meta.type_info(Reading).element) == \"none\"",
    "meta.type_info(Shape).variants.count == 3",
    "meta.type_info(Shape).variants[0].name == \"circle\"",
    "described_name(meta.type_info(Shape).variants[1].type_info) == \"main.Reading\"",
    "described_name(meta.type_info(Shape).variants[2].type_info) == \"none\"",
    "meta.type_info(Sealed).marks.count == 1",
    "meta.type_info(Sealed).marks[0].name == \"opaque\"",
    "meta.type_info(Reading).marks.count == 0",
    "meta.type_info(Color).variants[1].name == \"green\"",
    "meta.type_info(Parent).fields[0].type_info.name == \"*main.Child\"",
    "meta.type_info(Stack(u32, 8)).name == \"main.Stack(u32, 8)\"",
    "meta.type_info(f32x4).size == 16",
    "meta.type_info(u64).fields.count == 0",
    "described_name(meta.type_info(u8[4]).element) == \"u8\"",
    "described_name(meta.type_info(Slice(*u16)).element) == \"u16\"",
    "described_name(meta.type_info(f32x4).element) == \"f32\"",
    "described_name(meta.type_info(*Reading).element) == \"main.Reading\"",
    "maximum_of(meta.type_info(Reading).tags[0]) == 2",
    "maximum_of(meta.type_info(Reading).fields[0].tags[0]) == 9",
    "grandchild(meta.type_info(Parent)) == \"main.Parent\"",
    "reading_level(meta.any(&HELD)) == 3",
    "reading_level(meta.any(&HELD.total)) == 255",
];

const DESCRIBED_READERS: &str = "
const HELD: Reading = .{ level = 3, total = 4 };

const described_name := fn(info: ?*meta.TypeInfo) -> String {
    return if let .some(described) := info { described.name } else { \"none\" };
};

const maximum_of := fn(tag: meta.Any) -> u32 {
    return if let .some(bounds) := meta.cast(Bounds, tag) { bounds.maximum } else { 0 };
};

/// What the first field of what the first field of a type points to points to.
const grandchild := fn(info: *meta.TypeInfo) -> String {
    let .some(child) := info.fields[0].type_info.element else { return \"\"; };
    let .some(parent) := child.fields[0].type_info.element else { return \"\"; };
    return parent.name;
};
";

#[test]
fn a_type_is_described_alike_in_a_constant_and_at_run_time() {
    let declarations = format!("{DESCRIBED}{DESCRIBED_READERS}");
    let constants: String =
        DESCRIBED_FACTS.iter().enumerate().map(|(index, fact)| format!("const FACT_{index} := {fact};\n")).collect();
    let held: Vec<String> = (0..DESCRIBED_FACTS.len()).map(|index| format!("FACT_{index}")).collect();
    let asked: Vec<String> = DESCRIBED_FACTS.iter().map(|&fact| fact.to_owned()).collect();
    run_holds("reflection_constants", &format!("{declarations}{constants}"), &held);
    run_holds("reflection_run_time", &declarations, &asked);
}

#[test]
fn a_type_is_described_for_pointers_of_four_bytes() {
    let held = [
        "meta.type_info(Parent).size == 8",
        "meta.type_info(Parent).fields[1].offset == 4",
        "meta.type_info(Slice(*u16)).size == 8",
        "meta.type_info(Reading).size == 16",
        "grandchild(meta.type_info(Parent)) == \"main.Parent\"",
        "maximum_of(meta.type_info(Reading).fields[0].tags[0]) == 9",
        "meta.tagged(Bounds).count == 1",
        "meta.tagged(Bounds)[0].tag.maximum == 2",
    ];
    let facts: String =
        held.iter().enumerate().map(|(index, fact)| format!("const FACT_{index} := holds({fact});\n")).collect();
    let source = with_meta(&format!("{DESCRIBED}{DESCRIBED_READERS}{HOLDS}{facts}"));
    let (_, code, diagnostics) =
        check_run_with(&platform_with_std(Seed(0)), source.as_bytes(), &["-target", "riscv32-none"]);
    assert_eq!((code, diagnostics.len()), (0, 0), "{diagnostics:?}");
}

/// What a tag holds refers to the description of the very type it stands before.
#[test]
fn a_tag_describes_the_type_it_stands_before() {
    let declarations = "const Described := struct { info: *meta.TypeInfo; order: u32; };

#Described.{ info = meta.type_info(Own), order = 3 }
const Own := struct { held: u32; };

const OWN := meta.type_info(Own);

const described_of := fn(info: *meta.TypeInfo) -> ?*Described {
    return meta.cast(Described, info.tags[0]);
};

const name_within := fn(info: *meta.TypeInfo) -> String {
    return if let .some(described) := described_of(info) { described.info.name } else { \"none\" };
};

const NAME := name_within(OWN);";
    let facts = ["NAME == \"main.Own\"", "name_within(meta.type_info(Own)) == \"main.Own\"", "OWN.tags.count == 1"];
    run_holds("reflection_own_tag", declarations, &facts.map(str::to_owned));
}

#[test]
fn a_value_of_any_type_is_built_by_any_alone() {
    let platform = platform_with_std(Seed(0));
    let built = "const VALUE: u32 = 1;\nconst f := fn() -> meta.Any {\n    return .{ pointer = meta.any(&VALUE).pointer, \
                 type_info = meta.type_info(u64) };\n};\n";
    let message = one_error_at(&platform, &with_meta(built), ".{ pointer");
    assert!(message.contains("meta.any"), "{message}");
    let written = "const f := fn(value: *mut meta.Any) {\n    value.type_info = meta.type_info(u64);\n};\n";
    let message = one_error_at(&platform, &with_meta(written), "value.type_info");
    assert!(message.contains("read and never written"), "{message}");
    no_diagnostic(
        &platform,
        &with_meta("const f := fn(value: meta.Any) -> u64 {\n    return value.type_info.size;\n};\n"),
        "the type of a value read",
    );
}

#[test]
fn a_type_without_a_size_has_no_description() {
    let platform = platform_with_std(Seed(0));
    let circled = with_meta(
        "const Circle := struct { next: Circle; };\nconst f := fn() -> *meta.TypeInfo {\n    \
         return meta.type_info(Circle);\n};\n",
    );
    one_error_at(&platform, &circled, "Circle");
}

/// Three commands out of their order, one in two kinds of tag, and functions without the tag.
const COMMANDS: &str = "const Command := struct { name: String; order: u32 = 0; };
const Hidden := struct {};
const Unused := struct {};

#Command.{ name = \"stop\", order = 3 }
pub const stop := fn() {};
#Hidden
#Command.{ name = \"help\" }
pub const help := fn(count: u32) -> u32 { return count; };
pub const plain := fn() {};
#Command.{ name = \"limit\", order = 7 }
pub const LIMIT: u32 = 4;

const COMMANDS := meta.tagged(Command);
";

#[test]
fn tagged_lists_each_declaration_with_the_tag_by_symbol() {
    let facts = [
        "COMMANDS.count == 3",
        "COMMANDS[0].tag.name == \"limit\"",
        "COMMANDS[0].tag.order == 7",
        "COMMANDS[1].tag.name == \"help\"",
        "COMMANDS[2].tag.order == 3",
        "meta.tagged(Hidden).count == 1",
        "meta.tagged(Unused).count == 0",
    ];
    run_holds("reflection_tagged", COMMANDS, &facts.map(str::to_owned));
    let constants: String =
        facts.iter().enumerate().map(|(index, fact)| format!("const FACT_{index}: b8 = {fact};\n")).collect();
    let held: Vec<String> = (0..facts.len()).map(|index| format!("FACT_{index}")).collect();
    run_holds("reflection_tagged_constants", &format!("{COMMANDS}{constants}"), &held);
}

#[test]
fn no_type_depends_on_the_tagged_declarations() {
    let platform = platform_with_std(Seed(0));
    let counted = format!("{COMMANDS}const COUNT := COMMANDS.count;\nconst DOUBLED := COUNT * 2;\n");
    for (written, marker) in [
        ("const Table := struct {\n    slots: u8[DOUBLED];\n};\n", "slots: u8"),
        ("const f := fn(slots: u8[COUNT]) {\n};\n", "const f"),
        ("const Table := struct {\n    slots: u8[COUNT + 1];\n};\n", "slots: u8"),
    ] {
        let message = one_error_at(&platform, &with_meta(&format!("{counted}{written}")), marker);
        assert!(message.contains("meta.tagged"), "{message}");
    }
    let used = "const f := fn() -> u64 {\n    return if COUNT > 2 { DOUBLED } else { 0 };\n};\n";
    no_diagnostic(&platform, &with_meta(&format!("{counted}{used}")), "the count in a body");
}

#[test]
fn a_tag_is_a_struct_where_its_declarations_are_listed() {
    let message = one_error_at(
        &platform_with_std(Seed(0)),
        &with_meta("const f := fn() -> u64 {\n    return meta.tagged(u32).count;\n};\n"),
        "meta.tagged(u32)",
    );
    assert!(message.contains("a tag is a struct value"), "{message}");
}

const TAGS: &str = "scope tags;

pub const Command := struct { name: String; };
";
const LISTED_MAIN: &str = "scope main;

const io := scope \"std/io\";
const meta := scope \"std/meta\";
const tags := scope \"tags\";
const commands := scope \"commands\";

const COMMANDS := meta.tagged(tags.Command);

#tags.Command.{ name = \"start\" } const start := fn() {};

const main := fn() {
    for command in COMMANDS {
        io.println(command.tag.name);
    }
};
";
const COMMANDS_FILE: &str = "scope commands;

const tags := scope \"tags\";

#tags.Command.{ name = \"stop\" } const stop := fn() {};
#tags.Command.{ name = \"help\" } const help := fn() {};
";

#[test]
fn tagged_lists_the_declarations_of_every_file() {
    let files = [("tags.nl", TAGS), ("commands.nl", COMMANDS_FILE)];
    let listed = run_stdout("reflection_tagged_files", LISTED_MAIN, &files);
    assert_eq!(
        listed,
        (0, "help\nstop\nstart\n".to_owned()),
        "sorted by `commands.help`, `commands.stop`, `main.start`"
    );
}

#[test]
fn a_tag_added_to_a_program_runs_no_signature_but_its_own() {
    let files = [("/project/tags.nl", TAGS), ("/project/commands.nl", COMMANDS_FILE)];
    let platform = platform_with_files(&[&[(SOURCE_PATH, LISTED_MAIN)], files.as_slice()].concat());
    let edited = |added: &str| {
        let session = lsp_session(&platform, LISTED_MAIN, &[format!("{LISTED_MAIN}{added}")], &[]);
        assert_eq!(session.published.get(&2), Some(&Vec::new()), "the edited program checks clean");
        session.events
    };
    let untagged = edited("\nconst pause := fn() {};\n");
    let tagged = edited("\n#tags.Command.{ name = \"pause\" } const pause := fn() {};\n");
    let added = executions_added(&untagged, &tagged, &["declaration_signature"]);
    assert_eq!(added["declaration_signature"], 1, "the tag is a declaration, and nothing that stood before runs again");
}

/// The constants of a program see the tags as the last edit left them.
#[test]
fn an_edit_of_a_tag_gives_the_set_anew() {
    let program = |tags: [&str; 2]| {
        let [first, second] = tags;
        with_meta(&format!(
            "const Command := struct {{ order: u32; }};\nconst COMMANDS := meta.tagged(Command);\n\
             const first_order := fn() -> u32 {{\n    return if COMMANDS.count > 0 {{ COMMANDS[0].tag.order }} else {{ 0 }};\n}};\n\
             {first}\nconst alpha := fn() {{}};\n{second}\nconst beta := fn() {{}};\n{HOLDS}\
             const FACT := holds(COMMANDS.count == 2 and first_order() == 2);\n"
        ))
    };
    let (held, other) = (["#Command.{ order = 2 }", "#Command.{ order = 5 }"], "#Command.{ order = 1 }");
    let whole = program(held);
    let platform = platform_with_std(Seed(0));
    platform.files.write(Path::new(SOURCE_PATH), whole.as_bytes()).expect("the simulated file system writes");
    for (case, edited) in [("changed", program([other, held[1]])), ("removed", program([held[0], ""]))] {
        let session = lsp_session(&platform, &whole, &[edited.clone(), whole.clone()], &[]);
        let errors = |version: u64| session.published.get(&version).map(Vec::len);
        assert_eq!([errors(1), errors(2), errors(3)], [Some(0), Some(1), Some(0)], "{case}: {:?}", session.published);
    }
}

/// What the lowering alone refuses has no form that a check stops at, so each function and constant that the program
/// reaches is asked for the code of a shader entry, and a set is a constant over its type.
#[test]
fn a_program_with_a_set_names_the_trap_that_waits_for_its_phase() {
    let source = with_meta(
        "const Point := struct { x: u32; };

const listed := fn() -> u64 {
    return meta.tagged(Point).count + meta.type_info(Point).size;
};

const stop := fn() -> noreturn {
    meta.trap(.assert, \"stopped\");
};
",
    );
    let (code, errors) = check_error_text(&platform_with_std(Seed(0)), source.as_bytes());
    assert_eq!((code, errors.as_str()), (2, "nya check: not supported yet: P7\n"));
}

#[test]
fn a_member_of_a_declaration_or_a_diagnostic_waits_for_its_phase() {
    let platform = platform_with_std(Seed(0));
    let first = "meta.tagged(Command)[0]";
    for body in [
        format!("{first}.target();"),
        "let found := meta.declaration(stop);".to_owned(),
        "let listed := meta.tagged_in(meta, Command);".to_owned(),
        format!("let span := {first}.target.span;"),
        format!("let blank := meta.Diagnostic.error({first}.target, \"no name\");"),
    ] {
        let program = with_meta(&format!("{COMMANDS}const used := fn() {{\n    {body}\n}};\n"));
        let (code, errors) = check_error_text(&platform, program.as_bytes());
        assert_eq!((code, errors.as_str()), (2, "nya check: not supported yet: P5\n"), "{body}");
    }
    let check = "const Command.check := fn(command: *Command, target: meta.Declaration) -> Slice(*meta.Diagnostic) {
    return .{};
};
";
    let (code, errors) = check_error_text(&platform, with_meta(&format!("{COMMANDS}{check}")).as_bytes());
    assert_eq!((code, errors.as_str()), (2, "nya check: not supported yet: P5\n"), "a tag with a `check`");
}
