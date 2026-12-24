//! Constants whose value a body gives, R-070: of struct, array, vector and slice type and of what a call returns, the
//! names that read them, and what a constant's value may not hold.

use std::path::{Path, PathBuf};

use frontend::database::SourceText;
use frontend::diagnostic::{Code, FileId};
use frontend::loader::{Layout, Loaded, load};
use harness::jobs::SimulatedExecutor;
use harness::sim::Seed;

use super::super::check::{STD_PATH, check_error_text, check_run, codes_and_lines, platform_with_std};

const TYPES: &str = "scope main;

const Point := struct {
    x: u32;
    y: u32 = 2;
};

const Line := struct {
    from: Point;
    to: Point;
};

const point_make := fn(x: u32) -> Point {
    return .{ x = x };
};

const take := fn(point: *Point, x: *u32, y: u32) {
};
";

/// The exit code and diagnostics of `TYPES` and `rest`, which begins on line 19.
fn rest_run(rest: &str) -> (u8, Vec<serde_json::Value>) {
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), format!("{TYPES}{rest}").as_bytes());
    (code, diagnostics)
}

#[test]
fn constants_of_every_type_check() {
    for rest in [
        "const ORIGIN: Point = .{ x = 0, y = 0 };",
        "const ORIGIN := Point.{ x = 0 };",
        "const MADE := point_make(3);",
        "const LINE: Line = .{ from = ORIGIN, to = point_make(1) };\nconst ORIGIN := Point.{ x = 0 };",
        "const PRIMES: u32[4] = .{ 2, 3, 5, 7 };\nconst SECOND := PRIMES[1];",
        "const GRID: u32[2][2] = .{ .{ 1, 2 }, .{ 3, 4 } };",
        "const POINTS: Point[2] = .{ .{ x = 1 }, .{ x = 2 } };",
        "const AXIS: f32x4 = .{ 0.0, 1.0, 0.0, 0.0 };",
        "const NOBODY: ?Point = .none;",
        "const SOMEBODY: ?Point = .some(.{ x = 1 });",
        "const THREE: ?u32 = 3;\nconst FOUR: ?u32 = 1 + 3;\nconst LEAST: ?s32 = -(1 + 3);\nconst TRUE: ?b8 = 1 < 3;",
        "const f := fn() -> ?u8 {\n    let half: ?f32 = 1 / 2.0;\n    return 255 - 1;\n};",
        "const LINE := Line.{ from = .{ x = 1 }, to = .{ x = 2 } };\nconst FROM := LINE.from;\nconst X: u32 = LINE.from.x;",
        "const POINTER: *Point = &ORIGIN;\nconst ORIGIN := Point.{ x = 0 };",
        "const CHOSEN: u32 = switch true { case true { 1 } case false { 2 } };",
        "const COUNTED: u32 = {\n    const STEP: u32 = 3;\n    let mut sum: u32 = 0;\n    sum += STEP;\n    sum\n};",
    ] {
        let (code, diagnostics) = rest_run(rest);
        assert_eq!((code, diagnostics.len()), (0, 0), "{rest}: {diagnostics:?}");
    }
}

#[test]
fn a_constant_is_read_as_the_place_it_is() {
    let (code, diagnostics) = rest_run(
        "const LINE := Line.{ from = .{ x = 1 }, to = .{ x = 2 } };\nconst PRIMES: u32[4] = .{ 2, 3, 5, 7 };\n\
         const f := fn(index: u64) -> u32 {\n    const LOCAL := Point.{ x = 9 };\n    \
         take(&LINE.from, &LINE.to.x, LOCAL.y);\n    take(&LOCAL, &PRIMES[index], PRIMES[index]);\n    \
         let copy := LINE;\n    return copy.to.x + PRIMES[3];\n};\n",
    );
    assert_eq!((code, diagnostics.len()), (0, 0), "R-113: {diagnostics:?}");
}

