//! Signatures read from declarations: which marks a declaration may carry, which scope owns a conversion, and what
//! `@c_import` takes.

use std::path::Path;
use std::sync::Arc;

use harness::sim::{Platform, Seed, SimulatedEnvironment};

use super::super::check::{
    CORE_PATH, LIBRARY_PATH, SOURCE_PATH, STD_PATH, check_error_text, check_run, codes_and_lines, platform_with_std,
};
use super::super::database::{database_of, declared};

#[test]
fn intrinsic_outside_std_is_one_mark_error() {
    let platform = platform_with_std(Seed(0));
    let operator = b"scope main;\n\n@intrinsic(\"u8.add\") const u8.(_ + _): fn(left: u8, right: u8) -> u8;\n";
    let (_, code, diagnostics) = check_run(&platform, operator);
    assert_eq!(code, 1, "{diagnostics:?}");
    assert_eq!(codes_and_lines(&diagnostics), [("N0013".to_owned(), 3)], "only std declares intrinsics");
    let function = b"scope main;\n\n@intrinsic(\"u8.add\") const add: fn(left: u8, right: u8) -> u8;\n";
    let (_, code, diagnostics) = check_run(&platform, function);
    assert_eq!(code, 1, "{diagnostics:?}");
    assert_eq!(codes_and_lines(&diagnostics), [("N0013".to_owned(), 3)], "and no missing body beside it");
    for used in ["let sum := add;", "let sum: fn(left: u8, right: u8) -> u8 = add;", "let sum := add(1, 2);"] {
        let used = format!(
            "scope main;\n\n@intrinsic(\"u8.add\") const add := fn(left: u8, right: u8) -> u8;\n\n\
             const main := fn() {{\n    {used}\n}};\n"
        );
        let (_, code, diagnostics) = check_run(&platform, used.as_bytes());
        assert_eq!(code, 1, "{diagnostics:?}");
        assert_eq!(codes_and_lines(&diagnostics), [("N0013".to_owned(), 3)], "a use is no second error: {used}");
    }
}

#[test]
fn conversion_is_declared_by_a_scope_owning_one_of_its_types() {
    let platform = platform_with_std(Seed(0));
    let foreign = b"scope main;\n\nconst u64.(_) := fn(value: s8) -> u64 {\n    return 0;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, foreign);
    assert_eq!(code, 1, "{diagnostics:?}");
    assert_eq!(codes_and_lines(&diagnostics), [("N0011".to_owned(), 3)], "main owns neither u64 nor s8");
    let owned = b"scope main;\n\nconst Meters := struct {\n    length: u64;\n};\n\nconst u64.(_) := fn(meters: Meters) -> u64 {\n    return meters.length;\n};\n\nconst length := fn(distance: Meters) -> u64 {\n    return u64.(distance);\n};\n";
    let (_, code, diagnostics) = check_run(&platform, owned);
    assert_eq!((code, diagnostics.len()), (0, 0), "main owns Meters: {diagnostics:?}");
    let identity = b"scope main;\n\nconst same := fn(count: u64) -> u64 {\n    return u64.(count);\n};\n";
    let (_, code, diagnostics) = check_run(&platform, identity);
    assert_eq!(code, 1, "{diagnostics:?}");
    assert_eq!(codes_and_lines(&diagnostics), [("N0011".to_owned(), 4)], "language/core declares no u64.(u64)");
}

