//! Text for a browser, R-172. Each prefixed literal makes a type of its own, and what may stand in a hole depends on
//! where the hole is, so a page cannot hold a text nobody escaped.
//!
//! ```nya
//! const html := scope "std/html";
//! const .{ attributes, css } := html;
//!
//! let rows := html.each(people, fn(person: *Person) -> html.Safe {
//!     let state := if person.is_away { attributes" hidden" } else { attributes"" };
//!     return html"<li title=\"{person.name}\"{state}>{person.age}</li>";
//! });
//! let rules := css"ul{{margin:{spacing}px}";
//! let page := html"<style>{rules}</style><ul>{rows}</ul>";
//! ```
//!
//! | a hole                                             | takes                                                 |
//! |----------------------------------------------------|-------------------------------------------------------|
//! | between tags, in `title` and `textarea`            | what meets `Render`, escaped by its type              |
//! | in a quoted attribute                              | the same                                              |
//! | where the address of `href`, `src` and such begins | `url.Url` or `url.Target`                             |
//! | later in that address, as in `/files/{name}`       | what meets `Render`                                   |
//! | where an address of `srcset` or `ping` begins      | `url.Url` or `url.Target`                             |
//! | in a refresh, `content=\"0; url={page}\"`          | the same, with `http-equiv` before it                 |
//! | in a tag                                           | `Attributes`                                          |
//! | in `style`, element or attribute                   | `Css` and numbers                                     |
//! | in `script`                                        | `Script`                                              |
//! | anywhere else, as in a comment, `onclick`, `srcdoc` | nothing: it does not compile                         |
//!
//! No escape makes `javascript:` harmless, which is why an address has a type: a `url.Url` has one of the four schemes
//! that `std/url` knows, and a `url.Target` is a path of this site.
//!
//! The literals are read as a browser reads them, but refuse what it would repair: a quote in the middle of a tag, an
//! attribute without its value, two attributes without a space.
scope html;

const arena := scope "std/arena";
const convert := scope "std/convert";
const error := scope "std/error";
const io := scope "std/io";
const iter := scope "std/iter";
const meta := scope "std/meta";
const text := scope "std/text";
const url := scope "std/url";

const Language := enum {
    html;
    attributes;
    css;
    script;
};

/// What a literal below wrote. It stands in `context.temporary`, as an f-string does, R-281; `copy` keeps one longer.
@opaque
pub const Written := struct(language: Language) {
    source: String = "";
};

pub const Safe := Written(.html);
/// Attributes of one tag, each after a space, or none.
pub const Attributes := Written(.attributes);
pub const Css := Written(.css);
pub const Script := Written(.script);

/// Its own text and nothing else.
pub const Written.format := fn(
    written: *Written($language),
    out: *mut io.Writer,
    _: text.Options,
) -> Result(void, error.Error) {
    out.write(written.source)!;
};

/// The text itself, so its size is known before anything copies it.
pub const Written.view := fn(written: *Written($language)) -> String {
    return written.source;
};

pub const Written.copy := fn(
    written: *Written($language),
    memory: *mut arena.Arena,
) -> Result(Written(language), arena.OutOfMemory) {
    return .{ source = written.source.copy(memory)! };
};

/// How a type writes itself as HTML. It gives a `Safe`, so an attached `render` cannot forget to escape either.
pub const Render := struct {};
pub const Render.render: fn(value: *Self) -> Safe;

pub const Written.render := fn(written: *Written(.html)) -> Safe {
    return *written;
};

pub const String.render := fn(value: *String) -> Safe {
    return escaped(*value);
};

/// What prints without a character of HTML: numbers and booleans, which are digits, `-`, `.` and letters, and a
/// character, which is escaped.
pub const Render.induced := fn(value: *$T) -> Safe
requires (T: Numeric or T == b8 or T == char)
{
    if T == char {
        return escaped(f"{*value}");
    }
    return .{ source = f"{*value}" };
};

/// One rendering for each item, one after the other: of HTML, of attributes or of CSS.
pub const each := fn(items: $W, $render: fn(item: *W.Item) -> Written($language)) -> Written(language) {
    let mut page := io.Writer.into(context.temporary);
    for item in items {
        append(&mut page, render(item).source);
    }
    return .{ source = page.written() };
};

/// `html"<p>{name}</p>"`. `{{` is a brace, here and in the three below.
pub const html := fn(literal: meta.Literal) -> meta.Code {
    return code_of(literal, .html);
};

