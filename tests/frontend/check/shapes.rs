//! Shapes, R-223: what a type needs to meet one, by its fields, functions, operators and constants, a shape that
//! includes others, and the error that names the first part missing.

use std::path::Path;
use std::sync::Arc;

use harness::sim::{Platform, Seed, SimulatedConsole};

use super::super::check::{
    SHAPE_PROBES, SHAPE_VERDICT, SOURCE_PATH, check_run, codes_and_lines, platform_with_std, shape_check,
    shape_check_files, shape_line, shape_run, shape_run_files,
};
use super::generics::assert_prints_ok;

const SHAPES: &str = "scope main;

const Weighted := struct {};
const Weighted.weight: fn(item: *Self) -> u32;

const Named := struct {
    name: String;
};

const Starting := struct {};
const Starting.start: Self;

const Summable := struct {} requires Self: Starting;
const Summable.(_ + _): fn(left: Self, right: Self) -> Self;

const Labelled := struct {} requires Self: Named and Self: Weighted;

const Rock := struct {
    mass: u32;
};
const Rock.weight := fn(item: *Rock) -> u32 {
    return item.mass;
};
const Rock.start: Rock = .{ mass = 1 };

const Feather := struct {
    name: String;
    length: u32;
};

const Statue := struct {
    height: u32;
    name: String;
};
const Statue.weight := fn(statue: *Statue) -> u32 {
    return statue.height * 3;
};

const heaviest := fn(item: *$T) -> u32 requires T: Weighted {
    return item.weight();
};
const label := fn(item: *$T) -> String requires T: Named {
    return item.name;
};
const describe := fn(item: *$T) -> u32 requires T: Named + Weighted {
    return item.weight();
};
const engrave := fn(item: *$T) -> u32 requires T: Labelled {
    return item.weight();
};
const started := fn(given: $T) -> T requires T: Starting {
    let from: T = T.start;
    return from;
};
const total := fn(first: $T, second: T) -> T requires T: Summable {
    return first + second;
};

";

/// The exit code, and each error's line within `body`, counted from 1, and message.
fn body_check(body: &str) -> (u8, Vec<(u64, String)>) {
    let source = format!("{SHAPES}const main := fn() {{\n{body}}};\n");
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    let lines = codes_and_lines(&diagnostics).into_iter().map(|(_, line)| line);
    let line_before = SHAPES.lines().count() as u64 + 1;
    (code, lines.map(|line| line.saturating_sub(line_before)).zip(messages(&diagnostics)).collect())
}

fn messages(diagnostics: &[serde_json::Value]) -> Vec<String> {
    let message = |diagnostic: &serde_json::Value| diagnostic["message"].as_str().unwrap_or_default().to_owned();
    diagnostics.iter().map(message).collect()
}

/// The messages of a source.
fn checked(platform: &Platform, source: &str) -> Vec<String> {
    let (_, code, diagnostics) = check_run(platform, source.as_bytes());
    assert_ne!(code, 2, "a form no phase supports yet: {source}");
    messages(&diagnostics)
}

/// The messages of a scope checked alone.
fn scope_check(declarations: &str) -> Vec<String> {
    let source = format!("scope main;\n\n{declarations}");
    checked(&platform_with_std(Seed(0)), &source)
}

#[test]
fn a_type_meets_a_shape_by_its_fields_functions_and_constants() {
    let (code, found) = body_check(
        "    let rock: Rock = .{ mass = 4 };
    let feather: Feather = .{ name = \"down\", length = 2 };
    let statue: Statue = .{ height = 5, name = \"rider\" };
    let mass := heaviest(&rock);
    let named := label(&feather);
    let described := describe(&statue);
    let engraved := engrave(&statue);
    let first := started(rock);
",
    );
    assert_eq!((code, found.len()), (0, 0), "{found:?}");
}

#[test]
fn a_missing_part_is_named_with_the_shape_that_asks_for_it() {
    let missing = [
        ("heaviest(&feather)", "`Feather` does not meet `Weighted`: missing `weight`"),
        ("label(&rock)", "`Rock` does not meet `Named`: missing `name`"),
        ("describe(&rock)", "requires `T: Named + Weighted`; `Rock` does not meet `Named`: missing `name`"),
        ("describe(&feather)", "requires `T: Named + Weighted`; `Feather` does not meet `Weighted`: missing `weight`"),
        ("engrave(&feather)", "requires `T: Labelled`; `Feather` does not meet `Weighted`: missing `weight`"),
        ("started(feather)", "`Feather` does not meet `Starting`: missing `start`"),
        ("total(rock, rock)", "requires `T: Summable`; `Rock` does not meet `Summable`: missing `(_+_)`"),
        ("total(feather, feather)", "`Feather` does not meet `Summable`: missing `(_+_)`"),
    ];
    for (call, wanted) in missing {
        let body = format!(
            "    let rock: Rock = .{{ mass = 4 }};
    let feather: Feather = .{{ name = \"down\", length = 2 }};
    let given := {call};
"
        );
        let (code, found) = body_check(&body);
        assert_eq!((code, found.len()), (1, 1), "{call}: {found:?}");
        let (line, message) = &found[0];
        assert_eq!(*line, 3, "{call}: {found:?}");
        assert!(message.contains(wanted), "{call}: {message}");
    }
}

#[test]
fn a_clause_that_names_no_shape_is_one_error_at_the_name() {
    let refused = [
        ("const f := fn(value: $T) -> T requires T: Missing { return value; };\n", "no shape named `Missing`"),
        ("const f := fn(value: $T) -> T requires T: u32 { return value; };\n", "`u32` is no shape"),
        (
            "const Choice := union { one: u32; };\n\
             const f := fn(value: $T) -> T requires T: Choice { return value; };\n",
            "`Choice` is no shape",
        ),
        ("const Shape := struct {} requires Self: Missing;\n", "no shape named `Missing`"),
    ];
    for (declarations, wanted) in refused {
        let found = scope_check(declarations);
        assert_eq!(found.len(), 1, "{declarations}: {found:?}");
        assert!(found[0].contains(wanted), "{declarations}: {found:?}");
    }
}

#[test]
fn shapes_that_include_each_other_ask_for_both_parts() {
    let shapes = "const Left := struct {} requires Self: Right;
const Left.left: Self;
const Right := struct {} requires Self: Left;
const Right.right: Self;
const Both := struct {};
const Both.left: Both = .{};
const Both.right: Both = .{};
const Half := struct {};
const Half.left: Half = .{};
const taken := fn(value: $T) requires T: Left {};
";
    let both =
        scope_check(&format!("{shapes}const main := fn() {{\n    let value: Both = .{{}};\n    taken(value);\n}};\n"));
    assert!(both.is_empty(), "{both:?}");
    let half =
        scope_check(&format!("{shapes}const main := fn() {{\n    let value: Half = .{{}};\n    taken(value);\n}};\n"));
    assert_eq!(half.len(), 1, "{half:?}");
    assert!(half[0].contains("`Half` does not meet `Right`: missing `right`"), "{half:?}");
}

const CONTAINERS: &str = "const Container := struct {};
const Container.Item: type;
const Container.first: fn(container: *Self) -> Self.Item;

const Scaled := struct {};
const Scaled.scale: Self;
const Meter := struct { count: u32; };
const Meter.scale: Meter = .{ count = 1 };

const first_of := fn(container: *$T) -> T.Item requires T: Container {
    let first: T.Item = container.first();
    return first;
};
const scale_of := fn(container: *$T) -> T.Item requires T: Container and T.Item: Scaled {
    return T.Item.scale;
};
const is_filled := fn(container: *$T, item: T.Item) -> b8 {
    return true;
};
const may_fill := fn(container: *$T, item: ?T.Item) -> b8 {
    return true;
};

const Countdown := struct { start: u32; };
const Countdown.Item := u32;
const Countdown.first := fn(countdown: *Countdown) -> u32 { return countdown.start; };

const Ruler := struct { start: u32; };
const Ruler.Item := Meter;
const Ruler.first := fn(ruler: *Ruler) -> Meter { return .{ count = ruler.start }; };

const Bare := struct { start: u32; };
const Bare.first := fn(bare: *Bare) -> u32 { return bare.start; };

const Wrong := struct { start: u32; };
const Wrong.Item := b8;
const Wrong.first := fn(wrong: *Wrong) -> u32 { return wrong.start; };

";

#[test]
fn a_type_attached_to_a_member_is_read_through_its_parameter() {
    let found = scope_check(&format!(
        "{CONTAINERS}const work := fn(countdown: *Countdown, ruler: *Ruler) {{
    let start: u32 = first_of(countdown);
    let first: Meter = first_of(ruler);
    let scale: Meter = scale_of(ruler);
    let filled := is_filled(countdown, start);
}};
"
    ));
    assert!(found.is_empty(), "{found:?}");
}

/// An argument for `T.Item` converts as one for any other type does, R-120.
#[test]
fn an_argument_for_an_attached_type_takes_its_implicit_variant() {
    let holder = "const Holder := struct { count: u8; };
const Counted := union { @implicit some: u8; none; };
const Holder.Item := Counted;
const put := fn(holder: $T, item: T.Item) {};
";
    for (written, count) in [("u8", 0), ("u64", 1)] {
        let found = scope_check(&format!(
            "{holder}const work := fn(item: {written}) {{
    put(Holder.{{ count = 1 }}, item);
}};
"
        ));
        assert_eq!(found.len(), count, "{written}: {found:?}");
    }
}

/// `*T` is no union whatever `T` is, while a bare `T` waits for its instance.
#[test]
fn a_kind_is_asked_of_what_no_instance_changes() {
    let takes = "const meta := scope \"std/meta\";
const Takes := struct(T: type) { count: u8; } requires meta.kind(T) is .union;
";
    for (written, count) in [("T", 0), ("?T", 0), ("*T", 1)] {
        let found = scope_check(&format!("{takes}const Holds := struct(T: type) {{ held: Takes({written}); }};\n"));
        assert_eq!(found.len(), count, "{written}: {found:?}");
    }
}