#[test]
fn a_boolean_literal_converts_into_b8_and_a_value_of_b8_does_not() {
    let platform = platform_with_std(Seed(0));
    let literals = b"scope main;\n\nconst set := fn() -> b8 {\n    let on: b8 = b8.(true);\n    \
        let off: b8 = b8.((false));\n    return on != off;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, literals);
    assert_eq!((code, diagnostics.len()), (0, 0), "an untyped boolean is typed as b8: {diagnostics:?}");
    let value = b"scope main;\n\nconst same := fn(is_set: b8) -> b8 {\n    return b8.(is_set);\n};\n";
    let (_, code, diagnostics) = check_run(&platform, value);
    assert_eq!(code, 1, "{diagnostics:?}");
    assert_eq!(codes_and_lines(&diagnostics), [("N0011".to_owned(), 4)], "language/core declares no b8.(b8)");
    let number = b"scope main;\n\nconst one := fn() -> u32 {\n    return u32.(true);\n};\n";
    let (_, code, diagnostics) = check_run(&platform, number);
    assert_eq!(code, 1, "{diagnostics:?}");
    assert_eq!(codes_and_lines(&diagnostics), [("N0011".to_owned(), 4)], "language/core declares no u32.(b8)");
}

#[test]
fn a_boolean_literal_converts_into_b1_and_a_value_of_the_other_boolean_waits() {
    let source = |body: &str| format!("scope main;\n\nconst set := fn(is_set: b8, bit: b1) {{\n    {body}\n}};\n");
    let platform = platform_with_std(Seed(0));
    for literal in ["let on: b1 = b1.(true);", "let off := b1.((false));"] {
        let (_, code, diagnostics) = check_run(&platform, source(literal).as_bytes());
        assert_eq!((code, diagnostics.len()), (0, 0), "`{literal}` types it as b1, R-115: {diagnostics:?}");
    }
    for value in ["let on := b1.(is_set);", "let wide := b8.(bit);"] {
        let (code, errors) = check_error_text(&platform, source(value).as_bytes());
        assert_eq!((code, errors.as_str()), (2, "nya check: not supported yet: P2\n"), "`{value}` is no mistake");
    }
}

#[test]
fn scalar_conversion_operator_widens_only() {
    let platform = platform_with_std(Seed(0));
    let core_path = Path::new(CORE_PATH);
    let mut core = platform.files.read(core_path).expect("the copied core reads");
    core.extend_from_slice(b"\n@intrinsic(\"u64.convert.u8\") pub const u8.(_): fn(value: u64) -> u8;\n");
    platform.files.write(core_path, &core).expect("the simulated file system writes");
    let used = b"scope main;\n\nconst low := fn(count: u64) -> u8 {\n    return u8.(count);\n};\n";
    let (_, code, diagnostics) = check_run(&platform, used);
    assert_eq!(code, 1, "{diagnostics:?}");
    assert_eq!(diagnostics.len(), 1, "a narrowing u8.(_) is one error: {diagnostics:?}");
    assert_eq!(diagnostics[0]["code"], "N0013", "at its intrinsic mark");
}

#[test]
fn c_import_takes_the_c_library_alone_and_no_body() {
    let platform = platform_with_std(Seed(0));
    let library = b"scope main;\n\n@c_import(.{ library = \"m\" }) const cosine_bits: fn(value: u64) -> u64;\n";
    let (_, code, diagnostics) = check_run(&platform, library);
    assert_eq!(code, 1, "{diagnostics:?}");
    assert_eq!(codes_and_lines(&diagnostics), [("N0013".to_owned(), 3)], "no library `m` is shipped");
    assert!(diagnostics[0]["message"].as_str().is_some_and(|message| message.contains("`m`")), "{diagnostics:?}");
    let body = b"scope main;\n\n@c_import const f := fn() {\n};\n";
    let (_, code, diagnostics) = check_run(&platform, body);
    assert_eq!(code, 1, "{diagnostics:?}");
    assert_eq!(codes_and_lines(&diagnostics), [("N0013".to_owned(), 3)], "a body takes no @c_import");
}

