//! The members `std` induces over a type's parts, R-237: equality, hashes, formats, defaults and `plain`, R-226, R-030.

use super::super::check::{SHAPE_PROBES, SHAPE_VERDICT, shape_check, shape_line, shape_run, shape_run_arguments};

/// `shape_run` built in the build mode `mode`, `nya run <mode>`.
fn shape_run_mode(name: &str, mode: &str, source: &str) -> (u8, String) {
    shape_run_arguments(name, &[], &[mode], source)
}

#[test]
fn r237_equatable_and_hashable_induced_over_products_sums_and_enums() {
    let program = [
        r#"scope main;

const io := scope "std/io";
const hash := scope "std/hash";

const Cell := struct {
    row: u8;
    column: u32;
    open: b8;
};

const Suit := enum u8 {
    hearts;
    spades;
};

const Move := union {
    stay;
    step: Cell;
    jump: u32;
};
"#,
        SHAPE_VERDICT,
        r"
const main := fn() {
    let first: Cell = .{ row = 1, column = 2, open = true };
    let twin: Cell = .{ row = 1, column = 2, open = true };
    let other: Cell = .{ row = 1, column = 3, open = true };
    io.println(verdict(first == twin));
    io.println(verdict(first == other));
    io.println(verdict(hash.of(first) == hash.of(twin)));
    let pair: (u8, Suit) = (1, .hearts);
    let pair_twin: (u8, Suit) = (1, .hearts);
    let pair_other: (u8, Suit) = (1, .spades);
    io.println(verdict(pair == pair_twin));
    io.println(verdict(pair == pair_other));
    io.println(verdict(hash.of(pair) == hash.of(pair_twin)));
    let digits: u8[3] = .{ 1, 2, 3 };
    let digits_twin: u8[3] = .{ 1, 2, 3 };
    let digits_other: u8[3] = .{ 1, 2, 4 };
    io.println(verdict(digits == digits_twin));
    io.println(verdict(digits == digits_other));
    io.println(verdict(hash.of(digits) == hash.of(digits_twin)));
    let stepped: Move = .step(first);
    let stepped_twin: Move = .step(twin);
    let stepped_other: Move = .step(other);
    let jumped: Move = .jump(2);
    let stayed: Move = .stay;
    io.println(verdict(stepped == stepped_twin));
    io.println(verdict(stepped == stepped_other));
    io.println(verdict(stepped == jumped));
    io.println(verdict(stayed == Move.stay));
    io.println(verdict(hash.of(stepped) == hash.of(stepped_twin)));
    io.println(verdict(Suit.spades == Suit.spades));
    io.println(verdict(Suit.spades == Suit.hearts));
};
",
    ]
    .concat();
    let expected = [
        "equal", "apart", "equal", // a struct, part by part
        "equal", "apart", "equal", // a tuple with an enum part
        "equal", "apart", "equal", // an array
        "equal", "apart", "apart", "equal", "equal", // a union: the same variant with equal payloads
        "equal", "apart", // an enum, by value
    ];
    let expected: String = expected.iter().map(|line| format!("{line}\n")).collect();
    assert_eq!(
        shape_run("r237_induced", &program),
        (0, expected),
        "`==` and `hash` are induced over a struct, a tuple, an array, a union and an enum"
    );
}

/// A program's own shape with an attached `induced` summing its parts' weights, over the leaf `u64`.
const WEIGHED_SHAPE: &str = r#"scope main;

const io := scope "std/io";
const meta := scope "std/meta";

const Weighed := struct {};
const Weighed.weight: fn(value: *Self) -> u64;
const Weighed.induced := fn(value: *$T) -> u64 {
    let mut total: u64 = 0;
    unroll for field in meta.fields(T) {
        let part := meta.field_get(*value, field);
        total += part.weight();
    }
    return total;
};
const u64.weight := fn(value: *u64) -> u64 {
    return *value;
};

const total_weight := fn(value: *$T) -> u64
requires T: Weighed
{
    return value.weight();
};

const Crate := struct {
    count: u64;
    extra: u64;
};

const Shelf := struct {
    crate: Crate;
    spare: u64;
};

const Sealed := struct {
    count: u64;
    extra: u64;
};
const Sealed.weight := fn(value: *Sealed) -> u64 {
    return 100;
};