#[test]
fn a_type_a_member_does_not_attach_is_one_error() {
    let refused = [
        ("first_of(bare)", "`Bare` does not meet `Container`: missing `Item`"),
        ("first_of(wrong)", "`Wrong` does not meet `Container`: missing `first`"),
        ("scale_of(countdown)", "requires `T.Item: Scaled`; `u32` does not meet `Scaled`: missing `scale`"),
        ("is_filled(bare, 1)", "`is_filled` needs a type `Item` that `Bare` does not attach"),
        ("may_fill(bare, true)", "`may_fill` needs a type `Item` that `Bare` does not attach"),
    ];
    for (call, wanted) in refused {
        let found = scope_check(&format!(
            "{CONTAINERS}const work := fn(bare: *Bare, wrong: *Wrong, countdown: *Countdown) {{
    let given := {call};
}};
"
        ));
        assert_eq!(found.len(), 1, "{call}: {found:?}");
        assert!(found[0].contains(wanted), "{call}: {found:?}");
    }
}

/// A constant asks whatever its type, R-223: `bits` mentions no `Self`.
#[test]
fn a_constant_without_a_value_is_asked_for_whatever_its_type() {
    let shapes = "const Wide := struct {};
const Wide.bits: u32;
const Lane := struct {};
const Lane.bits: u32 = 32;
const Named := struct {};
const Named.bits: String = \"32\";
const Bare := struct {};
const bits_of := fn(value: $T) -> u32 requires T: Wide { return T.bits; };
";
    let call = |name: &str| {
        scope_check(&format!(
            "{shapes}const main := fn() {{\n    let value: {name} = .{{}};\n    let bits := bits_of(value);\n}};\n"
        ))
    };
    assert_eq!(call("Lane"), Vec::<String>::new());
    for name in ["Named", "Bare"] {
        let found = call(name);
        assert_eq!(found.len(), 1, "{name}: {found:?}");
        assert!(found[0].contains(&format!("`{name}` does not meet `Wide`: missing `bits`")), "{name}: {found:?}");
    }
}

/// A forgotten value makes a shape of an ordinary struct, so the error at its value names what lacks one.
#[test]
fn a_value_of_a_shape_is_an_error_that_names_the_declaration_without_its_value() {
    let shapes = [
        ("const Crate.ceiling: u32;", "const Crate.ceiling"),
        ("const Crate.origin: Self;", "const Crate.origin"),
        ("const Crate.weight: fn(crate: *Self) -> u32;", "const Crate.weight"),
    ];
    for (declaration, wanted) in shapes {
        let source = format!(
            "scope main;\n\nconst Crate := struct {{ mass: u32; }};\n{declaration}\n\
             const main := fn() {{\n    let crate: Crate = .{{ mass = 1 }};\n}};\n"
        );
        let diagnostics = check_run(&platform_with_std(Seed(0)), source.as_bytes()).2;
        assert_eq!(messages(&diagnostics), ["`Crate` is a shape, which has no values"], "{declaration}");
        assert_eq!(codes_and_lines(&diagnostics)[0].1, 6, "{declaration}: {diagnostics:?}");
        let spans = diagnostics[0]["spans"].as_array().cloned().unwrap_or_default();
        let named = spans.iter().any(|span| span["line"] == 4 && span["primary"] == false);
        assert!(named, "`{wanted}` is marked: {diagnostics:?}");
    }
}

#[test]
fn a_constant_without_a_value_on_no_struct_is_an_error_at_its_name() {
    let found = scope_check("const Choice := union { one: u32; };\nconst Choice.ceiling: u32;\n");
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].contains("only a struct holds"), "{found:?}");
}

#[test]
fn a_shape_is_not_met_by_a_function_that_asks_for_that_shape() {
    let found = scope_check(
        "const Sized := struct {};
const Sized.measure: fn(value: Self) -> u32;
const Rod := struct {};
const Rod.measure := fn(value: $T) -> u32 requires T: Sized { return 1; };
const taken := fn(value: $T) requires T: Sized {};
const main := fn() {
    let rod: Rod = .{};
    taken(rod);
};
",
    );
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].contains("`Rod` does not meet `Sized`: missing `measure`"), "{found:?}");
}

#[test]
fn a_type_missing_inside_a_path_of_attached_types_is_one_error() {
    let found = scope_check(
        "const Bare := struct {};
const Scaled := struct {};
const Scaled.scale: Self;
const f := fn(value: $T) requires T.Item.Sub: Scaled {};
const main := fn() {
    let bare: Bare = .{};
    f(bare);
};
",
    );
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].contains("`f` needs a type `Item` that `Bare` does not attach"), "{found:?}");
}

/// A member takes at least what the requirement gives and gives at least what it asks, R-223.
#[test]
fn a_member_meets_a_requirement_contravariantly_in_its_parameters() {
    // The requirement's parameter and result, the member's, and whether it meets.
    let pairs = [
        ("item: *Self", "u32", "item: Rock", "u32", true),
        ("item: *Self", "u32", "item: *Rock", "u32", true),
        ("item: *Self", "u32", "item: *mut Rock", "u32", false),
        ("item: *mut Self", "u32", "item: Rock", "u32", true),
        ("item: *mut Self", "u32", "item: *Rock", "u32", true),
        ("item: *mut Self", "u32", "item: *mut Rock", "u32", true),
        ("item: Self", "u32", "item: *Rock", "u32", false),
        ("item: *Self", "u32", "item: *Rock", "u64", false),
        ("item: *mut Self", "*Self", "item: *mut Rock", "*mut Rock", true),
        ("item: *mut Self", "*mut Self", "item: *mut Rock", "*Rock", false),
        ("item: *Self", "u32", "item: *$T", "u32", true),
    ];
    for (asked, asked_result, taken, given, meets) in pairs {
        let value = if given.starts_with('*') { "item" } else { "1" };
        let found = scope_check(&format!(
            "const Weighted := struct {{}};
const Weighted.weight: fn({asked}) -> {asked_result};
const Rock := struct {{ mass: u32; }};
const Rock.weight := fn({taken}) -> {given} {{ return {value}; }};
const taken := fn(value: $T) requires T: Weighted {{}};
const main := fn() {{
    let rock: Rock = .{{ mass = 1 }};
    taken(rock);
}};
"
        ));
        let case = format!("fn({taken}) -> {given} for fn({asked}) -> {asked_result}");
        assert_eq!(found.len(), usize::from(!meets), "{case}: {found:?}");
        assert!(meets || found[0].contains("missing `weight`"), "{case}: {found:?}");
    }
}

/// `std` attaches `u32.(_ + _)` over two values, which takes what two pointers give.
#[test]
fn an_operator_meets_a_requirement_contravariantly_in_its_operands() {
    let found = scope_check(
        "const Summable := struct {};
const Summable.(_ + _): fn(left: *Self, right: *Self) -> Self;
const taken := fn(value: $T) requires T: Summable {};
const main := fn() {
    let count: u32 = 1;
    taken(count);
};
",
    );
    assert!(found.is_empty(), "{found:?}");
}

const SHAPES_PATH: &str = "/project/shapes.nl";

/// An attachment counts from the scope of the type or of the shape alone, R-222: `main` declares neither.
#[test]
fn a_foreign_attachment_never_makes_a_type_meet_a_shape() {
    let shapes = "scope shapes;

pub const Weighted := struct {};
pub const Weighted.weight: fn(item: *Self) -> u32;
pub const b8.weight := fn(item: *b8) -> u32 { return 1; };
pub const heaviest := fn(item: *$T) -> u32 requires T: Weighted { return item.weight(); };
";
    let check = |body: &str| {
        let platform = platform_with_std(Seed(0));
        platform.files.write(Path::new(SHAPES_PATH), shapes.as_bytes()).expect("the simulated file system writes");
        let source = format!(
            "scope main;

const shapes := scope \"shapes\";
pub const u32.weight := fn(item: *u32) -> u32 {{ return *item; }};
const main := fn() {{
{body}
}};
"
        );
        checked(&platform, &source)
    };
    assert_eq!(check("    let good: b8 = true;\n    let most := shapes.heaviest(&good);"), Vec::<String>::new());
    let served = check("    let count: u32 = 3;\n    let most := count.weight();");
    assert!(served.is_empty(), "{served:?}");
    let found = check("    let count: u32 = 3;\n    let most := shapes.heaviest(&count);");
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].contains("`u32` does not meet `Weighted`: missing `weight`"), "{found:?}");
}

#[test]
fn a_shape_has_no_zero_and_no_default() {
    let values = [
        ("Crate = meta.zero(Crate)", "`Crate` is a shape, which has no values"),
        ("Crate = meta.default(Crate)", "`Crate` is a shape, which has no values"),
        ("Loaded = meta.zero(Loaded)", "`Crate` in it is a shape, which has no values"),
        ("Loaded = meta.default(Loaded)", "`Crate` in it is a shape, which has no values"),
        ("Boxed(u32) = meta.zero(Boxed(u32))", "`Boxed` is a shape, which has no values"),
        ("Filled = meta.zero(Filled)", "`Boxed(u32)` in it is a shape, which has no values"),
        ("Filled = meta.default(Filled)", "`Boxed(u32)` in it is a shape, which has no values"),
    ];
    for (value, wanted) in values {
        let found = scope_check(&format!(
            "const meta := scope \"std/meta\";
const Crate := struct {{ mass: u32; }};
const Crate.ceiling: u32;
const Loaded := struct {{ crate: Crate; }};
const Boxed := struct(T: type) {{ mass: T; }};
const Boxed.ceiling: u32;
const Filled := struct {{ boxed: Boxed(u32); }};
const main := fn() {{
    let held: {value};
}};
"
        ));
        assert_eq!(found.len(), 1, "{value}: {found:?}");
        assert!(found[0].contains(wanted), "{value}: {found:?}");
    }
}

