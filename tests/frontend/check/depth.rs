//! `crates/frontend/src/check/depth.rs`: how deep the types and the calls of generics instantiate one another, R-311.

use std::path::Path;

use harness::jobs::deep_stack_run;
use harness::sim::Seed;
use serde_json::Value;

use super::super::check::{check_run, check_run_with, codes_and_lines, platform_with_std, primary_span};

/// A function calling itself over ever larger arguments is one error at the call that grows them, R-311.
#[test]
fn endless_instances_stop_at_their_depth() {
    let platform = platform_with_std(Seed(0));
    let source = "scope main;\n\nconst deep := fn(value: *$T) { deep(&value); };\n\
                  const f := fn(value: *u8) { deep(value); };\n";
    let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
    assert_eq!((code, codes_and_lines(&diagnostics)), (1, vec![("N0050".to_owned(), 3)]), "{diagnostics:?}");
    let message = "`deep` instantiates itself without end, and instances nest at most 64 deep: its argument `T` is \
                   `u8`, then `*u8`, then `**u8`, and so on";
    assert_eq!(diagnostics[0]["message"], message);
}

/// The errors of `declarations` before a `main` of `statements`: each code with the text its primary label marks.
pub(super) fn errors_marked(declarations: &str, statements: &str) -> Vec<(String, String)> {
    let source = format!(
        "scope main;\n\nconst Pair := struct(T: type) {{ left: T; right: T; }};\n{declarations}\n\
         const main := fn() {{\n    {statements}\n}};\n"
    );
    let (_, _, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    diagnostics.iter().map(|diagnostic| code_and_marked(diagnostic, &source)).collect()
}

/// An error's code with the text its primary label marks.
fn code_and_marked(diagnostic: &Value, source: &str) -> (String, String) {
    let span = primary_span(diagnostic);
    let [start, end] = ["byte_start", "byte_end"].map(|end| span[end].as_u64().expect("a byte") as usize);
    (diagnostic["code"].as_str().unwrap_or_default().to_owned(), source[start..end].to_owned())
}

/// Functions that instantiate one another without end are one error, at the call that grows the argument, whatever the
/// size of the types they reach and however many calls each makes, R-311.
#[test]
fn endless_calls_are_one_error_at_the_call_that_grows() {
    let doubles = "const depth := fn(value: $T, levels: u32) -> u32 {\n    if levels == 0 { return 0; }\n    \
                   let doubled: Pair(T) = .{ left = value, right = value };\n    return 1 + depth(doubled, levels - 1);\n};";
    let two_calls = "const grow := fn(value: *$T) { let held := &value; grow(&held); grow(&value); };";
    let mutual = "const even := fn(value: $T) { odd(value); };\nconst odd := fn(value: $T) { even(&value); };";
    let two_ways = "const grow := fn(value: $T) { grow(&value); let held: ?T = value; grow(held); };";
    let helper = "const show := fn(value: $T) { };\nconst grow := fn(value: $T) { show(value); grow(&value); };";
    let helper_after = "const show := fn(value: $T) { };\nconst grow := fn(value: $T) { grow(&value); show(value); };";
    let two_helpers = "const print := fn(value: $T) { };\nconst show := fn(value: $T) { print(value); };\n\
                       const grow := fn(value: $T) { show(value); grow(&value); show(&value); };";
    let slices = "const grow := fn(value: $T) { let pair: T[2] = .{ value, value }; let one := pair[0..1]; \
                  grow(&value); };";
    for (declarations, statement, called) in [
        (doubles, "if depth(u8.(7), 3) == 3 {}", "depth"),
        (two_calls, "let one: u8 = 1; grow(&one);", "grow"),
        (mutual, "even(true); odd(true);", "even"),
        (two_ways, "grow(true);", "grow"),
        (helper, "grow(true);", "grow"),
        (helper_after, "grow(true);", "grow"),
        (two_helpers, "grow(true);", "grow"),
        (slices, "grow(true);", "grow"),
    ] {
        let expected = vec![("N0050".to_owned(), called.to_owned())];
        assert_eq!(errors_marked(declarations, statement), expected, "{declarations}");
    }
}

/// What a check of a program came to: each error's code with the text its primary label marks, and as `work` how many
/// queries ran, instances were met, bodies were searched for constants and steps lead from one type's parameter to
/// another's, which is what a check that grows with its instances spends its time on.
struct Checked {
    errors: Vec<(String, String)>,
    messages: Vec<String>,
    work: u64,
}

const WORK_COUNTERS: [&str; 3] = ["check.instances_met", "check.bodies_searched", "check.growth_steps"];

fn checked(source: &str) -> Checked {
    const TRACE_PATH: &str = "trace.json";
    let platform = platform_with_std(Seed(0));
    let (_, _, diagnostics) = check_run_with(&platform, source.as_bytes(), &["-compiler_trace", TRACE_PATH]);
    let trace = platform.files.read(Path::new(TRACE_PATH)).expect("the trace is written");
    let trace: Value = serde_json::from_slice(&trace).expect("the trace is JSON");
    let events = trace["traceEvents"].as_array().expect("the trace holds traceEvents");
    let queries = events.iter().filter(|event| event["ph"] == "B").count() as u64;
    let counted = WORK_COUNTERS.iter().map(|&name| {
        let totals = events.iter().filter(|event| event["ph"] == "C" && event["name"] == name);
        totals.filter_map(|event| event["args"]["value"].as_u64()).max().unwrap_or(0)
    });
    let message = |found: &Value| found["message"].as_str().unwrap_or_default().to_owned();
    Checked {
        errors: diagnostics.iter().map(|found| code_and_marked(found, source)).collect(),
        messages: diagnostics.iter().map(message).collect(),
        work: queries + counted.sum::<u64>(),
    }
}

fn program(declarations: &str, statements: &str) -> String {
    format!("scope main;\n\n{declarations}\nconst main := fn() {{\n    {statements}\n}};\n")
}

/// `count` functions that each call all of them, over a pointer to their argument and over an optional of it.
fn functions_growing_in_two_ways(count: usize) -> String {
    let calls: String =
        (0..count).map(|to| format!(" f{to}(&value); let held{to}: ?T = value; f{to}(held{to});")).collect();
    (0..count).map(|from| format!("const f{from} := fn(value: $T) {{{calls} }};\n")).collect()
}

/// The most work a check of any endless program below takes; one without instances takes a few hundred.
const ENDLESS_WORK_MAX: u64 = 10_000;

/// In however many ways a program's instances grow, they are one error within bounded work, R-311: those of functions,
/// of the functions a constant or a count of a type runs, and of types held by value.
#[test]
fn a_program_that_grows_in_any_number_of_ways_is_one_error_within_bounded_work() {
    let five_ways = "const f := fn(value: $T) { f(&value); let a: ?T = value; f(a); let b: T[2] = .{ value, value }; f(b); \
                     let c: ?*T = &value; f(c); let d: T[3] = .{ value, value, value }; f(d); };";
    let grow = "const grow := fn(value: $T) -> u64 { return grow(&value); };\nconst N: u64 = grow(true);";
    let grow_until = "const grow := fn(value: $T, n: u64) -> u64 { if n == 0 { return 0; } return grow(&value, n - 1); \
                      };\nconst N: u64 = grow(true, 1000000);";
    let nest = "const Nest := struct(T: type) { left: Nest(?T); right: Nest(*T); };";
    let nest_used = format!("{nest}\nconst f := fn(value: Nest(u8)) {{ }};");
    let nest_mutual = "const First := struct(T: type) { left: Second(?T); right: Second(*T); };\n\
                       const Second := struct(T: type) { left: First(?T); right: First(*T); };\n\
                       const f := fn(value: First(u8)) { };";
    let nest_through = "const Keep := struct(T: type) { value: T; };\n\
                        const Nest := struct(T: type) { left: Keep(Nest(?T)); right: Keep(Nest(*T)); };\n\
                        const f := fn(value: Nest(u8)) { };";
    let nest_union = "const Nest := union(T: type) { none; left: (Nest(?T), u8); right: Nest(T[2]); };";
    let [one, two, three, six] = [1, 2, 3, 6].map(functions_growing_in_two_ways);
    for (declarations, statement, marked) in [
        (one.as_str(), "f0(true);", "f0"),
        (&two, "f0(true);", "f1"),
        (&three, "f0(true);", "f2"),
        (&six, "f0(true);", "f5"),
        (five_ways, "f(true);", "f"),
        (grow, "let a := N;", "grow"),
        (grow_until, "let a := N;", "grow"),
        (grow, "let a: u8[N] = .{};", "grow"),
        (nest, "", "Nest"),
        (&nest_used, "", "Nest"),
        (nest_mutual, "", "Second"),
        (nest_through, "", "Nest"),
        (nest_union, "let nest: Nest(u8) = .none;", "Nest"),
    ] {
        let checked = checked(&program(declarations, statement));
        assert_eq!(checked.errors, [("N0050".to_owned(), marked.to_owned())], "{declarations}: {:?}", checked.messages);
        assert!((1..ENDLESS_WORK_MAX).contains(&checked.work), "{declarations}: {}", checked.work);
    }
}

/// `h0` to `h<count>`, each a generic function that calls the next over its own argument.
fn row_of_calls(count: usize) -> String {
    let call = |index: usize| format!("const h{index} := fn(value: $T) {{ h{}(value); }};\n", index + 1);
    (0..count).map(call).collect::<String>() + &format!("const h{count} := fn(value: $T) {{ }};\n")
}

/// A program that ends is accepted however many instances one function has, however long the row of calls to them is
/// and whichever declaration stands first, R-311.
#[test]
fn a_program_that_ends_is_accepted_in_any_order() {
    let functions: String = (0..65).map(|index| format!("const g{index} := fn(value: b8) {{ }};\n")).collect();
    let calls: String = (0..65).map(|index| format!(" apply(value, g{index});")).collect();
    let applied = format!(
        "{}{functions}const apply := fn(value: $T, $f: fn(value: T)) {{ f(value); }};\n\
         const spread := fn(value: b8) {{{calls} }};",
        row_of_calls(80)
    );
    let near = "const near := fn() { h40(true); };";
    let far = "const far := fn() { h0(true); };";
    for (first, second) in [(near, far), (far, near)] {
        let source = program(&format!("{applied}\n{first}\n{second}"), "apply(true, spread);");
        assert_eq!(checked(&source).errors, [], "{first}");
    }
}

/// The error and its place follow from the program alone, whichever of its functions and starts stands first, R-311.
#[test]
fn the_order_of_declarations_does_not_move_the_error() {
    let starts = ["const s := fn() { a(true); };", "const t := fn() { let c: u8 = 1; b(c); };"];
    for functions in [
        ["const a := fn(value: $T) { b(&value); };", "const b := fn(value: $T) { a(&value); };"],
        ["const a := fn(value: $T) { b(&value); };", "const b := fn(value: $T) { a(value); };"],
    ] {
        let ordered = [
            [functions[0], functions[1], starts[0], starts[1]],
            [functions[0], functions[1], starts[1], starts[0]],
            [functions[1], functions[0], starts[0], starts[1]],
            [starts[1], functions[1], starts[0], functions[0]],
        ];
        let found = ordered.map(|declarations| checked(&program(&declarations.join("\n"), "")));
        for other in &found {
            assert_eq!(other.errors.len(), 1, "{:?}", other.messages);
            assert_eq!((&other.errors, &other.messages), (&found[0].errors, &found[0].messages));
        }
    }
}

/// Types that hold one another, closed to a ring or not and grown at each step or not, and functions that call one
/// another take work linear in their number, R-311.
#[test]
fn a_row_of_instances_takes_linear_work() {
    let types = |count: usize, argument: &str, last: &str| -> String {
        let row = (0..count).map(|index| {
            let next = if index + 1 < count { format!("G{}({argument})", index + 1) } else { last.to_owned() };
            format!("const G{index} := struct(T: type) {{ value: T; next: ?*{next}; }};\n")
        });
        row.collect()
    };
    let ring = |count: usize| program(&types(count, "T", "G0(T)"), "");
    let ring_grown = |count: usize| program(&types(count, "T", "G0(T[2])"), "");
    let row_grown = |count: usize| program(&types(count, "T[2]", "T"), "");
    let calls = |count: usize| program(&row_of_calls(count), "h0(true);");
    let shapes: [(&str, &dyn Fn(usize) -> String); 4] =
        [("ring", &ring), ("ring_grown", &ring_grown), ("row_grown", &row_grown), ("calls", &calls)];
    for (name, source_of) in shapes {
        let [first, second, third] = [200, 400, 800].map(|count| checked(&source_of(count)).work);
        assert!(first > 200, "{name}: {first}");
        assert_eq!(third - second, 2 * (second - first), "{name}: {first}, {second}, {third}");
    }
}

/// Instances that double at each level and end at last are refused once no machine could check them all, R-311.
#[test]
fn instances_that_double_too_often_are_one_error() {
    let doubling = |levels: usize| {
        let level = |index: usize| {
            let next = index + 1;
            format!("const d{index} := fn(value: $T) {{ d{next}(&value); let held: ?T = value; d{next}(held); }};\n")
        };
        (0..levels).map(level).collect::<String>() + &format!("const d{levels} := fn(value: $T) {{ }};\n")
    };
    assert_eq!(checked(&program(&doubling(6), "d0(true);")).errors, []);
    let refused = checked(&program(&doubling(40), "d0(true);"));
    assert_eq!(refused.errors.len(), 1, "{:?}", refused.messages);
    let message = "the program leads to too many instances that nest in one another, up to `d";
    assert!(refused.messages[0].starts_with(message), "{:?}", refused.messages);
    assert!(refused.work < ENDLESS_WORK_MAX, "{}", refused.work);
}

/// Every pointer counts in what an instance of a function or of a clause is over, R-311, and the message names the
/// type.
#[test]
fn an_argument_nested_too_deep_is_one_error_at_its_use() {
    let given = |count: usize| {
        format!("const f := fn(value: $T) {{ }};\nconst h := fn(value: {}u8) {{ f(value); }};", "*".repeat(count))
    };
    assert_eq!(checked(&program(&given(64), "")).errors, []);
    let refused = checked(&program(&given(65), ""));
    assert_eq!(refused.errors, [("N0050".to_owned(), "f".to_owned())]);
    assert_eq!(refused.messages, ["`f` is instantiated over `****...`, in which more than 64 types nest"]);
    let clause = given(70).replace("fn(value: $T) { }", "fn(value: $T) requires g(T) { }")
        + "\nconst g := fn(T: type) -> b8 { let held: ?T = .none; return true; };";
    let refused = checked(&program(&clause, ""));
    let reason = "which is asked over a type in which more than 64 types nest";
    assert_eq!(refused.messages.len(), 1, "{:?}", refused.messages);
    assert!(refused.messages[0].ends_with(reason), "{:?}", refused.messages);
}

/// Functions whose clause calls the next one: entries that are asked within one another take the thread's stack, so
/// their number is bounded and one more is an error, whether the types grow or not.
#[test]
fn a_long_row_of_clauses_ends_before_the_stack_does() {
    let row = |count: usize| {
        let step = |index: usize| {
            format!(
                "const q{index} := fn(value: $T) requires g{index}(T) {{}};\n\
                 const g{index} := fn(T: type) -> b8 {{ q{}(1); return true; }};\n",
                index + 1
            )
        };
        (0..count).map(step).collect::<String>() + &format!("const q{count} := fn(value: $T) {{ }};\n")
    };
    let ring = |count: usize| {
        let step = |index: usize| {
            let held = if index + 1 == count { "??T" } else { "?T" };
            format!(
                "const q{index} := fn(value: ?$T) requires g{index}(T) {{}};\n\
                 const g{index} := fn(T: type) -> b8 {{ let held: {held} = .none; q{}(held); return true; }};\n",
                (index + 1) % count
            )
        };
        (0..count).map(step).collect::<String>()
    };
    let in_ring = "let one: ?u8 = .none; q0(one);";
    let [ended, long, few, many] = deep_stack_run(|| {
        [
            checked(&program(&row(300), "q0(1);")),
            checked(&program(&row(1000), "q0(1);")),
            checked(&program(&ring(4), in_ring)),
            checked(&program(&ring(40), in_ring)),
        ]
    });
    assert_eq!(ended.errors, []);
    for (refused, reason) in [
        (long, "asks for more than 800 others in a row"),
        (few, "needs itself over ever larger types, and instances nest at most 64 deep"),
        (many, "asks for more than 800 others in a row"),
    ] {
        assert_eq!(refused.messages.len(), 1, "{:?}", refused.messages);
        assert!(refused.messages[0].ends_with(reason), "{:?}", refused.messages);
    }
}

/// A constant that needs itself is that error, R-198, where the first way to it passes the depth and a shorter one does
/// not.
#[test]
fn a_circular_constant_behind_a_long_row_of_calls_needs_itself() {
    let call = |index: usize| {
        let signature = "fn(value: $T, $f: fn(n: u64) -> u64) -> u64";
        format!("const h{index} := {signature} {{ return h{}(value, f); }};\n", index + 1)
    };
    let row: String = (0..80).map(call).collect();
    for circle in [
        "const FIRST: u64 = h0(true, of) + h40(true, of);",
        "const FIRST: u64 = SECOND;\nconst SECOND: u64 = h0(true, of) + h40(true, of);",
    ] {
        let source = format!(
            "scope main;\n\n{circle}\n{row}const h80 := fn(value: $T, $f: fn(n: u64) -> u64) -> u64 {{ return f(1); \
             }};\nconst of := fn(n: u64) -> u64 {{ return FIRST + n; }};\nconst main := fn() {{ let c: u64 = FIRST; }};\n"
        );
        let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
        let codes: Vec<String> = codes_and_lines(&diagnostics).into_iter().map(|(code, _)| code).collect();
        assert_eq!((code, codes), (1, vec!["N0041".to_owned()]), "{diagnostics:?}");
    }
}

/// A constant over a type that grows its own argument has the type's one error, and its evaluation ends, R-311.
#[test]
fn a_constant_of_a_growing_type_ends_in_the_type_s_error() {
    let level = "const Level := struct(T: type) { value: T; next: ?*Level(T[2]); };\n\
                 const FIRST: Level(u8) = .{ value = 1, next = .none };";
    let expected = [("N0050".to_owned(), "Level".to_owned())];
    assert_eq!(errors_marked(level, "let first := FIRST;"), expected);
}

/// A type that holds itself behind a pointer over an ever larger argument is one error where the member writes it,
/// used or not, R-311; an argument that stays, trades its place or is given anew ends.
#[test]
fn a_type_that_grows_its_own_argument_is_one_error() {
    for (declarations, held) in [
        ("const Level := struct(T: type) { value: T; next: ?*Level(Pair(T)); };", "Level"),
        ("const Level := struct(T: type) { same: ?*Level(T); next: ?*Level(T[2]); };", "Level"),
        ("const Tree := union(T: type) { leaf: T; node: *Tree(*T); };", "Tree"),
        ("const Swap := struct(A: type, B: type) { next: ?*Swap(B, A[2]); };", "Swap"),
        ("const Call := struct(T: type) { next: ?fn(value: *Call(?T)); };", "Call"),
        (
            "const First := struct(T: type) { next: ?*Second(T[2]); };\n\
             const Second := struct(T: type) { next: ?*First(T); };",
            "Second",
        ),
    ] {
        assert_eq!(errors_marked(declarations, ""), [("N0050".to_owned(), held.to_owned())], "{declarations}");
    }
    for declarations in [
        "const List := struct(T: type) { value: T; next: ?*List(T); };",
        "const Swap := struct(A: type, B: type) { next: ?*Swap(B, A); pairs: ?*Pair(Pair(A)); };",
        "const Reset := struct(T: type) { value: T; next: ?*Reset(u8[2]); };",
        "const Outer := struct(T: type) { next: ?*Inner(T[2]); };\n\
         const Inner := struct(T: type) { value: T; back: ?*Outer(u8); };",
    ] {
        assert_eq!(errors_marked(declarations, ""), [], "{declarations}");
    }
}

/// A body that makes a value of a `Holder`, whose member is a box.
const HOLDER_USED: &str = "let holder: Holder = .{ held = .{ value = .none } };";

/// A type written deeper than instances nest is one error at what holds it, by value or in a body, R-311.
#[test]
fn a_type_written_deeper_than_instances_nest_is_one_error() {
    const BOX: &str = "const Box := struct(T: type) { value: ?*T; };";
    let boxed = |count: usize| format!("{}u8{}", "Box(".repeat(count), ")".repeat(count));
    let holder = |count: usize| format!("{BOX}\nconst Holder := struct {{ held: {}; }};", boxed(count));
    assert_eq!(errors_marked(&holder(64), HOLDER_USED), []);
    let expected = |name: &str| [("N0050".to_owned(), name.to_owned())];
    for count in [65, 70] {
        assert_eq!(errors_marked(&holder(count), HOLDER_USED), expected("Holder"), "{count}");
    }
    let in_body = errors_marked(BOX, &format!("let held: {} = .{{ value = .none }};", boxed(70)));
    assert_eq!(in_body, expected("main"));
    // The type that is written nests as deep as it may, and what it holds by value deeper.
    let twice = format!(
        "{BOX}\nconst Twice := struct(T: type) {{ value: Box(Box(T)); }};\nconst Holder := struct {{ held: Twice({}); }};",
        boxed(63)
    );
    let used = "let holder: Holder = .{ held = .{ value = .{ value = .none } } };";
    assert_eq!(errors_marked(&twice, used), expected("Holder"));
    let generic = format!("{BOX}\nconst Holder := struct(T: type) {{ held: {}; }};", boxed(70).replace("u8", "T"));
    let used = "let holder: Holder(u8) = .{ held = .{ value = .none } };";
    assert_eq!(errors_marked(&generic, used), expected("Holder"));
}

/// A value read from a type that holds one nested too deep has that type's error alone, and a pointer to one, which
/// nothing lays out, has none, R-311.
#[test]
fn a_deep_type_is_reported_where_a_value_of_it_is_held() {
    let boxed = format!("{}u8{}", "Box(".repeat(70), ")".repeat(70));
    let around = |rest: &str| {
        format!(
            "const Box := struct(T: type) {{ value: ?*T; }};\nconst id := fn(value: $T) -> T {{ return value; }};\n{rest}"
        )
    };
    let holder = around(&format!("const Holder := struct {{ held: {boxed}; }};"));
    let expected = [("N0050".to_owned(), "Holder".to_owned())];
    assert_eq!(errors_marked(&holder, &format!("{HOLDER_USED} let read := id(holder.held);")), expected);
    let in_body = format!("let held: {boxed} = .{{ value = .none }}; let read := id(held);");
    assert_eq!(errors_marked(&around(""), &in_body), [("N0050".to_owned(), "main".to_owned())]);
    for behind in
        [format!("const f := fn(value: *{boxed}) {{ }};"), format!("const Far := struct {{ held: ?*{boxed}; }};")]
    {
        assert_eq!(errors_marked(&around(&behind), ""), [], "{behind}");
    }
}

/// A pointer, an array and `?` are no instances of a type constructor, so none of them counts as a level of a type
/// that a declaration holds, R-311.
#[test]
fn only_type_constructors_nest_a_type_deeper() {
    let nested = |around: &str, count: usize| format!("{}u8{}", around.repeat(count), ")".repeat(count));
    for (written, is_refused) in [
        (nested("Box(?*", 64), false),
        (nested("Box(?*", 65), true),
        (format!("Box({}u8)", "*".repeat(100)), false),
        (format!("Box({}u8)", "?".repeat(100)), false),
    ] {
        let holder =
            format!("const Box := struct(T: type) {{ value: ?*T; }};\nconst Holder := struct {{ held: {written}; }};");
        assert_eq!(errors_marked(&holder, HOLDER_USED).len(), usize::from(is_refused), "{written}");
    }
}