const Labelled := struct {
    count: u64;
    label: String;
};
"#;

#[test]
fn r237_program_shape_induced_over_parts() {
    let program = [
        WEIGHED_SHAPE,
        r#"
const main := fn() {
    let crate: Crate = .{ count = 3, extra = 4 };
    let shelf: Shelf = .{ crate = crate, spare = 5 };
    let pair: (u64, Crate) = (1, crate);
    let sealed: Sealed = .{ count = 3, extra = 4 };
    io.println(f"{total_weight(&crate)}");
    io.println(f"{total_weight(&shelf)}");
    io.println(f"{total_weight(&pair)}");
    io.println(f"{total_weight(&sealed)}");
    io.println(f"{crate.weight()}");
};
"#,
    ]
    .concat();
    assert_eq!(
        shape_run("r237_program_shape", &program),
        (0, "7\n12\n8\n100\n7\n".to_owned()),
        "`Weighed.induced` supplies `weight` to a struct, a struct of an induced struct and a tuple whose parts are all \
         members, and `Sealed`, whose scope attaches its own, keeps it"
    );
    let non_member = [
        WEIGHED_SHAPE,
        r#"
const main := fn() {
    let crate: Crate = .{ count = 3, extra = 4 };
    let labelled: Labelled = .{ count = 3, label = "box" };
    let counted := total_weight(&crate);
    let unweighed := total_weight(&labelled);
};
"#,
    ]
    .concat();
    let (code, lines, diagnostics) = shape_check(&non_member);
    assert_eq!(
        (code, lines),
        (1, vec![shape_line(&non_member, "total_weight(&labelled)")]),
        "a struct with a `String` part, which meets no `Weighed`, is not induced one: {diagnostics:?}"
    );
}

#[test]
fn r237_induced_shapes_leave_float_pointer_and_marked_types() {
    let program = [
        "scope main;\n\nconst hash := scope \"std/hash\";\n",
        SHAPE_PROBES,
        r"
const Flagged := struct {
    count: u32;
    flag: b8;
};

const Measured := struct {
    count: u32;
    length: f32;
};

const Linked := struct {
    count: u32;
    next: *Linked;
};

@not(Equatable)
const Opaque := struct {
    count: u32;
};

const Keyed := struct {
    count: u32;
    ignored: u32;
};
const Keyed.(_ == _) := fn(left: *Keyed, right: *Keyed) -> b8 {
    return left.count == right.count;
};
const Keyed.hash := fn(value: *Keyed, hasher: *mut hash.Hasher) {
    value.count.hash(hasher);
};

@not(Hashable)
const Unkeyed := struct {
    count: u32;
    ignored: u32;
};
const Unkeyed.(_ == _) := fn(left: *Unkeyed, right: *Unkeyed) -> b8 {
    return left.count == right.count;
};

const Loose := struct {
    count: u32;
    ignored: u32;
};
const Loose.(_ == _) := fn(left: *Loose, right: *Loose) -> b8 {
    return left.count == right.count;
};

const Ranked := struct {
    count: u32;
};
const Ranked.compare := Ordered.lexicographic(Ranked);

const measured_same := fn(left: Measured, right: Measured) -> b8 {
    return left == right;
};

const main := fn() {
    let flagged_equatable := equatable_probe(Flagged);
    let flagged_hashable := hashable_probe(Flagged);
    let flagged_ordered := ordered_probe(Flagged);
    let measured_equatable := equatable_probe(Measured);
    let measured_hashable := hashable_probe(Measured);
    let linked_equatable := equatable_probe(Linked);
    let linked_hashable := hashable_probe(Linked);
    let opaque_equatable := equatable_probe(Opaque);
    let keyed_equatable := equatable_probe(Keyed);
    let keyed_hashable := hashable_probe(Keyed);
    let unkeyed_equatable := equatable_probe(Unkeyed);
    let unkeyed_hashable := hashable_probe(Unkeyed);
    let loose_equatable := equatable_probe(Loose);
    let loose_hashable := hashable_probe(Loose);
    let ranked_ordered := ordered_probe(Ranked);
};
",
    ]
    .concat();
    let expected = vec![
        shape_line(&program, "const Loose.(_ == _)"),
        shape_line(&program, "return left == right;"),
        shape_line(&program, "ordered_probe(Flagged)"),
        shape_line(&program, "equatable_probe(Measured)"),
        shape_line(&program, "hashable_probe(Measured)"),
        shape_line(&program, "equatable_probe(Linked)"),
        shape_line(&program, "hashable_probe(Linked)"),
        shape_line(&program, "equatable_probe(Opaque)"),
        shape_line(&program, "hashable_probe(Unkeyed)"),
        shape_line(&program, "hashable_probe(Loose)"),
    ];
    let (code, lines, diagnostics) = shape_check(&program);
    assert_eq!(
        (code, lines),
        (1, expected),
        "`Ordered` is never induced; a float or pointer part and `@not` leave the induced shapes; an own `==` with \
         its own `hash` stays hashable, and one with neither a `hash` nor `@not(Hashable)` errs at the `==` and is \
         not hashable: {diagnostics:?}"
    );
}

