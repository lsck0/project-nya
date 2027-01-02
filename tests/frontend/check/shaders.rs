//! `@shader` and the `@gpu` marks: what an entry takes and gives, and what the code it reaches may hold, R-090 to
//! R-092.

use std::path::Path;

use harness::sim::{Platform, Seed};

use super::super::check::{STD_PATH, check_error_text, check_run, platform_with_std};

const HEAD: &str = "scope main;

const gpu := scope \"std/gpu\";

const Corner := struct { position: f32x2; };
const Varying := struct { @gpu.position position: f32x4; uv: f32x2; };
const Camera := struct { offset: f32x4; };

";
const AT_ORIGIN: &str = ".{ 0, 0, 0, 1 }";

/// A platform whose `std/gpu.nl` is a scope alone: its marks are the compiler's, R-092.
fn platform_with_gpu() -> Platform {
    let platform = platform_with_std(Seed(0));
    let path = Path::new(STD_PATH).join("gpu.nl");
    platform.files.write(&path, b"scope gpu;\n").expect("the simulated file system writes");
    platform
}

/// The code, message and marked texts of each diagnostic of a program, as one line each.
fn errors_of(platform: &Platform, program: &str) -> Vec<String> {
    let source = format!("{HEAD}{program}");
    let (_, _, diagnostics) = check_run(platform, source.as_bytes());
    let line_of = |diagnostic: &serde_json::Value| {
        let text = diagnostic.to_string();
        let names_requirement =
            text.split("R-").skip(1).any(|after| after.starts_with(|next: char| next.is_ascii_digit()));
        assert!(!names_requirement, "no text names a requirement, R-140: {text}");
        let spans = diagnostic["spans"].as_array().expect("spans");
        let texts: Vec<&str> = spans.iter().filter_map(|span| span["text"].as_str()).collect();
        format!("{} {} at {}", diagnostic["code"], diagnostic["message"], texts.join(" | "))
    };
    diagnostics.iter().map(line_of).collect()
}

