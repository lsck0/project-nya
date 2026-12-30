//! The debug form of any value, `{x:?}`, written through reflection, R-209, with no code written for its type.
//!
//! A value of a type tagged `#secret`, and a field tagged so, prints as `<redacted>` wherever it stands, so a debug line cannot leak
//! what a crash report does not render, R-208. A pointer prints its type and address and is never followed, since a
//! print must not fault and a list through pointers may have no end.
scope value;

const error := scope "std/error";
const io := scope "std/io";
const meta := scope "std/meta";
const text := scope "std/text";
const .{ secret } := scope "std/text";

pub const REDACTED := "<redacted>";

/// The limit of no string cut, `u64.maximum`.
const STRING_BYTES_UNLIMITED: u64 = 18446744073709551615;

/// How much of a value is written. What is left out leaves a mark, `...` or how many elements more there are.
pub const Limits := struct {
    /// Of each array and slice.
    elements: u64 = 16;
    /// Of values inside values.
    depth: u64 = 8;
    /// Of each string; a longer one is cut at a whole character, and says how many bytes it leaves out. Unlimited unless set.
    string_bytes: u64 = STRING_BYTES_UNLIMITED;
};

pub const debug_write := fn(out: *mut io.Writer, item: *$T, limits: Limits = .{}) -> Result(void, error.Error) {
    if meta.tag_find(T, secret) is .some(_) {
        return out.write(REDACTED);
    } else if T == String {
        return quoted_write(out, *item, limits.string_bytes);
    } else if T == char {
        out.write('\'')!;
        escaped_write(out, *item, '\'')!;
        return out.write('\'');
    } else if meta.generic(T) == Slice {
        return elements_write(out, item, limits);
    } else if meta.generic(T) == meta.Locals {
        return locals_write(out, &item.values, limits);
    }
    return switch meta.kind(T) {
        case .struct: { fields_write(out, item, limits) };
        case .tuple: { tuple_write(out, item, limits) };
        case .union: { variant_write(out, item, limits) };
        case .enum: { enum_write(out, item) };
        case .array: { elements_write(out, item, limits) };
        case .distinct: { distinct_write(out, item, meta.part_types(T)[0], limits) };
        case .pointer: { pointer_write(out, *item) };
        // A number, a boolean or a vector writes itself, as in a hole with no options.
        case _: { item.format(out, .{}) };
    };
};

/// A type's name with its arguments and without the scopes in front of either, `Bag(Item)` for `main.Bag(main.Item)`.
pub const type_name_write := fn(out: *mut io.Writer, T: type) -> Result(void, error.Error) {
    let name := meta.type_info(T).name;
    let bytes := name.bytes();
    let mut word: u64 = 0;
    for at in 0 .. bytes.count {
        let byte := bytes[at];
        if text.is_letter_or_digit(byte) or byte == '_' or byte >= 0x80 {
            continue;
        }
        // A word before a dot is a scope, unless it is the whole part of a number.
        let is_scope := byte == '.' and at > word and not text.is_digit(bytes[word]);
        if not is_scope {
            out.write(name[word ..= at])!;
        }
        word = at + 1;
    }
    out.write(name[word..])!;
};

const quoted_write := fn(out: *mut io.Writer, content: String, bytes_max: u64) -> Result(void, error.Error) {
    let shown := text.truncate(content, bytes_max);
    out.write('"')!;
    // What needs no spelling is written as one run, from `run_start` to the character that does.
    let mut run_start: u64 = 0;
    let mut at: u64 = 0;
    for character in shown {
        let scalar := character.value();
        let size := text.encoded_count(scalar);
        if not text.is_unprintable(scalar) and character != '"' and character != '\\' {
            at += size;
            continue;
        }
        if at > run_start {
            out.write(shown[run_start .. at])!;
        }
        escaped_write(out, character, '"')!;
        at += size;
        run_start = at;
    }
    if at > run_start {
        out.write(shown[run_start .. at])!;
    }
    out.write('"')!;
    if shown.count < content.count {
        out.write("... ")!;
        (content.count - shown.count).format(out, .{})!;
        out.write(" more bytes")!;
    }
};

/// `character` as a literal between two of `quote` spells it, R-106.
const escaped_write := fn(out: *mut io.Writer, character: char, quote_mark: char) -> Result(void, error.Error) {
    let scalar := character.value();
    if character == quote_mark or character == '\\' {
        out.write('\\')!;
        return out.write(character);
    }
    return switch character {
        case '\n': { out.write("\\n") };
        case '\t': { out.write("\\t") };
        case '\0': { out.write("\\0") };
        case _: {
            if not text.is_unprintable(scalar) {
                return out.write(character);
            }
            out.write("\\u{")!;
            scalar.format(out, .{ form = .hexadecimal })!;
            out.write('}')
        };
    };
};

