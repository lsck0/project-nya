//! What a type looks like as JSON, worked out from its declaration while compiling: what `std/http/openapi` writes down.
scope schema;

const convert := scope "std/convert";
const iter := scope "std/iter";
const list := scope "std/list";
const map := scope "std/map";
const meta := scope "std/meta";
const set := scope "std/set";
const text := scope "std/text";
const .{ secret } := scope "std/text";
const time := scope "std/time";
const validate := scope "std/validate";

/// Structs inside structs. Past it a type is described as any value.
pub const DEPTH_MAX: u32 = 32;

pub const Property := struct {
    name: String;
    /// The field's doc comment.
    documentation: String;
    schema: *Schema;
    /// False for a `?T` and for a field with a default.
    is_required: b8;
    /// Tagged `#secret`: a client sends it, and a tool masks it.
    is_secret: b8;
    /// What `#validate.Field` states of it.
    rules: validate.Field;
};

pub const Alternative := struct {
    name: String;
    /// `.none` for a variant without a payload, written as its name alone.
    schema: ?*Schema;
    is_secret: b8;
    rules: validate.Field;
};

pub const Schema := union {
    /// Anything, for a type whose JSON its declaration does not tell.
    any;
    boolean;
    integer: struct { bits: u32; is_signed: b8; };
    number: struct { bits: u32; };
    string: struct { format: String; };
    list: struct { item: *Schema; count: ?u64; is_unique: b8; };
    /// Any names, each with a value of one kind.
    dictionary: *Schema;
    nullable: *Schema;
    /// An enum's names.
    choice: Slice(*String);
    /// A union, one of its variants as the only field.
    alternative: struct { symbol: String; name: String; variants: Slice(*Alternative); };
    /// `symbol` is the type's own and unique, with `_` for a byte a document's name may not hold, `name` its last word.
    record: struct { symbol: String; name: String; documentation: String; properties: Slice(*Property); };
    /// The symbol of a type that stands further out in the same schema, for one that holds itself.
    reference: String;
};

/// One field as a client sees it, of a record or of a query.
pub const property := fn(field: meta.FieldInfo, described: *Schema) -> Property {
    return .{
        name = field.name,
        documentation = meta.documentation(field),
        schema = described,
        is_required = meta.generic(field.type) != Option and meta.field_default(field) is .none,
        is_secret = meta.tag_find(field, secret) is .some(_) or meta.tag_find(field.type, secret) is .some(_),
        rules = validate.rules_of(field),
    };
};

/// Compile time: the schema of `T`.
pub const of := fn(T: type) -> *Schema {
    return kept(describe(T, .{}));
};

const describe := fn(T: type, above: Slice(*type)) -> Schema
limit depth DEPTH_MAX + 1
{
    if above |> iter.any(fn(outer) *outer == T) {
        return .reference(symbol_of(T));
    }
    if above.count == DEPTH_MAX {
        return .any;
    }
    let mut inside := list.DynamicArray(type).create(meta.arena());
    for outer in above {
        push(&mut inside, *outer);
    }
    push(&mut inside, T);

    if T == String or T == text.Buffer or meta.generic(T) == text.Fixed {
        return .string(.{ format = "" });
    }
    if T == time.Instant {
        return .string(.{ format = "date-time" });
    }
    if T == time.Date {
        return .string(.{ format = "date" });
    }
    if T == b8 {
        return .boolean;
    }
    if meta.generic(T) == Option {
        return .nullable(kept(describe(meta.argument_types(T)[0], above)));
    }
    let generic := meta.generic(T);
    if generic == Slice or generic == list.DynamicArray or generic == list.Fixed {
        return .list(.{ item = kept(describe(meta.element_of(T), above)), count = .none, is_unique = false });
    }
    // JSON has a map without values as the list of its keys.
    if generic == set.Set or (generic == map.Map and meta.argument_types(T)[1] == void) {
        return .list(.{ item = kept(describe(meta.argument_types(T)[0], above)), count = .none, is_unique = true });
    }
    if generic == map.Map {
        return .dictionary(kept(describe(meta.argument_types(T)[1], above)));
    }
    let bits := convert.exact(u32, meta.size_of(T) * 8);
    return switch meta.kind(T) {
        case .integer: { .integer(.{ bits, is_signed = meta.type_info(T).name[0 .. 1] == "s" }) };
        case .float: { .number(.{ bits }) };
        case .array: {
            let item := kept(describe(meta.part_types(T)[0], above));
            .list(.{ item, count = .some(meta.size_of(T) / meta.size_of(meta.part_types(T)[0])), is_unique = false })
        };
        case .distinct: { describe(meta.part_types(T)[0], above) };
        case .pointer: { describe(meta.element_of(T), above) };
        case .enum: { .choice(names_of(T)) };
        case .union: { .alternative(
            .{ symbol = symbol_of(T), name = short_name(T), variants = variants_of(T, inside.items) },
        ) };
        case .struct: {
            let properties := properties_of(T, inside.items);
            .record(.{ symbol = symbol_of(T), name = short_name(T), documentation = meta.documentation(T), properties })
        };
        case _: { .any };
    };
};