#[test]
fn r237_induced_hash_walks_parts_never_padding_or_packed_bits() {
    let program = [
        r#"scope main;

const arena := scope "std/arena";
const error := scope "std/error";
const io := scope "std/io";
const hash := scope "std/hash";
const meta := scope "std/meta";

const Switches := struct {
    first: b1;
    second: b1;
    third: b1;
};

const Padded := struct {
    small: u8;
    large: u64;
};

const SWITCHES_HASH := hash.of(Switches.{ first = true, second = false, third = true });
const PADDED_HASH := hash.of(Padded.{ small = 1, large = 2 });
"#,
        SHAPE_VERDICT,
        r"
const main := fn() -> Result(void, error.Error) {
    let mut switches: Switches = .{ first = false, second = true, third = false };
    switches.first = true;
    switches.second = false;
    switches.third = true;
    io.println(verdict(hash.of(switches) == SWITCHES_HASH));
    let mut padded: Padded = meta.zero(Padded);
    padded.small = 1;
    padded.large = 2;
    io.println(verdict(hash.of(padded) == PADDED_HASH));
    let built: Padded = .{ small = 1, large = 2 };
    io.println(verdict(hash.of(built) == hash.of(padded)));
    let narrow: Switches = .{ first = true, second = false, third = false };
    io.println(verdict(hash.of(narrow) == SWITCHES_HASH));
    let mut memory := arena.Arena.create(.{ capacity_bytes = 4096 })!;
    defer memory.destroy();
    let dirty_padded := memory.push_uninitialized(Padded, 1)!;
    dirty_padded[0].small = 1;
    dirty_padded[0].large = 2;
    io.println(verdict(hash.of(dirty_padded[0]) == hash.of(padded)));
    let dirty_switches := memory.push_uninitialized(Switches, 1)!;
    dirty_switches[0].first = true;
    dirty_switches[0].second = false;
    dirty_switches[0].third = true;
    io.println(verdict(hash.of(dirty_switches[0]) == hash.of(switches)));
};
",
    ]
    .concat();
    // In a `debug` build an uninitialized push holds `0xaa` in every byte until written, R-328: after the fields are
    // set, `dirty_padded`'s seven padding bytes stay `0xaa` and so do the five unused bits of `dirty_switches`' `u8`
    // word, bits 3, 5 and 7 set, R-330, where `meta.zero`, a literal and a constant leave both zero. A hash over the
    // bytes prints `apart` on the last two lines; one walking the parts prints `equal`.
    assert_eq!(
        shape_run_mode("r237_hash_parts", "debug", &program),
        (0, "equal\nequal\nequal\napart\nequal\nequal\n".to_owned()),
        "equal values hash equal however their padding and packed words were filled, and each `b1` reaches the hash"
    );
}

