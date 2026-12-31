//! The parameters of a scope line and the imports that set them, R-229, R-238, R-240: what an import is refused for,
//! which imports share a scope, and what the queries, the editor and a rename say of a scope under arguments.

use std::path::Path;

use frontend::check_ahead::program_check_ahead;
use frontend::database::{SourceFile, supported};
use frontend::diagnostic::Code;
use frontend::editor::describe;
use frontend::loader::Loaded;
use frontend::query::{self, Location};
use frontend::rename::{Replacement, name_renamable, rename_replacements};
use fuzz::checkout::library_path;
use harness::NotSupported;
use harness::jobs::SimulatedExecutor;
use harness::sim::Seed;
use serde_json::Value;

use super::project_check;
use crate::query::program;

const MAIN: &str = "/project/main.nl";
const RING: &str = "/project/ring.nl";
/// `SCOPES_REPEATED_MAX` of the checker.
const SCOPES_REPEATED_MAX: usize = 256;
const RING_SOURCE: &str = "scope ring(slots: u64 = 8, wide: b8 = false) requires slots > 0;

pub const Ring := struct {
    items: u8[slots] = .{};
};

pub const total: u64 = slots * 2;

pub const Ring.count := fn(self: *Ring) -> u64 {
    return slots;
};
";

/// The errors of a program of `ring.nl` and a `main.nl` below its scope line, each as `<file>:<line>: <message>`.
fn errors(ring: &str, main: &str) -> Vec<String> {
    errors_of(&[("ring.nl", ring), ("main.nl", &format!("scope main;\n{main}"))])
}