/// `attributes" aria-label=\"{label}\""`, for a hole in a tag. Each begins with a space, so none runs into the name
/// before it. It may be empty.
pub const attributes := fn(literal: meta.Literal) -> meta.Code {
    return code_of(literal, .attributes);
};

/// `css"li{{margin:{spacing}px}"`, for a `style` element or attribute.
pub const css := fn(literal: meta.Literal) -> meta.Code {
    return code_of(literal, .css);
};

/// `script"start();"`, for a `script` element. It has no holes: a value goes into a `data-` attribute, which the script
/// reads.
pub const script := fn(literal: meta.Literal) -> meta.Code {
    for hole in text.holes(literal.text) {
        meta.fail_at(literal.text, hole.offset, "a script has no holes: write the value into a `data-` attribute");
    }
    return code_of(literal, .script);
};

/// Words of CSS from outside, a colour, a font family, a length: letters, digits, spaces and `#%,.-()` with every
/// parenthesis closed and no `url(`. `.none` for anything else, so no word ends its rule or loads an address.
pub const css_words := fn(source: String) -> ?Css {
    let bytes := source.bytes();
    let mut depth: u64 = 0;
    for index in 0 .. bytes.count {
        let byte := bytes[index];
        if byte == '(' {
            if index >= 3 and text.equal_ignore_ascii_case(bytes[index - 3 .. index], "url".bytes()) {
                return .none;
            }
            depth += 1;
        } else if byte == ')' {
            if depth == 0 {
                return .none;
            }
            depth -= 1;
        } else if not text.is_letter_or_digit(byte) and not is_css_mark(byte) {
            return .none;
        }
    }
    return if depth == 0 { .some(.{ source }) } else { .none };
};

const is_css_mark := fn(byte: u8) -> b8 {
    return " #%,.-".bytes() |> iter.any(fn(mark) mark == byte);
};

/// `url("...")` of an address, which has a type here as it has in a `href`.
pub const css_address := fn(address: url.Url) -> Css {
    return css_url(f"{address}");
};

pub const css_address := fn(address: url.Target) -> Css {
    return css_url(f"{address}");
};

/// What could end the text or the element is written as `%XX`, and a `&`, which the address needs and an `svg` would
/// read as the start of `&quot;`, as CSS writes it.
const css_url := fn(address: String) -> Css {
    let bytes := address.bytes();
    let mut out := io.Writer.into(context.temporary);
    append(&mut out, "url(\"");
    let mut start: u64 = 0;
    for index in 0 .. bytes.count {
        let byte := bytes[index];
        let is_percent_form := switch byte {
            case '"', '\'', '\\', '<', '>', '(', ')', 0x7F: { true };
            case _: { byte <= 0x20 };
        };
        if not is_percent_form and byte != '&' {
            continue;
        }
        // Each byte that is changed is ASCII, so both ends of the run lie between two characters.
        append(&mut out, address[start .. index]);
        if is_percent_form {
            let high := convert.exact(u64, byte / 16);
            let low := convert.exact(u64, byte % 16);
            append(&mut out, "%");
            append(&mut out, HEX_DIGITS[high .. high + 1]);
            append(&mut out, HEX_DIGITS[low .. low + 1]);
        } else {
            append(&mut out, "\\26 ");
        }
        start = index + 1;
    }
    append(&mut out, address[start..]);
    append(&mut out, "\")");
    return .{ source = out.written() };
};

const HEX_DIGITS := "0123456789abcdef";

const code_of := fn(literal: meta.Literal, $language: Language) -> meta.Code {
    let writes := writes_of(literal, language);
    return quote {
        let mut page := io.Writer.into(context.temporary);
        $writes;
        Written($language).{ source = page.written() }
    };
};