#[test]
fn r237_formattable_and_defaultable_induced_print_the_debug_form_and_the_declared_default() {
    let program = r#"scope main;

const io := scope "std/io";
const meta := scope "std/meta";

const Cell := struct {
    row: u8;
    open: b8;
};

const Settings := struct {
    volume: u8 = 3;
    muted: b8 = false;
};

const shown := fn(value: $T) -> String
requires T: Formattable
{
    return f"{value}";
};

const filled := fn(T: type) -> T
requires T: Defaultable
{
    return meta.default(T);
};

const main := fn() {
    let cell: Cell = .{ row = 1, open = true };
    io.println(shown(cell));
    let settings := filled(Settings);
    io.println(f"{settings.volume} {settings.muted}");
    let absent := filled(?u32);
    io.println(f"{absent is .none}");
};
"#;
    assert_eq!(
        shape_run("r237_formattable_defaultable", program),
        (0, "Cell.{ row = 1, open = true }\n3 false\ntrue\n".to_owned()),
        "induced `Formattable` prints the debug form, induced `Defaultable` gives the field defaults and `.none`"
    );
}

#[test]
fn r237_plain_propagating_and_defaultable_induced_over_parts() {
    let program = r#"scope main;

const error := scope "std/error";

const plain_probe := fn(T: type) -> u32
requires T: Plain
{
    return 0;
};

const propagating_probe := fn(E: type) -> u32
requires E: error.Propagating
{
    return 0;
};

const defaultable_probe := fn(T: type) -> u32
requires T: Defaultable
{
    return 0;
};

@c_layout
const Version := struct {
    major: u16;
    minor: u16;
};

@c_layout
const Gapped := struct {
    small: u8;
    large: u32;
};

const Flags := struct {
    count: u32;
    flag: b8;
};

const Linked := struct {
    count: u32;
    next: *Linked;
};

const Fault := union {
    broken;
    code: u32;
};

const Settings := struct {
    volume: u8 = 3;
    muted: b8 = false;
};

const Partial := struct {
    volume: u8 = 3;
    level: u8;
};

const main := fn() {
    let words_plain := plain_probe(u32[4]);
    let version_plain := plain_probe(Version);
    let gapped_plain := plain_probe(Gapped);
    let flags_plain := plain_probe(Flags);
    let linked_plain := plain_probe(Linked);
    let char_plain := plain_probe(char);
    let anonymous_propagating := propagating_probe(union { broken; missing; });
    let fault_propagating := propagating_probe(Fault);
    let error_propagating := propagating_probe(error.Error);
    let noreturn_propagating := propagating_probe(noreturn);
    let count_propagating := propagating_probe(u32);
    let flags_propagating := propagating_probe(Flags);
    let settings_defaultable := defaultable_probe(Settings);
    let settings_array_defaultable := defaultable_probe(Settings[2]);
    let settings_tuple_defaultable := defaultable_probe((Settings, ?u32));
    let optional_defaultable := defaultable_probe(?u32);
    let partial_defaultable := defaultable_probe(Partial);
};
"#;
    let expected = vec![
        shape_line(program, "plain_probe(Gapped)"),
        shape_line(program, "plain_probe(Flags)"),
        shape_line(program, "plain_probe(Linked)"),
        shape_line(program, "plain_probe(char)"),
        shape_line(program, "propagating_probe(u32)"),
        shape_line(program, "propagating_probe(Flags)"),
        shape_line(program, "defaultable_probe(Partial)"),
    ];
    let (code, lines, diagnostics) = shape_check(program);
    assert_eq!(
        (code, lines),
        (1, expected),
        "`Plain` leaves padding, a `b8`, a pointer and `char`; `Propagating` holds for every error union, `error.Error` \
         and `noreturn`; `Defaultable` needs a default for every field: {diagnostics:?}"
    );
}