#[test]
fn what_is_wrong_with_a_constant_is_one_error_where_it_stands() {
    for (rest, code, line, what) in [
        ("const WRONG: Point = .{ y = 1 };", Code::FieldMissing, 19, "leaves out `x`"),
        ("const WRONG := Point.{ y = 1 };", Code::FieldMissing, 19, "leaves out `x`"),
        ("const WRONG: u32 = point_make(1);", Code::TypeMismatch, 19, "expected `u32`, found `Point`"),
        ("const WRONG := point_make(1).z;", Code::FieldUnknown, 19, "no field `z`"),
        ("const ORIGIN := Point.{ x = 0 };\nconst WRONG := ORIGIN.z;", Code::FieldUnknown, 20, "no field `z`"),
        ("const WRONG: Point = missing(1);", Code::NameUnknown, 19, "`missing`"),
        ("const WRONG: Missing = .{ x = 1 };", Code::NameUnknown, 19, "`Missing`"),
        ("const WRONG: u32 = {\n    return 1;\n};", Code::ReturnInvalid, 20, "stands in no function"),
        (
            "const ORIGIN := Point.{ x = 0 };\nconst f := fn() {\n    ORIGIN.x = 1;\n};",
            Code::PlaceInvalid,
            21,
            "a constant is read-only memory",
        ),
        (
            "const ORIGIN := Point.{ x = 0 };\nconst f := fn() {\n    let writing := &mut ORIGIN;\n};",
            Code::PlaceInvalid,
            21,
            "a constant is read-only memory",
        ),
    ] {
        let (exit, diagnostics) = rest_run(rest);
        assert_eq!(
            (exit, codes_and_lines(&diagnostics)),
            (1, vec![(code.to_string(), line)]),
            "{rest}: {diagnostics:?}"
        );
        let message = diagnostics[0]["message"].as_str().unwrap_or_default();
        assert!(message.contains(what), "{rest}: {message}");
    }
}

/// Constants that take their types from each other have none; a constant with a type stands on no such cycle.
#[test]
fn constants_without_a_type_that_need_each_others_are_one_cycle() {
    for (rest, needs) in [
        ("const A := Point.{ x = B.x };\nconst B := Point.{ x = A.x };", "`A` needs `B`, `B` needs `A`"),
        ("const A := Point.{ x = A.x };", "`A` needs `A`"),
        ("const A := B.x;\nconst B := Point.{ x = A };", "`A` needs `B`, `B` needs `A`"),
        // A pattern matches a number constant of its name, and whether `B` is one its value decides.
        (
            "const A := switch Point.{ x = 1 } { case B { B.x } };\nconst B := Point.{ x = A };",
            "`A` needs `B`, `B` needs `A`",
        ),
    ] {
        let (code, diagnostics) = rest_run(rest);
        assert_eq!((code, codes_and_lines(&diagnostics)), (1, vec![(Code::NeedsItself.to_string(), 19)]), "{rest}");
        let message = diagnostics[0]["message"].as_str().unwrap_or_default();
        assert!(message.contains(needs), "{rest}: {message}");
    }
}