/// The writes of one literal into the writer called `page`. A hole that is itself a literal of the language its place
/// takes is written into the same `page`, so a nested page is one buffer and one pass.
const writes_of := fn(literal: meta.Literal, language: Language) -> meta.Code {
    let source := literal.text;
    let mut writes := meta.Code.empty(.statements);
    let mut position := Position.{
        state = switch language {
            case .html: { .text };
            case .attributes: { .after_value };
            case .css: { .style };
            case .script: { .script };
        },
    };
    let mut start: u64 = 0;
    for hole in text.holes(source) {
        position = part_read(&mut writes, source, start, hole.offset, language, position);
        let value := meta.parse_expression(literal, hole.offset + 1, hole.end() - 1);
        switch hole_place(&mut position, source, hole.offset) {
            case .text: {
                if let .some(inner) := value.prefixed("html") {
                    writes.append(writes_of(inner, .html));
                } else {
                    writes.append(quote { append(&mut page, rendered($value).source); });
                }
            };
            case .address: { writes.append(quote { append(&mut page, address_of($value).source); }); };
            case .attributes: {
                if let .some(inner) := value.prefixed("attributes") {
                    writes.append(writes_of(inner, .attributes));
                } else {
                    writes.append(quote { append(&mut page, attributes_of($value).source); });
                }
            };
            case .css: {
                if let .some(inner) := value.prefixed("css") {
                    writes.append(writes_of(inner, .css));
                } else {
                    writes.append(quote { append(&mut page, css_of($value).source); });
                }
            };
            case .css_quoted: { writes.append(quote { append(&mut page, escaped(css_of($value).source).source); }); };
            case .script: { writes.append(quote { append(&mut page, script_of($value).source); }); };
        }
        start = hole.end();
    }
    position = part_read(&mut writes, source, start, source.count, language, position);
    let is_whole := switch language {
        case .html: { position.state == .text };
        case .attributes: {
            switch position.state {
                case .after_value, .attribute, .after_name, .before_name: { true };
                case _: { false };
            }
        };
        case .css: { position.state == .style };
        case .script: { position.state == .script };
    };
    if not is_whole {
        meta.fail_at(
            source,
            source.count,
            "this literal ends in another place than it began, as in an open tag, a quote or a `style`",
        );
    }
    return writes;
};

/// Writes the text between two holes and returns the position behind it.
const part_read := fn(
    writes: *mut meta.Code,
    source: String,
    start: u64,
    end: u64,
    language: Language,
    begun: Position,
) -> Position {
    if start == end {
        return begun;
    }
    let part := text.unescaped(source, start, end);
    writes.append(quote { append(&mut page, $part); });
    return position_after(&.{ source, start, text = part }, language, begun);
};

const rendered := fn(value: $T) -> Safe
requires T: Render
{
    return value.render();
};

/// The text of an address, escaped. A `String` is a type error here: `url.parse` and `url.parse_target` judge one.
const address_of := fn(address: url.Url) -> Safe {
    return escaped(f"{address}");
};

const address_of := fn(address: url.Target) -> Safe {
    return escaped(f"{address}");
};

/// A value of another type than its place takes is a type error at the hole.
const attributes_of := fn(value: Attributes) -> Attributes {
    return value;
};

const script_of := fn(value: Script) -> Script {
    return value;
};

const css_of := fn(value: Css) -> Css {
    return value;
};

const css_of := fn(value: $T) -> Css
requires T: Numeric
{
    return .{ source = f"{value}" };
};

const append := fn(page: *mut io.Writer, part: String) {
    if page.write(part) is .error(_) {
        meta.trap(.out_of_memory, "no memory is left for HTML");
    }
};

/// The text with `& < > " '` replaced. A text with none of them is its own escape, so it is returned as it stands and
/// no writer is made.
const escaped := fn(source: String) -> Safe {
    let bytes := source.bytes();
    let first := replacement_first(bytes);
    if first == bytes.count {
        return .{ source };
    }
    let mut page := io.Writer.into(context.temporary);
    let mut start: u64 = 0;
    for index in first .. bytes.count {
        let replacement := replacement_of(bytes[index]);
        if replacement.count > 0 {
            // Each of the five is one byte, so both ends of the slice lie between two characters.
            append(&mut page, source[start .. index]);
            append(&mut page, replacement);
            start = index + 1;
        }
    }
    append(&mut page, source[start..]);
    return .{ source = page.written() };
};

/// What stands for a byte in escaped text, empty for a byte that needs none.
const replacement_of := fn(byte: u8) -> String {
    return switch byte {
        case '&': { "&amp;" };
        case '<': { "&lt;" };
        case '>': { "&gt;" };
        case '"': { "&quot;" };
        case '\'': { "&#39;" };
        case _: { "" };
    };
};

/// The index of the first byte that needs a replacement, `bytes.count` when none does.
const replacement_first := fn(bytes: Slice(*u8)) -> u64 {
    for index in 0 .. bytes.count {
        if replacement_of(bytes[index]).count > 0 {
            return index;
        }
    }
    return bytes.count;
};