#[test]
fn entries_that_keep_the_rules_check_clean() {
    let programs = [
        "@shader(.vertex)
const entry := fn(corner: Corner, @gpu.uniform(0) camera: *Camera) -> Varying {
    return .{ position = camera.offset, uv = corner.position };
};",
        "@shader(.vertex)
const entry := fn(@gpu.vertex_index vertex: u32, @gpu.instance_index instance: u32) -> @gpu.position f32x4 {
    return if vertex > instance { .{ 0, 0, 0, 1 } } else { .{ 1, 0, 0, 1 } };
};",
        "@shader(.fragment)
const entry := fn(varying: Varying) -> @gpu.target(0) f32x4 {
    return .{ varying.uv.x, varying.uv.y, 0, 1 };
};",
        "const Colors := struct { @gpu.target(0) first: f32x4; @gpu.target(1) second: f32; };

@shader(.fragment)
const entry := fn() -> Colors {
    return .{ first = .{ 0, 0, 0, 1 }, second = 1 };
};",
        "@shader(.vertex)
const entry := fn(@gpu.vertex_index vertex: u32, @gpu.uniform(0) camera: *Camera) -> @gpu.position f32x4 {
    return .{ camera.offset[0], camera.offset[vertex % 4], 0, 1 };
};",
        // A tag beside a mark is a constant of its own, R-073, and the mark counts in any order.
        "const Hint := struct { level: s32; };
const Tinted := struct { #Hint.{ level = 1 } @gpu.position place: f32x4; #Hint.{ level = 5 } uv: f32x2; };

@shader(.vertex)
const entry := fn(@gpu.vertex_index #Hint.{ level = 2 } vertex: u32) -> #Hint.{ level = 3 } @gpu.position f32x4 {
    return if vertex > 1 { .{ 0, 0, 0, 1 } } else { .{ 1, 0, 0, 1 } };
};

@shader(.vertex)
const other := fn(#Hint.{ level = 4 } corner: Corner) -> Tinted {
    return .{ place = .{ 0, 0, 0, 1 }, uv = corner.position };
};",
        "const .{ position } := scope \"std/gpu\";

@shader(.vertex)
const entry := fn() -> @position f32x4 {
    return .{ 0, 0, 0, 1 };
};",
    ];
    let platform = platform_with_gpu();
    for program in programs {
        assert_eq!(errors_of(&platform, program), [""; 0], "{program}");
    }
}

/// A function's marks and signature, and what its one error says.
struct Refused {
    marks: &'static str,
    signature: &'static str,
    error: &'static str,
}

const REFUSED: &[Refused] = &[
    Refused { marks: "@shader ", signature: "()", error: "`@shader` takes its stage" },
    Refused { marks: "@shader(.pixel) ", signature: "()", error: "`@shader` takes its stage" },
    Refused { marks: "@gpu.position ", signature: "()", error: "`@gpu.position` stands on a parameter" },
    Refused { marks: "", signature: "() -> @gpu.position f32x4", error: "of a `@shader` entry alone" },
    Refused { marks: "", signature: "(@gpu.uniform(0) camera: *Camera)", error: "of a `@shader` entry alone" },
    Refused { marks: "@shader(.vertex) ", signature: "()", error: "gives nothing" },
    Refused { marks: "@shader(.vertex) ", signature: "() -> f32x4", error: "this one gives 0" },
    Refused {
        marks: "@shader(.vertex) ",
        signature: "() -> @gpu.target(0) f32x4",
        error: "result of a vertex entry has not",
    },
    Refused { marks: "@shader(.vertex) ", signature: "() -> @gpu.positon f32x4", error: "positon" },
    Refused { marks: "@shader(.fragment) ", signature: "() -> f32x4", error: "has no `@gpu.target(n)`" },
    Refused {
        marks: "@shader(.fragment) ",
        signature: "(@gpu.vertex_index vertex: u32) -> @gpu.target(0) f32x4",
        error: "stands in a vertex entry",
    },
    Refused {
        marks: "@shader(.fragment) ",
        signature: "(@gpu.uniform(1) camera: *Camera) -> @gpu.target(0) f32x4",
        error: "leaves a gap",
    },
    Refused {
        marks: "@shader(.fragment) ",
        signature: "(@gpu.uniform(0) one: *Camera, @gpu.uniform(0) two: *Camera) -> @gpu.target(0) f32x4",
        error: "is taken twice",
    },
    Refused {
        marks: "@shader(.fragment) ",
        signature: "(@gpu.uniform(4) camera: *Camera) -> @gpu.target(0) f32x4",
        error: "is past the 4 slots",
    },
    Refused {
        marks: "@shader(.fragment) ",
        signature: "(@gpu.uniform(0) camera: Camera) -> @gpu.target(0) f32x4",
        error: "marks a pointer to what is bound",
    },
    Refused {
        marks: "@shader(.fragment) ",
        signature: "(@gpu.sampler(0) image: *Camera) -> @gpu.target(0) f32x4",
        error: "marks a `gpu.Texture2D`",
    },
    Refused {
        marks: "@shader(.fragment) ",
        signature: "(one: Corner, two: Corner) -> @gpu.target(0) f32x4",
        error: "takes one input",
    },
    Refused {
        marks: "@shader(.fragment) ",
        signature: "(wide: f64) -> @gpu.target(0) f32x4",
        error: "a stage takes and gives scalars and vectors",
    },
    Refused {
        marks: "@shader(.fragment) ",
        signature: "(pair: (f32x2, f32)) -> @gpu.target(0) f32x4",
        error: "or a struct of them, not `(f32x2, f32)`",
    },
];

#[test]
fn each_rule_of_the_marks_is_one_error() {
    let platform = platform_with_gpu();
    for Refused { marks, signature, error } in REFUSED {
        let value = if signature.contains("->") { format!(" return {AT_ORIGIN};") } else { String::new() };
        let program = format!("{marks}\nconst entry := fn{signature} {{{value} }};");
        let errors = errors_of(&platform, &program);
        assert_eq!(errors.len(), 1, "{program}\n{errors:#?}");
        assert!(errors[0].contains(error), "{program}\n{errors:#?}");
    }
}

#[test]
fn a_shader_mark_on_what_has_no_body_is_one_error() {
    let programs = [
        ("@shader(.vertex)\nconst entry: u32 = 1;", "`@shader` marks a function of a file scope"),
        ("@shader(.vertex)\n@c_import const entry: fn() -> f32;", "`@shader` marks a function with a body"),
    ];
    let platform = platform_with_gpu();
    for (program, error) in programs {
        let errors = errors_of(&platform, program);
        assert_eq!(errors.len(), 1, "{program}\n{errors:#?}");
        assert!(errors[0].contains(error), "{program}\n{errors:#?}");
    }
}

/// A mark before a member hides neither its type from the needs of its own, R-198, nor its default, R-049.
#[test]
fn a_type_that_holds_itself_by_a_marked_member_needs_itself() {
    let platform = platform_with_gpu();
    for declaration in
        ["const Loop := struct { @gpu.position inner: Loop; };", "const Loop := union { none; @implicit some: Loop; };"]
    {
        let errors = errors_of(&platform, declaration);
        assert_eq!(errors.len(), 1, "{declaration}\n{errors:#?}");
        assert!(errors[0].contains("`Loop` needs itself to be computed"), "{declaration}\n{errors:#?}");
    }
}

#[test]
fn a_marked_field_left_out_of_a_literal_takes_its_default() {
    let program = |default: &str| {
        format!(
            "const Placed := struct {{ @gpu.position position: f32x4 = {default}; uv: f32x2; }};

@shader(.vertex)
const entry := fn(corner: Corner) -> Placed {{
    return .{{ uv = corner.position }};
}};"
        )
    };
    let platform = platform_with_gpu();
    assert_eq!(errors_of(&platform, &program(AT_ORIGIN)), [""; 0]);
    let errors = errors_of(&platform, &program("true"));
    assert_eq!(errors.len(), 1, "a default that is wrong is said: {errors:#?}");
}

/// What no shader may hold, in a function two calls below the entry, and the end of the error's note. A literal with
/// captures is reached by the address of its environment, R-053.
const VIOLATIONS: &[(&str, &str, &str)] = &[
    ("recursion", "const inner := fn(value: u32) -> u32 { return inner(value); };", "`entry` reaches recursion"),
    (
        "c_import",
        "@c_import(.{ symbol = \"abs\" }) const outside: fn(value: s32) -> s32;
const inner := fn(value: u32) -> u32 { let result := outside(1); return value; };",
        "a `@c_import`",
    ),
    (
        "recursion between two functions one caller calls",
        "const one := fn(value: u32) -> u32 { return two(value); };
const two := fn(value: u32) -> u32 { return one(value); };
const inner := fn(value: u32) -> u32 { return one(value) + two(value); };",
        "`entry` reaches recursion",
    ),
    ("a u32 widened", "const inner := fn(value: u32) -> u32 { let wide: u64 = value; return value; };", "`u64`"),
    (
        "a u32 passed as a u64",
        "const wide := fn(value: u64) -> u32 { return 1; };
const inner := fn(value: u32) -> u32 { return wide(value); };",
        "`u64`",
    ),
    (
        "a u64 in a struct",
        "const Counted := struct { count: u64; };
const inner := fn(value: u32) -> u32 { let counted: Counted = .{ count = value }; return value; };",
        "`u64`",
    ),
    ("u64", "const inner := fn(value: u32) -> u32 { let wide: u64 = 1; return value; };", "`u64`"),
    ("f64", "const inner := fn(value: u32) -> u32 { let wide: f64 = 1; return value; };", "`f64`"),
    (
        "pointer",
        "const inner := fn(value: u32) -> u32 { let copy := value; let pointer := &copy; return pointer; };",
        "a pointer to what no slot binds",
    ),
    (
        "function value",
        "const one := fn(value: u32) -> u32 { return value; };
const inner := fn(value: u32) -> u32 { let step := one; return step(value); };",
        "a registry callback",
    ),
    (
        "literal with captures as a value",
        "const ignore := fn(step: fn(value: u32) -> u32) -> u32 { return 1; };
const inner := fn(value: u32) -> u32 { return ignore(fn[value](n: u32) -> u32 { return n + value; }); };",
        "a pointer to what no slot binds",
    ),
    (
        "the context",
        "#context.State
const Game := struct { level: u32 = 1; frames: u64 = 1; };
const inner := fn(value: u32) -> u32 { let wide := context.state.frames; return context.state.level; };",
        "`entry` reaches `context`",
    ),
];

#[test]
fn what_no_shader_may_hold_is_one_error_at_the_entry() {
    let platform = platform_with_gpu();
    for (name, inner, error) in VIOLATIONS {
        let program = format!(
            "{inner}
const helper := fn(value: u32) -> u32 {{ return inner(value); }};
@shader(.vertex)
const entry := fn(@gpu.vertex_index vertex: u32) -> @gpu.position f32x4 {{
    return if helper(vertex) > 0 {{ .{{ 0, 0, 0, 1 }} }} else {{ .{{ 1, 0, 0, 1 }} }};
}};"
        );
        let errors = errors_of(&platform, &program);
        assert_eq!(errors.len(), 1, "{name}: {errors:#?}");
        assert!(errors[0].contains(error) && errors[0].contains("N0049"), "{name}: {errors:#?}");
        assert!(errors[0].contains("entry | "), "{name}: the entry's name first, then the calls: {errors:#?}");
    }
}

#[test]
fn each_violation_of_one_function_is_an_error() {
    let program = "const inner := fn(value: u32) -> u32 {
    let wide: u64 = 1;
    let real: f64 = 1;
    let copy := value;
    let pointer := &copy;
    return value;
};
@shader(.vertex)
const entry := fn(@gpu.vertex_index vertex: u32) -> @gpu.position f32x4 {
    return if inner(vertex) > 0 { .{ 0, 0, 0, 1 } } else { .{ 1, 0, 0, 1 } };
};";
    let errors = errors_of(&platform_with_gpu(), program);
    assert_eq!(errors.len(), 3, "{errors:#?}");
    for violation in ["`u64`", "`f64`", "a pointer to what no slot binds"] {
        assert_eq!(errors.iter().filter(|error| error.contains(violation)).count(), 1, "{violation}: {errors:#?}");
    }
}