/// A function belongs to the type its declaration means, not to every type of that name.
#[test]
fn a_function_of_another_type_of_the_same_name_meets_nothing() {
    let shapes = "scope shapes;

pub const Weighted := struct {};
pub const Weighted.weight: fn(item: *Self) -> u32;
pub const Rock := struct {};
pub const Rock.weight := fn(item: *$T) -> u32 { return 1; };
pub const heaviest := fn(item: *$T) -> u32 requires T: Weighted { return item.weight(); };
";
    let platform = platform_with_std(Seed(0));
    platform.files.write(Path::new(SHAPES_PATH), shapes.as_bytes()).expect("the simulated file system writes");
    let found = checked(
        &platform,
        "scope main;

const shapes := scope \"shapes\";
const Rock := struct { mass: u32; };
const main := fn() {
    let rock: Rock = .{ mass = 1 };
    let most := shapes.heaviest(&rock);
};
",
    );
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].contains("`Rock` does not meet `Weighted`: missing `weight`"), "{found:?}");
}

/// An attachment that is not `pub` makes its type meet a shape where it is seen, R-222: in a clause of its own scope or
/// for a call that stands there.
#[test]
fn a_private_attachment_meets_a_shape_where_it_is_seen() {
    let kinds = [
        ("Weighted.weight: fn(item: *Self) -> u32", "Badge.weight := fn(item: *Badge) -> u32 { return 1; }", "weight"),
        ("Weighted.ceiling: u32", "Badge.ceiling: u32 = 1", "ceiling"),
        ("Weighted.Item: type", "Badge.Item := u32", "Item"),
    ];
    for (asked, given, name) in kinds {
        let shapes = format!(
            "scope shapes;

pub const Weighted := struct {{}};
pub const {asked};
pub const taken := fn(item: *$T) requires T: Weighted {{}};
"
        );
        let check = |public: &str, call: &str| {
            let library = format!(
                "scope library;

const shapes := scope \"shapes\";
pub const Badge := struct {{ number: u32; }};
{public}const {given};
pub const own_call := fn(badge: *Badge) {{ shapes.taken(badge); }};
pub const own_clause := fn(item: *$T) requires T: shapes.Weighted {{}};
"
            );
            let source = format!(
                "scope main;

const shapes := scope \"shapes\";
const library := scope \"library\";
const main := fn() {{
    let badge: library.Badge = .{{ number = 1 }};
    {call}(&badge);
}};
"
            );
            let platform = platform_with_std(Seed(0));
            for (path, text) in [(SHAPES_PATH, &shapes), ("/project/library.nl", &library)] {
                platform.files.write(Path::new(path), text.as_bytes()).expect("the simulated file system writes");
            }
            checked(&platform, &source)
        };
        assert_eq!(check("", "library.own_call"), Vec::<String>::new(), "{given}");
        assert_eq!(check("", "library.own_clause"), Vec::<String>::new(), "{given}");
        assert_eq!(check("pub ", "shapes.taken"), Vec::<String>::new(), "{given}");
        let found = check("", "shapes.taken");
        assert_eq!(found.len(), 1, "{given}: {found:?}");
        assert!(found[0].contains(&format!("missing `{name}`")), "{given}: {found:?}");
    }
}

/// `T.ceiling` and `T.Item` find an attachment that is not `pub` where it is seen alone, R-222: `library`
/// declares both.
#[test]
fn a_private_attachment_is_read_through_a_parameter_where_it_is_seen() {
    let check = |public: &str, declaration: &str, call: &str| {
        let library = format!(
            "scope library;

pub const Badge := struct {{ number: u32; }};
{public}const Badge.ceiling: u32 = 1;
{public}const Badge.Item := u32;
pub const own_clause := fn(value: $T) requires T.ceiling > 0 {{}};
pub const own_signature := fn(value: $T, item: T.Item) {{}};
pub const own_body := fn(value: $T) -> u32 {{
    let item: T.Item = T.ceiling;
    return item;
}};
"
        );
        let source = format!(
            "scope main;

const library := scope \"library\";
{declaration}
const main := fn() {{
    let badge: library.Badge = .{{ number = 1 }};
    {call};
}};
"
        );
        let platform = platform_with_std(Seed(0));
        let path = Path::new("/project/library.nl");
        platform.files.write(path, library.as_bytes()).expect("the simulated file system writes");
        checked(&platform, &source)
    };
    for call in ["library.own_clause(badge)", "library.own_signature(badge, 1)", "let read := library.own_body(badge)"]
    {
        assert_eq!(check("", "", call), Vec::<String>::new(), "{call}");
    }
    let foreign = [
        ("const taken := fn(value: $T) requires T.ceiling > 0 {};", "taken(badge)", "ceiling"),
        ("const taken := fn(value: $T) -> u32 { return T.ceiling; };", "let read := taken(badge)", "ceiling"),
        ("const taken := fn(value: $T) { let item: T.Item = 1; };", "taken(badge)", "Item"),
    ];
    for (declaration, call, name) in foreign {
        assert_eq!(check("pub ", declaration, call), Vec::<String>::new(), "{declaration}");
        let found = check("", declaration, call);
        assert_eq!(found.len(), 1, "{declaration}: {found:?}");
        assert!(found[0].contains(&format!("`{name}` is not `pub` in `library`")), "{declaration}: {found:?}");
    }
    let signature = "const taken := fn(value: $T, item: T.Item) {};";
    assert_eq!(check("pub ", signature, "taken(badge, 1)"), Vec::<String>::new());
    let found = check("", signature, "taken(badge, 1)");
    assert_eq!(found.len(), 1, "{found:?}");
    let wanted = "`taken` needs the type `Item` of `Badge`, which is not `pub` in `library`";
    assert!(found[0].contains(wanted), "{found:?}");
}

/// The value of an attached type may be the path of another, through any number of them.
#[test]
fn a_type_attached_by_the_path_of_an_attached_type_is_that_type() {
    let found = scope_check(
        "const Container := struct {};
const Container.Item: type;
const Inner := struct {};
const Inner.Item := u32;
const Middle := struct {};
const Middle.Item := Inner.Item;
const Outer := struct {};
const Outer.Item := Middle.Item;
const taken := fn(value: $T, item: T.Item) -> T.Item requires T: Container { return item; };
const main := fn() {
    let outer: Outer = .{};
    let item: Outer.Item = 3;
    let given: u32 = taken(outer, item);
};
",
    );
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn an_attached_type_that_needs_itself_is_an_error_at_its_cycle_alone() {
    let cycles = ["const Left.Item := Left.Item;", "const Left.Item := Right.Item;\nconst Right.Item := Left.Item;"];
    for cycle in cycles {
        for body in ["", "let item: Left.Item = 1;"] {
            let source = format!(
                "scope main;\n\nconst Left := struct {{}};\nconst Right := struct {{}};\n{cycle}\n\
                 const main := fn() {{\n    {body}\n}};\n"
            );
            let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
            assert_eq!((code, diagnostics.len()), (1, 1), "{cycle} with {body:?}: {diagnostics:?}");
            assert!(messages(&diagnostics)[0].contains("needs"), "{cycle} with {body:?}: {diagnostics:?}");
        }
    }
}

/// Whether a struct is a shape is asked by each body that holds a literal of it, and here the answer needs a constant
/// that such a body computes. The cycle is one error wherever the check enters it, so in every order of the
/// declarations, and ends no run.
#[test]
fn a_shape_whose_requirement_needs_a_body_with_its_literal_is_one_error_in_any_order() {
    let declarations = [
        "const Crate := struct { weight: u64; };",
        "const Crate.sum: fn(counts: u64[COUNT]) -> u64;",
        "const COUNT: u64 = count_of();",
        "const count_of := fn() -> u64 { let crated := Crate.{ weight = 1 }; return 3; };",
        "const other := fn() -> u64 { let crated := Crate.{ weight = 1 }; return crated.weight; };",
    ];
    for order in super::scopes::orders(&declarations) {
        let source = format!("scope main;\n{}\nconst main := fn() {{}};\n", order.join("\n"));
        let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
        let codes: Vec<&str> = diagnostics.iter().filter_map(|found| found["code"].as_str()).collect();
        assert_eq!((code, codes), (1, vec!["N0041"]), "{source}{diagnostics:?}");
    }
}

const MEASURED: &str = "scope main;

const io := scope \"std/io\";

const Measured := struct {};
const Measured.bits: u32;
const Measured.scale: f32;

const Wide := struct {} requires Self: Measured;

const Itemed := struct {};
const Itemed.Item: type;

const Byte := struct { held: u8; };
const Byte.bits := 5;
const Byte.scale := 3;

const Page := struct { held: u8; };
const Page.Item := Byte;

const kind := fn(value: u32) -> u32 { return 32; };
const kind := fn(value: s32) -> u32 { return 1; };
const kind := fn(value: f32) -> u32 { return 33; };
const kind := fn(value: f64) -> u32 { return 2; };

";

/// A constant that a clause asks of `T` has the type its shape states wherever the body reads it, R-223, so a literal
/// without a type is no `s32` there.
#[test]
fn a_constant_of_a_shape_is_read_at_the_type_the_shape_states() {
    let functions = [
        (
            "local",
            "const f := fn(x: *$T) -> u32 requires T: Measured { let k := T.bits; return kind(k); };",
            "f(&byte) == 32",
        ),
        (
            "operand",
            "const f := fn(x: *$T) -> u32 requires T: Measured { let y: u32 = 3; return y + T.bits; };",
            "f(&byte) == 8",
        ),
        ("chain", "const f := fn(x: *$T) -> u32 requires T: Measured { return kind(T.bits + 1); };", "f(&byte) == 32"),
        (
            "float",
            "const f := fn(x: *$T) -> u32 requires T: Measured { let k := T.scale; return kind(k); };",
            "f(&byte) == 33",
        ),
        (
            "included",
            "const f := fn(x: *$T) -> u32 requires T: Wide { let k := T.bits; return kind(k); };",
            "f(&byte) == 32",
        ),
        (
            "attached",
            "const f := fn(x: *$T) -> u32 requires T: Itemed and T.Item: Measured { \
             let k := T.Item.bits; return kind(k); };",
            "f(&page) == 32",
        ),
    ];
    for (name, function, condition) in functions {
        let source = format!(
            "{MEASURED}{function}\n\nconst main := fn() {{\n    let byte := Byte.{{ held = 1 }};\n    let page := \
             Page.{{ held = 1 }};\n    if {condition} {{\n        io.println(\"ok\");\n    }}\n}};\n"
        );
        assert_prints_ok(&format!("shape_constant_{name}"), &source);
    }
}

const SHAPE_TRACE_PATH: &str = "/project/out/trace.json";
/// The name of the memoized membership query, COMPILER_SPEC, Overload resolution: one span per execution.
const MEMBERSHIP_QUERY: &str = "type_meets";

/// The 1-based lines of every line of `source` holding `needle`, in order.
fn shape_lines(source: &str, needle: &str) -> Vec<u64> {
    let lines = source.lines().enumerate().filter(|(_, line)| line.contains(needle));
    lines.map(|(index, _)| u64::try_from(index + 1).expect("a line number fits")).collect()
}

/// `nya check -format json` over `source` on the simulated platform: the exit code and every event it writes.
fn shape_check_events(source: &str) -> (u8, Vec<serde_json::Value>) {
    let platform = platform_with_std(Seed(0));
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..platform };
    platform.files.write(Path::new(SOURCE_PATH), source.as_bytes()).expect("the simulated file system writes");
    let arguments = ["check", SOURCE_PATH, "-format", "json"].map(str::to_owned);
    let code = cli::run(&arguments, &platform);
    let events = String::from_utf8_lossy(&console.output())
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .collect();
    (code, events)
}