// Reading the literals

/// What a hole takes where it stands.
const Place := enum {
    text;
    address;
    attributes;
    css;
    css_quoted;
    script;
};

/// The states of a browser's tokenizer that a literal may reach.
const State := enum {
    text;
    tag_name;
    before_name;
    attribute;
    after_name;
    before_value;
    quoted;
    unquoted;
    after_value;
    comment;
    declaration;
    /// Inside `title` and `textarea`, where a tag is text and an escape still counts.
    words;
    style;
    script;
    /// Inside an element whose text no escape reaches.
    raw;
};

/// How far the address in an attribute is known.
const Lead := enum {
    start;
    /// It begins with a word, which a `:` would make a scheme.
    word;
    /// It begins with one `/`, or with a hole, which may be `/` alone, and a `/`. A second one would make a host.
    slash;
    /// A hole gave its beginning.
    given;
    /// Its scheme or its path stands, so what follows cannot change what it is.
    settled;
    /// Its scheme is none that is known to run no script, or it begins with a host and no scheme.
    foreign;
};

const Position := struct {
    state: State;
    is_end_tag: b8 = false;
    /// The names in small letters. The element stays while its text is read, and is empty in `css` and `script`.
    element: String = "";
    attribute: String = "";
    quote_byte: u8 = 0;
    lead: Lead = .start;
    /// Whether this tag has an `http-equiv`, which makes its `content` an instruction to the browser.
    has_http_equiv: b8 = false;
    /// Whether a hole that takes any text stood in the `content` of this `meta`.
    has_free_content: b8 = false;
    /// How many `svg` and `math` are open, where a browser reads what stands in a `script` as tags.
    foreign_depth: u64 = 0;
};

/// The text between two holes with its escapes read, and where it stands in the literal.
const Piece := struct {
    source: String;
    start: u64;
    text: String;
};

/// Elements whose text is no HTML.
const TEXT_ELEMENTS: struct {
    name: String;
    state: State;
}[9] = .{
    .{ name = "script", state = .script },
    .{ name = "style", state = .style },
    .{ name = "title", state = .words },
    .{ name = "textarea", state = .words },
    .{ name = "xmp", state = .raw },
    .{ name = "iframe", state = .raw },
    .{ name = "noembed", state = .raw },
    .{ name = "noframes", state = .raw },
    .{ name = "noscript", state = .raw },
};

/// Attributes that a browser follows, loads or sends a form to.
const ADDRESS_ATTRIBUTES: String[10] = .{
    "href",
    "xlink:href",
    "src",
    "action",
    "formaction",
    "data",
    "poster",
    "cite",
    "background",
    "manifest",
};

/// Attributes that hold several addresses, with spaces or commas between them.
const ADDRESS_LIST_ATTRIBUTES: String[4] = .{ "srcset", "imagesrcset", "ping", "attributionsrc" };

/// Schemes that an address may begin with before a hole.
const ADDRESS_SCHEMES: String[6] = .{ "http", "https", "ws", "wss", "mailto", "tel" };

/// What `animate` and `set` of SVG write into another attribute, which may be a `href`.
const ANIMATED_ATTRIBUTES: String[4] = .{ "to", "from", "by", "values" };

const fail := fn(piece: *Piece, index: u64, message: String) -> noreturn {
    meta.fail_at(piece.source, text.escaped_offset(piece.source, piece.start, index), message);
};

