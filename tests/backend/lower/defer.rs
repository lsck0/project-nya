//! `defer`, R-056: every way out of a block, natively, each leaving the digits of what ran, in order.

use super::source_run;

const EXITS: &str = r#"scope main;

const io := scope "std/io";

const Pair := struct {
    left: u64;
    right: u64;
};

const push := fn(digits: *mut u64, digit: u64) {
    *digits = *digits * 10 + digit;
};

const show := fn(found: u64, wanted: u64, name: String) {
    if found != wanted { io.println("WRONG"); }
    io.println(name);
};

// Out of a loop inside a labelled block inside a loop: each exit runs exactly what it leaves, the innermost first.
const leaves := fn(digits: *mut u64, way: u64) -> u64 {
    defer push(digits, 1);
    let mut round: u64 = 0;
    loop:outer {
        if round == 2 { break; }
        round += 1;
        defer push(digits, 2);
        let taken: u64 = block:inner {
            defer push(digits, 3);
            loop {
                defer push(digits, 4);
                switch way {
                    case 0: { return round; };
                    case 1: { break; };
                    case 2: { break inner 7; };
                    case 3: { break outer; };
                    case _: { continue outer; };
                }
            }
            8
        };
        push(digits, taken);
    }
    return 9;
};

const pair_built := fn() -> Pair {
    let mut pair: Pair = .{ left = 1, right = 2 };
    defer pair.left = 8;
    defer pair = .{ left = 9, right = 9 };
    return pair;
};

const block_value := fn(digits: *mut u64) -> u64 {
    let mut count: u64 = 5;
    let taken := block:value {
        defer push(digits, count);
        defer count = 6;
        break value count;
    };
    return taken;
};

const nested := fn(digits: *mut u64) {
    defer {
        defer push(digits, 1);
        let count: u64 = 4;
        for index in 0..count {
            defer push(digits, index);
            if index == 2 { break; }
        }
        push(digits, 5);
    }
    if *digits == 0 {
        defer push(digits, 6);
        push(digits, 7);
    }
    push(digits, 8);
};

const sought := fn(digits: *mut u64, holds: b8) -> ?u64 {
    defer(.error) push(digits, 1);
    defer(.success) push(digits, 2);
    defer push(digits, 3);
    if holds {
        defer(.error) push(digits, 4);
        return .some(1);
    }
    {
        defer(.error) push(digits, 5);
        defer(.success) push(digits, 6);
    }
    return .none;
};

const main := fn() {
    let mut digits: u64 = 0;
    show(leaves(&mut digits, 0), 1, "the returned value");
    show(digits, 4321, "a return leaves every block");
    digits = 0;
    show(leaves(&mut digits, 1), 9, "the value after the loop");
    show(digits, 4_382_43_821, "a break leaves the loop");
    digits = 0;
    show(leaves(&mut digits, 2), 9, "the value after the block");
    show(digits, 4_372_43_721, "a break with a value leaves the block");
    digits = 0;
    show(leaves(&mut digits, 3), 9, "the value after the outer loop");
    show(digits, 4321, "a break leaves the outer loop");
    digits = 0;
    show(leaves(&mut digits, 4), 9, "the value after its iterations");
    show(digits, 4_324_321, "a continue leaves an iteration");
    let pair := pair_built();
    show(pair.left * 10 + pair.right, 12, "a returned struct is built first");
    digits = 0;
    show(block_value(&mut digits), 5, "a block's value is built first");
    show(digits, 6, "a deferred operand is read at the exit");
    digits = 0;
    nested(&mut digits);
    show(digits, 76_801_251, "a deferred block has its own");
    digits = 0;
    let some := sought(&mut digits, true);
    show(digits, 32, "a value returned is a success");
    digits = 0;
    let none := sought(&mut digits, false);
    show(digits, 631, "a block left at its end is a success, `.none` returned a failure");
};
"#;

#[test]
fn every_way_out_of_a_block_runs_what_it_defers() {
    let run = source_run("defer_exits", EXITS.as_bytes());
    assert_eq!(run.code, 0, "{}", run.stderr);
    let lines: Vec<&str> = run.stdout.lines().collect();
    assert_eq!((lines.len(), lines.contains(&"WRONG")), (16, false), "{}", run.stdout);
}

/// A deferred statement that traps ends the path at its own site.
#[test]
fn a_trapping_deferred_statement_names_its_own_site() {
    let source = "scope main;\n\nconst half := fn(by: u64) -> u64 {\n    let mut whole: u64 = 8;\n    \
                  defer whole = whole / by;\n    if by == 0 { return 1; }\n    return whole;\n};\n\n\
                  const main := fn() {\n    let first := half(2);\n    let second := half(0);\n};\n";
    let run = source_run("defer_trap", source.as_bytes());
    assert_eq!(run.code, 101, "{}", run.stderr);
    assert!(run.stderr.starts_with("trap: division at "), "{}", run.stderr);
    assert!(run.stderr.lines().next().is_some_and(|line| line.ends_with(":5:25")), "{}", run.stderr);
}
