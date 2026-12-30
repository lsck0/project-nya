//! What a value has to keep to, stated where its field is declared and held wherever the value comes from: a request, a
//! form, a file of settings.
//!
//! ```nya
//! pub const RoomNew := struct {
//!     #validate.Field.{ length_min = 1, length_max = 80 }
//!     name: String;
//!     #validate.Field.{ minimum = 1, maximum = 64 }
//!     seats: u32;
//!     owner: Email; // a type whose `parse` refuses what is none needs no rule
//! };
//!
//! if let .some(broken) := validate.first(&room) {
//!     log.warn("the room is refused", .{ field = broken.path, reason = broken.message });
//! }
//! ```
//!
//! `std/http` holds every request to its rules, `engine/ui` shows the broken one under its field, and `mend` puts right
//! what a file of settings holds. A message says what is wanted and never what was found, and of a `#secret` field not
//! even its length.
scope validate;

const .{ convert, error, io, iter, list, map, math, meta, set, text } := scope "std";
const .{ secret } := scope "std/text";

/// Values inside values. A file nests no deeper than its type does, and a value that holds itself is refused past this.
const DEPTH_MAX: u32 = 32;

/// A tag on a field or on a variant of a union. The bounds of a number hold for each lane of a vector, and all of them
/// for what an option holds, if it holds something. An infinite float and one that is no number break a rule always. A
/// rule that says nothing about the type of its field, such as a `minimum` on a text, fails the build.
pub const Field := struct {
    /// Both allowed themselves. A decimal such as 0.1 is compared as the field's own type rounds it.
    minimum: ?Bound = .none;
    maximum: ?Bound = .none;
    /// Bounds that are not allowed themselves.
    above: ?Bound = .none;
    below: ?Bound = .none;
    /// The characters of a text, the items of a list, a map or a set.
    length_min: u64 = 0;
    length_max: ?u64 = .none;
};

/// Written as the number itself, `minimum = 1` or `maximum = 0.5`. A whole one is exact up to what an `s128` holds.
pub const Bound := union {
    whole: s128;
    real: f64;
};

pub const Bound.from_integer_literal := fn(value: meta.Integer) -> Result(Bound, literal.Error) {
    let .some(whole) := value.as(s128) else {
        return .error(.message("a bound is a number that `s128` holds"));
    };
    return .value(.whole(whole));
};

pub const Bound.from_float_literal := fn(value: meta.Number) -> Result(Bound, literal.Error) {
    if let .some(whole) := value.as(s128) {
        return .value(.whole(whole));
    }
    return .value(.real(f64.from_float_literal(value)!));
};

pub const Bound.to_f64 := fn(bound: Bound) -> f64 {
    return bound.rounded(f64);
};

pub const Bound.format := fn(bound: *Bound, out: *mut io.Writer, options: text.Options) -> Result(void, error.Error) {
    _ = options;
    switch *bound {
        case .whole(whole): { whole.format(out, .{})!; };
        case .real(real): { real.format(out, .{})!; };
    }
};

const Bound.rounded := fn(bound: Bound, F: type) -> F
requires meta.kind(F) is .float
{
    return switch bound {
        case .whole(whole): { convert.round_nearest(F, whole) };
        case .real(real): { convert.round_nearest(F, real) };
    };
};

/// Compile time: the rules a field or a variant of a union is tagged with. Fails the build where they do not fit its
/// type, so read them by this and not by `meta.tag_find`.
pub const rules_of := fn(field: meta.FieldInfo) -> Field {
    let rules := meta.tag_find(field, Field).or(.{});
    let Held := unwrapped(field.type);
    let bounds_number := rules.minimum is .some(_)
        or rules.maximum is .some(_)
        or rules.above is .some(_)
        or rules.below is .some(_);
    if bounds_number and not is_number(Held) and not is_number_vector(Held) {
        meta.trap(.assert, f"`{field.name}` has a rule for a number and is none");
    }
    let bounds_length := rules.length_min > 0 or rules.length_max is .some(_);
    if bounds_length and not is_text(Held) and not is_list(Held) and not is_keyed(Held) {
        meta.trap(.assert, f"`{field.name}` has a rule for a length and is no text, list, map or set");
    }
    return rules;
};

