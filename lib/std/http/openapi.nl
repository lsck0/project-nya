//! The OpenAPI document of a router and the page a person reads instead, both made while compiling from what the routes
//! say, so neither can be out of date.
//!
//! ```nya
//! pub const DOCUMENTATION := http.openapi(API, .{ title = "Rooms", version = "3" });
//! pub const SITE := http.routers("site", .{ API, DOCUMENTATION.router });
//! ```
//!
//! They answer at `/openapi.json` and `/docs` to anyone who asks. A program that wants them read by few leaves this router
//! out and answers a `const` of `document` or `page` from a route of its own, below whatever requirement it likes. Both
//! are for compile time: they write into `meta.arena()`, which a call at run time never gives back, and they make the
//! whole document anew at each call.
scope openapi;

const encoding := scope "std/encoding";
const hashes := scope "std/crypto/hash";
const html := scope "std/html";
const .{ css } := scope "std/html";
const http := scope "std/http";
const list := scope "std/list";
const map := scope "std/map";
const meta := scope "std/meta";
const route := scope "std/http/route";
const router := scope "std/http/router";
const schema := scope "std/http/schema";
const serde := scope "std/serde";
const static := scope "std/http/static";
const text := scope "std/text";
const url := scope "std/url";
const validate := scope "std/validate";

/// What every status from 400 on answers with.
const PROBLEM := schema.of(http.Problem);

/// The first version whose paths have `query`.
const VERSION := "3.2.0";

pub const OpenApiOptions := struct {
    title: String;
    /// The version of the program's interface.
    version: String;
    description: String = "";
    /// The page links to it, so it is a target as `url.parse_target` reads one.
    document_path: String = "/openapi.json";
    page_path: String = "/docs";
};

/// The routes that answer both. The page loads nothing, and its policy allows its own style by hash.
pub const openapi := fn($described: router.Router, $options: OpenApiOptions) -> static.Static
requires url.parse_target(options.document_path) is .value(_)
{
    const DOCUMENT := document(described, options);
    const PAGE := page(described, options);
    const STYLE_HASH := style_hash();
    return static.static(
        "openapi",
        .{
            files = .{
                .{ name = "openapi.json", bytes = DOCUMENT.bytes(), path = options.document_path },
                .{ name = "docs.html", bytes = PAGE.bytes(), path = options.page_path },
            },
            prefix = "",
            page_policy = f"default-src 'none'; style-src 'sha256-{STYLE_HASH}'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'",
        },
    );
};

// The document.

/// The JSON, for a file too: `file.write_all("openapi.json", http.openapi_document(API, OPTIONS).bytes())!;`.
pub const document := fn(described: router.Router, options: OpenApiOptions) -> String {
    let mut out := Json.{ text = text.Buffer.create(meta.arena()) };
    out.open('{');
    out.field_text("openapi", VERSION);
    out.key("info");
    out.open('{');
    out.field_text("title", options.title);
    out.field_text("version", options.version);
    if options.description != "" {
        out.field_text("description", options.description);
    }
    out.close('}');

    out.key("tags");
    out.open('[');
    let routers := groups_by(described, router_of);
    for group in routers {
        out.open('{');
        out.field_text("name", group.key);
        out.close('}');
    }
    out.close(']');

    out.key("paths");
    paths_write(&mut out, described);

    out.key("components");
    out.open('{');
    out.key("securitySchemes");
    out.open('{');
    for credential in credentials_of(described) {
        out.key(credential_name(*credential));
        credential_write(&mut out, *credential);
    }
    out.close('}');
    out.key("schemas");
    out.open('{');
    for named in named_schemas(described) {
        out.key(symbol_of(*named));
        schema_write(&mut out, *named, .{}, "");
    }
    out.close('}');
    out.close('}');
    out.close('}');
    return out.text.view();
};

/// Some of the entries of a router: the same text, as the router's name or the path, stands for all of them.
const Group := struct {
    key: String;
    /// The positions of the entries in the router, in the order they stand.
    entries: Slice(*u64);
};

