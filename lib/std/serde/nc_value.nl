//! Shared by the files of `std/serde`, and nothing of it is a program's to import: `std/serde` names what is.
//!
//! What an expression of an `.nc` file gives, `Held`, and the questions the evaluator asks of it.
scope nc_value;

const .{ convert, iter, list, meta } := scope "std";
const exact := scope "std/serde/exact";

const .{ Operator } := scope "std/serde/nc_parser";
const .{ CALLS_MAX } := scope "std/serde/input";
const .{
    Secrecy,
    Shape,
    array_count,
    element_of,
    base_get,
    kept,
    scopes_drop,
    shape_of,
    stored,
    type_reach,
    type_words,
    types_of,
    SCALARS,
} := scope "std/serde/type";
const .{ list_items } := scope "std/serde/walk";

/// What an expression gave.
pub const Held := union {
    /// Untyped, and exact.
    number: *exact.Kept;
    text: Text;
    character: char;
    boolean: b8;
    /// A value with a type.
    place: meta.Any;
    /// A `.{ a = 1 }` in a `let`, of which only a field can be named.
    record: u32;
    /// What has no value in the branch an `if` does not take: it would have trapped, or its name is still being
    /// evaluated. Its type is known, so that the rest is checked, but for a `let` that is itself wrong.
    unknown: ?*meta.TypeInfo;
};

const Text := struct {
    value: String;
    /// A literal takes a distinct type, a computed text does not.
    is_literal: b8;
    /// Without a hole that had no value.
    is_known: b8 = true;
};

/// What a name or a path through one leads to.
pub const Reached := struct {
    held: Held;
    secrecy: Secrecy = .open;
};

/// The struct whose fields the declarations are, or a type that is none, which one `const` gives.
pub const root_type := fn(T: type) -> type {
    let mut held := T;
    while shape_of(held) == .pointer or shape_of(held) == .distinct_value or shape_of(held) == .written limit none {
        held = element_of(held);
    }
    return held;
};

/// Every scalar and every type the root reaches, each once: what a `meta.Any` of the evaluator may hold.
pub const held_types := fn(Root: type) -> Slice(*type) {
    let mut found := list.DynamicArray(type).create(meta.arena());
    let mut paths := list.DynamicArray(String).create(meta.arena());
    for S in SCALARS[..] {
        type_reach(&mut found, &mut paths, stored(*S), "");
    }
    type_reach(&mut found, &mut paths, String, "");
    for Stored in types_of(Root).types {
        type_reach(&mut found, &mut paths, stored(*Stored), "");
    }
    return found.items;
};

/// Where `T` stands in `held_types(Root)`, `u64.maximum` where it does not.
pub const held_index := fn(Root: type, T: type) -> u64 {
    let mut position: u64 = 0;
    for Named in held_types(Root) {
        if *Named == T {
            return position;
        }
        position += 1;
    }
    return u64.maximum;
};

/// The number type under a distinct type or itself, `void` for another.
pub const number_under := fn(T: type) -> type {
    return switch shape_of(T) {
        case .integer, .float: { T };
        case .distinct_value: { number_under(element_of(T)) };
        case _: { void };
    };
};

/// The type as a file states it, without spaces: `String[]`, `u32[4]`, `?Theme`, `(u8,String)`.
const type_source := fn(T: type) -> String {
    let words: String = switch shape_of(T) {
        case .optional: { f"?{type_source(element_of(T))}" };
        case .array: if meta.kind(T) is .array { f"{type_source(element_of(T))}[{array_count(T)}]" } else { type_words(
            T,
        ) };
        case .list: {
            if meta.generic(T) == list.DynamicArray { f"{type_source(element_of(T))}[]" } else { type_words(T) }
        };
        case .tuple: {
            let mut parts := "";
            for part in meta.fields(T) {
                let comma := if parts.count > 0 { "," } else { "" };
                parts = f"{parts}{comma}{type_source(part.type)}";
            }
            f"({parts})"
        };
        case _: { type_words(T) };
    };
    return kept(words.copy(meta.arena()));
};

pub const is_stated := fn(T: type, stated: String) -> b8 {
    const SOURCE := type_source(T);
    return stated == SOURCE or stated == type_words(T);
};

/// Whether a value takes its type from its place.
pub const is_literal_held := fn(held: *Held) -> b8 {
    return switch *held {
        case .number(_), .character(_), .boolean(_): { true };
        case .text(given): { given.is_literal };
        case _: { false };
    };
};