/// The position behind `piece`, which begins at `begun`.
const position_after := fn(piece: *Piece, language: Language, begun: Position) -> Position {
    let bytes := piece.text.bytes();
    let mut position := begun;
    // Where the name, the value or the comment that is read now began.
    let mut start: u64 = 0;
    let mut index: u64 = 0;
    while index < bytes.count limit none {
        let byte := bytes[index];
        switch position.state {
            case .text: {
                if byte == '<' {
                    start = tag_open(&mut position, piece, index);
                    index = start;
                    continue;
                }
            };
            case .tag_name, .before_name, .attribute, .after_name, .before_value, .unquoted, .after_value: {
                if position.state == .tag_name and (is_blank(byte) or byte == '/' or byte == '>') {
                    position.element = name_small(piece.text[start .. index]);
                } else if position.state == .attribute
                    and (is_blank(byte) or byte == '/' or byte == '>' or byte == '=') {
                        position.attribute = name_small(piece.text[start .. index]);
                        if position.attribute == "http-equiv" {
                            http_equiv_read(&mut position, piece, start);
                        }
                    }
                let previous := position.state;
                position.state = tag_step(&mut position, piece, index, language);
                if position.state != previous {
                    start = if position.state == .quoted { index + 1 } else { index };
                }
            };
            case .quoted: {
                if byte == position.quote_byte {
                    position.state = .after_value;
                } else if is_any(position.attribute, ADDRESS_ATTRIBUTES) {
                    position.lead = lead_after(position.lead, byte, bytes[start .. index]);
                } else if is_any(position.attribute, ADDRESS_LIST_ATTRIBUTES) {
                    position.lead = if is_blank(byte) or byte == ',' { .start } else { .foreign };
                } else if is_instruction(&position) and position.lead != .given {
                    position.lead = if begins_refresh(bytes[start .. index + 1]) { .start } else { .foreign };
                }
            };
            case .comment: {
                let inside := bytes[start .. index];
                if byte == '>'
                    and (inside.count == 0
                    or (inside.count == 1 and inside[0] == '-')
                    or text.ends_with(inside, "--".bytes())
                    or text.ends_with(inside, "--!".bytes())) {
                        position.state = .text;
                    }
            };
            case .declaration: {
                if byte == '>' {
                    position.state = .text;
                }
            };
            case .words, .style, .script, .raw: {
                if byte == '<' and ends_element(&position, piece, index) {
                    position.state = .tag_name;
                    position.is_end_tag = true;
                    start = index + 2;
                    index = start;
                    continue;
                }
            };
        }
        index += 1;
    }
    if position.state == .tag_name {
        position.element = name_small(piece.text[start..]);
    }
    return position;
};

/// Reads the `<` at `at` in a text and returns where reading goes on: at the name, or behind what opens a comment.
const tag_open := fn(position: *mut Position, piece: *Piece, at: u64) -> u64 {
    let rest := piece.text.bytes()[at + 1..];
    if rest.count == 0 {
        fail(piece, at, "a `<` before a hole or at the end: write `&lt;` for the sign");
    }
    if text.is_letter(rest[0]) {
        position.state = .tag_name;
        position.is_end_tag = false;
        position.has_http_equiv = false;
        position.has_free_content = false;
        return at + 1;
    }
    if text.starts_with(rest, "!--".bytes()) {
        position.state = .comment;
        return at + 4;
    }
    if rest.count >= 8 and text.equal_ignore_ascii_case(rest[..8], "!doctype".bytes()) {
        position.state = .declaration;
        return at + 9;
    }
    if rest[0] == '/' {
        if rest.count == 1 or not text.is_letter(rest[1]) {
            fail(piece, at, "`</` without the name of its element");
        }
        position.state = .tag_name;
        position.is_end_tag = true;
        return at + 2;
    }
    if rest[0] == '!' or rest[0] == '?' {
        fail(piece, at, "a browser takes this for a comment: write `<!-- -->`, or `&lt;` for the sign");
    }
    return at + 1;
};

/// The state behind the byte at `at` of a tag, outside its quotes.
const tag_step := fn(position: *mut Position, piece: *Piece, at: u64, language: Language) -> State {
    let byte := piece.text.bytes()[at];
    let state := position.state;
    if byte == '>' {
        if state == .before_value {
            fail(piece, at, "this attribute has a `=` and no value");
        }
        if language == .attributes {
            fail(piece, at, "attributes stand inside a tag, which they do not end");
        }
        return content_state(position, piece, at);
    }
    if state == .unquoted {
        if is_blank(byte) {
            return .before_name;
        }
        if byte == '"' or byte == '\'' or byte == '<' or byte == '=' or byte == '`' {
            fail(piece, at, "a value that holds this stands in quotes");
        }
        return .unquoted;
    }
    if state == .before_value {
        if is_blank(byte) {
            return .before_value;
        }
        if byte == '"' or byte == '\'' {
            position.quote_byte = byte;
            position.lead = if is_instruction(position) { .foreign } else { .start };
            return .quoted;
        }
        if byte == '=' or byte == '<' or byte == '`' {
            fail(piece, at, "a value that begins with this stands in quotes");
        }
        return .unquoted;
    }
    if is_blank(byte) {
        return if state == .attribute or state == .after_name { .after_name } else { .before_name };
    }
    if byte == '/' {
        return .before_name;
    }
    if byte == '=' {
        if state != .attribute and state != .after_name {
            fail(piece, at, "a `=` without the name of its attribute");
        }
        return .before_value;
    }
    if byte == '"' or byte == '\'' or byte == '<' {
        fail(piece, at, "in a tag a quote stands behind the `=` of an attribute, and a `<` only in quotes");
    }
    if state == .after_value {
        fail(piece, at, "a space stands between two attributes, and before the first of an `attributes` literal");
    }
    return if state == .tag_name { .tag_name } else { .attribute };
};