/// `nya check -compiler_trace` over `source` on the simulated platform: the exit code, the diagnostic count and the
/// executions of the membership query the trace holds.
fn shape_membership_queries(source: &str) -> (u8, usize, usize) {
    let platform = platform_with_std(Seed(0));
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..platform };
    platform.files.write(Path::new(SOURCE_PATH), source.as_bytes()).expect("the simulated file system writes");
    let arguments = ["check", SOURCE_PATH, "-format", "json", "-compiler_trace", SHAPE_TRACE_PATH].map(str::to_owned);
    let code = cli::run(&arguments, &platform);
    let diagnostics = String::from_utf8_lossy(&console.output())
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|event| event["event"] == "diagnostic")
        .count();
    let trace = platform.files.read(Path::new(SHAPE_TRACE_PATH)).expect("the trace is written");
    let trace: serde_json::Value = serde_json::from_slice(&trace).expect("the trace is JSON");
    let events = trace["traceEvents"].as_array().expect("the trace holds traceEvents");
    let queries = events.iter().filter(|event| event["name"] == MEMBERSHIP_QUERY && event["ph"] == "B").count();
    (code, diagnostics, queries)
}

#[test]
fn r223_shape_met_by_fields_and_attachments_never_declared() {
    let shape = r#"scope main;

const Named := struct {
    name: String;
};
const Named.label: fn(item: *Self) -> String;

const label_of := fn(item: *$T) -> String
requires T: Named
{
    let name := item.name;
    return item.label();
};

const Player := struct {
    name: String;
    level: u32;
};
const Player.label := fn(player: *Player) -> String {
    return player.name;
};
"#;
    let met = [
        shape,
        r#"
const main := fn() {
    let player: Player = .{ name = "ada", level = 3 };
    let label := label_of(&player);
};
"#,
    ]
    .concat();
    let (code, lines, diagnostics) = shape_check(&met);
    assert_eq!(
        (code, lines),
        (0, vec![]),
        "a type with the fields and the attachment meets the shape: {diagnostics:?}"
    );
    let missed = [
        shape,
        r#"
const Rock := struct {
    name: String;
};

const Tag := struct {
    name: u32;
};
const Tag.label := fn(tag: *Tag) -> String {
    return "tag";
};

const Loose := struct {
    name: String;
};
const loose_label := fn(item: *Loose) -> String {
    return item.name;
};

const main := fn() {
    let rock: Rock = .{ name = "granite" };
    let tag: Tag = .{ name = 7 };
    let loose: Loose = .{ name = "free" };
    let rock_label := label_of(&rock);
    let tag_label := label_of(&tag);
    let loose_label_text := label_of(&loose);
};
"#,
    ]
    .concat();
    let expected = vec![
        shape_line(&missed, "label_of(&rock)"),
        shape_line(&missed, "label_of(&tag)"),
        shape_line(&missed, "label_of(&loose)"),
    ];
    let (code, lines, diagnostics) = shape_check(&missed);
    assert_eq!(
        (code, lines),
        (1, expected),
        "a missing attachment, a field of another type and a free function each miss the shape at the call: \
         {diagnostics:?}"
    );
}

#[test]
fn r223_member_writing_through_mut_fails_a_reading_requirement() {
    let program = r"scope main;

const Weighted := struct {};
const Weighted.weight: fn(item: *Self) -> u32;

const Resized := struct {};
const Resized.grow: fn(item: *mut Self) -> u32;

const Viewed := struct {};
const Viewed.view: fn(item: *mut Self) -> *Self;

const weight_of := fn(item: *$T) -> u32
requires T: Weighted
{
    return item.weight();
};

const grown := fn(item: *mut $T) -> u32
requires T: Resized
{
    return item.grow();
};

const viewed := fn(item: *mut $T) -> *T
requires T: Viewed
{
    return item.view();
};

const Stone := struct {
    mass: u32;
};
const Stone.weight := fn(stone: Stone) -> u32 {
    return stone.mass;
};

const Brick := struct {
    mass: u32;
};
const Brick.weight := fn(brick: *Brick) -> u32 {
    return brick.mass;
};
const Brick.grow := fn(brick: *Brick) -> u32 {
    return brick.mass;
};

const Chest := struct {
    mass: u32;
};
const Chest.weight := fn(chest: *mut Chest) -> u32 {
    chest.mass = chest.mass + 1;
    return chest.mass;
};
const Chest.grow := fn(chest: *mut Chest) -> u32 {
    chest.mass = chest.mass + 1;
    return chest.mass;
};

const Mirror := struct {
    mass: u32;
};
const Mirror.view := fn(mirror: *mut Mirror) -> *mut Mirror {
    return mirror;
};

const main := fn() {
    let mut stone: Stone = .{ mass = 1 };
    let mut brick: Brick = .{ mass = 2 };
    let mut chest: Chest = .{ mass = 3 };
    let mut mirror: Mirror = .{ mass = 4 };
    let stone_weight := weight_of(&stone);
    let brick_weight := weight_of(&brick);
    let brick_grown := grown(&mut brick);
    let chest_grown := grown(&mut chest);
    let mirror_view := viewed(&mut mirror);
};
";
    let (code, lines, diagnostics) = shape_check(program);
    assert_eq!(
        (code, lines),
        (0, vec![]),
        "by value and `*T` meet `*Self`, `*T` and `*mut T` meet `*mut Self`, a returned `*mut T` meets `*T`: \
         {diagnostics:?}"
    );
    let writing =
        program.replace("    let mirror_view", "    let chest_weight := weight_of(&chest);\n    let mirror_view");
    let (code, lines, diagnostics) = shape_check(&writing);
    assert_eq!(
        (code, lines),
        (1, vec![shape_line(&writing, "weight_of(&chest)")]),
        "a member taking `*mut T` never meets `fn(item: *Self)`: {diagnostics:?}"
    );
}

#[test]
fn r223_own_attachment_wins_over_shape_default() {
    let program = r#"scope main;

const io := scope "std/io";

const Greeter := struct {};
const Greeter.name: fn(item: *Self) -> String;
const Greeter.greeting := fn(item: *Self) -> String {
    return item.name();
};

const greet := fn(item: *$T) -> String
requires T: Greeter
{
    return item.greeting();
};

const Cat := struct {
    lives: u8;
};
const Cat.name := fn(cat: *Cat) -> String {
    return "cat";
};

const Dog := struct {
    age: u8;
};
const Dog.name := fn(dog: *Dog) -> String {
    return "dog";
};
const Dog.greeting := fn(dog: *Dog) -> String {
    return "woof";
};

const main := fn() {
    let cat: Cat = .{ lives = 9 };
    let dog: Dog = .{ age = 3 };
    io.println(cat.greeting());
    io.println(dog.greeting());
    io.println(greet(&cat));
    io.println(greet(&dog));
};
"#;
    assert_eq!(
        shape_run("r223_default", program),
        (0, "cat\nwoof\ncat\nwoof\n".to_owned()),
        "the default supplies `greeting` to a member without one, and a member's own attachment wins"
    );
}

