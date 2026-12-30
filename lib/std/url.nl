//! URLs, parsed once where the text arrives, R-172, and percent encoding. What takes a `Url` or a `Target` holds one
//! only if the text passed every check below, and both are views into it that cost no memory.
//!
//! The grammar is strict RFC 3986. Browsers follow the WHATWG standard, which repairs: it turns `\` into `/` and reads
//! `0x7f.1` as an address, and each repair is a place where two parsers disagree about what a URL means, the bug behind
//! request forgery and cache poisoning. Here nothing is repaired. A URL built through `percent_encode` always passes.
scope url;

const arena := scope "std/arena";
const convert := scope "std/convert";
const error := scope "std/error";
const io := scope "std/io";
const meta := scope "std/meta";
const text := scope "std/text";

/// The longest text accepted, the limit links on the web already keep to.
pub const URL_BYTES_MAX := 2048;

/// RFC 1035's 255 octets on the wire are 253 characters written out.
const HOST_BYTES_MAX := 253;
const HOST_LABEL_BYTES_MAX := 63;
const IPV6_BYTES_MAX := 45;
const IPV6_GROUPS := 8;
const IPV6_GROUP_DIGITS_MAX := 4;
const PORT_DIGITS_MAX := 5;

const HEX_DIGITS_UPPER := "0123456789ABCDEF";

/// Any other scheme makes a different promise about what happens when the URL is followed, and is refused.
pub const Scheme := enum {
    http;
    https;
    ws;
    wss;
};

const SCHEMES: Scheme[4] = .{ .http, .https, .ws, .wss };

pub const Scheme.name := fn(scheme: Scheme) -> String {
    return switch scheme {
        case .http: { "http" };
        case .https: { "https" };
        case .ws: { "ws" };
        case .wss: { "wss" };
    };
};

pub const HostKind := enum {
    name;
    ipv4;
    /// Held without its brackets.
    ipv6;
};

/// The rule a refused text broke and the offset of the byte it broke it at. It prints what had to stand there and never
/// the text, which may hold a password or a token.
pub const ParseError := union {
    empty: u64;
    /// The offset is the limit, `URL_BYTES_MAX`.
    too_long: u64;
    /// A byte below space or DEL, raw or, where that has no place, escaped. An escaped zero byte has none anywhere.
    control_character: u64;
    space: u64;
    /// A byte the grammar has no place for here, every one past ASCII among them.
    character: u64;
    escape_malformed: u64;
    scheme_missing: u64;
    scheme_unknown: u64;
    /// No `//` after the scheme, so `http:example` is refused rather than guessed at.
    authority_missing: u64;
    host_empty: u64;
    host_too_long: u64;
    /// An empty or overlong label, a byte outside letters, digits, `-` and `_`, a `-` at a label's end, or a number
    /// that is no dotted quad.
    host_malformed: u64;
    ipv6_malformed: u64;
    port_malformed: u64;
    port_out_of_range: u64;
    path_not_absolute: u64;
    /// `%2F`, which decoded would move a segment's end that every check before it kept to.
    path_escaped_slash: u64;
    /// A `.` or `..` segment, however it is spelled.
    path_dot_segment: u64;
    /// `//` at the start, which reads as a host to whatever resolves the path as a reference.
    path_double_slash: u64;
    /// An escaped letter, digit or one of `-._~`: the same path as its plain spelling, and a prefix match before this
    /// parser would not see that.
    path_escaped_unreserved: u64;
};

pub const ParseError.unexpected := fn(failure: *ParseError) -> text.Unexpected {
    return switch *failure {
        case .empty(offset): { .{ offset, expected = "a URL" } };
        case .too_long(offset): { .{ offset, expected = "the end, a URL holding at most 2048 bytes" } };
        case .control_character(offset): { .{ offset, expected = "no control character" } };
        case .space(offset): { .{ offset, expected = "no space, which is written %20" } };
        case .character(offset): { .{ offset, expected = "a character that may stand unescaped here" } };
        case .escape_malformed(offset): { .{ offset, expected = "two hexadecimal digits after the %" } };
        case .scheme_missing(offset): { .{ offset, expected = "a scheme and a colon" } };
        case .scheme_unknown(offset): { .{ offset, expected = "http, https, ws or wss" } };
        case .authority_missing(offset): { .{ offset, expected = "// and a host" } };
        case .host_empty(offset): { .{ offset, expected = "a host" } };
        case .host_too_long(offset): { .{ offset, expected = "a host of at most 253 characters" } };
        case .host_malformed(offset): .{ offset, expected = "labels of letters, digits, - and _, or a dotted quad" };
        case .ipv6_malformed(offset): { .{ offset, expected = "an IPv6 address in brackets" } };
        case .port_malformed(offset): { .{ offset, expected = "a decimal port without leading zeros" } };
        case .port_out_of_range(offset): { .{ offset, expected = "a port from 1 to 65535" } };
        case .path_not_absolute(offset): { .{ offset, expected = "a path that starts with /" } };
        case .path_escaped_slash(offset): { .{ offset, expected = "no escaped / in a path segment" } };
        case .path_dot_segment(offset): { .{ offset, expected = "a path segment other than . and .." } };
        case .path_double_slash(offset): { .{ offset, expected = "a single / at the path's start" } };
        case .path_escaped_unreserved(offset): { .{ offset, expected = "an unescaped letter, digit or one of -._~" } };
    };
};

