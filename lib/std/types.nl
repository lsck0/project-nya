//! The relations between types the language converts by, R-279, and the structures of category theory as shapes with
//! the types that carry them, R-375, R-377.
//!
//! A shape requires one operation for each role and gives the rest: a type that attaches `pure` and `bind` is a `Monad`
//! and takes `map`, `zip` and `join` from it, so it is a `Functor` and an `Applicative` too. An own attachment wins.
//!
//! `$A` binds a constructor's first parameter, so `Function(_, B)` contramaps its input: it is a `Contravariant` in the
//! place where Haskell and Scala map the output.
scope types;

const arena := scope "std/arena";
const error := scope "std/error";
const iter := scope "std/iter";
const meta := scope "std/meta";
const slice := scope "std/slice";

// The relations, R-279

/// Whether a `T` is a `U` with the same bits, so that converting it emits nothing.
@lang(.subtype)
pub const subtype := fn(T: type, U: type) -> b8 {
    return subtype_within(T, U, .none);
};

/// Two types on the way to one another: a recursive type meets its own pair again.
const Pair := struct {
    from: type;
    to: type;
};

/// The pairs on the way, the newest first. Each frame of a check holds its own link on its stack, so a check takes no
/// memory, and a chain is as long as the check is deep.
const Chain := struct {
    pair: Pair;
    previous: ?*Chain;
};

const is_assumed := fn(from: type, to: type, assumed: ?*Chain) -> b8 {
    let mut link := assumed;
    while let .some(held) := link limit none {
        if held.pair.from == from and held.pair.to == to {
            return true;
        }
        link = held.previous;
    }
    return false;
};

const pushed := fn(items: *mut $T[], item: T) {
    if items.push(item) is .error(_) {
        meta.trap(.out_of_memory, "no memory is left for a list of `std/types`");
    }
};

const subtype_within := fn(T: type, U: type, assumed: ?*Chain) -> b8 {
    if T == U or T == noreturn or is_assumed(T, U, assumed) {
        return true;
    }
    let next: Chain = .{ pair = .{ from = T, to = U }, previous = assumed };
    if let .some(from) := meta.pointer(T) and let .some(to) := meta.pointer(U) {
        // Writing through `U` could store what the owner of a `T` never holds, so its target stays the same type.
        return not to.is_mutable and subtype_within(from.target, to.target, .some(&next));
    }
    if not is_same_generic(T, U) {
        return false;
    }
    let given := meta.argument_types(T);
    let wanted := meta.argument_types(U);
    for index in 0 .. given.count {
        let is_free := meta.covariant(meta.generic(T), index);
        if given[index] != wanted[index] and
            not (is_free and subtype_within(given[index], wanted[index], .some(&next)))
            {
                return false;
            }
    }
    return true;
};

/// Two instances of one constructor whose arguments that are no types agree.
const is_same_generic := fn(T: type, U: type) -> b8 {
    let given := meta.argument_types(T);
    return given.count > 0 and given.count == meta.argument_types(U).count and meta.generic(T) == meta.generic(U) and
        are_same_values(meta.argument_values(T), meta.argument_values(U));
};

const are_same_values := fn(left: Slice(*meta.Any), right: Slice(*meta.Any)) -> b8 {
    if left.count != right.count {
        return false;
    }
    for index in 0 .. left.count {
        if not meta.any_equal(*left[index], *right[index]) {
            return false;
        }
    }
    return true;
};

/// Whether a `T` converts into a `U` where one is expected.
@lang(.converts)
pub const converts := fn(T: type, U: type) -> b8 {
    return converts_within(T, U, .none);
};

const converts_within := fn(T: type, U: type, assumed: ?*Chain) -> b8 {
    if subtype(T, U) or is_assumed(T, U, assumed) {
        return true;
    }
    let next: Chain = .{ pair = .{ from = T, to = U }, previous = assumed };
    return switch route(T, U, .some(&next)) {
        case .none: { false };
        case _: { true };
    };
};

/// How a `T` that is no subtype of `U` becomes one.
const Route := union {
    none;
    /// Two payloads of `U` take it equally well, which the use reports, R-120.
    ambiguous;
    number;
    error_top;
    error_union;
    /// Into the variant of `U` with this index.
    wrap: u64;
    fields;
    elements;
    variants;
};

const route := fn(T: type, U: type, assumed: ?*Chain) -> Route {
    if is_widening(T, U) {
        return .number;
    }
    if meta.kind(T) is .distinct or meta.kind(U) is .distinct or synchronizes(T) or synchronizes(U) {
        return if meta.kind(U) is .union { wrap_route(T, U, assumed) } else { .none };
    }
    let is_error := meta.kind(T) is .union and meta.argument_types(T).count == 0;
    if is_error and U == error.Error {
        return .error_top;
    }
    if is_error and meta.kind(U) is .union and meta.argument_types(U).count == 0 and holds_variants(T, U) {
        return .error_union;
    }
    if is_same_generic(T, U) and arguments_convert(T, U, assumed) {
        if meta.kind(T) is .union {
            return .variants;
        }
        return if meta.generic(T) == Array { .elements } else { .fields };
    }
    if parts_convert(T, U, assumed) {
        return .fields;
    }
    return if meta.kind(U) is .union { wrap_route(T, U, assumed) } else { .none };
};

const synchronizes := fn(T: type) -> b8 {
    for mark in meta.marks(T) {
        if mark.name == "synchronizes" {
            return true;
        }
    }
    return false;
};

/// R-031. `f16` is storage alone, so it widens by a call of `std/convert`, R-199, and vectors never widen.
const is_widening := fn(T: type, U: type) -> b8 {
    if T == f16 or U == f16 {
        return false;
    }
    let is_boolean := (T == b1 and U == b8) or (T == b8 and U == b1);
    return is_boolean or (is_number(T) and is_number(U) and meta.represents(U, T));
};

const is_number := fn(T: type) -> b8 {
    return meta.kind(T) is .integer or meta.kind(T) is .float;
};

const holds_variants := fn(T: type, U: type) -> b8 {
    for variant in meta.variants(T) {
        let .some(target) := variant_find(U, variant.name) else {
            return false;
        };
        if meta.variants(U)[target].type != variant.type {
            return false;
        }
    }
    return true;
};

const variant_find := fn(U: type, name: String) -> ?u64 {
    let variants := meta.variants(U);
    for index in 0 .. variants.count {
        if variants[index].name == name {
            return .some(index);
        }
    }
    return .none;
};

const arguments_convert := fn(T: type, U: type, assumed: ?*Chain) -> b8 {
    let given := meta.argument_types(T);
    let wanted := meta.argument_types(U);
    for index in 0 .. given.count {
        let is_held := meta.held_by_value(meta.generic(T), index);
        if given[index] != wanted[index] and not (is_held and converts_within(given[index], wanted[index], assumed)) {
            return false;
        }
    }
    return true;
};

/// Two tuples of one length, or two structs written in place with the same names in the same order, R-213.
const parts_convert := fn(T: type, U: type, assumed: ?*Chain) -> b8 {
    let are_tuples := meta.kind(T) is .tuple and meta.kind(U) is .tuple;
    let are_structs := meta.kind(T) is .struct and meta.kind(U) is .struct and
        meta.is_structural(T) and meta.is_structural(U);
    if not are_tuples and not are_structs {
        return false;
    }
    let given := meta.fields(T);
    let wanted := meta.fields(U);
    if given.count != wanted.count {
        return false;
    }
    for index in 0 .. given.count {
        if given[index].name != wanted[index].name or
            not converts_within(given[index].type, wanted[index].type, assumed)
            {
                return false;
            }
    }
    return true;
};

