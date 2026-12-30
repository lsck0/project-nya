//! The headers of a message. One that carries a credential is a secret from the moment it is read or added, so no log,
//! span or crash report can show it, whoever wrote the code that added it.
scope headers;

const arena := scope "std/arena";
const error := scope "std/error";
const io := scope "std/io";
const message := scope "std/http/message";
const text := scope "std/text";

/// The most headers one message holds.
pub const HEADERS_MAX: u64 = 64;

pub const HeaderValue := union {
    open: String;
    secret: message.SecretText;
};

pub const Header := struct {
    /// Lower case in a request that was parsed, and as the program wrote it in one it builds. Every search ignores
    /// case.
    name: String;
    value: HeaderValue;
};

/// The headers of one message in the order they came.
pub const Headers := struct {
    entries: Header[HEADERS_MAX] = .{};
    used: u64 = 0;
};

pub const HeaderError := union {
    /// Not a token, with the offset of the byte that is none, 0 for an empty name.
    name_malformed: u64;
    /// A control character, a line break above all, which would end this header and begin another.
    value_malformed: u64;
    /// The message writes this one itself, since two of them, or a wrong one, move the place where the next message
    /// starts.
    reserved;
    /// Past `HEADERS_MAX`.
    too_many;
    out_of_memory;
};

/// The names a message writes itself.
const RESERVED: String[9] = .{
    "content-length",
    "transfer-encoding",
    "connection",
    "keep-alive",
    "proxy-connection",
    "te",
    "trailer",
    "upgrade",
    "date",
};

/// The names whose values are credentials, or name whoever holds one.
const SECRET: String[13] = .{
    "authorization",
    "proxy-authorization",
    "cookie",
    "set-cookie",
    "x-api-key",
    "api-key",
    "x-auth-token",
    "x-access-token",
    "x-csrf-token",
    "x-xsrf-token",
    "x-amz-security-token",
    "x-goog-api-key",
    "x-vault-token",
};

const is_among := fn(name: String, names: Slice(*String)) -> b8 {
    for one in names {
        if text.equal_ignore_ascii_case(*one, name) {
            return true;
        }
    }
    return false;
};

pub const is_reserved := fn(name: String) -> b8 {
    return is_among(name, RESERVED[..]);
};

pub const is_secret := fn(name: String) -> b8 {
    return is_among(name, SECRET[..]);
};

/// RFC 9110's `tchar`, what names, methods and cookies' names are made of.
pub const is_token_byte := fn(byte: u8) -> b8 {
    return switch byte {
        case '!', '#', '$', '%', '&', '\'', '*', '+', '-', '.', '^', '_', '`', '|', '~': { true };
        case _: { text.is_letter_or_digit(byte) };
    };
};

/// The offset of the first byte that keeps `source` from being a token, 0 for an empty one.
pub const token_unexpected := fn(source: Slice(*u8)) -> ?u64 {
    if source.count == 0 {
        return 0;
    }
    for offset in 0 .. source.count {
        if not is_token_byte(source[offset]) {
            return offset;
        }
    }
    return .none;
};

/// The offset of the first byte no header's value may hold: a control character other than a tab.
pub const value_unexpected := fn(source: Slice(*u8)) -> ?u64 {
    for offset in 0 .. source.count {
        if text.is_control(source[offset]) and source[offset] != '\t' {
            return offset;
        }
    }
    return .none;
};

/// The header as a message holds it, its value a secret where the name says so.
pub const Header.create := fn(name: String, value: String) -> Header {
    let held: HeaderValue = if is_secret(name) { .secret(.{ text = value }) } else { .open(value) };
    return .{ name, value = held };
};

/// The value for the code that sends it.
pub const Header.reveal := fn(header: *Header) -> String {
    return switch header.value {
        case .open(value): { value };
        case .secret(value): { value.reveal() };
    };
};

pub const Header.format := fn(header: *Header, out: *mut io.Writer, _: text.Options) -> Result(void, error.Error) {
    out.write(header.name)!;
    out.write(": ")!;
    out.write(
        switch header.value {
            case .open(value): { value };
            case .secret(_): { "<redacted>" };
        },
    )!;
};

pub const Headers.count := fn(headers: *Headers) -> u64 {
    return headers.used;
};

const Headers.first := fn(headers: *Headers, name: String) -> ?*Header {
    for index in 0 .. headers.used {
        if text.equal_ignore_ascii_case(headers.entries[index].name, name) {
            return .some(&headers.entries[index]);
        }
    }
    return .none;
};

/// The first header called `name`, any case. `.none` for a secret one too, which `find_secret` gives.
pub const Headers.find := fn(headers: *Headers, name: String) -> ?String {
    return switch headers.first(name)?.value {
        case .open(value): { .some(value) };
        case .secret(_): { .none };
    };
};

/// The first header called `name`, whether it is a secret or not.
pub const Headers.find_secret := fn(headers: *Headers, name: String) -> ?message.SecretText {
    return message.SecretText.{ text = headers.first(name)?.reveal() };
};