pub const ParseError.format := fn(
    failure: *ParseError,
    out: *mut io.Writer,
    options: text.Options,
) -> Result(void, error.Error) {
    return failure.unexpected().format(out, options);
};

/// What a URL is made of. `path`, `query` and `fragment` are still escaped.
pub const Parts := struct {
    scheme: Scheme;
    host_kind: HostKind;
    host: String;
    port: ?u16;
    /// `user:password@` stood before the host. It is noticed and not kept, since a password in a URL ends in logs.
    has_userinfo: b8;
    /// Empty when nothing follows the host.
    path: String;
    /// Without its `?`. A `?` with nothing after it is an empty query, and none is `.none`; so with `#`.
    query: ?String;
    fragment: ?String;
};

/// An absolute URL that passed `parse`.
@opaque
pub const Url := struct {
    checked: Parts;
};

pub const Url.parts := fn(url: Url) -> Parts {
    return url.checked;
};

/// `reference`, a `Location` or a link of a page, as the absolute URL it means from `base`, RFC 3986 section 5.2. It is
/// text still, which `parse` judges. One with a scheme of its own is given back as it is.
pub const Url.resolve := fn(
    base: Url,
    reference: String,
    memory: *mut arena.Arena,
) -> Result(String, arena.OutOfMemory) {
    let bytes := reference.bytes();
    let word := scheme_word(bytes);
    if word > 0 and word < bytes.count and bytes[word] == ':' {
        return reference.copy(memory);
    }

    let parts := base.parts();
    let has_host := text.starts_with(reference, "//");
    let host_end := if has_host { end_find(bytes, 2, "/?#") } else { 0 };
    let path_end := end_find(bytes, host_end, "?#");
    let named := reference[host_end .. path_end];
    let kept := parts.path[..text.find_last(parts.path, "/").or(0)];
    let query := if path_end == 0 and not text.starts_with(reference, "?") { parts.query } else { .none };
    let authority_bytes_max := if has_host { host_end } else { parts.host.count + HOST_PORT_EXTRA_BYTES };
    let query_bytes := if let .some(own) := query { own.count + 1 } else { 0 };

    // One buffer holds the whole URL, written in order, so the text is made once.
    let mut buffer := text.Buffer.create(memory);
    buffer.reserve(
        parts.scheme.name().count + 3 + authority_bytes_max + parts.path.count + named.count + 1 + query_bytes +
            (reference.count - path_end),
    )!;
    buffer.write(parts.scheme.name())!;
    buffer.write("://")!;
    if has_host {
        buffer.write(reference[2 .. host_end])!;
    } else {
        if parts.host_kind == .ipv6 {
            buffer.write("[")!;
        }
        buffer.write(parts.host)!;
        if parts.host_kind == .ipv6 {
            buffer.write("]")!;
        }
        if let .some(port) := parts.port {
            buffer.write(":")!;
            port_write(&mut buffer, port)!;
        }
    }
    if has_host or text.starts_with(named, "/") {
        path_write(&mut buffer, .{ named })!;
    } else if named.count == 0 {
        buffer.write(parts.path)!;
    } else {
        path_write(&mut buffer, .{ named, before = kept })!;
    }
    if let .some(own) := query {
        buffer.write("?")!;
        buffer.write(own)!;
    }
    buffer.write(reference[path_end..])!;
    return buffer.view();
};

/// The bytes after the host that a port and the brackets of an address take: `[`, `]`, `:` and five digits.
const HOST_PORT_EXTRA_BYTES := 8;

const DIGITS := "0123456789";

