//! Names of files, types and blocks as one scope each: what a body's names find first, cycles and chains of
//! declarations, and names or symbols declared twice.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;

use frontend::check::NEEDS_MAX;
use harness::jobs;
use harness::jobs::ThreadExecutor;
use harness::sim::Seed;

use crate::lines::line_of;

use super::super::check::{
    CYCLE_MAIN, SOURCE_PATH, check_path, check_run, check_source, codes_and_lines, diagnostic_text, platform_with_std,
    position, primary_line, primary_site, primary_span, project_check,
};
use super::names::{errors, one_error, places};

/// A local may take a name the prelude gives every file, R-210: inside its block the name is the local's.
#[test]
fn a_local_may_take_a_name_of_the_prelude() {
    let clean = [
        "const f := fn() -> u8 { let String: u8 = 1; return String; };",
        "const f := fn() -> u8 { let mut void: u8 = 1; void = 2; return void; };",
        "const f := fn(PRECEDENCE: u8) -> u8 { return PRECEDENCE; };",
        "const f := fn() -> String { { let String: u8 = 1; } let text: String = \"x\"; return text; };",
        "const f := fn() -> u8 {\n    let String: u8 = 1;\n    const g := fn() -> u8 { let text: String = \"x\"; return 2; };\n    \
         return String;\n};",
    ];
    for text in clean {
        assert_eq!(errors(&format!("scope main;\n{text}\n")), [], "{text}");
    }
    // What stays an error: a declaration of a file or a body, one of the language's own types, and the rest of R-210.
    let refused = [
        "const String := 4;",
        "const f := fn() -> u8 { const String: u8 = 1; return String; };",
        "const f := fn() -> u8 { let u32: u8 = 1; return u32; };",
        "const f := fn(u32: u8) -> u8 { return u32; };",
        "const f := fn() { let String: u8 = 1; let String: u8 = 2; };",
        "const f := fn() { let mut String: u8 = 1; { let String: u8 = 2; } };",
        "const f := fn() { let String: u8 = 1; { const String: u8 = 2; } };",
    ];
    for text in refused {
        assert_eq!(errors(&format!("scope main;\n{text}\n")), [("N0030".to_owned(), 2)], "{text}");
    }
}

/// Where a local has taken a prelude's name, a type or a constant that names it means the local, each one error naming
/// both places.
#[test]
fn a_local_with_a_prelude_s_name_is_what_its_block_names() {
    let cases = [
        ("    let other: String = \"x\";\n", 4),
        ("    let other: *String = \"x\";\n", 4),
        ("    const other := String;\n", 4),
        ("    { let inner: u8 = 1; const other := String; }\n", 4),
    ];
    for (line, at) in cases {
        let source = format!("scope main;\nconst f := fn() {{\n    let String: u8 = 1;\n{line}}};\n");
        let wanted = vec![(at, "String".to_owned()), (3, "String".to_owned())];
        assert_eq!(one_error(&source), ("N0017".to_owned(), wanted), "{line}");
    }
    let typed = "scope main;\nconst f := fn() {\n    let String: u8 = 1;\n    const other: u8 = String;\n};\n";
    assert_eq!(errors(typed), [("N0017".to_owned(), 4)]);
}

/// A constant of a body is checked on its own, and still every name it writes outside a function's body means the local.
#[test]
fn a_body_constant_s_type_signature_and_value_see_the_locals_of_the_block() {
    let forms = [
        "const other: NAME = \"x\";",
        "const other: NAME = 1;",
        "const other: *NAME = 1;",
        "const other := struct { s: NAME; };",
        "const other := struct { s: *NAME; };",
        "const other := struct { s: fn(NAME) -> u8; };",
        "const other := union { a: NAME; };",
        "const other := fn() -> NAME { return 1; };",
        "const other := fn(value: NAME) { };",
        "const other := fn(value: fn() -> NAME) { };",
        "const other := NAME;",
        "const other := NAME.x;",
        "const other: u8 = NAME.x;",
        "const other: NAME.x = 1;",
        "const .{ other } := NAME;",
    ];
    for name in ["String", "size"] {
        for form in forms {
            let line = form.replace("NAME", name);
            for source in [
                format!("scope main;\nconst f := fn() {{\n    let {name}: u8 = 1;\n    {line}\n}};\n"),
                format!("scope main;\nconst f := fn(\n    {name}: u8) {{\n    {{ {line} }}\n}};\n"),
            ] {
                let wanted = vec![(4, name.to_owned()), (3, name.to_owned())];
                assert_eq!(one_error(&source), ("N0017".to_owned(), wanted), "{line}");
            }
        }
    }
    // Each place that names the local is an error beside every other mistake of the constant, R-142.
    let source = "scope main;\nconst f := fn(String: u8) {\n    const P := struct {\n        a: String;\n        \
        b: missing;\n        c: String;\n    };\n};\n";
    let wanted = [("N0017", 4), ("N0008", 5), ("N0017", 6)].map(|(code, line)| (code.to_owned(), line));
    assert_eq!(errors(source), wanted);
    for name in ["String", "size"] {
        let errors = |body: &str| {
            let body = body.replace("NAME", name);
            let source = format!("scope main;\nconst f := fn(NAME: u8) {{\n{body}\n}};\n").replace("NAME", name);
            let found = errors(&source);
            found.into_iter().map(|(code, line)| format!("{code}:{line}")).collect::<Vec<_>>().join(" ")
        };
        let independent = [
            (
                "const g := fn(a: NAME) -> u8 {\nlet q: u8 = 300;\nmissing();\nreturn gone; };",
                "N0017:3 N0010:4 N0008:5 N0008:6",
            ),
            ("const c: Missing =\nNAME;", "N0008:3 N0017:4"),
            ("const A := struct { b: B;\ns: NAME; };\nconst B := struct { a: A; };", "N0041:3 N0017:4"),
        ];
        for (body, wanted) in independent {
            assert_eq!(errors(body), wanted, "{name}: {body}");
        }
        // What uses the constant sees an error type and says nothing more.
        for uses in [
            "const c := NAME; let y: u32 = c; let z: c = 1; const d: u8 = c; const e := struct { c: c; };",
            "const c: NAME = \"x\"; let y: u8 = c;",
            "const c := struct { s: NAME; }; let p: c = .{ s = 1 }; let y: u8 = p.s;",
            "const g := fn() -> NAME { return 1; }; let y: u8 = g();",
            "const h := fn(a: NAME) { let y: u8 = a; }; h(1); h(\"x\");",
            "const NAME.x := 1;",
            "const NAME.f := fn() { };",
        ] {
            assert_eq!(errors(uses), "N0017:3", "{name}: {uses}");
        }
    }
    // A name of a pattern is a local of its `case` alone, and one bound after the constant is none it sees.
    let cases = "scope main;\nconst f := fn(value: u8) {\n    switch value {\n        case 1: { const c: String = \"x\"; };\n        \
        case String: { const c: String = \"x\"; };\n        case _: { };\n    }\n    \
        const d: String = \"x\";\n    let String: u8 = 1;\n};\n";
    assert_eq!(errors(cases), [("N0017".to_owned(), 5)]);
    // Out of the local's block, and in a file, the name is the prelude's.
    let clean = "scope main;\nconst P := struct { s: String; };\nconst f := fn() {\n    { let String: u8 = 1; }\n    \
        const other: String = \"x\";\n};\n";
    assert_eq!(errors(clean), []);
}

#[test]
fn a_name_taken_from_the_language_is_one_error_however_often_it_is_used() {
    for name in ["u32", "String"] {
        let source = format!(
            "scope main;\nconst {name} := 4;\nconst f := fn(a: {name}) -> {name} {{ let b: {name} = a; return b; }};\n"
        );
        assert_eq!(errors(&source), [("N0030".to_owned(), 2)], "{name}");
    }
}

/// Declarations in a row, the first `first` and each after it naming the one before by `next`.
fn chain(links: usize, first: &str, next: impl Fn(String) -> String) -> String {
    let mut source = format!("scope main;\n\nconst c000000{first};\n");
    for link in 1..=links {
        source.push_str(&format!("const c{link:06}{};\n", next(format!("c{:06}", link - 1))));
    }
    source
}

type LinkForm = (&'static str, &'static str, fn(String) -> String);

/// An alias, a typed constant, and a struct holding the one before by value, as a field or as a tuple's part.
const LINK_FORMS: &[LinkForm] = &[
    ("alias", " := 7", |before| format!(" := {before}")),
    ("typed constant", ": u8 = 7", |before| format!(": u8 = {before}")),
    ("operator", ": u64 = 7", |before| format!(": u64 = {before} + 1")),
    ("untyped operator", " := 7", |before| format!(" := 1 + {before}")),
    ("operator over a typed one", ": u64 = 7", |before| format!(" := {before} + 1")),
    ("pointer", ": u8 = 7", |before| format!(" := &{before}")),
    ("choice", ": u8 = 7", |before| format!(" := if true {{ {before} }} else {{ {before} }}")),
    ("struct", " := struct { value: u8; }", |before| format!(" := struct {{ held: {before}; }}")),
    ("tuple", " := struct { value: u8; }", |before| format!(" := struct {{ held: (u8, {before}); }}")),
    ("function type", " := fn(u8) -> u8", |before| format!(" := fn({before}) -> u8")),
];