/// A constant whose value decides the type of what the value reads needs itself, through a count, a field's type and a
/// pointer alike.
#[test]
fn a_count_that_reads_what_it_counts_is_one_cycle() {
    for (rest, needs) in [
        ("const N := LIST.count;\nconst LIST: u8[N] = .{ 1, 2 };", &["`N` needs `LIST`", "`LIST` needs `N`"][..]),
        ("const N := LIST[0].count;\nconst LIST: u8[2][N] = .{};", &["`N` needs `LIST`", "`LIST` needs `N`"][..]),
        (
            "const N := PLACE.count;\nconst PLACE: *u8[N] = &LIST;\nconst LIST: u8[2] = .{ 1, 2 };",
            &["`N` needs `PLACE`", "`PLACE` needs `N`"][..],
        ),
        (
            "const N := HELD.k;\nconst S := struct { a: u8[N]; k: u64; };\nconst HELD: S = .{ a = .{ 1, 2 }, k = 2 };",
            &["`N` needs `HELD`", "`HELD` needs `S`", "`S` needs `N`"][..],
        ),
        (
            "const N := HELD.k;\nconst S := struct { a: u8[N]; k: u64; };\nconst HELD := S.{ a = .{ 1, 2 }, k = 2 };",
            &["`N` needs `HELD`", "`HELD` needs `S`", "`S` needs `N`"][..],
        ),
        (
            "const S := struct { a: u8[N]; k: u64; };\nconst make := fn() -> S {\n    \
             return .{ a = .{ 1, 2 }, k = 2 };\n};\nconst N := make().k;",
            &["`N` needs `make`", "`make` needs `S`", "`S` needs `N`"][..],
        ),
        (
            "const taken := fn(list: *u8[N]) -> u64 {\n    return 2;\n};\nconst LIST: u8[2] = .{ 1, 2 };\n\
             const N := taken(&LIST);",
            &["`N` needs `taken`", "`taken` needs `N`"][..],
        ),
        (
            "const S := struct { k: u64; };\nconst S.taken := fn(value: S, list: *u8[N]) -> u64 {\n    \
             return 2;\n};\nconst HELD := S.{ k = 1 };\nconst LIST: u8[2] = .{ 1, 2 };\n\
             const N := HELD.taken(&LIST);",
            &["`N` needs `S.taken`", "`S.taken` needs `N`"][..],
        ),
        (
            "const taken := fn(value: u32) -> u64 {\n    return 1;\n};\nconst taken := fn(list: *u8[N]) -> u64 {\n    \
             return 2;\n};\nconst LIST: u8[2] = .{ 1, 2 };\nconst N := taken(&LIST);",
            &["`N` needs `taken`", "`taken` needs `N`"][..],
        ),
        // No name leads to the conversion, so the constant that uses it says that it needs itself.
        (
            "const S := struct { k: u64; };\nconst S.(_) := fn(list: u8[N]) -> S {\n    return .{ k = 2 };\n};\n\
             const LIST: u8[2] = .{ 1, 2 };\nconst N := S.(LIST).k;",
            &["`N` needs itself to be computed"][..],
        ),
        (
            "const f := fn() -> u64 {\n    let list: u8[N] = .{ 1, 2 };\n    return 2;\n};\nconst N: u64 = f();",
            &["`N` needs itself to be computed: `N` needs `f`, `f` needs `N`"][..],
        ),
        ("const N: u64 = {\n    let list: u8[N] = .{ 1, 2 };\n    2\n};", &["`N` needs `N`"][..]),
        // The function comes first in the order of keys and has no body.
        (
            "@c_import const a_read: fn(list: *u8[size]) -> u64;\nconst LIST: u8[2] = .{ 1, 2 };\n\
             const size := a_read(&LIST);",
            &["`a_read` needs `size`", "`size` needs `a_read`"][..],
        ),
    ] {
        let (code, diagnostics) = rest_run(rest);
        let codes: Vec<String> = codes_and_lines(&diagnostics).into_iter().map(|(code, _)| code).collect();
        assert_eq!((code, codes), (1, vec![Code::NeedsItself.to_string()]), "{rest}: {diagnostics:?}");
        let message = diagnostics[0]["message"].as_str().unwrap_or_default();
        assert!(needs.iter().all(|need| message.contains(need)), "{rest}: {message}");
    }
}