/// The one `@implicit` variant that takes a `T`: the payload that is one, else the only one it converts into, R-120.
const wrap_route := fn(T: type, U: type, assumed: ?*Chain) -> Route {
    let variants := meta.variants(U);
    let mut found: Route = .none;
    for index in 0 .. variants.count {
        if is_implicit(variants[index].marks) and variants[index].type == T {
            return .wrap(index);
        }
    }
    for index in 0 .. variants.count {
        if is_implicit(variants[index].marks) and converts_within(T, variants[index].type, assumed) {
            found = if found is .none { .wrap(index) } else { .ambiguous };
        }
    }
    return found;
};

const is_implicit := fn(marks: Slice(*meta.Mark)) -> b8 {
    for mark in marks {
        if mark.name == "implicit" {
            return true;
        }
    }
    return false;
};

/// `value` as a `U`, part by part, `site` recorded where an error union without a trace gets one. The prelude's `widen`
/// calls it wherever the language converts.
pub const convert := fn(U: type, value: $T, site: meta.Location = meta.caller()) -> U
requires converts(T, U)
{
    if T == U {
        return value;
    } else if subtype(T, U) {
        return *meta.cast(*U, &value);
    } else {
        const ROUTE := route(T, U, .none);
        return switch ROUTE {
            case .number: { U.(value) };
            case .error_top: { error.Error.from_union(value, site) };
            case .error_union: { error_widened(U, &value, site) };
            case .wrap(index): {
                const VARIANT := meta.variants(U)[index];
                meta.variant_make(U, VARIANT, convert(VARIANT.type, value, site))
            };
            case .fields: {
                built(
                    U,
                    fn[value, site]($index) convert(
                        meta.fields(U)[index].type,
                        meta.field_get(value, meta.fields(T)[index]),
                        site,
                    ),
                )
            };
            case .elements: {
                built(U, fn[value, site](index) convert(meta.argument_types(U)[0], value[index], site))
            };
            case .variants: { variants_converted(U, &value, site) };
            case .none, .ambiguous: { unreachable };
        };
    }
};

const variants_converted := fn(U: type, value: *$T, site: meta.Location) -> U {
    unroll for variant in meta.variants(T) {
        if let .some(payload) := meta.variant_get(value, variant) {
            const TARGET := meta.variants(U)[variant_find(U, variant.name).or(0)];
            return meta.variant_make(U, TARGET, convert(TARGET.type, *payload, site));
        }
    }
    unreachable;
};

/// The same variant of the wider union, with the trace it had or one that begins at `site`, R-213, R-242.
const error_widened := fn(U: type, failure: *$T, site: meta.Location) -> U {
    return error.carried(failure, variants_converted(U, failure, site), site);
};

/// The type both become: the one the other converts into. `requires` refuses two that do not meet.
pub const join := fn(A: type, B: type) -> type
requires (converts(A, B) or converts(B, A))
{
    return if converts(A, B) { B } else { A };
};

// How many values a type has, R-377

pub const Count := union {
    finite: meta.Integer;
    /// Anything that holds a pointer, a slice or a `String`.
    unbounded;
};

const Count.(_ + _) := fn(left: Count, right: Count) -> Count {
    if let .finite(a) := left and let .finite(b) := right {
        return .finite(a + b);
    }
    return .unbounded;
};

/// Nothing times anything is nothing, an unbounded type too: such a struct is never built.
const Count.(_ * _) := fn(left: Count, right: Count) -> Count {
    if is_zero(left) or is_zero(right) {
        return .finite(0);
    }
    if let .finite(a) := left and let .finite(b) := right {
        return .finite(a * b);
    }
    return .unbounded;
};

const is_zero := fn(count: Count) -> b8 {
    return if let .finite(value) := count { value == 0 } else { false };
};

/// By squaring: one multiplication for each bit of `exponent` and one for each bit that is set, where a loop over the
/// exponent would multiply that many times over a growing width.
const power := fn(base: meta.Integer, exponent: u64) -> meta.Integer {
    let mut result: meta.Integer = 1;
    let mut factor := base;
    let mut remaining := exponent;
    while remaining > 0 limit iterations 64 {
        if (remaining & 1) == 1 {
            result = result * factor;
        }
        remaining = remaining >> 1;
        if remaining > 0 {
            factor = factor * factor;
        }
    }
    return result;
};

/// Whether some bits of a `T`'s layout are no `T`: a clause that reads the value refuses them, R-154, R-240, or they
/// are its niche, R-330. A clause over the parameters of a generic type refuses none, since the instance stands.
pub const refuses_values := fn(T: type) -> b8 {
    return has_niche(T) or reads_value(T);
};

const has_niche := fn(T: type) -> b8 {
    for mark in meta.marks(T) {
        if mark.name == "niche" {
            return true;
        }
    }
    return false;
};

const reads_value := fn(T: type) -> b8 {
    // Which of its names a union's clause reads the value by is not told, so each one counts.
    if meta.kind(T) is .union {
        return meta.clause(T).count > 0;
    }
    for entry in meta.clause(T) {
        for name in entry.names {
            if meta.kind(T) is .distinct and *name == "value" {
                return true;
            }
            if meta.kind(T) is .struct {
                for field in meta.fields(T) {
                    if field.name == *name {
                        return true;
                    }
                }
            }
        }
    }
    return false;
};

/// How many values `T` has: 1 for `void`, 0 for `noreturn`, 2^128 for `u64[2]`. How many a clause refuses is known only
/// by trying each, so a type whose clause reads its value counts as unbounded.
pub const cardinality := fn(T: type) -> Count {
    if T == b8 or T == b1 {
        return .finite(2);
    }
    if T == char {
        // Every scalar value but the 2048 surrogates.
        return .finite(0x110000 - 0x800);
    }
    if T == String or meta.generic(T) == Slice {
        return .unbounded;
    }
    if meta.generic(T) == Array {
        let element := cardinality(meta.argument_types(T)[0]);
        let .finite(values) := element else {
            return if T.count == 0 { .finite(1) } else { .unbounded };
        };
        return .finite(power(values, T.count));
    }
    if reads_value(T) {
        return .unbounded;
    }
    if has_niche(T) {
        // One value of the first field, or of the base, is no `T`.
        let is_distinct := meta.kind(T) is .distinct;
        let first := cardinality(if is_distinct { meta.part_types(T)[0] } else { meta.fields(T)[0].type });
        let mut product := if let .finite(values) := first { Count.finite(values - 1) } else { Count.unbounded };
        if not is_distinct {
            for field in meta.fields(T)[1..] {
                product = product * cardinality(field.type);
            }
        }
        return product;
    }
    return switch meta.kind(T) {
        case .integer, .float: { .finite(power(2, meta.size_of(T) * 8)) };
        case .enum: {
            // An open one takes every value of its integer.
            if meta.is_open(T) {
                cardinality(meta.part_types(T)[0])
            } else {
                .finite(meta.Integer.from(meta.values(T).count))
            }
        };
        case .struct, .tuple: {
            let mut product: Count = .finite(1);
            for field in meta.fields(T) {
                product = product * cardinality(field.type);
            }
            product
        };
        case .union: {
            let mut sum: Count = .finite(0);
            for variant in meta.variants(T) {
                sum = sum + cardinality(variant.type);
            }
            sum
        };
        case .distinct: { cardinality(meta.part_types(T)[0]) };
        case .vector: {
            if let .finite(values) := cardinality(T.Lane) { .finite(power(values, lanes_count(T))) } else { .unbounded }
        };
        case _: { .unbounded };
    };
};

const lanes_count := fn(V: type) -> u64 {
    // An array literal lays a vector's lanes out and takes its length from them, R-045.
    let lanes: V.Lane[_] = .{ meta.zero(V) };
    return lanes.count;
};

/// A struct or a tuple from its parts, or an array from its items, each what `part` gives for its index.
const built := fn(T: type, $part: $F) -> T {
    let mut made := meta.unwritten(T);
    if meta.kind(T) is .array {
        for index in 0 .. T.count {
            made[index] = part(index);
        }
    } else {
        unroll for index in 0 .. meta.fields(T).count {
            meta.field_set(&mut made, meta.fields(T)[index], part(index));
        }
    }
    return made;
};

// The groups of the operators below, R-269, placed as R-375 says.