/// Values and types that name the constant before, and the error a short chain of each holds already: an item of a
/// number, a call of one, arrays of arrays past the depth a type may have, and a number where an array or a type goes.
const HEAD_FORMS: &[(LinkForm, &str)] = &[
    (("item", ": u8 = 7", |before| format!(" := {before}[0]")), "N0015"),
    (("call", ": u8 = 7", |before| format!(" := {before}(u8)")), "N0017"),
    (("array of the type before", " := u8[1]", |before| format!(" := {before}[1]")), "N0012"),
    (("count of a type", ": u64 = 1", |before| format!(": u8[{before}] = 5")), "N0009"),
    (("type of a constant", " := u8", |before| format!(": {before} = 1")), "N0017"),
];

/// The declarations of a program in the other order, so that the first one asked for needs all others.
fn reversed(source: &str) -> String {
    let (head, declarations) = source.split_once("\n\n").expect("a blank line follows the scope line");
    let declarations: Vec<&str> = declarations.lines().rev().collect();
    format!("{head}\n\n{}\n", declarations.join("\n"))
}

/// Values that name the constant before inside a type, as a constructor's argument or a function type's parameter, and
/// the errors a long chain of each holds.
const INNER_FORMS: &[(LinkForm, &[&str])] = &[
    (("argument", " := u8", |before| format!(" := Slice({before})")), &["N0043", "N0012"]),
    (("pointer in an argument", " := *u8", |before| format!(" := Slice(*{before})")), &["N0043", "N0012"]),
    (("parameter", " := u8", |before| format!(" := fn({before}) -> u8")), &["N0043"]),
    (("count of a declared type", ": u64 = 1", |before| format!(": u8[{before}] = .{{}}")), &["N0043"]),
    (("operator in a declared type", ": u64 = 1", |before| format!(": u8[{before} + 1] = .{{}}")), &["N0043"]),
    (("call in a declared type", ": u64 = 1", |before| format!(": u8[{before}()] = .{{}}")), &["N0043"]),
];

/// Values that name the constant before as an array's count, which nothing takes from a type until P3.
const COUNT_LINK_FORMS: &[LinkForm] = &[
    ("count", ": u64 = 7", |before| format!(" := u8[{before}]")),
    ("operator in a count", " := 7", |before| format!(" := u8[{before} + 1]")),
    ("count in a parameter", ": u64 = 7", |before| format!(" := fn(given: u8[{before}]) {{ }}")),
    ("count in a result", ": u64 = 7", |before| format!(" := fn() -> u8[{before}] {{ return .{{}}; }}")),
    ("count in a struct", ": u64 = 7", |before| format!(" := struct {{ held: u8[{before}]; }}")),
    ("count in a union", ": u64 = 7", |before| format!(" := union {{ held: u8[{before}]; none; }}")),
    ("value of an enum", ": u64 = 7", |before| format!(" := enum {{ a = {before}; }}")),
];

/// Written from its end, a chain is asked for by the one link that needs all others, on the stack a compiler's thread has.
#[test]
fn a_chain_written_from_its_end_is_too_long_and_never_takes_the_stack() {
    let too_long = "N0043";
    let links = LINK_FORMS.iter().map(|&form| (form, 6_000, vec![too_long]));
    // Unbounded, a link of these takes about 7 KiB of a worker's 64 MiB.
    let heads = HEAD_FORMS.iter().map(|&(form, own_error)| (form, 20_000, vec![too_long, own_error]));
    let form_check = |((form, first, next), count, wanted): (LinkForm, usize, Vec<&str>)| {
        let found = errors(&reversed(&chain(count, first, next)));
        let codes: Vec<&str> = found.iter().map(|(code, _)| code.as_str()).collect();
        assert_eq!(codes, wanted, "{form}: {found:?}");
    };
    let inner = INNER_FORMS.iter().map(|&(form, wanted)| (form, 20_000, wanted.to_vec()));
    for checked in jobs::map(&ThreadExecutor::new(4), links.chain(heads).chain(inner).collect(), Arc::new(form_check)) {
        checked.unwrap_or_else(|panic| panic!("{panic:?}"));
    }
}

/// What a named type needs may hold a form of a later phase, which leaves out that type alone, R-142.
#[test]
fn a_function_naming_a_type_that_needs_a_later_phase_keeps_its_own_errors() {
    let source = "scope main;\n\nconst P := Slice(*Row);\nconst Row := struct { id: Holder(u8); };\n\
                  const Holder := struct(T: type) { v: T[]; };\nconst main := fn(id: P, b: gone) {};\n";
    let found = errors(source);
    let codes: Vec<&str> = found.iter().map(|(code, _)| code.as_str()).collect();
    assert_eq!(codes, ["N0008"], "{found:?}");
}

/// A form of a later phase elsewhere in the program hides no long row, whose reading would take the stack.
#[test]
fn a_chain_beside_a_form_of_a_later_phase_is_too_long_and_never_takes_the_stack() {
    let form_check = |((form, first, next), own_error): (LinkForm, &str)| {
        let later_phase = "const Row := struct { id: Holder(u8); };\nconst Holder := struct(T: type) { v: T[]; };\n";
        let found = errors(&(reversed(&chain(20_000, first, next)) + later_phase));
        let codes: Vec<&str> = found.iter().map(|(code, _)| code.as_str()).collect();
        assert_eq!(codes, ["N0043", own_error], "{form}: {found:?}");
    };
    for checked in jobs::map(&ThreadExecutor::new(3), HEAD_FORMS.to_vec(), Arc::new(form_check)) {
        checked.unwrap_or_else(|panic| panic!("{panic:?}"));
    }
}

