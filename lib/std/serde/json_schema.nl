//! The JSON Schema of a type, for editors and for peers written in other languages.
scope json_schema;

const .{ iter, list, meta, text } := scope "std";

const .{ Error, Stopped, output_restore, CALLS_MAX } := scope "std/serde/input";
const .{ Absent, JsonWriter } := scope "std/serde/json";
const .{
    Serializable,
    Shape,
    array_count,
    element_of,
    can_be_ambiguous,
    default_of,
    enum_names,
    kept,
    part_secrecy,
    shape_of,
    text_capacity,
    type_words,
    types_of,
} := scope "std/serde/type";
const .{ root_type } := scope "std/serde/nc_value";
const .{ Container, has_json_keys } := scope "std/serde/walk";

/// Writes the JSON Schema, draft 2020-12, of what `json_write` writes and `json_parse` takes for `T`, for an editor or
/// a peer in another language. A type's and a field's `///` lines are its descriptions. An error leaves `out` as it was.
pub const json_schema_write := fn(T: type, out: *mut text.Buffer, options: SchemaOptions = .{}) -> Result(void, Error)
requires T: Serializable and has_json_keys(T)
{
    let before := *out;
    let mut writer: JsonWriter = .{
        input = .{ memory = context.temporary },
        out,
        options = .{ pretty = options.pretty, absent = options.absent },
    };
    if let .error(stopped) := type_schemas_write(T, options.is_object, &mut writer) {
        output_restore(out, before);
        return .error(writer.input.error(stopped));
    }
};

pub const SchemaOptions := struct {
    /// What the reader does with a field that is left out, `JsonOptions.absent`: with `.fill` only a field without a
    /// default that is no option is `required`.
    absent: Absent = .refuse;
    /// The root itself says `"type": "object"` with its properties, for a peer that follows no reference there. Of a
    /// type that is a struct.
    is_object: b8 = false;
    pretty: b8 = true;
};

/// The types that a schema names once and refers to, which ends every circle: one always passes through a struct or a
/// union.
const is_definition := fn(T: type) -> b8 {
    return switch shape_of(T) {
        case .structure, .alternatives, .enumeration: { true };
        case _: { false };
    };
};

const definitions_of := fn(T: type) -> Slice(*type) {
    let mut found := list.DynamicArray(type).create(meta.arena());
    for Stored in types_of(T).types {
        if is_definition(*Stored) {
            _ = kept(found.push(*Stored));
        }
    }
    return found.items;
};

const type_schemas_write := fn(T: type, is_object: b8, writer: *mut JsonWriter) -> Result(void, Stopped) {
    const DEFINITIONS := definitions_of(T);
    const Root := root_type(T);
    let mut root := writer.record_open()!;
    pair_write(writer, &mut root, "$schema", "https://json-schema.org/draft/2020-12/schema")!;
    pair_write(writer, &mut root, "title", type_words(T))!;
    if is_object and shape_of(Root) == .structure {
        definition_members_write(Root, DEFINITIONS, writer, &mut root)!;
    } else {
        reference_write(T, DEFINITIONS, writer, &mut root)!;
    }
    writer.member_begin(&mut root, "$defs")!;
    let mut definitions := writer.record_open()!;
    unroll for (index, Stored) in DEFINITIONS |> iter.enumerate() {
        writer.member_begin(&mut definitions, definition_name(*Stored, index))!;
        definition_write(*Stored, DEFINITIONS, writer)!;
    }
    writer.record_close(&mut definitions)!;
    writer.record_close(&mut root)!;
};

/// With its number, since two scopes may name a type alike.
const definition_name := fn(T: type, index: u64) -> String {
    return f"{type_words(T)}.{index}";
};

/// The type's schema beside other members, which `$ref` alone does not stand among in every reader.
const reference_write := fn(
    T: type,
    $definitions: Slice(*type),
    writer: *mut JsonWriter,
    container: *mut Container,
) -> Result(void, Stopped) {
    writer.member_begin(container, "allOf")!;
    let mut whole := writer.list_open(.inline)!;
    writer.element_begin(&mut whole)!;
    type_schema_write(T, definitions, writer)!;
    writer.list_close(&mut whole)!;
};