#[test]
fn a_c_import_takes_a_struct_of_cs_layout_alone() {
    let platform = platform_with_std(Seed(0));
    let source = b"scope main;\n\nconst Pair := struct {\n    left: u32;\n    right: u32;\n};\n\n@c_import(.{ library = \"c\" })\nconst take: fn(pair: Pair);\n";
    let (_, code, diagnostics) = check_run(&platform, source);
    assert_eq!(code, 1, "{diagnostics:?}");
    assert_eq!(codes_and_lines(&diagnostics), [("N0013".to_owned(), 9)], "C does not know where nya puts its fields");
    let marked = [b"scope main;\n\n@c_layout", source.strip_prefix(b"scope main;\n").expect("it opens so")].concat();
    let (_, code, diagnostics) = check_run(&platform, &marked);
    assert_eq!((code, diagnostics.len()), (0, 0), "{diagnostics:?}");
}

#[test]
fn a_function_type_s_result_leaves_the_body_to_the_function_and_takes_none_itself() {
    let platform = platform_with_std(Seed(0));
    let returned = b"scope main;\n\nconst g := fn(p: *u32) -> fn(a: u32) -> u32 {\n    return g(p);\n};\n";
    let (_, code, diagnostics) = check_run(&platform, returned);
    assert_eq!((code, diagnostics.len()), (0, 0), "the block is g's, R-050: {diagnostics:?}");
    let written = [
        "const f := fn(g: fn(a: u32) -> u32 { return a; }) -> u32 {\n    return 1;\n};\n",
        "@c_import const f: fn(a: u32) -> u32 { return a; };\n",
        "const f: fn(x: u8) { return; };\n",
    ];
    for declaration in written {
        let source = format!("scope main;\n\n{declaration}");
        let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
        assert_eq!(code, 1, "{diagnostics:?}");
        assert_eq!(codes_and_lines(&diagnostics), [("N0003".to_owned(), 3)], "a type takes no body: {declaration}");
    }
}

#[test]
fn a_function_without_a_body_is_one_error() {
    let platform = platform_with_std(Seed(0));
    let source = b"scope main;\n\nconst f := fn() -> u8;\n\nconst g := fn() -> u8 {\n    return f();\n};\n";
    let (_, code, diagnostics) = check_run(&platform, source);
    assert_eq!(code, 1, "{diagnostics:?}");
    assert_eq!(codes_and_lines(&diagnostics), [("N0019".to_owned(), 6)], "`f` is a type, and its call says so, R-071");
}

#[test]
fn a_constant_names_a_function_type() {
    let platform = platform_with_std(Seed(0));
    let types = "scope main;\n\nconst Operation := fn(hero: *Hero, value: u64) -> u64;\n\n\
                 const Hero := struct {\n    act: Operation;\n    next: Next;\n};\n\n\
                 const Next := fn(value: u64) -> Operation;\n\n";
    let used = "const act := fn(hero: *Hero, value: u64) -> u64 {\n    return value;\n};\n\n\
                const next := fn(value: u64) -> Operation {\n    return act;\n};\n\n\
                const run := fn() -> u64 {\n    const Local := fn(value: u64) -> Operation;\n    \
                let local: Local = next;\n    let hero: Hero = .{ act = act, next = next };\n    \
                return local(1)(&hero, hero.next(2)(&hero, 3));\n};\n";
    let (_, code, diagnostics) = check_run(&platform, format!("{types}{used}").as_bytes());
    assert_eq!((code, diagnostics.len()), (0, 0), "{diagnostics:?}");
    let cases = [
        ("const Chain := fn(value: Chain) -> u8;\n", "N0041"),
        ("const First := fn(value: u8) -> Second;\nconst Second := fn(value: First) -> u8;\n", "N0041"),
        (
            "const Wrong := fn(value: Missing) -> u8;\nconst use := fn(value: Wrong) -> u8 {\n    return 1;\n};\n",
            "N0008",
        ),
        ("const Kind := fn() -> u8;\nconst value: u8 = Kind;\n", "N0017"),
    ];
    for (source, expected) in cases {
        let (_, code, diagnostics) = check_run(&platform, format!("scope main;\n\n{source}").as_bytes());
        let codes: Vec<String> = codes_and_lines(&diagnostics).into_iter().map(|(code, _)| code).collect();
        assert_eq!((code, codes), (1, vec![expected.to_owned()]), "{source}: {diagnostics:?}");
    }
}

