//! Conversions between types, R-044: what widens, what a scope declares, what a distinct type inherits, R-033, and the
//! floats, R-043, R-199.

use std::path::Path;

use harness::sim::{Platform, Seed};

use super::super::check::{
    PROJECT_DIRECTORY, assert_errors_at_marks, check_beside, check_error_text, check_run, check_text, codes_and_lines,
    expected, no_diagnostic, one_error_at, platform_with_std, primary_line, program_run,
};

#[test]
fn r044_integer_conversion_between_integer_types_checks() {
    let platform = platform_with_std(Seed(0));
    let widened = b"scope main;\n\nconst wide := fn(count: u32) -> u64 {\n    return u64.(count);\n};\n";
    let (_, code, diagnostics) = check_run(&platform, widened);
    assert_eq!((code, diagnostics.len()), (0, 0), "u64.(u32) widens: {diagnostics:?}");
    let narrowed = b"scope main;\n\nconst low := fn(count: u64) -> u8 {\n    return u8.(count);\n};\n";
    let (_, code, diagnostics) = check_run(&platform, narrowed);
    assert_eq!((code, diagnostics.len()), (1, 1), "u8.(u64) narrows, a std/convert call: {diagnostics:?}");
    assert_eq!(diagnostics[0]["spans"][0]["line"].as_u64(), Some(4), "the error is at the conversion");
    let text = b"scope main;\n\nconst count := fn(text: String) -> u64 {\n    return u64.(text);\n};\n";
    let (_, code, diagnostics) = check_run(&platform, text);
    assert_eq!((code, diagnostics.len()), (1, 1), "u64.(String) is one error: {diagnostics:?}");
    assert_eq!(diagnostics[0]["spans"][0]["line"].as_u64(), Some(4), "the error is at the conversion");
}

#[test]
fn r044_integer_conversion_across_sign_is_an_error() {
    let platform = platform_with_std(Seed(0));
    let cases: [(&[u8], &str); 2] = [
        (b"scope main;\n\nconst wide := fn(small: s8) -> u16 {\n    return u16.(small);\n};\n", "u16.(s8) widens bits"),
        (
            b"scope main;\n\nconst same := fn(count: u32) -> s32 {\n    return s32.(count);\n};\n",
            "s32.(u32) keeps bits",
        ),
    ];
    for (source, what) in cases {
        let (_, code, diagnostics) = check_run(&platform, source);
        assert_eq!((code, diagnostics.len()), (1, 1), "{what} but crosses sign, a std/convert call: {diagnostics:?}");
        assert_eq!(primary_line(&diagnostics[0]), Some(4), "{what}: the error is at the conversion");
    }
}

const DISTINCT_INHERIT_SOURCE: &str = r#"scope main;

const Tally := struct {
    count: u32;
};

const Tally.total := fn(tally: *Tally) -> u32 {
    return tally.count;
};

const Tally.keep := fn(tally: Tally, maybe: ?Tally) -> ?Tally {
    return maybe;
};

const Tally.first_of := fn(pair: Tally[2]) -> Tally {
    return pair[0];
};

const Tally.bump := fn(tally: *mut Tally) -> *mut Tally {
    return tally;
};

const Tally.label := fn(tally: Tally) -> u32 {
    return tally.count;
};

const Tally.merge := fn(left: Tally, right: Tally) -> Tally {
    return .{ count = left.count + right.count };
};

const Score := distinct Tally;

const Score.label := fn(score: Score) -> b8 {
    return true;
};

const Score.bonus := fn(score: Score) -> u32 {
    return 1;
};