/// The type that the rules of a field speak of.
const unwrapped := fn(T: type) -> type {
    let mut Held := T;
    while meta.generic(Held) == Option or meta.kind(Held) is .distinct or meta.kind(Held) is .pointer limit none {
        Held = meta.element_of(Held);
    }
    return Held;
};

pub const Broken := struct {
    /// `guests[2].name`, empty for the value itself.
    path: String;
    /// "has to be at least 1", to stand after the name of the field.
    message: String;
};

/// Calls `found` for every rule that `value` or something in it breaks. The texts lie in `context.temporary`.
pub const visit := fn(value: *$T, $found: fn(broken: Broken)) {
    @trace("validate") {
        _ = visit_in(value, &.{}, .{}, false, 0, found, false);
    }
};

@trace("validate")
pub const first := fn(value: *$T) -> ?Broken {
    return first_in(value, &.{}, .{}, false, 0);
};

/// How the value itself breaks `rules`, whatever is in it: what one field of a form shows. The rules are those of
/// `rules_of`, for one that does not fit `T` is not seen here. `is_secret` is for a field tagged so, a type is asked.
pub const problem := fn(value: *$T, rules: Field, is_secret: b8 = false) -> ?String
limit depth DEPTH_MAX
{
    let is_hidden := is_secret or meta.tag_find(T, secret) is .some(_);
    if meta.generic(T) == Option {
        return if let .some(given) := value { problem(given, rules, is_hidden) } else { .none };
    } else if is_text(T) {
        if rules.length_min == 0 and rules.length_max is .none {
            return .none;
        }
        let mut count := characters_count(value, characters_stop(rules));
        // A text that is too long says how long it is, which only the whole of it tells.
        if let .some(most) := rules.length_max and count > most {
            count = characters_count(value, u64.maximum);
        }
        return length_problem(count, "characters", rules, is_hidden);
    } else if is_list(T) {
        return length_problem(items_of(value).count, "items", rules, is_hidden);
    } else if meta.generic(T) == map.Map {
        return length_problem(value.count, "items", rules, is_hidden);
    } else if meta.generic(T) == set.Set {
        return length_problem(value.count(), "items", rules, is_hidden);
    } else if is_number(T) {
        return number_problem(*value, rules);
    } else if is_number_vector(T) {
        for lane in 0 .. T.count {
            if let .some(message) := number_problem(value[lane], rules) {
                return .some(message);
            }
        }
        return .none;
    } else if meta.kind(T) is .distinct {
        let base := meta.part_types(T)[0].(*value);
        return problem(&base, rules, is_hidden);
    } else if meta.kind(T) is .pointer {
        return problem(*value, rules, is_hidden);
    } else {
        return .none;
    }
};

/// How many characters of a text `problem` has to count to know every length rule: one past the longest allowed, or the
/// shortest allowed, whichever is more.
const characters_stop := fn(rules: Field) -> u64 {
    let .some(most) := rules.length_max else {
        return rules.length_min;
    };
    return math.max(rules.length_min, math.add_saturate(most, 1));
};

/// The characters of a text, counted up to `stop`: the bytes that do not continue a character, since a `String` is valid
/// UTF-8, so nothing is decoded.
const characters_count := fn(value: *$T, stop: u64) -> u64
requires is_text(T)
{
    let mut count: u64 = 0;
    for byte in words_of(value).bytes() {
        if (*byte & 0xC0) != 0x80 {
            count += 1;
            if count >= stop {
                break;
            }
        }
    }
    return count;
};

/// What `mend` changed. `found` and `used` are empty for what is or holds a `#secret` and for a struct that was replaced
/// whole.
pub const Mended := struct {
    path: String;
    message: String;
    found: String;
    used: String;
};

/// Puts right every field that breaks a rule: a number takes the nearer of its `minimum` and `maximum`, and where that
/// is no help, as for a NaN or a text that is too long, the field takes its default. A struct whose own `requires` the
/// mended fields break takes its default whole. A setting that quietly becomes another looks ignored, so `note` is told
/// of each. A default that breaks a rule of its own fails the build.
pub const mend := fn(value: *mut $T, $note: fn(mended: Mended))
requires convert.has_parts(T)
{
    const DEFAULTS := defaults_of(T);
    // Written once and whole, for a clause may not hold between two of its fields.
    *value = mended_of(value, &DEFAULTS, &.{}, false, 0, note);
};