const router_of := fn(entry: *router.Entry) -> String {
    return entry.router;
};

const path_of := fn(entry: *router.Entry) -> String {
    return entry.information.path;
};

/// The entries sorted into groups by `key_of`, in one pass over them: the groups in the order their first entry stands,
/// and in each the entries in the order they stand. Two of one form whose parts are called otherwise are two paths.
const groups_by := fn(described: router.Router, $key_of: fn(entry: *router.Entry) -> String) -> Slice(*Group) {
    let entries := described.entries;
    let mut numbers := map.Map(String, u64).create(meta.arena());
    let mut keys := list.DynamicArray(String).create(meta.arena());
    let mut sizes := list.DynamicArray(u64).create(meta.arena());
    let mut group_numbers := list.DynamicArray(u64).create(meta.arena());
    for entry in entries {
        let key := key_of(entry);
        let number := *numbers.get_or_put(key, keys.items.count);
        if number == keys.items.count {
            push(&mut keys, key);
            push(&mut sizes, 0);
        }
        sizes.items[number] += 1;
        push(&mut group_numbers, number);
    }
    // Each group's entries follow those of the groups before it, in the one array `order`.
    let mut starts := list.DynamicArray(u64).create(meta.arena());
    let mut total: u64 = 0;
    for size in sizes.items {
        push(&mut starts, total);
        total += *size;
    }
    let mut order := zeros(entries.count);
    let mut placed := zeros(keys.items.count);
    for position in 0 .. entries.count {
        let number := group_numbers.items[position];
        order.items[starts.items[number] + placed.items[number]] = position;
        placed.items[number] += 1;
    }
    let mut groups := list.DynamicArray(Group).create(meta.arena());
    for number in 0 .. keys.items.count {
        let start := starts.items[number];
        push(&mut groups, .{ key = keys.items[number], entries = order.items[start .. start + sizes.items[number]] });
    }
    return groups.items;
};

const zeros := fn(count: u64) -> list.DynamicArray(u64) {
    let mut values := list.DynamicArray(u64).create(meta.arena());
    for _ in 0 .. count {
        push(&mut values, 0);
    }
    return values;
};

/// One object a path. The entries of one path stand side by side.
const paths_write := fn(out: *mut Json, described: router.Router) {
    out.open('{');
    for group in groups_by(described, path_of) {
        out.key(group.key);
        out.open('{');
        for position in group.entries {
            let entry := &described.entries[*position];
            out.key(f"{entry.information.method}"[1..]);
            operation_write(out, entry);
        }
        out.close('}');
    }
    out.close('}');
};

const operation_write := fn(out: *mut Json, entry: *router.Entry) {
    let information := &entry.information;
    let (summary, rest) := documentation_split(information.documentation);
    out.open('{');
    out.field_text("operationId", information.identifier);
    if summary != "" {
        out.field_text("summary", summary);
    }
    if rest != "" {
        out.field_text("description", rest);
    }
    out.key("tags");
    out.open('[');
    out.value_text(entry.router);
    out.close(']');
    if information.credentials.count > 0 {
        out.key("security");
        out.open('[');
        for credential in information.credentials {
            out.open('{');
            out.key(credential_name(*credential));
            out.open('[');
            out.close(']');
            out.close('}');
        }
        out.close(']');
    }
    if information.requirement_names.count > 0 {
        out.key("x-requirements");
        out.open('[');
        for requirement in information.requirement_names {
            out.value_text(*requirement);
        }
        out.close(']');
    }
    if information.path_parameters.count + information.query_parameters.count > 0 {
        out.key("parameters");
        out.open('[');
        parameters_write(out, information.path_parameters, "path");
        parameters_write(out, information.query_parameters, "query");
        out.close(']');
    }
    if let .some(request) := information.request {
        out.key("requestBody");
        out.open('{');
        out.field_raw("required", "true");
        content_write(out, request, "application/json");
        out.close('}');
    }
    out.key("responses");
    out.open('{');
    for status in information.statuses {
        out.key(f"{status.code()}");
        out.open('{');
        out.field_text("description", status.reason());
        if status.has_body() {
            if status.code() >= 400 {
                content_write(out, PROBLEM, "application/json");
            } else if let .some(response) := information.response {
                content_write(out, response, "application/json");
            }
        }
        out.close('}');
    }
    out.close('}');
    out.close('}');
};