#[test]
fn a_function_type_may_leave_out_its_parameters_names() {
    let database = database_of(
        "scope main;\n\nconst Pair := struct { left: u8; };\n\n\
         const f := fn(named: fn(left: u32, right: Pair) -> u32, bare: fn(u32, Pair) -> u32) -> u8 {\n    \
         return 1;\n};\n",
    );
    let f = declared(&database, "f");
    let signature = database.declaration_signature(f);
    assert_eq!(signature.diagnostics, []);
    let function = signature.function().expect("f is a function");
    assert_eq!(function.parameters[0], function.parameters[1], "a name is no part of the type, R-050");
}

#[test]
fn a_type_holding_itself_by_value_is_never_clean_though_nothing_uses_it() {
    let platform = platform_with_std(Seed(0));
    let types = "const A := struct { b: B; };\n\nconst B := struct { a: A; };\n";
    for rest in ["", "\nconst f := fn(a: *A) { };\n"] {
        let (_, code, diagnostics) = check_run(&platform, format!("scope main;\n\n{types}{rest}").as_bytes());
        assert_eq!((code, codes_and_lines(&diagnostics)), (1, vec![("N0041".to_owned(), 3)]), "{diagnostics:?}");
    }
}

#[test]
fn a_name_declared_twice_in_a_scope_or_a_struct_is_never_clean() {
    let platform = platform_with_std(Seed(0));
    for twice in [
        "const S := struct { a: u8; a: u16; };",
        "const f := 1;\n\nconst f := 2;",
        "const T := struct { a: u8; };\n\nconst T := struct { a: u16; };",
        "const f := 1;\n\nconst f := fn() {};",
        "const f := fn() {};\n\nconst f := 1;",
    ] {
        let (_, code, diagnostics) = check_run(&platform, format!("scope main;\n\n{twice}\n").as_bytes());
        assert_eq!((code, diagnostics.len()), (1, 1), "R-210's error: {twice}: {diagnostics:?}");
        assert_eq!(diagnostics[0]["code"], "N0030", "{twice}");
    }
    for (equal, line) in [
        ("const f := fn(a: u8) {};\n\nconst f := fn(a: u16) {};\n\nconst f := fn(b: u8) {};", 7),
        ("const P := struct {};\n\nconst P.f := fn(a: u8) {};\n\nconst P.f := fn(b: u8) {};", 7),
        ("const P := struct {};\n\nconst Q := P;\n\nconst P.f := fn(a: u8) {};\n\nconst Q.f := fn(b: u8) {};", 9),
        ("const g := fn() {\n    const f := fn(a: u8) {};\n    const f := fn(b: u8) {};\n};", 5),
    ] {
        let (_, code, diagnostics) = check_run(&platform, format!("scope main;\n\n{equal}\n").as_bytes());
        assert_eq!((code, codes_and_lines(&diagnostics)), (1, vec![("N0030".to_owned(), line)]), "R-186: {equal}");
    }
    let untagged =
        b"scope main;\n\nconst _ := 1;\n\nconst _ := 2;\n\nconst P := struct {};\n\nconst P.f := fn(a: u8) {};\n\n\
        const P.f := fn(a: u16) {};\n\nconst f := fn(a: u8) {};\n\n\
        const f := fn(a: u16) {};\n";
    let (_, code, diagnostics) = check_run(&platform, untagged);
    let expected = vec![("N0031".to_owned(), 3), ("N0031".to_owned(), 5)];
    assert_eq!((code, codes_and_lines(&diagnostics)), (1, expected), "`_` repeats, and each needs its tag, R-064");
}

