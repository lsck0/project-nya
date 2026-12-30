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
        assert!(!text.contains("A39"), "{hostile:.80}: {text}");
        assert!(!text.contains("NESTED"), "{hostile:.80}: {text}");
    }
}

/// What a macro expands to is counted as it is expanded, so no way to write a call hides its size.
#[test]
fn r304_a_macro_too_large_for_clang_is_told_of() {
    let chain = |step: &dyn Fn(u32) -> String| {
        let steps: String = (1..=40).map(|index| format!("#define A{index} {}\n", step(index - 1))).collect();
        format!("#define TW(x) (x + x)\n#define F() TW\n#define CALL(f, x) f(x)\n#define A0 1\n{steps}")
    };
    let doubling = |defined: &str, first: &str| {
        let steps: String = (1..=40).map(|index| format!("#define A{index} G(A{})\n", index - 1)).collect();
        format!("#define G{defined}\n#define A0 {first}\n{steps}")
    };
    let long = format!("(x{})", " + x".repeat(200));
    let headers = [
        (chain(&|before| format!("F()(A{before})")), "A40"),
        (chain(&|before| format!("CALL(TW, A{before})")), "A40"),
        (format!("#define T(x) {long}\n#define CALL(f, x) f(x)\n#define TALL CALL(T, CALL(T, CALL(T, 1)))\n"), "TALL"),
        (format!("#define T(x) {long}\n#define U(x) T(T(x))\n#define TALL U(U(U(U(U(1)))))\n"), "TALL"),
        (format!("#define TALL {}\n", "1 +".repeat(70_000) + "1"), "TALL"),
        // One token whose text doubles.
        (doubling("(a) G_(a)\n#define G_(a) a##a", "x"), "A40"),
        (doubling("(a) G_(a)\n#define G_(a) #a", "\"x\""), "A40"),
        (doubling("(a) G_(a, 1)\n#define G_(a, ...) #__VA_OPT__(a a)", "\"x\""), "A40"),
        // A name that an argument still open repeats.
        (
            format!("#define X {}\n#define ID(x) x\n#define TALL ID({})\n", "1 ".repeat(10_000), "X ".repeat(1_000)),
            "TALL",
        ),
    ];
    for (header, last) in headers {
        let binding = bind_text("tall", &format!("{header}#define KEPT 7\n"));
        let text = &binding.interfaces[0].text;
        assert!(text.contains("pub const KEPT: c_int = 7;"), "{header:.200}: {text}");
        assert!(!text.contains(&format!("{last}:")), "{header:.200}: {text}");
        let told = format!("`{last}` is not bound: it takes more than 65536 tokens or bytes of text to expand");
        let is_told = binding.diagnostics.iter().any(|found| found.message.starts_with(&told));
        assert!(is_told, "{header:.200}: {:?}", binding.diagnostics);
    }
}

/// What a header's own lines use is counted over all of them, since clang keeps each.
#[test]
fn r304_a_header_whose_own_uses_are_too_large_is_an_error() {
    let steps: String = (1..=40).map(|index| format!("#define A{index} (A{0} + A{0})\n", index - 1)).collect();
    let uses: String = (0..200).map(|index| format!("static const int x{index} = A16;\n")).collect();
    let table: String = (0..20_000).map(|index| format!("ROW({index}) ")).collect();
    let enumerated = format!("#define ROWS {table}\n#define ROW(x) NAME_##x,\nenum Row {{ ROWS }};\n");
    for (header, is_refused) in [
        (format!("#define A0 1\n{steps}static const int x = A40;\n#ifndef A0\n#error lost\n#endif\n"), true),
        (format!("#define A0 1\n{steps}{uses}"), true),
        (enumerated, false),
    ] {
        let binding = bind_text("used", &header);
        assert_eq!(binding.interfaces.is_empty(), is_refused, "{header:.80}: {:?}", binding.diagnostics);
        let messages: Vec<&str> = binding.diagnostics.iter().map(|found| found.message.as_str()).collect();
        let is_told = messages == ["the macros up to here take too much to expand"];
        assert_eq!(is_told, is_refused, "{header:.80}: {messages:?}");
    }
}

/// A macro is as large as what it expands to and not as what its text might, whatever it leaves unused.
#[test]
fn r304_a_macro_whose_expansion_is_small_is_a_constant() {
    let doubled: String = (1..=40).map(|index| format!("#define A{index} (A{0} + A{0})\n", index - 1)).collect();
    let header = format!(
        "#define MAX(a, b) ((a) > (b) ? (a) : (b))\n#define BIGGEST MAX(1, MAX(2, MAX(3, MAX(4, 5))))\n#define A0 1\n\
         {doubled}#define DROP(x) 6\n#define DROPPED DROP(A40)\n#define TEXT(x) #x\n#define NAMED TEXT(A40)\n\
         enum {{ FIRST = 1 }};\n#define FIRST SECOND\n#define SECOND FIRST\n"
    );
    let binding = bind_text("small", &header);
    let text = &binding.interfaces[0].text;
    for line in [
        "pub const BIGGEST: c_int = 5;",
        "pub const DROPPED: c_int = 6;",
        "pub const NAMED: *u8 = \"A40\";",
        "pub const FIRST: c_int = 1;",
    ] {
        assert!(text.contains(line), "{line}: {text}");
    }
}

/// The parentheses that a macro opens or closes for others are not those of its own value.
#[test]
fn r304_a_macro_takes_no_other_ones_value_along() {
    let lone = ["F(", "(", ")", ") + (", "[", "(]", "{", "1; int stray", "F(1", "F(1))"];
    for lone in lone {
        let binding = bind_text("lone", &format!("#define F(x) x\n#define LONE {lone}\n#define KEPT F(3)\n"));
        assert!(binding.interfaces[0].text.ends_with("scope lone;\n\npub const KEPT: c_int = 3;\n"), "{lone}");
    }
}

/// Clang 23.1.7 never ends over `(::f)` in C, which the header may hold only where nothing expands it.
#[test]
fn r304_a_scope_operator_stops_no_bind() {
    let header = "#define GLUED(a, b) a##b\n#define NAMED ::f\n#define WRAPPED (NAMED)\n#define PASTED GLUED(:, :)f\n\
                  #define SIZED sizeof ::f\n#define CHOSEN _Generic(1, int: 4)\n#define PARTS (1 ? 2 : 3)\n";
    let binding = bind_text("scoped", header);
    assert!(
        binding.interfaces[0].text.ends_with("pub const CHOSEN: c_int = 4;\npub const PARTS: c_int = 2;\n"),
        "{}",
        binding.interfaces[0].text
    );
    let refused = "C has no `::` before a name";
    for (header, message) in [
        ("int held = (::f);", refused),
        ("int held = sizeof ::f;", refused),
        ("typeof(::f) held;", refused),
        ("#include <absent>\nint held = (::f);", "'absent' file not found"),
        ("#define F(x) x\n#define UNUSED F(1, 2)\nint held = (::f);", refused),
    ] {
        let binding = bind_text("scoped", header);
        assert_eq!(binding.interfaces, [], "{header}");
        let messages: Vec<&str> = binding.diagnostics.iter().map(|found| found.message.as_str()).collect();
        assert_eq!(messages, [message], "{header}");
    }
}
