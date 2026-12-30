//! Cookies, read strictly and written safely. A cookie that names itself twice or breaks the grammar is an error and
//! never a guess, since a subdomain or a plain HTTP page can plant one beside the real one.
scope cookie;

const arena := scope "std/arena";
const crypto := scope "std/crypto";
const headers := scope "std/http/headers";
const text := scope "std/text";
const .{ secret } := scope "std/text";
const time := scope "std/time";
const .{ Serializable } := scope "std/serde";

/// The bytes of a cookie's name and of its value.
pub const NAME_BYTES_MAX: u64 = 64;
pub const VALUE_BYTES_MAX: u64 = 4096;

/// How many cookies one header may name.
pub const COOKIES_MAX: u64 = 64;

/// A cookie's value as it stands on the wire: printable ASCII without a space, `"`, `,`, `;` and `\`. Most name a
/// session, so all are secrets.
#secret
@not(Equatable)
@not(Hashable)
@not(Formattable)
@not(Serializable)
pub const CookieValue := struct {
    text: String;
};

pub const CookieValue.reveal := fn(value: CookieValue) -> String {
    return value.text;
};

/// `crypto.equal(value, expected)` compares two of them in a time that tells nothing.
@implicit
pub const sensitive := fn(value: CookieValue) -> crypto.Sensitive {
    return .{ bytes = value.text.bytes() };
};

/// Whether another site's page can make the browser send the cookie.
pub const SameSite := enum {
    /// Never.
    strict;
    /// When it links here and the user follows.
    lax;
    /// Always, which a browser takes only over TLS.
    none;
};

/// A cookie to set, safe as it stands: no script reads it, it travels over TLS alone, and no other site's page sends
/// it. A program opts out of each by name.
pub const Cookie := struct {
    /// One that starts with `__Host-` or `__Secure-` is held to what a browser asks of it. `__Host-` is the best there
    /// is: no subdomain and no plain HTTP page can set it.
    name: String;
    value: CookieValue;
    /// `.none` ends with the browser's session.
    age_max: ?time.Duration = .none;
    path: String = "/";
    /// `.none` is this host alone, and a domain is that and every subdomain.
    domain: ?String = .none;
    same_site: SameSite = .strict;
    is_secure: b8 = true;
    is_http_only: b8 = true;
};

pub const CookieError := union {
    /// Not a token, or longer than `NAME_BYTES_MAX`.
    name_malformed;
    /// The offset of the byte a value may not hold, `VALUE_BYTES_MAX` for one too long. A program encodes such a value
    /// before, `std/encoding`'s base64url for one.
    value_malformed: u64;
    /// The path or the domain, by name.
    attribute_malformed: String;
    /// What the name's prefix or `SameSite=None` demands and the cookie lacks.
    prefix_unmet: String;
    /// The request names the cookie twice.
    repeated;
    header: headers.HeaderError;
    out_of_memory;
};

/// RFC 6265's `cookie-octet`.
const is_value_byte := fn(byte: u8) -> b8 {
    return 0x21 <= byte and byte <= 0x7E and byte != '"' and byte != ',' and byte != ';' and byte != '\\';
};

pub const cookie_value := fn(source: String) -> Result(CookieValue, CookieError) {
    let bytes := source.bytes();
    if bytes.count > VALUE_BYTES_MAX {
        return .error(.value_malformed(VALUE_BYTES_MAX));
    }
    for offset in 0 .. bytes.count {
        if not is_value_byte(bytes[offset]) {
            return .error(.value_malformed(offset));
        }
    }
    return .value(.{ text = source });
};

const name_check := fn(name: String) -> Result(void, CookieError) {
    if name.count > NAME_BYTES_MAX or headers.token_unexpected(name.bytes()) is .some {
        return .error(.name_malformed);
    }
};

/// The cookie called `name` in a `Cookie` header, `.none` without one. Only the one asked for is held to the grammar:
/// the others are some other program's, and a browser sends them along.
pub const find := fn(header: String, name: String) -> Result(?CookieValue, CookieError) {
    name_check(name)!;
    let mut found: ?CookieValue = .none;
    for pair in text.split(header, ';') {
        let (pair_name, pair_value) := text.cut(pair, '=').or((pair, ""));
        if text.trim(pair_name) != name {
            continue;
        }
        if found is .some {
            return .error(.repeated);
        }
        found = .some(cookie_value(text.trim(pair_value))!);
    }
    return .value(found);
};

/// One cookie of a request.
pub const CookiePair := struct {
    name: String;
    value: CookieValue;
};