pub const GROUPS := meta.precedence_groups(
    .{
        .combine = .{ lower_than = .{ .add }, higher_than = .{ .shift }, associativity = .right },
        .apply = .{ lower_than = .{ .annotation }, higher_than = .{ .alternative } },
        .alternative = .{ higher_than = .{ .bind } },
        .bind = .{ higher_than = .{ .pipe } },
        .compose = .{ lower_than = .{ .annotation }, higher_than = .{ .pipe }, associativity = .right },
    },
);

// The shapes, R-375

/// `combine` is associative.
pub const Semigroup := struct {};
pub const Semigroup.combine: fn(left: Self, right: Self) -> Self;
@precedence(.combine)
pub const Semigroup.(_ <> _) := fn(left: Self, right: Self) -> Self {
    return left.combine(right);
};

/// Part by part, so a struct of `Sum`s combines, R-237.
pub const Semigroup.induced := fn(left: $T, right: T) -> T
requires (meta.kind(T) is .struct or meta.kind(T) is .tuple)
{
    return built(
        T,
        fn[left, right]($index) {
            const FIELD := meta.fields(T)[index];
            return meta.field_get(left, FIELD).combine(meta.field_get(right, FIELD));
        },
    );
};

/// `empty()` leaves what it is combined with as it is, on either side.
pub const Monoid := struct {} requires Self: Semigroup;
pub const Monoid.empty: fn() -> Self;

pub const Monoid.induced := fn() -> $T
requires (meta.kind(T) is .struct or meta.kind(T) is .tuple)
{
    return built(T, fn($index) meta.fields(T)[index].type.empty());
};

/// `combine` gives the same in either order, which the type states: `const Sum.commutative := Sum.combine;`.
pub const CommutativeMonoid := struct {} requires Self: Monoid;
pub const CommutativeMonoid.commutative: fn(left: Self, right: Self) -> Self;

/// Mapping the identity changes nothing, and mapping twice is mapping the composition.
pub const Functor := struct {};
pub const Functor.map: fn(value: Self($A), $transform: fn(item: A) -> $B) -> Self(B);
@precedence(.apply)
pub const Functor.(_ <$> _) := fn($transform: fn(item: $A) -> $B, value: Self(A)) -> Self(B) {
    return value.map(transform);
};

pub const Contravariant := struct {};
pub const Contravariant.contramap: fn(value: Self($A), $transform: fn(item: $B) -> A) -> Self(B);

pub const Bifunctor := struct {};
pub const Bifunctor.map_both: fn(
    value: Self($A, $B),
    $first: fn(item: A) -> $C,
    $second: fn(item: B) -> $D,
) -> Self(C, D);

pub const Profunctor := struct {};
pub const Profunctor.map_ends: fn(
    value: Self($A, $B),
    $before: fn(item: $C) -> A,
    $after: fn(item: B) -> $D,
) -> Self(C, D);

/// Values side by side: `zip` is associative with the unit `pure(.{})`, up to how the pairs nest.
pub const Applicative := struct {} requires Self: Functor;
pub const Applicative.pure: fn(item: $A) -> Self(A);
pub const Applicative.zip: fn(first: Self($A), second: Self($B)) -> Self((A, B));
/// Both, as a pair.
@precedence(.apply)
pub const Applicative.(_ <*> _) := fn(first: Self($A), second: Self($B)) -> Self((A, B)) {
    return first.zip(second);
};
/// Both, keeping the right one's value.
@precedence(.apply)
pub const Applicative.(_ *> _) := fn(first: Self($A), second: Self($B)) -> Self(B) {
    return first.zip(second).map(fn(pair) pair.1);
};
/// Both, keeping the left one's value.
@precedence(.apply)
pub const Applicative.(_ <* _) := fn(first: Self($A), second: Self($B)) -> Self(A) {
    return first.zip(second).map(fn(pair) pair.0);
};

/// `types.zip_with(width, height, fn(width, height) width * height)`.
pub const zip_with := fn(first: $M($A), second: M($B), $combine: fn(first: A, second: B) -> $C) -> M(C)
requires M: Applicative
{
    return first.zip(second).map(fn(pair) combine(pair.0, pair.1));
};

/// Two values or more into one: `types.zip_all(.{ name, port }, fn(name, port) Server.{ name, port })`.
pub const zip_all := fn(values: $Values, $make: $F) -> meta.generic(meta.fields(Values)[0].type)(meta.result(make))
requires meta.kind(Values) is .tuple and meta.fields(Values).count > 1
{
    return zip_rest(values.0.zip(values.1), values, 2).map(fn(items) make(..items));
};

/// `zipped` holds the values before `$index` as one flat tuple.
const zip_rest := fn(zipped: $M($Before), values: $Values, $index: u64) -> M(tuple_of(Values)) {
    if index == meta.fields(Values).count {
        return zipped;
    } else {
        let next := meta.field_get(values, meta.fields(Values)[index]);
        return zip_rest(zipped.zip(next).map(fn(pair) (..pair.0, pair.1)), values, index + 1);
    }
};

/// `(A, B)` for `(M(A), M(B))`.
const tuple_of := fn(Values: type) -> type {
    let mut parts: meta.FieldInfo[] = .create(meta.arena());
    for field in meta.fields(Values) {
        pushed(&mut parts, meta.field_make(field.name, meta.argument_types(field.type)[0]));
    }
    return meta.tuple_make(parts.items);
};

/// `fail` is the identity of `choice`, which is associative.
pub const Alternative := struct {} requires Self: Applicative;
pub const Alternative.fail: fn(A: type) -> Self(A);
pub const Alternative.choice: fn(first: Self($A), second: Self(A)) -> Self(A);
@precedence(.alternative)
pub const Alternative.(_ <|> _) := fn(first: Self($A), second: Self(A)) -> Self(A) {
    return first.choice(second);
};

/// One value after the other: `bind` goes on with what the first one holds.
pub const Monad := struct {};
pub const Monad.pure: fn(item: $A) -> Self(A);
pub const Monad.bind: fn(value: Self($A), $next: fn(item: A) -> Self($B)) -> Self(B);
pub const Monad.map := fn(value: Self($A), $transform: fn(item: A) -> $B) -> Self(B) {
    return value.bind(fn(item) Self.pure(transform(item)));
};
pub const Monad.zip := fn(first: Self($A), second: Self($B)) -> Self((A, B)) {
    return first.bind(fn[second](item) second.bind(fn[item](other) Self.pure((item, other))));
};
pub const Monad.join := fn(nested: Self(Self($A))) -> Self(A) {
    return nested.bind(fn(inner) inner);
};
@precedence(.bind)
pub const Monad.(_ >>- _) := fn(value: Self($A), $next: fn(item: A) -> Self($B)) -> Self(B) {
    return value.bind(next);
};

/// Two steps as one, `parse >=> check`.
@precedence(.compose)
pub const (_ >=> _) := fn($first: fn(item: $A) -> $M($B), $second: fn(item: B) -> M($C)) -> fn(item: A) -> M(C)
requires M: Monad
{
    return fn(item) first(item).bind(second);
};

/// A value in a surrounding that `extend` moves through.
pub const Comonad := struct {} requires Self: Functor;
pub const Comonad.extract: fn(value: *Self($A)) -> A;
pub const Comonad.extend: fn(value: *Self($A), $transform: fn(focus: *Self(A)) -> $B) -> Self(B);
pub const Comonad.duplicate := fn(value: *Self($A)) -> Self(Self(A)) {
    return value.extend(fn(focus) *focus);
};

/// Everything a `for` walks.
pub const Foldable := struct {};
pub const Foldable.Item: type;
pub const Foldable.walk: fn(items: Self) -> $W;

/// `types.fold(scores[..], 0, fn(total, score) total + score)`.
pub const fold := fn(items: $W, initial: $S, $step: fn(state: S, item: W.Item) -> S) -> S
requires W: Foldable
{
    let mut state := initial;
    for item in items {
        state = step(state, item);
    }
    return state;
};