#[test]
fn overloads_over_a_broken_files_types_are_not_taken_for_equal() {
    let platform = platform_with_std(Seed(0));
    let shapes = Path::new(SOURCE_PATH).with_file_name("shapes.nl");
    platform.files.write(&shapes, b"scope shapes;\n\npub const := ;\n").expect("the simulated file system writes");
    let source = b"scope main;\n\nconst shapes := scope \"shapes\";\n\nconst area := fn(shape: shapes.Circle) {};\n\n\
        const area := fn(shape: shapes.Square) {};\n";
    let (code, errors) = check_error_text(&platform, source);
    assert_eq!((code, errors.as_str()), (1, ""), "the broken file's own diagnostics are its one report, R-380");
}

#[test]
fn the_float_types_are_known_and_a_later_type_names_its_phase() {
    let database = database_of("scope main;\n\nconst P := struct { x: f32; y: f64; };\n");
    let signature = database.declaration_signature(declared(&database, "P"));
    assert_eq!(signature.diagnostics, []);
    assert_eq!(signature.describe(&database), "struct { x: f32; y: f64 }");
    let platform = platform_with_std(Seed(0));
    let known = b"scope main;\n\nconst P := struct { x: f32; };\n\nconst f := fn(p: P, y: f64) -> f32 {\n    \
        return p.x;\n};\n";
    let (code, errors) = check_error_text(&platform, known);
    assert_eq!((code, errors.as_str()), (0, ""), "a float field reads");
    for (declaration, phase) in [
        ("const P := struct { half: f16; };", "P3"),
        ("const P := struct { position: f16x3; };", "P3"),
        ("const f := fn(letter: char) { };", "P3"),
        ("const g := fn(x: f32) {};\n\nconst g := fn(x: b8) {};\n\nconst f := fn() { g(1); };", "P3"),
    ] {
        let (code, errors) = check_error_text(&platform, format!("scope main;\n\n{declaration}\n").as_bytes());
        assert_eq!((code, errors), (2, format!("nya check: not supported yet: {phase}\n")), "{declaration}");
    }
    for declaration in [
        "const X: f32 = 1;",
        "const X: f32 = 1.5;",
        "const X := 1.5;",
        "const f := fn() { let x: f32 = 1; };",
        "const f := fn(x: f32) -> f32 { return x + x; };",
        "const f := fn(x: f32) -> f64 { return f64.(x); };",
        "const f := fn(x: f32) -> f64 { return x; };",
    ] {
        let (code, errors) = check_error_text(&platform, format!("scope main;\n\n{declaration}\n").as_bytes());
        assert_eq!((code, errors.as_str()), (0, ""), "{declaration}");
    }
    let unknown = b"scope main;\n\nconst P := struct { x: f33; };\n";
    let (_, code, diagnostics) = check_run(&platform, unknown);
    assert_eq!((code, codes_and_lines(&diagnostics)), (1, vec![("N0008".to_owned(), 3)]));
}

/// A library is shipped where the toolchain's archives hold it, R-403, and the error for any other names those.
#[test]
fn a_shipped_library_is_imported_by_its_name() {
    let platform = platform_with_std(Seed(0));
    let archive = Path::new(STD_PATH).with_file_name("archives").join("x86_64-linux-glibc/sdl/libsdl.a");
    platform.files.write(&archive, b"").expect("the simulated file system writes");
    let variables = [("NYA_LIB", LIBRARY_PATH), ("NYA_ARCHIVES", "/toolchain/archives")];
    assert!(archive.starts_with(variables[1].1), "{}", archive.display());
    let variables = variables.map(|(name, value)| (name.to_owned(), value.to_owned())).to_vec();
    let environment = Arc::new(SimulatedEnvironment::new(Vec::new(), variables, 1));
    let platform = Platform { environment, ..platform };
    let shipped = b"scope main;\n\n@c_import(.{ library = \"sdl\" }) const SDL_GetVersion: fn() -> s32;\n";
    let (_, code, diagnostics) = check_run(&platform, shipped);
    assert_eq!((code, diagnostics.len()), (0, 0), "{diagnostics:?}");
    let other = b"scope main;\n\n@c_import(.{ library = \"sdl2\" }) const SDL_GetVersion: fn() -> s32;\n";
    let (_, code, diagnostics) = check_run(&platform, other);
    assert_eq!(code, 1, "{diagnostics:?}");
    assert_eq!(codes_and_lines(&diagnostics), [("N0013".to_owned(), 3)]);
    let message = diagnostics[0]["message"].as_str().expect("a message");
    assert!(message.contains("`sdl2`") && message.contains("`sdl`"), "{message}");
}