/// What a constant names without needing it closes no cycle, R-198: a type behind a pointer, a field that a parameter's
/// default writes.
#[test]
fn a_name_that_is_not_needed_closes_no_cycle() {
    for rest in [
        "const N: u64 = 2;\nconst LIST: u8[N] = .{ 1, 2 };\nconst COUNT := LIST.count;",
        "const S := struct { data: u8[N]; };\nconst Holder := struct(P: type) { target: ?P; size: u64; };\n\
         const T: Holder(*S) = .{ target = .none, size = 4 };\nconst N := T.size;",
    ] {
        let (code, diagnostics) = rest_run(rest);
        assert_eq!((code, diagnostics.len()), (0, 0), "{rest}: {diagnostics:?}");
    }
    // A parameter's default waits for its phase, and the program for that alone.
    let waiting = "const Box := struct { wide: u32; };\nconst read := fn(box: Box = .{ wide = 1 }) -> u32 {\n    \
                   return box.wide;\n};\nconst wide := read();";
    let (code, diagnostics) = rest_run(waiting);
    assert_eq!((code, diagnostics.len()), (2, 0), "{diagnostics:?}");
}

/// Which signature or body is asked for first decides nothing about a cycle's one error, and what another type's
/// conversion or function of the same name needs closes none.
#[test]
fn a_cycle_through_a_type_reports_the_same_whatever_is_asked_first() {
    for (rest, errors) in [
        ("const LIST: u8[N + A] = .{};\nconst N := LIST.count;\nconst A := LIST.count;", 1),
        ("const f := fn() -> u64 {\n    let list: u8[N] = .{ 1, 2 };\n    return 2;\n};\nconst N: u64 = f();", 1),
        ("const N: u64 = {\n    let list: u8[N] = .{ 1, 2 };\n    2\n};", 1),
        // The second cycle leads to the first.
        (
            "const f := fn() -> u64 {\n    let list: u8[N] = .{ 1, 2 };\n    return 2;\n};\nconst N: u64 = f();\n\
             const g := fn() -> u64 {\n    let list: u8[M] = .{ 1, 2 };\n    return f();\n};\nconst M: u64 = g();",
            2,
        ),
        // The function between `M` and `g` meets no cycle itself.
        (
            "const f := fn() -> u64 {\n    let list: u8[N] = .{ 1, 2 };\n    return 2;\n};\nconst N: u64 = f();\n\
             const g := fn() -> u64 {\n    let list: u8[M] = .{ 1, 2 };\n    return f();\n};\n\
             const pass := fn() -> u64 {\n    return g();\n};\nconst M: u64 = pass();",
            2,
        ),
        (
            "const taken := fn(list: *u8[N]) -> u64 {\n    return 1;\n};\nconst taken := fn(value: u64) -> u64 {\n    \
             return value;\n};\nconst N: u64 = taken(2);",
            1,
        ),
        (
            "const S := struct { k: u64; };\nconst T := struct { k: u64; };\n\
             const same := fn(value: u64) -> u64 {\n    return S.(value).k;\n};\n\
             const T.(_) := fn(list: u8[N]) -> T {\n    return .{ k = 2 };\n};\n\
             const S.(_) := fn(value: u64) -> S {\n    return .{ k = value };\n};\nconst N: u64 = same(2);",
            0,
        ),
        (
            "const S := struct { k: u64; };\nconst T := struct { k: u64; };\n\
             const T.taken := fn(value: T, list: *u8[N]) -> u64 {\n    return 2;\n};\n\
             const S.taken := fn(value: S) -> u64 {\n    return value.k;\n};\n\
             const HELD := S.{ k = 2 };\nconst N: u64 = HELD.taken();",
            0,
        ),
    ] {
        let main = PathBuf::from("/project/main.nl");
        let messages_after = |asked: Option<(usize, bool)>| {
            let platform = platform_with_std(Seed(0));
            platform.files.write(&main, format!("scope main;\n\n{rest}\n").as_bytes()).expect("a write");
            let layout = Layout { std: PathBuf::from(STD_PATH), project: PathBuf::from("/project") };
            let loaded = load(&platform, &SimulatedExecutor::new(Seed(0)), layout, &main);
            let file = loaded.database.file(&main).expect("main.nl is loaded");
            let declared = loaded.database.declarations_placed(file);
            if let Some((index, is_body)) = asked {
                let declaration = declared[index].declaration;
                match is_body {
                    true => drop(loaded.database.body_check(declaration)),
                    false => drop(loaded.database.declaration_signature(declaration)),
                }
            }
            let (diagnostics, waits_for) = loaded.file_check(file);
            assert!(waits_for.is_none(), "{rest}");
            let messages = diagnostics.iter().map(|error| {
                let span = error.primary().expect("a cycle's error has a place").span;
                assert_eq!(span.file, FileId(0), "{rest}: {error:?}");
                format!("{:?} {} at {}", error.code, error.message, span.start)
            });
            (messages.collect::<Vec<String>>(), declared.len())
        };
        let (expected, declared) = messages_after(None);
        assert_eq!(expected.len(), errors, "{rest}: {expected:?}");
        for asked in (0..declared).flat_map(|index| [(index, false), (index, true)]) {
            assert_eq!(messages_after(Some(asked)).0, expected, "{rest}: {asked:?} first");
        }
    }
}