/// Combines every item, `empty()` for none.
pub const fold_monoid := fn(items: $W) -> W.Item
requires W: Foldable and W.Item: Monoid
{
    return fold(items, W.Item.empty(), fn(total, item) total.combine(item));
};

/// Runs a step over every value and turns the results inside out: all of them in one `F`, or what the first that
/// failed gave.
pub const Traversable := struct {} requires Self: Functor;
pub const Traversable.traverse: fn(
    items: Self($A),
    $transform: fn(item: *A) -> $F($B),
    memory: *mut arena.Arena,
) -> F(Self(B))
requires F: Applicative;
pub const Traversable.sequence := fn(items: Self($F($A)), memory: *mut arena.Arena) -> F(Self(A))
requires F: Applicative
{
    return items.traverse(fn(item) *item, memory);
};

/// `traverse` over a slice, its results in `memory`. `transform` runs on every item, also behind one that failed.
/// Traps with `out_of_memory` when `memory` is full, or `context.temporary`, which holds them until the last is there.
pub const traverse := fn(
    items: Slice(*$A),
    $transform: fn(item: *A) -> $F($B),
    memory: *mut arena.Arena,
) -> F(Slice(*B))
requires F: Applicative
{
    let mut state: F(?*Linked(B)) = F.pure(.none);
    for index in 0 .. items.count {
        state = state.zip(transform(&items[index])).map(fn(pair) linked(pair.0, pair.1));
    }
    let count := items.count;
    return state.map(fn[count, memory](last) unlinked(last, count, memory));
};

/// One result behind those before it. An `F` of several values, as an `Array` is, runs each step once for each of them,
/// so no step may write where another reads.
const Linked := struct(B: type) {
    before: ?*Linked(B);
    item: B;
};

const linked := fn(before: ?*Linked($B), item: B) -> ?*Linked(B) {
    return .some(placed(context.temporary, Linked(B).{ before, item }));
};

const unlinked := fn(last: ?*Linked($B), count: u64, memory: *mut arena.Arena) -> Slice(*B) {
    let .value(results) := memory.push_uninitialized(B, count) else {
        meta.trap(.out_of_memory, "no memory is left for the results of a traversal");
    };
    let mut left := last;
    let mut index := count;
    while let .some(at) := left limit none {
        index -= 1;
        results[index] = at.item;
        left = at.before;
    }
    return results;
};

// Maps and folds written from a type's declaration, R-377, one line for each type.

/// `T` with an `R` in each place that leads to another `T`: a `*T` is an `R`, a `?*T` an `?R` and a `Slice(*T)` a
/// `Slice(*R)`, also inside a struct, a tuple, an array or a union that `T` holds by value. What leads to a `T` only
/// behind a pointer to another type stays as it is.
pub const Layer := fn(T: type, R: type) -> type {
    return if meta.kind(T) is .distinct { layer_part(T, R, meta.part_types(T)[0]) } else { layer_made(T, R, T) };
};

const layer_part := fn(T: type, R: type, Part: type) -> type {
    if is_node(T, Part) {
        return R;
    }
    if is_node_list(T, Part) {
        return Slice(*R);
    }
    return if holds_node(T, Part) { layer_made(T, R, Part) } else { Part };
};

const layer_made := fn(T: type, R: type, Part: type) -> type {
    if meta.generic(Part) == Option {
        return ?layer_part(T, R, meta.argument_types(Part)[0]);
    }
    return switch meta.kind(Part) {
        case .array: { Array(layer_part(T, R, meta.part_types(Part)[0]), Part.count) };
        case .tuple: { meta.tuple_make(layer_fields(T, R, meta.fields(Part))) };
        case .union: { meta.union_make(layer_fields(T, R, meta.variants(Part))) };
        case _: { meta.struct_make(layer_fields(T, R, meta.fields(Part))) };
    };
};

const layer_fields := fn(T: type, R: type, fields: Slice(*meta.FieldInfo)) -> Slice(*meta.FieldInfo) {
    let mut made: meta.FieldInfo[] = .create(meta.arena());
    for field in fields {
        pushed(&mut made, meta.field_make(field.name, layer_part(T, R, field.type), field.tags, field.marks));
    }
    return made.items;
};

const is_node := fn(T: type, Part: type) -> b8 {
    return if let .some(pointer) := meta.pointer(Part) { pointer.target == T } else { false };
};

const is_node_list := fn(T: type, Part: type) -> b8 {
    return meta.generic(Part) == Slice and is_node(T, meta.argument_types(Part)[0]);
};

/// Whether a `Part` held by value has a node in it.
const holds_node := fn(T: type, Part: type) -> b8 {
    if is_node(T, Part) or is_node_list(T, Part) {
        return true;
    }
    for held in parts_of(Part) {
        if holds_node(T, held.type) {
            return true;
        }
    }
    return false;
};

/// What a type holds by value, an array its element once.
const parts_of := fn(Part: type) -> Slice(*meta.FieldInfo) {
    return switch meta.kind(Part) {
        case .struct, .tuple: { meta.fields(Part) };
        case .union: { meta.variants(Part) };
        case .array: {
            let mut element: meta.FieldInfo[] = .create(meta.arena());
            pushed(&mut element, meta.field_make("element", meta.part_types(Part)[0]));
            element.items
        };
        case _: { .{} };
    };
};

/// `const Expr.fold := types.fold_derive(Expr);` gives `Expr.fold(expr: *Expr, $step: fn(node: types.Layer(Expr, $R))
/// -> $R) -> R`. The children of a node come before it and from the first to the last, so `node` holds what `step` gave
/// for each. The nodes that wait stand in `context.temporary` and not on the call stack, so any depth folds until that
/// arena is full, a trap of kind `out_of_memory`. A `Slice(*R)` in `node` lives as long as that arena's scope.
pub const fold_derive := fn(T: type) -> fn(root: *T, $step: fn(node: Layer(T, $R)) -> $R) -> R {
    refuse_unfolded(T, Base(T), meta.type_info(T).name);
    return fn(root, $step) folded(root, step);
};

/// Fails the build at the first part that leads to a node in a way no fold goes: a function that takes one, which a
/// fold has no value for, and a slice whose items hold nodes, as `Slice(**T)` does.
const refuse_unfolded := fn(T: type, Part: type, name: String) {
    if meta.kind(Part) is .function {
        for operand in meta.part_types(Part) {
            if *operand == T or holds_node(T, *operand) {
                meta.fail_at_value(name, f"`{name}` is a function over the type, which no fold enters");
            }
        }
        return;
    }
    if meta.generic(Part) == Slice {
        if not is_node_list(T, Part) and holds_node(T, meta.element_of(Part)) {
            meta.fail_at_value(name, f"`{name}` is a slice of what holds nodes, and a fold enters a `Slice(*T)` alone");
        }
        return;
    }
    for held in parts_of(Part) {
        refuse_unfolded(T, held.type, if meta.kind(Part) is .array { name } else { held.name });
    }
};

const Waiting := struct(T: type) {
    node: *T;
    /// How many results on top are its own, once its children were put before it.
    children: ?u64 = .none;
};

const folded := fn(root: *$T, $step: fn(node: Layer(T, $R)) -> $R) -> R {
    let mut waiting: Waiting(T)[] = .create(context.temporary);
    let mut results: R[] = .create(context.temporary);
    pushed(&mut waiting, .{ node = root });
    while let .some(at) := waiting.pop() limit none {
        if let .some(children) := at.children {
            let first := results.items.count - children;
            let mut left: Slice(*R) = results.items[first..];
            let node := layered(T, Layer(T, R), node_value(at.node), &mut left);
            results.truncate(first);
            pushed(&mut results, step(node));
        } else {
            let place := waiting.items.count;
            pushed(&mut waiting, at);
            nodes_visit(T, node_value(at.node), fn[mut waiting](child) pushed(&mut waiting, .{ node = child }));
            waiting.items[place].children = .some(waiting.items.count - place - 1);
            slice.reverse(waiting.items[place + 1..]);
        }
    }
    return results.items[0];
};