const inherit := fn(score: Score, other: Score, tally: Tally, maybe: ?Tally, tallies: Tally[2], scores: Score[2]) {
    let total: u32 = score.total();
    let kept: ?Score = score.keep(maybe);
    let first: Score = Score.first_of(tallies);
    let label: b8 = score.label();
    let bonus: u32 = score.bonus();
    let merged: Score = score.merge(other);
    let merged_base := score.merge(tally); // error: the second parameter Tally became Score
    let merged_raw: Tally = score.merge(other); // error: the returned Tally became Score
    let kept_base: ?Tally = score.keep(maybe); // error: the returned ?Tally became ?Score
    let first_wrong := Score.first_of(scores); // error: Tally[2] stays Tally[2]
    let raw: Tally = score; // error: a Score is no Tally
    let mut held: Score = score;
    let bumped: *mut Score = held.bump();
    let bumped_base: *mut Tally = held.bump(); // error: the returned *mut Tally became *mut Score
};
"#;

const DISTINCT_OPERATOR_SOURCE: &str = r#"scope main;

const Meters := distinct u32;
const Seconds := distinct u32;

const (_ * _) := fn(factor: s8, length: u32) -> u32 {
    return length;
};

const Meters.doubled := fn(length: Meters) -> Meters {
    return length + length;
};

const measure := fn(length: Meters, other: Meters, time: Seconds, raw: u32, factor: s8) {
    let sum: Meters = length + other;
    let product: Meters = length * other;
    let twice: Meters = length * 2;
    let doubled: Meters = length.doubled();
    let top: Meters = Meters.maximum;
    let scaled: u32 = factor * raw;
    let mixed := length + time; // error: a Meters never adds to a Seconds
    let free := factor * length; // error: a free operator over the base is not inherited
    let back: u32 = length; // error: a Meters is no u32
    let sibling: Seconds = length; // error: a Meters is no Seconds
    let into: Meters = raw; // error: a u32 is no Meters
    let top_raw: u32 = Meters.maximum; // error: Meters.maximum is a Meters
};
"#;

const DISTINCT_PHANTOM_SOURCE: &str = r#"scope main;

const Euro := struct {};
const Dollar := struct {};
const Money := distinct(Currency: type) s64;

const spend := fn(euros: Money(Euro), dollars: Money(Dollar)) {
    let more: Money(Euro) = euros * 2;
    let total: Money(Euro) = Money(Euro).(250) + Money(Euro).(100);
    let summed: Money(Euro) = euros + total;
    let mixed := euros + dollars; // error: Money(Euro) and Money(Dollar) are two types
    let held: Money(Euro) = dollars; // error: a Money(Dollar) is no Money(Euro)
};
"#;

/// The clause that a `distinct` gives a foreign type a shape membership, R-222, has no observable before shape
/// membership is checked, through `requires` at P5, R-154, and shapes at P6, R-223; their gates check it.
#[test]
fn r033_distinct_type_inherits_attachments_with_itself_substituted() {
    let platform = platform_with_std(Seed(0));
    assert_errors_at_marks(&platform, DISTINCT_INHERIT_SOURCE);
    assert_errors_at_marks(&platform, DISTINCT_OPERATOR_SOURCE);
    assert_errors_at_marks(&platform, DISTINCT_PHANTOM_SOURCE);
}

const BESTIARY: &str = r"scope bestiary;

pub const Player := struct {
    health: u32;
    armor: u32;
};

pub const Enemy := distinct Player;

pub const enemy_from := fn(player: Player) -> Enemy {
    return Enemy.(player);
};
";

const DISTINCT_STRUCT_SOURCE: &str = r#"scope main;

const .{ Player, Enemy, enemy_from } := scope "bestiary";

const Boss := distinct Player;

const Duel := struct {
    first: *Player;
};

const Feud := distinct Duel;

const fight := fn(player: Player, pointer: *mut Enemy, base: *Player) {
    let mut enemy: Enemy = .{ health = 3, armor = 1 };
    let built := Enemy.{ health = 3, armor = 1 };
    let same: Enemy = built;
    let left: u32 = built.health - built.armor;
    enemy.health = 7;
    pointer.armor += 1;
    let from_base: Enemy = enemy_from(player);
    let back: Player = Player.(enemy);
    let boss: Boss = .{ health = left, armor = left };
    let mut feud: Feud = .{ first = base };
    feud.first = base;
    let health_wrong: b8 = built.health; // error: the field keeps the base's type, u32
    let missing := built.mana; // error: the base has no such field
    let player_wrong: Player = enemy; // error: an Enemy is no Player
    let enemy_wrong: Enemy = player; // error: a Player is no Enemy
    feud.first = pointer; // error: the field stays a *Player, and an *mut Enemy is none
};
"#;