/// Neither the order of the declarations nor what an edit left in the memos decides anything about a cycle's one error.
#[test]
fn a_cycle_through_a_type_reports_the_same_after_each_edit() {
    let cyclic = "scope main;\n\nconst N := LIST.count;\nconst LIST: u8[N] = .{ 1, 2 };\n";
    let turned = "scope main;\n\nconst LIST: u8[N] = .{ 1, 2 };\nconst N := LIST.count;\n";
    let sound = "scope main;\n\nconst N := 2;\nconst LIST: u8[N] = .{ 1, 2 };\n";
    let main = PathBuf::from("/project/main.nl");
    let platform = platform_with_std(Seed(0));
    platform.files.write(&main, cyclic.as_bytes()).expect("a write");
    let layout = Layout { std: PathBuf::from(STD_PATH), project: PathBuf::from("/project") };
    let mut loaded = load(&platform, &SimulatedExecutor::new(Seed(0)), layout, &main);
    let messages = |loaded: &Loaded| {
        let file = loaded.database.file(&main).expect("main.nl is loaded");
        let (diagnostics, _) = loaded.file_check(file);
        diagnostics.iter().map(|error| format!("{:?} {}", error.code, error.message)).collect::<Vec<String>>()
    };
    let first = messages(&loaded);
    assert_eq!(first.len(), 1, "{first:?}");
    for text in [sound, cyclic, turned, sound, turned, cyclic] {
        let edited = SourceText::read(text.as_bytes().to_vec());
        loaded.database.apply_edit(std::slice::from_ref(&main), vec![edited]);
        let expected = if text == sound { Vec::new() } else { first.clone() };
        assert_eq!(messages(&loaded), expected, "{text}");
    }
}

/// A field a literal names is no constant of the file, whatever its name.
#[test]
fn a_field_needs_no_constant_of_its_name() {
    for rest in [
        "const from: Line = .{ from = .{ x = 1 }, to = .{ x = 2 } };",
        "const from := Line.{ from = .{ x = 1 }, to = .{ x = 2 } };",
        "const LINE: Line = .{ from = .{ x = 1 }, to = .{ x = 2 } };\nconst from: Point = LINE.from;",
        "const LINE := Line.{ from = .{ x = 1 }, to = .{ x = 2 } };\nconst from := LINE.from;",
    ] {
        let (code, diagnostics) = rest_run(rest);
        assert_eq!((code, diagnostics.len()), (0, 0), "{rest}: {diagnostics:?}");
    }
}

/// What a value binds itself shadows a constant of the file, R-210, and needs none of its name.
#[test]
fn a_name_a_value_binds_is_one_error_and_no_cycle() {
    for rest in [
        "const n := {\n    let n := Point.{ x = 1 };\n    n\n};",
        "const A := {\n    const B := Point.{ x = 1 };\n    B\n};\nconst B := A;",
    ] {
        let (code, diagnostics) = rest_run(rest);
        let codes: Vec<String> = codes_and_lines(&diagnostics).into_iter().map(|(code, _)| code).collect();
        assert_eq!((code, codes), (1, vec![Code::NameTaken.to_string()]), "{rest}: {diagnostics:?}");
    }
}