/// What a later phase brings is named by that phase, never called a mistake of the program's.
#[test]
fn what_a_later_phase_brings_is_named_with_it() {
    let platform = platform_with_std(Seed(0));
    for (declaration, phase) in [
        ("@c_export const next := fn() -> u32 { return 1; };", "P8"),
        ("@align(64) const Point := struct { x: u32; };", "P3"),
        ("const Point := struct { @align(64) x: u32; };", "P3"),
        ("@synchronizes const Flag := struct { word: u32; };", "P9"),
        ("@must_use const next := fn() -> u32 { return 1; };", "P6"),
        ("@implicit const u64.(_) := fn(flag: Flag) -> u64 { return 1; };\n\nconst Flag := struct { on: b8; };", "P2"),
    ] {
        let (code, errors) = check_error_text(&platform, format!("scope main;\n\n{declaration}\n").as_bytes());
        assert_eq!((code, errors), (2, format!("nya check: not supported yet: {phase}\n")), "{declaration}");
    }
    for (declaration, line) in
        [("@c_layuot const Point := struct { x: u32; };", 3), ("@alignn const next := fn() {};", 3)]
    {
        let (_, code, diagnostics) = check_run(&platform, format!("scope main;\n\n{declaration}\n").as_bytes());
        assert_eq!((code, codes_and_lines(&diagnostics)), (1, vec![("N0013".to_owned(), line)]), "{declaration}");
    }
}

/// `T.(x)` is a `T`, R-044, so its function returns no other type.
#[test]
fn r044_a_conversion_returns_the_type_it_is_attached_to() {
    let types = "scope main;\nconst Foot := struct { x: u32; };\nconst Meter := struct { x: u32; };\n\
        const Box := struct(T: type) { x: T; };\n";
    for (conversion, message) in [
        (
            "const u8.(_) := fn(x: *Foot) -> u16 { return 300; };",
            "a conversion `u8.(_)` returns a `u8`, and this one a `u16`",
        ),
        ("const Meter.(_) := fn(x: Foot) -> Foot { return x; };", "returns a `Meter`, and this one a `Foot`"),
        ("const Meter.(_) := fn(x: Foot) -> *Meter { return &.{ x = 1 }; };", "this one a `*Meter`"),
        ("const Meter.(_) := fn(x: Foot) { };", "this one a `void`"),
    ] {
        let source = format!("{types}{conversion}\n");
        let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
        assert_eq!((code, diagnostics.len()), (1, 1), "{conversion}: {diagnostics:?}");
        let shown = diagnostics[0]["message"].as_str().unwrap_or_default();
        assert!(shown.contains(message), "{conversion}: {shown}");
        assert_eq!(diagnostics[0]["code"], "N0009", "{conversion}");
    }
    for conversion in [
        "const u8.(_) := fn(x: *Foot) -> u8 { return 3; };",
        "const Meter.(_) := fn(x: Foot) -> Meter { return .{ x = x.x }; };",
    ] {
        let source = format!("{types}{conversion}\n");
        let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
        assert_eq!((code, diagnostics.len()), (0, 0), "{conversion}: {diagnostics:?}");
    }
}