#[test]
fn r223_two_defaults_at_one_step_error_at_each_use() {
    let shapes = r#"scope main;

const Loud := struct {};
const Loud.size: fn(item: *Self) -> u32;
const Loud.label := fn(item: *Self) -> String {
    return "loud";
};

const Quiet := struct {};
const Quiet.size: fn(item: *Self) -> u32;
const Quiet.label := fn(item: *Self) -> String {
    return "quiet";
};

const Bell := struct {
    mass: u32;
};
const Bell.size := fn(bell: *Bell) -> u32 {
    return bell.mass;
};
"#;
    let declared = [shapes, "\nconst main := fn() {\n    let bell: Bell = .{ mass = 2 };\n};\n"].concat();
    let (code, lines, diagnostics) = shape_check(&declared);
    assert_eq!(
        (code, lines),
        (0, vec![]),
        "two shapes defaulting one name are no error at the declarations: {diagnostics:?}"
    );
    let used = [
        shapes,
        r"
const main := fn() {
    let bell: Bell = .{ mass = 2 };
    let first := bell.label();
    let second := bell.label();
};
",
    ]
    .concat();
    let (code, lines, diagnostics) = shape_check(&used);
    assert_eq!(
        (code, lines),
        (1, shape_lines(&used, "bell.label()")),
        "each use needing the function is an error: {diagnostics:?}"
    );
    for diagnostic in &diagnostics {
        let text = diagnostic.to_string();
        assert!(text.contains("Loud") && text.contains("Quiet"), "the error names both defaults: {text}");
    }
    let own = used.replace(
        "\nconst main",
        "const Bell.label := fn(bell: *Bell) -> String {\n    return \"bell\";\n};\n\nconst main",
    );
    let (code, lines, diagnostics) = shape_check(&own);
    assert_eq!((code, lines), (0, vec![]), "the member's own attachment wins over both defaults: {diagnostics:?}");
}

#[test]
fn r223_generic_body_takes_defaults_only_from_required_shapes() {
    let program = r"scope main;

const Measurable := struct {};
const Measurable.size: fn(item: *Self) -> u32;

const Loud := struct {};
const Loud.size: fn(item: *Self) -> u32;
const Loud.shout := fn(item: *Self) -> u32 {
    return item.size() * 2;
};

const Bell := struct {
    mass: u32;
};
const Bell.size := fn(bell: *Bell) -> u32 {
    return bell.mass;
};

const doubled_loud := fn(item: *$T) -> u32
requires T: Loud
{
    let shouted := item.shout();
    return shouted;
};

const doubled_measurable := fn(item: *$T) -> u32
requires T: Measurable
{
    return item.shout();
};

const main := fn() {
    let bell: Bell = .{ mass = 2 };
    let concrete := bell.shout();
    let through_loud := doubled_loud(&bell);
};
";
    let (code, lines, diagnostics) = shape_check(program);
    assert_eq!(
        (code, lines),
        (1, vec![shape_line(program, "return item.shout();")]),
        "a concrete type takes the default, a generic body only from the shapes its `requires` names: {diagnostics:?}"
    );
}

#[test]
fn r223_included_shapes_and_associated_types_are_required() {
    let shapes = r"scope main;

const Combinable := struct {};
const Combinable.combine: fn(left: *Self, right: *Self) -> Self;

const Collapsible := struct {} requires Self: Combinable;
const Collapsible.empty: fn() -> Self;

const doubled := fn(item: *$T) -> T
requires T: Collapsible
{
    return item.combine(item);
};

const Container := struct {};
const Container.Item: type;
const Container.first: fn(container: *Self) -> Self.Item;

const first_of := fn(container: *$T) -> T.Item
requires T: Container
{
    return container.first();
};

const Total := struct {
    amount: u32;
};
const Total.combine := fn(left: *Total, right: *Total) -> Total {
    return .{ amount = left.amount + right.amount };
};
const Total.empty := fn() -> Total {
    return .{ amount = 0 };
};

const Countdown := struct {
    start: u32;
};
const Countdown.Item := u32;
const Countdown.first := fn(countdown: *Countdown) -> u32 {
    return countdown.start;
};
";
    let met = [
        shapes,
        r"
const main := fn() {
    let total: Total = .{ amount = 2 };
    let countdown: Countdown = .{ start = 3 };
    let twice := doubled(&total);
    let first := first_of(&countdown);
};
",
    ]
    .concat();
    let (code, lines, diagnostics) = shape_check(&met);
    assert_eq!(
        (code, lines),
        (0, vec![]),
        "the included shape's names are required without restating, the associated type through `Self.Item`: \
         {diagnostics:?}"
    );
    let missed = [
        shapes,
        r"
const Emptied := struct {
    amount: u32;
};
const Emptied.empty := fn() -> Emptied {
    return .{ amount = 0 };
};

const Bare := struct {
    start: u32;
};
const Bare.first := fn(bare: *Bare) -> u32 {
    return bare.start;
};

const Narrow := struct {
    start: u32;
};
const Narrow.Item := u8;
const Narrow.first := fn(narrow: *Narrow) -> u32 {
    return narrow.start;
};

const main := fn() {
    let emptied: Emptied = .{ amount = 2 };
    let bare: Bare = .{ start = 3 };
    let narrow: Narrow = .{ start = 4 };
    let twice := doubled(&emptied);
    let bare_first := first_of(&bare);
    let narrow_first := first_of(&narrow);
};
",
    ]
    .concat();
    let expected = vec![
        shape_line(&missed, "doubled(&emptied)"),
        shape_line(&missed, "first_of(&bare)"),
        shape_line(&missed, "first_of(&narrow)"),
    ];
    let (code, lines, diagnostics) = shape_check(&missed);
    assert_eq!(
        (code, lines),
        (1, expected),
        "a type missing the included shape, the associated type, or matching it wrongly misses at the call: \
         {diagnostics:?}"
    );
}

#[test]
fn r223_shape_whose_defaults_reach_each_other_is_an_error() {
    let program = r"scope main;

const Looping := struct {};
const Looping.size: fn(item: *Self) -> u32;
const Looping.first := fn(item: *Self) -> u32 {
    return item.second();
};
const Looping.second := fn(item: *Self) -> u32 {
    return item.first();
};
";
    let (code, lines, diagnostics) = shape_check(program);
    assert_eq!(
        (code, lines),
        (1, vec![shape_line(program, "const Looping := struct {};")]),
        "defaults reaching each other with no requirement between them are one error at the shape: {diagnostics:?}"
    );
    let text = diagnostics[0].to_string();
    assert!(text.contains("first") && text.contains("second"), "the error names the cycle: {text}");
    let broken = program.replace(
        "const Looping := struct {};\n",
        "const Looping := struct {};\nconst Looping.second: fn(item: *Self) -> u32;\n",
    );
    let broken = broken.replace("const Looping.second := fn(item: *Self) -> u32 {\n    return item.first();\n};\n", "");
    let (code, lines, diagnostics) = shape_check(&broken);
    assert_eq!((code, lines), (0, vec![]), "a requirement between the defaults breaks the cycle: {diagnostics:?}");
}

#[test]
fn r223_float_is_outside_the_shapes_and_total_order_is_inside() {
    let program = [
        "scope main;\n",
        SHAPE_PROBES,
        r"
const compared := fn(left: f32, right: f32) -> b8 {
    return left == right or left < right;
};

const main := fn() {
    let total_ordered := ordered_probe(Ordered.total(f32));
    let total_equatable := equatable_probe(Ordered.total(f32));
    let float_equatable := equatable_probe(f32);
    let float_ordered := ordered_probe(f32);
    let float_hashable := hashable_probe(f32);
    let double_equatable := equatable_probe(f64);
};
",
    ]
    .concat();
    let expected = vec![
        shape_line(&program, "probe(f32)"),
        shape_line(&program, "ordered_probe(f32)"),
        shape_line(&program, "hashable_probe(f32)"),
        shape_line(&program, "probe(f64)"),
    ];
    let (code, lines, diagnostics) = shape_check(&program);
    assert_eq!(
        (code, lines),
        (1, expected),
        "a float keeps `==` and `<` but meets no `Equatable`, `Ordered` or `Hashable`; `Ordered.total(f32)` meets \
         `Ordered` and `Equatable`: {diagnostics:?}"
    );
}

#[test]
fn r223_total_order_of_f32_tells_zeros_apart_and_a_nan_equal() {
    let program = [
        "scope main;\n\nconst io := scope \"std/io\";\n",
        SHAPE_VERDICT,
        r"
const Total := Ordered.total(f32);

const main := fn() {
    let zero: f32 = 0.0;
    let negative_zero: f32 = -0.0;
    let total_zero: Total = 0.0;
    let total_negative_zero: Total = -0.0;
    io.println(verdict(negative_zero == zero));
    io.println(verdict(f32.nan == f32.nan));
    io.println(verdict(total_negative_zero == total_zero));
    io.println(verdict(Total.nan == Total.nan));
};
",
    ]
    .concat();
    assert_eq!(
        shape_run("r223_total_order", &program),
        (0, "equal\napart\napart\nequal\n".to_owned()),
        "a plain `f32` `==` is IEEE 754's, while `Ordered.total(f32)`'s own `(_ == _)` tells `-0.0` from `0.0` and \
         finds a NaN equal to itself"
    );
}

/// The integer types of R-223's table, each with whether it is signed.
const CORE_INTEGERS: [(&str, bool); 10] = [
    ("u8", false),
    ("u16", false),
    ("u32", false),
    ("u64", false),
    ("u128", false),
    ("s8", true),
    ("s16", true),
    ("s32", true),
    ("s64", true),
    ("s128", true),
];

/// The `language/core` shapes of R-223's table that `r223_core_shapes_hold_for_exactly_the_types_their_table_lists`
/// asks about, each with its probe's name.
const CORE_SHAPES: [(&str, &str); 10] = [
    ("addable", "Addable"),
    ("numeric", "Numeric"),
    ("integer", "Integer"),
    ("signed", "Signed"),
    ("unsigned", "Unsigned"),
    ("float", "Float"),
    ("ordered", "Ordered"),
    ("enumeration", "Enumeration"),
    ("structure", "Structure"),
    ("four_bytes", "Sized(4)"),
];

