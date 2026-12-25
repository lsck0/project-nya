//! `crates/frontend/src/instances/graph.rs`: the sets of types and functions that all lead to each other.

use super::super::check::depth::{checked, program, row_of_calls};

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

/// Functions that a body calls one by one and that all lead to one long row take linear work too, whichever stands
/// first, also past the 4,096 instances from which on their lists of arguments are counted, R-311.
#[test]
fn functions_that_share_a_long_row_take_linear_work() {
    let shared = |count: usize, next_of: &dyn Fn(usize) -> String| {
        let functions = (0..count).map(|index| format!("const q{index} := fn(value: $T) {{ {} }};\n", next_of(index)));
        let calls: String = (0..count).map(|index| format!("q{index}(true); ")).collect();
        program(&format!("{}{}", row_of_calls(count), functions.collect::<String>()), &calls)
    };
    let row = |count: usize| shared(count, &|_| "h0(value);".to_owned());
    let before = |index: usize| if index == 0 { String::new() } else { format!("q{}(value);", index - 1) };
    let one_another = |count: usize| shared(count, &before);
    let shapes: [(&str, &dyn Fn(usize) -> String); 2] = [("row", &row), ("one_another", &one_another)];
    for (name, source_of) in shapes {
        let [below, above] = [1_500, 6_000].map(|count| checked(&source_of(count)).work);
        assert!(above < 6 * below, "{name}: {below}, {above}");
    }
}