/// The operation that fails may stand in another file than the constant, R-143, which reports it once all the same.
#[test]
fn a_constant_that_fails_in_another_file_is_one_error_there() {
    let platform = platform_with_std(Seed(0));
    let shapes = b"scope shapes;\n\npub const half := fn(x: u32) -> u32 {\n    return 8 / x;\n};\n";
    platform.files.write(Path::new("/project/shapes.nl"), shapes).expect("a write");
    let source = b"scope main;\n\nconst shapes := scope \"shapes\";\nconst NONE := shapes.half(0);\n";
    let (_, code, diagnostics) = check_run(&platform, source);
    assert_eq!((code, codes_and_lines(&diagnostics)), (1, vec![(Code::EvaluationFailed.to_string(), 4)]));
    assert_eq!(diagnostics[0]["spans"][0]["file"], "/project/shapes.nl", "{diagnostics:?}");
}

/// An operator over untyped operands gives a constant without a type an untyped value, R-261, which each use types.
#[test]
fn a_constant_of_untyped_operators_is_untyped() {
    let (code, diagnostics) = rest_run(
        "const KILO := 1024;\nconst MEGA := KILO * KILO;\nconst THIRD := 1.0 / 3.0;\nconst NEGATIVE := -(KILO + 1);\n\
         const BITS: u64 = MEGA / 8;\nconst HOURS: u64 = 24;\nconst SECONDS: u64 = HOURS * (60 * 60);\n\
         const IS_LARGE := MEGA > 1000;\nconst BYTES: u8[KILO * 2] = .{};\n\
         const DAY := struct { hours: u8[HOURS]; seconds: u8[SECONDS]; both: u8[SECONDS / HOURS - 1];\n    \
         untyped: u8[HOURS * (1 - 2 + 3)]; float: u8[HOURS / 2.0 + HOURS % 5.0]; };\n\
         const BIT: b1 = MEGA > 1000;\nconst CLEAR: b1 = false;\n\
         const f := fn() -> f32 {\n    let small: u16 = KILO;\n    let large: u64 = MEGA + HOURS;\n    \
         let least: s16 = NEGATIVE;\n    let double: f64 = THIRD * 3;\n    return THIRD;\n};\n",
    );
    assert_eq!((code, diagnostics.len()), (0, 0), "{diagnostics:?}");
    for (rest, code, line, what) in [
        ("const NONE := 1 / 0;", Code::LiteralInvalid, 19, "by zero"),
        ("const WIDE: u8 = 2 * 128;", Code::LiteralInvalid, 19, "`256` is out of the range of `u8`"),
        (
            "const N: u64 = 2;\nconst S := struct { a: u8[N - 3]; };",
            Code::LiteralInvalid,
            20,
            "`-1` is out of the range",
        ),
        ("const S := struct { a: u8[1 < 2]; };", Code::TypeMismatch, 19, "expected `u64`, found a boolean"),
        (
            "const N: u64 = 2;\nconst S := struct { a: u8[N * -1]; };",
            Code::LiteralInvalid,
            20,
            "`-1` is out of the range",
        ),
        (
            "const N: u64 = 2;\nconst S := struct { a: u8[N * 1.5]; };",
            Code::LiteralInvalid,
            20,
            "`1.5` is no value of `u64`",
        ),
        ("const N: u64 = 2;\nconst S := struct { a: u8[N / 0]; };", Code::LiteralInvalid, 20, "`/` by zero"),
        ("const A := B + 1;\nconst B := A * 2;", Code::NeedsItself, 19, "`A` needs `B`, `B` needs `A`"),
    ] {
        let (exit, diagnostics) = rest_run(rest);
        assert_eq!(
            (exit, codes_and_lines(&diagnostics)),
            (1, vec![(code.to_string(), line)]),
            "{rest}: {diagnostics:?}"
        );
        let message = diagnostics[0]["message"].as_str().unwrap_or_default();
        assert!(message.contains(what), "{rest}: {message}");
    }
}