#[test]
fn a_cycle_beside_a_form_of_a_later_phase_is_one_error_that_names_its_steps() {
    let of_itself = "`Row` needs itself to be computed: `Row` needs `Row`";
    let of_three = "`A` needs itself to be computed: `A` needs `B`, `B` needs `C`, `C` needs `A`";
    let ring =
        "const A := struct { b: B; };\nconst B := struct { c: C; id: Holder(u8); };\nconst C := struct { a: A; };";
    let rows = [
        ("const Row := struct { h: Row; id: Holder(u8); };", of_itself),
        ("const Row := struct { h: ?Row; id: Holder(u8); };", of_itself),
        ("const Row := struct { h: Row[1]; id: Holder(u8); };", of_itself),
        ("const Row := union { a: Row; b: Holder(u8); };", of_itself),
        ("const Row := struct { h: Pair(Row); };\nconst Pair := struct(T: type) { v: T; id: Holder(T); };", of_itself),
        (ring, of_three),
    ];
    for (declarations, message) in rows {
        let source = format!("scope main;\n{declarations}\nconst Holder := struct(T: type) {{ v: T[]; }};\n");
        let (_, _, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
        let messages: Vec<&serde_json::Value> = diagnostics.iter().map(|diagnostic| &diagnostic["message"]).collect();
        assert_eq!(messages, [message], "{declarations}");
    }
}

/// The search for needs reads what a generic holds from its syntax: its signature asks for that search again. The type
/// holds itself where the constant names it by value, and not where that names a pointer to it, R-198.
#[test]
fn a_generic_type_that_a_constant_leads_back_to_is_a_cycle_and_no_internal_error() {
    let message = "`Row` needs itself to be computed: `Row` needs `L`, `L` needs `Row`";
    for (constant, wanted) in [("Slice(*Row(u8))", vec![]), ("*Row(u8)", vec![]), ("Row(u8)[2]", vec![message])] {
        for later_phase in ["", " id: Holder(u8);"] {
            let source = format!(
                "scope main;\nconst L := {constant};\nconst Row := struct(X: type) {{ h: L;{later_phase} }};\n\
                 const Z := struct {{ r: Row(u8); }};\nconst Holder := struct(T: type) {{ v: T[]; }};\n"
            );
            let (_, _, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
            let messages: Vec<&serde_json::Value> = diagnostics.iter().map(|found| &found["message"]).collect();
            assert_eq!(messages, wanted, "{constant}{later_phase}");
        }
    }
}

#[test]
fn a_generic_type_over_a_long_row_of_counts_is_accepted_in_either_order() {
    let uses = "const Row := struct(X: type) { x: X; h: u8[c40]; };\nconst Z := struct { r: Row(u8); };\n";
    let row = (1..=40).map(|link| format!("const c{link}: u64 = c{};\n", link - 1)).collect::<String>();
    let source = format!("scope main;\n\nconst c0: u64 = 1;\n{row}{uses}");
    assert_eq!(errors(&source), []);
    assert_eq!(errors(&reversed(&source)), []);
}

/// A pointer's layout needs no pointee layout, R-198, so a type's count may be the size of a pointer to it, whether the
/// constant writes its type or not. The type itself in that place is a circle.
#[test]
fn a_count_from_the_size_of_a_pointer_to_its_own_type_is_no_circle() {
    let types = [
        ("const S := struct { v: u8[d]; };", "S"),
        ("const S := struct { v: ?*u8[d]; };", "S"),
        ("const S := enum u8 { a = d; };", "S"),
        ("const S := union { a: u8[d]; b: u8; };", "S"),
        ("const G := struct(T: type) { v: u8[d]; t: T; };", "G(u8)"),
        ("const S := struct { v: u8[d]; };\nconst Other := S;", "Other"),
    ];
    let accepted =
        ["size_of(*{})", "align_of(*{})", "size_of(?*{})", "size_of((*{}, u8))", "size_of(*{}[4])", "size_of(Box({}))"];
    let refused = [
        "size_of({})",
        "align_of({})",
        "size_of(?{})",
        "size_of(({}, u8))",
        "size_of({}[4])",
        "size_of({}) + meta.size_of(*{})",
    ];
    for (declared, named) in types {
        for constant in ["const d := {};", "const d: u64 = {};", "const e := {};\nconst d := e;"] {
            let codes_of = |call: &str| -> [Vec<String>; 2] {
                let constant = constant.replace("{}", &format!("meta.{}", call.replace("{}", named)));
                let source = format!(
                    "scope main;\n\nconst meta := scope \"std/meta\";\n{declared}\n{constant}\n\
                     const Box := struct(T: type) {{ v: ?*T; }};\n"
                );
                [errors(&source), errors(&reversed(&source))]
                    .map(|found| found.into_iter().map(|(code, _)| code).collect())
            };
            let (none, one): (Vec<String>, Vec<String>) = (Vec::new(), vec!["N0041".to_owned()]);
            for call in accepted {
                assert_eq!(codes_of(call), [none.clone(), none.clone()], "{declared} {constant} {call}");
            }
            for call in refused {
                assert_eq!(codes_of(call), [one.clone(), one.clone()], "{declared} {constant} {call}");
            }
        }
    }
    let size = "scope main;\n\nconst meta := scope \"std/meta\";\nconst S := struct { v: u8[d]; };\n\
        const d := meta.size_of(*S);\nconst main := fn() {\n    let sized: u8[8] = u8[d].{};\n};\n";
    assert_eq!(errors(size), []);
    // The argument of the outer call is that of the inner one.
    let within = "scope main;\n\nconst meta := scope \"std/meta\";\nconst S := struct { v: u8[d]; };\n\
        const same := fn(value: u64) -> u64 {\n    return value;\n};\nconst d := same(meta.size_of(S));\n";
    assert_eq!(errors(within), [("N0041".to_owned(), 4)]);
    // Which layouts a function with a body needs of the types it is given is known once it runs.
    for (body, wanted) in [("meta.size_of(*T)", 0), ("3", 0), ("meta.size_of(T)", 1)] {
        for constant in ["const d :=", "const d: u64 ="] {
            let source = format!(
                "scope main;\n\nconst meta := scope \"std/meta\";\nconst S := struct {{ v: u8[d]; }};\n\
                 const asked := fn(T: type) -> u64 {{ return {body}; }};\n{constant} asked(S);\n"
            );
            for source in [reversed(&source), source] {
                let codes: BTreeSet<String> = errors(&source).into_iter().map(|(code, _)| code).collect();
                assert_eq!(codes, ["N0041".to_owned()][..wanted].iter().cloned().collect(), "{constant} {body}");
            }
        }
    }
    // No link needs the one before, so the row has no length.
    let row = chain(2_000, ": u64 = 1", |before| {
        format!(" := meta.size_of(*S{before}); const S{before} := struct {{ held: u8[{before}]; }}")
    });
    for source in [reversed(&row), row] {
        let source = source.replace("scope main;\n", "scope main;\nconst meta := scope \"std/meta\";\n");
        assert_eq!(errors(&source), []);
    }
}

/// A constant whose value is a type is a name for it, so what stands behind `*`, in a slice, in a function's type or in
/// an argument that a generic holds no value of needs no layout under that name either, R-198. By value it is the type,
/// and a count is needed wherever it stands.
#[test]
fn a_constant_that_names_a_type_is_needed_as_the_type_is() {
    const BEHIND: &[&str] =
        &["*X", "?*X", "*X[2]", "X[]", "(*X, u8)", "*(X, u8)", "Box(X)", "fn(value: *X) -> u8", "fn(value: X) -> u8"];
    const BY_VALUE: &[&str] = &["X", "?X", "X[2]", "(X, u8)", "Keep(X)"];
    const STRUCT: &str = "const Node := struct { value: u8; next: {}; };";
    const UNION: &str = "const Node := union { none; next: {}; };";
    const GENERIC: &str = "const Node := struct(T: type) { value: T; next: {}; };";
    const GENERIC_UNION: &str = "const Node := union(T: type) { leaf: T; next: {}; };";
    let holds_node = [
        ("const X := Node(u8);", &[GENERIC, GENERIC_UNION]),
        ("const X := Node[2];", &[STRUCT, UNION]),
        ("const X := ?Node;", &[STRUCT, UNION]),
        ("const X := Keep(Node);", &[STRUCT, UNION]),
        ("const X := Y[2];\nconst Y := ?Node;", &[STRUCT, UNION]),
    ];
    let holds_none = [
        ("const X := *Node;", &[STRUCT, UNION]),
        ("const X := ?*Node(u8);", &[GENERIC, GENERIC_UNION]),
        ("const X := Box(Node);", &[STRUCT, UNION]),
        ("const X := *Y;\nconst Y := Node[2];", &[STRUCT, UNION]),
    ];
    let around = "const meta := scope \"std/meta\";\nconst Box := struct(T: type) { start: ?*T; count: u64; };\n\
                  const Keep := struct(T: type) { value: T; };";
    let codes_of = |declarations: &str| -> [Vec<String>; 2] {
        let source = format!("scope main;\n\n{declarations}\n{around}\n");
        [errors(&source), errors(&reversed(&source))].map(|found| found.into_iter().map(|(code, _)| code).collect())
    };
    let accepted: [Vec<String>; 2] = Default::default();
    let refused = [vec!["N0041".to_owned()], vec!["N0041".to_owned()]];
    for (constant, nodes) in holds_node {
        for node in nodes {
            for written in BEHIND {
                assert_eq!(codes_of(&format!("{constant}\n{}", node.replace("{}", written))), accepted, "{written}");
            }
            for written in BY_VALUE {
                assert_eq!(codes_of(&format!("{constant}\n{}", node.replace("{}", written))), refused, "{written}");
            }
        }
    }
    for (constant, nodes) in holds_none {
        for (node, written) in nodes.iter().flat_map(|node| BEHIND.iter().chain(BY_VALUE).map(move |held| (node, held)))
        {
            assert_eq!(codes_of(&format!("{constant}\n{}", node.replace("{}", written))), accepted, "{written}");
        }
    }
    // A count behind the pointer, in the type itself and in the constant that names it.
    for (constant, written) in [("const X := Node[2];", "*u8[d]"), ("const X := Node[d];", "?*X")] {
        for (size, wanted) in [("Node", &refused), ("X", &refused), ("*X", &accepted), ("Box(X)", &accepted)] {
            let is_own = constant.contains("[d]") && size != "Node";
            let declarations =
                format!("{constant}\n{}\nconst d := meta.size_of({size});", STRUCT.replace("{}", written));
            // The count of `X` is the size of what names it, whatever stands before.
            let wanted = if is_own { &refused } else { wanted };
            // `X` and `Node` may each be the start of a circle through `d`.
            let codes = codes_of(&declarations).map(|mut codes| {
                codes.dedup();
                codes
            });
            assert_eq!(&codes, wanted, "{declarations}");
        }
    }
    assert_eq!(codes_of("const X := *Y;\nconst Y := *X;"), refused);
}

/// The same where the constant and the type stand in two files.
#[test]
fn a_constant_that_names_a_type_of_another_file_is_needed_as_the_type_is() {
    for (written, wanted) in [("?*parts.List", vec![]), ("parts.List[2]", vec!["N0041"])] {
        let main = format!(
            "scope main;\n\nconst parts := scope \"parts\";\n\
             pub const Node := struct(T: type) {{ value: T; next: {written}; }};\n"
        );
        let parts = "scope parts;\n\nconst main := scope \"main\";\npub const List := main.Node(u8);\n";
        let (_, found) = project_check(&[("main.nl", &main), ("parts.nl", parts)]);
        let codes: Vec<&str> = found.iter().filter_map(|error| error["code"].as_str()).collect();
        assert_eq!(codes, wanted, "{written}");
    }
}

/// Each link holds the one before it in a storage: two structs that do so are a cycle and a long row is too long.
#[test]
fn types_held_in_a_storage_count_among_the_needs() {
    let itself = "scope main;\nconst meta := scope \"std/meta\";\nconst Row := struct { h: meta.storage(Row, 2); };\n";
    assert_eq!(errors(itself), [("N0041".to_owned(), 3)]);
    let each_other = "scope main;\nconst A := struct { h: Array(B, 2); };\nconst B := struct { h: Array(A, 3); };\n";
    assert_eq!(errors(each_other), [("N0041".to_owned(), 2)]);
    let links = (1..=300).map(|link| format!("const c{link} := struct {{ h: Array(c{}, 1); }};\n", link - 1));
    let row = format!("scope main;\n\nconst c0 := struct {{ v: u8; }};\n{}", links.collect::<String>());
    for source in [reversed(&row), row] {
        let codes: Vec<String> = errors(&source).into_iter().map(|(code, _)| code).collect();
        assert_eq!(codes, ["N0043"]);
    }
}

/// A generic holds an argument by value or not through the generics it holds, however these name each other.
#[test]
fn a_generic_type_holds_an_argument_through_other_generics() {
    let rows = [
        ("const A := struct(T: type) { b: B(T); };\nconst B := struct(U: type) { u: ?U; };", true),
        ("const A := struct(T: type) { b: B(T); };\nconst B := struct(U: type) { u: *U; };", false),
        ("const A := struct(T: type) { b: B(u8, T); };\nconst B := struct(U: type, V: type) { u: *U; v: V; };", true),
        ("const A := struct(T: type) { b: B(T, u8); };\nconst B := struct(U: type, V: type) { u: *U; v: V; };", false),
        ("const A := struct(T: type) { b: *B(T); };\nconst B := struct(U: type) { a: A(U); u: U; };", false),
    ];
    // `meta.storage` writes no members and holds the values it is room for.
    let of_storage = [
        ("const A := struct(T: type) { h: meta.storage(T, 2); };", true),
        ("const A := struct(T: type) { h: Array(T, 2); };", true),
        ("const A := struct(T: type) { h: (u8, meta.storage(T[2], 2)); };", true),
        ("const room := meta.storage;\nconst A := struct(T: type) { h: room(T, 2); };", true),
        ("const A := struct(T: type) { h: Array(*T, 2); };", false),
    ];
    for (generics, is_held) in rows.into_iter().chain(of_storage) {
        let found = errors(&format!(
            "scope main;\nconst Z := struct {{ a: A(Z); }};\nconst meta := scope \"std/meta\";\n{generics}\n"
        ));
        let expected = if is_held { vec![("N0041".to_owned(), 2)] } else { Vec::new() };
        assert_eq!(found, expected, "{generics}");
    }
}

#[test]
fn a_chain_of_counts_written_from_its_end_never_takes_the_stack() {
    let form_check = |(form, first, next): LinkForm| {
        let source = reversed(&chain(20_000, first, next));
        let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
        assert_eq!((code, diagnostics.len()), (2, 0), "{form}: {diagnostics:?}");
    };
    for checked in jobs::map(&ThreadExecutor::new(2), COUNT_LINK_FORMS.to_vec(), Arc::new(form_check)) {
        checked.unwrap_or_else(|panic| panic!("{panic:?}"));
    }
}

/// A constant that takes the size of a type whose counts name the constant before: the type's own size needs them or
/// not, each step is one need of the row, in either order of its lines.
#[test]
fn a_chain_of_sizes_of_types_counts_the_types_among_its_needs() {
    let held = [
        "struct { held: u8[BEFORE]; }",
        "struct { held: *u8[BEFORE]; }",
        "union { held: u8[BEFORE]; none; }",
        "enum u8 { a = BEFORE; }",
    ];
    let held_check = |held: &'static str| {
        let next = |before: String| {
            let declared = held.replace("BEFORE", &before);
            format!(" := meta.size_of(S{before}); const S{before} := {declared}")
        };
        for (count, wanted) in [(100, vec![]), (200, vec!["N0043"]), (20_000, vec!["N0043"])] {
            let forwards = chain(count, ": u64 = 1", next);
            for source in [reversed(&forwards), forwards] {
                let source = source.replace("scope main;\n", "scope main;\nconst meta := scope \"std/meta\";\n");
                let found = errors(&source);
                let codes: Vec<&str> = found.iter().map(|(code, _)| code.as_str()).collect();
                assert_eq!(codes, wanted, "{held}, {count}: {found:?}");
            }
        }
        let cycle = format!(
            "scope main;\nconst meta := scope \"std/meta\";\nconst c := meta.size_of(S);\nconst S := {};\n",
            held.replace("BEFORE", "c")
        );
        assert_eq!(errors(&cycle), [("N0041".to_owned(), 4)], "{held}");
    };
    for checked in jobs::map(&ThreadExecutor::new(4), held.to_vec(), Arc::new(held_check)) {
        checked.unwrap_or_else(|panic| panic!("{panic:?}"));
    }
}

/// Values without a declared type that name the constant before through what they read: the type of an array, the
/// result and the parameter of a function and the field of a type. One with a declared type reads its array too.
const READ_FORMS: &[(&str, &str)] = &[
    ("array", ":= a{i}.count; const a{i}: u8[c{before}] = .{};"),
    ("array read by a typed constant", ": u64 = a{i}.count; const a{i}: u8[c{before}] = .{};"),
    ("result", ":= g{i}().count; const g{i} := fn() -> u8[c{before}] { return .{}; };"),
    ("parameter", ":= g{i}(.{}); const g{i} := fn(a: u8[c{before}]) -> u64 { return 1; };"),
    ("field", ":= q{i}.v.count; const q{i}: S{i} = .{ v = .{} }; const S{i} := struct { v: u8[c{before}]; };"),
];

/// Each link of these is two needs, so 129 are too long in either order, and no reader of the first one too far adds
/// an error of its own, R-142.
#[test]
fn a_chain_of_counts_read_from_values_is_one_error_and_never_takes_the_stack() {
    let form_check = |(form, link): (&str, &str)| {
        for (count, wanted) in [(127, vec![]), (130, vec!["N0043"]), (300, vec!["N0043"]), (20_000, vec!["N0043"])] {
            let link_text = |index: usize| {
                let link = link.replace("{i}", &index.to_string()).replace("{before}", &(index - 1).to_string());
                format!("const c{index} {link}\n")
            };
            let links: String = (1..=count).map(link_text).collect();
            let forwards = format!("scope main;\n\nconst c0: u64 = 1;\n{links}");
            for source in [reversed(&forwards), forwards] {
                let found = errors(&source);
                let codes: Vec<&str> = found.iter().map(|(code, _)| code.as_str()).collect();
                assert_eq!(codes, wanted, "{form}, {count}: {found:?}");
            }
        }
    };
    for checked in jobs::map(&ThreadExecutor::new(4), READ_FORMS.to_vec(), Arc::new(form_check)) {
        checked.unwrap_or_else(|panic| panic!("{panic:?}"));
    }
}

/// A type's own compile time parameter is none of the file's constants, whose need of the type is no cycle, R-198: that
/// it takes the constant's name, R-210, is the one error.
#[test]
fn a_type_s_parameter_is_not_the_file_s_constant_of_its_name() {
    for (parameter, argument, held) in [
        ("N: u64", "4", "struct(PARAMETER) { v: u8[N]; }"),
        ("N: u64", "4", "struct(PARAMETER) { v: *u8[N]; }"),
        ("N: u64", "4", "union(PARAMETER) { v: u8[N]; none; }"),
        ("N: type", "u8", "struct(PARAMETER) { v: N; }"),
        ("N: type", "u8", "struct(PARAMETER) { v: *N; }"),
        ("N: type", "u8", "struct(PARAMETER) { v: Inner(N); }"),
        ("N: u64", "4", "struct(PARAMETER) { v: Sized(N); }"),
    ] {
        let source = format!(
            "scope main;\nconst meta := scope \"std/meta\";\nconst N := meta.size_of(Buffer({argument}));\n\
            const Buffer := {};\nconst Inner := struct(T: type) {{ v: T; }};\n\
            const Sized := struct(count: u64) {{ v: u8[count]; }};\n",
            held.replace("PARAMETER", parameter)
        );
        let (parameter, constant) = ((4, "N".to_owned()), (3, "N".to_owned()));
        assert_eq!(one_error(&source), ("N0030".to_owned(), vec![parameter, constant]), "{held}");
    }
}

/// The search for a long row reads the types and the functions of the whole program while a signature waits for it, and
/// that signature may be one of theirs: it asks for none.
#[test]
fn a_signature_that_names_a_long_row_is_not_asked_for_by_the_search_for_it() {
    let row = chain(300, ": u64 = 1", |before| format!(" := {before} + 0"));
    for declarations in [
        "const Buffer := struct(N: u64) { v: u8[LAST]; };\nconst T := struct { b: Buffer(4); };\n",
        "const Buffer := struct(U: type) { p: *Inner(U); v: u8[LAST]; };\n\
            const Inner := struct(U: type) { b: Buffer(*U); v: U; };\nconst T := struct { b: Inner(u8); };\n",
        "const f := fn() -> u8[LAST] { const X: u8[K] = .{}; return .{}; };\nconst K: u64 = 3;\n",
        "const f := fn(a: $T) -> u8[LAST] { const Y := struct { v: Z; w: T; }; return .{}; };\n\
            const Z := struct { v: u8; };\n",
        "const E := enum { a = LAST; b = 2; };\nconst x := E.b;\nconst y := x;\n",
    ] {
        let found = errors(&(row.clone() + &declarations.replace("LAST", "c000300")));
        let codes: Vec<&str> = found.iter().map(|(code, _)| code.as_str()).collect();
        assert_eq!(codes, ["N0043"], "{declarations}: {found:?}");
    }
}

/// A row of enums that name a value of the one before, which waits for P3, takes no stack at any length.
#[test]
fn a_chain_of_enum_values_never_takes_the_stack() {
    let source = chain(20_000, " := enum { a = 1; }", |before| format!(" := enum {{ a = {before}.a; }}"));
    for source in [reversed(&source), source] {
        let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
        assert_eq!((code, diagnostics.len()), (2, 0), "{diagnostics:?}");
    }
}

/// Sizes of types beside a field of a later phase: the phase ends no search for the row, and a circle is its one error.
/// It runs on a worker, whose stack holds a row as long as one may be.
#[test]
fn a_chain_of_sizes_of_types_with_a_form_of_a_later_phase_ends_in_the_phase_or_its_circle() {
    let chain_check = |(first, wanted): (&str, (u8, usize))| {
        let head = "const Holder := struct(T: type) { v: T[]; };\nconst meta := scope \"std/meta\";\n";
        let mut source = format!("scope main;\n{head}");
        for index in (0..=2_000).rev() {
            let held = if index == 0 { first.to_owned() } else { format!("u8[c{}]", index - 1) };
            source.push_str(&format!(
                "const c{index} := meta.size_of(S{index});\nconst S{index} := struct {{ h: {held}; id: Holder(u8); }};\n"
            ));
        }
        let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
        assert_eq!((code, diagnostics.len()), wanted, "{first}: {diagnostics:?}");
        assert!(diagnostics.iter().all(|diagnostic| diagnostic["code"] == "N0041"), "{diagnostics:?}");
    };
    let forms = vec![("u8", (2, 0)), ("u8[c2000]", (1, 1))];
    for checked in jobs::map(&ThreadExecutor::new(2), forms, Arc::new(chain_check)) {
        checked.unwrap_or_else(|panic| panic!("{panic:?}"));
    }
}

/// The mistakes in a type are each reported, whether a length before them stands on a cycle or needs too much, R-142.
#[test]
fn a_type_written_after_a_cycle_or_a_long_chain_keeps_its_own_errors() {
    let of_a_constant = "scope main;\n\nconst A := u8[B][missing];\nconst B := A[0].count;\n";
    let of_a_struct = "scope main;\n\nconst S := struct { s: S; };\nconst A := S[missing];\n";
    for source in [of_a_constant, of_a_struct] {
        let cycle = errors(source);
        let codes: Vec<&str> = cycle.iter().map(|(code, _)| code.as_str()).collect();
        assert_eq!(codes, ["N0041", "N0008"], "{cycle:?}");
    }

    let past_the_limit = NEEDS_MAX + 1;
    let long = chain(past_the_limit, ": u64 = 1", |before| format!(": u64 = {before}"));
    let types =
        format!("const last := u8[c{past_the_limit:06}][missing];\nconst more := u8[c{past_the_limit:06}][gone];\n");
    let found = errors(&(long + &types));
    let codes: Vec<&str> = found.iter().map(|(code, _)| code.as_str()).collect();
    assert_eq!(codes, ["N0043", "N0008", "N0008"], "{found:?}");
}

/// On a worker's stack: a seed may ask the last link first.
#[test]
fn a_chain_of_declarations_past_the_limit_is_one_error_at_its_first_link_too_far() {
    let computed: LinkForm = ("computed constant", ": u64 = 7", |before| format!(": u64 = {before} + 1"));
    let form_check = |(form, first, next): LinkForm| {
        let platform = platform_with_std(Seed(0));
        let (_, code, diagnostics) = check_run(&platform, chain(NEEDS_MAX, first, next).as_bytes());
        assert_eq!((code, diagnostics.len()), (0, 0), "{form}: {diagnostics:?}");
        // The line of link `n` is `n + 3`.
        let name = format!("c{:06}", NEEDS_MAX + 1);
        let wanted = ("N0043".to_owned(), vec![(NEEDS_MAX as u64 + 4, name)]);
        assert_eq!(one_error(&chain(NEEDS_MAX + 1, first, next)), wanted, "{form}");
        assert_eq!(one_error(&chain(100_000, first, next)), wanted, "{form}");
    };
    for checked in jobs::map(&ThreadExecutor::new(4), [LINK_FORMS, &[computed]].concat(), Arc::new(form_check)) {
        checked.unwrap_or_else(|panic| panic!("{panic:?}"));
    }
}

#[test]
fn a_chain_through_the_scopes_its_paths_name_is_one_error() {
    let links = 2_000;
    let through_member = chain(links, " := 7", |before| format!(" := again.{before}"))
        .replace("scope main;\n\n", "scope main;\nconst own := scope \"main\"; const again := own;\n");
    let through_scope = chain(links, " := scope \"main\"", |before| format!(" := {before}.c000000"));
    for source in [through_member, through_scope] {
        let (code, places) = one_error(&source.replace("\nconst c", "\npub const c"));
        assert_eq!((code.as_str(), places.len()), ("N0043", 1), "{places:?}");
    }
}

#[test]
fn a_cycle_longer_than_the_limit_is_one_error_naming_every_step_from_its_smallest_key() {
    for (form, first, next) in LINK_FORMS {
        let last = "c001000".to_owned();
        let source =
            chain(1_000, first, next).replacen(&format!("c000000{first}"), &format!("c000000{}", next(last)), 1);
        let (code, places) = one_error(&source);
        assert_eq!((code.as_str(), places.len()), ("N0041", 1_001), "{form}");
        assert_eq!(places[0], (3, "c001000".to_owned()), "{form}");
    }
}

/// Counts in a row, each computed by a function whose types hold the next, by the place the next stands in.
const COUNT_FORMS: &[(&str, &str)] = &[
    ("local", "g{i}(); const g{i} := fn() -> u64 { let a: u8[C{next}] = .{}; return a.count; }"),
    ("result", "g{i}().count; const g{i} := fn() -> u8[C{next}] { return .{}; }"),
    ("size", "meta.size_of(S{i}); const S{i} := struct { v: u8[C{next}]; }"),
    (
        "field",
        "g{i}(); const S{i} := struct { v: u8[C{next}]; }; \
        const g{i} := fn() -> u64 { return meta.size_of(S{i}); }",
    ),
    (
        "called",
        "g{i}(); const g{i} := fn() -> u64 { return h{i}(); }; const h{i} := fn() -> u64 { \
        let a: u8[C{next}] = .{}; return a.count; }",
    ),
];

/// A row of `count` counts whose last is `last`.
fn counts_row(form: &str, count: usize, last: &str) -> String {
    let rows = (0..count).map(|index| {
        let row = form.replace("{i}", &index.to_string()).replace("{next}", &(index + 1).to_string());
        format!("const C{index}: u64 = {row};\n")
    });
    let row: String = rows.collect();
    format!(
        "scope main;\n\nconst meta := scope \"std/meta\";\n\n{row}const C{count}: u64 = {last};\n\n\
        const main := fn() {{\n}};\n"
    )
}

/// Counts that functions compute from each other end the compiler at no length of their row, R-070, also where the last
/// has no value or stands in a circle.
#[test]
fn r070_a_row_of_counts_through_functions_takes_no_stack_of_the_compiler() {
    for (form, row) in COUNT_FORMS {
        let platform = platform_with_std(Seed(0));
        for count in [3, 400] {
            let (_, code, diagnostics) = check_run(&platform, counts_row(row, count, "1").as_bytes());
            assert_eq!((code, diagnostics.len()), (0, 0), "{form}, {count}: {diagnostics:?}");
        }
        for (count, last) in [(400, "C400"), (400, "C398"), (80, "C0"), (400, "1 / 0")] {
            let (_, code, diagnostics) = check_run(&platform, counts_row(row, count, last).as_bytes());
            assert_eq!((code, diagnostics.len()), (1, 1), "{form}, {last}: {diagnostics:?}");
        }
    }
}

/// The last count of a row names the first in a branch of its function: a circle where the branch runs and none where
/// it does not, at every length of the row and in either order of its lines, R-070.
#[test]
fn a_count_that_a_branch_not_run_names_closes_no_circle() {
    let platform = platform_with_std(Seed(0));
    for (skip, wanted) in [("true", 0), ("false", 1)] {
        for count in [3, 15, 17, 20, 40, 400] {
            let mut rows: Vec<String> = (0..count)
                .map(|index| {
                    let next = index + 1;
                    format!(
                        "const C{index}: u64 = g{index}();\nconst g{index} := fn() -> u64 {{\n    \
                        let a: u8[C{next}] = .{{}};\n    return a.count;\n}};\n"
                    )
                })
                .collect();
            rows.push(format!(
                "const C{count}: u64 = g{count}({skip});\nconst g{count} := fn(skip: b8) -> u64 {{\n    \
                if skip {{\n        return 2;\n    }}\n    return C0;\n}};\n"
            ));
            for order in ["forward", "backward"] {
                let source = format!("scope main;\n\n{}\nconst main := fn() {{\n}};\n", rows.concat());
                let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
                assert_eq!(
                    (code, diagnostics.len()),
                    (wanted, wanted as usize),
                    "{skip}, {count}, {order}: {diagnostics:?}"
                );
                assert!(diagnostics.iter().all(|diagnostic| diagnostic["code"] == "N0041"), "{diagnostics:?}");
                rows.reverse();
            }
        }
    }
}

/// A type that holds one whose size stands in a circle needs no long row, whatever its layout misses: the circle is the
/// one error, R-142.
#[test]
fn a_type_that_holds_one_of_a_circle_is_no_long_row() {
    for size in ["const n: u64 = meta.size_of(E);", "const n := meta.size_of(E);"] {
        let source = format!(
            "scope main;\n\nconst meta := scope \"std/meta\";\nconst E := struct {{ v: u8[n]; }};\n{size}\n\
             const H := struct {{ e: E; }};\nconst K := struct {{ h: H; }};\n"
        );
        for source in [reversed(&source), source] {
            let (_, _, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
            let codes: Vec<_> = diagnostics.iter().map(|diagnostic| diagnostic["code"].clone()).collect();
            assert_eq!(codes, ["N0041"], "{size}: {diagnostics:?}");
        }
    }
}

/// Cycles that share steps: every use through which the smallest step needs itself, then what is left without it.
#[test]
fn cycles_that_share_steps_are_each_reported_once() {
    let source = "scope main;\nconst A := struct { b: B; c: C; };\nconst B := struct { a: A; c: C; };\n\
        const C := struct { a: A; b: B; };\n";
    let (_, _, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    let messages: Vec<&str> =
        diagnostics.iter().map(|diagnostic| diagnostic["message"].as_str().unwrap_or("")).collect();
    let wanted = ["`A` needs `B`, `B` needs `A`", "`A` needs `C`, `C` needs `A`", "`B` needs `C`, `C` needs `B`"];
    assert_eq!(messages.len(), wanted.len(), "{messages:?}");
    for (message, steps) in messages.iter().zip(wanted) {
        assert!(message.contains(steps), "{message}");
    }
}

/// A type holds the bytes of an array's elements, of an optional's payload and of a tuple's parts, R-198, so it cannot
/// be one of them; what a pointer, a slice or a function type names is no part of it.
#[test]
fn a_type_that_an_array_or_an_optional_of_it_is_held_in_needs_itself() {
    for held in [
        "Loop[2]",
        "Loop[2][3]",
        "?Loop",
        "(Loop)",
        "(?Loop)[2]",
        "?(Loop[2])",
        "(?Outer)",
        "(Loop, u8)",
        "(u8, (u8, Outer))",
    ] {
        for declared in [format!("struct {{ held: {held}; }}"), format!("union {{ held: {held}; none; }}")] {
            let source = format!("scope main;\nconst Loop := {declared};\nconst Outer := struct {{ inner: Loop; }};\n");
            assert_eq!(errors(&source), [("N0041".to_owned(), 2)], "{declared}");
        }
    }
    for held in [
        "*Loop",
        "?*Loop",
        "(*Loop)[2]",
        "*(Loop[2])",
        "Slice(*Loop)",
        "Slice(*Loop)[2]",
        "fn(given: Loop) -> Loop",
        "(*Loop, u8)",
    ] {
        let source = format!("scope main;\nconst Loop := struct {{ held: {held}; }};\n");
        assert_eq!(errors(&source), [], "{held}");
    }
}

#[test]
fn two_files_of_one_scope_path_are_one_error_naming_both() {
    let platform = platform_with_std(Seed(0));
    for (path, text) in
        [("a/b.c.nl", "scope one;\npub const f := fn() { };\n"), ("a/b/c.nl", "scope c;\npub const f := fn() { };\n")]
    {
        platform.files.write(&Path::new("/project").join(path), text.as_bytes()).expect("a write");
    }
    let source = "scope main;\n\nconst x := scope \"a/b.c\";\nconst y := scope \"a/b/c\";\n";
    let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
    assert_eq!((code, diagnostics.len()), (1, 1), "{diagnostics:?}");
    assert_eq!(diagnostics[0]["code"], "N0044");
    let mut files: Vec<_> =
        diagnostics[0]["spans"].as_array().expect("spans").iter().map(|span| span["file"].clone()).collect();
    files.sort_by_key(|file| file.to_string());
    assert_eq!(files, ["/project/a/b.c.nl", "/project/a/b/c.nl"]);
}

#[test]
fn a_type_s_member_and_a_file_s_declaration_of_one_symbol_are_one_error_naming_both() {
    let platform = platform_with_std(Seed(0));
    platform.files.write(Path::new("/project/main/b.nl"), b"scope b;\npub const f := fn() { };\n").expect("a write");
    let source = "scope main;\n\nconst other := scope \"main/b\";\nconst b := struct { };\nconst b.f := fn() { };\n";
    let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
    assert_eq!((code, diagnostics.len()), (1, 1), "{diagnostics:?}");
    assert_eq!(diagnostics[0]["code"], "N0044");
    let files: Vec<_> =
        diagnostics[0]["spans"].as_array().expect("spans").iter().map(|span| span["file"].clone()).collect();
    assert_eq!(files, ["/project/main.nl", "/project/main/b.nl"]);
}

/// R-025: a function's symbol holds its parameter types and its result, so only an equal signature is a second
/// function of one symbol, whichever of several overloads has it.
#[test]
fn a_type_s_member_and_a_file_s_declaration_of_two_symbols_stand_together() {
    let run = |file: &str, member: &str| {
        let platform = platform_with_std(Seed(0));
        platform
            .files
            .write(Path::new("/project/main/b.nl"), format!("scope b;\n{file}\n").as_bytes())
            .expect("a write");
        let source = format!("scope main;\nconst other := scope \"main/b\";\nconst b := struct {{ }};\n{member}\n");
        check_run(&platform, source.as_bytes()).2
    };
    let import = "@c_import(.{ symbol = \"getpid\", library = \"c\" })";
    for (file, member) in [
        ("pub const f := fn() { };", "const b.f := fn(x: u8) { };"),
        ("pub const f := fn() -> u8 { return 1; };", "const b.f := fn() { };"),
        ("pub const f := fn() { };\npub const f := fn(x: u16) { };", "const b.f := fn(x: u8) { };"),
        (&format!("{import} pub const f: fn() -> s32;"), &format!("{import} const b.f: fn() -> s32;")),
    ] {
        assert_eq!(run(file, member), Vec::<serde_json::Value>::new(), "{file} {member}");
    }
    let overloads = "pub const f := fn() { };\npub const f := fn(x: u8) { };\npub const f := fn(x: u16) { };";
    let diagnostics = run(overloads, "const b.f := fn(x: s8) { };\nconst b.f := fn(y: u8) { };");
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    assert_eq!(diagnostics[0]["code"], "N0044");
    assert_eq!(places(&diagnostics[0]), [(5, "b.f".to_owned()), (3, "f".to_owned())]);
    // A signature in error has no symbol to compare.
    let diagnostics = run("pub const f := fn(x: missing) { };", "const b.f := fn(x: missing) { };");
    assert_eq!(codes_and_lines(&diagnostics).len(), 2, "{diagnostics:?}");
    assert!(diagnostics.iter().all(|diagnostic| diagnostic["code"] == "N0008"), "{diagnostics:?}");
}

#[test]
fn a_cycle_through_files_is_one_error_at_its_smallest_key() {
    let platform = platform_with_std(Seed(0));
    let left = b"scope left;\n\nconst main := scope \"main\";\npub const L: u8 = main.M;\n";
    platform.files.write(Path::new("/project/left.nl"), left).expect("a write");
    let source = b"scope main;\n\nconst left := scope \"left\";\npub const M := left.L;\nconst READS: u8 = M;\n";
    let (_, code, diagnostics) = check_run(&platform, source);
    assert_eq!((code, diagnostics.len()), (1, 1), "{diagnostics:?}");
    assert_eq!(diagnostics[0]["code"], "N0041");
    assert_eq!(places(&diagnostics[0]), [(4, "M".to_owned()), (4, "L".to_owned())]);
    assert_eq!(diagnostics[0]["spans"][0]["file"], "/project/left.nl", "left.nl sorts first");
}

/// More declarations on the way than are followed for one alone, near and far, stand within the limit all the same, and
/// a row past it is the one error however wide its layers are.
#[test]
fn wide_layers_of_types_count_their_longest_row_alone() {
    // Types of no size, which stay so however often a layer doubles them.
    let layers = |depth: usize, width: usize| {
        let mut source = String::from("scope main;\n");
        for (layer, index) in (0..depth).flat_map(|layer| (0..width).map(move |index| (layer, index))) {
            let below = |step: usize| format!("S{}x{}", layer - 1, (index + step) % width);
            let fields = if layer == 0 { String::new() } else { format!("a: {}; b: {}; ", below(0), below(1)) };
            source.push_str(&format!("const S{layer}x{index} := struct {{ {fields}}};\n"));
        }
        source
    };
    let fields: String = (0..300).map(|index| format!("f{index}: S0x{index}; ")).collect();
    assert_eq!(errors(&format!("{}const Wide := struct {{ {fields}}};\n", layers(1, 300))), []);
    assert_eq!(errors(&layers(40, 10)), []);
    // The last layer needs 257 in a row, and nothing it needs is too far itself.
    let source = format!("{}const One := struct {{ held: S255x0; }};\n", layers(256, 2));
    assert_eq!(errors(&source), []);
    let far = layers(258, 2);
    assert_eq!(errors(&far), [("N0043".to_owned(), 516), ("N0043".to_owned(), 517)]);
}

/// Every order of a few declarations.
pub fn orders<'text>(declarations: &[&'text str]) -> Vec<Vec<&'text str>> {
    let Some((&first, rest)) = declarations.split_first() else { return vec![Vec::new()] };
    let mut found = Vec::new();
    for order in orders(rest) {
        for place in 0..=order.len() {
            let mut with_first = order.clone();
            with_first.insert(place, first);
            found.push(with_first);
        }
    }
    found
}

