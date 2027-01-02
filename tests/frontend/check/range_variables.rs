//! The variable of a `for` over a range of untyped integers, R-261.

use super::super::check::{check_text, program_run};

/// The variable of a `for` over a range of untyped integers takes the type of its first use, R-261: an argument, an
/// operand, an index, an assignment, a field, behind an operator, in branches and in an inner loop.
#[test]
fn a_variable_of_an_untyped_range_takes_the_type_of_its_first_use() {
    let source = r#"scope main;
const io := scope "std/io";
const Point := struct { x: u16; };
const narrow := fn(x: u8) -> u32 { return x; };
const is_natural := fn(x: s32) -> b8 { return x >= 0; };
const same := fn(x: $T) -> T { return x; };
const pick := fn(x: u8) -> u32 { return 1; };
const pick := fn(x: s32) -> u32 { return 2; };
const option := fn(x: ?u8) -> u32 { return switch x { case .some(v): v; case .none: 0; }; };
const SUM: u32 = {
    let mut t: u32 = 0;
    for i in 0 .. 4 { t += i; }
    t
};
const argument := fn() -> u32 { let mut t: u32 = 0; for i in 0 .. 4 { t += narrow(i); } return t; };
const operand := fn() -> u64 { let mut t: u64 = 0; for i in 1 ..= 4 { t += i; } return t; };
const index := fn(v: Slice(*u32)) -> u32 { let mut t: u32 = 0; for i in 0 .. 3 { t += v[i]; } return t; };
const folded := fn(v: Slice(*u32)) -> u32 {
    let mut t: u32 = 0;
    for i in 0 .. 2 { t += v[i + 1] + v[2 - i]; }
    return t;
};
const assigned := fn() -> u16 { let mut p := Point.{ x = 1 }; for i in 0 .. 9 { p.x = i; } return p.x; };
const field := fn() -> u16 { let mut t: u16 = 0; for i in 0 .. 3 { let p := Point.{ x = i }; t += p.x; } return t; };
const nested := fn() -> u32 {
    let mut t: u32 = 0;
    for i in 0 .. 3 {
        for j in 0 .. 3 {
            let k: u8 = j;
            if i == j { t += narrow(i); }
        }
    }
    return t;
};
const late := fn() -> u32 {
    let mut t: u32 = 0;
    for i in 0 .. 3 {
        let k := i;
        for j in 0 .. 3 {
            if j == k { t += 1; }
        }
        t += narrow(i) + narrow(k);
    }
    return t;
};
const unused := fn() -> u32 {
    let mut t: u32 = 0;
    for _ in 0 .. 3 { t += 1; }
    for i in 0 .. 3 { let s := same(i); if is_natural(s) { t += 1; } }
    return t;
};
const wrapped := fn() -> u32 { let mut t: u32 = 0; for i in 0 .. 3 { t += option(i); } return t; };
const branch := fn(c: b8) -> u32 {
    let mut t: u32 = 0;
    for i in 0 .. 3 { let x: u32 = if c { i } else { 7 }; t += x; }
    return t;
};
const choice := fn() -> u32 { for i in 0 .. 1 { return pick(i); } return 0; };
const counts := fn() -> u32 { let mut t: u32 = 0; for i in 0 .. 3 { t += u32.(1) << i; t += 1 << i; } return t; };
const label := fn() -> u32 {
    let mut t: u32 = 0;
    for i in 0 .. 9 {
        for j in 0 .. 9 {
            if i == 3 { break i; }
            if j == 1 { continue i; }
            t += narrow(j) + narrow(i);
        }
    }
    return t;
};
const says := fn(name: String, holds: b8) { if not holds { io.println(name); } };
const main := fn() {
    let list: Array(u32, 3) = .{ 5, 6, 7 };
    says("constant", SUM == 6);
    says("argument", argument() == 6);
    says("operand", operand() == 10);
    says("index", index(list[..]) == 18);
    says("folded", folded(list[..]) == 26);
    says("assigned", assigned() == 8);
    says("field", field() == 3);
    says("nested", nested() == 3);
    says("late", late() == 9);
    says("unused", unused() == 6);
    says("wrapped", wrapped() == 3);
    says("branch", branch(true) + branch(false) == 24);
    says("choice", choice() == 2);
    says("counts", counts() == 14);
    says("label", label() == 3);
    io.println("done");
};
"#;
    let run = program_run("untyped_range_variables", source);
    assert_eq!((run.code, run.stdout.as_str()), (0, "done\n"), "{}", run.stderr);
}