/// A count over a constant in error, or over a name that finds nothing, gives that one error and no phase.
#[test]
fn a_count_over_a_constant_in_error_reports_the_constant_alone() {
    let count = "const S := struct { a: u8[N + 1]; };";
    for (constants, code, line) in [
        ("const N: u64 = -1;", Code::LiteralInvalid, 19),
        (
            "const minus := fn(x: u64) -> u64 {\n    return x - 1;\n};\nconst N: u64 = minus(0);",
            Code::EvaluationFailed,
            20,
        ),
        ("const same := fn(x: u64) -> u64 {\n    return x;\n};\nconst N: u64 = same(N);", Code::NeedsItself, 22),
        ("const M: u64 = 1;", Code::NameUnknown, 20),
    ] {
        let (exit, diagnostics) = rest_run(&format!("{constants}\n{count}"));
        let expected = (1, vec![(code.to_string(), line)]);
        assert_eq!((exit, codes_and_lines(&diagnostics)), expected, "{constants}: {diagnostics:?}");
    }
}

/// A prefix operator of a typed count is the type's own overload, and `b1` and `b8` convert in a body, R-115: neither
/// folds as an untyped value would.
#[test]
fn a_typed_constant_waits_for_the_operators_of_its_type() {
    let platform = platform_with_std(Seed(0));
    for (rest, phase) in [
        ("const N: u64 = 0;\nconst S := struct { a: u8[-N + 1]; };", "P3"),
        ("const N: u64 = 7;\nconst S := struct { a: u8[~N & 7]; };", "P3"),
        ("const SET := true;\nconst BIT: b1 = SET;", "P2"),
        ("const BIT: b1 = true;\nconst BYTE: b8 = BIT;", "P2"),
    ] {
        let (code, errors) = check_error_text(&platform, format!("{TYPES}{rest}\n").as_bytes());
        assert_eq!((code, errors), (2, format!("nya check: not supported yet: {phase}\n")), "{rest}");
    }
}

/// The constants of a scalar type stand in the prelude, whose file declares what no file declares the type of.
#[test]
fn a_scalar_type_has_the_constants_of_the_prelude() {
    let platform = platform_with_std(Seed(0));
    let core = Path::new(STD_PATH).join("core.nl");
    let mut text = platform.files.read(&core).expect("the prelude reads");
    text.extend_from_slice(
        b"\npub const u32.maximum: u32 = 4294967295;\npub const u8.maximum := 255;\nconst u32.own: u32 = 1;\n",
    );
    platform.files.write(&core, &text).expect("the prelude writes");
    let run = |rest: &str| {
        let (_, code, diagnostics) = check_run(&platform, format!("{TYPES}{rest}").as_bytes());
        (code, diagnostics)
    };
    for rest in [
        "const LARGEST := u32.maximum;",
        "const WIDE: u64 = u32.maximum;",
        "const COUNT := u8.maximum + 1;\nconst BYTES: u8[u8.maximum] = .{};",
        "const Table := struct { size: u32 = u32.maximum - 1; };",
        "const f := fn(x: u32) -> u32 {\n    return u32.maximum - x;\n};",
    ] {
        let (code, diagnostics) = run(rest);
        assert_eq!((code, diagnostics.len()), (0, 0), "{rest}: {diagnostics:?}");
    }
    for (rest, what) in [
        ("const HIDDEN := u32.own;", "`own` is not `pub`"),
        ("const ABSENT := u32.none;", "named `none`"),
        ("const NARROW: u8 = u32.maximum;", "expected `u8`, found `u32`"),
    ] {
        let (code, diagnostics) = run(rest);
        assert_eq!((code, diagnostics.len()), (1, 1), "{rest}: {diagnostics:?}");
        let message = diagnostics[0]["message"].as_str().unwrap_or_default();
        assert!(message.contains(what), "{rest}: {message}");
    }
}

