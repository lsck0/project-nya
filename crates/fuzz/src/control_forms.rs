//! Every control form in every place an expression stands, R-061, with what each program gives: `FORMS` are the forms,
//! `PLACES` the places, and `form_program` writes one form into all its places. Each has its meaning beside it as a
//! function in Rust, so the interpreter and the compiled program are held to a third reading, never to each other
//! alone. `UNTYPED_FORMS` and `TYPED_PLACES` do the same where only the place says the type, and `FORMS_WITHOUT_RESULT`
//! are the forms that no program here can run, for the parsers and the formatter alone.

use std::fmt::Write;

use harness::sim::Random;

/// What a form or a body comes to: its value, or in `Err` what a `return` in it leaves the function with.
pub type Outcome = Result<i32, i32>;

/// A form over the parameter `n`, an `s32`. One that `leaves` may return from inside, which nothing deferred does,
/// R-056.
pub struct Form {
    pub name: &'static str,
    pub text: &'static str,
    pub outcome: fn(n: i32) -> Outcome,
    pub leaves: bool,
}

/// Statements that end in a `return`, the form at the `@`, deferred where the place `defers`.
pub struct FormPlace {
    pub name: &'static str,
    pub text: &'static str,
    pub outcome: fn(n: i32, form: &dyn Fn() -> Outcome) -> Outcome,
    pub defers: bool,
}

/// The arguments each program calls its functions with.
pub const ARGUMENTS: [i32; 3] = [0, 1, 2];

const fn form_ending(name: &'static str, text: &'static str, outcome: fn(i32) -> Outcome) -> Form {
    Form { name, text, outcome, leaves: false }
}

const fn form_leaving(name: &'static str, text: &'static str, outcome: fn(i32) -> Outcome) -> Form {
    Form { name, text, outcome, leaves: true }
}

pub const FORMS: &[Form] = &[
    form_ending("block", "{ let a := n; a + 1 }", |n| Ok(n + 1)),
    form_ending("capture_block", "[n] { n + 1 }", |n| Ok(n + 1)),
    form_ending("labelled_block", "block:out {\n        if n == 1 { break out 5; }\n        n + 1\n    }", |n| {
        Ok(if n == 1 { 5 } else { n + 1 })
    }),
    form_ending("block_around_loop", "block:out { loop { break out 4; } }", |_| Ok(4)),
    form_ending("if_else", "if n == 1 { 4 } else { n + 2 }", |n| Ok(if n == 1 { 4 } else { n + 2 })),
    form_ending("else_if", "if n == 0 { 4 } else if n == 1 { 6 } else { n }", |n| Ok([4, 6, 2][n as usize])),
    form_ending("if_let", "if let .some(a) := found(n) { a } else { 9 }", |n| Ok(found(n).unwrap_or(9))),
    form_ending("if_let_and", "if let .some(a) := found(n) and a > 3 { a } else { 9 }", |n| {
        Ok(found(n).filter(|&a| a > 3).unwrap_or(9))
    }),
    form_ending("if_and_let", "if n < 1 and let .some(a) := found(n) { a } else { 9 }", |n| {
        Ok(found(n).filter(|_| n < 1).unwrap_or(9))
    }),
    form_ending("switch", "switch n { case 0: 4; case 1: { 6 }; case _: n; }", |n| Ok([4, 6, 2][n as usize])),
    form_leaving("if_return", "if n == 1 { return 7; } else { n + 2 }", |n| if n == 1 { Err(7) } else { Ok(n + 2) }),
    form_leaving("switch_return", "switch n { case 0: 4; case 1: return 6; case _: n; }", |n| {
        if n == 1 { Err(6) } else { Ok([4, 6, 2][n as usize]) }
    }),
];

/// A form that gives no `s32`, or that a later phase of the Plan checks, over the parameter `n`. A statement of one
/// that `ends_statement` needs no `;`, R-027.
pub struct FormWithoutResult {
    pub name: &'static str,
    pub text: &'static str,
    pub ends_statement: bool,
}

const fn form_without_result(name: &'static str, text: &'static str, ends_statement: bool) -> FormWithoutResult {
    FormWithoutResult { name, text, ends_statement }
}