/// A distinct type is read as its base, which has the parts.
const Base := fn(T: type) -> type {
    return if meta.kind(T) is .distinct { meta.part_types(T)[0] } else { T };
};

const node_value := fn(node: *$T) -> Base(T) {
    return Base(T).(*node);
};

/// Every node one step down, from the first to the last.
const nodes_visit := fn(T: type, value: $V, $visit: fn(node: *T)) {
    if is_node(T, V) {
        visit(value);
    } else if is_node_list(T, V) {
        for node in value {
            visit(node);
        }
    } else if holds_node(T, V) {
        switch meta.kind(V) {
            case .union: {
                unroll for variant in meta.variants(V) {
                    if let .some(payload) := meta.variant_get(&value, variant) {
                        nodes_visit(T, *payload, visit);
                    }
                }
            };
            case .array: {
                for index in 0 .. V.count {
                    nodes_visit(T, value[index], visit);
                }
            };
            case _: {
                unroll for field in meta.fields(V) {
                    nodes_visit(T, meta.field_get(value, field), visit);
                }
            };
        }
    }
};

/// `value` with the next of `results` in the place of each node, in the order `nodes_visit` met them.
const layered := fn(T: type, To: type, value: $V, results: *mut Slice(*$R)) -> To {
    if is_node(T, V) {
        return results_take(results, 1)[0];
    }
    if is_node_list(T, V) {
        // The results themselves are overwritten by those of the next node.
        let .value(kept) := context.temporary.push_uninitialized(R, value.count) else {
            meta.trap(.out_of_memory, "no memory is left for the results of a fold");
        };
        for (index, result) in results_take(results, value.count) |> iter.enumerate() {
            kept[index] = *result;
        }
        return kept;
    }
    if not holds_node(T, V) {
        return value;
    }
    switch meta.kind(V) {
        case .union: {
            unroll for index in 0 .. meta.variants(V).count {
                if let .some(payload) := meta.variant_get(&value, meta.variants(V)[index]) {
                    const TARGET := meta.variants(To)[index];
                    return meta.variant_make(To, TARGET, layered(T, TARGET.type, *payload, results));
                }
            }
            unreachable("a union holds one of its variants");
        };
        case .array: {
            return built(To, fn[value, results](index) layered(T, meta.part_types(To)[0], value[index], results));
        };
        case _: {
            return built(
                To,
                fn[value, results]($index) layered(
                    T,
                    meta.fields(To)[index].type,
                    meta.field_get(value, meta.fields(V)[index]),
                    results,
                ),
            );
        };
    }
};

const results_take := fn(results: *mut Slice(*$R), count: u64) -> Slice(*R) {
    let taken := (*results)[0 .. count];
    *results = (*results)[count..];
    return taken;
};

/// Two types that no program holds. A part that differs between a constructor's instances for both holds the parameter,
/// where one that is the item's type by chance does not.
const Hole := struct {};
const HoleOther := struct {};

/// `const Pair.map := types.map_derive(Pair);` gives `Pair.map(value: Pair($A), $transform: fn(item: A) -> $B) ->
/// Pair(B)`, which maps each `A` the type holds by value, from the first field to the last. One behind a pointer or in
/// a slice needs memory for its copy, which `traverse_derive` takes, and a function over the parameter is refused.
pub const map_derive := fn($C: fn(T: type) -> type) -> fn(value: C($A), $transform: fn(item: A) -> $B) -> C(B) {
    refuse_unmapped(C(Hole), C(HoleOther), meta.type_info(C(Hole)).name, .none, false);
    return fn(value, $transform) part_mapped(C(Hole), C(HoleOther), C(B), value, transform);
};

/// `const Pair.traverse := types.traverse_derive(Pair);`, the `traverse` of `Traversable`. It goes through reading
/// pointers and slices too, their copies in `memory`, a trap of kind `out_of_memory` when that is full. A type that
/// leads back to itself is refused: `fold_derive` walks one. The pointer that `transform` gets may be to a copy that
/// ends with its call, so it keeps none.
pub const traverse_derive := fn(
    $C: fn(T: type) -> type,
) -> fn(items: C($A), $transform: fn(item: *A) -> $F($B), memory: *mut arena.Arena) -> F(C(B)) {
    refuse_unmapped(C(Hole), C(HoleOther), meta.type_info(C(Hole)).name, .none, true);
    return fn(items, $transform, memory) traversed(C(Hole), C(HoleOther), C(B), &items, transform, memory);
};

/// Fails the build at the first part that holds the parameter in a way nothing maps.
const refuse_unmapped := fn(P: type, Q: type, name: String, within: ?*Chain, is_copied: b8) {
    if P == Q or P == Hole {
        return;
    }
    if is_assumed(P, Q, within) {
        meta.fail_at_value(name, f"`{name}` leads back to its own type, which only `fold_derive` walks");
    }
    let next: Chain = .{ pair = .{ from = P, to = Q }, previous = within };
    if let .some(pointer) := meta.pointer(if meta.generic(P) == Slice { meta.argument_types(P)[0] } else { P }) {
        if not is_copied {
            meta.fail_at_value(name, f"`{name}` holds the items behind a pointer; `traverse_derive` copies them");
        }
        if pointer.is_mutable {
            meta.fail_at_value(name, f"`{name}` may be written through, and a copy would be another place");
        }
        refuse_unmapped(pointer.target, meta.element_of(Q), name, .some(&next), is_copied);
        return;
    }
    if meta.kind(P) is .function {
        meta.fail_at_value(name, f"`{name}` is a function over the parameter, which nothing maps");
    }
    let parts := parts_of(P);
    if parts.count == 0 {
        meta.fail_at_value(name, f"`{name}` holds the parameter in a type that nothing maps");
    }
    for (index, part) in parts |> iter.enumerate() {
        let place := if meta.kind(P) is .array { name } else { part.name };
        refuse_unmapped(part.type, parts_of(Q)[index].type, place, .some(&next), is_copied);
    }
};

/// `P` and `Q` are the part's types in the instances for the two holes, `To` the one in the result.
const part_mapped := fn(P: type, Q: type, To: type, value: $V, $transform: fn(item: $A) -> $B) -> To {
    if P == Hole {
        return transform(value);
    }
    if P == Q {
        return value;
    }
    switch meta.kind(P) {
        case .union: {
            unroll for index in 0 .. meta.variants(P).count {
                if let .some(payload) := meta.variant_get(&value, meta.variants(V)[index]) {
                    const PART := meta.variants(P)[index].type;
                    const TARGET := meta.variants(To)[index];
                    let made := part_mapped(PART, meta.variants(Q)[index].type, TARGET.type, *payload, transform);
                    return meta.variant_make(To, TARGET, made);
                }
            }
            unreachable("a union holds one of its variants");
        };
        case .array: {
            const PART := meta.part_types(P)[0];
            const OTHER := meta.part_types(Q)[0];
            const TARGET := meta.part_types(To)[0];
            return built(To, fn[value](index) part_mapped(PART, OTHER, TARGET, value[index], transform));
        };
        case _: {
            return built(
                To,
                fn[value]($index) part_mapped(
                    meta.fields(P)[index].type,
                    meta.fields(Q)[index].type,
                    meta.fields(To)[index].type,
                    meta.field_get(value, meta.fields(V)[index]),
                    transform,
                ),
            );
        };
    }
};