#[test]
fn r226_hash_of_is_stable_and_custom_identity_hashes_consistently() {
    let program = [
        r#"scope main;

const io := scope "std/io";
const hash := scope "std/hash";

const Cell := struct {
    row: u8;
    column: u32;
    open: b8;
};

const Badge := struct {
    number: u32;
    issued: u32;
};
const Badge.(_ == _) := fn(left: *Badge, right: *Badge) -> b8 {
    return left.number == right.number;
};
const Badge.hash := fn(value: *Badge, hasher: *mut hash.Hasher) {
    value.number.hash(hasher);
};

const ORIGIN_HASH := hash.of(Cell.{ row = 0, column = 0, open = false });
"#,
        SHAPE_VERDICT,
        r#"
const main := fn() {
    let origin: Cell = .{ row = 0, column = 0, open = false };
    io.println(verdict(hash.of(origin) == ORIGIN_HASH));
    let first: Badge = .{ number = 7, issued = 1 };
    let renewed: Badge = .{ number = 7, issued = 2 };
    io.println(verdict(first == renewed));
    io.println(verdict(hash.of(first) == hash.of(renewed)));
    io.println(f"{hash.of(origin)}");
};
"#,
    ]
    .concat();
    let (code, first) = shape_run("r226_stable", &program);
    assert_eq!(code, 0, "the program runs: {first:?}");
    let lines: Vec<&str> = first.lines().collect();
    assert_eq!(lines.len(), 4, "four lines: {first:?}");
    assert_eq!(
        lines[..3],
        ["equal", "equal", "equal"],
        "`hash.of` at compile time equals it at run time, and a custom identity hashes with its `==`"
    );
    assert!(
        !lines[3].is_empty() && lines[3].bytes().all(|byte| byte.is_ascii_digit()),
        "the hash prints as a number: {:?}",
        lines[3]
    );
    let (code, second) = shape_run("r226_stable", &program);
    assert_eq!((code, second), (0, first), "`hash.of` is unseeded: a second run prints the same hash");
}

#[test]
fn r226_hashable_and_equatable_members_exclude_floats_and_pointers() {
    let program = [
        "scope main;\n",
        SHAPE_PROBES,
        r"
const hashed := fn(value: $T) -> u32
requires T: Hashable
{
    return 0;
};

const Key := struct {
    row: u8;
    name: String;
};

const Weights := struct {
    first: u32;
    rest: u32[3];
    tags: (u8, b8);
};

const main := fn() {
    let count: u32 = 1;
    let key_hashable := hashable_probe(Key);
    let key_equatable := equatable_probe(Key);
    let weights_hashable := hashable_probe(Weights);
    let string_hashable := hashable_probe(String);
    let string_equatable := equatable_probe(String);
    let integer_hashed := hashed(count);
    let pointer_hashed := hashed(&count);
    let float_hashable := hashable_probe(f32);
    let float_equatable := equatable_probe(f64);
};
",
    ]
    .concat();
    let expected = vec![
        shape_line(&program, "hashed(&count)"),
        shape_line(&program, "hashable_probe(f32)"),
        shape_line(&program, "equatable_probe(f64)"),
    ];
    let (code, lines, diagnostics) = shape_check(&program);
    assert_eq!(
        (code, lines),
        (1, expected),
        "structs, arrays, tuples and `String` are members with no code; a raw pointer and the floats are not: \
         {diagnostics:?}"
    );
}

#[test]
fn r030_b8_and_b1_are_equatable_and_hashable_by_value() {
    let probes = [
        "scope main;\n",
        SHAPE_PROBES,
        r"
const main := fn() {
    let wide_equatable := equatable_probe(b8);
    let wide_hashable := hashable_probe(b8);
    let narrow_equatable := equatable_probe(b1);
    let narrow_hashable := hashable_probe(b1);
};
",
    ]
    .concat();
    let (code, lines, diagnostics) = shape_check(&probes);
    assert_eq!((code, lines), (0, vec![]), "`b8` and `b1` meet `Equatable` and `Hashable`: {diagnostics:?}");
    let program = [
        r#"scope main;

const io := scope "std/io";
const hash := scope "std/hash";

const same := fn(left: $T, right: T) -> b8
requires T: Equatable
{
    return left == right;
};

const same_hash := fn(left: $T, right: T) -> b8
requires T: Hashable
{
    return hash.of(left) == hash.of(right);
};
"#,
        SHAPE_VERDICT,
        r"
const main := fn() {
    let yes: b8 = true;
    let also_yes: b8 = true;
    let no: b8 = false;
    io.println(verdict(same(yes, also_yes)));
    io.println(verdict(same(yes, no)));
    io.println(verdict(same_hash(yes, also_yes)));
    io.println(verdict(same_hash(no, false)));
};
",
    ]
    .concat();
    assert_eq!(
        shape_run("r030_boolean", &program),
        (0, "equal\napart\nequal\nequal\n".to_owned()),
        "`b8` compares and hashes by value through the shapes"
    );
}
