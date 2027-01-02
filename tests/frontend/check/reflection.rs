//! What `std/meta` tells about a program: a pointer's address, R-327, the description of a type and values whose type
//! is learned at run time, R-225, R-072, and the declarations that carry a tag, R-175.

use harness::sim::Seed;

use super::super::check::{no_diagnostic, one_error_at, platform_with_std, program_built_run, with_meta};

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