const traversed := fn(
    P: type,
    Q: type,
    To: type,
    value: *$V,
    $transform: fn(item: *$A) -> $F($B),
    memory: *mut arena.Arena,
) -> F(To)
requires F: Applicative
{
    if P == Hole {
        return transform(value);
    }
    if P == Q {
        return F.pure(*value);
    }
    if meta.generic(P) == Slice or meta.kind(P) is .pointer {
        const PART := meta.element_of(P);
        const OTHER := meta.element_of(Q);
        const TARGET := meta.element_of(To);
        if meta.kind(P) is .pointer {
            return traversed(PART, OTHER, TARGET, *value, transform, memory).map(fn[memory](item) placed(memory, item));
        }
        return traverse(*value, fn[memory](item) traversed(PART, OTHER, TARGET, item, transform, memory), memory);
    }
    if meta.kind(P) is .union {
        unroll for index in 0 .. meta.variants(P).count {
            if let .some(payload) := meta.variant_get(value, meta.variants(V)[index]) {
                const PART := meta.variants(P)[index].type;
                const TARGET := meta.variants(To)[index];
                let part := traversed(PART, meta.variants(Q)[index].type, TARGET.type, payload, transform, memory);
                return part.map(fn(made) meta.variant_make(To, TARGET, made));
            }
        }
        unreachable("a union holds one of its variants");
    }
    if meta.kind(P) is .array {
        const PART := meta.part_types(P)[0];
        const OTHER := meta.part_types(Q)[0];
        const TARGET := meta.part_types(To)[0];
        let items := traverse(
            (*value)[..],
            fn[memory](item) traversed(PART, OTHER, TARGET, item, transform, memory),
            memory,
        );
        return items.map(fn(made) built(To, fn[made](index) made[index]));
    }
    let first := field_traversed(P, Q, To, value, 0, transform, memory);
    if meta.fields(P).count == 1 {
        return first.map(fn(made) built(To, fn[made](_) made));
    } else {
        let two := first.zip(field_traversed(P, Q, To, value, 1, transform, memory));
        return fields_traversed(P, Q, To, value, two, 2, transform, memory);
    }
};

/// `done` holds the fields before `$index` as one flat tuple. `To` is made from all of them at once, since a clause of
/// it holds for no half of one, R-240.
const fields_traversed := fn(
    P: type,
    Q: type,
    To: type,
    value: *$V,
    done: $F($Done),
    $index: u64,
    $transform: fn(item: *$A) -> F($B),
    memory: *mut arena.Arena,
) -> F(To)
requires F: Applicative
{
    if index == meta.fields(P).count {
        return done.map(fn(made) built(To, fn[made]($at) meta.field_get(made, meta.fields(Done)[at])));
    } else {
        let next := field_traversed(P, Q, To, value, index, transform, memory);
        let more := done.zip(next).map(fn(pair) (..pair.0, pair.1));
        return fields_traversed(P, Q, To, value, more, index + 1, transform, memory);
    }
};

const field_traversed := fn(
    P: type,
    Q: type,
    To: type,
    value: *$V,
    $index: u64,
    $transform: fn(item: *$A) -> $F($B),
    memory: *mut arena.Arena,
) -> F(meta.fields(To)[index].type)
requires F: Applicative
{
    let part := meta.field_get(*value, meta.fields(V)[index]);
    return traversed(
        meta.fields(P)[index].type,
        meta.fields(Q)[index].type,
        meta.fields(To)[index].type,
        &part,
        transform,
        memory,
    );
};

const placed := fn(memory: *mut arena.Arena, item: $T) -> *T {
    let .value(place) := memory.push_uninitialized(T, 1) else {
        meta.trap(.out_of_memory, "no memory is left for the results of a traversal");
    };
    place[0] = item;
    return &place[0];
};

/// Things to compose, each with an identity: functions, and steps of a monad.
pub const Category := struct {};
pub const Category.identity: fn(A: type) -> Self(A, A);
pub const Category.compose: fn(second: Self($B, $C), first: Self($A, B)) -> Self(A, C);
@precedence(.compose)
pub const Category.(_ >>> _) := fn(first: Self($A, $B), second: Self(B, $C)) -> Self(A, C) {
    return second.compose(first);
};
@precedence(.compose)
pub const Category.(_ <<< _) := fn(second: Self($B, $C), first: Self($A, B)) -> Self(A, C) {
    return second.compose(first);
};

pub const Arrow := struct {} requires Self: Category;
pub const Arrow.lift: fn($transform: fn(item: $A) -> $B) -> Self(A, B);
/// Runs on the left of a pair and hands the right on.
pub const Arrow.first: fn(arrow: Self($A, $B), C: type) -> Self((A, C), (B, C));
/// Runs on the right of a pair and hands the left on.
pub const Arrow.second := fn(arrow: Self($A, $B), C: type) -> Self((C, A), (C, B)) {
    let swapped := Self.lift(fn(pair: (C, A)) -> (A, C) { return (pair.1, pair.0); });
    let back := Self.lift(fn(pair: (B, C)) -> (C, B) { return (pair.1, pair.0); });
    return back.compose(arrow.first(C).compose(swapped));
};
/// Each on its side of a pair.
pub const Arrow.split := fn(left: Self($A, $B), right: Self($C, $D)) -> Self((A, C), (B, D)) {
    return right.second(B).compose(left.first(C));
};
/// Both on one value.
pub const Arrow.fanout := fn(left: Self($A, $B), right: Self(A, $C)) -> Self(A, (B, C)) {
    return left.split(right).compose(Self.lift(fn(item: A) -> (A, A) { return (item, item); }));
};

// The monoids a type has beside its own, R-375. Each is a type of its own, so a program converts into the one it means.

/// Adds, wrapping past the range, which keeps it associative.
pub const Sum := pub distinct(T: type) T requires T: Integer;
pub const Sum.combine := fn(left: Sum($T), right: Sum(T)) -> Sum(T) {
    return Sum(T).(T.(left) +% T.(right));
};
pub const Sum.empty := fn() -> Sum($T) {
    return Sum(T).(T.zero);
};
pub const Sum.commutative := Sum.combine;

/// Multiplies, wrapping past the range.
pub const Product := pub distinct(T: type) T requires T: Integer;
pub const Product.combine := fn(left: Product($T), right: Product(T)) -> Product(T) {
    return Product(T).(T.(left) *% T.(right));
};
pub const Product.empty := fn() -> Product($T) {
    return Product(T).(T.one);
};
pub const Product.commutative := Product.combine;

/// Adds and traps on overflow, so it is associative only where nothing overflows.
pub const CheckedSum := pub distinct(T: type) T requires T: Integer;
pub const CheckedSum.combine := fn(left: CheckedSum($T), right: CheckedSum(T)) -> CheckedSum(T) {
    return CheckedSum(T).(T.(left) + T.(right));
};
pub const CheckedSum.empty := fn() -> CheckedSum($T) {
    return CheckedSum(T).(T.zero);
};
pub const CheckedSum.commutative := CheckedSum.combine;

/// Multiplies and traps on overflow, so it is associative only where nothing overflows.
pub const CheckedProduct := pub distinct(T: type) T requires T: Integer;
pub const CheckedProduct.combine := fn(left: CheckedProduct($T), right: CheckedProduct(T)) -> CheckedProduct(T) {
    return CheckedProduct(T).(T.(left) * T.(right));
};
pub const CheckedProduct.empty := fn() -> CheckedProduct($T) {
    return CheckedProduct(T).(T.one);
};
pub const CheckedProduct.commutative := CheckedProduct.combine;

/// The lesser, the left one of two equals. A `Monoid` over an integer, and over any order as `?Minimum(T)`.
pub const Minimum := pub distinct(T: type) T requires T: Ordered;
pub const Minimum.combine := fn(left: Minimum($T), right: Minimum(T)) -> Minimum(T) {
    return if T.(right) < T.(left) { right } else { left };
};
pub const Minimum.empty := fn() -> Minimum($T)
requires T: Integer
{
    return Minimum(T).(T.maximum);
};
pub const Minimum.commutative := Minimum.combine;

/// The greater, the left one of two equals. A `Monoid` over an integer, and over any order as `?Maximum(T)`.
pub const Maximum := pub distinct(T: type) T requires T: Ordered;
pub const Maximum.combine := fn(left: Maximum($T), right: Maximum(T)) -> Maximum(T) {
    return if T.(right) > T.(left) { right } else { left };
};
pub const Maximum.empty := fn() -> Maximum($T)
requires T: Integer
{
    return Maximum(T).(T.minimum);
};
pub const Maximum.commutative := Maximum.combine;