/// The digits of `port` without leading zeros.
const port_write := fn(buffer: *mut text.Buffer, port: u16) -> Result(void, arena.OutOfMemory) {
    let mut place: u64 = 10_000;
    let mut has_started := false;
    loop limit iterations PORT_DIGITS_MAX {
        let digit := (u64.(port) / place) % 10;
        if digit > 0 or has_started or place == 1 {
            buffer.write(DIGITS[digit ..= digit])!;
            has_started = true;
        }
        if place == 1 {
            break;
        }
        place = place / 10;
    }
};

/// The path of a reference: `before`, then a `/` and `named`, when `before` is given.
const PathParts := struct {
    named: String;
    before: ?String = .none;
};

/// Writes the path without its `.` and `..`, RFC 3986 section 5.2.4: each `..` takes the segment before it along, and
/// one with nothing before it is dropped. Each segment is written as it comes, and a `..` cuts the buffer back to the
/// `/` before the last one written.
const path_write := fn(buffer: *mut text.Buffer, parts: PathParts) -> Result(void, arena.OutOfMemory) {
    let path_start := buffer.view().count;
    let mut segments: u64 = 0;
    let mut ends_open := false;
    if let .some(before) := parts.before {
        dots_write(buffer, path_start, &mut segments, &mut ends_open, before)!;
    }
    dots_write(buffer, path_start, &mut segments, &mut ends_open, parts.named)!;
    // A last `.` or `..` leaves the path ending in a `/`.
    if ends_open and segments > 0 {
        buffer.write("/")!;
    }
};

/// The segments of `path`, which a `before` and `named` of `PathParts` continue where the one before stopped.
const dots_write := fn(
    buffer: *mut text.Buffer,
    path_start: u64,
    segments: *mut u64,
    ends_open: *mut b8,
    path: String,
) -> Result(void, arena.OutOfMemory) {
    for segment in text.split(path, "/") {
        *ends_open = segment == "." or segment == "..";
        if segment == ".." {
            // The first segment is the empty one before the first `/`.
            if *segments > 1 {
                let last_slash := text.find_last(buffer.view()[path_start..], "/").or(0);
                buffer.truncate(path_start + last_slash);
                *segments -= 1;
            }
        } else if segment != "." {
            if *segments > 0 {
                buffer.write("/")!;
            }
            buffer.write(segment)!;
            *segments += 1;
        }
    }
};

/// The target of an HTTP request in RFC 9112's origin form, an absolute path and maybe a query, that passed
/// `parse_target`. Both are still escaped.
@opaque
pub const Target := struct {
    path_checked: String;
    query_checked: ?String;
};

pub const Target.path := fn(target: Target) -> String {
    return target.path_checked;
};

pub const Target.query := fn(target: Target) -> ?String {
    return target.query_checked;
};

/// How many bytes of the start could be a scheme's name, a letter first. It is one only before a `:`.
const scheme_word := fn(bytes: Slice(*u8)) -> u64 {
    if bytes.count == 0 or not text.is_letter(bytes[0]) {
        return 0;
    }
    let mut end: u64 = 1;
    while end < bytes.count and is_scheme_byte(bytes[end]) limit none {
        end += 1;
    }
    return end;
};

/// Parses an absolute URL of one of the schemes of `Scheme`.
pub const parse := fn(source: String) -> Result(Url, ParseError) {
    alphabet_check(source)!;

    let bytes := source.bytes();
    let colon := scheme_word(bytes);
    if colon == 0 or colon == bytes.count or bytes[colon] != ':' {
        return .error(.scheme_missing(colon));
    }
    let .some(scheme) := scheme_named(source[..colon]) else {
        return .error(.scheme_unknown(0));
    };
    if not text.starts_with(source[colon + 1..], "//") {
        return .error(.authority_missing(colon + 1));
    }

    let authority_start := colon + 3;
    let authority_end := end_find(bytes, authority_start, "/?#");
    let authority := authority_parse(source, authority_start, authority_end)!;
    let rest := rest_parse(source, authority_end, true)!;
    return Url.{
        checked = .{
            scheme,
            host_kind = authority.host_kind,
            host = authority.host,
            port = authority.port,
            has_userinfo = authority.has_userinfo,
            path = rest.path,
            query = rest.query,
            fragment = rest.fragment,
        },
    };
};

/// Parses a request target. The `*`, absolute and authority forms belong to proxies and are refused, and so is a `#`,
/// since no client sends a fragment.
pub const parse_target := fn(source: String) -> Result(Target, ParseError) {
    alphabet_check(source)!;
    if source.bytes()[0] != '/' {
        return .error(.path_not_absolute(0));
    }
    let rest := rest_parse(source, 0, false)!;
    return Target.{ path_checked = rest.path, query_checked = rest.query };
};