/// Compile time: `T` as its fields declare it, with every rule kept.
const defaults_of := fn(T: type) -> T {
    let defaults := meta.default(T);
    if let .some(broken) := first_in(&defaults, &.{}, .{}, false, 0) {
        meta.trap(.assert, f"the default of `{broken.path}` {broken.message}");
    }
    return defaults;
};

const mended_of := fn(value: *$T, defaults: *T, at: *Step, is_secret: b8, depth: u32, $note: fn(mended: Mended)) -> T
limit depth DEPTH_MAX + 1
{
    if depth == DEPTH_MAX {
        return *value;
    }
    let is_hidden := is_secret or meta.tag_find(T, secret) is .some(_);
    let mut parts := *meta.cast(*convert.Parts(T), value);
    let plain := meta.cast(*convert.Parts(T), defaults);
    unroll for field in meta.fields(convert.Parts(T)) {
        const RULES := rules_of(field);
        let step: Step = .{ around = .some(at), name = field.name };
        let is_field_hidden := is_hidden or meta.tag_find(field, secret) is .some(_);
        // Read in place: the field is written only after what is wanted of it is taken.
        let held := meta.field_pointer(&parts, field);
        let default := meta.field_pointer(plain, field);
        if has_fields(field.type) and convert.has_parts(field.type) {
            let mended := mended_of(held, default, &step, is_field_hidden, depth + 1, note);
            meta.field_set(&mut parts, field, mended);
        } else if let .some(met) := first_in(held, &step, RULES, is_field_hidden, depth + 1) {
            let nearer := nearest(*held, RULES);
            let is_mended := first_in(&nearer, &step, RULES, is_field_hidden, depth + 1) is .none;
            let used := if is_mended { nearer } else { *default };
            let is_shown := not is_field_hidden and not meta.holds_secret(field.type);
            let found_text := if is_shown { f"{*held:?}" } else { "" };
            meta.field_set(&mut parts, field, used);
            note(
                .{
                    path = met.path,
                    message = met.message,
                    found = found_text,
                    used = if is_shown { f"{used:?}" } else { "" },
                },
            );
        }
    }
    if let .some(mended) := convert.checked(T, parts) {
        return mended;
    }
    note(.{ path = at.path(), message = "breaks what its type requires", found = "", used = "" });
    return *defaults;
};

const first_in := fn(value: *$T, at: *Step, rules: Field, is_secret: b8, depth: u32) -> ?Broken {
    let mut kept: ?Broken = .none;
    _ = visit_in(
        value,
        at,
        rules,
        is_secret,
        depth,
        fn[mut kept](broken) {
            kept = .some(broken);
        },
        true,
    );
    return kept;
};

/// Where the walk stands. The text of it is only made for a rule that is broken.
const Step := struct {
    around: ?*Step = .none;
    name: String = "";
    index: ?u64 = .none;
};

const Step.path := fn(step: *Step) -> String
limit depth DEPTH_MAX + 2
{
    let .some(around) := step.around else {
        return "";
    };
    let before := around.path();
    if let .some(index) := step.index {
        return f"{before}[{index}]";
    }
    return if before == "" { step.name } else { f"{before}.{step.name}" };
};