const DISTINCT_FIELD_CLASH_SOURCE: &str = r#"scope main;

const Player := struct {
    health: u32;
};

const Enemy := distinct Player;

const Enemy.health := fn(enemy: *Enemy) -> u32 { // error: Enemy has the base's field health
    return 0;
};
"#;

#[test]
fn r033_distinct_of_a_struct_keeps_every_field() {
    let platform = platform_with_std(Seed(0));
    let bestiary = Path::new(PROJECT_DIRECTORY).join("bestiary.nl");
    platform.files.write(&bestiary, BESTIARY.as_bytes()).expect("the simulated file system writes");
    assert_errors_at_marks(&platform, DISTINCT_STRUCT_SOURCE);
    assert_errors_at_marks(&platform, DISTINCT_FIELD_CLASH_SOURCE);
}

const DISTINCT_DEFAULT_SOURCE: &str = r#"scope main;

const Player := struct {
    health: u32;
    armor: u32 = 5;
};

const Enemy := distinct Player;

const Crate := distinct struct {
    count: u32 = 1;
};

const spawn := fn() {
    let enemy := Enemy.{ health = 3 };
    let armor: u32 = enemy.armor;
    let crate: Crate = .{};
    let missing: Enemy = .{ armor = 1 }; // error: health has no default, as in Player
};
"#;

#[test]
fn r033_distinct_of_a_struct_keeps_every_default() {
    let platform = platform_with_std(Seed(0));
    assert_errors_at_marks(&platform, DISTINCT_DEFAULT_SOURCE);
}

const UNITS_PATH: &str = "/project/units.nl";

const UNITS_SOURCE: &str = r#"scope units;

pub const Meters := distinct u32;
pub const Feet := distinct u32;
pub const Points := pub distinct u32;
pub const Wrapped := distinct(T: type) T;
pub const Sum := pub distinct(T: type) T;

pub const Tally := struct {
    count: u32;
};

pub const Meters.(_) := fn(length: Feet) -> Meters {
    return Meters.(u32.(length) * 3 / 10);
};

pub const meters_from := fn(count: u32) -> Meters {
    return Meters.(count);
};

pub const wrapped_from := fn(count: u32) -> Wrapped(u32) {
    return Wrapped(u32).(count);
};
"#;

const UNITS_CONVERT_SOURCE: &str = r#"scope main;

const .{ Meters, Feet, Points, Wrapped, Sum, Tally, meters_from, wrapped_from } := scope "units";

const Yards := distinct u32;

const Tally.(_) := fn(length: Yards) -> Tally {
    return .{ count = u32.(length) };
};

const convert := fn(feet: Feet, yards: Yards, length: Meters, raw: u32) {
    let from_feet: Meters = Meters.(feet);
    let from_yards: Tally = Tally.(yards);
    let literal: Meters = Meters.(100);
    let placed: Meters = 5;
    let product: Meters = Meters.(250) * 2;
    let twice: Meters = length * 2;
    let base: u32 = u32.(length);
    let points: Points = Points.(raw);
    let made: Meters = meters_from(raw);
    let guarded: Meters = Meters.(raw); // error: a run time u32 converts into Meters only in units
    let wrapped: Wrapped(u32) = wrapped_from(raw);
    let wrapped_guarded := Wrapped(u32).(raw); // error: only units, which declares Wrapped, converts into Wrapped(u32)
    let summed: Sum(u32) = Sum(u32).(raw);
};
"#;

const UNITS_THIRD_PARTY_SOURCE: &str = r#"scope main;

const .{ Feet, Tally } := scope "units";

const Tally.(_) := fn(length: Feet) -> Tally { // error: main declares neither Tally nor Feet
    return .{ count = 0 };
};
"#;