/// Writes the URL so that parsing it gives an equal one, but for the userinfo. A query is written whole: a program that
/// carries a token in one logs `url.parts().path` or holds the URL in a type marked `#secret`, R-073.
pub const Url.format := fn(url: *Url, out: *mut io.Writer, _: text.Options) -> Result(void, error.Error) {
    let parts := url.parts();
    out.write(parts.scheme.name())!;
    out.write("://")!;
    if parts.host_kind is .ipv6 {
        out.write('[')!;
        out.write(parts.host)!;
        out.write(']')!;
    } else {
        out.write(parts.host)!;
    }
    if let .some(port) := parts.port {
        out.write(f":{port}")!;
    }
    out.write(parts.path)!;
    if let .some(query) := parts.query {
        out.write('?')!;
        out.write(query)!;
    }
    if let .some(fragment) := parts.fragment {
        out.write('#')!;
        out.write(fragment)!;
    }
};

pub const Target.format := fn(target: *Target, out: *mut io.Writer, _: text.Options) -> Result(void, error.Error) {
    out.write(target.path())!;
    if let .some(query) := target.query() {
        out.write('?')!;
        out.write(query)!;
    }
};

// Decoding

/// Every offset is one of the escaped text, where the byte or the escape that spells it stands.
pub const DecodeError := union {
    escape_malformed: text.Unexpected;
    /// A decoded zero byte, where C would end the text.
    zero_byte: text.Unexpected;
    invalid_utf8: text.Unexpected;
    out_of_memory;
};

const ESCAPE_EXPECTED := "two hexadecimal digits after the %";

/// Escapes every byte but letters, digits and `-._~`, so the result may stand in any part of a URL. A space is `%20`.
pub const percent_encode := fn(
    memory: *mut arena.Arena,
    bytes: Slice(*u8),
    site: meta.Location = meta.caller(),
) -> Result(String, arena.OutOfMemory) {
    let mut count: u64 = 0;
    for byte in bytes {
        count += if is_unreserved(byte) { 1 } else { 3 };
    }
    let digits := HEX_DIGITS_UPPER.bytes();
    let encoded := memory.push_uninitialized(u8, count, site)!;
    let mut at: u64 = 0;
    for index in 0 .. bytes.count {
        let byte := bytes[index];
        if is_unreserved(byte) {
            encoded[at] = byte;
            at += 1;
        } else {
            encoded[at] = '%';
            encoded[at + 1] = digits[byte >> 4];
            encoded[at + 2] = digits[byte & 0x0F];
            at += 3;
        }
    }
    // Every byte written is ASCII.
    return String.{ start = encoded.start, count = encoded.count };
};

pub const percent_encode := fn(
    memory: *mut arena.Arena,
    value: String,
    site: meta.Location = meta.caller(),
) -> Result(String, arena.OutOfMemory) {
    return percent_encode(memory, value.bytes(), site);
};

/// The bytes `encoded` spells, any byte among them, zero included.
pub const percent_decode := fn(
    memory: *mut arena.Arena,
    encoded: String,
    site: meta.Location = meta.caller(),
) -> Result(Slice(*u8), union { escape_malformed: text.Unexpected; out_of_memory; }) {
    return bytes_decode(memory, encoded.bytes(), false, site);
};

/// A path or a fragment as the text it spells.
pub const component_decode := fn(
    memory: *mut arena.Arena,
    component: String,
    site: meta.Location = meta.caller(),
) -> Result(String, DecodeError) {
    return text_decode(memory, component, false, site);
};

/// A query's name or value as the text it spells, a `+` read as a space, as HTML forms write it.
pub const form_decode := fn(
    memory: *mut arena.Arena,
    part: String,
    site: meta.Location = meta.caller(),
) -> Result(String, DecodeError) {
    return text_decode(memory, part, true, site);
};

const Decoded := struct {
    byte: u8;
    count: u64;
};

/// The byte at `at` and how many bytes spell it, `.none` for a malformed escape.
const byte_decode := fn(bytes: Slice(*u8), at: u64, plus_is_space: b8) -> ?Decoded {
    let byte := bytes[at];
    if byte == '%' {
        if bytes.count - at < 3 {
            return .none;
        }
        let high := text.hex_digit_value(bytes[at + 1])?;
        let low := text.hex_digit_value(bytes[at + 2])?;
        return .{ byte = (high << 4) | low, count = 3 };
    }
    if byte == '+' and plus_is_space {
        return .{ byte = ' ', count = 1 };
    }
    return .{ byte, count = 1 };
};

