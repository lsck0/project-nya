//! Shapes, R-223: what a type needs to meet one, by its fields, functions, operators and constants, a shape that
//! includes others, and the error that names the first part missing.

use std::path::Path;

use harness::sim::{Platform, Seed};

use super::super::check::{check_run, codes_and_lines, platform_with_std};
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
        "{CONTAINERS}const main := fn(countdown: *Countdown, ruler: *Ruler) {{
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
            "{holder}const main := fn(item: {written}) {{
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
            "{CONTAINERS}const main := fn(bare: *Bare, wrong: *Wrong, countdown: *Countdown) {{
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