/// Holds one value to its own rules and then what is inside to theirs. Answers whether the walk goes on: with
/// `IS_FIRST` it stops after the first rule that is broken, and the rest of the value is not looked at.
const visit_in := fn(
    value: *$T,
    at: *Step,
    rules: Field,
    is_secret: b8,
    depth: u32,
    $found: fn(broken: Broken),
    $IS_FIRST: b8,
) -> b8
limit depth DEPTH_MAX + 1
{
    if depth == DEPTH_MAX {
        found(.{ path = at.path(), message = "is nested too deep" });
        return not IS_FIRST;
    }
    let is_hidden := is_secret or meta.tag_find(T, secret) is .some(_);
    // What only wraps another value hands its rules on to it.
    if meta.generic(T) == Option {
        if let .some(given) := value {
            return visit_in(given, at, rules, is_hidden, depth + 1, found, IS_FIRST);
        }
        return true;
    } else if meta.kind(T) is .distinct {
        let base := meta.part_types(T)[0].(*value);
        return visit_in(&base, at, rules, is_hidden, depth + 1, found, IS_FIRST);
    } else if meta.kind(T) is .pointer {
        return visit_in(*value, at, rules, is_hidden, depth + 1, found, IS_FIRST);
    }

    if let .some(message) := problem(value, rules, is_hidden) {
        found(.{ path = at.path(), message });
        if IS_FIRST {
            return false;
        }
    }
    if is_list(T) {
        for (index, item) in items_of(value) |> iter.enumerate() {
            let step: Step = .{ around = .some(at), index = .some(index) };
            if not visit_in(item, &step, .{}, is_hidden, depth + 1, found, IS_FIRST) {
                return false;
            }
        }
    } else if meta.generic(T) == map.Map {
        // By their order, for a key is a stranger's text and may be of any length.
        for (index, (key, item)) in value |> iter.enumerate() {
            let step: Step = .{ around = .some(at), index = .some(index) };
            if not visit_in(key, &step, .{}, is_hidden, depth + 1, found, IS_FIRST) {
                return false;
            }
            if not visit_in(item, &step, .{}, is_hidden, depth + 1, found, IS_FIRST) {
                return false;
            }
        }
    } else if meta.generic(T) == set.Set {
        for (index, member) in value |> iter.enumerate() {
            let step: Step = .{ around = .some(at), index = .some(index) };
            if not visit_in(member, &step, .{}, is_hidden, depth + 1, found, IS_FIRST) {
                return false;
            }
        }
    } else if meta.kind(T) is .tuple {
        let mut index: u64 = 0;
        unroll for part in meta.fields(T) {
            let step: Step = .{ around = .some(at), index = .some(index) };
            let held := meta.field_pointer(value, part);
            if not visit_in(held, &step, .{}, is_hidden, depth + 1, found, IS_FIRST) {
                return false;
            }
            index += 1;
        }
    } else if has_fields(T) {
        unroll for field in meta.fields(T) {
            const RULES := rules_of(field);
            let step: Step = .{ around = .some(at), name = field.name };
            let is_tagged := meta.tag_find(field, secret) is .some(_);
            let held := meta.field_pointer(value, field);
            if not visit_in(held, &step, RULES, is_hidden or is_tagged, depth + 1, found, IS_FIRST) {
                return false;
            }
        }
    } else if meta.kind(T) is .union {
        unroll for variant in meta.variants(T) {
            const RULES := rules_of(variant);
            if variant.type != void {
                if let .some(payload) := meta.variant_get(value, variant) {
                    let step: Step = .{ around = .some(at), name = variant.name };
                    let is_tagged := meta.tag_find(variant, secret) is .some(_);
                    if not visit_in(payload, &step, RULES, is_hidden or is_tagged, depth + 1, found, IS_FIRST) {
                        return false;
                    }
                }
            }
        }
    }
    return true;
};

const is_text := fn(T: type) -> b8 {
    return T == String or T == text.Buffer or meta.generic(T) == text.Fixed;
};

const words_of := fn(value: *$T) -> String
requires is_text(T)
{
    if T == String {
        return *value;
    } else {
        return value.view();
    }
};

const is_list := fn(T: type) -> b8 {
    let generic := meta.generic(T);
    return generic == Slice or generic == list.DynamicArray or generic == list.Fixed or meta.kind(T) is .array;
};

const items_of := fn(value: *$T) -> Slice(*meta.element_of(T))
requires is_list(T)
{
    if meta.generic(T) == list.Fixed {
        return value.view();
    } else {
        return value[..];
    }
};

const is_keyed := fn(T: type) -> b8 {
    return meta.generic(T) == map.Map or meta.generic(T) == set.Set;
};

const is_number := fn(T: type) -> b8 {
    return meta.kind(T) is .integer or meta.kind(T) is .float;
};

const is_number_vector := fn(T: type) -> b8 {
    return meta.kind(T) is .vector and is_number(T.Lane);
};