/// The scope that declares a type names its attachments, R-222: a name it attaches is refused in a body and in another
/// file, and any other is free there.
#[test]
fn r222_an_attachment_under_a_name_the_declaring_scope_attaches_is_an_error() {
    let body = "scope main;\nconst P := struct { v: s32; };\nconst P.g := fn(self: *P) -> s32 { return 1; };\n\
        const main := fn() {\n    const P.NAME := fn(self: *P, by: s32) -> s32 { return 2; };\n};\n";
    assert_eq!(errors(&body.replace("NAME", "g")), [("N0030".to_owned(), 5)]);
    assert_eq!(errors(&body.replace("NAME", "free")), []);
    let again = "    const P.free := fn(own: *P, by: s32) -> s32 { return by; };\n};\n";
    let twice = body.replace("NAME", "free").replace("\n};\n", &format!("\n{again}"));
    assert_eq!(errors(&twice), [("N0030".to_owned(), 6)], "two of one body that are equal, R-186");
    let alias =
        twice.replace("P.free := fn(own", "Q.free := fn(own").replace("const main", "const Q := P;\nconst main");
    assert_eq!(errors(&alias), [("N0030".to_owned(), 7)], "by the type's alias");
    assert_eq!(errors(&twice.replace("own: *P, by: s32", "own: *P, by: u8").replace("return by", "return 1")), []);
    let nested =
        twice.replace("    const P.free := fn(own", "    { const P.free := fn(own").replace("};\n};\n", "}; }\n};\n");
    assert_eq!(errors(&nested), [], "in a block of its own");
    let equal = body.replace("NAME", "g").replace(", by: s32", "");
    assert_eq!(errors(&equal), [("N0030".to_owned(), 5)], "one of equal parameters duplicates none of its own scope");

    let fillers: String = (0..6).map(|index| format!("pub const A{index} := struct {{ v: u8; }};\n")).collect();
    let other = format!(
        "scope other;\n{fillers}pub const P := struct {{ v: s32; }};\n\
        pub const P.twice := fn(self: *P) -> s32 {{ return 2 * self.v; }};\n"
    );
    let main = "scope main;\nconst other := scope \"other\";\nconst P := other.P;\n\
        const P.NAME := fn(self: *P, by: s32) -> s32 { return by; };\nconst main := fn() { };\n";
    for (name, count) in [("twice", 1), ("thrice", 0)] {
        let source = main.replace("NAME", name);
        let (_, diagnostics) = project_check(&[("main.nl", source.as_str()), ("other.nl", other.as_str())]);
        let codes: Vec<&str> = diagnostics.iter().filter_map(|diagnostic| diagnostic["code"].as_str()).collect();
        assert_eq!(codes, vec!["N0030"; count], "{name}: {diagnostics:?}");
    }
    let thrice = "const P.NAME := fn(self: *P, by: s32) -> s32 { return by; };\n".replace("NAME", "thrice");
    let source = main.replace("NAME", "thrice").replace(&thrice, &thrice.repeat(2));
    let (_, diagnostics) = project_check(&[("main.nl", source.as_str()), ("other.nl", other.as_str())]);
    assert_eq!(codes_and_lines(&diagnostics), [("N0030".to_owned(), 5)], "two of one file that are equal, R-186");
}