const bytes_decode := fn(
    memory: *mut arena.Arena,
    encoded: Slice(*u8),
    plus_is_space: b8,
    site: meta.Location,
) -> Result(Slice(*u8), union { escape_malformed: text.Unexpected; out_of_memory; }) {
    // Decoding never grows a text.
    let decoded := memory.push_uninitialized(u8, encoded.count, site)!;
    let mut at: u64 = 0;
    let mut written: u64 = 0;
    while at < encoded.count limit iterations encoded.count {
        let .some(next) := byte_decode(encoded, at, plus_is_space) else {
            return .error(.escape_malformed(.{ offset = at, expected = ESCAPE_EXPECTED }));
        };
        decoded[written] = next.byte;
        written += 1;
        at += next.count;
    }
    return decoded[..written];
};

const text_decode := fn(
    memory: *mut arena.Arena,
    encoded: String,
    plus_is_space: b8,
    site: meta.Location,
) -> Result(String, DecodeError) {
    let source := encoded.bytes();
    let decoded := bytes_decode(memory, source, plus_is_space, site)!;
    for index in 0 .. decoded.count {
        if decoded[index] == 0 {
            let offset := encoded_offset(source, index, plus_is_space);
            return .error(.zero_byte(.{ offset, expected = "no escaped zero byte" }));
        }
    }
    if let .some(unexpected) := text.utf8_unexpected(decoded) {
        let offset := encoded_offset(source, unexpected.offset, plus_is_space);
        return .error(.invalid_utf8(.{ offset, expected = unexpected.expected }));
    }
    return .value(.{ start = decoded.start, count = decoded.count });
};

/// Where in `encoded`, which decodes, the byte `decoded_offset` of its decoded form is spelled.
const encoded_offset := fn(encoded: Slice(*u8), decoded_offset: u64, plus_is_space: b8) -> u64 {
    let mut at: u64 = 0;
    for _ in 0 .. decoded_offset {
        at += byte_decode(encoded, at, plus_is_space).or(.{ byte = 0, count = 1 }).count;
    }
    return at;
};

// Queries

/// One `name=value` of a query, both still escaped, for `form_decode`. A name without `=` has an empty value.
pub const QueryPair := struct {
    name: String;
    value: String;
    /// Where the pair starts in the query, the value `name.count + 1` bytes after it.
    offset: u64;
};

/// The walk of `query_pairs`.
@opaque
pub const QueryPairs := struct {
    parts: text.Split;
    /// Where the next part starts in the query.
    position: u64 = 0;
};

pub const QueryPairs.Item := QueryPair;

/// The pairs of a query in order. Empty ones, as `a&&b` and a trailing `&` hold, name nothing and are left out.
pub const query_pairs := fn(query: String) -> QueryPairs {
    return .{ parts = text.split(query, '&') };
};

pub const QueryPairs.walk := fn(pairs: QueryPairs) -> QueryPairs {
    return pairs;
};

pub const QueryPairs.next := fn(pairs: *mut QueryPairs) -> ?QueryPair {
    loop limit none {
        let part := pairs.parts.next()?;
        let offset := pairs.position;
        pairs.position += part.count + 1;
        if part.count > 0 {
            let (name, value) := text.cut(part, '=').or((part, ""));
            return .{ name, value, offset };
        }
    }
};

/// Every offset is one of the query.
pub const QueryError := union {
    escape_malformed: text.Unexpected;
    zero_byte: text.Unexpected;
    invalid_utf8: text.Unexpected;
    /// The offset of the second parameter of the name.
    name_repeated: text.Unexpected;
    out_of_memory;
};

/// The decoded value of the parameter `name`, `.none` without one. A name given twice is an error, since a proxy that
/// takes the last and a handler that takes the first would disagree.
pub const query_find := fn(
    memory: *mut arena.Arena,
    query: String,
    name: String,
    site: meta.Location = meta.caller(),
) -> Result(?String, QueryError) {
    let mut found: ?QueryPair = .none;
    for pair in query_pairs(query) {
        if form_equal(pair.name, name) {
            if found is .some {
                return .error(.name_repeated(.{ offset = pair.offset, expected = "each parameter once" }));
            }
            found = pair;
        }
    }
    let .some(pair) := found else {
        return .value(.none);
    };
    let value_start := pair.offset + pair.name.count + 1;
    switch form_decode(memory, pair.value, site) {
        case .value(decoded): { return .value(.some(decoded)); };
        case .error(.escape_malformed(at)): { return .error(.escape_malformed(moved(at, value_start))); };
        case .error(.zero_byte(at)): { return .error(.zero_byte(moved(at, value_start))); };
        case .error(.invalid_utf8(at)): { return .error(.invalid_utf8(moved(at, value_start))); };
        case .error(.out_of_memory): { return .error(.out_of_memory); };
    }
};