/// The first line of a doc comment and what follows it.
const documentation_split := fn(documentation: String) -> (String, String) {
    return switch text.find(documentation, "\n") {
        case .some(end): { (documentation[0 .. end], text.trim(documentation[end..])) };
        case .none: { (documentation, "") };
    };
};

const parameters_write := fn(out: *mut Json, parameters: Slice(*schema.Property), place: String) {
    for parameter in parameters {
        out.open('{');
        out.field_text("name", parameter.name);
        out.field_text("in", place);
        out.field_raw("required", if parameter.is_required { "true" } else { "false" });
        if parameter.documentation != "" {
            out.field_text("description", parameter.documentation);
        }
        out.key("schema");
        property_write(out, parameter, "");
        out.close('}');
    }
};

const content_write := fn(out: *mut Json, described: *schema.Schema, media_type: String) {
    out.key("content");
    out.open('{');
    out.key(media_type);
    out.open('{');
    out.key("schema");
    reference_or_schema_write(out, described, .{}, "");
    out.close('}');
    out.close('}');
};

const property_write := fn(out: *mut Json, property: *schema.Property, documentation: String) {
    reference_or_schema_write(
        out,
        property.schema,
        .{ rules = property.rules, is_secret = property.is_secret },
        documentation,
    );
};

/// What a field says of its value beyond the type.
const Stated := struct {
    rules: validate.Field = .{};
    is_secret: b8 = false;
};

/// A type with a name stands under `components` once, whoever holds it.
const reference_or_schema_write := fn(
    out: *mut Json,
    described: *schema.Schema,
    stated: Stated,
    documentation: String,
) {
    let symbol := symbol_of(described);
    if symbol == "" {
        schema_write(out, described, stated, documentation);
        return;
    }
    out.open('{');
    out.field_text("$ref", f"#/components/schemas/{symbol}");
    if documentation != "" {
        out.field_text("description", documentation);
    }
    out.close('}');
};

/// "" for a type without one of its own.
const symbol_of := fn(described: *schema.Schema) -> String {
    return switch *described {
        case .record(record): { record.symbol };
        case .alternative(alternative): { alternative.symbol };
        case .reference(symbol): { symbol };
        case _: { "" };
    };
};

const schema_write := fn(out: *mut Json, described: *schema.Schema, stated: Stated, documentation: String)
limit depth schema.DEPTH_MAX + 1
{
    out.open('{');
    switch *described {
        case .any: {};
        case .boolean: { out.field_text("type", "boolean"); };
        case .integer(integer): {
            out.field_text("type", "integer");
            out.field_text("format", if integer.bits > 32 { "int64" } else { "int32" });
            if not integer.is_signed and stated.rules.minimum is .none and stated.rules.above is .none {
                out.field_raw("minimum", "0");
            }
            numbers_write(out, stated.rules);
        };
        case .number(number): {
            out.field_text("type", "number");
            out.field_text("format", if number.bits > 32 { "double" } else { "float" });
            numbers_write(out, stated.rules);
        };
        case .string(string): {
            out.field_text("type", "string");
            if string.format != "" {
                out.field_text("format", string.format);
            } else if stated.is_secret {
                out.field_text("format", "password");
            }
            lengths_write(out, stated.rules, "Length");
        };
        case .choice(names): {
            out.field_text("type", "string");
            out.key("enum");
            out.open('[');
            for name in names {
                out.value_text(*name);
            }
            out.close(']');
        };
        case .list(found): {
            out.field_text("type", "array");
            out.key("items");
            reference_or_schema_write(out, found.item, .{}, "");
            if let .some(count) := found.count {
                out.field_raw("minItems", f"{count}");
                out.field_raw("maxItems", f"{count}");
            } else {
                lengths_write(out, stated.rules, "Items");
            }
            if found.is_unique {
                out.field_raw("uniqueItems", "true");
            }
        };
        case .dictionary(value): {
            out.field_text("type", "object");
            out.key("additionalProperties");
            reference_or_schema_write(out, value, .{}, "");
            lengths_write(out, stated.rules, "Properties");
        };
        case .nullable(inner): {
            out.key("anyOf");
            out.open('[');
            reference_or_schema_write(out, inner, stated, "");
            out.open('{');
            out.field_text("type", "null");
            out.close('}');
            out.close(']');
        };
        case .record(record): {
            out.field_text("title", record.name);
            out.field_text("type", "object");
            record_write(out, record.properties);
            if documentation == "" and record.documentation != "" {
                out.field_text("description", record.documentation);
            }
        };
        case .alternative(alternative): {
            out.field_text("title", alternative.name);
            out.key("oneOf");
            out.open('[');
            for variant in alternative.variants {
                variant_write(out, variant);
            }
            out.close(']');
        };
        case .reference(symbol): { out.field_text("$ref", f"#/components/schemas/{symbol}"); };
    }
    if documentation != "" {
        out.field_text("description", documentation);
    }
    out.close('}');
};