/// The header called `name`, an error where there are two: which of them counts is what two servers disagree about, so
/// what decides whom a request comes from is read with this.
pub const Headers.find_single := fn(
    headers: *Headers,
    name: String,
) -> Result(?message.SecretText, union { repeated; }) {
    if headers.count_of(name) > 1 {
        return .error(.repeated);
    }
    return .value(headers.find_secret(name));
};

/// How many are called `name`.
pub const Headers.count_of := fn(headers: *Headers, name: String) -> u64 {
    let mut count: u64 = 0;
    for index in 0 .. headers.used {
        if text.equal_ignore_ascii_case(headers.entries[index].name, name) {
            count += 1;
        }
    }
    return count;
};

/// Whether the comma separated headers called `name` list `token`, any case, over all their lines.
pub const Headers.lists := fn(headers: *Headers, name: String, token: String) -> b8 {
    for index in 0 .. headers.used {
        let header := &headers.entries[index];
        if text.equal_ignore_ascii_case(header.name, name) {
            for part in text.split(header.reveal(), ',') {
                if text.equal_ignore_ascii_case(text.trim(part), token) {
                    return true;
                }
            }
        }
    }
    return false;
};

/// Adds a header whose bytes were checked before, for the parsers.
pub const Headers.push := fn(headers: *mut Headers, header: Header) -> Result(void, HeaderError) {
    if headers.used == HEADERS_MAX {
        return .error(.too_many);
    }
    headers.entries[headers.used] = header;
    headers.used += 1;
};

/// Checks a header and copies it into `memory`, beside those already called `name`.
pub const Headers.add := fn(
    headers: *mut Headers,
    memory: *mut arena.Arena,
    name: String,
    value: String,
) -> Result(void, HeaderError) {
    if is_reserved(name) {
        return .error(.reserved);
    }
    header_check(name, value)!;
    if headers.used == HEADERS_MAX {
        return .error(.too_many);
    }
    headers.push(Header.create(name.copy(memory)!, value.copy(memory)!))!;
};

/// `add` in place of every header called `name`.
pub const Headers.set := fn(
    headers: *mut Headers,
    memory: *mut arena.Arena,
    name: String,
    value: String,
) -> Result(void, HeaderError) {
    if is_reserved(name) {
        return .error(.reserved);
    }
    // Checked before the old ones go, so a refused value leaves them.
    header_check(name, value)!;
    let header := Header.create(name.copy(memory)!, value.copy(memory)!);
    headers.remove(name);
    headers.push(header)!;
};

/// Takes out every header called `name`.
pub const Headers.remove := fn(headers: *mut Headers, name: String) {
    let mut kept: u64 = 0;
    for index in 0 .. headers.used {
        let header := headers.entries[index];
        if not text.equal_ignore_ascii_case(header.name, name) {
            headers.entries[kept] = header;
            kept += 1;
        }
    }
    headers.used = kept;
};

/// The headers called `name` alone.
pub const Headers.only := fn(headers: *Headers, name: String) -> Headers {
    let mut kept: Headers = .{};
    for index in 0 .. headers.used {
        if text.equal_ignore_ascii_case(headers.entries[index].name, name) {
            kept.entries[kept.used] = headers.entries[index];
            kept.used += 1;
        }
    }
    return kept;
};

/// Takes out every header not called `name`, in place: no second set of headers is made.
pub const Headers.keep_only := fn(headers: *mut Headers, name: String) {
    let mut kept: u64 = 0;
    for index in 0 .. headers.used {
        if text.equal_ignore_ascii_case(headers.entries[index].name, name) {
            headers.entries[kept] = headers.entries[index];
            kept += 1;
        }
    }
    headers.used = kept;
};

/// Takes out every header held as a secret, in place, and says how many.
pub const Headers.remove_secrets := fn(headers: *mut Headers) -> u64 {
    let mut kept: u64 = 0;
    for index in 0 .. headers.used {
        if headers.entries[index].value is .open(_) {
            headers.entries[kept] = headers.entries[index];
            kept += 1;
        }
    }
    let removed := headers.used - kept;
    headers.used = kept;
    return removed;
};

pub const header_check := fn(name: String, value: String) -> Result(void, HeaderError) {
    if let .some(offset) := token_unexpected(name.bytes()) {
        return .error(.name_malformed(offset));
    }
    if let .some(offset) := value_unexpected(value.bytes()) {
        return .error(.value_malformed(offset));
    }
};

/// The walk `for header in headers { }` takes, each a `*Header`.
pub const HeadersWalk := struct {
    headers: *Headers;
    position: u64 = 0;
};

pub const HeadersWalk.Item := *Header;

pub const Headers.walk := fn(headers: *Headers) -> HeadersWalk {
    return .{ headers };
};

pub const HeadersWalk.next := fn(walk: *mut HeadersWalk) -> ?*Header {
    if walk.position == walk.headers.used {
        return .none;
    }
    walk.position += 1;
    return .some(&walk.headers.entries[walk.position - 1]);
};

/// Every name with its value, a secret one's as `<redacted>`.
pub const Headers.format := fn(headers: *Headers, out: *mut io.Writer, _: text.Options) -> Result(void, error.Error) {
    let mut is_first := true;
    for header in headers {
        out.write(if is_first { "" } else { "; " })!;
        out.write(f"{header}")!;
        is_first = false;
    }
};