/// The state behind the `>` at `at`, which ends a tag.
const content_state := fn(position: *mut Position, piece: *Piece, at: u64) -> State {
    let element := position.element;
    let is_foreign := element == "svg" or element == "math";
    if position.is_end_tag {
        position.foreign_depth -= if is_foreign and position.foreign_depth > 0 { 1 } else { 0 };
        return .text;
    }
    // `<svg/>` ends where it begins. In `<svg a=b/>` the `/` belongs to the value.
    let is_closed := position.state == .before_name and at > 0 and piece.text.bytes()[at - 1] == '/';
    position.foreign_depth += if is_foreign and not is_closed { 1 } else { 0 };
    if element == "plaintext" {
        fail(piece, at, "nothing ends a `plaintext`, not even the page");
    }
    for known in TEXT_ELEMENTS {
        if known.name == element {
            if position.foreign_depth > 0 and (known.state == .script or known.state == .raw) {
                fail(piece, at, "in an `svg` a browser reads the text of this element as tags: put it outside");
            }
            return known.state;
        }
    }
    return .text;
};

/// Whether the `<` at `at` begins the end tag of the element whose text is read.
const ends_element := fn(position: *Position, piece: *Piece, at: u64) -> b8 {
    let rest := piece.text.bytes()[at + 1..];
    if rest.count == 0 {
        fail(piece, at, "a `<` before a hole or at the end, where what follows could make it a tag");
    }
    if rest[0] == '/' {
        if position.element.count == 0 {
            fail(piece, at, "`</` could end the element this stands in: write `<\\/`");
        }
        let name_end := 1 + position.element.count;
        if rest.count >= name_end and text.equal_ignore_ascii_case(rest[1 .. name_end], position.element.bytes()) {
            if rest.count == name_end {
                fail(piece, at, "this end tag has no `>`");
            }
            let after := rest[name_end];
            if is_blank(after) or after == '/' or after == '>' {
                return true;
            }
        }
    }
    let could_open := rest[0] == '/' or rest[0] == '!' or rest[0] == '?' or text.is_letter(rest[0]);
    if could_open and position.state != .raw {
        // In an `svg` these three hold tags, and nothing here says where a page puts them.
        fail(
            piece,
            at,
            "a `<` right before this could open a tag: write `&lt;` in a title, `< ` in CSS or code, `\\x3C` in a script's text",
        );
    }
    return false;
};

/// Notes the `http-equiv` whose name begins at `at`.
const http_equiv_read := fn(position: *mut Position, piece: *Piece, at: u64) {
    if position.element.count == 0 {
        fail(piece, at, "`http-equiv` stands in its `meta`, where the `content` beside it is known");
    }
    if position.has_free_content {
        fail(piece, at, "`http-equiv` stands before a `content` with a hole");
    }
    position.has_http_equiv = true;
};

/// Whether the attribute is a `content` that the browser obeys.
const is_instruction := fn(position: *Position) -> b8 {
    return position.element == "meta" and position.attribute == "content" and position.has_http_equiv;
};

/// Whether `value` is `0; url=` with any number of seconds, behind which the address of a refresh begins.
const begins_refresh := fn(value: Slice(*u8)) -> b8 {
    let mut end: u64 = 0;
    while end < value.count and value[end] >= '0' and value[end] <= '9' limit iterations value.count {
        end += 1;
    }
    if end == 0 or end == value.count or value[end] != ';' {
        return false;
    }
    end += 1;
    while end < value.count and is_blank(value[end]) limit iterations value.count {
        end += 1;
    }
    return text.equal_ignore_ascii_case(value[end..], "url=".bytes());
};