const names_of := fn(E: type) -> Slice(*String) {
    let mut names := list.DynamicArray(String).create(meta.arena());
    for value in meta.values(E) {
        push(&mut names, text_kept(f"{*value:?}"[1..]));
    }
    return names.items;
};

const variants_of := fn(U: type, above: Slice(*type)) -> Slice(*Alternative)
limit depth DEPTH_MAX + 1
{
    let mut variants := list.DynamicArray(Alternative).create(meta.arena());
    for variant in meta.variants(U) {
        let described: ?*Schema = if variant.type == void { .none } else { .some(kept(describe(variant.type, above))) };
        let is_secret := meta.tag_find(variant, secret) is .some(_);
        let rules := validate.rules_of(variant);
        push(&mut variants, .{ name = variant.name, schema = described, is_secret, rules });
    }
    return variants.items;
};

const properties_of := fn(S: type, above: Slice(*type)) -> Slice(*Property)
limit depth DEPTH_MAX + 1
{
    let mut properties := list.DynamicArray(Property).create(meta.arena());
    for field in meta.fields(S) {
        push(&mut properties, property(field, kept(describe(field.type, above))));
    }
    return properties.items;
};

const symbol_of := fn(T: type) -> String {
    let mut symbol := text.Buffer.create(meta.arena());
    for character in meta.type_info(T).name {
        let is_plain := text.is_letter_or_digit(character.value()) or character == '.';
        if symbol.write(if is_plain { character } else { '_' }) is .error(_) {
            meta.trap(.out_of_memory, "no memory to describe a type");
        }
    }
    return symbol.view();
};

/// The last word of the type's symbol, `RoomNew` of `rooms.RoomNew`, as a generated client calls it.
const short_name := fn(T: type) -> String {
    let symbol := meta.type_info(T).name;
    let mut start: u64 = 0;
    for (index, byte) in symbol.bytes() |> iter.enumerate() {
        if *byte == '(' {
            break;
        }
        if *byte == '.' {
            start = index + 1;
        }
    }
    return symbol[start..];
};

const kept := fn(described: Schema) -> *Schema {
    let .value(pushed) := meta.arena().push(Schema) else {
        meta.trap(.out_of_memory, "no memory to describe a type");
    };
    *pushed = described;
    return pushed;
};

const text_kept := fn(source: String) -> String {
    let .value(copied) := source.copy(meta.arena()) else {
        meta.trap(.out_of_memory, "no memory to describe a type");
    };
    return copied;
};

const push := fn(items: *mut $T[], item: T) {
    if items.push(item) is .error(_) {
        meta.trap(.out_of_memory, "no memory to describe a type");
    }
};