pub const FORMS_WITHOUT_RESULT: &[FormWithoutResult] = &[
    form_without_result("loop", "loop { break; }", true),
    form_without_result("while", "while n < 0 { exit(1); }", true),
    form_without_result("for", "for i in 0..n { second(i, n); }", true),
    form_without_result("unroll_for", "unroll for i in 0..2 { second(i, n); }", true),
    form_without_result("with", "with context.clock = n { n }", true),
    form_without_result("tail", "tail second(n, n)", false),
    form_without_result("asm", "asm(.x86_64)[out low: s32 = eax] { \"rdtsc\" }", true),
    form_without_result("marked_block", "@trace(\"a\") { n }", true),
    form_without_result("quote", "quote { n }", false),
];

const fn form_place(
    name: &'static str,
    text: &'static str,
    outcome: fn(i32, &dyn Fn() -> Outcome) -> Outcome,
) -> FormPlace {
    FormPlace { name, text, outcome, defers: false }
}

pub const PLACES: &[FormPlace] = &[
    form_place("let", "let v := @;\n    return v;", |_, form| form()),
    form_place("let_typed", "let v: s32 = @;\n    return v;", |_, form| form()),
    form_place("let_wrapped", "let v: ?s32 = @;\n    return if let .some(x) := v { x } else { 0 };", |_, form| form()),
    form_place("let_pattern", "let (x, y) := (@, 2);\n    return x + y;", |_, form| Ok(form()? + 2)),
    form_place("assignment", "let mut v: s32 = 0;\n    v = @;\n    return v;", |_, form| form()),
    form_place("compound_assignment", "let mut v: s32 = 1;\n    v += @;\n    return v;", |_, form| Ok(form()? + 1)),
    form_place("return", "return @;", |_, form| form()),
    form_place("argument", "return second(3, @);", |_, form| form()),
    form_place("method_argument", "let p := Pair.{ left = 1, right = 2 };\n    return p.sum(@);", |_, form| {
        Ok(form()? + 3)
    }),
    form_place("parentheses", "return (@);", |_, form| form()),
    form_place("left_operand", "return (@) + 1;", |_, form| Ok(form()? + 1)),
    form_place("right_operand", "return 1 + @;", |_, form| Ok(1 + form()?)),
    form_place("wrapping_operand", "return 1 +% @;", |_, form| Ok(1i32.wrapping_add(form()?))),
    form_place("negated_operand", "return -@;", |_, form| Ok(-form()?)),
    form_place("last_operand", "return n * 2 - 1 - @;", |n, form| Ok(n * 2 - 1 - form()?)),
    form_place("compared", "let t := 4 == @;\n    return if t { 1 } else { 0 };", |_, form| {
        Ok(i32::from(4 == form()?))
    }),
    form_place("right_of_and", "let t := n < 2 and 4 == @;\n    return if t { 1 } else { 0 };", |n, form| {
        Ok(i32::from(n < 2 && 4 == form()?))
    }),
    form_place("conversion", "let w := s64.(@);\n    return if w > 3 { 1 } else { 0 };", |_, form| {
        Ok(i32::from(form()? > 3))
    }),
    form_place("field", "let p := Pair.{ left = @, right = 1 };\n    return p.left - p.right;", |_, form| {
        Ok(form()? - 1)
    }),
    form_place("tuple", "let t := (@, 1);\n    return t.0;", |_, form| form()),
    form_place("element", "let a := s32[2].{ @, 1 };\n    return a[0];", |_, form| form()),
    form_place("index", "let a := s32[10].{ 9, 8, 7, 6, 5, 4, 3, 2, 1, 0 };\n    return a[@];", |_, form| {
        Ok(9 - form()?)
    }),
    form_place("scrutinee", "return switch (@) { case 4: 10; case _: 20; };", |_, form| {
        Ok(if form()? == 4 { 10 } else { 20 })
    }),
    form_place("condition", "return if (@) == 4 { 10 } else { 20 };", |_, form| Ok(if form()? == 4 { 10 } else { 20 })),
    form_place("condition_right", "return if 4 == (@) { 10 } else { 20 };", |_, form| {
        Ok(if form()? == 4 { 10 } else { 20 })
    }),
    form_place("loop_condition", "let mut k: s32 = 0;\n    while k < (@) { k += 1; }\n    return k;", |_, form| form()),
    form_place("walked", "let mut k: s32 = 0;\n    for i in 0..(@) { k += 1; }\n    return k;", |_, form| form()),
    form_place("matched", "return if let .some(x) := found(@) { x } else { 3 };", |_, form| {
        Ok(found(form()?).unwrap_or(3))
    }),
    form_place("let_else", "let .some(x) := found(@) else { return 1; };\n    return x;", |_, form| {
        found(form()?).ok_or(1)
    }),
    form_place("arm", "return switch n { case 0: @; case _: 3; };", |n, form| if n == 0 { form() } else { Ok(3) }),
    form_place(
        "arm_block",
        "return switch n { case 0: { @ }; case _: 3; };",
        |n, form| if n == 0 { form() } else { Ok(3) },
    ),
    form_place("guard", "return switch n { case x if x + 3 == (@): 1; case _: 3; };", |n, form| {
        Ok(if n + 3 == form()? { 1 } else { 3 })
    }),
    form_place("block_value", "return { @ };", |_, form| form()),
    form_place("then", "return if n < 2 { @ } else { 3 };", |n, form| if n < 2 { form() } else { Ok(3) }),
    form_place("else", "return if n > 1 { 3 } else { @ };", |n, form| if n > 1 { Ok(3) } else { form() }),
    form_place("break_value", "return block:outer { break outer @; };", |_, form| form()),
    form_place("guard_return", "if n == 1: return @;\n    return 3;", |n, form| if n == 1 { form() } else { Ok(3) }),
    form_place("function_body", "let f := fn(n: s32) -> s32 { return @; };\n    return f(n);", |_, form| form()),
    form_place("statement", "@\n    return n;", |n, form| form().map(|_| n)),
    FormPlace { name: "deferred", text: "defer @\n    return n;", outcome: |n, form| form().map(|_| n), defers: true },
];