const moved := fn(unexpected: text.Unexpected, start: u64) -> text.Unexpected {
    return .{ offset = start + unexpected.offset, expected = unexpected.expected };
};

/// Whether `encoded` spells exactly `name`. A malformed escape spells nothing.
const form_equal := fn(encoded: String, name: String) -> b8 {
    let encoded_bytes := encoded.bytes();
    let name_bytes := name.bytes();
    let mut at: u64 = 0;
    let mut matched: u64 = 0;
    while at < encoded_bytes.count limit iterations encoded_bytes.count {
        let .some(next) := byte_decode(encoded_bytes, at, true) else {
            return false;
        };
        if matched == name_bytes.count or name_bytes[matched] != next.byte {
            return false;
        }
        matched += 1;
        at += next.count;
    }
    return matched == name_bytes.count;
};

// Checks

const is_unreserved := fn(byte: u8) -> b8 {
    return text.is_letter_or_digit(byte) or byte == '-' or byte == '.' or byte == '_' or byte == '~';
};

const is_sub_delimiter := fn(byte: u8) -> b8 {
    return switch byte {
        case '!', '$', '&', '\'', '(', ')', '*', '+', ',', ';', '=': { true };
        case _: { false };
    };
};

/// What stands unescaped in every part after the host, RFC 3986's `pchar` without its escapes.
const is_path_byte := fn(byte: u8) -> b8 {
    return is_unreserved(byte) or is_sub_delimiter(byte) or byte == ':' or byte == '@';
};

/// The rest of the grammar's alphabet.
const is_outside_path := fn(byte: u8) -> b8 {
    return switch byte {
        case '%', '/', '?', '#', '[', ']': { true };
        case _: { false };
    };
};

const is_scheme_byte := fn(byte: u8) -> b8 {
    return text.is_letter_or_digit(byte) or byte == '+' or byte == '-' or byte == '.';
};

const scheme_named := fn(name: String) -> ?Scheme {
    for scheme in SCHEMES {
        if text.equal_ignore_ascii_case(scheme.name(), name) {
            return *scheme;
        }
    }
    return .none;
};

/// The offset of the first byte from `start` on that is one of `ends`, or the count.
const end_find := fn(bytes: Slice(*u8), start: u64, ends: String) -> u64 {
    for at in start .. bytes.count {
        for end in ends.bytes() {
            if bytes[at] == *end {
                return at;
            }
        }
    }
    return bytes.count;
};

/// The length, then every byte against the grammar's whole alphabet. Where each may stand is for the checks of the
/// parts.
const alphabet_check := fn(source: String) -> Result(void, ParseError) {
    if source.count == 0 {
        return .error(.empty(0));
    }
    if source.count > URL_BYTES_MAX {
        return .error(.too_long(URL_BYTES_MAX));
    }
    let bytes := source.bytes();
    for at in 0 .. bytes.count {
        let byte := bytes[at];
        if text.is_control(byte) {
            return .error(.control_character(at));
        }
        if byte == ' ' {
            return .error(.space(at));
        }
        if not is_path_byte(byte) and not is_outside_path(byte) {
            return .error(.character(at));
        }
    }
};

/// Userinfo, a query or a fragment, the last two with `/` and `?` in them.
const component_check := fn(source: String, start: u64, end: u64, takes_slash: b8) -> Result(void, ParseError) {
    let bytes := source.bytes()[..end];
    let mut at := start;
    while at < end limit iterations URL_BYTES_MAX {
        let byte := bytes[at];
        let is_allowed := byte == '%' or is_path_byte(byte) or (takes_slash and (byte == '/' or byte == '?'));
        if not is_allowed {
            return .error(.character(at));
        }
        let .some(decoded) := byte_decode(bytes, at, false) else {
            return .error(.escape_malformed(at));
        };
        if decoded.byte == 0 {
            return .error(.control_character(at));
        }
        at += decoded.count;
    }
};