/// The simulated platform of `platform_with_std` holding `units.nl` beside `main.nl`.
fn platform_with_units(seed: Seed) -> Platform {
    let platform = platform_with_std(seed);
    platform.files.write(Path::new(UNITS_PATH), UNITS_SOURCE.as_bytes()).expect("the simulated file system writes");
    platform
}

#[test]
fn r044_distinct_converts_from_run_time_values_only_in_its_module_unless_pub() {
    let platform = platform_with_units(Seed(0));
    assert_errors_at_marks(&platform, UNITS_CONVERT_SOURCE);
}

#[test]
fn r044_conversion_operator_only_from_the_target_or_source_scope() {
    let platform = platform_with_units(Seed(0));
    assert_errors_at_marks(&platform, UNITS_THIRD_PARTY_SOURCE);
}

const CONVERSION_SOURCE: &str = r#"scope main;

const Tally := struct {
    count: u32;
};

const Meters := distinct u32;

const convert := fn(length: Meters, count: u32) {
    let inside: Meters = Meters.(count);
    let base: u32 = u32.(length);
    let signed_wide: s64 = s64.(count);
    let typed := u8.(200);
    let typed_back: u8 = typed;
    let wide: u64 = length; // error: a distinct type stays out of widening
    let built := Tally.(.{ count = 1 }); // error: a .{ ... } is never converted
    let signed := s32.(count); // error: u32 to s32 is a std/convert call
    let overflow := u8.(300); // error: u8 cannot hold 300
    let shaped := Tally.(5); // error: a Tally takes no integer literal
};
"#;

#[test]
fn r044_conversions_are_explicit_and_only_widening_or_declared() {
    let platform = platform_with_std(Seed(0));
    assert_errors_at_marks(&platform, CONVERSION_SOURCE);
}

const FLOAT_CONVERSION_SOURCE: &str = r#"scope main;

const convert := fn(count: u32, ratio: f64, single: f32, small: u8) {
    let precise: f64 = f64.(single);
    let counted: f64 = f64.(count);
    let small_single: f32 = f32.(small);
    let literal: f32 = f32.(1.5);
    let narrow := f32.(ratio); // error: f64 to f32 is a std/convert call
    let rounded := f32.(count); // error: u32 to f32 may round, a std/convert call
};
"#;

#[test]
fn r044_float_conversions_are_only_those_that_keep_every_value() {
    let platform = platform_with_std(Seed(0));
    assert_errors_at_marks(&platform, FLOAT_CONVERSION_SOURCE);
}

const FLOATS_VALID: &str = "scope main;

const scaled := fn(count: u16, offset: s16, small: u32, signed: s32, ratio: f32, precise: f64) -> f64 {
    let product := count * ratio;
    let shifted := offset + ratio;
    let wide: f64 = product - shifted;
    let counted: f64 = small;
    let signed_wide: f64 = signed;
    return wide * precise + counted - signed_wide;
};
";

const FLOATS_INVALID: &[(&str, &str)] = &[
    (
        "scope main;\n\nconst mixed := fn(small: u32, ratio: f32) -> f32 {\n    return small * ratio;\n};\n",
        "return small * ratio;",
    ),
    (
        "scope main;\n\nconst narrowed := fn(precise: f64) -> f32 {\n    let narrow: f32 = precise;\n    return narrow;\n};\n",
        "let narrow: f32 = precise;",
    ),
    (
        "scope main;\n\nconst rounded := fn(count: u64) -> f64 {\n    let big: f64 = count;\n    return big;\n};\n",
        "let big: f64 = count;",
    ),
    (
        "scope main;\n\nconst rounded := fn(count: s32) -> f32 {\n    let big: f32 = count;\n    return big;\n};\n",
        "let big: f32 = count;",
    ),
    (
        "scope main;\n\nconst tested := fn(ratio: f32) -> b8 {\n    let flag: b8 = ratio;\n    return flag;\n};\n",
        "let flag: b8 = ratio;",
    ),
];