/// What the program's `found` gives, `None` for its `.none`.
fn found(value: i32) -> Option<i32> {
    (value <= 1).then_some(value + 3)
}

const DECLARATIONS: &str = "scope main;

@c_import(.{ library = \"c\" })
const exit: fn(status: s32) -> noreturn;

const Pair := struct {
    left: s32;
    right: s32;
};

const Pair.sum := fn(pair: *Pair, extra: s32) -> s32 {
    return pair.left + pair.right + extra;
};

const second := fn(other: s32, value: s32) -> s32 {
    return value;
};

const found := fn(value: s32) -> ?s32 {
    if value > 1: return .none;
    return value + 3;
};
";

/// The places a form stands in.
pub fn form_places(form: &Form) -> impl Iterator<Item = &'static FormPlace> {
    PLACES.iter().filter(|place| !(place.defers && form.leaves))
}

/// A program with a form in every place, for a parser and the formatter to read.
pub fn form_without_result_program(form: &FormWithoutResult) -> String {
    let mut source = DECLARATIONS.to_owned();
    for place in PLACES {
        let is_statement = place.defers || place.name == "statement";
        let end = if is_statement && !form.ends_statement { ";" } else { "" };
        let body = place.text.replace('@', &format!("{}{end}", form.text));
        write!(source, "\nconst in_{} := fn(n: s32) -> s32 {{\n    {body}\n}};\n", place.name)
            .expect("a `String` takes text");
    }
    source
}

/// What an untyped form or a place of a type comes to, wide enough for every type of `TYPES`.
pub type WideOutcome = Result<i64, i64>;

/// A form all of whose values are literals, so that its place says its type, R-061, R-261. A `#` stands behind each
/// literal, for the `.0` of a float's, and one that `is_wide` needs 64 bits.
pub struct UntypedForm {
    pub name: &'static str,
    pub text: &'static str,
    pub outcome: fn(n: i32) -> WideOutcome,
    pub is_wide: bool,
}

const fn untyped_form(name: &'static str, text: &'static str, outcome: fn(i32) -> WideOutcome) -> UntypedForm {
    UntypedForm { name, text, outcome, is_wide: false }
}

const WIDE_VALUE: i64 = 5_000_000_000;

pub const UNTYPED_FORMS: &[UntypedForm] = &[
    untyped_form("block", "{ 7# }", |_| Ok(7)),
    untyped_form("capture_block", "[n] { 7# }", |_| Ok(7)),
    untyped_form("labelled_block", "block:out { if n == 1 { break out 5#; } 7# }", |n| Ok(if n == 1 { 5 } else { 7 })),
    untyped_form("block_around_loop", "block:out { loop { break out 4#; } }", |_| Ok(4)),
    untyped_form("if_else", "if n == 0 { 5# } else { 2# }", |n| Ok(if n == 0 { 5 } else { 2 })),
    untyped_form("else_if", "if n == 0 { 4# } else if n == 1 { 6# } else { 2# }", |n| Ok([4, 6, 2][n as usize])),
    untyped_form("if_let", "if let .some(a) := found(n) { 7# } else { 9# }", |n| {
        Ok(if found(n).is_some() { 7 } else { 9 })
    }),
    untyped_form("switch", "switch n { case 0: 4#; case 1: { 6# }; case _: 2#; }", |n| Ok([4, 6, 2][n as usize])),
    untyped_form("nested", "{ if n == 0 { { 4# } } else { switch n { case _: 7#; } } }", |n| {
        Ok(if n == 0 { 4 } else { 7 })
    }),
    untyped_form("if_return", "if n == 1 { return 7#; } else { 2# }", |n| if n == 1 { Err(7) } else { Ok(2) }),
    UntypedForm { name: "wide", text: "{ 5_000_000_000# }", outcome: |_| Ok(WIDE_VALUE), is_wide: true },
];

/// A type that a place wants; `literal_end` stands behind the digits of its literals, and one that `is_wide` has 64
/// bits.
pub struct PlaceType {
    pub name: &'static str,
    pub literal_end: &'static str,
    pub is_wide: bool,
}

pub const TYPES: &[PlaceType] = &[
    PlaceType { name: "s32", literal_end: "", is_wide: false },
    PlaceType { name: "u8", literal_end: "", is_wide: false },
    PlaceType { name: "u64", literal_end: "", is_wide: true },
    PlaceType { name: "s64", literal_end: "", is_wide: true },
    PlaceType { name: "f32", literal_end: ".0", is_wide: false },
];

/// Statements that end in a `return` of a `$`, the type that the place wants, with the form at the `@` and a `#`
/// behind each literal of that type.
pub struct TypedPlace {
    pub name: &'static str,
    pub text: &'static str,
    pub outcome: fn(form: i64) -> i64,
}

const fn typed_place(name: &'static str, text: &'static str, outcome: fn(i64) -> i64) -> TypedPlace {
    TypedPlace { name, text, outcome }
}

pub const TYPED_PLACES: &[TypedPlace] = &[
    typed_place("let", "let v: $ = @;\n    return v;", |form| form),
    typed_place("let_wrapped", "let v: ?$ = @;\n    return if let .some(x) := v { x } else { 0# };", |form| form),
    typed_place("return", "return @;", |form| form),
    typed_place("argument", "return typed(@);", |form| form),
    typed_place("field", "let p := Typed.{ value = @ };\n    return p.value;", |form| form),
    typed_place("element", "let a := $[2].{ @, 1# };\n    return a[0];", |form| form),
    typed_place("tuple", "let t: ($, $) = (1#, @);\n    return t.1;", |form| form),
    typed_place("assignment", "let mut v: $ = 0#;\n    v = @;\n    return v;", |form| form),
    typed_place("compound_assignment", "let mut v: $ = 1#;\n    v += @;\n    return v;", |form| form + 1),
    typed_place("behind_literal", "let v: $ = 3# + @;\n    return v;", |form| 3 + form),
    typed_place("behind_literals", "return 3# * 2# + @;", |form| 6 + form),
    typed_place("before_literal", "return (@) + 3#;", |form| form + 3),
    typed_place("between_forms", "return (@) + @;", |form| form + form),
    typed_place("behind_value", "let y: $ = 7#;\n    return y + @;", |form| 7 + form),
    typed_place("before_value", "let y: $ = 2#;\n    return (@) * y;", |form| form * 2),
    typed_place("compared", "let y: $ = 7#;\n    return if y == (@) { 1# } else { 0# };", |form| i64::from(form == 7)),
    typed_place(
        "compared_before",
        "let y: $ = 4#;\n    let t := (@) > y;\n    return if t { 1# } else { 0# };",
        |form| i64::from(form > 4),
    ),
    typed_place("branch", "return 1# + if n > 5 { typed(2#) } else { @ };", |form| 1 + form),
];

/// The forms whose values fit `place_type`.
pub fn untyped_forms(place_type: &PlaceType) -> impl Iterator<Item = &'static UntypedForm> {
    UNTYPED_FORMS.iter().filter(|form| place_type.is_wide || !form.is_wide)
}