const path_check := fn(source: String, start: u64, end: u64) -> Result(void, ParseError) {
    if start == end {
        return .{};
    }
    let bytes := source.bytes()[..end];
    if bytes[start] != '/' {
        return .error(.path_not_absolute(start));
    }
    if end - start > 1 and bytes[start + 1] == '/' {
        return .error(.path_double_slash(start));
    }

    let mut segment := start + 1;
    // Counted after decoding, so `%2e%2e` is `..` here too. Refused and not resolved: a path that meant to climb names
    // nothing.
    let mut segment_bytes: u64 = 0;
    let mut segment_dots: u64 = 0;
    let mut at := segment;
    loop limit iterations URL_BYTES_MAX {
        if at == end or bytes[at] == '/' {
            if segment_dots == segment_bytes and (segment_dots == 1 or segment_dots == 2) {
                return .error(.path_dot_segment(segment));
            }
            if at == end {
                return .{};
            }
            at += 1;
            segment = at;
            segment_bytes = 0;
            segment_dots = 0;
            continue;
        }
        let byte := bytes[at];
        if byte != '%' and not is_path_byte(byte) {
            return .error(.character(at));
        }
        let .some(decoded) := byte_decode(bytes, at, false) else {
            return .error(.escape_malformed(at));
        };
        if decoded.byte == '/' {
            return .error(.path_escaped_slash(at));
        }
        if byte == '%' and is_unreserved(decoded.byte) {
            return .error(.path_escaped_unreserved(at));
        }
        if text.is_control(decoded.byte) {
            return .error(.control_character(at));
        }
        segment_bytes += 1;
        segment_dots += if decoded.byte == '.' { 1 } else { 0 };
        at += decoded.count;
    }
};

const Rest := struct {
    path: String;
    query: ?String;
    fragment: ?String;
};

/// The path, query and fragment from `start` to the end.
const rest_parse := fn(source: String, start: u64, takes_fragment: b8) -> Result(Rest, ParseError) {
    let bytes := source.bytes();
    let fragment_start := end_find(bytes, start, "#");
    if not takes_fragment and fragment_start < bytes.count {
        return .error(.character(fragment_start));
    }
    let path_end := end_find(bytes[..fragment_start], start, "?");
    path_check(source, start, path_end)!;

    let mut rest: Rest = .{ path = source[start .. path_end], query = .none, fragment = .none };
    if path_end < fragment_start {
        component_check(source, path_end + 1, fragment_start, true)!;
        rest.query = source[path_end + 1 .. fragment_start];
    }
    if fragment_start < bytes.count {
        // A second `#` has no place in a fragment and is refused here.
        component_check(source, fragment_start + 1, bytes.count, true)!;
        rest.fragment = source[fragment_start + 1..];
    }
    return rest;
};

const Authority := struct {
    host_kind: HostKind;
    host: String;
    port: ?u16;
    has_userinfo: b8;
};

/// Everything between `//` and the path: maybe a userinfo, the host, maybe a port.
const authority_parse := fn(source: String, start: u64, end: u64) -> Result(Authority, ParseError) {
    let bytes := source.bytes()[..end];
    if start == end {
        return .error(.host_empty(start));
    }

    // A second `@` has no place in a host, so `a@b@c` is refused there.
    let userinfo_end := end_find(bytes, start, "@");
    let has_userinfo := userinfo_end < end;
    if has_userinfo {
        component_check(source, start, userinfo_end, false)!;
    }
    let host_start := if has_userinfo { userinfo_end + 1 } else { start };

    if host_start < end and bytes[host_start] == '[' {
        let close := end_find(bytes, host_start, "]");
        if close == end or not is_ipv6(bytes[host_start + 1 .. close]) {
            return .error(.ipv6_malformed(host_start));
        }
        if close + 1 < end and bytes[close + 1] != ':' {
            return .error(.host_malformed(close + 1));
        }
        return Authority.{
            host_kind = .ipv6,
            host = source[host_start + 1 .. close],
            port = port_parse(bytes, close + 1)!,
            has_userinfo,
        };
    }

    let host_end := end_find(bytes, host_start, ":");
    if host_end == host_start {
        return .error(.host_empty(host_start));
    }
    return Authority.{
        host_kind = host_check(bytes[..host_end], host_start)!,
        host = source[host_start .. host_end],
        port = port_parse(bytes, host_end)!,
        has_userinfo,
    };
};

/// The port after the `:` at `colon`, `.none` where the authority ends there. One port has one spelling, so `host:` and
/// `host:0080` are refused.
const port_parse := fn(authority: Slice(*u8), colon: u64) -> Result(?u16, ParseError) {
    if colon == authority.count {
        return .value(.none);
    }
    let start := colon + 1;
    let digit_count := authority.count - start;
    if digit_count == 0 {
        return .error(.port_malformed(colon));
    }
    if digit_count > 1 and authority[start] == '0' {
        return .error(.port_malformed(start));
    }
    for at in start .. authority.count {
        if not text.is_digit(authority[at]) {
            return .error(.port_malformed(at));
        }
    }
    if digit_count > PORT_DIGITS_MAX {
        return .error(.port_out_of_range(start));
    }
    let mut port: u32 = 0;
    for at in start .. authority.count {
        port = port * 10 + (authority[at] - '0');
    }
    let .some(checked) := convert.checked(u16, port) else {
        return .error(.port_out_of_range(start));
    };
    if checked == 0 {
        return .error(.port_out_of_range(start));
    }
    return .value(.some(checked));
};

