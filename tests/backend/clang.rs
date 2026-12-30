//! `crates/nya_native/src/clang.rs`, clang's facade, through the binder that alone reads headers with it: a header it
//! cannot take whole ends in an error or its binding, never in a dead process, R-304.

use std::fmt::Write as _;

use frontend::diagnostic::Severity;

use super::bind::bind_text;

/// Each of these costs what its length does: none doubles at a step, none overflows a stack, none kills clang.
#[test]
fn r304_a_hostile_header_ends() {
    let mut nested = String::from("struct S0 { int a; };\ntypedef void (*F0)(int);\n");
    for step in 1..200 {
        let before = step - 1;
        let _ = writeln!(nested, "struct S{step} {{ struct S{before} a[1], b[1]; void (*call)(F{before}); }};");
        let _ = writeln!(nested, "typedef void (*F{step})(F{before}, F{before});");
        // Past what a C object can hold clang itself stops.
        if step % 40 == 0 {
            let _ = writeln!(nested, "#undef STEP\n#define STEP {step}");
        }
    }
    let nested = nested.replace("struct S", "union S");
    for (header, is_refused) in [
        (nested, false),
        (format!("extern int {}deep;", "*".repeat(1_000_000)), true),
        (format!("extern int deep{};", "[1]".repeat(1_000_000)), true),
        ("#pragma clang __debug crash\nint kept(void);".to_owned(), false),
        ("#pragma clang __debug overflow_stack\nint kept(void);".to_owned(), false),
    ] {
        let binding = bind_text("hostile", &header);
        assert_eq!(binding.interfaces.is_empty(), is_refused, "{:.80}: {:?}", header, binding.diagnostics);
    }
}

#[test]
fn r304_a_header_that_ends_inside_a_declaration_is_an_error() {
    for header in ["#define LIMIT 4\nstruct Open { int a;", "#define LIMIT 4\nstatic inline int open(void) { return 1;"]
    {
        let binding = bind_text("open", header);
        assert_eq!(binding.interfaces, [], "{header}");
        assert!(binding.diagnostics.iter().any(|found| found.severity == Severity::Error), "{header}");
    }
}

/// C allows each of these, since none is ever used.
#[test]
fn r304_a_macro_of_more_tokens_than_clang_can_hold_is_no_constant() {
    let plain = |before: u32| format!("(A{before} + A{before})");
    let called = |before: u32| format!("TWICE(A{before})");
    let nested = format!("#define NESTED {}1{}\n", "TWICE(".repeat(40), ")".repeat(40));
    let mut mutual = String::new();
    for index in 0..40 {
        let _ = writeln!(mutual, "#define A{index} (A{} + A{})", (index + 1) % 40, (index + 7) % 40);
    }
    let doubled = |double: &dyn Fn(u32) -> String| {
        let steps: String = (1..40).map(|index| format!("#define A{index} {}\n", double(index - 1))).collect();
        format!("#define A0 1\n{steps}")
    };
    for hostile in [doubled(&plain), doubled(&called), nested, mutual] {
        let header = format!("#define TWICE(x) (x + x)\n{hostile}#define KEPT TWICE(TWICE(2))\n#define SELF SELF\n");
        let binding = bind_text("doubled", &header);
        let text = &binding.interfaces[0].text;
        assert!(text.contains("pub const KEPT: c_int = 8;"), "{hostile:.80}: {text}");
        assert!(!text.contains("A39") && !text.contains("NESTED"), "{hostile:.80}: {text}");
    }
}