const fields_write := fn(out: *mut io.Writer, item: *$T, limits: Limits) -> Result(void, error.Error) {
    // A struct written in place has no name, R-213.
    if not meta.is_structural(T) {
        type_name_write(out, T)!;
    }
    if meta.fields(T).count == 0 {
        return out.write(".{}");
    }
    if limits.depth == 0 {
        return out.write(".{ ... }");
    }
    out.write(".{ ")!;
    let mut is_first: b8 = true;
    unroll for field in meta.fields(T) {
        if not is_first {
            out.write(", ")!;
        }
        is_first = false;
        out.write(field.name)!;
        out.write(" = ")!;
        part_write(out, item, field, limits)!;
    }
    out.write(" }")!;
};

const part_write := fn(
    out: *mut io.Writer,
    item: *$T,
    $field: meta.FieldInfo,
    limits: Limits,
) -> Result(void, error.Error) {
    if meta.tag_find(field, secret) is .some(_) {
        return out.write(REDACTED);
    }
    let part := meta.field_get(*item, field);
    return debug_write(out, &part, limits.inner());
};

const tuple_write := fn(out: *mut io.Writer, item: *$T, limits: Limits) -> Result(void, error.Error) {
    if limits.depth == 0 {
        return out.write("(...)");
    }
    out.write('(')!;
    let mut is_first: b8 = true;
    unroll for field in meta.fields(T) {
        if not is_first {
            out.write(", ")!;
        }
        is_first = false;
        part_write(out, item, field, limits)!;
    }
    out.write(')')!;
};

/// `.name` or `.name(payload)`, of the live variant alone.
const variant_write := fn(out: *mut io.Writer, item: *$T, limits: Limits) -> Result(void, error.Error) {
    let live := meta.enum_value(meta.variant(*item));
    out.write('.')!;
    out.write(meta.type_info(T).variants[live].name)!;
    unroll for variant in meta.variants(T) {
        if variant.type != void {
            if let .some(payload) := meta.variant_get(item, variant) {
                out.write('(')!;
                if meta.tag_find(variant, secret) is .some(_) {
                    out.write(REDACTED)!;
                } else if limits.depth == 0 {
                    out.write("...")!;
                } else {
                    debug_write(out, payload, limits.inner())!;
                }
                return out.write(')');
            }
        }
    }
};

/// `.name`, or `Type.(number)` for a value of an open enum that has no name.
const enum_write := fn(out: *mut io.Writer, item: *$E) -> Result(void, error.Error) {
    let values := meta.values(E);
    for index in 0 .. values.count {
        if values[index] == *item {
            out.write('.')!;
            return out.write(meta.type_info(E).variants[index].name);
        }
    }
    type_name_write(out, E)!;
    out.write(".(")!;
    meta.enum_value(*item).format(out, .{})!;
    out.write(')')!;
};

/// An array or a slice. Each element is read by value, since a `b1` has no address.
const elements_write := fn(out: *mut io.Writer, items: *$T, limits: Limits) -> Result(void, error.Error) {
    if items.count == 0 {
        return out.write(".{}");
    }
    if limits.depth == 0 {
        return out.write(".{ ... }");
    }
    out.write(".{ ")!;
    let count: u64 = items.count;
    let shown := if count < limits.elements { count } else { limits.elements };
    for index in 0 .. shown {
        if index > 0 {
            out.write(", ")!;
        }
        let element := (*items)[index];
        debug_write(out, &element, limits.inner())!;
    }
    if shown < count {
        if shown > 0 {
            out.write(", ")!;
        }
        out.write("... ")!;
        (count - shown).format(out, .{})!;
        out.write(" more")!;
    }
    out.write(" }")!;
};

const distinct_write := fn(out: *mut io.Writer, item: *$T, Base: type, limits: Limits) -> Result(void, error.Error) {
    type_name_write(out, T)!;
    out.write(".(")!;
    let base := Base.(*item);
    debug_write(out, &base, limits)!;
    out.write(')')!;
};

const pointer_write := fn(out: *mut io.Writer, pointer: $P) -> Result(void, error.Error) {
    type_name_write(out, P)!;
    out.write(" at 0x")!;
    meta.address(pointer).format(out, .{ form = .hexadecimal })!;
};

/// `name: Type = value` for each local, R-161. `values` holds one field per local.
const locals_write := fn(out: *mut io.Writer, values: *$T, limits: Limits) -> Result(void, error.Error) {
    if limits.depth == 0 {
        return out.write("...");
    }
    let mut is_first: b8 = true;
    unroll for local in meta.fields(T) {
        if not is_first {
            out.write(", ")!;
        }
        is_first = false;
        out.write(local.name)!;
        out.write(": ")!;
        type_name_write(out, local.type)!;
        out.write(" = ")!;
        let held := meta.field_get(*values, local);
        debug_write(out, &held, limits.inner())!;
    }
};

const Limits.inner := fn(limits: Limits) -> Limits
requires limits.depth > 0
{
    return .{ elements = limits.elements, depth = limits.depth - 1, string_bytes = limits.string_bytes };
};