const pair_write := fn(
    writer: *mut JsonWriter,
    container: *mut Container,
    name: String,
    value: String,
) -> Result(void, Stopped) {
    writer.member_begin(container, name)!;
    writer.string_write(value)!;
};

const type_schema_write := fn(T: type, $definitions: Slice(*type), writer: *mut JsonWriter) -> Result(void, Stopped)
limit depth CALLS_MAX
{
    const SHAPE := shape_of(T);
    if SHAPE == .distinct_value and meta.clause(T).count > 0 {
        return bounded_schema_write(T, definitions, writer);
    } else if SHAPE == .pointer or SHAPE == .distinct_value or SHAPE == .written {
        return type_schema_write(element_of(T), definitions, writer);
    }
    let mut container := writer.record_open()!;
    if is_definition(T) {
        for (index, Stored) in definitions |> iter.enumerate() {
            if *Stored == T {
                // JSON Pointer's two reserved characters stand in no type's name but `/` in a scope, which is dropped.
                pair_write(writer, &mut container, "$ref", f"#/$defs/{definition_name(T, index)}")!;
            }
        }
    } else if SHAPE == .boolean {
        pair_write(writer, &mut container, "type", "boolean")!;
    } else if SHAPE == .integer {
        if T == u128 or T == s128 {
            pair_write(writer, &mut container, "type", "string")!;
            pair_write(writer, &mut container, "pattern", if T == s128 { "^-?[0-9]+$" } else { "^[0-9]+$" })!;
        } else {
            pair_write(writer, &mut container, "type", "integer")!;
            writer.member_begin(&mut container, "minimum")!;
            writer.write(f"{T.minimum}")!;
            writer.member_begin(&mut container, "maximum")!;
            writer.write(f"{T.maximum}")!;
        }
    } else if SHAPE == .float {
        pair_write(writer, &mut container, "type", "number")!;
    } else if SHAPE == .character {
        pair_write(writer, &mut container, "type", "string")!;
        writer.member_begin(&mut container, "minLength")!;
        writer.write("1")!;
        writer.member_begin(&mut container, "maxLength")!;
        writer.write("1")!;
    } else if SHAPE == .string {
        pair_write(writer, &mut container, "type", "string")!;
    } else if SHAPE == .text {
        pair_write(writer, &mut container, "type", "string")!;
        let words := if meta.generic(T) == text.Fixed {
            f"At most {text_capacity(T)} bytes."
        } else {
            f"The text of {type_words(T)}."
        };
        pair_write(writer, &mut container, "description", words)!;
    } else if SHAPE == .optional {
        const F := element_of(T);
        writer.member_begin(&mut container, "anyOf")!;
        let mut options := writer.list_open(.inline)!;
        writer.element_begin(&mut options)!;
        type_schema_write(F, definitions, writer)!;
        writer.element_begin(&mut options)!;
        if can_be_ambiguous(F, true) {
            variant_schema_write(writer, "some", F, definitions)!;
            writer.element_begin(&mut options)!;
        }
        let mut none := writer.record_open()!;
        pair_write(writer, &mut none, "type", "null")!;
        writer.record_close(&mut none)!;
        writer.list_close(&mut options)!;
    } else if SHAPE == .tuple {
        const PARTS := meta.fields(T);
        pair_write(writer, &mut container, "type", "array")!;
        writer.member_begin(&mut container, "prefixItems")!;
        let mut items := writer.list_open(.tuple)!;
        unroll for part in PARTS {
            writer.element_begin(&mut items)!;
            type_schema_write(part.type, definitions, writer)!;
        }
        writer.list_close(&mut items)!;
        counts_write(writer, &mut container, PARTS.count)!;
    } else if SHAPE == .raw {
        pair_write(writer, &mut container, "description", "Any JSON value.")!;
    } else if SHAPE == .map {
        const K := meta.argument_types(T)[0];
        pair_write(writer, &mut container, "type", "object")!;
        if shape_of(K) == .enumeration {
            writer.member_begin(&mut container, "propertyNames")!;
            type_schema_write(K, definitions, writer)!;
        }
        writer.member_begin(&mut container, "additionalProperties")!;
        type_schema_write(meta.argument_types(T)[1], definitions, writer)!;
    } else {
        pair_write(writer, &mut container, "type", "array")!;
        writer.member_begin(&mut container, "items")!;
        type_schema_write(element_of(T), definitions, writer)!;
        if SHAPE == .array {
            counts_write(writer, &mut container, array_count(T))!;
        } else if SHAPE == .set or SHAPE == .flags {
            writer.member_begin(&mut container, "uniqueItems")!;
            writer.write("true")!;
        }
    }
    writer.record_close(&mut container)!;
};