/// A `switch` over a type that needs itself leaves out the arms that name its values, whose error is the type's own.
#[test]
fn a_switch_over_a_type_that_needs_itself_is_the_cycle_s_one_error() {
    let declarations = [
        "const Level := enum u64 { low; middle = MIDDLE; high; };",
        "const MIDDLE: u64 = middle_of(.high);",
        "const middle_of := fn(level: Level) -> u64 { switch level { case .high: { return 4; }; case _: { return 3; }; } };",
        "const other := fn(level: Level) -> u64 { switch level { case .low: { return 1; }; case _: { return 0; }; } };",
    ];
    for order in orders(&declarations) {
        let source = format!("scope main;\n{}\nconst main := fn() {{}};\n", order.join("\n"));
        let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
        let codes: Vec<&str> = diagnostics.iter().filter_map(|found| found["code"].as_str()).collect();
        assert_eq!((code, codes), (1, vec!["N0041"]), "{source}{diagnostics:?}");
    }
}

/// An arm over a variant whose payload has no type is left out of a body that has no error of its own.
#[test]
fn an_arm_over_a_payload_of_an_unknown_type_is_the_type_s_one_error() {
    for arms in ["case .a(x): 7; case .b(y): 8;", "case .b(y): 8; case _: 7;", "case .b(whole @ (y, _)): 8; case _: 7;"]
    {
        let source = format!(
            "scope main;\nconst Held := union {{ a: u8; b: Missing; }};\nconst read := fn(held: *Held) -> s64 {{ return \
             switch *held {{ {arms} }}; }};\n"
        );
        let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
        assert_eq!(
            (code, codes_and_lines(&diagnostics)),
            (1, vec![("N0008".to_owned(), 2)]),
            "{arms}: {diagnostics:?}"
        );
    }
}