const record_write := fn(out: *mut Json, properties: Slice(*schema.Property)) {
    out.key("properties");
    out.open('{');
    for property in properties {
        out.key(property.name);
        property_write(out, property, property.documentation);
    }
    out.close('}');
    out.key("required");
    out.open('[');
    for property in properties {
        if property.is_required {
            out.value_text(property.name);
        }
    }
    out.close(']');
    // A field the type does not have is refused.
    out.field_raw("additionalProperties", "false");
};

/// `{"created": {...}}`, and the name alone for one that carries nothing.
const variant_write := fn(out: *mut Json, variant: *schema.Alternative) {
    out.open('{');
    if let .some(inner) := variant.schema {
        out.field_text("type", "object");
        out.key("properties");
        out.open('{');
        out.key(variant.name);
        reference_or_schema_write(out, inner, .{ rules = variant.rules, is_secret = variant.is_secret }, "");
        out.close('}');
        out.key("required");
        out.open('[');
        out.value_text(variant.name);
        out.close(']');
        out.field_raw("additionalProperties", "false");
    } else {
        out.field_text("type", "string");
        out.field_text("const", variant.name);
    }
    out.close('}');
};

const numbers_write := fn(out: *mut Json, stated: validate.Field) {
    number_write(out, "minimum", stated.minimum);
    number_write(out, "maximum", stated.maximum);
    number_write(out, "exclusiveMinimum", stated.above);
    number_write(out, "exclusiveMaximum", stated.below);
};

const number_write := fn(out: *mut Json, name: String, bound: ?validate.Bound) {
    if let .some(number) := bound {
        out.field_raw(name, f"{number}");
    }
};

const lengths_write := fn(out: *mut Json, stated: validate.Field, unit: String) {
    if stated.length_min > 0 {
        out.field_raw(f"min{unit}", f"{stated.length_min}");
    }
    if let .some(most) := stated.length_max {
        out.field_raw(f"max{unit}", f"{most}");
    }
};

/// Every type with a name that a route's body or answer holds, however deep, each once.
const named_schemas := fn(described: router.Router) -> Slice(**schema.Schema) {
    let mut found := list.DynamicArray(*schema.Schema).create(meta.arena());
    let mut seen := map.Map(String, b8).create(meta.arena());
    named_add(&mut found, &mut seen, PROBLEM);
    for entry in described.entries {
        if let .some(request) := entry.information.request {
            named_add(&mut found, &mut seen, request);
        }
        if let .some(response) := entry.information.response {
            named_add(&mut found, &mut seen, response);
        }
        for parameter in entry.information.query_parameters {
            named_add(&mut found, &mut seen, parameter.schema);
        }
        for parameter in entry.information.path_parameters {
            named_add(&mut found, &mut seen, parameter.schema);
        }
    }
    return found.items;
};