#[test]
fn r043_floats_widen_only_where_every_value_converts() {
    let platform = platform_with_std(Seed(0));
    no_diagnostic(&platform, FLOATS_VALID, "8 and 16 bit integers widen to f32, up to 32 bit to f64, f32 to f64");
    for (source, marker) in FLOATS_INVALID {
        one_error_at(&platform, source, marker);
    }
}

const HALVES_VALID: &str = "scope main;

const convert := scope \"std/convert\";

const halves := fn(value: f32) -> f32 {
    let half: f16 = convert.round_nearest(f16, value);
    let back: f32 = convert.exact(f32, half);
    return back;
};

const repacked := fn(packed: f16x4) -> f16x4 {
    let copy: f16x4 = packed;
    return copy;
};
";

const HALVES_INVALID: &[(&str, &str)] = &[
    ("scope main;\n\nconst summed := fn(half: f16) -> f16 {\n    return half + half;\n};\n", "return half + half;"),
    ("scope main;\n\nconst negated := fn(half: f16) -> f16 {\n    return -half;\n};\n", "return -half;"),
    (
        "scope main;\n\nconst multiplied := fn(packed: f16x4) -> f16x4 {\n    return packed * packed;\n};\n",
        "return packed * packed;",
    ),
    (
        "scope main;\n\nconst compared := fn(packed: f16x4) -> b8 {\n    return packed == packed;\n};\n",
        "return packed == packed;",
    ),
];

#[test]
fn r199_f16_is_storage_converted_through_std_convert() {
    let platform = platform_with_std(Seed(0));
    no_diagnostic(&platform, HALVES_VALID, "f16 and f16x4 store, and f16 converts to and from f32 through std/convert");
    for (source, marker) in HALVES_INVALID {
        one_error_at(&platform, source, marker);
    }
}

#[test]
fn a_conversion_is_found_from_the_scope_of_either_type() {
    let doc = "scope doc;\n\npub const Meters := struct { count: u32; };\n\n\
        pub const u32.(_) := fn(length: Meters) -> u32 {\n    return length.count;\n};\n";
    let main = "scope main;\n\nconst doc := scope \"doc\";\n\nconst count := fn(length: doc.Meters) -> u32 {\n    \
        return u32.(length);\n};\n\nconst wrong := fn(length: doc.Meters) -> u8 {\n    return u8.(length);\n};\n";
    assert_eq!(check_beside(doc, main), expected(&[("N0011", 10)]), "Meters' scope declares the one into u32");
    let lost = doc.replacen(
        "return length.count;\n};",
        "return length.count;\n};\n\npub const u8.(_) := fn(length: Meters -> u8 {\n    return 1;\n};",
        1,
    );
    let found = check_beside(&lost, main);
    assert!(found.iter().all(|(code, _)| code == "N0003"), "a conversion a syntax error lost is silent: {found:?}");
}