/// A form of a later phase in a type of a generic function's body ends the search for cycles and rows of no other
/// declaration, R-142, and a constant's row through that type is found.
#[test]
fn a_type_over_a_function_s_parameter_hides_no_error_of_another_declaration() {
    let cycle = "const A := B;\nconst B := A;\n";
    let row = chain(300, ": u64 = 1", |before| format!(": u64 = {before}"));
    let row = row.trim_start_matches("scope main;\n\n");
    for held in ["v: *T;", "v: T;", "v: *u8[T];", "v: *T; w: u8[c000300];"] {
        let generic = format!("const f := fn(value: $T) -> u64 {{ const S := struct {{ {held} }}; return 1; }};\n");
        let source = format!("scope main;\n\n{cycle}{row}{generic}");
        let (_, code, found) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
        let codes: Vec<&str> = found.iter().filter_map(|diagnostic| diagnostic["code"].as_str()).collect();
        assert_eq!((code, codes.as_slice()), (1, ["N0041", "N0043"].as_slice()), "{held}: {found:?}");
    }
}

/// Which parameters a generic type holds by value, through generics that lead back to it and through more of them than
/// are looked at for one alone.
#[test]
fn a_generic_type_holds_its_argument_only_where_each_type_between_holds_it() {
    let ring = |last: &str| {
        let links: String = (0..100)
            .map(|index| format!("const G{index} := struct(T: type) {{ v: *u8; next: G{}(T); }};\n", index + 1))
            .collect();
        format!(
            "scope main;\nconst Row := struct {{ held: G0(Row); }};\n{links}const G100 := struct(T: type) {{ {last} }};\n"
        )
    };
    for (last, wanted) in [("v: T;", 1), ("v: ?T;", 1), ("v: Pair(u8, T);", 1), ("v: *T;", 0), ("v: Pair(T, u8);", 0)] {
        let source = ring(last) + "const Pair := struct(A: type, B: type) { a: *A; b: B; };\n";
        let found = errors(&source);
        assert_eq!(found, vec![("N0041".to_owned(), 2); wanted], "{last}");
    }
    let twice = "scope main;\nconst Row := struct { held: Outer(Inner(Row)); };\n\
        const Outer := struct(T: type) { v: T; };\nconst Inner := struct(T: type) { HELD };\n";
    assert_eq!(errors(&twice.replace("HELD", "v: T;")), [("N0041".to_owned(), 2)]);
    assert_eq!(errors(&twice.replace("HELD", "v: *T;")), []);
}