/// A literal's captures are read through the address of its environment, R-053, which no slot binds.
#[test]
fn a_literal_with_captures_known_at_compile_time_is_refused_at_the_entry() {
    let program = "const apply := fn($step: fn(value: u32) -> u32) -> u32 { return step(1); };
@shader(.vertex)
const entry := fn(@gpu.vertex_index vertex: u32) -> @gpu.position f32x4 {
    let picked := apply(fn[vertex](n: u32) -> u32 { return n + vertex; });
    return if picked > 0 { .{ 0, 0, 0, 1 } } else { .{ 1, 0, 0, 1 } };
};";
    let errors = errors_of(&platform_with_gpu(), program);
    assert!(errors.iter().any(|error| error.contains("a pointer to what no slot binds")), "{errors:#?}");
    assert!(errors.iter().all(|error| error.contains("N0049")), "{errors:#?}");
}

/// The same of what an entry binds, by a field of the bound struct and the entry's first statements.
const BOUND_VIOLATIONS: &[(&str, &str, &str)] = &[
    ("scale: f32;", "    let copy := camera;\n    let pointer := &copy;\n", "a pointer to what no slot binds"),
    ("scale: f64;", "", "`f64`"),
];

#[test]
fn what_a_bound_resource_may_not_be_is_one_error_at_the_entry() {
    let platform = platform_with_gpu();
    for (field, statements, error) in BOUND_VIOLATIONS {
        let program = format!(
            "const Bound := struct {{ offset: f32x4; {field} }};

@shader(.vertex)
const entry := fn(@gpu.uniform(0) camera: *Bound) -> @gpu.position f32x4 {{
{statements}    return camera.offset;
}};"
        );
        let errors = errors_of(&platform, &program);
        assert_eq!(errors.len(), 1, "{program}: {errors:#?}");
        assert!(errors[0].contains(error) && errors[0].contains("N0049"), "{program}: {errors:#?}");
    }
}

