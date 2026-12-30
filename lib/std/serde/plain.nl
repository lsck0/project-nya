//! Any plain value as the fewest bytes, for messages both ends know the type of: a command, an event, a greeting. Both
//! run the same build, which they make sure of first, so no name and no schema goes with it. What a program keeps or
//! another program reads is `.ns` instead.
//!
//! Reading trusts nothing and never traps on what it reads. It refuses whatever `T` would refuse: a number out of
//! range, a value no enum names, a `requires` that does not hold, text that is no UTF-8, a `char` that is none, a float
//! that is not finite. Every value has one encoding and any other is refused, so equal messages are equal bytes.
scope plain;

const arena := scope "std/arena";
const convert := scope "std/convert";
const flags := scope "std/flags";
const iter := scope "std/iter";
const memory := scope "std/memory";
const meta := scope "std/meta";
const indices := scope "std/index";
const text := scope "std/text";
const wire := scope "std/wire";

const .{ part_secrecy, secrecy_of, text_capacity, types_of } := scope "std/serde/type";

/// How deep a value may nest through lists.
const DEPTH_MAX := 32;

/// What becomes of a type that holds something tagged `#secret`. A message goes out as it is, so the call that means to
/// send one says so.
pub const Secrets := enum u8 {
    /// It does not compile.
    refused;
    sent;
};

pub const WriteError := union {
    /// A NaN or an infinity, which the other side would refuse with all of the message.
    not_finite;
};

pub const ReadError := union {
    /// No `T`, or not as `plain_write` writes it.
    malformed;
    /// Its texts and lists need more than `memory_max`.
    too_large;
    out_of_memory;
};

/// Whether `T` has such bytes: values, text and lists of them. A pointer, a handle or a container has none, and neither
/// has an `@opaque` type, which its own module alone makes: a stranger's bytes would otherwise be a proof of whatever
/// such a type stands for.
///
/// Whether it holds a secret is asked again of every part. `secrecy_of` does not look into a type that the other formats
/// write as a text or as another type, and here its fields go out one by one.
pub const is_plain := fn(T: type, secrets: Secrets = .refused) -> b8
limit depth DEPTH_MAX
{
    if secrets == .refused and secrecy_of(T) != .open {
        return false;
    } else if T == String or T == char or meta.generic(T) == flags.Flags or meta.generic(T) == text.Fixed {
        return true;
    } else if T == b1 or (has_niche(T) and meta.generic(T) != indices.Index) {
        // What declares a niche names something of this process, a socket or a slot, but for a plain index.
        return false;
    } else if meta.generic(T) == Slice {
        // Items without bytes would let nine bytes claim any number of them.
        return is_plain(T.Item, secrets) and bytes_min(T.Item) > 0;
    }
    // `convert.checked` makes these two from a form without the clause, and for an array or a union none is read here.
    let is_made := meta.kind(T) is .struct or meta.kind(T) is .distinct;
    if meta.clause(T).count > 0 and not is_made {
        return false;
    }
    return switch meta.kind(T) {
        case .struct, .tuple: {
            let mut all := meta.kind(T) is .tuple or convert.has_parts(T);
            unroll for field in meta.fields(T) {
                let is_open := secrets == .sent or part_secrecy(field) == .open;
                all = all and is_open and is_plain(field.type, secrets);
            }
            all
        };
        case .union: {
            // One of C's says nowhere which variant it holds.
            let mut all := not (meta.marks(T) |> iter.any(fn(mark) mark.name == "c_union" or mark.name == "opaque"));
            unroll for variant in meta.variants(T) {
                let is_open := secrets == .sent or part_secrecy(variant) == .open;
                all = all and is_open and (variant.type == void or is_plain(variant.type, secrets));
            }
            all
        };
        case .array, .distinct, .vector: { is_plain(meta.part_types(T)[0], secrets) };
        case .integer, .enum: { meta.size_of(T) <= 8 };
        case .float, .boolean: { true };
        case _: { false };
    };
};

/// What the error at a call says of a `T` that is not plain.
const plain_help := fn(T: type) -> String {
    for Part in types_of(T).types {
        let help := convert.union_help(*Part);
        if help != "" {
            return help;
        }
    }
    return "a message holds values, text and lists of them: no pointer, no handle, no `@opaque` type and no secret";
};

const has_niche := fn(T: type) -> b8 {
    return meta.marks(T) |> iter.any(fn(mark) mark.name == "niche");
};