fn errors_of(files: &[(&str, &str)]) -> Vec<String> {
    let (_, diagnostics) = project_check(files);
    let errors = diagnostics.iter().filter(|diagnostic| diagnostic["severity"] == "error");
    errors
        .map(|error| {
            let spans = error["spans"].as_array().expect("a diagnostic carries its spans");
            let primary = spans.iter().find(|span| span["primary"] == true).expect("one is primary");
            let path = primary["file"].as_str().expect("a span has its file").trim_start_matches("/project/");
            format!("{path}:{}: {}", primary["line"], error["message"].as_str().expect("an error has its message"))
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------------- the literal

#[test]
fn an_import_that_does_not_set_the_parameters_as_declared_is_one_error() {
    for (arguments, message) in [
        ("(.{ slot = 1 })", "`ring` has no parameter `slot`"),
        ("(.{ slots = true })", "expected `u64`, found `b8`"),
        ("(.{ slots = -1 })", "`-1` is out of the range of `u64`, 0 to 18446744073709551615"),
        ("(.{ slots = 1, slots = 2 })", "this import sets `slots` twice"),
        ("(1)", "the parameters of `ring` are set by one literal, `.{ name = value }`"),
        ("(.{ slots = 0 })", "`ring` requires `slots > 0`, which is false here"),
    ] {
        let import = format!("const ring := scope \"ring\"{arguments};\nconst unread: u64 = ring.total;\n");
        assert_eq!(errors(RING_SOURCE, &import), [format!("main.nl:2: {message}")], "{arguments}");
        let pattern = format!("const .{{ total }} := scope \"ring\"{arguments};\nconst unread: u64 = total;\n");
        assert_eq!(errors(RING_SOURCE, &pattern), [format!("main.nl:2: {message}")], "a pattern over {arguments}");
    }
}

#[test]
fn a_scope_line_without_parameters_takes_no_arguments() {
    let import = "const ring := scope \"ring\"(.{ slots = 1 });\n";
    assert_eq!(errors("scope ring;\n", import), ["main.nl:2: the scope line of `ring` takes no parameters"]);
}

const REQUIRED: &str = "scope ring(slots: u64);\n\npub const total: u64 = slots;\n";

#[test]
fn a_parameter_without_a_default_is_set_by_every_import() {
    let main = "const none := scope \"ring\";\nconst empty := scope \"ring\"(.{});\nconst set := scope \"ring\"(.{ slots = 3 });\nconst total: u64 = set.total;\n";
    let left_out = "this import of `ring` leaves out `slots`; it sets every parameter without a default";
    assert_eq!(errors(REQUIRED, main), [format!("main.nl:2: {left_out}"), format!("main.nl:3: {left_out}")]);
}

#[test]
fn a_scope_pattern_over_arguments_sets_a_parameter_without_a_default() {
    let ring = "scope ring(slots: u64);\n\npub const Ring := struct {\n    items: u8[slots] = .{};\n};\n";
    let main = |arguments: &str| {
        format!("const .{{ Ring }} := scope \"ring\"{arguments};\nconst unread := fn(kept: *Ring) {{}};\n")
    };
    assert_eq!(errors(ring, &main("(.{ slots = 2 })")), [""; 0]);
    let unset = "main.nl:2: this import of `ring` leaves out `slots`; it sets every parameter without a default";
    assert_eq!(errors(ring, &main("")), [unset]);
}

#[test]
fn a_directory_leads_into_no_file_with_an_unset_parameter() {
    let through = "scope main;\n\nconst lib := scope \"lib\";\n\nconst total: u64 = lib.ring.total;\n";
    let unset = "`ring` has no value here for `slots`, which only an import sets";
    assert_eq!(errors_of(&[("lib/ring.nl", REQUIRED), ("main.nl", through)]), [format!("main.nl:5: {unset}")]);
    let beside = "scope main;\n\nconst lib := scope \"lib\";\n";
    assert!(errors_of(&[("lib/ring.nl", REQUIRED), ("main.nl", beside)]).is_empty(), "a file no name leads into");
}

#[test]
fn a_file_with_parameters_is_checked_on_its_own_with_its_defaults() {
    assert!(errors_of(&[("main.nl", "scope main(slots: u64);\n\nconst total: u64 = slots;\n")]).is_empty());
    let source = "scope main(slots: u64 = true, other: Foo = 3) requires slots;\n";
    let found = [
        "main.nl:1: expected `u64`, found `b8`",
        "main.nl:1: no type named `Foo`",
        "main.nl:1: expected `b8`, found `u64`",
    ];
    assert_eq!(errors_of(&[("main.nl", source)]), found);
}

#[test]
fn a_parameter_that_takes_the_name_of_another_is_one_error_at_the_parameter() {
    let source = "scope main(
    total: u64 = 1,
    u32: u64 = 2,
    size: u64 = 3,
    size: u64 = 4,
    free: u64 = 5,
);
const total: u64 = 6;
const unread: u64 = free;
";
    let found = [
        "main.nl:2: `total` shadows a constant of this file",
        "main.nl:3: `u32` is one of the language's own types",
        "main.nl:5: `size` is declared twice in one scope",
    ];
    assert_eq!(errors_of(&[("main.nl", source)]), found);
}

// -------------------------------------------------------------------------------------------------- scopes and types

#[test]
fn different_arguments_are_distinct_types_and_equal_ones_the_same() {
    let main = "const small := scope \"ring\"(.{ slots = 3 });
const large := scope \"ring\"(.{ slots = 4 });
const same := scope \"ring\"(.{ slots = 1 + 2 });
const given := scope \"ring\"(.{ slots = 3, wide = false });
const .{ Ring } := scope \"ring\"(.{ slots = 3 });
const take := fn(ring: *small.Ring) -> u64 { return ring.count(); };
const both := fn(first: *same.Ring, second: *given.Ring, third: *Ring, other: *large.Ring) {
    let known := take(first) + take(second) + take(third);
    let refused := take(other);
};
";
    let expected = "main.nl:10: expected `*ring(slots = 3).Ring`, found `*ring(slots = 4).Ring`";
    assert_eq!(errors(RING_SOURCE, main), [expected]);
}

/// The padding of a name, R-122, is no part of a parameter, wherever it stands: each program has one scope of 3 slots,
/// under the arguments that the message names.
#[test]
fn a_padded_name_of_a_parameter_is_the_joined_one() {
    const PADDED: &str = "slot\\   _count";
    const JOINED: &str = "slot_count";
    let main_of = |given: &str, also: &str| {
        format!(
            "const {also}: u64 = 3;
const first := scope \"ring\"(.{{ {given} = 3 }});
const second := scope \"ring\"(.{{ {also} }});
const other := scope \"ring\"(.{{ {also} = 4 }});
const take := fn(ring: *first.Ring) -> u64 {{ return ring.{given}; }};
const both := fn(same: *second.Ring, refused: *other.Ring) {{
    let known := take(same);
    let wrong := take(refused);
}};
"
        )
    };
    for [declared, read, given, also] in [
        [PADDED, JOINED, JOINED, PADDED],
        [JOINED, PADDED, PADDED, JOINED],
        [PADDED, PADDED, JOINED, JOINED],
        [JOINED, JOINED, PADDED, PADDED],
    ] {
        let ring = format!(
            "scope ring({declared}: u64 = 8) requires {read} > 0;
pub const Ring := struct {{ {declared}: u64 = {read}; items: u8[{read}] = .{{}}; }};
"
        );
        let main = main_of(given, also);
        let expected = "main.nl:9: expected `*ring(slot_count = 3).Ring`, found `*ring(slot_count = 4).Ring`";
        assert_eq!(errors(&ring, &main), [expected], "{ring}{main}");
        let files = [(MAIN, format!("scope main;\n{main}")), (RING, ring)];
        let loaded = program(&files.each_ref().map(|(path, text)| (*path, text.as_str())));
        loaded.database.files().iter().for_each(|&file| drop(loaded.database.file_check_diagnostics(file)));
        assert_eq!(loaded.database.scopes_made(), 2, "one scope of 3 slots and one of 4");
    }
}

#[test]
fn a_parameter_of_any_integer_type_counts_an_array() {
    let ring = "scope ring(slots: s32 = 4);\n\npub const Ring := struct {\n    items: u8[slots] = .{};\n};\n";
    let main = |slots: i32| {
        format!("const ring := scope \"ring\"(.{{ slots = {slots} }});\nconst unread := fn(kept: *ring.Ring) {{}};\n")
    };
    assert_eq!(errors(ring, &main(2)), [""; 0]);
    assert_eq!(errors(ring, &main(-1)), ["ring.nl:4: `-1` is out of the range of `u64`, 0 to 18446744073709551615"]);
}

#[test]
fn a_mistake_in_a_file_under_several_arguments_is_reported_once() {
    let ring = format!("{RING_SOURCE}\nconst mistaken := fn() -> b8 {{ return slots; }};\n");
    let main = "const small := scope \"ring\"(.{ slots = 3 });\nconst large := scope \"ring\"(.{ slots = 4 });\n";
    assert_eq!(errors(&ring, main), ["ring.nl:13: expected `b8`, found `u64`"]);
}

#[test]
fn arguments_that_need_the_scope_they_give_are_a_cycle() {
    let own = "const ring := scope \"ring\"(.{ slots = ring.total });\n";
    let message = "main.nl:2: `ring` needs itself to be computed: `ring` needs `ring`";
    assert_eq!(errors(RING_SOURCE, own), [message]);
    let own = "const .{ total } := scope \"ring\"(.{ slots = total });\n";
    let message = "main.nl:2: `total` needs itself to be computed: `total` needs `total`";
    assert_eq!(errors(RING_SOURCE, own), [message]);
}

const COUNTED: &str = "scope ring(n: u64 = 3, k: u64 = 1);

pub const v: u64 = n;
pub const w: u64 = k;
pub const f := fn() -> u64 { return n; };
";

#[test]
fn arguments_that_need_each_other_are_one_cycle() {
    let two = |first: &str, second: &str| {
        format!("const a := scope \"ring\"(.{{ {first} }});\nconst c := scope \"ring\"(.{{ {second} }});\n")
    };
    let cycle = |steps: &[&str]| {
        let needs =
            steps.iter().zip(steps.iter().cycle().skip(1)).map(|(step, next)| format!("`{step}` needs `{next}`"));
        format!("`{}` needs itself to be computed: {}", steps[0], needs.collect::<Vec<String>>().join(", "))
    };
    for main in [two("n = c.v", "n = a.v"), two("n = c.f()", "n = a.f()"), two("n = c.v", "k = a.v")] {
        assert_eq!(errors(COUNTED, &main), [format!("main.nl:2: {}", cycle(&["a", "c"]))], "{main}");
    }
    let three = format!("{}const d := scope \"ring\"(.{{ n = c.v }});\n", two("n = d.v", "n = a.v"));
    assert_eq!(errors(COUNTED, &three), [format!("main.nl:2: {}", cycle(&["a", "d", "c"]))]);
    let between = format!("{}const b := c.v + 1;\n", two("n = b", "n = a.v"));
    assert_eq!(errors(COUNTED, &between), [format!("main.nl:2: {}", cycle(&["a", "b", "c"]))]);

    let main = "scope main;\n\nconst other := scope \"other\";\npub const a := scope \"ring\"(.{ n = other.b });\n";
    let other = "scope other;\n\nconst main := scope \"main\";\npub const b: u64 = main.a.v;\n";
    let through = errors_of(&[("main.nl", main), ("other.nl", other), ("ring.nl", COUNTED)]);
    assert_eq!(through, [format!("main.nl:4: {}", cycle(&["a", "b"]))]);
    let main = "scope main;\n\nconst a := scope \"ring\"(.{ n = c.v });\nconst c := scope \"pool\"(.{ n = a.v });\n";
    let pool = COUNTED.replace("scope ring", "scope pool");
    let beside = errors_of(&[("main.nl", main), ("pool.nl", &pool), ("ring.nl", COUNTED)]);
    assert_eq!(beside, [format!("main.nl:3: {}", cycle(&["a", "c"]))]);

    let body = format!("const main := fn() {{\n{}    let unread := a.v;\n}};\n", two("n = c.v", "n = a.v"));
    assert_eq!(errors(COUNTED, &body), [format!("main.nl:3: {}", cycle(&["a", "c"]))]);
}

/// Whether a call names a macro is asked of every body, also of one that the arguments on the way follow from.
#[test]
fn a_call_through_an_import_that_needs_the_calling_body_is_a_cycle_of_its_names() {
    let ring = "scope ring(n: u64 = 4);
const s := scope \"ring\"(.{ n = 1 });
const t := scope \"pool\"(.{ n = s.w, k = f() + 1 });
pub const v: u64 = t.f();
pub const w: u64 = if v == 3 { w } else { t.f() };
pub const f := fn() -> u64 { return v; };
";
    let pool = COUNTED.replace("scope ring", "scope pool");
    let main = "scope main;\n\nconst ring := scope \"ring\"(.{ n = 1 });\n";
    let found = errors_of(&[("main.nl", main), ("pool.nl", &pool), ("ring.nl", ring)]);
    assert!(!found.is_empty(), "the cycle is an error");
    assert!(found.iter().all(|error| error.contains("needs itself to be computed")), "{found:?}");
}

/// The clause expands the macro, which expands one of a scope that the clause gives.
#[test]
fn a_clause_that_calls_a_macro_through_its_own_scope_is_one_error() {
    let ring = |quoted: &str, clause: &str| {
        format!(
            "scope ring(k: u64 = 5){clause};
const meta := scope \"std/meta\";
const s := scope \"ring\"(.{{ k = 3 }});
pub const v: u64 = k;
pub const mk := fn() -> meta.Code {{ return quote {{ {quoted} }}; }};
"
        )
    };
    let main = "const a := scope \"ring\"(.{ k = 2 });\n";
    let own_need = ["ring.nl:5: `mk` needs itself to expand: it uses `mk`"];
    for clause in [" requires mk() < 9", ""] {
        for main in [main, BARE] {
            assert_eq!(errors(&ring("s.mk()", clause), main), own_need, "{clause}, {main}");
        }
    }
    let needing = ["ring.nl:3: `ring` requires `mk() < 9`, which is in error: it needs itself"];
    assert_eq!(errors(&ring("s.v", " requires mk() < 9"), main), needing);
}

/// The name stands where no static need is counted, in an arm of the argument's `if`.
#[test]
fn an_argument_that_reads_what_its_own_pattern_binds_is_one_error() {
    let ring = |read: &str| {
        format!(
            "scope ring(n: u64 = 2);
const .{{ v as bound }} := scope \"ring\"(.{{ n = if 0 == 1 {{ 0 }} else {{ {read} }} }});
pub const v: u64 = 0;
pub const over := fn() -> u64 {{ return bound; }};
const again: u64 = bound;
"
        )
    };
    let main = "const a := scope \"ring\"(.{ n = 3 });\nconst main := fn() { let last := a.over(); };\n";
    let direct = ["ring.nl:2: `bound` needs itself to be computed: `bound` needs `bound`"];
    assert_eq!(errors(&ring("bound"), main), direct);
    let through = ["ring.nl:5: `again` needs itself to be computed: `again` needs `bound`, `bound` needs `again`"];
    assert_eq!(errors(&ring("again"), main), through);
}

const BARE: &str = "const ring := scope \"ring\";\n";
const ENDLESS: &str = "this import leads to more than 256 sets of arguments for one scope";
const CIRCLING: &str = "what this import gives needs the import again under other arguments";

#[test]
fn a_scope_that_reads_what_it_gives_under_ever_new_arguments_is_one_error_at_its_import() {
    let own = "const s := scope \"ring\"(.{ n = n + 1 });\n";
    let main = "const a := scope \"ring\"(.{ n = 2 });\nconst unread: u64 = a.v;\n";
    for read in [
        "pub const v: u64 = s.v;\n",
        "pub const v: u64 = s.v + 1;\n",
        "pub const v := s.v;\n",
        "pub const v: u64 = if n == 300 { 0 } else { s.v };\n",
        "pub const f := fn() -> u64 { return s.f(); };\npub const v: u64 = f();\n",
        "pub const f := fn() -> u64 { return s.v; };\npub const v: u64 = f();\n",
        "pub const f := fn() -> u64 { return s.f(); };\npub const v: u64 = n;\n",
        "pub const T := struct { inner: s.T; };\npub const v: u64 = n;\n",
        "pub const T := struct { inner: ?*s.T; };\npub const v: u64 = n;\n",
    ] {
        let ring = format!("scope ring(n: u64 = 1);\n{own}{read}");
        assert_eq!(errors(&ring, main), [format!("ring.nl:2: {ENDLESS}")], "{read}");
        assert_eq!(errors(&ring, BARE), [format!("ring.nl:2: {ENDLESS}")], "{read} alone");
    }
    let pattern = "scope ring(n: u64 = 1);\npub const .{ v } := scope \"ring\"(.{ n = n + 1 });\n";
    assert_eq!(errors(pattern, main), [format!("ring.nl:2: {CIRCLING}")], "a pattern that binds what it reads");
    let twice = "scope ring(n: u64 = 1);\nconst s := scope \"ring\"(.{ n = n * 2 });\nconst t := scope \"ring\"(.{ n = n * 2 + 1 });\npub const v: u64 = n;\n";
    assert_eq!(errors(twice, main), [format!("ring.nl:2: {ENDLESS}")], "two that have no end together");
}

#[test]
fn a_scope_line_that_needs_the_scope_under_ever_new_arguments_is_one_error_at_the_import() {
    let main = "const a := scope \"ring\"(.{ n = 2 });\nconst unread: u64 = a.v;\n";
    for ring in [
        "scope ring(n: u64 = 1) requires s.v > 0;\nconst s := scope \"ring\"(.{ n = n + 1 });\npub const v: u64 = n;\n",
        "scope ring(n: u64 = 1, m: u64 = s.v);\nconst s := scope \"ring\"(.{ n = n + 1, m = 4 });\npub const v: u64 = n;\n",
    ] {
        assert_eq!(errors(ring, main), [format!("ring.nl:2: {CIRCLING}")], "{ring}");
        assert_eq!(errors(ring, BARE), [format!("ring.nl:2: {CIRCLING}")], "{ring} alone");
    }
    // Neither names itself before a body runs.
    for ring in [
        "scope ring(n: u64 = 1) requires f() > 0;\nconst s := scope \"ring\"(.{ n = n + 1 });\npub const v: u64 = n;\nconst f := fn() -> u64 { return s.v; };\n",
        "scope ring(n: u64 = 1, m: u64 = f());\nconst s := scope \"ring\"(.{ n = n + 1, m = 4 });\npub const v: u64 = n;\nconst f := fn() -> u64 { return s.v; };\n",
    ] {
        assert_eq!(errors(ring, main), [format!("ring.nl:2: {ENDLESS}")], "{ring}");
    }
}

#[test]
fn imports_that_each_change_another_parameter_end_at_one_count() {
    let import = |name: &str, set: &str| format!("const {name} := scope \"ring\"(.{{ {set} }});\n");
    let two = format!(
        "scope ring(n: u64 = 3, k: u64 = 0);\n{}{}",
        import("a", "n = n + 1, k = k"),
        import("b", "n = n, k = k + 1")
    );
    assert_eq!(errors(&two, BARE), [2, 3].map(|line| format!("ring.nl:{line}: {ENDLESS}")));
    let three = format!(
        "scope ring(n: u64 = 3, k: u64 = 0, j: u64 = 0);\n{}{}{}",
        import("a", "n = n + 1, k = k, j = j"),
        import("b", "n = n, k = k + 1, j = j"),
        import("c", "n = n, k = k, j = j + 1")
    );
    assert_eq!(errors(&three, BARE), [2, 3, 4].map(|line| format!("ring.nl:{line}: {ENDLESS}")));
}

/// `v` is counted down under one parameter and handed on by another, `c` naming the scope at `holder`.
fn counted_down(from: u64, holder: &str) -> [String; 2] {
    let ring = format!(
        "scope ring(n: u64 = {from}, k: u64 = 0);
const b := scope \"ring\"(.{{ n = if n == 0 {{ 0 }} else {{ n - 1 }} }});
const c := scope \"{holder}\"(.{{ n = 0, k = if n == 0 {{ 0 }} else {{ b.v }} }});
pub const v: u64 = if n == 0 {{ 1 }} else {{ c.w + 1 }};
pub const w: u64 = k;
"
    );
    let main = format!("scope main;\nconst ring := scope \"ring\";\nconst kept: u8[{}] = ring.items;\n", from + 1);
    [format!("{ring}pub const items: u8[v] = .{{}};\n"), main]
}

#[test]
fn a_recursion_over_arguments_ends_where_the_sets_of_arguments_do_and_nowhere_before() {
    let pool = "scope pool(n: u64 = 0, k: u64 = 0);\npub const w: u64 = k + n;\n";
    for holder in ["ring", "pool"] {
        for from in [1, 7, 8, 9, 40, 250] {
            let [ring, main] = counted_down(from, holder);
            let found = errors_of(&[("main.nl", &main), ("pool.nl", pool), ("ring.nl", &ring)]);
            assert_eq!(found, [""; 0], "from {from} through `{holder}`");
        }
        let [ring, _] = counted_down(300, holder);
        let main = "scope main;\nconst ring := scope \"ring\";\n";
        let found = errors_of(&[("main.nl", main), ("pool.nl", pool), ("ring.nl", &ring)]);
        assert_eq!(found, [format!("ring.nl:2: {ENDLESS}")], "through `{holder}`");
    }
}

#[test]
fn a_recursion_over_arguments_goes_as_deep_through_a_name_a_body_and_a_default() {
    let import = "scope \"ring\"(.{ n = if n == 0 { 0 } else { n - 1 } });\n";
    for ring in [
        format!(
            "scope ring(n: u64 = 200);\nconst b := {import}const below := b.v;\npub const v: u64 = if n == 0 {{ 1 }} else {{ below + 1 }};\n"
        ),
        format!(
            "scope ring(n: u64 = 200);\nconst .{{ v as below }} := {import}pub const v: u64 = if n == 0 {{ 1 }} else {{ below + 1 }};\n"
        ),
        format!(
            "scope ring(n: u64 = 200) requires n < 1000;\nconst b := {import}const f := fn() -> u64 {{ return if n == 0 {{ 1 }} else {{ b.v }}; }};\npub const v: u64 = f();\n"
        ),
        format!(
            "scope ring(n: u64 = 200, k: u64 = f());\nconst b := {import}const f := fn() -> u64 {{ return if n == 0 {{ 1 }} else {{ b.v }}; }};\npub const v: u64 = k;\n"
        ),
    ] {
        assert_eq!(errors(&ring, "const ring := scope \"ring\";\nconst unread: u64 = ring.v;\n"), [""; 0], "{ring}");
    }
}

/// The body of `f` names `b`, whose import holds the clause, whichever branch runs.
#[test]
fn a_clause_that_needs_its_own_scope_is_refused_also_where_its_values_would_end() {
    let ring = "scope ring(n: u64 = 3) requires f();
const b := scope \"ring\"(.{ n = if n == 0 { 0 } else { n - 1 } });
const f := fn() -> b8 { return if n == 0 { true } else { b.v > 0 }; };
pub const v: u64 = n;
";
    assert_eq!(errors(ring, BARE), ["ring.nl:2: `ring` requires `f()`, which has no value: it needs itself"]);
}

#[test]
fn two_scopes_that_give_each_other_ever_new_arguments_are_one_error() {
    let ring = "scope ring(n: u64 = 1);\n\nconst other := scope \"pool\"(.{ k = n + 1 });\n";
    let pool = "scope pool(k: u64 = 1);\n\nconst other := scope \"ring\"(.{ n = k + 1 });\n";
    let main = "scope main;\n\nconst a := scope \"ring\"(.{ n = 2 });\n";
    let found = errors_of(&[("main.nl", main), ("pool.nl", pool), ("ring.nl", ring)]);
    assert_eq!(found, [format!("pool.nl:3: {ENDLESS}")]);
}

#[test]
fn a_program_takes_as_many_sets_of_arguments_as_its_imports_write() {
    let own = |index: usize| format!("const a{index} := scope \"ring\"(.{{ n = {} }});\n", index + 10);
    let wide: String = (0..300).map(own).collect();
    assert_eq!(errors(COUNTED, &wide), [""; 0]);
    let within: String = format!("scope middle(m: u64 = 1);\n{wide}");
    let main = "scope main;\nconst middle := scope \"middle\"(.{ m = 2 });\n";
    let ring = "scope ring(n: u64 = 3);\nconst leaf := scope \"leaf\"(.{ n = n + 1 });\npub const v: u64 = leaf.v;\n";
    let leaf = "scope leaf(n: u64 = 3);\npub const v: u64 = n;\n";
    let files = [("main.nl", main), ("middle.nl", &within), ("ring.nl", ring), ("leaf.nl", leaf)];
    assert_eq!(errors_of(&files), [""; 0], "scopes that a scope under arguments makes");
    // It comes back to where it started, whichever way it is read.
    let toggled = "scope ring(wide: b8 = false);\nconst other := scope \"ring\"(.{ wide = wide == false });\npub const bytes: u64 = if wide { 8 } else { 4 };\npub const Lane := struct { value: u64 = other.bytes; back: ?*other.Lane; };\n";
    assert_eq!(errors(toggled, "const a := scope \"ring\"(.{ wide = true });\nconst b: u64 = a.bytes;\n"), [""; 0]);
    let ending = "scope ring(n: u64 = 200);\nconst s := scope \"ring\"(.{ n = if n == 0 { 0 } else { n - 1 } });\npub const f := fn() -> u64 { return s.f(); };\n";
    assert_eq!(errors(ending, BARE), [""; 0]);
}

/// Such an import stands behind the value that a constant, a clause or the argument of another import needs first.
#[test]
fn an_import_without_an_end_is_an_error_whatever_leads_to_it() {
    let through_a_clause = "scope ring(n: u64 = 2) requires f() < 9;
const .{ v as bound } := scope \"ring\"(.{ n = n + 1 });
pub const w: u64 = bound;
pub const f := fn() -> u64 { return w; };
";
    let through_a_macro = "scope ring(n: u64 = 2, k: u64 = 1, j: u64 = n);
const meta := scope \"std/meta\";
const s1 := scope \"ring\"(.{ k = if bound == 1 { 4 } else { 2 } });
const .{ v as bound } := scope \"ring\"(.{ j = j + 1 });
pub const v: u64 = s1.read();
pub const read := fn() -> meta.Code { return quote { 1 }; };
";
    for ring in [through_a_clause, through_a_macro] {
        let line = 1 + ring.lines().position(|line| line.contains("+ 1")).expect("one import adds to its own");
        let expected = format!("ring.nl:{line}: this import leads to more than 256 sets of arguments for one scope");
        assert_eq!(errors(ring, "const held := scope \"ring\";\n"), [expected], "{ring}");
    }
}

/// `count` files with a parameter for each of them, each of which adds 1 to its own and hands on the others to the
/// `followers` files after it.
fn ring_of_files(count: usize, followers: usize) -> Vec<(String, String)> {
    let line = (0..count).map(|parameter| format!("p{parameter}: u64 = 0")).collect::<Vec<String>>().join(", ");
    let file = |index: usize| {
        let given =
            |parameter: usize| format!("p{parameter} = p{parameter}{}", if parameter == index { " + 1" } else { "" });
        let given = (0..count).map(given).collect::<Vec<String>>().join(", ");
        let import = |step: usize| format!("const s{step} := scope \"f{}\"(.{{ {given} }});\n", (index + step) % count);
        let imports: String = (1..=followers).map(import).collect();
        (format!("/project/f{index}.nl"), format!("scope f{index}({line});\n{imports}"))
    };
    let main = (MAIN.to_owned(), "scope main;\nconst a := scope \"f0\";\n".to_owned());
    std::iter::once(main).chain((0..count).map(file)).collect()
}

/// `count` files, by the text that `text_of` gives each from its place and that of the next one in the ring.
fn ring_of_texts(count: usize, text_of: &dyn Fn(usize, usize) -> String) -> Vec<(String, String)> {
    let main = (MAIN.to_owned(), "scope main;\nconst a := scope \"f0\";\nconst z: u64 = a.v;\n".to_owned());
    let file = |index: usize| (format!("/project/f{index}.nl"), text_of(index, (index + 1) % count));
    std::iter::once(main).chain((0..count).map(file)).collect()
}

/// Each file imports the next one in a body that its clause runs, until `p0` passes `limit`: all that an import leads to
/// is made before its clause holds, so its evaluation ends there, and the scopes go on without an end.
fn ring_of_clauses(count: usize, limit: usize) -> Vec<(String, String)> {
    ring_of_texts(count, &|index, next| {
        format!(
            "scope f{index}(p0: u64 = 0) requires (p0 > {limit} or g());
const g := fn() -> b8 {{ const q := scope \"f{next}\"(.{{ p0 = p0 + 1 }}); return q.v > 0; }};
pub const v: u64 = p0;
"
        )
    })
}

/// `ring_of_clauses` with parameters whose defaults read the ones before them.
fn ring_of_defaults(count: usize, limit: usize) -> Vec<(String, String)> {
    ring_of_texts(count, &|index, next| {
        format!(
            "scope f{index}(p0: u64 = 0, p1: u64 = p0 + 1, p2: u64 = g()) requires (p0 > {limit} or g() > 0);
const g := fn() -> u64 {{
    const q := scope \"f{next}\"(.{{ p0 = p0 + 1, p1 = p1 + 2, p2 = p1 + 3 }});
    return q.v;
}};
pub const v: u64 = p0 + 1;
"
        )
    })
}

/// Each file imports the next one until `p0` passes `limit`, and then itself again.
fn ring_with_an_end(count: usize, limit: usize) -> Vec<(String, String)> {
    ring_of_texts(count, &|index, next| {
        format!(
            "scope f{index}(p0: u64 = 0);
const q := scope \"f{next}\"(.{{ p0 = if p0 > {limit} {{ p0 }} else {{ p0 + 1 }} }});
pub const v: u64 = p0;
"
        )
    })
}

/// What a check of a program of scopes says, and the scopes it made: a circle that the queries ahead meet has the program
/// checked anew, as the command does, and the larger of both counts.
struct ScopesChecked {
    codes: Vec<Code>,
    made: usize,
    files: usize,
}

fn scopes_checked(files: &[(String, String)]) -> ScopesChecked {
    let files: Vec<(&str, &str)> = files.iter().map(|(name, text)| (name.as_str(), text.as_str())).collect();
    let mut loaded = program(&files);
    program_check_ahead(&mut loaded.database, &SimulatedExecutor::new(Seed(0)));
    let made_ahead = loaded.database.scopes_made();
    if loaded.database.is_circle_given_up() {
        loaded = loaded.unasked();
    }
    let errors_of = |&file: &SourceFile| loaded.database.file_check_diagnostics(file);
    let codes = loaded.database.files().iter().flat_map(errors_of).map(|error| error.code).collect();
    let made = made_ahead.max(loaded.database.scopes_made());
    ScopesChecked { codes, made, files: loaded.database.files().len() }
}

/// Imports of a scope that ends after `steps`, where the type of `t` is read under the two arguments before it alone, so
/// that each of the scopes leads to a way of its own that no written import gives, about half the square of `steps`.
fn scopes_under_first_arguments(imports: usize, steps: usize) -> Vec<(String, String)> {
    let ring = "scope ring(i: u64 = 0, n: u64 = 0, t: u8[h] = .{}, j: u64 = 0);
const b := scope \"ring\"(.{ i = i, n = if n == 0 { 0 } else { n - 1 }, t = .{}, j = if n == 0 { 0 } else { j + 1 } });
const c := scope \"ring\"(.{ i = i, n = if n == 0 { 0 } else { n - 1 }, j = if n == 0 { 0 } else { j + 1 } });
const h: u64 = if n == 0 { 1 } else { c.w };
pub const w: u64 = if n == 0 { 1 } else { c.w };
pub const v: u64 = if n > 9999 { 2 } else { 1 };
";
    let import = |i| format!("const a{i} := scope \"ring\"(.{{ i = {i}, n = {steps}, t = .{{}}, j = 5 }});\n");
    let last = imports - 1;
    let main = format!("scope main;\n{}const z: u64 = a{last}.v;\n", (0..imports).map(import).collect::<String>());
    vec![(MAIN.to_owned(), main), ("/project/ring.nl".to_owned(), ring.to_owned())]
}

/// Each evaluation has far fewer steps than are refused, and only all the scopes together are many.
#[test]
fn scopes_under_the_first_arguments_alone_are_no_repeats_of_the_import() {
    for (imports, steps) in [(1, 31), (20, 22), (1, 250)] {
        let ScopesChecked { codes, made, .. } = scopes_checked(&scopes_under_first_arguments(imports, steps));
        assert_eq!(codes, [], "{imports} imports of {steps} steps, {made} scopes");
    }
}

/// Twenty such imports of 250 steps ask for about 637,000 scopes, which are refused at the square of 256 and the few
/// that no import repeats.
#[test]
fn the_scopes_under_first_arguments_alone_end_together() {
    let ScopesChecked { codes, made, .. } = scopes_checked(&scopes_under_first_arguments(20, 250));
    assert_eq!(codes, [Code::InstancesTooDeep]);
    assert!(made <= SCOPES_REPEATED_MAX * (SCOPES_REPEATED_MAX + 4), "{made} scopes");
}

/// The type of `t` leads to the next scope under first arguments alone, each the start of a way of its own.
#[test]
fn a_type_that_leads_on_without_an_end_is_refused() {
    let ring = "scope ring(n: u64 = 0, t: u8[h] = .{});
const c := scope \"ring\"(.{ n = n + 1, t = .{} });
const h: u64 = c.h;
";
    let main = "scope main;\nconst a := scope \"ring\"(.{ n = 1, t = .{} });\n";
    let files = [("/project/main.nl", main), ("/project/ring.nl", ring)];
    let ScopesChecked { codes, made, files } = scopes_checked(&files.map(|(name, text)| (name.into(), text.into())));
    assert_eq!(codes, [Code::InstancesTooDeep]);
    assert!(made <= 8 * files * SCOPES_REPEATED_MAX, "{made} scopes");
}

/// The end that `ScopesMade` states, as `ScopeTable` counts all that any query makes: for each file four times the scopes
/// that one import may repeat, and the few that none does, however many ways lead round.
#[test]
fn a_program_without_an_end_of_scopes_makes_as_few_as_its_files_allow() {
    for (count, followers) in [(4, 2), (8, 2), (10, 2), (6, 5)] {
        let ScopesChecked { codes, made, files } = scopes_checked(&ring_of_files(count, followers));
        assert!(!codes.is_empty(), "{count} files are refused");
        assert_eq!(codes.iter().find(|&&code| code != Code::InstancesTooDeep), None, "and for nothing else");
        let bound = 4 * files * SCOPES_REPEATED_MAX + count * followers;
        assert!(made > SCOPES_REPEATED_MAX, "{count} files count the {made} scopes that they make");
        assert!(made <= bound, "{count} files with {followers} imports each make {made} scopes, over {bound}");
    }
}

/// The evaluation of each import ends just below or above a bound: around 256 scopes of a file, its double and beyond.
/// Every file of the ring starts one, and where each ends below what is refused only their sum shows it.
#[test]
fn a_ring_whose_clauses_hold_near_a_bound_makes_as_few_scopes_as_any() {
    let around = |rounds: usize| [4 * rounds - 1, 4 * rounds, 4 * rounds + 1].map(|limit| (4, limit));
    let around = [1, 255, 256, 257, 511, 512, 513, 1024].into_iter().flat_map(around);
    for (count, limit) in around.chain([(4, 2040), (20, 5000), (20, 9999), (20, 1_000_000)]) {
        let ScopesChecked { codes, made, files } = scopes_checked(&ring_of_clauses(count, limit));
        let bound = 4 * files * SCOPES_REPEATED_MAX + count;
        assert!(made <= bound, "{count} files up to {limit} make {made} scopes, over {bound}");
        assert_eq!(codes, [Code::InstancesTooDeep], "{count} files up to {limit}");
    }
    for limit in [1530, 3060, 6200] {
        let ScopesChecked { codes, made, files } = scopes_checked(&ring_of_defaults(6, limit));
        let bound = (3 + 1) * 2 * files * SCOPES_REPEATED_MAX + 6;
        assert!(made <= bound, "two defaults up to {limit} make {made} scopes, over {bound}");
        assert_eq!(codes, [Code::InstancesTooDeep], "two defaults up to {limit}");
    }
}

/// Each written import may lead to 256 scopes of a file again, so a ring of files, each of which starts one, has that
/// many for each of them.
#[test]
fn a_ring_that_ends_within_the_bound_has_every_scope_it_leads_to() {
    for limit in [1, 255, 1000, 1022] {
        let ScopesChecked { codes, made, .. } = scopes_checked(&ring_with_an_end(4, limit));
        assert_eq!(codes, [], "up to {limit}");
        assert!(made >= 4 * limit, "four imports lead to {limit} scopes each, together to {made}");
    }
    let ScopesChecked { codes, .. } = scopes_checked(&ring_with_an_end(4, 1040));
    assert_eq!(codes, [Code::InstancesTooDeep], "past 256 scopes of a file");
}

#[test]
fn a_scope_that_leads_to_ever_new_arguments_of_itself_is_an_error() {
    let ring = "scope ring(slots: u64 = 8);\n\npub const next := scope \"ring\"(.{ slots = slots + 1 });\n";
    let message = "ring.nl:3: this import leads to more than 256 sets of arguments for one scope";
    assert_eq!(errors(ring, "const ring := scope \"ring\"(.{ slots = 1 });\n"), [message]);
}

const COUNT_DOWN: &str = "scope ring(n: u64 = 0);
const s := scope \"ring\"(.{ n = if n == 0 { 0 } else { n - 1 } });
pub const v: u64 = n;
";

/// An import that stops at a scope of the one before it leads to all that this one led to.
#[test]
fn an_import_without_an_end_is_refused_wherever_it_stands() {
    let message = "ring.nl:2: this import leads to more than 256 sets of arguments for one scope";
    let import = |count: u64| format!("const from_{count} := scope \"ring\"(.{{ n = {count} }});\n");
    for [first, second] in [[200, 400], [400, 200], [258, 259]] {
        let main = import(first) + &import(second);
        assert_eq!(errors(COUNT_DOWN, &main), [message], "{first} and then {second}");
    }
    assert_eq!(errors(COUNT_DOWN, &(import(200) + &import(258))), [""; 0], "each ends within the bound");
}

/// The bound that ends a search is the one its error names, R-229.
#[test]
fn an_import_without_an_end_names_the_bound_it_met() {
    let of_files = |files: Vec<(String, String)>| {
        let files: Vec<(&str, &str)> = files.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
        let named: Vec<(&str, &str)> =
            files.into_iter().map(|(path, text)| (path.trim_start_matches("/project/"), text)).collect();
        errors_of(&named)
    };
    let together = "ring.nl:2: types and defaults of parameters lead to more than 65536 sets of arguments";
    assert_eq!(of_files(scopes_under_first_arguments(20, 250)), [together]);

    // Two files that lead to each other, each under fewer than 256 sets of arguments.
    let counts = |own: &str, other: &str| {
        let item = |name: &str, next: &str| format!("{name} = if n == 0 {{ 0 }} else {{ {next} }}");
        let (less, more) = (item("n", "n - 1"), item("j", "j + 1"));
        format!(
            "scope {own}(n: u64 = 0, t: u8[h] = .{{}}, j: u64 = 0);
const next := scope \"{other}\"(.{{ {less}, {more} }});
const typed := scope \"{other}\"(.{{ {less}, t = .{{}}, {more} }});
const h: u64 = if n == 0 {{ 1 }} else {{ next.w }};
pub const w: u64 = if n == 0 {{ 1 }} else {{ next.w }};
"
        )
    };
    let main = "scope main;\nconst start := scope \"left\"(.{ n = 300, t = .{} });\nconst read: u64 = start.w;\n";
    let (left, right) = (counts("left", "right"), counts("right", "left"));
    let through_both = "left.nl:2: this import repeats on a way of more than 256 imports through several scopes";
    assert_eq!(errors_of(&[("left.nl", &left), ("right.nl", &right), ("main.nl", main)]), [through_both]);
}

/// One mistake is one error, R-142: a default that needs its own parameter through an import, which has an argument for
/// it, and growth that overflows before it meets a bound.
#[test]
fn a_scope_that_needs_itself_is_one_error_with_its_steps() {
    let main = "const ring := scope \"ring\";\n";
    let circle = "`n` needs itself to be computed: `n` needs `s`, `s` needs `n`";
    for default in ["s.v", "if true { 3 } else { s.v }"] {
        let ring = format!(
            "scope ring(n: u64 = {default});\nconst s := scope \"ring\"(.{{ n = 4 }});\npub const v: u64 = n;\n"
        );
        assert_eq!(errors(&ring, main), [format!("ring.nl:1: {circle}")], "{default}");
    }
    let doubled = "scope ring(n: u64 = 1);\nconst s := scope \"ring\"(.{ n = n * 2 });\npub const v: u64 = s.v;\n";
    let endless = "ring.nl:2: what this import gives needs the import again under other arguments";
    assert_eq!(errors(doubled, "const ring := scope \"ring\"(.{ n = 3 });\n"), [endless]);
}

const SINGLE: &str = "scope ring(slots: u64 = 8);\n@single\n\npub const total: u64 = slots;\n";
const SINGLE_MESSAGE: &str = "`ring` is `@single`, and this import gives it a second set of arguments";

#[test]
fn a_single_scope_refuses_a_second_set_from_another_file_and_through_a_directory() {
    let middle = "scope middle;\n\npub const .{ total } := scope \"ring\"(.{ slots = 9 });\n";
    let main = "scope main;\n\nconst middle := scope \"middle\";\nconst ring := scope \"ring\";\n";
    let files = [("ring.nl", SINGLE), ("middle.nl", middle), ("main.nl", main)];
    assert_eq!(errors_of(&files), [format!("main.nl:4: {SINGLE_MESSAGE}")]);

    let beside = "scope main;\n\nconst lib := scope \"lib\";\nconst ring := scope \"lib/ring\"(.{ slots = 9 });\n";
    assert!(errors_of(&[("lib/ring.nl", SINGLE), ("main.nl", beside)]).is_empty(), "no name leads into the file");
    let through = format!("{beside}const total: u64 = lib.ring.total;\n");
    let found = errors_of(&[("lib/ring.nl", SINGLE), ("main.nl", &through)]);
    assert_eq!(found, [format!("main.nl:4: {SINGLE_MESSAGE}")]);
}

/// One import line under two sets of arguments of its own file is both places, so each is told with its arguments.
#[test]
fn a_single_scope_that_one_line_gives_two_sets_names_both() {
    let outer =
        "scope outer(slots: u64);\n\nconst ring := scope \"ring\"(.{ slots });\npub const total: u64 = ring.total;\n";
    let main =
        "scope main;\n\nconst a := scope \"outer\"(.{ slots = 1 });\nconst b := scope \"outer\"(.{ slots = 2 });\n";
    let (_, diagnostics) = project_check(&[("ring.nl", SINGLE), ("outer.nl", outer), ("main.nl", main)]);
    assert_eq!(diagnostics[0]["message"], SINGLE_MESSAGE);
    let labels = ["the second set, `ring(slots = 2)`", "the first set, `ring(slots = 1)`"];
    assert_eq!(labels_of_one(&diagnostics), labels);
}

/// The labels of the places that the one error names.
fn labels_of_one(diagnostics: &[Value]) -> Vec<&str> {
    let [error] = diagnostics else { panic!("one error: {diagnostics:?}") };
    let spans = error["spans"].as_array().expect("a diagnostic carries its spans");
    spans.iter().filter_map(|span| span["label"].as_str()).collect()
}

/// Two scopes of one file have their functions at one place, so each is told with its arguments.
#[test]
fn two_functions_that_scopes_of_one_file_attach_are_told_apart_by_the_arguments() {
    let key = "scope key;\n\npub const Key := struct { held: u64; };\n";
    let ring =
        "scope ring(slots: u64 = 8);\n\nconst .{ Key } := scope \"key\";\npub const Key.over := fn(self: Key) {};\n";
    let main = "scope main;\n\nconst key := scope \"key\";\nconst a := scope \"ring\"(.{ slots = 3 });\n\
        const b := scope \"ring\"(.{ slots = 2 });\nconst main := fn() { let held := key.Key.{ held = 1 }; held.over(); };\n";
    let (_, diagnostics) = project_check(&[("key.nl", key), ("ring.nl", ring), ("main.nl", main)]);
    let labels = labels_of_one(&diagnostics);
    assert!(labels.contains(&"one that may be meant, in `ring(slots = 3)`"), "{labels:?}");
    assert!(labels.contains(&"one that may be meant, in `ring(slots = 2)`"), "{labels:?}");
}

// ----------------------------------------------------------------------------------------------------------- tools

const MAIN_SOURCE: &str = "scope main;

const slots: u64 = 4;
const small := scope \"ring\"(.{ slots });
const large := scope \"ring\"(.{ slots = 1024, wide = true });
const .{ total } := scope \"ring\"(.{ slots = 16 });

const main := fn() {
    let ring := large.Ring.{};
    let sum := ring.count() + small.total + total + ring.items.count;
};
";

fn ring_program() -> Loaded {
    checked(MAIN_SOURCE, RING_SOURCE)
}

fn checked(main: &str, ring: &str) -> Loaded {
    let loaded = program(&[(MAIN, main), (RING, ring)]);
    for &file in loaded.database.files() {
        let diagnostics = loaded.database.file_check_diagnostics(file);
        assert!(diagnostics.is_empty(), "it checks: {diagnostics:?}\n{main}\n{ring}");
    }
    loaded
}

/// Where `inside` stands in the first `context` of the file at `path`.
#[derive(Clone, Copy)]
struct Spot<'text> {
    path: &'text str,
    context: &'text str,
    inside: &'text str,
}

/// The file and the byte of a spot.
fn place(loaded: &Loaded, Spot { path, context, inside }: Spot<'_>) -> (SourceFile, u32) {
    let file = loaded.database.file(Path::new(path)).expect("the program holds the file");
    let source = str::from_utf8(loaded.database.text(file).bytes()).expect("the file is UTF-8");
    let context_at = source.find(context).expect("the context stands");
    let inside_at = context.find(inside).expect("it is inside");
    (file, u32::try_from(context_at + inside_at).expect("the file is small"))
}

/// Each place as `<file>:<line>`.
fn lines(loaded: &Loaded, places: &[Location]) -> Vec<String> {
    let line = |place: &Location| {
        let before = &loaded.database.text(place.file).bytes()[..place.start as usize];
        let name = loaded.database.path(place.file).file_name().expect("a file has a name").display().to_string();
        format!("{name}:{}", before.iter().filter(|&&byte| byte == b'\n').count() + 1)
    };
    places.iter().map(line).collect()
}

#[test]
fn a_name_reached_through_arguments_is_defined_and_used_in_the_one_file() {
    let loaded = ring_program();
    let database = &loaded.database;
    for (context, inside, defined, used) in [
        ("large.Ring", "Ring", "ring.nl:3", vec!["main.nl:9", "ring.nl:9", "ring.nl:9"]),
        ("ring.count", "count", "ring.nl:9", vec!["main.nl:10"]),
        ("ring.items", "items", "ring.nl:4", vec!["main.nl:10"]),
        ("wide = true", "wide", "ring.nl:1", vec!["main.nl:5"]),
        ("scope \"ring\"(.{ slots = 1024", "\"ring\"", "ring.nl:1", vec!["main.nl:4", "main.nl:5", "main.nl:6"]),
    ] {
        let (file, offset) = place(&loaded, Spot { path: MAIN, context, inside });
        let named = query::target_at(database, file, offset).expect("a name stands there");
        let definition = query::definition(database, named.target).expect("it is declared");
        assert_eq!(lines(&loaded, &[definition]), [defined], "{context}");
        assert_eq!(lines(&loaded, &query::references(database, named.target)), used, "{context}");
    }
    let (file, offset) = place(&loaded, Spot { path: RING, context: "slots > 0", inside: "slots" });
    let slots = query::target_at(database, file, offset).expect("the clause names the parameter").target;
    let used = ["main.nl:4", "main.nl:5", "main.nl:6", "ring.nl:1", "ring.nl:4", "ring.nl:7", "ring.nl:10"];
    assert_eq!(lines(&loaded, &query::references(database, slots)), used);
}

#[test]
fn a_hover_names_the_arguments_of_the_scope_it_stands_in() {
    let loaded = ring_program();
    let (file, offset) = place(&loaded, Spot { path: MAIN, context: "large.Ring", inside: "Ring" });
    let described = describe(&loaded.database, file, offset).expect("`Ring` has a hover");
    assert!(described.facts.contains(&"size 1024, alignment 1".to_owned()), "{described:?}");
    assert!(described.facts.contains(&"in `ring(slots = 1024, wide = true)`".to_owned()), "{described:?}");
    let (file, offset) = place(&loaded, Spot { path: RING, context: "slots * 2", inside: "slots" });
    let described = describe(&loaded.database, file, offset).expect("`slots` has a hover");
    assert!(described.code.contains("slots: u64 = 8"), "{described:?}");
}

/// Main and ring after the rename, which check as they did before.
fn renamed(spot: Spot<'_>, new_name: &str) -> [String; 2] {
    let loaded = ring_program();
    let (file, offset) = place(&loaded, spot);
    let found = name_renamable(&loaded.database, file, offset).expect("it is not refused").expect("a name stands");
    let mut replacements = rename_replacements(&loaded.database, &found, new_name).expect("it is not refused");
    replacements.sort_by_key(|replacement| std::cmp::Reverse(replacement.location.start));
    let mut texts = [MAIN_SOURCE.to_owned(), RING_SOURCE.to_owned()];
    for Replacement { location, text } in replacements {
        let is_of_ring = loaded.database.path(location.file) == Path::new(RING);
        texts[usize::from(is_of_ring)].replace_range(location.start as usize..location.end as usize, &text);
    }
    checked(&texts[0], &texts[1]);
    texts
}

#[test]
fn a_rename_of_a_parameter_changes_the_scope_line_its_uses_and_each_import() {
    let expected_main = MAIN_SOURCE.replace("(.{ slots", "(.{ places").replace("places }", "places = slots }");
    let expected_ring = RING_SOURCE.replace("slots", "places");
    for (path, context) in [(RING, "slots: u64"), (RING, "slots > 0"), (RING, "return slots"), (MAIN, "slots = 1024")] {
        let after = renamed(Spot { path, context, inside: "slots" }, "places");
        assert_eq!(after, [expected_main.clone(), expected_ring.clone()], "started at `{context}`");
    }
}

/// An import with arguments in a file of `std/` that is read by its outline costs and says something only where the
/// program reads it, and what it then says is the phase that a scope line of such a file waits for.
#[test]
fn an_import_with_arguments_in_an_outlined_file_waits_for_its_reader() {
    let schema = "scope schema(models: u64 = 1);\npub const Store := struct { items: u8[models] = .{}; };\n";
    let base = "scope base;\npub const .{ Store } := scope \"std/schema\"(.{ models = MODELS });\n\
                pub const MODELS: u64 = absent;\npub const LIMIT: u64 = 3;\n";
    let check = |main: &str| {
        let library = ["schema.nl", "base.nl"].map(|name| Path::new("/toolchain").join(library_path(name)));
        let [schema_path, base_path] = library.each_ref().map(|path| path.to_str().expect("the path is text"));
        let loaded = program(&[(MAIN, main), (schema_path, schema), (base_path, base)]);
        let database = &loaded.database;
        let base = database.file(Path::new(base_path)).expect("the file is loaded");
        assert!(database.is_outlined(base), "the file is read by its outline");
        supported(|| {
            let errors_of = |&file: &SourceFile| database.file_check_diagnostics(file);
            database.files().iter().flat_map(errors_of).map(|error| error.message).collect::<Vec<String>>()
        })
    };
    let unread = "scope main;\nconst base := scope \"std/base\";\npub const limit: u64 = base.LIMIT;\n";
    assert_eq!(check(unread), Ok(Vec::new()));
    let read = "scope main;\nconst base := scope \"std/base\";\nconst Read := base.Store;\n\
                const main := fn() { let store: ?*base.Store = .none; };\n";
    assert_eq!(check(read), Err(NotSupported("P5")));
}

#[test]
fn a_rename_of_a_padded_parameter_writes_the_new_name_plain_at_each_import() {
    let ring = "scope ring(slot\\  _count: u64 = 8);\npub const total: u64 = slot_count;\n";
    let main = "scope main;\nconst ring := scope \"ring\"(.{ slot\\ _count = 3 });\nconst read := ring.total;\n";
    let loaded = program(&[(MAIN, main), (RING, ring)]);
    let (file, offset) = place(&loaded, Spot { path: RING, context: "u64 = slot_count", inside: "slot_count" });
    let found = name_renamable(&loaded.database, file, offset).expect("it is not refused").expect("a name stands");
    let replacements = rename_replacements(&loaded.database, &found, "places").expect("it is not refused");
    let written = |place: &Replacement| {
        let text = if loaded.database.path(place.location.file) == Path::new(RING) { ring } else { main };
        text[place.location.start as usize..place.location.end as usize].to_owned()
    };
    let mut found: Vec<String> = replacements.iter().map(written).collect();
    found.sort();
    assert_eq!(found, ["slot\\  _count", "slot\\ _count", "slot_count"]);
    assert!(replacements.iter().all(|replacement| replacement.text == "places"), "each is written plain");
}

#[test]
fn a_rename_of_the_constant_a_parameter_is_set_from_keeps_the_parameter() {
    let [main, ring] = renamed(Spot { path: MAIN, context: "const slots", inside: "slots" }, "places");
    assert_eq!(main, MAIN_SOURCE.replace("const slots", "const places").replace("{ slots }", "{ slots = places }"));
    assert_eq!(ring, RING_SOURCE);
}

#[test]
fn a_rename_of_what_a_file_under_arguments_declares_follows_every_import() {
    let [main, ring] = renamed(Spot { path: MAIN, context: "small.total", inside: "total" }, "bytes");
    assert_eq!(main, MAIN_SOURCE.replace("total", "bytes"));
    assert_eq!(ring, RING_SOURCE.replace("total", "bytes"));
}