/// Whether `name` was in `seen` already. It is there from now on.
const is_seen_already := fn(seen: *mut map.Map(String, b8), name: String) -> b8 {
    let place := seen.get_or_put(name, false);
    let was_seen := *place;
    *place = true;
    return was_seen;
};

/// Adds `described` and what it holds to `found`. `seen` has the symbols that were visited, so each type is once.
const named_add := fn(found: *mut (*schema.Schema)[], seen: *mut map.Map(String, b8), described: *schema.Schema)
limit depth schema.DEPTH_MAX + 1
{
    let symbol := symbol_of(described);
    if symbol != "" and is_seen_already(seen, symbol) {
        return;
    }
    switch *described {
        case .record(record): {
            push(found, described);
            for property in record.properties {
                named_add(found, seen, property.schema);
            }
        };
        case .alternative(alternative): {
            push(found, described);
            for variant in alternative.variants {
                if let .some(inner) := variant.schema {
                    named_add(found, seen, inner);
                }
            }
        };
        case .list(items): { named_add(found, seen, items.item); };
        case .nullable(inner): { named_add(found, seen, inner); };
        case .dictionary(value): { named_add(found, seen, value); };
        // The type a reference names stands further out and was added there.
        case _: {};
    }
};

const credentials_of := fn(described: router.Router) -> Slice(*route.Credential) {
    let mut found := list.DynamicArray(route.Credential).create(meta.arena());
    let mut seen := map.Map(String, b8).create(meta.arena());
    for entry in described.entries {
        for credential in entry.information.credentials {
            if not is_seen_already(&mut seen, credential_name(*credential)) {
                push(&mut found, *credential);
            }
        }
    }
    return found.items;
};

const credential_name := fn(credential: route.Credential) -> String {
    return switch credential {
        case .bearer: { "bearer" };
        case .cookie(name): { f"cookie.{name}" };
        case .header(name): { f"header.{name}" };
    };
};

const credential_write := fn(out: *mut Json, credential: route.Credential) {
    out.open('{');
    switch credential {
        case .bearer: {
            out.field_text("type", "http");
            out.field_text("scheme", "bearer");
        };
        case .cookie(name): {
            out.field_text("type", "apiKey");
            out.field_text("in", "cookie");
            out.field_text("name", name);
        };
        case .header(name): {
            out.field_text("type", "apiKey");
            out.field_text("in", "header");
            out.field_text("name", name);
        };
    }
    out.close('}');
};

/// Writes JSON whose keys are not a struct's fields, which `serde` has no value for.
const Json := struct {
    text: text.Buffer;
    /// Whether a value stands before the next one in the same object or list.
    follows: b8 = false;
};

const Json.raw := fn(out: *mut Json, part: $P) {
    if out.text.write(part) is .error(_) {
        meta.trap(.out_of_memory, "no memory to write the OpenAPI document");
    }
};

const Json.separate := fn(out: *mut Json) {
    if out.follows {
        out.raw(',');
    }
    out.follows = true;
};

const Json.open := fn(out: *mut Json, bracket: char) {
    out.separate();
    out.raw(bracket);
    out.follows = false;
};

const Json.close := fn(out: *mut Json, bracket: char) {
    out.raw(bracket);
    out.follows = true;
};

const Json.value_text := fn(out: *mut Json, value: String) {
    out.separate();
    if serde.json_write(&mut out.text, &value) is .error(_) {
        meta.trap(.out_of_memory, "no memory to write the OpenAPI document");
    }
};

const Json.key := fn(out: *mut Json, name: String) {
    out.value_text(name);
    out.raw(':');
    out.follows = false;
};

const Json.field_text := fn(out: *mut Json, name: String, value: String) {
    out.key(name);
    out.value_text(value);
};

/// A number, `true` or `false`.
const Json.field_raw := fn(out: *mut Json, name: String, value: String) {
    out.key(name);
    out.separate();
    out.raw(value);
};