/// The fewest bytes a value of `T` takes, as far as it matters: 0 only for a type without anything in it.
const bytes_min := fn(T: type) -> u64
limit depth DEPTH_MAX
{
    if T == String or T == char or meta.generic(T) == Slice or meta.generic(T) == text.Fixed {
        return 1;
    }
    return switch meta.kind(T) {
        case .struct, .tuple: {
            let mut count: u64 = 0;
            unroll for field in meta.fields(T) {
                count += bytes_min(field.type);
            }
            count
        };
        case .array: { T.count * bytes_min(meta.part_types(T)[0]) };
        case .distinct: { bytes_min(meta.part_types(T)[0]) };
        case _: { 1 };
    };
};

/// The most bytes a value of `T` takes, `.none` for one that holds a `String` or a list, which no type bounds.
pub const plain_bytes_max := fn(T: type) -> ?u64
requires meta.require(is_plain(T, .sent), plain_help(T))
limit depth DEPTH_MAX
{
    if T == String or meta.generic(T) == Slice {
        return .none;
    } else if T == char or meta.generic(T) == flags.Flags {
        return .some(wire.VARINT_BYTES_MAX);
    } else if meta.generic(T) == text.Fixed {
        return .some(wire.VARINT_BYTES_MAX + text_capacity(T));
    }
    switch meta.kind(T) {
        case .struct, .tuple: {
            let mut count: u64 = 0;
            unroll for field in meta.fields(T) {
                count += plain_bytes_max(field.type)?;
            }
            return .some(count);
        };
        case .union: {
            let mut longest: u64 = 0;
            unroll for variant in meta.variants(T) {
                if variant.type != void {
                    let count := plain_bytes_max(variant.type)?;
                    longest = if count > longest { count } else { longest };
                }
            }
            return .some(wire.VARINT_BYTES_MAX + longest);
        };
        case .array, .vector: { return .some(T.count * plain_bytes_max(meta.part_types(T)[0])?); };
        case .distinct: { return plain_bytes_max(meta.part_types(T)[0]); };
        case .float: { return .some(1 + meta.size_of(T)); };
        case .boolean: { return .some(1); };
        // The sign takes a bit more, and a byte holds seven.
        case .integer, .enum: { return .some((meta.size_of(T) * 8 + 7) / 7); };
        case _: { return .none; };
    }
};

/// What does not fit `out` shows in `out.written()`, as always. After an error `out` holds part of the value.
pub const plain_write := fn(out: *mut wire.Writer, item: *$T, $secrets: Secrets = .refused) -> Result(void, WriteError)
requires meta.require(is_plain(T, secrets), plain_help(T))
{
    value_write(out, item)!;
};

const value_write := fn(out: *mut wire.Writer, item: *$T) -> Result(void, WriteError)
limit depth DEPTH_MAX
{
    if T == String {
        out.block(item.bytes());
        return .value(.{});
    } else if meta.generic(T) == text.Fixed {
        out.block(item.view().bytes());
        return .value(.{});
    } else if T == char {
        out.unsigned(u64.(item.value()));
        return .value(.{});
    } else if meta.generic(T) == Slice {
        out.unsigned(item.count);
        for part in *item {
            value_write(out, part)!;
        }
        return .value(.{});
    } else if meta.generic(T) == flags.Flags {
        out.unsigned(convert.exact(u64, item.word));
        return .value(.{});
    }
    switch meta.kind(T) {
        case .struct, .tuple: {
            unroll for field in meta.fields(T) {
                let part := meta.field_get(*item, field);
                value_write(out, &part)!;
            }
        };
        case .array, .vector: {
            for index in 0 .. T.count {
                let part := (*item)[index];
                value_write(out, &part)!;
            }
        };
        case .distinct: {
            let base := meta.part_types(T)[0].(*item);
            value_write(out, &base)!;
        };
        case .union: {
            out.unsigned(convert.exact(u64, meta.enum_value(meta.variant(*item))));
            unroll for variant in meta.variants(T) {
                if variant.type != void {
                    if let .some(payload) := meta.variant_get(item, variant) {
                        value_write(out, payload)!;
                    }
                }
            }
        };
        case .float: { float_write(out, *item)!; };
        // A `u64` goes out as the `s64` of the same bits.
        case .integer: { out.signed(convert.truncate(s64, *item)); };
        case .boolean: { out.byte(if *item { 1 } else { 0 }); };
        case .enum: { out.signed(convert.truncate(s64, meta.enum_value(*item))); };
        case _: {};
    }
    return .value(.{});
};

/// A zero, which most are, takes one byte and any other float its own size and one more.
const float_write := fn(out: *mut wire.Writer, item: $F) -> Result(void, WriteError)
requires F: Float
{
    if not is_finite(item) {
        return .error(.not_finite);
    }
    let bits := convert.bits(item);
    out.byte(if bits == 0 { 0 } else { 1 });
    if bits != 0 {
        out.fixed(bits);
    }
    return .value(.{});
};