/// How far an address is known behind `byte`, when `word` stands before it.
const lead_after := fn(lead: Lead, byte: u8, word: Slice(*u8)) -> Lead {
    let settles := byte == '/' or byte == '?' or byte == '#';
    return switch lead {
        case .settled: { .settled };
        // A second `/` begins a host, and so do a `\`, `&#47;` and one behind a line end, which a browser drops.
        case .slash: {
            if byte == '/' or byte == '\\' or byte <= ' ' or byte == '&' {
                .foreign
            } else {
                .settled
            }
        };
        case .foreign: { .foreign };
        case .given: {
            if byte == '/' {
                .slash
            } else if settles {
                .settled
            } else {
                .foreign
            }
        };
        case .start, .word: {
            if byte == '/' and lead == .start {
                .slash
            } else if settles or (byte == ':' and is_known_scheme(word)) {
                .settled
            } else if byte <= ' ' or byte == '&' or byte == ':' or byte == '\\' {
                // A browser drops spaces, reads `&#58;` as a `:` and a `\` as a `/`.
                .foreign
            } else {
                .word
            }
        };
    };
};

/// What the hole at `offset` takes, and the position behind it.
const hole_place := fn(position: *mut Position, source: String, offset: u64) -> Place {
    switch position.state {
        case .text, .words: { return .text; };
        case .style: { return .css; };
        case .script: { return .script; };
        case .tag_name, .before_name, .attribute, .after_name, .after_value: {
            if position.is_end_tag {
                meta.fail_at(source, offset, "an end tag has no attributes");
            }
            position.state = .after_value;
            return .attributes;
        };
        case .quoted: { return value_place(position, source, offset); };
        case .before_value, .unquoted: {
            meta.fail_at(source, offset, "a value with a hole stands in quotes: a space would end it otherwise");
        };
        case .comment, .declaration, .raw: {
            meta.fail_at(source, offset, "no hole can stand here, since no escape hides where this ends");
        };
    }
};

const value_place := fn(position: *mut Position, source: String, offset: u64) -> Place {
    let attribute := position.attribute;
    let element := position.element;
    // An `attributes` literal does not know its tag, so each name counts there as in the tag where it does most.
    let is_animated := (element == "animate" or element == "set" or element.count == 0)
        and is_any(attribute, ANIMATED_ATTRIBUTES);
    if attribute == "srcdoc" or text.starts_with(attribute, "on") or is_animated {
        meta.fail_at(source, offset, "the browser runs this attribute, and no escape makes a value safe there");
    }
    if attribute == "style" {
        return .css_quoted;
    }
    if attribute == "http-equiv" or (attribute == "content" and element.count == 0) {
        meta.fail_at(source, offset, "a `meta` can send the browser elsewhere with this: write it whole, in its tag");
    }
    let is_refresh := is_instruction(position);
    if is_refresh or is_any(attribute, ADDRESS_LIST_ATTRIBUTES) {
        if position.lead != .start {
            meta.fail_at(
                source,
                offset,
                if is_refresh {
                    "beside `http-equiv` a hole is the address of a refresh: `0; url={address}`"
                } else {
                    "in a list of addresses a hole is a whole one, behind a space or a comma"
                },
            );
        }
        position.lead = .given;
        return .address;
    }
    if not is_any(attribute, ADDRESS_ATTRIBUTES) {
        position.has_free_content = position.has_free_content or (element == "meta" and attribute == "content");
        return .text;
    }
    switch position.lead {
        case .settled: { return .text; };
        case .start: {
            position.lead = .given;
            return .address;
        };
        case .slash: {
            meta.fail_at(source, offset, "`/` and a value may be `//host`: give the whole address as a `url.Target`");
        };
        case .word, .given, .foreign: {
            meta.fail_at(
                source,
                offset,
                "what stands before this hole does not settle the address: end it with `/`, `?` or `#`",
            );
        };
    }
};

/// What HTML calls a space, which leaves the vertical tab out.
const is_blank := fn(byte: u8) -> b8 {
    return byte == ' ' or byte == '\t' or byte == '\n' or byte == 0x0C or byte == 0x0D;
};

const is_any := fn(name: String, known: Slice(*String)) -> b8 {
    return known |> iter.any(fn(one) *one == name);
};

const is_known_scheme := fn(word: Slice(*u8)) -> b8 {
    return ADDRESS_SCHEMES |> iter.any(fn(scheme) text.equal_ignore_ascii_case(scheme.bytes(), word));
};

const name_small := fn(name: String) -> String {
    let .value(small) := text.to_ascii_lower(meta.arena(), name) else {
        meta.trap(.out_of_memory, "the compiler's memory is full");
    };
    return small;
};