#[test]
fn r223_core_shapes_hold_for_exactly_the_types_their_table_lists() {
    // Each probe: a probe of `CORE_SHAPES`, a type, and whether the table makes the type a member.
    let mut probes: Vec<(&str, &str, bool)> = Vec::new();
    for (integer, signed) in CORE_INTEGERS {
        let four_bytes = integer == "u32" || integer == "s32";
        let shapes = [
            ("addable", true),
            ("numeric", true),
            ("integer", true),
            ("ordered", true),
            ("signed", signed),
            ("unsigned", !signed),
            ("float", false),
            ("four_bytes", four_bytes),
        ];
        probes.extend(shapes.map(|(probe, meets)| (probe, integer, meets)));
    }
    for float in ["f32", "f64"] {
        let shapes = [
            ("addable", true),
            ("numeric", true),
            ("float", true),
            ("integer", false),
            ("signed", false),
            ("unsigned", false),
            ("four_bytes", float == "f32"),
        ];
        probes.extend(shapes.map(|(probe, meets)| (probe, float, meets)));
    }
    probes.extend([("addable", "b8", false), ("numeric", "b8", false), ("integer", "b8", false)]);
    probes.extend([("addable", "u32x4", true), ("four_bytes", "u32x4", false)]);
    probes.extend([("enumeration", "Suit", true), ("structure", "Suit", false)]);
    probes.extend([("structure", "Cell", true), ("enumeration", "Cell", false), ("four_bytes", "Cell", false)]);

    let mut program = r"scope main;

const Suit := enum u8 {
    hearts;
    spades;
};

const Cell := struct {
    row: u8;
};
"
    .to_owned();
    for (probe, shape) in CORE_SHAPES {
        program.push_str(&format!(
            "\nconst {probe}_probe := fn(T: type) -> u32\nrequires T: {shape}\n{{\n    return 0;\n}};\n"
        ));
    }
    program.push_str("\nconst lane_of := fn(V: type) -> type\nrequires V: Vector\n{\n    return V.Lane;\n};\n");
    program.push_str("\nconst main := fn() {\n");
    let mut expected = Vec::new();
    for (index, (probe, type_name, meets)) in probes.iter().enumerate() {
        let line = format!("    let probe{index} := {probe}_probe({type_name});\n");
        program.push_str(&line);
        if !meets {
            expected.push(line);
        }
    }
    for (integer, _) in CORE_INTEGERS {
        program.push_str(&format!(
            "    let low_{integer}: {integer} = 1;\n    let high_{integer}: {integer} = 2;\n    let order_{integer}: Order = \
             {integer}.compare(&low_{integer}, &high_{integer});\n"
        ));
    }
    program.push_str("    let lane: lane_of(u32x4) = 7;\n    let lane_word: u32 = lane;\n");
    let scalar_lane = "    let scalar_lane: lane_of(u32) = 7;\n";
    program.push_str(scalar_lane);
    expected.push(scalar_lane.to_owned());
    program.push_str("};\n");
    let expected: Vec<u64> = expected.iter().map(|line| shape_line(&program, line.trim())).collect();
    let (code, lines, diagnostics) = shape_check(&program);
    assert_eq!(
        (code, lines),
        (1, expected),
        "every integer is `Integer`, `Numeric`, `Addable` and `Ordered` through the `compare` `std` attaches, only the \
         signed ones `Signed` and the unsigned `Unsigned`; a float is `Float` and `Numeric` but no `Integer`; `b8` is \
         not `Numeric`; a vector is `Addable` and `Vector` with its `Lane`; an enum is `Enumeration` and a struct \
         `Structure`; `Sized(4)` holds for 4 bytes only: {diagnostics:?}"
    );
}

/// The scope declaring the shape `Labelled` and its probe, for
/// `r223_type_meets_a_shape_only_through_attachments_in_a_scope_that_counts`.
const SHAPE_LABELLED_PATH: &str = "/project/shapes.nl";
const SHAPE_LABELLED: &str = r"scope shapes;

pub const Labelled := struct {};
pub const Labelled.label: fn(item: *Self) -> String;

pub const labelled_probe := fn(T: type) -> u32
requires T: Labelled
{
    return 0;
};
";

/// The scope declaring `Card` with a `pub` `label`, `Badge` with a non-`pub` one and `Token` with none.
const SHAPE_CARDS_PATH: &str = "/project/library.nl";
const SHAPE_CARDS: &str = r#"scope library;

const shapes := scope "shapes";

pub const Card := struct {
    number: u32;
};
pub const Card.label := fn(card: *Card) -> String {
    return "card";
};

pub const Badge := struct {
    number: u32;
};
const Badge.label := fn(badge: *Badge) -> String {
    return "badge";
};

pub const Token := struct {
    number: u32;
};

pub const BADGE_LABELLED := shapes.labelled_probe(Badge);
"#;

#[test]
fn r223_type_meets_a_shape_only_through_attachments_in_a_scope_that_counts() {
    let program = r#"scope main;

const shapes := scope "shapes";
const library := scope "library";

const library.Token.label := fn(token: *library.Token) -> String {
    return "token";
};

const main := fn() {
    let token: library.Token = .{ number = 1 };
    let served := token.label();
    let card_labelled := shapes.labelled_probe(library.Card);
    let badge_labelled := shapes.labelled_probe(library.Badge);
    let token_labelled := shapes.labelled_probe(library.Token);
};
"#;
    let expected = vec![
        shape_line(program, "shapes.labelled_probe(library.Badge)"),
        shape_line(program, "shapes.labelled_probe(library.Token)"),
    ];
    let files = [(SHAPE_LABELLED_PATH, SHAPE_LABELLED), (SHAPE_CARDS_PATH, SHAPE_CARDS)];
    let (code, lines, diagnostics) = shape_check_files(&files, program);
    assert_eq!(
        (code, lines),
        (1, expected),
        "a `pub` attachment of the declaring scope counts everywhere, a non-`pub` one only where it is seen, and a \
         foreign one serves the call but never makes `Token` meet `Labelled`: {diagnostics:?}"
    );
}

/// A program comparing two `Point`s with `<`, `<=` and `>`, beside `count` shapes that each require `compare` and
/// default a name of their own, so `Point` meets every one of them.
fn shape_unrelated_program(count: u32) -> String {
    let mut program = r"scope main;

const Point := struct {
    x: s32;
    y: s32;
};
const Point.compare := Ordered.lexicographic(Point);
"
    .to_owned();
    for index in 0..count {
        program.push_str(&format!(
            r"
const Extra{index} := struct {{}};
const Extra{index}.compare: fn(left: *Self, right: *Self) -> Order;
const Extra{index}.extra{index} := fn(item: *Self) -> u32 {{
    return {index};
}};
"
        ));
    }
    program.push_str(
        r"
const main := fn() {
    let first: Point = .{ x = 1, y = 2 };
    let second: Point = .{ x = 1, y = 3 };
    let less := first < second;
    let at_most := first <= second;
    let greater := first > second;
};
",
    );
    program
}

#[test]
fn r223_operator_on_concrete_type_never_iterates_every_shape() {
    let (code, diagnostics, one) = shape_membership_queries(&shape_unrelated_program(1));
    assert_eq!((code, diagnostics), (0, 0), "`Ordered`'s defaults give `Point` its comparisons");
    assert!(one > 0, "resolving `<` through a default asks the membership query: {one} executions");
    let (code, diagnostics, many) = shape_membership_queries(&shape_unrelated_program(64));
    assert_eq!((code, diagnostics), (0, 0), "64 more shapes `Point` meets change nothing");
    assert_eq!(many, one, "the index from `(_ < _)` to the shapes defaulting it leaves the other shapes unasked");
}

#[test]
fn r223_dollar_requirement_met_by_overloads_together_per_residual() {
    let program = r"scope main;

const Recovering := struct {};
const Recovering.from_residual: fn(residual: $R) -> Self;
const Recovering.made: fn(item: u32) -> Self;

const unwrapped := fn(T: type, value: ?u32) -> T
requires T: Recovering
{
    let item := value?;
    return T.made(item);
};

const resolved := fn(T: type, value: Result(u32, union { broken; })) -> T
requires T: Recovering
{
    let item := value!;
    return T.made(item);
};

const Outcome := struct {
    item: u32;
};
const Outcome.from_residual := fn(residual: void) -> Outcome {
    return .{ item = 0 };
};
const Outcome.from_residual := fn(residual: union { broken; }) -> Outcome {
    return .{ item = 1 };
};
const Outcome.made := fn(item: u32) -> Outcome {
    return .{ item = item };
};

const Partial := struct {
    item: u32;
};
const Partial.from_residual := fn(residual: union { broken; }) -> Partial {
    return .{ item = 1 };
};
const Partial.made := fn(item: u32) -> Partial {
    return .{ item = item };
};

const main := fn() {
    let missing: ?u32 = .none;
    let failed: Result(u32, union { broken; }) = .error(.broken);
    let whole := unwrapped(Outcome, missing);
    let whole_resolved := resolved(Outcome, failed);
    let partial_resolved := resolved(Partial, failed);
    let partial := unwrapped(Partial, missing);
};
";
    let (code, lines, diagnostics) = shape_check(program);
    assert_eq!(
        (code, lines),
        (1, vec![shape_line(program, "unwrapped(Partial, missing)")]),
        "both overloads together meet the `$R` requirement; the `void` residual `Partial` lacks is one error at the \
         call binding it, never at the generic body's `?`: {diagnostics:?}"
    );
    let text = diagnostics[0].to_string();
    assert!(
        text.contains("from_residual") && text.contains("Partial"),
        "the error names the residual's overload: {text}"
    );
}

#[test]
fn r223_check_lists_types_meeting_two_shapes_defaulting_one_name() {
    let program = r#"scope main;

const Loud := struct {};
const Loud.size: fn(item: *Self) -> u32;
const Loud.label := fn(item: *Self) -> String {
    return "loud";
};

const Quiet := struct {};
const Quiet.size: fn(item: *Self) -> u32;
const Quiet.label := fn(item: *Self) -> String {
    return "quiet";
};

const Bell := struct {
    mass: u32;
};
const Bell.size := fn(bell: *Bell) -> u32 {
    return bell.mass;
};

const Drum := struct {
    skin: u32;
};
"#;
    let (code, events) = shape_check_events(program);
    assert_eq!(code, 0, "meeting two shapes that default one name is no error: {events:?}");
    let listing = events.iter().map(serde_json::Value::to_string).find(|event| {
        ["Bell", "label", "Loud", "Quiet"].iter().all(|name| event.contains(name)) && !event.contains("Drum")
    });
    assert!(listing.is_some(), "`nya check` lists `Bell` with the name and both shapes defaulting it: {events:?}");
}