/// Keeps the first. `?First(T)` is its `Monoid`.
pub const First := pub distinct(T: type) T;
pub const First.combine := fn(left: First($T), _: First(T)) -> First(T) {
    return left;
};

/// Keeps the last. `?Last(T)` is its `Monoid`.
pub const Last := pub distinct(T: type) T;
pub const Last.combine := fn(_: Last($T), right: Last(T)) -> Last(T) {
    return right;
};

pub const All := pub distinct b8;
pub const All.combine := fn(left: All, right: All) -> All {
    return All.(b8.(left) and b8.(right));
};
pub const All.empty := fn() -> All {
    return All.(true);
};
pub const All.commutative := All.combine;

pub const Any := pub distinct b8;
pub const Any.combine := fn(left: Any, right: Any) -> Any {
    return Any.(b8.(left) or b8.(right));
};
pub const Any.empty := fn() -> Any {
    return Any.(false);
};
pub const Any.commutative := Any.combine;

// The algebra of types, R-377.
// The scope of a shape may attach for it to the types of `language/core`, R-222.

pub const Option.combine := fn(left: Option($T), right: Option(T)) -> Option(T)
requires T: Semigroup
{
    let .some(a) := left else {
        return right;
    };
    let .some(b) := right else {
        return left;
    };
    return .some(a.combine(b));
};
pub const Option.empty := fn() -> Option($T)
requires T: Semigroup
{
    return .none;
};
pub const Option.pure := fn(item: $A) -> Option(A) {
    return .some(item);
};
pub const Option.bind := fn(value: Option($A), $next: fn(item: A) -> Option($B)) -> Option(B) {
    return switch value {
        case .some(item): { next(item) };
        case .none: { .none };
    };
};
pub const Option.fail := fn(A: type) -> Option(A) {
    return .none;
};
pub const Option.choice := fn(first: Option($A), second: Option(A)) -> Option(A) {
    return if first is .some(_) { first } else { second };
};
pub const Option.traverse := fn(
    items: Option($A),
    $transform: fn(item: *A) -> $F($B),
    memory: *mut arena.Arena,
) -> F(Option(B))
requires F: Applicative
{
    _ = memory;
    return switch items {
        case .some(item): { transform(&item).map(fn(mapped) Option.pure(mapped)) };
        case .none: { F.pure(Option(B).none) };
    };
};

pub const Result.pure := fn(item: $A) -> Result(A, $E) {
    return .value(item);
};
pub const Result.bind := fn(value: Result($A, $E), $next: fn(item: A) -> Result($B, E)) -> Result(B, E) {
    return switch value {
        case .value(item): { next(item) };
        case .error(failure): { .error(failure) };
    };
};
pub const Result.map_both := fn(
    value: Result($A, $E),
    $first: fn(item: A) -> $B,
    $second: fn(item: E) -> $F,
) -> Result(B, F) {
    return value.map(first).map_error(second);
};
pub const Result.traverse := fn(
    items: Result($A, $E),
    $transform: fn(item: *A) -> $F($B),
    memory: *mut arena.Arena,
) -> F(Result(B, E))
requires F: Applicative
{
    _ = memory;
    return switch items {
        case .value(item): { transform(&item).map(fn(mapped) -> Result(B, E) { return .value(mapped); }) };
        case .error(failure): { F.pure(Result(B, E).error(failure)) };
    };
};

/// By value, item by item.
pub const Array.map := fn(items: Array($A, $count), $transform: fn(item: A) -> $B) -> Array(B, count) {
    return built(Array(B, count), fn[items](index) transform(items[index]));
};
pub const Array.pure := fn(item: $A) -> Array(A, $count) {
    return built(Array(A, count), fn[item](_) item);
};
pub const Array.zip := fn(first: Array($A, $count), second: Array($B, count)) -> Array((A, B), count) {
    return built(Array((A, B), count), fn[first, second](index) (first[index], second[index]));
};
pub const Array.traverse := fn(
    items: Array($A, $count),
    $transform: fn(item: *A) -> $F($B),
    memory: *mut arena.Arena,
) -> F(Array(B, count))
requires F: Applicative
{
    return traverse(items[..], transform, memory).map(
        fn(results) {
            return built(Array(B, count), fn[results](index) results[index]);
        },
    );
};

/// One or the other, both equally good, where a `Result`'s second is a failure.
pub const Either := union(L: type, R: type) {
    left: L;
    right: R;
};

pub const Either.fold := fn(either: Either($L, $R), $on_left: fn(item: L) -> $T, $on_right: fn(item: R) -> T) -> T {
    return switch either {
        case .left(item): { on_left(item) };
        case .right(item): { on_right(item) };
    };
};

pub const Either.map_both := fn(
    either: Either($L, $R),
    $first: fn(item: L) -> $A,
    $second: fn(item: R) -> $B,
) -> Either(A, B) {
    return switch either {
        case .left(item): { .left(first(item)) };
        case .right(item): { .right(second(item)) };
    };
};

pub const Either.map := fn(either: Either($L, $R), $transform: fn(item: L) -> $A) -> Either(A, R) {
    return either.map_both(transform, fn(item) item);
};

pub const Either.map_right := fn(either: Either($L, $R), $transform: fn(item: R) -> $B) -> Either(L, B) {
    return either.map_both(fn(item) item, transform);
};

/// Goes on with a `left` and keeps a `right`.
pub const Either.pure := fn(item: $L) -> Either(L, $R) {
    return .left(item);
};
pub const Either.bind := fn(either: Either($L, $R), $next: fn(item: L) -> Either($A, R)) -> Either(A, R) {
    return switch either {
        case .left(item): { next(item) };
        case .right(item): { .right(item) };
    };
};

pub const Either.traverse := fn(
    either: Either($L, $R),
    $transform: fn(item: *L) -> $F($A),
    memory: *mut arena.Arena,
) -> F(Either(A, R))
requires F: Applicative
{
    _ = memory;
    return switch either {
        case .left(item): { transform(&item).map(fn(mapped) -> Either(A, R) { return .left(mapped); }) };
        case .right(item): { F.pure(Either(A, R).right(item)) };
    };
};

/// The constructor that adds nothing, for code generic over one.
pub const Identity := pub distinct(T: type) T;

pub const Identity.pure := fn(item: $A) -> Identity(A) {
    return Identity(A).(item);
};
pub const Identity.bind := fn(value: Identity($A), $next: fn(item: A) -> Identity($B)) -> Identity(B) {
    return next(A.(value));
};
pub const Identity.extract := fn(value: *Identity($A)) -> A {
    return A.(*value);
};
pub const Identity.extend := fn(value: *Identity($A), $transform: fn(focus: *Identity(A)) -> $B) -> Identity(B) {
    return Identity(B).(transform(value));
};

// A function that a program builds is a compile time value, R-053, so whatever makes one of others takes them as `$`.

/// The function types the distinct ones below convert from and to.
const Code := fn(A: type, B: type) -> type {
    return fn(item: A) -> B;
};
const OrderCode := fn(A: type) -> type {
    return fn(left: *A, right: *A) -> Order;
};

pub const Function := pub distinct(A: type, B: type) Code(A, B);