/// What reads an array whose length needs itself has no value and says nothing of it, R-142.
#[test]
fn a_reader_of_an_array_on_a_cycle_adds_no_error() {
    let readers = "const m: u64 = a.count;\nconst k: u64 = a.count + 1;\n";
    let cycle = "const a: u8[n] = .{};\nconst n: u64 = a.count;\n";
    let in_a_body = format!("const main := fn() {{\n{cycle}{readers}}};\n");
    for (declarations, line) in [(format!("{cycle}{readers}"), 2), (in_a_body, 3)] {
        assert_eq!(errors(&format!("scope main;\n{declarations}")), [("N0041".to_owned(), line)], "{declarations}");
    }
    let main = "scope main;\nconst other := scope \"other\";\npub const a: u8[other.n] = .{};\n";
    let other = "scope other;\nconst main := scope \"main\";\npub const n: u64 = main.a.count;\n";
    let (_, diagnostics) = project_check(&[("main.nl", main), ("other.nl", other)]);
    assert_eq!(codes_and_lines(&diagnostics).len(), 1, "{diagnostics:?}");
    assert_eq!(diagnostics[0]["code"], "N0041");
}

/// `count` constants that each pass through a function: its body holds an array of the next constant's size, or its
/// result type does.
fn function_row(count: usize, through_result: bool) -> String {
    let mut text = String::from("scope main;\n");
    for link in 0..count {
        let next = link + 1;
        if through_result {
            text.push_str(&format!("const C{link}: u64 = fun_{link}().count;\n"));
            text.push_str(&format!("const fun_{link} := fn() -> u8[C{next}] {{ return .{{}}; }};\n"));
        } else {
            text.push_str(&format!("const C{link}: u64 = fun_{link}();\n"));
            text.push_str(&format!(
                "const fun_{link} := fn() -> u64 {{ let a: u8[C{next}] = .{{}}; return a.count; }};\n"
            ));
        }
    }
    text.push_str(&format!("const C{count}: u64 = 1;\nconst main := fn() {{}};\n"));
    text
}