/// A struct that a document holds field by field. One with a `parse` of its own is one text there, and has checked it.
pub const has_fields := fn(T: type) -> b8 {
    let is_whole := meta.is_attached(T, "parse") or meta.is_attached(T, "written_as");
    return meta.kind(T) is .struct and not is_whole and not is_text(T) and not is_list(T) and not is_keyed(T);
};

/// The length of a secret tells how long it takes to guess, so nothing is said of it but the bound.
const length_problem := fn(count: u64, unit: String, rules: Field, is_secret: b8) -> ?String {
    if count < rules.length_min {
        return .some(
            if rules.length_min == 1 {
                "is empty"
            } else if is_secret {
                f"needs at least {rules.length_min} {unit}"
            } else {
                f"has {count} {unit} and needs {rules.length_min}"
            },
        );
    }
    if let .some(most) := rules.length_max and count > most {
        return .some(
            if is_secret { f"may have at most {most} {unit}" } else { f"has {count} {unit} and may have {most}" },
        );
    }
    return .none;
};

const number_problem := fn(number: $N, rules: Field) -> ?String {
    if meta.kind(N) is .float {
        if not math.is_finite(number) {
            return .some("is not a finite number");
        }
    }
    if let .some(least) := rules.minimum and order(number, least) == .less {
        return .some(f"has to be at least {least}");
    }
    if let .some(most) := rules.maximum and order(number, most) == .greater {
        return .some(f"has to be at most {most}");
    }
    if let .some(least) := rules.above and order(number, least) != .greater {
        return .some(f"has to be above {least}");
    }
    if let .some(most) := rules.below and order(number, most) != .less {
        return .some(f"has to be below {most}");
    }
    return .none;
};

/// How a finite `number` stands to `bound`. An `f32` of 0.1 is above the 0.1 of an `f64`, so a float has the bound taken
/// into its own type, and an integer has the bound's fraction looked at apart.
const order := fn(number: $N, bound: Bound) -> Order {
    if meta.kind(N) is .float {
        let near := bound.rounded(N);
        return if number < near { .less } else if number > near { .greater } else { .equal };
    } else {
        return switch bound {
            case .whole(whole): { whole_order(number, whole, whole > 0) };
            case .real(real): {
                let floor := math.floor(real);
                let found := whole_order(number, floor, real > 0.0);
                if found == .equal and real > floor { .less } else { found }
            };
        };
    }
};

/// `is_above` says on which side of `N` a bound lies that `N` does not hold.
const whole_order := fn(number: $N, bound: $B, is_above: b8) -> Order {
    let .some(near) := convert.checked(N, bound) else {
        return if is_above { .less } else { .greater };
    };
    return if number < near { .less } else if number > near { .greater } else { .equal };
};

/// A number brought between its `minimum` and its `maximum`, in an option, a distinct type or a vector too, and
/// everything else as it is.
const nearest := fn(held: $T, rules: Field) -> T
limit depth DEPTH_MAX
{
    if meta.generic(T) == Option {
        return if let .some(given) := held { .some(nearest(given, rules)) } else { .none };
    } else if meta.kind(T) is .distinct {
        return convert.checked(T, nearest(meta.part_types(T)[0].(held), rules)).or(held);
    } else if is_number_vector(T) {
        let mut lanes := held;
        for lane in 0 .. T.count {
            lanes[lane] = nearest(held[lane], rules);
        }
        return lanes;
    } else if is_number(T) {
        if let .some(least) := rules.minimum and order(held, least) == .less {
            return if meta.kind(T) is .float { least.rounded(T) } else { whole_nearest(T, least, true) };
        }
        if let .some(most) := rules.maximum and order(held, most) == .greater {
            return if meta.kind(T) is .float { most.rounded(T) } else { whole_nearest(T, most, false) };
        }
    }
    return held;
};

/// The first whole number on the allowed side of `bound`.
const whole_nearest := fn(T: type, bound: Bound, is_upward: b8) -> T {
    return switch bound {
        case .whole(whole): { convert.saturate(T, whole) };
        case .real(real): { convert.saturate(T, if is_upward { math.ceil(real) } else { math.floor(real) }) };
    };
};