/// A distinct type with a predicate, R-154: its base, with each entry of the clause that is a plain bound.
const bounded_schema_write := fn(T: type, $definitions: Slice(*type), writer: *mut JsonWriter) -> Result(void, Stopped)
limit depth CALLS_MAX
{
    let mut container := writer.record_open()!;
    writer.member_begin(&mut container, "allOf")!;
    let mut all := writer.list_open(.inline)!;
    writer.element_begin(&mut all)!;
    type_schema_write(element_of(T), definitions, writer)!;
    unroll for entry in meta.clause(T) {
        if let .some((keyword, bound)) := bound_of(root_type(T), *entry) {
            writer.element_begin(&mut all)!;
            let mut limit_schema := writer.record_open()!;
            writer.member_begin(&mut limit_schema, keyword)!;
            writer.write(bound)!;
            writer.record_close(&mut limit_schema)!;
        }
    }
    writer.list_close(&mut all)!;
    writer.record_close(&mut container)!;
};

/// The keyword and the number of `value <= 10` or `value.count <= 64`, either way around, and `.none` for an entry that
/// says anything else, which the reader alone checks.
const bound_of := fn(N: type, $entry: meta.Expression) -> ?(String, String) {
    const SHAPE := shape_of(N);
    if entry.operator == .none {
        return .none;
    } else {
        const IS_FLIPPED := entry.left.names.count == 0;
        const SIDE := if IS_FLIPPED { entry.right } else { entry.left };
        const LIMIT := if IS_FLIPPED { entry.left } else { entry.right };
        const OPERATOR := if IS_FLIPPED { flipped(entry.operator) } else { entry.operator };
        // JSON has 128 bits as text.
        const IS_NUMBER := (SHAPE == .integer and meta.type_info(N).size <= 8) or SHAPE == .float;
        if LIMIT.names.count > 0 {
            return .none;
        } else if IS_NUMBER and meta.is_name(SIDE, "value") {
            let keyword: ?String = switch OPERATOR {
                case .less: { .some("exclusiveMaximum") };
                case .less_equal: { .some("maximum") };
                case .greater: { .some("exclusiveMinimum") };
                case .greater_equal: { .some("minimum") };
                case _: { .none };
            };
            return .some((keyword?, f"{meta.constant(N, LIMIT)}"));
        } else if meta.source(SIDE) == "value.count" {
            let (least, most): (?String, ?String) = switch SHAPE {
                case .list, .set: { (.some("minItems"), .some("maxItems")) };
                case .map: { (.some("minProperties"), .some("maxProperties")) };
                // It counts bytes, and `maxLength` characters.
                case .string: { (.some("description"), .some("description")) };
                case _: { (.none, .none) };
            };
            let count := meta.constant(u64, LIMIT);
            return switch OPERATOR {
                case .less: { if count > 0 { .some((most?, count_words(SHAPE, "most", count - 1))) } else { .none } };
                case .less_equal: { .some((most?, count_words(SHAPE, "most", count))) };
                case .greater: { if count < u64.maximum { .some(
                    (least?, count_words(SHAPE, "least", count + 1)),
                ) } else { .none } };
                case .greater_equal: { .some((least?, count_words(SHAPE, "least", count))) };
                case _: { .none };
            };
        } else {
            return .none;
        }
    }
};

/// The JSON of a bound on a count.
const count_words := fn(shape: Shape, side: String, count: u64) -> String {
    return if shape == .string { f"\"At {side} {count} bytes.\"" } else { f"{count}" };
};

const flipped := fn(operator: meta.Operator) -> meta.Operator {
    return switch operator {
        case .less: { .greater };
        case .less_equal: { .greater_equal };
        case .greater: { .less };
        case .greater_equal: { .less_equal };
        case _: { operator };
    };
};