/// A distinct integer, `c_uint` among them, shifts, counts, indexes and bounds a range as its base does, R-033, R-044:
/// what it shifts keeps its type, and what it counts has the type of the value.
#[test]
fn a_distinct_integer_shifts_counts_indexes_and_bounds_a_range() {
    let source = r#"scope main;
const io := scope "std/io";
const K := distinct u32;
const B := distinct u8;
const S := distinct s32;
const W := distinct u64;
const main := fn() {
    let k: K = 1;
    let b: B = 255;
    let p := &k;
    let s: S = 2;
    let xs: u32[4] = .{ 5, 6, 7, 8 };
    let mut ys: u32[4] = .{ 5, 6, 7, 8 };
    ys[k] = 9;
    let c: c_uint = 2;
    let shifted: K = k << 3;
    let counted: u32 = u32.(3) << k;
    let both: K = shifted >> k;
    let wide: u64 = u64.(1) << c;
    let pointed: K = p << p;
    let untyped: u32 = 1 << k;
    let byte: B = b << k;
    let mut compound: K = 1;
    compound <<= 2;
    compound <<= c;
    let mut sum: u32 = 0;
    for i in 0 .. c { sum += u32.(i); }
    for i in k ..= 3 { sum += u32.(i); }
    for x in xs[k .. 3] { sum += x; }
    for x in xs[..c] { sum += x; }
    for x in xs[c..] { sum += x; }
    for i in s .. 4 { if i < s { io.println("WRONG"); } }
    if xs[k] == 6 and ys[1] == 9 and xs[c] == 7 and xs[s] == 7 and xs[k + 1] == 7 { io.println("indexed"); }
    if shifted == 8 and counted == 6 and both == 4 and wide == 4 and pointed == 2 and untyped == 2 { io.println("shifted"); }
    if byte == 254 and compound == 16 { io.println("kept"); }
    if sum == 1 + 6 + 13 + 11 + 15 { io.println("ranged"); }
    if k.offset() == 1 { io.println("offset"); }
    let w: W = 3;
    let size: c_ulong = 2;
    let mut total: u64 = w.offset();
    for i in 0 .. w { total += u64.(i); }
    for i in 0 ..= size { total += u64.(i); }
    for x in xs[size .. 3] { total += x; }
    if total == 3 + 3 + 3 + 7 and xs[w] == 8 { io.println("wide"); }
};
"#;
    let run = program_run("distinct_integers", source);
    let expected = "indexed\nshifted\nkept\nranged\noffset\nwide\n";
    assert_eq!((run.code, run.stdout.as_str()), (0, expected), "{}", run.stderr);
    for (body, code, part) in [
        ("let a := signed >> raw;", "N0015", "no operator `>>` takes `S` and `u32`"),
        ("let a := raw >> signed;", "N0015", "no operator `>>` takes `u32` and `S`; a count is of any unsigned type"),
        ("let a: K = raw << count;", "N0009", "expected `K`, found `u32`"),
        ("let a: u32 = count << 1;", "N0009", "expected `u32`, found `K`"),
        ("let a := 0 .. count; let b: Range(u32) = a;", "N0009", "expected `Range(u32)`, found `Range(K)`"),
        ("for i in 0 .. count { let a: u32 = i; }", "N0009", "expected `u32`, found `K`"),
        ("for i in raw .. count { }", "N0009", "expected `u32`, found `K`: `start` says what `T` is"),
    ] {
        let source = format!(
            "scope main;\n\nconst K := distinct u32;\nconst S := distinct s32;\n\
             const f := fn(count: K, signed: S, raw: u32) {{ {body} }};\n"
        );
        let (_, found) = check_text(&source);
        assert_eq!(codes_and_lines(&found), [(code.to_owned(), 5)], "{body}: {found:?}");
        let message = found[0]["message"].as_str().unwrap_or_default();
        assert!(message.starts_with(part), "{body}: {message}");
    }
}

/// A distinct type meets a shape by what it inherits, R-033, R-223, and not by what its own attachment stands before.
#[test]
fn a_distinct_type_meets_a_shape_by_what_it_inherits() {
    const SHAPED: &str = "scope main;\n\nconst K := distinct u32;\nconst F := distinct f32;\nconst O := distinct u32;\n\
                          const O.(_ + _) := fn(a: O, b: O) -> b8 { return true; };\n\
                          const O.offset := fn(a: O) -> b8 { return true; };\n\
                          const add := fn(a: $T, b: T) -> T requires T: Addable { return a + b; };\n\
                          const at := fn(a: $T) -> u64 requires T: Integer { return a.offset(); };\n\
                          const over := fn(a: $T, b: T) -> T requires T: Unsigned { return a / b; };\n";
    for (parameter, used, missing) in [
        ("K", "let a: K = add(x, x); let b: u64 = at(x); let c: K = over(x, x);", None),
        ("F", "let a: F = add(x, x);", None),
        ("F", "let a := at(x);", Some("offset")),
        ("F", "let a := over(x, x);", Some("(_%_)")),
        ("O", "let a := add(x, x);", Some("(_+_)")),
        ("O", "let a := at(x);", Some("offset")),
    ] {
        let source = format!("{SHAPED}const f := fn(x: {parameter}) {{ {used} }};\n");
        let (_, found) = check_text(&source);
        assert_eq!(found.len(), usize::from(missing.is_some()), "{parameter}, {used}: {found:?}");
        if let Some(missing) = missing {
            let message = found[0]["message"].as_str().unwrap_or_default();
            assert!(message.ends_with(&format!("missing `{missing}`")), "{parameter}, {used}: {message}");
        }
    }
}