#[test]
fn r223_bodiless_attachment_without_self_is_a_forward_declaration() {
    let program = r#"scope main;

const Versioned.revision: fn() -> u32;

const Versioned := struct {};
const Versioned.label: fn(item: *Self) -> String;

const labelled := fn(item: *$T) -> String
requires T: Versioned
{
    return item.label();
};

const Plaque := struct {
    text: String;
};
const Plaque.label := fn(plaque: *Plaque) -> String {
    return plaque.text;
};

const Versioned.revision := fn() -> u32 {
    return 2;
};

const main := fn() {
    let plaque: Plaque = .{ text = "brass" };
    let label := labelled(&plaque);
};
"#;
    let (code, lines, diagnostics) = shape_check(program);
    assert_eq!(
        (code, lines),
        (0, vec![]),
        "`revision` mentions no `Self`, so it is no requirement and `Plaque` meets `Versioned` with `label` alone: \
         {diagnostics:?}"
    );
    let undefined = program.replace("const Versioned.revision := fn() -> u32 {\n    return 2;\n};\n\n", "");
    let (code, lines, diagnostics) = shape_check(&undefined);
    assert_eq!(
        (code, lines),
        (1, vec![shape_line(&undefined, "const Versioned.revision: fn() -> u32;")]),
        "a forward declaration without its definition is one error naming it: {diagnostics:?}"
    );
    assert!(diagnostics[0].to_string().contains("revision"), "the error names `revision`: {diagnostics:?}");
}

#[test]
fn r223_struct_holding_a_requirement_is_never_a_value() {
    let program = r#"scope main;

const Weighted := struct {};
const Weighted.weight: fn(item: *Self) -> u32;

const Named := struct {
    name: String;
};
const Named.label: fn(item: *Self) -> String;

const Empty := struct {};

const main := fn() {
    let empty: Empty = .{};
    let weighted: Weighted = .{};
    let named: Named = .{ name = "ada" };
};
"#;
    let expected = vec![shape_line(program, "let weighted: Weighted"), shape_line(program, "let named: Named")];
    let (code, lines, diagnostics) = shape_check(program);
    assert_eq!(
        (code, lines),
        (1, expected),
        "a struct with no requirement is a value, one holding a requirement is a shape and none: {diagnostics:?}"
    );
}

/// A scope declaring the shape `Named`, which `r223_only_declaring_scope_gives_requirements_and_defaults` imports.
const SHAPE_TRAITS_PATH: &str = "/project/traits.nl";
const SHAPE_TRAITS: &str = r"scope traits;

pub const Named := struct {
    name: String;
};
pub const Named.label: fn(item: *Self) -> String;
";

#[test]
fn r223_only_declaring_scope_gives_requirements_and_defaults() {
    let program = r#"scope main;

const traits := scope "traits";

const traits.Named.badge: fn(item: *Self) -> u32;
const traits.Named.shout := fn(item: *Self) -> String {
    return item.label();
};

const Player := struct {
    name: String;
};
const Player.label := fn(player: *Player) -> String {
    return player.name;
};

const main := fn() {
    let player: Player = .{ name = "ada" };
    let shouted := player.shout();
};
"#;
    let expected = vec![shape_line(program, "const traits.Named.badge"), shape_line(program, "player.shout()")];
    let (code, lines, diagnostics) = shape_check_files(&[(SHAPE_TRAITS_PATH, SHAPE_TRAITS)], program);
    assert_eq!(
        (code, lines),
        (1, expected),
        "another scope gives `Named` neither a requirement, an error at the bodiless attachment, nor a default, so \
         `Player`'s use of `shout` errs: {diagnostics:?}"
    );
}

/// A scope declaring `Badge` and the shape `Titled`, which defaults `title`, for
/// `r223_subject_scope_shapes_tried_before_caller_shapes`.
const SHAPE_LIBRARY: &str = r#"scope library;

pub const Badge := struct {
    number: u32;
};
pub const Badge.number_of := fn(badge: *Badge) -> u32 {
    return badge.number;
};

pub const Titled := struct {};
pub const Titled.number_of: fn(item: *Self) -> u32;
pub const Titled.title := fn(item: *Self) -> String {
    return "library";
};
"#;

#[test]
fn r223_subject_scope_shapes_tried_before_caller_shapes() {
    let program = r#"scope main;

const io := scope "std/io";
const library := scope "library";

const Captioned := struct {};
const Captioned.number_of: fn(item: *Self) -> u32;
const Captioned.title := fn(item: *Self) -> String {
    return "program";
};

const titled := fn(item: *$T) -> String
requires T: library.Titled and T: Captioned
{
    return item.title();
};

const main := fn() {
    let badge: library.Badge = .{ number = 7 };
    io.println(titled(&badge));
};
"#;
    assert_eq!(
        shape_run_files("r223_subject_scope", &[("library.nl", SHAPE_LIBRARY)], program),
        (0, "library\n".to_owned()),
        "the default of the shape in `Badge`'s declaring scope is tried before the caller's, so no two defaults meet"
    );
}

#[test]
fn r223_constructor_associated_constant_names_its_parameters() {
    let program = r"scope main;

const Container := struct {};
const Container.Item: type;
const Container.first: fn(container: *Self) -> Self.Item;

const first_of := fn(container: *$T) -> T.Item
requires T: Container
{
    return container.first();
};

const Mapped := struct(A: type, B: type) {
    source: A;
    target: B;
};
const Mapped.Item := B;
const Mapped.first := fn(mapped: *Mapped($S, $U)) -> U {
    return mapped.target;
};

const Swapped := struct(A: type, B: type) {
    source: A;
    target: B;
};
const Swapped.Item := A;
const Swapped.first := fn(swapped: *Swapped($S, $U)) -> U {
    return swapped.target;
};

const main := fn() {
    let mapped: Mapped(u8, u32) = .{ source = 1, target = 2 };
    let swapped: Swapped(u8, u32) = .{ source = 1, target = 2 };
    let target: u32 = first_of(&mapped);
    let wrong := first_of(&swapped);
};
";
    let (code, lines, diagnostics) = shape_check(program);
    assert_eq!(
        (code, lines),
        (1, vec![shape_line(program, "first_of(&swapped)")]),
        "`Mapped.Item := B` names the constructor's `B`, so `Mapped(u8, u32)` meets `Container` with `Item` `u32` and \
         `Swapped(u8, u32)`, whose `Item` is `u8`, misses: {diagnostics:?}"
    );
}

/// A constructor shape and two members: `Box(_)`, and `Tagged(_, E)` with `E` fixed.
const CONSTRUCTOR_SHAPE: &str = r"scope main;

const Mappable := struct {};
const Mappable.map: fn(value: Self($A), $transform: fn(item: A) -> $B) -> Self(B);

const incremented := fn(value: $M(u32)) -> M(u32)
requires M: Mappable
{
    return value.map(fn(item) item + 1);
};

const Box := struct(T: type) {
    item: T;
};
const Box.map := fn(value: Box($A), $transform: fn(item: A) -> $B) -> Box(B) {
    return .{ item = transform(value.item) };
};

const Tagged := struct(T: type, E: type) {
    item: T;
    tag: E;
};
const Tagged.map := fn(value: Tagged($A, $E), $transform: fn(item: A) -> $B) -> Tagged(B, E) {
    return .{ item = transform(value.item), tag = value.tag };
};
";

#[test]
fn r373_constructor_shape_met_by_attachments_and_called_as_method() {
    let program = [
        CONSTRUCTOR_SHAPE,
        "\nconst io := scope \"std/io\";\n",
        SHAPE_VERDICT,
        r"
const Crate := struct(T: type) {
    item: T;
};
const Crate.map := fn(value: Crate($A), transform: fn(item: A) -> $B) -> Crate(B) {
    return .{ item = transform(value.item) };
};

const main := fn() {
    let boxed: Box(u32) = .{ item = 41 };
    let tagged: Tagged(u32, u8) = .{ item = 6, tag = 9 };
    let crated: Crate(u32) = .{ item = 9 };
    let boxed_next := incremented(boxed);
    let tagged_next := incremented(tagged);
    let crated_next := incremented(crated);
    let doubled := boxed.map(fn(item) item * 2);
    io.println(verdict(boxed_next.item == 42));
    io.println(verdict(tagged_next.item == 7 and tagged_next.tag == 9));
    io.println(verdict(crated_next.item == 10));
    io.println(verdict(doubled.item == 82));
};
",
    ]
    .concat();
    assert_eq!(
        shape_run("r373_constructor", &program),
        (0, "equal\nequal\nequal\nequal\n".to_owned()),
        "`Box(_)`, `Tagged(_, u8)` and `Crate(_)`, whose `transform` is plain where `Mappable`'s is `$`, meet \
         `Mappable` through their attachments, called as methods"
    );
}

#[test]
fn r373_constructor_missing_a_shape_is_reported_with_the_attachment_to_write() {
    let program = [
        CONSTRUCTOR_SHAPE,
        r"
const Parser := struct(T: type) {
    item: T;
};

const main := fn() {
    let parsed: Parser(u32) = .{ item = 1 };
    let parsed_next := incremented(parsed);
};
",
    ]
    .concat();
    let (code, lines, diagnostics) = shape_check(&program);
    assert_eq!(
        (code, lines),
        (1, vec![shape_line(&program, "incremented(parsed)")]),
        "a constructor without `map` misses `Mappable` at the use: {diagnostics:?}"
    );
    let text = diagnostics[0]["message"].as_str().unwrap_or_default();
    assert!(
        text.contains("`Parser(_)` does not meet `Mappable`: missing")
            && text.contains("`const Parser.map := fn(value: Parser($A), $transform: fn(item: A) -> $B) -> Parser(B)`"),
        "the error states the attachment to write: {text}"
    );
}

