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
    let nesting = |depth: u32| {
        let steps: String = (1..=depth).map(|index| format!("#define A{index} ID(A{})\n", index - 1)).collect();
        format!("#define ID(x) x\n#define A0 1\n{steps}")
    };
    let tokens = "it takes more than 65536 tokens to expand";
    let text = "it spells more than 65536 bytes of text by `#` and `##`";
    let headers = [
        (chain(&|before| format!("F()(A{before})")), "A40", tokens),
        (chain(&|before| format!("CALL(TW, A{before})")), "A40", tokens),
        (
            format!("#define T(x) {long}\n#define CALL(f, x) f(x)\n#define TALL CALL(T, CALL(T, CALL(T, 1)))\n"),
            "TALL",
            tokens,
        ),
        (format!("#define T(x) {long}\n#define U(x) T(T(x))\n#define TALL U(U(U(U(U(1)))))\n"), "TALL", tokens),
        (format!("#define TALL {}\n", "1 +".repeat(70_000) + "1"), "TALL", tokens),
        // One token whose text doubles.
        (doubling("(a) G_(a)\n#define G_(a) a##a", "x"), "A40", text),
        (doubling("(a) G_(a)\n#define G_(a) #a", "\"x\""), "A40", text),
        (doubling("(a) G_(a, 1)\n#define G_(a, ...) #__VA_OPT__(a a)", "\"x\""), "A40", text),
        // A name that an argument still open repeats.
        (
            format!("#define X {}\n#define ID(x) x\n#define TALL ID({})\n", "1 ".repeat(10_000), "X ".repeat(1_000)),
            "TALL",
            tokens,
        ),
        // Clang holds the whole argument again at each call.
        (format!("#define ID(x) x\n#define DEEP {}1{}\n", "ID(".repeat(10_000), ")".repeat(10_000)), "DEEP", tokens),
        // Clang goes down its stack for each call in an argument of another.
        (nesting(1_010), "A1010", "the calls of macros here nest more than 1000 deep"),
    ];
    for (header, last, reason) in headers {
        let binding = bind_text("tall", &format!("{header}#define KEPT 7\n"));
        let text = &binding.interfaces[0].text;
        assert!(text.contains("pub const KEPT: c_int = 7;"), "{header:.200}: {text}");
        assert!(!text.contains(&format!("{last}:")), "{header:.200}: {text}");
        let told = format!("`{last}` is not bound: {reason}");
        let is_told = binding.diagnostics.iter().any(|found| found.message == told);
        assert!(is_told, "{header:.200}: {:?}", binding.diagnostics);
    }
}