/// A parameter under a mark is a local of the entry's body as any other, whose value no constant knows, R-210.
#[test]
fn a_constant_that_names_a_marked_parameter_is_told_it_is_a_local() {
    let program = "@shader(.vertex)
const entry := fn(@gpu.vertex_index vertex: u32) -> @gpu.position f32x4 {
    const FIRST: u32 = vertex;
    return if FIRST > 0 { .{ 0, 0, 0, 1 } } else { .{ 1, 0, 0, 1 } };
};";
    let errors = errors_of(&platform_with_gpu(), program);
    assert_eq!(errors.len(), 1, "{errors:#?}");
    assert!(errors[0].contains("a constant is computed at compile time, and `vertex` is a local"), "{errors:#?}");
}

/// An array's index is a `u32` in a shader, R-091, and its `b1`s are packed into words of 64 bits, R-277. Nothing
/// lowers either yet, nor a constant whose value is read-only data, R-113, nor a matrix's column by a variable: said
/// once, and no error of the program's.
#[test]
fn what_nothing_lowers_for_a_shader_waits_for_its_phase() {
    let platform = platform_with_gpu();
    for statements in [
        "let list: u32[4] = .{ 1, 2, 3, 4 };\n    return list[value % 4];",
        "let flags: b1[4] = .{ true, false, true, false };\n    return value;",
        "const PAIR: u32x2 = .{ 1, 2 };\n    return value + PAIR.y;",
        "let square: f32x2x2 = .{ 1, 2, 3, 4 };\n    return if square[value % 2].x > 1 { value } else { 1 };",
    ] {
        let program = format!(
            "{HEAD}const inner := fn(value: u32) -> u32 {{
    {statements}
}};

@shader(.vertex)
const entry := fn(@gpu.vertex_index vertex: u32) -> @gpu.position f32x4 {{
    return if inner(vertex) > 2 {{ .{{ 0, 0, 0, 1 }} }} else {{ .{{ 1, 0, 0, 1 }} }};
}};
"
        );
        let (code, errors) = check_error_text(&platform, program.as_bytes());
        assert_eq!((code, errors.as_str()), (2, "nya check: not supported yet: P10\n"), "{statements}");
    }
}