/// Of two literals, or of two values with types, whether one type holds both.
pub const are_alike := fn(Root: type, left: *Held, right: *Held) -> b8 {
    if (is_character_held(left) and is_character_held(right)) or (is_text_held(left) and is_text_held(right)) {
        return true;
    }
    if (is_boolean_held(left) and is_boolean_held(right)) or (left is .record(_) and right is .record(_)) {
        return true;
    }
    let mut are_equal := false;
    unroll for Named in held_types(Root) {
        are_equal = are_equal or (is_held(*Named, left) and is_held(*Named, right));
    }
    return are_equal;
};

pub const both_words := fn(left: *Held, right: *Held) -> String {
    return f"{held_words(left)} and {held_words(right)}";
};

pub const reached_make := fn(T: type, value: ?*T, secrecy: Secrecy) -> Reached {
    return .{ held = if let .some(found) := value { .place(meta.any(found)) } else { unknown_of(T) }, secrecy };
};

/// A value of the type that is not there: in a branch not taken, or behind an error that `check` noted.
pub const unknown_of := fn(T: type) -> Held {
    return .unknown(.some(meta.type_info(T)));
};

/// Whether it is of the type, with a value or without.
pub const is_held := fn(T: type, held: *Held) -> b8 {
    return switch *held {
        case .place(any): { meta.cast(T, any) is .some(_) };
        case .unknown(.some(type_info)): { type_info.name == meta.type_info(T).name };
        case _: { false };
    };
};

pub const value_in := fn(T: type, held: *Held) -> ?*T {
    return if let .place(any) := *held { meta.cast(T, any) } else { .none };
};

pub const is_known := fn(held: *Held) -> b8 {
    return switch *held {
        case .unknown(_): { false };
        case .text(given): { given.is_known };
        case _: { true };
    };
};

pub const has_count := fn(shape: Shape) -> b8 {
    return switch shape {
        case .list, .array, .string, .map, .set, .flags: { true };
        case _: { false };
    };
};

pub const count_of := fn(value: *$T) -> u64
requires has_count(shape_of(T))
{
    const SHAPE := shape_of(T);
    if SHAPE == .list {
        return list_items(value).count;
    } else if SHAPE == .array {
        return array_count(T);
    } else if SHAPE == .string or SHAPE == .map {
        return value.count;
    } else {
        return value.count();
    }
};

pub const held_words := fn(held: *Held) -> String {
    return switch *held {
        case .number(number): { number.number().words() };
        case .text(_): { "a String" };
        case .character(_): { "a char" };
        case .boolean(_): { "a b8" };
        case .place(any): { scopes_drop(any.type_info?.name, context.temporary).or("another type") };
        case .record(_): { "a literal without a type" };
        case .unknown(.some(type_info)): { scopes_drop(type_info.name, context.temporary).or("another type") };
        case .unknown(.none): { "a value" };
    };
};

/// The number under any distinct types around it.
pub const number_get := fn(value: $T) -> number_under(T) {
    if shape_of(T) == .distinct_value {
        return number_get(element_of(T).(value));
    } else {
        return value;
    }
};

/// Back into the distinct types, whose predicates every operator checks on its result, R-154.
pub const number_wrap := fn(T: type, number: $N) -> ?T {
    if shape_of(T) == .distinct_value {
        let .some(base) := number_wrap(element_of(T), number) else {
            return .none;
        };
        return convert.checked(T, base);
    } else {
        return .some(number);
    }
};

/// The exact value of an integer, for a message.
pub const exact_of := fn(number: $N) -> exact.Rational {
    let is_negative := number < 0;
    // The magnitude of the least one has no positive `s128`.
    let magnitude: u128 = if is_negative {
        convert.truncate(u128, 0 -% convert.exact(s128, number))
    } else {
        convert.exact(u128, number)
    };
    return exact.Rational.from(is_negative, magnitude);
};

pub const is_equality := fn(operator: Operator) -> b8 {
    return operator == .equal or operator == .not_equal;
};

pub const is_comparison := fn(operator: Operator) -> b8 {
    return switch operator {
        case .equal, .not_equal, .less, .less_equal, .greater, .greater_equal: { true };
        case _: { false };
    };
};

/// Whether the operator, a comparison, holds for the order, and `.none` for another operator.
pub const order_fits := fn(operator: Operator, order: Order) -> ?b8 {
    return switch operator {
        case .equal: { .some(order is .equal) };
        case .not_equal: { .some(not (order is .equal)) };
        case .less: { .some(order is .less) };
        case .less_equal: { .some(not (order is .greater)) };
        case .greater: { .some(order is .greater) };
        case .greater_equal: { .some(not (order is .less)) };
        case _: { .none };
    };
};

pub const is_character_held := fn(held: *Held) -> b8 {
    return held is .character(_) or is_held(char, held);
};

pub const is_text_held := fn(held: *Held) -> b8 {
    return held is .text(_) or is_held(String, held);
};