/// Every cookie of a `Cookie` header, strictly: `; ` between two, a token and `=` before each value, no quotes and no
/// name twice.
pub const parse := fn(
    memory: *mut arena.Arena,
    header: String,
) -> Result(Slice(*CookiePair), union { malformed: text.Unexpected; repeated; too_many; out_of_memory; }) {
    let mut count: u64 = 1;
    for byte in header.bytes() {
        if *byte == ';' {
            count += 1;
        }
    }
    if count > COOKIES_MAX {
        return .error(.too_many);
    }
    let pairs := memory.push_uninitialized(CookiePair, count)!;
    let mut used: u64 = 0;
    let mut offset: u64 = 0;
    for pair in text.split(header, "; ") {
        let .some((name, source)) := text.cut(pair, '=') else {
            return .error(.malformed(.{ offset = offset + pair.count, expected = "= after a cookie's name" }));
        };
        if name_check(name) is .error(_) {
            return .error(.malformed(.{ offset, expected = "a cookie's name" }));
        }
        let value := switch cookie_value(source) {
            case .value(value): { value };
            case .error(failure): {
                let at := if let .value_malformed(at) := failure { at } else { 0 };
                return .error(
                    .malformed(
                        .{ offset = offset + name.count + 1 + at, expected = "a character of a cookie's value" },
                    ),
                );
            };
        };
        for index in 0 .. used {
            if pairs[index].name == name {
                return .error(.repeated);
            }
        }
        pairs[used] = .{ name, value };
        used += 1;
        offset += pair.count + 2;
    }
    return .value(pairs[..used]);
};

/// Whether a path or a domain can stand in the header: no control character and no `;`, which would begin an attribute
/// of the writer's choosing.
const attribute_check := fn(what: String, value: String) -> Result(void, CookieError) {
    for byte in value.bytes() {
        if text.is_control(*byte) or *byte == ';' or *byte > 0x7E {
            return .error(.attribute_malformed(what));
        }
    }
};

const Cookie.check := fn(cookie: *Cookie) -> Result(void, CookieError) {
    name_check(cookie.name)!;
    // Built by hand it may never have passed `cookie_value`.
    _ = cookie_value(cookie.value.reveal())!;
    attribute_check("path", cookie.path)!;
    if not text.starts_with(cookie.path, "/") {
        return .error(.attribute_malformed("path"));
    }
    if let .some(domain) := cookie.domain {
        attribute_check("domain", domain)!;
        if domain.count == 0 {
            return .error(.attribute_malformed("domain"));
        }
    }
    // A browser compares the prefixes without case, so `__host-` promises the same.
    let is_host := prefix_stands(cookie.name, "__Host-");
    if (is_host or prefix_stands(cookie.name, "__Secure-")) and not cookie.is_secure {
        return .error(.prefix_unmet("a __Host- or __Secure- cookie is secure"));
    }
    if is_host and cookie.path != "/" {
        return .error(.prefix_unmet("a __Host- cookie has the path /"));
    }
    if is_host and cookie.domain is .some {
        return .error(.prefix_unmet("a __Host- cookie names no domain"));
    }
    if cookie.same_site == .none and not cookie.is_secure {
        return .error(.prefix_unmet("a SameSite=None cookie is secure"));
    }
};

const prefix_stands := fn(name: String, prefix: String) -> b8 {
    return text.strip_prefix_with(name, prefix, .{ ignore_ascii_case = true }) is .some(_);
};

/// The value of its `Set-Cookie` header, in `memory`.
pub const Cookie.header := fn(cookie: *Cookie, memory: *mut arena.Arena) -> Result(CookieValue, CookieError) {
    cookie.check()!;
    let mut out := text.Buffer.create(memory);
    out.write(cookie.name)!;
    out.write("=")!;
    out.write(cookie.value.reveal())!;
    out.write("; Path=")!;
    out.write(cookie.path)!;
    if let .some(domain) := cookie.domain {
        out.write("; Domain=")!;
        out.write(domain)!;
    }
    if let .some(age) := cookie.age_max {
        // Zero or less tells the browser to drop it now. A part of a second would do that too, so it counts whole.
        let nanoseconds := age.nanoseconds();
        let seconds := if nanoseconds <= 0 { 0 } else { (nanoseconds - 1) / 1000000000 + 1 };
        out.write(f"; Max-Age={seconds}")!;
    }
    out.write(
        switch cookie.same_site {
            case .strict: { "; SameSite=Strict" };
            case .lax: { "; SameSite=Lax" };
            case .none: { "; SameSite=None" };
        },
    )!;
    if cookie.is_secure {
        out.write("; Secure")!;
    }
    if cookie.is_http_only {
        out.write("; HttpOnly")!;
    }
    return .value(.{ text = out.view() });
};

/// The cookie that makes a browser drop `cookie`: empty and out of date, with the attributes it was set with, without
/// which the browser takes it for another one.
pub const Cookie.cleared := fn(cookie: Cookie) -> Cookie {
    let mut cleared := cookie;
    cleared.value = .{ text = "" };
    cleared.age_max = .some(.{});
    return cleared;
};