/// What a header's own lines use is counted over all of them, since clang keeps each.
#[test]
fn r304_a_header_whose_own_uses_are_too_large_is_an_error() {
    let steps: String = (1..=40).map(|index| format!("#define A{index} (A{0} + A{0})\n", index - 1)).collect();
    let uses: String = (0..200).map(|index| format!("static const int x{index} = A16;\n")).collect();
    let table: String = (0..20_000).map(|index| format!("ROW({index}) ")).collect();
    let enums: String = (0..8)
        .map(|index| format!("#define ROW(x) NAME_{index}_##x,\nenum Row{index} {{ ROWS }};\n#undef ROW\n"))
        .collect();
    let names: Vec<String> = (0..3_000).map(|index| format!("a_name_of_23_letters{index}")).collect();
    let strings: Vec<String> = names.iter().map(|name| format!("\"{name}\"")).collect();
    let names = names.join(", ");
    let string =
        |length: usize| format!("#define S(x) #x\nstatic const char *const s = S(\"{}\");\n", "a".repeat(length));
    let deep = |depth: usize| {
        format!("#define ID(x) x\nstatic const int x = {}1{};\n", "ID(".repeat(depth), ")".repeat(depth))
    };
    let tokens = "the macros up to here take more than 4194304 tokens to expand";
    let text = "the macros up to here spell more than 67108864 bytes of text by `#` and `##`";
    let result = "a `#` or `##` here spells more than 65536 bytes";
    for (header, reason) in [
        (format!("#define A0 1\n{steps}static const int x = A40;\n#ifndef A0\n#error lost\n#endif\n"), Some(tokens)),
        (format!("#define A0 1\n{steps}{uses}"), Some(tokens)),
        // What the cut leaves is no mistake of the header.
        (format!("#define A0 1\n{steps}int x = A40;\nint y = (::f);\n"), Some(tokens)),
        (string(65_536), Some(result)),
        (string(65_000), None),
        (format!("#define P(x) {}x\nint P(1);\n", "abc##".repeat(30_000)), Some(text)),
        (format!("#define P(x) {}x\nint P(1);\n", ("a".repeat(64) + "##").repeat(1_100)), Some(result)),
        (deep(10_000), Some(tokens)),
        (deep(1_000), None),
        (format!("#define ROWS {table}\n{enums}"), None),
        // One `##` or `__VA_OPT__` in a body takes no more of it than it touches.
        (
            format!(
                "#define ENUM(name, ...) enum name {{ name##_NONE __VA_OPT__(,) __VA_ARGS__ }};\nENUM(Big, {names})"
            ),
            None,
        ),
        (
            format!(
                "#define ENUM(name, ...) enum name {{ name##__VA_OPT__(_NONE, __VA_ARGS__) }};\nENUM(Big, {names})"
            ),
            None,
        ),
        (
            format!(
                "#define TABLE(name, ...) const char *name##_names[] = {{ __VA_ARGS__ __VA_OPT__(,) 0 }};\n\
                 TABLE(big, {})",
                strings.join(", ")
            ),
            None,
        ),
        (format!("#define P(x, ...) {}x __VA_OPT__()\nint P(1);\n", "ab##".repeat(30_000)), Some(text)),
        (format!("#define P(x, ...) x##__VA_OPT__({}ab)\nint P(a, 1);\n", "ab##".repeat(30_000)), Some(text)),
        (format!("#define S(...) #__VA_OPT__(__VA_ARGS__)\nconst char *s = S({names});\n"), Some(result)),
    ] {
        let binding = bind_text("used", &header);
        assert_eq!(binding.interfaces.is_empty(), reason.is_some(), "{header:.80}: {:?}", binding.diagnostics);
        let messages: Vec<&str> = binding.diagnostics.iter().map(|found| found.message.as_str()).collect();
        assert!(reason.is_none_or(|reason| messages == [reason]), "{header:.80}: {messages:?}");
    }
}

/// Clang reads a `__VA_OPT__( ... )` token by token where the call leaves it out too, so each of them counts.
#[test]
fn a_group_that_calls_leave_out_is_counted() {
    let group = "1 ".repeat(60_000);
    let uses =
        |count: usize| (0..count).map(|index| format!("static const int x{index} = W(1);\n")).collect::<String>();
    for (count, is_told) in [(10, false), (100, true)] {
        let binding = bind_text("grouped", &format!("#define W(x, ...) x __VA_OPT__({group})\n{}", uses(count)));
        let told = "the macros up to here take more than 4194304 tokens to expand";
        assert_eq!(binding.diagnostics.iter().any(|found| found.message == told), is_told, "{:?}", binding.diagnostics);
    }
}

/// All macros of a header share one size, which its first ones take, on every target and in every run alike.
#[test]
fn r304_a_header_past_its_size_loses_its_last_macros() {
    let steps: String = (1..=12).map(|index| format!("#define A{index} (A{0} + A{0})\n", index - 1)).collect();
    let values: String = (0..200).map(|index| format!("#define V{index} A12\n")).collect();
    let header = format!("#define A0 1\n{steps}{values}");
    let binding = bind_text("shared", &header);
    let [interface] = binding.interfaces.as_slice() else {
        panic!("the targets differ: {:?}", binding.diagnostics);
    };
    let is_bound = |index: usize| interface.text.contains(&format!("pub const V{index}: c_int = 4096;"));
    let count = (0..200).take_while(|&index| is_bound(index)).count();
    assert!((100..200).contains(&count), "{count} are bound");
    for index in count..200 {
        let told = format!("`V{index}` is not bound: the macros up to here take more than 4194304 tokens to expand");
        assert!(!is_bound(index), "V{index}");
        assert!(binding.diagnostics.iter().any(|found| found.message == told), "{told}");
    }
    let again = bind_text("shared", &header);
    assert_eq!(again.interfaces, binding.interfaces);
    assert_eq!(format!("{:?}", again.diagnostics), format!("{:?}", binding.diagnostics));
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