/// A program as `form_program` writes one, with an untyped form in the places of one type.
pub fn untyped_form_program(form: &UntypedForm, place_type: &PlaceType) -> String {
    let functions = TYPED_PLACES.iter().map(|place| {
        let outcome = move |argument| (form.outcome)(argument).map_or_else(|returned| returned, place.outcome);
        FormFunction { name: place.name, body: place.text.replace('@', form.text), outcome }
    });
    let typed =
        "\nconst Typed := struct {\n    value: $;\n};\n\nconst typed := fn(value: $) -> $ {\n    return value;\n};\n";
    let source = format!("{DECLARATIONS}{}", typed.replace('$', place_type.name));
    functions_program(source, functions, place_type)
}

/// A function of a program and what it gives for an argument.
struct FormFunction<Outcome> {
    name: &'static str,
    body: String,
    outcome: Outcome,
}

/// A program with a function for each of the form's places. It exits with 0 when each gives its outcome for each of
/// `ARGUMENTS` in a compile-time run and in the built program, and otherwise with the place's index, from 1.
pub fn form_program(form: &Form) -> String {
    let functions = form_places(form).map(|place| {
        let outcome = |argument| {
            let given = (place.outcome)(argument, &|| (form.outcome)(argument));
            i64::from(given.unwrap_or_else(|returned| returned))
        };
        FormFunction { name: place.name, body: place.text.replace('@', form.text), outcome }
    });
    functions_program(DECLARATIONS.to_owned(), functions, &TYPES[0])
}