/// A host without brackets, from `start` to the end of `bytes`: a DNS name, or an address when its last label is a
/// number.
const host_check := fn(bytes: Slice(*u8), start: u64) -> Result(HostKind, ParseError) {
    if bytes.count - start > HOST_BYTES_MAX {
        return .error(.host_too_long(start));
    }
    let mut label := start;
    loop limit iterations HOST_BYTES_MAX {
        let label_end := end_find(bytes, label, ".");
        let label_count := label_end - label;
        // A trailing dot names the same host to DNS and another one to a comparison.
        if label_count == 0 or label_count > HOST_LABEL_BYTES_MAX {
            return .error(.host_malformed(label));
        }
        if bytes[label] == '-' or bytes[label_end - 1] == '-' {
            return .error(.host_malformed(label));
        }
        // No escapes: an escaped name is how a filter and a resolver come to disagree.
        for at in label .. label_end {
            let byte := bytes[at];
            if not text.is_letter_or_digit(byte) and byte != '-' and byte != '_' {
                return .error(.host_malformed(at));
            }
        }
        if label_end == bytes.count {
            break;
        }
        label = label_end + 1;
    }

    // To a resolver a last label that is a number makes the whole host an address, `1.2.3`, `2130706433` or `0x7f.1`.
    // Only the dotted quad is taken, so a filter compares the address the socket connects to.
    let last := bytes[label..];
    let is_hexadecimal := last.count > 1 and last[0] == '0' and text.to_ascii_lower(last[1]) == 'x';
    if not is_hexadecimal and not digits_only(last) {
        return .value(.name);
    }
    if not is_ipv4(bytes[start..]) {
        return .error(.host_malformed(start));
    }
    return .value(.ipv4);
};

const digits_only := fn(bytes: Slice(*u8)) -> b8 {
    for byte in bytes {
        if not text.is_digit(*byte) {
            return false;
        }
    }
    return true;
};

/// A dotted quad in the one spelling every resolver agrees on, four decimal octets without leading zeros.
const is_ipv4 := fn(bytes: Slice(*u8)) -> b8 {
    let mut octets: u32 = 0;
    let mut start: u64 = 0;
    loop limit iterations 5 {
        let end := end_find(bytes, start, ".");
        let octet := bytes[start .. end];
        if octet.count == 0 or octet.count > 3 or not digits_only(octet) or (octet.count > 1 and octet[0] == '0') {
            return false;
        }
        let mut value: u32 = 0;
        for index in 0 .. octet.count {
            value = value * 10 + (octet[index] - '0');
        }
        octets += 1;
        if value > 255 or octets > 4 {
            return false;
        }
        if end == bytes.count {
            return octets == 4;
        }
        start = end + 1;
    }
};

/// RFC 4291's text form, `::` at most once, a dotted quad allowed last, no zone.
const is_ipv6 := fn(bytes: Slice(*u8)) -> b8 {
    if bytes.count < 2 or bytes.count > IPV6_BYTES_MAX {
        return false;
    }
    let mut groups: u32 = 0;
    let mut is_compressed: b8 = false;
    let mut at: u64 = 0;
    if bytes[0] == ':' {
        if bytes[1] != ':' {
            return false;
        }
        is_compressed = true;
        at = 2;
    }
    while at < bytes.count limit iterations IPV6_BYTES_MAX {
        let start := at;
        while at < bytes.count and text.hex_digit_value(bytes[at]) is .some limit iterations IPV6_BYTES_MAX {
            at += 1;
        }
        if at < bytes.count and bytes[at] == '.' {
            // The dotted quad is the last thing in the address and stands for two groups.
            if not is_ipv4(bytes[start..]) {
                return false;
            }
            groups += 2;
            break;
        }
        if at == start or at - start > IPV6_GROUP_DIGITS_MAX {
            return false;
        }
        groups += 1;
        if at == bytes.count {
            break;
        }
        // A single `:` at the end stands before a group that is not there.
        if bytes[at] != ':' or at + 1 == bytes.count {
            return false;
        }
        at += 1;
        if bytes[at] == ':' {
            if is_compressed {
                return false;
            }
            is_compressed = true;
            at += 1;
        }
    }
    // `::` stands for at least one group of zeros.
    return if is_compressed { groups < IPV6_GROUPS } else { groups == IPV6_GROUPS };
};