const push := fn(items: *mut $T[], item: T) {
    if items.push(item) is .error(_) {
        meta.trap(.out_of_memory, "no memory to write the OpenAPI document");
    }
};

// The page.

/// Through `html` like the rest of the page, so that a brace is written twice.
const STYLE: html.Css = css"body{{font:14px ui-monospace,monospace;margin:2rem;max-width:60rem}h2{{margin-top:2rem}table{{border-collapse:collapse;width:100%}td,th{{border-bottom:1px solid #ccc;padding:.4rem;text-align:left;vertical-align:top}code{{background:rgba(127,127,127,.15);padding:.1rem .3rem;overflow-wrap:anywhere}details{{margin:.3rem 0}summary{{cursor:pointer}ul{{margin:.2rem 0;padding-left:1.2rem}li{{margin:.15rem 0}p{{margin:.3rem 0}@media(max-width:40rem){{body{{margin:1rem}table,tbody,tr,td{{display:block}tr:first-child{{display:none}tr{{border-bottom:1px solid #ccc;padding:.4rem 0}td{{border:0;padding:.15rem 0}}@media(prefers-color-scheme:dark){{body{{background:#101218;color:#d8dbe2}a{{color:#8aa4ff}td,th{{border-color:#2a2f3a}}";

/// The base64 a policy names the style by. The page's `<style>` holds these bytes and none beside them.
const style_hash := fn() -> String {
    return switch encoding.base64_encode(meta.arena(), &hashes.sha256(STYLE.view().bytes()).bytes) {
        case .value(encoded): { encoded };
        case .error(_): { meta.trap(.out_of_memory, "no memory to write the OpenAPI page") };
    };
};

/// Every route as a page for a person, with no script in it.
pub const page := fn(described: router.Router, options: OpenApiOptions) -> String
requires url.parse_target(options.document_path) is .value(_)
{
    let .value(document_target) := url.parse_target(options.document_path) else {
        unreachable("the path was parsed before the call");
    };
    let sections := html.each(
        groups_by(described, router_of),
        fn[described](group: *Group) -> html.Safe {
            return section(described, group);
        },
    );
    let whole := html"<!doctype html><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>{options.title}</title><style>{STYLE}</style><h1>{options.title} {options.version}</h1><p>{options.description}</p><p>For a program: <a href=\"{document_target}\"><code>{options.document_path}</code></a></p>{sections}";
    return kept(f"{whole}");
};

const kept := fn(source: String) -> String {
    return switch source.copy(meta.arena()) {
        case .value(copied): { copied };
        case .error(_): { meta.trap(.out_of_memory, "no memory to write the OpenAPI page") };
    };
};

const section := fn(described: router.Router, group: *Group) -> html.Safe {
    let rows := html.each(
        group.entries,
        fn[described](position: *u64) -> html.Safe {
            return row(&described.entries[*position].information);
        },
    );
    return html"<h2>{group.key}</h2><table><tr><th>route<th>who may<th>answers<th>what it does</tr>{rows}</table>";
};

const row := fn(information: *route.Information) -> html.Safe {
    let guards := if information.requirement_names.count == 0 {
        html"anyone"
    } else {
        html.each(
            information.requirement_names,
            fn(requirement: *String) -> html.Safe {
                return html"<code>{*requirement}</code><br>";
            },
        )
    };
    let statuses := html.each(
        information.statuses,
        fn(status: *http.Status) -> html.Safe {
            return html"{status.code()} {status.reason()}<br>";
        },
    );
    let path := fields("path", "", information.path_parameters);
    let query := fields("query", "", information.query_parameters);
    let request := body("body", information.request);
    let response := body("answers", information.response);
    return html"<tr id=\"{information.identifier}\"><td><code>{information.method.name()} {information.path}</code><td>{guards}<td>{statuses}<td>{information.documentation}{path}{query}{request}{response}</tr>";
};

const body := fn(label: String, described: ?*schema.Schema) -> html.Safe {
    let .some(found) := described else {
        return html"";
    };
    return switch *found {
        case .record(record): { fields(f"{label}: {record.name}", record.documentation, record.properties) };
        case _: { html"<p>{label}: {shape(found)}</p>" };
    };
};