const is_finite := fn(item: $F) -> b8 {
    return item == item and item - item == 0.0;
};

/// Texts and lists are copied into `into`, `memory_max` bytes of it at most besides what aligns them, since a short
/// message can stand for a long value. After an error nothing of it is taken. The caller asks `reader.finish()` when
/// nothing may follow.
pub const plain_read := fn(
    T: type,
    reader: *mut wire.Reader,
    into: *mut arena.Arena,
    $secrets: Secrets = .refused,
    memory_max: u64 = memory.MEBIBYTE,
) -> Result(T, ReadError)
requires meta.require(is_plain(T, secrets), plain_help(T))
{
    let mark := into.scope_begin();
    defer(.error) into.scope_end(mark);
    let mut reading: Reading = .{ reader, into, left = memory_max };
    return .value(value_read(T, &mut reading)!);
};

const Reading := struct {
    reader: *mut wire.Reader;
    into: *mut arena.Arena;
    /// Bytes the value may still take of `into`.
    left: u64;
};

/// Room for `count` items, taken off what is left before it is reserved.
const Reading.room := fn(reading: *mut Reading, Item: type, count: u64) -> Result(Slice(*mut Item), ReadError) {
    if meta.size_of(Item) > 0 and count > reading.left / meta.size_of(Item) {
        return .error(.too_large);
    }
    reading.left -= count * meta.size_of(Item);
    return .value(reading.into.push_uninitialized(Item, count)!);
};

/// A reader gives zeroes once it is broken, and a zero may be a value, so this is the one place that asks.
const value_read := fn(T: type, reading: *mut Reading) -> Result(T, ReadError)
limit depth DEPTH_MAX
{
    let item := value_take(T, reading)!;
    return if reading.reader.is_broken { .error(.malformed) } else { .value(item) };
};

const value_take := fn(T: type, reading: *mut Reading) -> Result(T, ReadError)
limit depth DEPTH_MAX
{
    let reader := reading.reader;
    if T == String {
        return text_read(reading);
    } else if meta.generic(T) == text.Fixed {
        // It stands in the value itself, so nothing of `into` is taken.
        let bytes := reader.block(text_capacity(T));
        if reader.is_broken {
            return .error(.malformed);
        }
        let words := text.from_utf8(bytes).or_error(.malformed)!;
        return T.parse(words).or_error(.malformed);
    } else if T == char {
        let scalar := convert.checked(u32, reader.unsigned()).or_error(.malformed)!;
        return char.from(scalar).or_error(.malformed);
    } else if meta.generic(T) == Slice {
        return list_read(T, reading);
    } else if meta.generic(T) == flags.Flags {
        let word := convert.checked(meta.argument_types(T)[1], reader.unsigned()).or_error(.malformed)!;
        return if (word & ~T.all.word) != 0 { .error(.malformed) } else { .value(.{ word }) };
    }
    switch meta.kind(T) {
        case .struct: {
            let mut parts := meta.unwritten(convert.Parts(T));
            unroll for field in meta.fields(convert.Parts(T)) {
                meta.field_set(&mut parts, field, value_read(field.type, reading)!);
            }
            return convert.checked(T, parts).or_error(.malformed);
        };
        case .tuple: {
            let mut parts := meta.unwritten(T);
            unroll for field in meta.fields(T) {
                meta.field_set(&mut parts, field, value_read(field.type, reading)!);
            }
            return .value(parts);
        };
        case .array, .vector: {
            let mut items := meta.unwritten(T);
            for index in 0 .. T.count {
                items[index] = value_read(meta.part_types(T)[0], reading)!;
            }
            return .value(items);
        };
        case .distinct: {
            let base := value_read(meta.part_types(T)[0], reading)!;
            return convert.checked(T, base).or_error(.malformed);
        };
        case .union: { return union_read(T, reading); };
        case .float: { return float_read(T, reader).or_error(.malformed); };
        case .integer: { return integer_read(T, reader).or_error(.malformed); };
        case .boolean: { return .value(reader.bounded(1) == 1); };
        case .enum: {
            let number := integer_read(meta.part_types(T)[0], reader).or_error(.malformed)!;
            return T.from_value(number).or_error(.malformed);
        };
        case _: { unreachable("`is_plain` lets no other kind in"); };
    }
};

const text_read := fn(reading: *mut Reading) -> Result(String, ReadError) {
    let bytes := reading.reader.block(reading.reader.rest_count());
    if reading.reader.is_broken or text.utf8_unexpected(bytes) is .some(_) {
        return .error(.malformed);
    }
    let copied := reading.room(u8, bytes.count)!;
    memory.copy(copied, bytes);
    return .value(.{ start = copied.start, count = copied.count });
};