/// A local that took its type from a variable before the first use that gives the variable another one gives no other
/// variable the type it had: it is of the variable's own, and so is what compares with it.
#[test]
fn a_variable_compared_with_a_local_of_another_takes_its_type() {
    let source = r#"scope main;
const io := scope "std/io";
const wide := fn(x: u32) -> u32 { return x; };
const inner_first := fn() -> u32 {
    let mut t: u32 = 0;
    for o in 0 .. 3 {
        for i in 0 .. 3 {
            let held := i;
            t += wide(i);
            if o == held { t += 1; }
        }
    }
    return t;
};
const three_deep := fn() -> u32 {
    let mut t: u32 = 0;
    for a in 0 .. 3 {
        for b in 0 .. 3 {
            let kept := b;
            for c in 0 .. 3 {
                let held := c;
                t += wide(c);
                if b == held { t += 1; }
            }
            if a == kept { t += 1; }
        }
    }
    return t;
};
const left_block := fn() -> u32 {
    let mut t: u32 = 0;
    let found := block:search {
        for i in 1 .. 4 {
            let held := i;
            t += wide(i);
            break search held;
        }
        wide(9)
    };
    for o in 0 .. 3 { if o == found { t += 1; } }
    return t;
};
const left_early := fn() -> u32 {
    let mut t: u32 = 0;
    let found := block:search {
        for i in 1 .. 4 {
            if t == 7 { break search i; }
            t += wide(i);
        }
        wide(2)
    };
    for o in 0 .. 3 { if o == found { t += 1; } }
    return t;
};
const main := fn() {
    if inner_first() == 12 { io.println("inner"); }
    if three_deep() == 39 { io.println("three"); }
    if left_block() == 2 { io.println("block"); }
    if left_early() == 7 { io.println("early"); }
};
"#;
    let run = program_run("held_range_variables", source);
    assert_eq!((run.code, run.stdout.as_str()), (0, "inner\nthree\nblock\nearly\n"), "{}", run.stderr);
}

/// What a variable of an untyped range is refused, each one error, and the range that its help writes.
#[test]
fn a_mistake_with_a_variable_of_an_untyped_range_is_one_error() {
    for (body, code, part, fixed) in [
        ("for i in 0 .. 300 { narrow(i); }", "N0010", "`300` is out of the range of `u8`", None),
        ("for i in -1 .. 4 { narrow(i); }", "N0010", "`-1` is out of the range of `u8`", None),
        ("for i in 0 .. 4 { let x: f32 = i; }", "N0009", "expected `f32`, found `s32`", None),
        ("for i in 0 .. 4 { let x: b8 = i; }", "N0009", "expected `b8`, found `s32`", None),
        ("for i in 0 .. 4 { let x := v[i]; let y: b8 = i; }", "N0009", "expected `b8`, found `u64`", None),
        ("for i in 0 .. 4 { let x := v[i + 1]; let y: b8 = i; }", "N0009", "expected `b8`, found `u64`", None),
        ("for i in 0 .. 4 { i = 3; }", "N0034", "`i` must be `let mut`", None),
        ("let y: f32 = 1.0; for i in 0 .. 4 { let x := y + i; }", "N0015", "takes `f32` and `s32`", None),
        ("let y: f32 = 1.0; for i in 0 .. 4 { let x := i + 1 == y; }", "N0015", "takes `s32` and `f32`", None),
        ("let w := 0 .. 4; for i in w { narrow(i); }", "N0009", "expected `u8`, found `s32`", None),
        ("for i in 'a' ..= 'c' { narrow(i); }", "N0009", "expected `u8`, found `char`", None),
        ("for i in 0 .. 4 { wide(i); narrow(i); }", "N0009", "expected `u8`, found `u32`", Some(("certain", "u8.(0)"))),
        (
            "for i in 0 .. 4 { let y := i; let x: s32 = i; wide(i); }",
            "N0009",
            "expected `u32`, found `s32`",
            Some(("suggested", "u32.(0)")),
        ),
        (
            "for i in 0 .. 4 { let x := v[i]; let y: s32 = i; }",
            "N0009",
            "expected `s32`, found `u64`",
            Some(("suggested", "s32.(0)")),
        ),
        (
            "let mut t: u32 = 0; for i in 2 .. 4 { let x: s32 = i; t += i; }",
            "N0015",
            "takes `u32` and `s32`",
            Some(("suggested", "u32.(2)")),
        ),
    ] {
        let source = format!(
            "scope main;\n\nconst narrow := fn(x: u8) {{}};\nconst wide := fn(x: u32) {{}};\n\
             const f := fn(v: Slice(*u32)) {{ {body} }};\n"
        );
        let (_, found) = check_text(&source);
        assert_eq!((found.len(), found[0]["code"].as_str()), (1, Some(code)), "{body}: {found:?}");
        let message = found[0]["message"].as_str().unwrap_or_default();
        assert!(message.contains(part), "{body}: {message}");
        let edit = &found[0]["edits"][0];
        let written = edit["applicability"].as_str().zip(edit["text"].as_str());
        assert_eq!(written, fixed, "{body}: {found:?}");
    }
}