fn functions_program<Functions, Outcome>(mut source: String, functions: Functions, place_type: &PlaceType) -> String
where
    Functions: Iterator<Item = FormFunction<Outcome>>,
    Outcome: Fn(i32) -> i64,
{
    let PlaceType { name: type_name, literal_end, .. } = place_type;
    let mut checks = String::new();
    for (index, function) in functions.enumerate() {
        let (name, body) = (function.name, function.body.replace('$', type_name).replace('#', literal_end));
        write!(source, "\nconst in_{name} := fn(n: s32) -> {type_name} {{\n    {body}\n}};\n")
            .expect("a `String` takes text");
        for argument in ARGUMENTS {
            let given = format!("{}{literal_end}", (function.outcome)(argument));
            let call = format!("in_{name}({argument})");
            let evaluated = format!("AT_{index}_{argument}");
            writeln!(source, "const {evaluated}: {type_name} = {call};").expect("a `String` takes text");
            let code = index + 1;
            writeln!(checks, "    if {evaluated} != {given} or {call} != {given}: exit({code});")
                .expect("a `String` takes text");
        }
    }
    format!("{source}\nconst main := fn() {{\n{checks}    exit(0);\n}};\n")
}

/// How many holes `statement_nested_generate` fills before each left is a name.
const HOLES_FILLED: usize = 6;

/// A file with one statement of forms in one another and behind operators, right ones and such as only parentheses
/// make clear, for the two parsers of R-007 to agree on. A `%` stands for the `@` of a mark, since an `@` is a hole.
pub fn statement_nested_generate(random: &mut Random) -> String {
    const STATEMENTS: &[&str] = &[
        "let v := @;",
        "v = @;",
        "return @;",
        "go(@, @);",
        "if @ { @ } else { @ }",
        "if @\n    { @ }",
        "if @ // {\n    { @ } else { @ }",
        "for x in @\n    { go(); }",
        "switch @\n    { case _: @; }",
        "let v := @\n    + @;",
        "if @: return @;",
        "if let v := @ { go(); }",
        "while @ { go(); }",
        "for x in @ { go(); }",
        "switch @ { case v if @: @; case _: { @ }; }",
        "defer v = @;",
    ];
    const OPERANDS: &[&str] = &[
        "(@)",
        "@ + @",
        "not @",
        "-@",
        "@ and @",
        "go(@)",
        "v[@]",
        "v.{ @ }",
        "(@).size",
        "@!",
        "{ @ }",
        "[v] { @ }",
        "block:out { break out @; }",
        "loop { @ }",
        "quote { @ }",
        "%trace(\"a\") { @ }",
        "with v = @ { @ }",
        "unroll for v in @ { @ }",
        "if @ { @ } else { @ }",
        "if let .some(v) := @ { @ } else if @ { @ } else { @ }",
        "switch @ { case v if @: @; case _: @; }",
    ];
    let draw = |random: &mut Random, texts: &[&'static str]| texts[random.below(texts.len() as u64) as usize];
    let mut statement = draw(random, STATEMENTS).to_owned();
    for _ in 0..HOLES_FILLED {
        let holes: Vec<usize> = statement.match_indices('@').map(|(start, _)| start).collect();
        if holes.is_empty() {
            break;
        }
        let start = holes[random.below(holes.len() as u64) as usize];
        statement.replace_range(start..=start, draw(random, OPERANDS));
    }
    format!("scope main;\n\nconst main := fn() {{\n    {}\n}};\n", statement.replace('@', "a").replace('%', "@"))
}