/// A clause reads the names of the members behind their marks, R-240, and takes nothing from the marks.
#[test]
fn a_clause_stands_beside_a_marked_member() {
    for program in [
        "const Marked := struct(T: type) { @gpu.position place: f32x4; extra: T; } requires T != b1;",
        "const Held := union(T: type) { @implicit some: T; none; } requires T != b1;",
    ] {
        let source = format!("{HEAD}{program}\n");
        let (_, code, diagnostics) = check_run(&platform_with_gpu(), source.as_bytes());
        assert_eq!((code, diagnostics.as_slice()), (0, [].as_slice()), "{program}");
    }
}

const ENTRY: &str = "@shader(.vertex)
const entry := fn(@gpu.vertex_index vertex: u32) -> @gpu.position f32x4 {
    return if vertex > 2 { .{ 0, 0, 0, 1 } } else { .{ 1, 0, 0, 1 } };
};
";

/// R-093: the module is a `Slice(*u8)` whose count other constants take.
#[test]
fn the_spirv_of_an_entry_is_a_constant_slice_of_bytes() {
    let platform = platform_with_std(Seed(0));
    for program in [
        "const MODULE := gpu.spirv(entry);",
        "const MODULE: Slice(*u8) = gpu.spirv((entry));",
        "const MODULE := gpu.spirv(entry);\nconst WORDS: u64 = MODULE.count / 4;\nconst taken := fn(held: *u32[WORDS]) {};",
        "const module_of := fn() -> Slice(*u8) {\n    return gpu.spirv(entry);\n};",
    ] {
        let program = format!("{ENTRY}{program}");
        assert_eq!(errors_of(&platform, &program), [""; 0], "{program}");
    }
}

/// R-337: the constant waits for what the entry does, wherever the entry reaches it.
#[test]
fn the_spirv_of_an_entry_that_waits_for_a_later_phase_waits() {
    let range = "switch vertex { case 5..9: {}; case _: {}; }";
    let entry = |statement: &str| {
        format!(
            "@shader(.vertex)\nconst waiting := fn(@gpu.vertex_index vertex: u32) -> @gpu.position f32x4 {{\n    \
             {statement}\n    return {AT_ORIGIN};\n}};\n"
        )
    };
    let platform = platform_with_std(Seed(0));
    let taken = "const MODULE := gpu.spirv(waiting);\nconst main := fn() { let count := MODULE.count; };\n";
    let programs = [
        format!("{}{taken}", entry(range)),
        format!("const helper := fn(vertex: u32) {{ {range} }};\n{}{taken}", entry("helper(vertex);")),
        format!("{}const main := fn() {{ let count := gpu.spirv(waiting).count; }};\n", entry(range)),
        entry(range),
    ];
    for program in programs {
        let (code, errors) = check_error_text(&platform, format!("{HEAD}{program}").as_bytes());
        assert_eq!((code, errors.as_str()), (2, "nya check: not supported yet: P6\n"), "{program}");
    }
    // The signature of a function it calls waits, which no body of the entry's says.
    for calls in ["helper(.{});", "between();"] {
        let program = format!(
            "const helper := fn(sizes: u32[size_of(u32)]) {{}};\nconst between := fn() {{ helper(.{{}}); }};\n{}{taken}",
            entry(calls)
        );
        let (code, errors) = check_error_text(&platform, format!("{HEAD}{program}").as_bytes());
        assert_eq!((code, errors.as_str()), (2, "nya check: not supported yet: P3\n"), "{program}");
    }
    let wrong = format!("{}{taken}", entry(&format!("{range} let wrong: b8 = 3;")));
    assert_eq!(errors_of(&platform, &wrong).len(), 1, "a mistake beside it is told");
}