/// A row of constants that pass through functions takes no stack of the checker per link: a long row checks clean,
/// where it once ended `nya check` by a signal.
#[test]
fn a_row_of_constants_through_functions_checks_clean_at_any_length() {
    for through_result in [false, true] {
        assert_eq!(errors(&function_row(3_000, through_result)), [], "through the result type: {through_result}");
    }
}

const ORDER_FREE: &str = "scope main;

const start := fn(reading: *Reading) -> u32 {
    return scaled(reading.sensor, FACTOR);
};

const scaled := fn(value: u32, factor: u32) -> u32 {
    return value * factor;
};

const Reading := struct {
    sensor: u32;
    next: *Reading;
    unit: Unit;
};

const Unit := struct {
    divisor: u32;
};

const FACTOR: u32 = 4;
";

#[test]
fn r198_declarations_resolve_in_any_order() {
    let (code, diagnostics) = check_source(ORDER_FREE);
    assert_eq!((code, diagnostics.len()), (0, 0), "every use above its declaration resolves: {diagnostics:?}");
    let renamed = ORDER_FREE.replace("const FACTOR: u32", "const FACTORS: u32");
    let (code, diagnostics) = check_source(&renamed);
    assert_eq!((code, diagnostics.len()), (1, 1), "a name declared nowhere is one error: {diagnostics:?}");
    assert_eq!(primary_line(&diagnostics[0]), Some(line_of(renamed.as_bytes(), "FACTOR)")), "the error is at the use");
    let mistyped = ORDER_FREE.replace("scaled(reading.sensor, FACTOR)", "scaled(reading.unit, FACTOR)");
    let (code, diagnostics) = check_source(&mistyped);
    assert_eq!((code, diagnostics.len()), (1, 1), "the field's type declared below is a Unit: {diagnostics:?}");
    assert_eq!(
        primary_line(&diagnostics[0]),
        Some(line_of(mistyped.as_bytes(), "reading.unit")),
        "the error is at the field"
    );
}

const PARTNER_PATH: &str = "/project/partner.nl";

const CYCLE_PARTNER: &str = "scope partner;

const main := scope \"main\";

pub const SCALE: u32 = 2;

pub const Pair := struct {
    low: u32;
    high: u32;
};

pub const middle := fn(value: u32) -> u32 {
    return main.leaf(value);
};
";

#[test]
fn r198_imports_cycle_and_call_back_and_forth() {
    let platform = platform_with_std(Seed(0));
    platform.files.write(Path::new(PARTNER_PATH), CYCLE_PARTNER.as_bytes()).expect("the simulated file system writes");
    let (code, diagnostics) = check_path(&platform, SOURCE_PATH, CYCLE_MAIN.as_bytes());
    assert_eq!((code, diagnostics.len()), (0, 0), "two files importing each other check: {diagnostics:?}");
    let partner_wrong = CYCLE_PARTNER.replace("main.leaf(value)", "main.leaf(value, value)");
    platform.files.write(Path::new(PARTNER_PATH), partner_wrong.as_bytes()).expect("the simulated file system writes");
    let (code, diagnostics) = check_path(&platform, SOURCE_PATH, CYCLE_MAIN.as_bytes());
    assert_eq!((code, diagnostics.len()), (1, 1), "the call back through the cycle is checked: {diagnostics:?}");
    let primary = primary_span(&diagnostics[0]);
    let location = (primary["file"].as_str(), primary["line"].as_u64());
    let line = line_of(partner_wrong.as_bytes(), "main.leaf(");
    assert_eq!(location, (Some(PARTNER_PATH), Some(line)), "the error is at the call in partner.nl");
    platform.files.write(Path::new(PARTNER_PATH), CYCLE_PARTNER.as_bytes()).expect("the simulated file system writes");
    let line = line_of(CYCLE_MAIN.as_bytes(), "partner.SCALE");
    for (what, source) in [
        ("a field of the other module's type", CYCLE_MAIN.replace("pair.high", "pair.top")),
        ("a constant the other module never declares", CYCLE_MAIN.replace("partner.SCALE", "partner.SCALES")),
    ] {
        let (code, diagnostics) = check_path(&platform, SOURCE_PATH, source.as_bytes());
        assert_eq!((code, diagnostics.len()), (1, 1), "{what} is one error: {diagnostics:?}");
        let primary = primary_span(&diagnostics[0]);
        let location = (primary["file"].as_str(), primary["line"].as_u64());
        assert_eq!(location, (Some(SOURCE_PATH), Some(line)), "{what} is an error at its use above the import");
    }
}

const SELF_BY_VALUE: &str = "scope main;

const Node := struct { value: u32; next: Node; };
";

const SELF_BY_POINTER: &str = "scope main;

const Node := struct { value: u32; next: *Node; };
";

#[test]
fn r198_type_containing_itself_by_value_is_one_cycle_error() {
    let (code, diagnostics) = check_source(SELF_BY_POINTER);
    assert_eq!((code, diagnostics.len()), (0, 0), "a pointer's layout needs no pointee layout: {diagnostics:?}");
    let (code, diagnostics) = check_source(SELF_BY_VALUE);
    assert_eq!((code, diagnostics.len()), (1, 1), "a field of its own type by value is one cycle: {diagnostics:?}");
    let (line, column) = position(SELF_BY_VALUE.as_bytes(), "Node; }");
    assert_eq!(primary_site(&diagnostics[0]), (line, column, "Node".to_owned()), "the cycle is at the field's type");
    assert!(diagnostic_text(&diagnostics[0]).contains("Node"), "the cycle names its step: {diagnostics:?}");
}

/// Two cycles whose steps the file states largest key first, so a report in file order would start at the wrong step.
/// Each runs on the `SimulatedExecutor` its platform's seed schedules.
const MUTUAL_TYPES: &str = "scope main;

const Beta := struct { alpha: Alpha; };

const Alpha := struct { beta: Beta; };
";

const MUTUAL_VALUES: &str = "scope main;

const SECOND := FIRST;

const FIRST := SECOND;
";

const SCHEDULE_SEED_COUNT: u64 = 32;

#[test]
fn r198_cycle_reported_once_from_its_smallest_key_under_any_schedule() {
    // Each cycle's smallest key, its other step, and the use through which each needs the other.
    let cases = [
        (MUTUAL_TYPES, "Alpha", "Beta", "Beta; };", "Alpha; };"),
        (MUTUAL_VALUES, "FIRST", "SECOND", "SECOND;", "FIRST;"),
    ];
    for (source, smallest, other, smallest_use, other_use) in cases {
        let (code, first) = check_source(source);
        assert_eq!((code, first.len()), (1, 1), "one cycle is one diagnostic: {first:?}");
        let text = diagnostic_text(&first[0]);
        let (smallest_at, other_at) = (text.find(smallest), text.find(other));
        assert!(
            smallest_at.is_some() && other_at.is_some() && smallest_at < other_at,
            "the cycle names each step from `{smallest}`, the smallest key: {text}"
        );
        let (line, column) = position(source.as_bytes(), smallest_use);
        assert_eq!(primary_site(&first[0]), (line, column, other.to_owned()), "it starts at `{smallest}`'s use");
        let (line, column) = position(source.as_bytes(), other_use);
        let secondary: Vec<(Option<u64>, Option<u64>, Option<&str>)> = first[0]["spans"]
            .as_array()
            .expect("a diagnostic has spans")
            .iter()
            .filter(|span| span["primary"] == false)
            .map(|span| (span["line"].as_u64(), span["column"].as_u64(), span["text"].as_str()))
            .collect();
        assert_eq!(secondary, [(Some(line), Some(column), Some(smallest))], "`{other}`'s use is a secondary span");
        for seed in 1..SCHEDULE_SEED_COUNT {
            let (code, diagnostics) = check_path(&platform_with_std(Seed(seed)), SOURCE_PATH, source.as_bytes());
            assert_eq!((code, &diagnostics), (1, &first), "schedule seed {seed} reports the cycle alike");
        }
    }
}