#[test]
fn r373_member_bindings_match_the_requirement_one_way() {
    let program = [
        CONSTRUCTOR_SHAPE,
        r"
const Pinned := struct(T: type) {
    item: T;
};
const Pinned.map := fn(value: Pinned(u32), $transform: fn(item: u32) -> $B) -> Pinned(B) {
    return .{ item = transform(value.item) };
};

const Stuck := struct(T: type) {
    item: T;
};
const Stuck.map := fn(value: Stuck($A), $transform: fn(item: A) -> $B) -> Stuck(u32) {
    return .{ item = 0 };
};

const main := fn() {
    let pinned: Pinned(u32) = .{ item = 1 };
    let stuck: Stuck(u32) = .{ item = 1 };
    let pinned_next := incremented(pinned);
    let stuck_next := incremented(stuck);
};
",
    ]
    .concat();
    let (code, lines, diagnostics) = shape_check(&program);
    assert_eq!(
        (code, lines),
        (1, vec![shape_line(&program, "incremented(pinned)"), shape_line(&program, "incremented(stuck)")]),
        "a `map` fixing the requirement's `$A` to `u32`, or its result to `Stuck(u32)`, is less general than \
         `Mappable.map` and misses it, though both unify with it at `u32`: {diagnostics:?}"
    );
    for diagnostic in &diagnostics {
        let text = diagnostic["message"].as_str().unwrap_or_default();
        assert!(text.contains("does not meet `Mappable`"), "each error is the missed shape: {text}");
    }
}

#[test]
fn r373_constructor_generic_body_checked_once_at_its_definition() {
    let program = [
        CONSTRUCTOR_SHAPE,
        r"
const Box.bind := fn(value: Box($A), $next: fn(item: A) -> Box($B)) -> Box(B) {
    return next(value.item);
};

const bound := fn(value: $M(u32)) -> M(u32)
requires M: Mappable
{
    return value.bind(fn(item) value);
};

const main := fn() {
    let boxed: Box(u32) = .{ item = 1 };
    let boxed_next := bound(boxed);
};
",
    ]
    .concat();
    let (code, lines, diagnostics) = shape_check(&program);
    assert_eq!(
        (code, lines),
        (1, vec![shape_line(&program, "return value.bind(")]),
        "`bind` is no name `Mappable` requires, so the body errs once at its definition, though the one instance, \
         `Box`, attaches a `bind` it would check against, and the call does not err: {diagnostics:?}"
    );
}

#[test]
fn r373_generic_function_passes_only_to_a_dollar_parameter() {
    let program = r"scope main;

const identity := fn(item: $T) -> T {
    return item;
};

const apply_known := fn($step: fn(item: u32) -> u32, item: u32) -> u32 {
    return step(item);
};

const apply_later := fn(step: fn(item: u32) -> u32, item: u32) -> u32 {
    return step(item);
};

const main := fn() {
    let known := apply_known(identity, 3);
    let later := apply_later(identity, 3);
};
";
    let (code, lines, diagnostics) = shape_check(program);
    assert_eq!(
        (code, lines),
        (1, vec![shape_line(program, "apply_later(identity")]),
        "a generic function is instantiated per use for a `$` parameter and is never a run time value: {diagnostics:?}"
    );
}

#[test]
fn r373_dollar_constructor_binds_a_constructor_never_a_function_returning_a_type() {
    let program = r"scope main;

const Box := struct(T: type) {
    item: T;
};

const Doubled := fn(T: type) -> type {
    return Box(Box(T));
};

const holding := fn(value: $M($A), inner: A) -> u32 {
    return 0;
};

const main := fn() {
    let nested: Doubled(u32) = .{ item = .{ item = 2 } };
    let inner: Box(u32) = .{ item = 2 };
    let count: u32 = 2;
    let outer := holding(nested, inner);
    let wrong := holding(nested, count);
};
";
    let (code, lines, diagnostics) = shape_check(program);
    assert_eq!(
        (code, lines),
        (1, vec![shape_line(program, "holding(nested, count)")]),
        "`$M($A)` over a `Doubled(u32)` binds the constructor `Box` and `A` to `Box(u32)`, never `Doubled` and `u32`: \
         {diagnostics:?}"
    );
    let text = diagnostics[0]["message"].as_str().unwrap_or_default();
    assert!(text.contains("Box(u32)"), "the error names the `A` that `Box` binds: {text}");
}

#[test]
fn r373_dollar_member_parameter_meets_only_in_compile_time_code() {
    let program = r"scope main;

const Applying := struct {};
const Applying.apply: fn(value: Self($A), step: fn(item: A) -> A) -> Self(A);

const stepped := fn(value: $M(u32), step: fn(item: u32) -> u32) -> M(u32)
requires M: Applying
{
    return value.apply(step);
};

const Cell := struct(T: type) {
    item: T;
};
const Cell.apply := fn(value: Cell($A), $step: fn(item: A) -> A) -> Cell(A) {
    return .{ item = step(value.item) };
};

const main := fn() {
    let cell: Cell(u32) = .{ item = 1 };
    let next := stepped(cell, fn(item) item + 1);
};
";
    // The body of `stepped` is checked once at its definition against `Applying`, R-084, where `step` is plain; only
    // the run time call that binds `M` to `Cell` uses `Cell.apply` through the shape, so the error stands at that call,
    // PROJECT_SPEC, Decisions, 2026-12-22.
    let (code, lines, diagnostics) = shape_check(program);
    assert_eq!(
        (code, lines),
        (1, vec![shape_line(program, "stepped(cell,")]),
        "a run time use through the shape is one error at the use: {diagnostics:?}"
    );
    let text = diagnostics[0].to_string();
    assert!(text.contains("`step`"), "the error names the `$` parameter: {text}");
    let known = program.replace(
        r"const main := fn() {
    let cell: Cell(u32) = .{ item = 1 };
    let next := stepped(cell, fn(item) item + 1);
};
",
        "const NEXT := stepped(Cell(u32).{ item = 1 }, fn(item) item + 1);\n",
    );
    let (code, lines, diagnostics) = shape_check(&known);
    assert_eq!(
        (code, lines),
        (0, vec![]),
        "in compile time code, every argument known, the member meets: {diagnostics:?}"
    );
}

/// What every membership program adds to `CONSTRUCTOR_SHAPE`: a generic over any `$M($A)`, a function returning a
/// type, and a probe that asks whether a constructor meets `Mappable`.
const CONSTRUCTOR_MEMBERSHIP: &str = r"
const kept := fn(value: $M($A)) -> M(A)
requires M: Mappable
{
    return value.map(fn(item) item);
};

const Lift := fn(M: fn(T: type) -> type, A: type) -> type {
    return M(A);
};

const mappable_probe := fn(M: fn(T: type) -> type) -> u32
requires M: Mappable
{
    return 0;
};
";

/// One entry of a membership program: a function passing a value of a type to `kept`, or a probe of a constructor.
enum MembershipUse {
    Kept(&'static str),
    Probe(&'static str),
}

/// `CONSTRUCTOR_SHAPE` and `CONSTRUCTOR_MEMBERSHIP` with one declaration per entry of `uses`.
fn constructor_membership_program(uses: &[MembershipUse]) -> String {
    let mut program = [CONSTRUCTOR_SHAPE, CONSTRUCTOR_MEMBERSHIP].concat();
    for (index, used) in uses.iter().enumerate() {
        let declaration = match used {
            MembershipUse::Kept(applied) => {
                format!("\nconst step{index} := fn(value: {applied}) -> {applied} {{\n    return kept(value);\n}};\n")
            }
            MembershipUse::Probe(constructor) => format!("\nconst PROBE{index} := mappable_probe({constructor});\n"),
        };
        program.push_str(&declaration);
    }
    program
}

#[test]
fn r373_membership_memoized_per_constructor_and_fixed_arguments() {
    use MembershipUse::{Kept, Probe};
    let executions = |uses: &[MembershipUse], what: &str| {
        let (code, diagnostics, executions) = shape_membership_queries(&constructor_membership_program(uses));
        assert_eq!((code, diagnostics), (0, 0), "{what} checks");
        executions
    };
    let one = executions(&[Kept("Tagged(u32, u8)")], "`Tagged(_, u8)` meeting `Mappable`");
    assert!(one > 0, "the call asks the membership query: {one} executions");
    let same = executions(&[Kept("Tagged(u32, u8)"), Kept("Tagged(u32, u8)")], "two uses of `Tagged(u32, u8)`");
    assert_eq!(same, one, "a second use of the same type is a memo hit");
    let applied = executions(&[Kept("Tagged(u32, u8)"), Kept("Tagged(u64, u8)")], "`Tagged(u64, u8)` beside it");
    assert_eq!(applied, one, "the key is the constructor and its fixed arguments, never the applied type");
    let two = executions(&[Kept("Tagged(u32, u8)"), Kept("Tagged(u32, u16)")], "`Tagged(_, u16)` beside it");
    assert_eq!(two, one + 1, "`Tagged(_, u8)` and `Tagged(_, u16)` are two keys");
    let boxed = executions(&[Kept("Box(u32)")], "`Box(_)` meeting `Mappable`");
    let lifted = executions(&[Kept("Box(u32)"), Probe("Lift(Box, _)")], "`Lift(Box, _)` beside it");
    assert_eq!(lifted, boxed, "`Lift(Box, _)` is `Box`'s key, since what `Lift` returns has `meta.generic` `Box`");
}