#[test]
fn what_has_no_spirv_is_one_error() {
    let big = "const Big := struct { cells: Camera[300]; };\nconst helper := fn(big: *Big) -> f32 {\n    \
               return 1;\n};\n@shader(.vertex)\nconst other := fn(@gpu.uniform(0) big: *Big) -> \
               @gpu.position f32x4 {\n    return .{ helper(big), 0, 0, 1 };\n};\nconst MODULE := gpu.spirv(other);";
    let cases = [
        ("const MODULE: Slice(*u32) = gpu.spirv(entry);", "N0"),
        ("const helper := fn() {};\nconst MODULE := gpu.spirv(helper);", "`helper` has no `@shader` mark"),
        ("const MODULE := gpu.spirv(3);", "this is no function"),
        ("const MODULE := gpu.spirv(entri);", "entri"),
        ("const MODULE := gpu.spirv();", "takes 1 arguments"),
        (big, "SDL binds a uniform of at most 4096"),
    ];
    let platform = platform_with_std(Seed(0));
    for (program, error) in cases {
        let errors = errors_of(&platform, &format!("{ENTRY}{program}"));
        assert_eq!(errors.len(), 1, "{program}: {errors:#?}");
        assert!(errors[0].contains(error), "{program}: {errors:#?}");
    }
}

/// The lines of an entry with a rule the back end alone holds, R-406, each a helper's or a parameter's.
const REFUSED_BY_THE_BACK_END: &[[&str; 3]] = &[
    [
        "const Big := struct { cells: Camera[300]; };",
        "fn(@gpu.uniform(0) big: *Big) -> @gpu.position f32x4 {\n    return .{ 0, 0, 0, 1 };\n};",
        "`big` takes 4800 bytes",
    ],
    [
        "const Tight := struct { weights: f32[4]; };",
        "fn(@gpu.uniform(0) tight: *Tight) -> @gpu.position f32x4 {\n    return .{ 0, 0, 0, 1 };\n};",
        "`tight.weights` holds an array",
    ],
    [
        "const Inner := struct { place: f32x2; };\nconst Outer := struct { first: f32; inner: Inner; };",
        "fn(@gpu.uniform(0) outer: *Outer) -> @gpu.position f32x4 {\n    return .{ 0, 0, 0, 1 };\n};",
        "`outer.inner` stands at byte 8",
    ],
    [
        "const Small := struct { level: u8; };",
        "fn(@gpu.uniform(0) small: *Small) -> @gpu.position f32x4 {\n    return .{ 0, 0, 0, 1 };\n};",
        "`small.level` is a `u8`",
    ],
];

/// R-091: what the back end refuses is an error at the entry's name, which names the parameter and the field, the call
/// of `gpu.spirv` beside it, and however many calls there are it is one, R-142.
#[test]
fn a_rule_the_back_end_holds_is_one_error_at_the_entry() {
    let platform = platform_with_std(Seed(0));
    for [types, entry, error] in REFUSED_BY_THE_BACK_END {
        let entry = format!("{types}\n@shader(.vertex)\nconst other := {entry}\n");
        for calls in [
            "const MODULE := gpu.spirv(other);",
            "const MODULE := gpu.spirv(other);\nconst AGAIN := gpu.spirv(other);",
            "const module_of := fn() -> Slice(*u8) {\n    let first := gpu.spirv(other);\n    return gpu.spirv(other);\n};",
        ] {
            let errors = errors_of(&platform, &format!("{entry}{calls}"));
            assert_eq!(errors.len(), 1, "{entry}{calls}: {errors:#?}");
            assert!(errors[0].contains(error), "{entry}: {errors:#?}");
            assert!(errors[0].contains(" at other | other"), "the entry's name is the primary place: {errors:#?}");
        }
    }
}