/// A distinct number has the functions attached to its base with itself in the place of it, R-033, and its own before
/// those: as a method, through the name of its type, and through a `$T` whose shape asks for them, R-223.
#[test]
fn a_distinct_number_inherits_the_functions_of_its_base() {
    const ATTACHED: &str = "const u32.twice := fn(v: u32) -> u32 { return v * 2; };\n\
                            const u32.more := fn(v: u32, by: u32) -> u32 { return v + by; };\n\
                            const u32.read := fn(v: *u32) -> u64 { return v.offset(); };\n\
                            const u32.listed := fn(v: u32, list: Slice(*u32)) -> u64 { return list.count; };\n\
                            const u32.maybe := fn(v: u32) -> ?u32 { return v; };\n\
                            const u32.seven := fn() -> u32 { return 7; };\n\
                            const Made := struct {}; const Made.twice: fn(v: Self) -> Self; \
                            const Made.seven: fn() -> Self;\n\
                            const made := fn(v: $T) -> T requires T: Made { return T.twice(v) + T.seven(); };\n\
                            const K := distinct u32;\nconst L := distinct u32;\n\
                            const L.more := fn(v: L) -> b8 { return true; };\n";
    let source = format!(
        "scope main;\nconst io := scope \"std/io\";\n{ATTACHED}const main := fn() {{\n    let k: K = 4;\n    let l: L = 1;\n    \
         let twice: K = k.twice();\n    let named: K = K.more(K.twice(k), K.seven());\n    let shaped: K = made(k);\n    let more: K = k.more(twice);\n    let list: u32[2] = .{{ 1, 2 }};\n    \
         if more == 12 and named == 15 and shaped == 15 and k.read() == 4 and k.listed(list[..]) == 2 and l.more() {{ io.println(\"inherited\"); }}\n}};\n"
    );
    let run = program_run("distinct_functions", &source);
    assert_eq!((run.code, run.stdout.as_str()), (0, "inherited\n"), "{}", run.stderr);
    for (body, code, part) in [
        ("let x: u32 = k.twice();", "N0009", "expected `u32`, found `K`"),
        ("let x := k.more(raw);", "N0009", "expected `K`, found `u32`"),
        ("let x := l.more(l);", "N0012", "this function takes 0 arguments, given 1"),
        ("let x: u32 = K.twice(k);", "N0009", "expected `u32`, found `K`"),
        ("let x := K.twice(raw);", "N0009", "expected `K`, found `u32`"),
        ("let x := L.more(l, l);", "N0012", "this function takes 1 arguments, given 2"),
        ("let x := K.nothing();", "N0008", "nothing named `nothing` is attached to `K`"),
        ("let x := k.nothing();", "N0008", "nothing named `nothing` is attached to `K`"),
    ] {
        let source = format!("scope main;\n{ATTACHED}const f := fn(k: K, l: L, raw: u32) {{ {body} }};\n");
        let (_, found) = check_text(&source);
        assert_eq!(codes_and_lines(&found), [(code.to_owned(), 13)], "{body}: {found:?}");
        let message = found[0]["message"].as_str().unwrap_or_default();
        assert!(message.starts_with(part), "{body}: {message}");
    }
    let source = format!("scope main;\n{ATTACHED}const f := fn(k: K) {{ let x := k.maybe(); }};\n");
    let (code, error) = check_error_text(&platform_with_std(Seed(0)), source.as_bytes());
    assert_eq!(code, 2, "{error}");
    assert!(error.contains("not supported yet: P2"), "{error}");
}