const list_read := fn(T: type, reading: *mut Reading) -> Result(T, ReadError)
limit depth DEPTH_MAX
{
    // Every item takes a byte at least, so more of them than bytes left is a forged count.
    let count := reading.reader.bounded(reading.reader.rest_count());
    if reading.reader.is_broken {
        return .error(.malformed);
    }
    let items := reading.room(T.Item, count)!;
    for index in 0 .. count {
        items[index] = value_read(T.Item, reading)!;
    }
    return .value(items);
};

const union_read := fn(T: type, reading: *mut Reading) -> Result(T, ReadError)
limit depth DEPTH_MAX
{
    let which := reading.reader.unsigned();
    if reading.reader.is_broken {
        return .error(.malformed);
    }
    // `meta.Variant(T)` numbers them in this order, and the writer goes by it.
    unroll for (index, variant) in meta.variants(T) |> iter.enumerate() {
        if which == index {
            // One with a clause, which this would trap on, is not plain.
            return .value(
                if variant.type == void {
                    meta.variant_make(T, variant, .{})
                } else {
                    meta.variant_make(T, variant, value_read(variant.type, reading)!)
                },
            );
        }
    }
    return .error(.malformed);
};

/// Eight bytes came as the `s64` of the same bits, so every one of them is a value.
const integer_read := fn(T: type, reader: *mut wire.Reader) -> ?T {
    let number := reader.signed();
    return if meta.size_of(T) == 8 { .some(convert.truncate(T, number)) } else { convert.checked(T, number) };
};

const float_read := fn(F: type, reader: *mut wire.Reader) -> ?F {
    if reader.bounded(1) == 0 {
        return .some(0.0);
    }
    let bits := reader.fixed(F.Bits);
    let item := convert.from_bits(F, bits);
    // A zero that says it is none has a shorter form.
    return if bits != 0 and is_finite(item) { .some(item) } else { .none };
};

/// Whether a copy of a `T` is more than its bytes: it holds a text or a list, which `plain_copy` copies again.
const has_parts_to_copy := fn(T: type) -> b8
limit depth DEPTH_MAX
{
    if T == String or meta.generic(T) == Slice {
        return true;
    } else if T == char or meta.generic(T) == flags.Flags or meta.generic(T) == text.Fixed {
        return false;
    }
    return switch meta.kind(T) {
        case .struct, .tuple: {
            let mut has := false;
            unroll for field in meta.fields(T) {
                has = has or has_parts_to_copy(field.type);
            }
            has
        };
        case .union: {
            let mut has := false;
            unroll for variant in meta.variants(T) {
                has = has or (variant.type != void and has_parts_to_copy(variant.type));
            }
            has
        };
        case .array, .distinct, .vector: { has_parts_to_copy(meta.part_types(T)[0]) };
        case _: { false };
    };
};

/// `item` with its texts and lists copied into `into`, so it outlives what it came from.
pub const plain_copy := fn(item: *$T, into: *mut arena.Arena) -> Result(T, arena.OutOfMemory)
requires meta.require(is_plain(T, .sent), plain_help(T))
limit depth DEPTH_MAX
{
    if T == String {
        return arena.print(into, *item);
    } else if meta.generic(T) == Slice {
        let items := into.push_uninitialized(T.Item, item.count)!;
        if not has_parts_to_copy(T.Item) {
            memory.copy(items, *item);
            return .value(items);
        }
        for index in 0 .. item.count {
            items[index] = plain_copy(&(*item)[index], into)!;
        }
        return .value(items);
    } else if not has_parts_to_copy(T) {
        // Plain bytes all the way down: one copy.
        return .value(*item);
    }
    let mut copied := *item;
    switch meta.kind(T) {
        case .struct, .tuple: {
            unroll for field in meta.fields(T) {
                let part := meta.field_get(*item, field);
                meta.field_set(&mut copied, field, plain_copy(&part, into)!);
            }
        };
        case .array: {
            for index in 0 .. T.count {
                copied[index] = plain_copy(&(*item)[index], into)!;
            }
        };
        case .distinct: {
            let base := meta.part_types(T)[0].(*item);
            copied = T.(plain_copy(&base, into)!);
        };
        case .union: {
            unroll for variant in meta.variants(T) {
                if variant.type != void {
                    if let .some(payload) := meta.variant_get(item, variant) {
                        copied = meta.variant_make(T, variant, plain_copy(payload, into)!);
                    }
                }
            }
        };
        case _: {};
    }
    return .value(copied);
};