/// A constant that names one of a narrower type widens it, R-031.
#[test]
fn a_named_constant_widens_into_a_declared_type() {
    let (code, diagnostics) = rest_run(
        "const SMALL: u32 = 3;\nconst WIDE: u64 = SMALL;\nconst HALF: f32 = 0.5;\nconst HALVES: f64 = HALF;\n\
         const X := ORIGIN.x;\nconst ORIGIN := Point.{ x = 1 };\nconst LONG: u64 = X;\n\
         const TABLE: u8[WIDE] = .{};\n",
    );
    assert_eq!((code, diagnostics.len()), (0, 0), "{diagnostics:?}");
}

/// A list where a slice is wanted is a constant without a name, R-280, wherever the list stands.
#[test]
fn a_list_for_a_slice_is_a_constant() {
    for rest in [
        "const WORDS: Slice(*u32) = .{ 1, 2 };\nconst COUNT := WORDS.count;",
        "const LONGEST: u32 = 7;\nconst f := fn() -> Slice(*u32) {\n    return .{ LONGEST, 2 + 3 };\n};",
        "const Flag := struct { aliases: Slice(*String) = .{ \"all\", \"every\" }; };\nconst FLAG := Flag.{};\n\
         const f := fn() -> Flag {\n    return .{};\n};",
        "const TREE: Slice(*Slice(*u32)) = .{ .{ 1 }, .{ 2, 3 }, .{} };",
        "const f := fn(start: *u32, count: u64) -> Slice(*u32) {\n    return .{ start, count };\n};",
        "const POINTS: Slice(*Point) = .{ .{ x = 1 }, point_make(2) };",
        "const f := fn(value: $T) -> Slice(*T) {\n    return .{ 1 };\n};",
    ] {
        let (code, diagnostics) = rest_run(rest);
        assert_eq!((code, diagnostics.len()), (0, 0), "{rest}: {diagnostics:?}");
    }
    for (body, line, message, help) in [
        ("let s: Slice(*u32) = .{ x, y };", 20, "holds a value of run time", "let values: u32[2]"),
        ("let s: Slice(*u32) = .{ x };", 20, "holds a value of run time", "`slice.of_one(&x)`"),
        ("let s: Slice(*mut u32) = .{ 1, 2 };", 20, "which nothing writes", "let mut values: u32[2]"),
        ("let s: Slice(*u32) = .{ 1, true };", 20, "expected `u32`, found", ""),
        ("let s: Slice(*Slice(*u32)) = .{ .{ x } };", 20, "holds a value of run time", "`slice.of_one(&x)`"),
    ] {
        let (code, diagnostics) = rest_run(&format!("const f := fn(x: u32, y: u32) {{\n    {body}\n}};"));
        assert_eq!((code, diagnostics.len()), (1, 1), "{body}: {diagnostics:?}");
        assert_eq!(codes_and_lines(&diagnostics)[0].1, line, "{body}");
        let text = diagnostics[0].to_string();
        assert!(text.contains(message) && text.contains(help), "{body}: {text}");
    }
}

/// A list's constant without a value is reported once, at the list, though no declaration names it.
#[test]
fn a_list_constant_without_a_value_is_reported() {
    let (code, diagnostics) = rest_run(
        "const fails := fn(x: u32) -> u32 {\n    return 1 / x;\n};\nconst f := fn() -> Slice(*u32) {\n    \
         return .{ 1, fails(0) };\n};",
    );
    assert_eq!((code, diagnostics.len()), (1, 1), "{diagnostics:?}");
}