const is_boolean_held := fn(held: *Held) -> b8 {
    return held is .boolean(_) or is_held(b8, held);
};

const character_of := fn(held: *Held) -> ?char {
    return switch *held {
        case .character(character): { .some(character) };
        case .place(any): { if let .some(character) := meta.cast(char, any) { .some(*character) } else { .none } };
        case _: { .none };
    };
};

const text_of := fn(held: *Held) -> ?String {
    return switch *held {
        case .text(given): { if given.is_known { .some(given.value) } else { .none } };
        case .place(any): { if let .some(value) := meta.cast(String, any) { .some(*value) } else { .none } };
        case _: { .none };
    };
};

const boolean_of := fn(held: *Held) -> ?b8 {
    return switch *held {
        case .boolean(value): { .some(value) };
        case .place(any): { if let .some(value) := meta.cast(b8, any) { .some(*value) } else { .none } };
        case _: { .none };
    };
};

/// Of two characters or two texts with values.
pub const held_order := fn(left: *Held, right: *Held) -> ?Order {
    if let .some(ours) := character_of(left) and let .some(theirs) := character_of(right) {
        return .some(ours.value().compare(&theirs.value()));
    }
    if let .some(ours) := text_of(left) and let .some(theirs) := text_of(right) {
        return .some(ours.compare(&theirs));
    }
    return .none;
};

/// The bytes of text that a comparison of the value may read, those of every `String` in it.
pub const text_bytes := fn(held: *Held, Root: type) -> u64 {
    if let .text(given) := *held {
        return given.value.count;
    }
    unroll for Named in held_types(Root) {
        if is_equatable(*Named) {
            if let .some(value) := value_in(*Named, held) {
                return strings_bytes(value);
            }
        }
    }
    return 0;
};

/// Of a type `==` compares, which no pointer and no list is in.
const strings_bytes := fn(value: *$T) -> u64
limit depth CALLS_MAX
{
    const SHAPE := shape_of(T);
    let mut bytes: u64 = 0;
    if SHAPE == .string {
        bytes = value.count;
    } else if SHAPE == .raw {
        bytes = value.text.count;
    } else if SHAPE == .optional {
        if let .some(inner) := value {
            bytes = strings_bytes(inner);
        }
    } else if SHAPE == .distinct_value {
        let base := base_get(value);
        bytes = strings_bytes(&base);
    } else if SHAPE == .array {
        for index in 0 .. array_count(T) {
            if stored(element_of(T)) == element_of(T) {
                bytes += strings_bytes(&(*value)[index]);
            } else {
                let element: stored(element_of(T)) = (*value)[index];
                bytes += strings_bytes(&element);
            }
        }
    } else if SHAPE == .structure or SHAPE == .tuple {
        unroll for field in meta.fields(T) {
            let part: stored(field.type) = meta.field_get(*value, field);
            bytes += strings_bytes(&part);
        }
    } else if SHAPE == .alternatives {
        unroll for variant in meta.variants(T) {
            if variant.type != void {
                if let .some(payload) := meta.variant_get(value, variant) {
                    bytes = strings_bytes(payload);
                }
            }
        }
    }
    return bytes;
};

/// Whether `==` compares the type, R-110: no part is a float, a slice, a pointer or a container.
pub const is_equatable := fn(T: type) -> b8 {
    return types_of(T).types |> iter.all(fn(Part) is_part_equatable(*Part));
};

const is_part_equatable := fn(T: type) -> b8 {
    for mark in meta.marks(T) {
        if mark.name == "not" and mark.arguments |> iter.any(fn(shape) shape.type == Equatable) {
            return false;
        }
    }
    return switch shape_of(T) {
        case .float, .text, .pointer, .written, .list, .set, .map, .unsupported: { false };
        case _: { true };
    };
};

/// `.none` for two values `==` does not compare.
pub const held_equal := fn(Root: type, left: *Held, right: *Held) -> ?Operand(b8) {
    if is_boolean_held(left) and is_boolean_held(right) {
        if let .some(ours) := boolean_of(left) and let .some(theirs) := boolean_of(right) {
            return .some(.value(ours == theirs));
        }
        return .some(.unknown);
    }
    unroll for Named in held_types(Root) {
        if is_equatable(*Named) {
            if is_held(*Named, left) and is_held(*Named, right) {
                if let .some(ours) := value_in(*Named, left) and let .some(theirs) := value_in(*Named, right) {
                    return .some(.value(*ours == *theirs));
                }
                return .some(.unknown);
            }
        }
    }
    return .none;
};

/// An operand in the type its operator works in.
pub const Operand := union(T: type) {
    value: T;
    /// In a branch not taken, behind what would have trapped, or behind an error that `check` noted.
    unknown;
};