/// The same where another file of the program takes the SPIR-V too.
#[test]
fn a_rule_the_back_end_holds_is_one_error_whichever_files_take_the_spirv() {
    let [types, entry, _] = REFUSED_BY_THE_BACK_END[0];
    let shared = format!(
        "scope shared;\n\nconst gpu := scope \"std/gpu\";\n\nconst Camera := struct {{ offset: f32x4; }};\n\
                          {types}\n@shader(.vertex)\npub const other := {entry}\n"
    );
    let taking = |name: &str, imports: &str| {
        format!(
            "scope {name};\n\nconst gpu := scope \"std/gpu\";\nconst shared := scope \"shared\";\n{imports}\n\
             pub const MODULE := gpu.spirv(shared.other);\n"
        )
    };
    for shared in [shared.clone(), format!("{shared}pub const OWN := gpu.spirv(other);\n")] {
        let platform = platform_with_std(Seed(0));
        let beside = [("/project/shared.nl", &shared), ("/project/a.nl", &taking("a", ""))];
        for (path, text) in beside {
            platform.files.write(Path::new(path), text.as_bytes()).expect("the simulated file system writes");
        }
        let main = taking("main", "const a := scope \"a\";\nconst COUNT := a.MODULE.count;\n");
        let (_, code, diagnostics) = check_run(&platform, main.as_bytes());
        assert_eq!((code, diagnostics.len()), (1, 1), "{diagnostics:#?}");
        assert!(diagnostics[0].to_string().contains("shared.nl"), "{diagnostics:#?}");
    }
}

/// An entry with an error is told of it, and the constant of its SPIR-V says nothing more.
#[test]
fn an_entry_in_error_is_reported_where_it_stands_alone() {
    let platform = platform_with_std(Seed(0));
    for program in [
        "@shader(.vertex)\nconst other := fn() -> @gpu.position f32x4 {\n    return missing;\n};\n",
        "@shader(.vertex)\nconst other := fn() -> f32x4 {\n    return .{ 0, 0, 0, 1 };\n};\n",
        "@shader(.vertex)\nconst other := fn() -> @gpu.position f32x4 {\n    return other();\n};\n",
    ] {
        let errors = errors_of(&platform, &format!("{program}const MODULE := gpu.spirv(other);"));
        assert_eq!(errors.len(), 1, "{program}: {errors:#?}");
    }
}

/// R-198: an entry whose code needs the module it is compiled to has none, in whatever order the two are asked for.
#[test]
fn an_entry_that_needs_its_own_spirv_is_an_error() {
    let platform = platform_with_std(Seed(0));
    let entry =
        |body: &str| format!("@shader(.vertex)\nconst other := fn() -> @gpu.position f32x4 {{\n    {body}\n}};\n");
    let constants = "const MODULE := gpu.spirv(other);\n";
    for body in [
        "let held := MODULE.count;\n    return .{ 0, 0, 0, 1 };",
        "let held := gpu.spirv(other);\n    return .{ 0, 0, 0, 1 };",
    ] {
        for program in [format!("{}{constants}", entry(body)), format!("{constants}{}", entry(body))] {
            let errors = errors_of(&platform, &program);
            assert!(!errors.is_empty(), "{program}");
            assert!(errors.iter().any(|error| error.contains("needs itself")), "{program}: {errors:#?}");
        }
    }
}

/// R-198: a cycle of entries that take each other's SPIR-V names each step, a helper on the way among them.
#[test]
fn entries_that_need_each_other_s_spirv_name_each_step() {
    let platform = platform_with_std(Seed(0));
    let entry = |name: &str, body: &str| {
        format!("@shader(.vertex)\nconst {name} := fn() -> @gpu.position f32x4 {{\n    {body}\n}};\n")
    };
    let held = |taken: &str| format!("let held := gpu.spirv({taken});\n    return .{{ 0, 0, 0, 1 }};");
    let one = entry("one", &held("two"));
    let two = entry("two", &held("one"));
    let calling = entry("two", "return .{ helper(), 0, 0, 1 };");
    let helper = "const helper := fn() -> f32 {\n    let held := gpu.spirv(one);\n    return 1;\n};\n";
    for (program, steps) in [
        (format!("{one}{two}"), &["`one` needs `two`", "`two` needs `one`"][..]),
        (format!("{two}{one}"), &["`one` needs `two`", "`two` needs `one`"]),
        (format!("{one}{calling}{helper}"), &["`one` needs `two`", "`two` needs `helper`", "`helper` needs `one`"]),
        (entry("one", &held("one")), &["`one` needs `one`"]),
    ] {
        let errors = errors_of(&platform, &program);
        assert_eq!(errors.len(), 1, "{program}: {errors:#?}");
        assert!(steps.iter().all(|step| errors[0].contains(step)), "{program}: {errors:#?}");
    }
}