const counts_write := fn(writer: *mut JsonWriter, container: *mut Container, count: u64) -> Result(void, Stopped) {
    writer.member_begin(container, "minItems")!;
    writer.write(f"{count}")!;
    writer.member_begin(container, "maxItems")!;
    writer.write(f"{count}")!;
};

const description_write := fn(
    writer: *mut JsonWriter,
    container: *mut Container,
    words: String,
) -> Result(void, Stopped) {
    if words.count > 0 {
        pair_write(writer, container, "description", words)!;
    }
};

const definition_write := fn(T: type, $definitions: Slice(*type), writer: *mut JsonWriter) -> Result(void, Stopped) {
    let mut container := writer.record_open()!;
    definition_members_write(T, definitions, writer, &mut container)!;
    writer.record_close(&mut container)!;
};

const definition_members_write := fn(
    T: type,
    $definitions: Slice(*type),
    writer: *mut JsonWriter,
    container: *mut Container,
) -> Result(void, Stopped) {
    const SHAPE := shape_of(T);
    description_write(writer, container, meta.documentation(T))!;
    if SHAPE == .enumeration {
        names_write(writer, container, enum_names(T))!;
    } else if SHAPE == .structure {
        const FIELDS := meta.fields(T);
        pair_write(writer, container, "type", "object")!;
        writer.member_begin(container, "properties")!;
        let mut properties := writer.record_open()!;
        unroll for field in FIELDS {
            writer.member_begin(&mut properties, field.name)!;
            let mut property := writer.record_open()!;
            description_write(writer, &mut property, meta.documentation(field))!;
            if part_secrecy(field) == .secret {
                // No default and no example of it is shown, and an editor hides what is typed.
                writer.member_begin(&mut property, "writeOnly")!;
                writer.write("true")!;
            }
            reference_write(field.type, definitions, writer, &mut property)!;
            writer.record_close(&mut property)!;
        }
        writer.record_close(&mut properties)!;
        writer.member_begin(container, "required")!;
        let mut required := writer.list_open(.inline)!;
        unroll for field in FIELDS {
            let has_value := default_of(field) is .some(_) or shape_of(field.type) == .optional;
            if writer.options.absent == .refuse or not has_value {
                writer.element_begin(&mut required)!;
                writer.string_write(field.name)!;
            }
        }
        writer.list_close(&mut required)!;
        writer.member_begin(container, "additionalProperties")!;
        writer.write("false")!;
    } else {
        writer.member_begin(container, "oneOf")!;
        let mut options := writer.list_open(.inline)!;
        unroll for variant in meta.variants(T) {
            writer.element_begin(&mut options)!;
            if variant.type == void {
                let mut option := writer.record_open()!;
                pair_write(writer, &mut option, "const", variant.name)!;
                writer.record_close(&mut option)!;
            } else {
                variant_schema_write(writer, variant.name, variant.type, definitions)!;
            }
        }
        writer.list_close(&mut options)!;
    }
};

/// `{"name": payload}`.
const variant_schema_write := fn(
    writer: *mut JsonWriter,
    name: String,
    T: type,
    $definitions: Slice(*type),
) -> Result(void, Stopped)
limit depth CALLS_MAX
{
    let mut option := writer.record_open()!;
    pair_write(writer, &mut option, "type", "object")!;
    writer.member_begin(&mut option, "properties")!;
    let mut properties := writer.record_open()!;
    writer.member_begin(&mut properties, name)!;
    type_schema_write(T, definitions, writer)!;
    writer.record_close(&mut properties)!;
    writer.member_begin(&mut option, "required")!;
    let mut required := writer.list_open(.inline)!;
    writer.element_begin(&mut required)!;
    writer.string_write(name)!;
    writer.list_close(&mut required)!;
    writer.member_begin(&mut option, "additionalProperties")!;
    writer.write("false")!;
    writer.record_close(&mut option)!;
};

const names_write := fn(
    writer: *mut JsonWriter,
    container: *mut Container,
    names: Slice(*String),
) -> Result(void, Stopped) {
    writer.member_begin(container, "enum")!;
    let mut options := writer.list_open(.inline)!;
    for name in names {
        writer.element_begin(&mut options)!;
        writer.string_write(*name)!;
    }
    writer.list_close(&mut options)!;
};