/// Closed until it is clicked, which a browser does without a script.
const fields := fn(label: String, documentation: String, properties: Slice(*schema.Property)) -> html.Safe {
    if properties.count == 0 {
        return html"";
    }
    return html"<details><summary>{label}</summary><p>{documentation}</p>{fields_list(properties)}</details>";
};

const fields_list := fn(properties: Slice(*schema.Property)) -> html.Safe {
    let items := html.each(
        properties,
        fn(property: *schema.Property) -> html.Safe {
            let optional := if property.is_required { "" } else { ", may be left out" };
            let inner := inner_fields(property.schema);
            return html"<li><code>{property.name}</code> {shape(property.schema)}{bounds(property.rules)}{optional}. {property.documentation}{inner}</li>";
        },
    );
    return html"<ul>{items}</ul>";
};

/// The next level down: the fields of a struct, or of the structs in a list.
const inner_fields := fn(described: *schema.Schema) -> html.Safe
limit depth schema.DEPTH_MAX + 1
{
    return switch *described {
        case .record(record): { fields_list(record.properties) };
        case .list(items): { inner_fields(items.item) };
        case .dictionary(value): { inner_fields(value) };
        case .nullable(inner): { inner_fields(inner) };
        case .alternative(alternative): {
            let items := html.each(
                alternative.variants,
                fn(variant: *schema.Alternative) -> html.Safe {
                    let inner := switch variant.schema {
                        case .some(held): { html"{shape(held)}{bounds(variant.rules)}{inner_fields(held)}" };
                        case .none: { html"" };
                    };
                    return html"<li><code>{variant.name}</code> {inner}</li>";
                },
            );
            html"<ul>{items}</ul>"
        };
        case _: { html"" };
    };
};

const shape := fn(described: *schema.Schema) -> String
limit depth schema.DEPTH_MAX + 1
{
    return switch *described {
        case .any: { "anything" };
        case .boolean: { "true or false" };
        case .integer(integer): { if integer.is_signed { "a whole number" } else { "a whole number from 0" } };
        case .number(_): { "a number" };
        case .string(string): {
            switch string.format {
                case "": { "text" };
                case "date": { "a date" };
                case "date-time": { "a time" };
                case other: { other };
            }
        };
        case .choice(names): {
            let choices := text.join(meta.arena(), names, ", ").or("");
            f"one of {choices}"
        };
        case .list(items): {
            switch items.count {
                case .some(count): { f"a list of {count}, each {shape(items.item)}" };
                case .none: {
                    let words := if items.is_unique { "a list without repeats" } else { "a list" };
                    f"{words}, each {shape(items.item)}"
                };
            }
        };
        case .dictionary(value): { f"names, each with {shape(value)}" };
        case .nullable(inner): { f"{shape(inner)}, or null" };
        case .record(record): { record.name };
        case .alternative(alternative): { f"one of {alternative.name}" };
        case .reference(symbol): { symbol };
    };
};

const bounds := fn(stated: validate.Field) -> String {
    let mut out := text.Buffer.create(meta.arena());
    bound_write(&mut out, "at least", stated.minimum);
    bound_write(&mut out, "at most", stated.maximum);
    bound_write(&mut out, "above", stated.above);
    bound_write(&mut out, "below", stated.below);
    if stated.length_min > 0 {
        bounds_append(&mut out, f", length at least {stated.length_min}");
    }
    if let .some(most) := stated.length_max {
        bounds_append(&mut out, f", length at most {most}");
    }
    return out.view();
};

const bound_write := fn(out: *mut text.Buffer, words: String, bound: ?validate.Bound) {
    if let .some(number) := bound {
        bounds_append(out, f", {words} {number}");
    }
};

const bounds_append := fn(out: *mut text.Buffer, part: String) {
    if out.write(part) is .error(_) {
        meta.trap(.out_of_memory, "no memory to write the OpenAPI page");
    }
};