pub const Function.run := fn($function: Function($A, $B), item: A) -> B {
    const CODE := Code(A, B).(function);
    return CODE(item);
};
pub const Function.lift := fn($transform: fn(item: $A) -> $B) -> Function(A, B) {
    return Function(A, B).(transform);
};
pub const Function.identity := fn(A: type) -> Function(A, A) {
    return .lift(fn(item: A) -> A { return item; });
};
pub const Function.compose := fn($second: Function($B, $C), $first: Function($A, B)) -> Function(A, C) {
    return .lift(fn(item: A) -> C { return second.run(first.run(item)); });
};
pub const Function.first := fn($arrow: Function($A, $B), C: type) -> Function((A, C), (B, C)) {
    return .lift(fn(pair: (A, C)) -> (B, C) { return (arrow.run(pair.0), pair.1); });
};
pub const Function.contramap := fn($value: Function($A, $R), $transform: fn(item: $B) -> A) -> Function(B, R) {
    return .lift(fn(item: B) -> R { return value.run(transform(item)); });
};
pub const Function.map_ends := fn(
    $value: Function($A, $B),
    $before: fn(item: $C) -> A,
    $after: fn(item: B) -> $D,
) -> Function(C, D) {
    return .lift(fn(item: C) -> D { return after(value.run(before(item))); });
};

/// A function that ignores its argument: `lookups |> iter.map(types.constant(PORT_DEFAULT))`.
pub const constant := fn($value: $B) -> fn(item: $A) -> B {
    return fn(_: A) -> B { return value; };
};

/// The step of a monad as an arrow.
pub const Kleisli := pub distinct(M: fn(T: type) -> type, A: type, B: type) Code(A, M(B));

pub const Kleisli.from := fn($step: fn(item: $A) -> $M($B)) -> Kleisli(M, A, B) {
    return Kleisli(M, A, B).(step);
};
pub const Kleisli.run := fn($step: Kleisli($M, $A, $B), item: A) -> M(B) {
    const CODE := Code(A, M(B)).(step);
    return CODE(item);
};
pub const Kleisli.identity := fn(A: type) -> Kleisli($M, A, A)
requires M: Monad
{
    return .from(fn(item: A) -> M(A) { return M.pure(item); });
};
pub const Kleisli.compose := fn($second: Kleisli($M, $B, $C), $first: Kleisli(M, $A, B)) -> Kleisli(M, A, C)
requires M: Monad
{
    return .from(fn(item: A) -> M(C) { return first.run(item).bind(fn(middle) second.run(middle)); });
};
pub const Kleisli.lift := fn($transform: fn(item: $A) -> $B) -> Kleisli($M, A, B)
requires M: Monad
{
    return .from(fn(item: A) -> M(B) { return M.pure(transform(item)); });
};
pub const Kleisli.first := fn($arrow: Kleisli($M, $A, $B), C: type) -> Kleisli(M, (A, C), (B, C))
requires M: Monad
{
    return .from(
        fn(pair: (A, C)) -> M((B, C)) {
            return arrow.run(pair.0).map(fn[pair](item) (item, pair.1));
        },
    );
};

/// A lookup with the position it looks at: `extend` computes each position's value from its surroundings, as one step
/// of a cellular automaton does.
pub const Store := struct(A: type, S: type) {
    lookup: fn(position: S) -> A;
    position: S;
};

pub const Store.extract := fn(store: *Store($A, $S)) -> A {
    return store.at(store.position);
};
pub const Store.at := fn(store: *Store($A, $S), position: S) -> A {
    return (store.lookup)(position);
};
pub const Store.map := fn($store: Store($A, $S), $transform: fn(item: A) -> $B) -> Store(B, S) {
    return .{ lookup = fn(position: S) -> B { return transform(store.at(position)); }, position = store.position };
};
pub const Store.extend := fn($store: *Store($A, $S), $transform: fn(focus: *Store(A, S)) -> $B) -> Store(B, S) {
    return .{
        lookup = fn(position: S) -> B {
            let moved := Store(A, S).{ lookup = store.lookup, position };
            return transform(&moved);
        },
        position = store.position,
    };
};

/// A test of an `A`.
pub const Predicate := pub distinct(A: type) Code(*A, b8);

pub const Predicate.from := fn($holds: fn(item: *$A) -> b8) -> Predicate(A) {
    return Predicate(A).(holds);
};
pub const Predicate.holds := fn($predicate: Predicate($A), item: *A) -> b8 {
    const CODE := Code(*A, b8).(predicate);
    return CODE(item);
};
pub const Predicate.contramap := fn($value: Predicate($A), $transform: fn(item: $B) -> A) -> Predicate(B) {
    return .from(
        fn(item: *B) -> b8 {
            let mapped := transform(*item);
            return value.holds(&mapped);
        },
    );
};

/// An order of `A`s.
pub const Comparison := pub distinct(A: type) OrderCode(A);

pub const Comparison.from := fn($order: fn(left: *$A, right: *A) -> Order) -> Comparison(A) {
    return Comparison(A).(order);
};
pub const Comparison.order := fn($comparison: Comparison($A), left: *A, right: *A) -> Order {
    const CODE := OrderCode(A).(comparison);
    return CODE(left, right);
};
pub const Comparison.contramap := fn($value: Comparison($A), $transform: fn(item: $B) -> A) -> Comparison(B) {
    // Each comparison makes the keys of both sides, so a sort by it makes them O(n log n) times: `slice.sort_by_key`
    // makes each once.
    return .from(
        fn(left: *B, right: *B) -> Order {
            let mapped_left := transform(*left);
            let mapped_right := transform(*right);
            return value.order(&mapped_left, &mapped_right);
        },
    );
};

/// Asks the second order only where the first finds two equal, so orders of single fields build a lexicographic one.
pub const Comparison.combine := fn($left: Comparison($A), $right: Comparison(A)) -> Comparison(A) {
    return .from(
        fn(first: *A, second: *A) -> Order {
            let decided := left.order(first, second);
            return if decided == .equal { right.order(first, second) } else { decided };
        },
    );
};
pub const Comparison.empty := fn() -> Comparison($A) {
    return .from(fn(_: *A, _: *A) -> Order { return .equal; });
};

/// `first`, then `second`.
pub const compose := fn($second: fn(item: $B) -> $C, $first: fn(item: $A) -> B) -> fn(item: A) -> C {
    return fn(item: A) -> C { return second(first(item)); };
};

/// `types.compose(Option, Array(_, 4))(u32)` is `?u32[4]`.
pub const compose := fn($Outer: fn(T: type) -> type, $Inner: fn(T: type) -> type) -> fn(T: type) -> type {
    return fn(T: type) -> type { return Outer(Inner(T)); };
};

/// What follows from a value that cannot be: any type at all.
pub const absurd := fn(value: noreturn) -> $T {
    return value;
};

/// Two types with the same values: going there and back changes nothing, either way around.
pub const Iso := struct(A: type, B: type) {
    forward: fn(item: A) -> B;
    backward: fn(item: B) -> A;
};

pub const Iso.swap := fn(iso: Iso($A, $B)) -> Iso(B, A) {
    return .{ forward = iso.backward, backward = iso.forward };
};

/// Pairs nest either way.
pub const associate := fn(A: type, B: type, C: type) -> Iso(((A, B), C), (A, (B, C))) {
    return .{
        forward = fn(item: ((A, B), C)) -> (A, (B, C)) { return (item.0.0, (item.0.1, item.1)); },
        backward = fn(item: (A, (B, C))) -> ((A, B), C) { return ((item.0, item.1.0), item.1.1); },
    };
};

/// A pair with a choice is a choice of pairs.
pub const distribute := fn(A: type, B: type, C: type) -> Iso((A, Either(B, C)), Either((A, B), (A, C))) {
    return .{
        forward = fn(item: (A, Either(B, C))) -> Either((A, B), (A, C)) {
            return switch item.1 {
                case .left(value): { .left((item.0, value)) };
                case .right(value): { .right((item.0, value)) };
            };
        },
        backward = fn(item: Either((A, B), (A, C))) -> (A, Either(B, C)) {
            return switch item {
                case .left(pair): { (pair.0, .left(pair.1)) };
                case .right(pair): { (pair.0, .right(pair.1)) };
            };
        },
    };
};

/// A pair with nothing is its other half.
pub const unit_left := fn(A: type) -> Iso((void, A), A) {
    return .{
        forward = fn(item: (void, A)) -> A { return item.1; },
        backward = fn(item: A) -> (void, A) { return (.{}, item); },
    };
};
