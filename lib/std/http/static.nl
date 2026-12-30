//! The files of a web page, held in the program itself: read, named and checked while compiling, so a missing one fails
//! the build and nothing at run time turns a request into a path on the disk.
//!
//! ```nya
//! pub const WEB := http.static("web", .{
//!     files = .{
//!         .{ name = "index.html", bytes = file.embed("web/index.html"), path = "/" },
//!         .{ name = "app.css", bytes = file.embed("web/app.css"), brotli = file.embed("web/app.css.br") },
//!     },
//! });
//! pub const SITE := http.routers("site", .{ API, WEB.router });
//!
//! let style := WEB.url("app.css"); // "/static/app.93f0c1d2a4b5e678.css", which a browser keeps for ever
//! ```
//!
//! Every file answers under a name that holds its content's hash, and under `path` where it has one. The first is cached
//! for a year, since other content has another name; the second is asked for again each time and mostly answered 304.
scope static;

const hash := scope "std/hash";
const http := scope "std/http";
const error := scope "std/error";
const io := scope "std/io";
const iter := scope "std/iter";
const list := scope "std/list";
const meta := scope "std/meta";
const route := scope "std/http/route";
const router := scope "std/http/router";
const text := scope "std/text";

/// What a page may do unless the bundle says otherwise: load what this site serves, and nothing else.
pub const PAGE_POLICY := "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; font-src 'self'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'";

/// `PAGE_POLICY` for a page whose forms post to this site.
pub const PAGE_POLICY_FORMS := "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; font-src 'self'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'";

const CACHE_IMMUTABLE := "public, max-age=31536000, immutable";
const CACHE_ASK := "no-cache";

const NAME_BYTES_MAX: u64 = 192;

pub const StaticFile := struct {
    /// What `url` finds it by, and the start of its hashed name: `styles/app.css`. Its ending says what it is.
    name: String;
    /// `file.embed("web/app.css")`.
    bytes: Slice(*u8);
    /// The same content coded by the build, sent to a client that takes it where it is smaller.
    gzip: Slice(*u8) = .{};
    brotli: Slice(*u8) = .{};
    /// The path it answers beside its hashed name, `/` or `/robots.txt`. "" for none.
    path: String = "";
};

pub const StaticOptions := struct {
    files: Slice(*StaticFile);
    /// What the hashed names start with. "" leaves them out, and a file answers at its `path` alone.
    prefix: String = "/static";
    /// The `Content-Security-Policy` of an HTML file.
    page_policy: String = PAGE_POLICY;
    /// What the program grows by at most, coded copies counted.
    bytes_max: u64 = 16777216;
};

/// One file as it is served.
pub const Served := struct {
    name: String;
    media_type: http.MediaType;
    url: String;
    path: String;
    /// 16 hexadecimal digits of the content's hash.
    digest: String;
    /// The strong tags of its codings, made once while compiling: `"<digest>"` and `"<digest>-gzip"`.
    etag_identity: String;
    etag_gzip: String;
    etag_brotli: String;
    bytes: Slice(*u8);
    gzip: Slice(*u8);
    brotli: Slice(*u8);
};

pub const Static := struct {
    router: router.Router;
    files: Slice(*Served);
    /// Changes when any file does.
    fingerprint: u64;
};

pub const static := fn($name: String, $options: StaticOptions) -> Static
requires meta.require(problem_of(options) == "", problem_of(options))
{
    const FILES := served_of(options);
    const ENTRIES := entries_of(name, options);
    return .{ router = .{ name, entries = ENTRIES }, files = FILES, fingerprint = fingerprint_of(FILES) };
};

/// The address of a file, known while compiling: a name that is no file of the bundle fails the build.
pub const Static.url := fn($bundle: Static, $name: String) -> String
requires meta.require(find(bundle.files, name) is .some(_), f"the bundle has no file `{name}`")
{
    const FOUND := find(bundle.files, name);
    return switch FOUND {
        case .some(served): { served.url };
        case .none: { unreachable("the clause found it") };
    };
};

/// Every file, its address and its size, a line each.
pub const Static.format := fn(bundle: *Static, out: *mut io.Writer, _: text.Options) -> Result(void, error.Error) {
    out.write(f"{bundle.router.name}: {bundle.files.count} files")!;
    for served in bundle.files {
        out.write(f"\n  {served.name}  {served.url}  {text.byte_size(served.bytes.count)}")!;
        if served.brotli.count > 0 {
            out.write(f", br {text.byte_size(served.brotli.count)}")!;
        }
        if served.gzip.count > 0 {
            out.write(f", gzip {text.byte_size(served.gzip.count)}")!;
        }
        if served.path != "" {
            out.write(f"  at {served.path}")!;
        }
    }
};

const find := fn(files: Slice(*Served), name: String) -> ?*Served {
    return files |> iter.find(fn[name](served) served.name == name);
};

// Compile time.

/// What is wrong with a bundle, "" for a good one.
const problem_of := fn(options: StaticOptions) -> String {
    if options.files.count == 0 {
        return "a bundle has at least one file";
    }
    if options.prefix != "" and let .some(problem) := path_problem(options.prefix) {
        return f"the prefix: {problem}";
    }
    let mut bytes: u64 = 0;
    for (index, given) in options.files |> iter.enumerate() {
        if given.bytes.count == 0 {
            return f"`{given.name}` is empty, which is a build step that failed more often than a file";
        }
        if given.name.count > NAME_BYTES_MAX {
            return f"`{given.name}` is longer than {NAME_BYTES_MAX} bytes";
        }
        if let .some(problem) := path_problem(f"/{given.name}") {
            return f"`{given.name}`: {problem}";
        }
        if http.MediaType.of_file_name(given.name) is .none {
            return f"the ending of `{given.name}` names no type of file this serves";
        }
        if options.prefix == "" and given.path == "" {
            return f"`{given.name}` answers nowhere: it has no `path` and the bundle no `prefix`";
        }
        if given.path != "" and given.path != "/" and let .some(problem) := path_problem(given.path) {
            return f"`{given.path}`: {problem}";
        }
        for other in options.files[index + 1..] {
            if other.name == given.name {
                return f"two files are called `{given.name}`";
            }
            if other.path != "" and other.path == given.path {
                return f"`{given.name}` and `{other.name}` both answer `{given.path}`";
            }
        }
        bytes += given.bytes.count + given.gzip.count + given.brotli.count;
    }
    if bytes > options.bytes_max {
        return f"the bundle has {bytes} bytes and may have {options.bytes_max}";
    }
    return "";
};

/// Letters, digits, `.`, `_` and `-` in segments that start with no dot: no name climbs, hides or needs an escape.
const path_problem := fn(path: String) -> ?String {
    if path.count < 2 or not text.starts_with(path, "/") {
        return .some("a path starts with `/` and names something");
    }
    for segment in text.split(path[1..], '/') {
        if segment == "" {
            return .some("a segment is empty");
        }
        if text.starts_with(segment, ".") {
            return .some(f"`{segment}` starts with a dot");
        }
        for byte in segment.bytes() {
            if not text.is_letter_or_digit(*byte) and *byte != '.' and *byte != '_' and *byte != '-' {
                return .some(f"`{segment}` has a byte that is no letter, digit, `.`, `_` or `-`");
            }
        }
    }
    return .none;
};

const served_of := fn(options: StaticOptions) -> Slice(*Served) {
    let mut files := list.DynamicArray(Served).create(meta.arena());
    for given in options.files {
        let digest := f"{hash.wyhash(given.bytes):0>16x}";
        let dot := text.find_last(given.name, ".").or(given.name.count);
        let served := Served.{
            name = given.name,
            media_type = http.MediaType.of_file_name(given.name).or(.bytes),
            url = if options.prefix == "" {
                given.path
            } else {
                f"{options.prefix}/{given.name[0 .. dot]}.{digest}{given.name[dot..]}"
            },
            path = given.path,
            digest,
            etag_identity = f"\"{digest}\"",
            etag_gzip = f"\"{digest}-{http.Encoding.gzip.name()}\"",
            etag_brotli = f"\"{digest}-{http.Encoding.brotli.name()}\"",
            bytes = given.bytes,
            gzip = if given.gzip.count < given.bytes.count { given.gzip } else { .{} },
            brotli = if given.brotli.count < given.bytes.count { given.brotli } else { .{} },
        };
        if files.push(served) is .error(_) {
            meta.trap(.out_of_memory, "no memory to lay out a bundle");
        }
    }
    return files.items;
};

/// Two entries a file, at twice its index the hashed name and beside it the path.
const entries_of := fn(name: String, $options: StaticOptions) -> Slice(*router.Entry) {
    const FILES := served_of(options);
    let call := fn(position: u64, step: route.Step, exchange: *mut http.Exchange) -> ?http.Status {
        if not (step is .handle) {
            return .none;
        }
        return .some(serve(&FILES[position / 2], position % 2 == 0, options.page_policy, exchange));
    };
    let mut entries := list.DynamicArray(router.Entry).create(meta.arena());
    for (index, served) in FILES |> iter.enumerate() {
        if options.prefix != "" {
            entry_add(&mut entries, name, served.url, f"{served.name}, cached for ever", index * 2, call);
        }
        if served.path != "" {
            entry_add(&mut entries, name, served.path, served.name, index * 2 + 1, call);
        }
    }
    return router.ordered(entries.items);
};

const entry_add := fn(
    entries: *mut router.Entry[],
    name: String,
    path: String,
    documentation: String,
    position: u64,
    call: fn(position: u64, step: route.Step, exchange: *mut http.Exchange) -> ?http.Status,
) {
    let statuses: Slice(*http.Status) = .{ .ok, .partial_content, .not_modified, .range_not_satisfiable };
    let information := route.information_of(path, statuses, documentation);
    if entries.push(.{ information, router = name, position, call }) is .error(_) {
        meta.trap(.out_of_memory, "no memory to lay out a bundle");
    }
};

const fingerprint_of := fn(files: Slice(*Served)) -> u64 {
    let mut folded: u64 = 0;
    for served in files {
        folded = hash.wyhash(f"{served.name}\n{served.digest}".bytes(), folded);
    }
    return folded;
};

// Run time.

const serve := fn(served: *Served, is_immutable: b8, page_policy: String, exchange: *mut http.Exchange) -> http.Status {
    let mut available: list.Fixed(http.Encoding, 3) = .{};
    _ = available.push(.identity);
    if served.gzip.count > 0 {
        _ = available.push(.gzip);
    }
    if served.brotli.count > 0 {
        _ = available.push(.brotli);
    }
    // Before the validators: each coding is a thing of its own, with a tag of its own.
    let encoding := http.Encoding.negotiate(exchange.request.header("Accept-Encoding"), available.view());
    let bytes := switch encoding {
        case .gzip: { served.gzip };
        case .brotli: { served.brotli };
        case _: { served.bytes };
    };
    let etag := switch encoding {
        case .gzip: { served.etag_gzip };
        case .brotli: { served.etag_brotli };
        case _: { served.etag_identity };
    };

    let mut status: http.Status = .not_modified;
    if exchange.request.header("If-None-Match").map(fn[etag](known) etag_matches(known, etag)).or(false) {
        exchange.restart();
    } else {
        status = exchange.ranged(bytes, served.media_type, etag);
        if status.code() >= 500 {
            return status;
        }
        if encoding != .identity and status != .range_not_satisfiable {
            route.header_put(exchange, "Content-Encoding", encoding.name());
        }
    }
    route.header_put(exchange, "ETag", etag);
    route.header_put(exchange, "Cache-Control", if is_immutable { CACHE_IMMUTABLE } else { CACHE_ASK });
    if available.count > 1 {
        // On the plain bytes too, or a shared cache would hand them to a client that asked for `br`, and the reverse.
        route.header_put(exchange, "Vary", "Accept-Encoding");
    }
    if served.media_type == .html {
        route.header_put(exchange, "Content-Security-Policy", page_policy);
    }
    return status;
};

/// Whether an `If-None-Match` lists the tag, a weak one counting as well. A list that is malformed matches nothing, since
/// a guess would leave a client with old bytes.
pub const etag_matches := fn(header: String, etag: String) -> b8 {
    let mut rest := text.trim(header);
    while rest != "" limit none {
        if rest == "*" {
            return true;
        }
        rest = text.strip_prefix(rest, "W/").or(rest);
        let .some(opened) := text.strip_prefix(rest, "\"") else {
            return false;
        };
        let .some(end) := text.find(opened, "\"") else {
            return false;
        };
        if rest[0 .. end + 2] == etag {
            return true;
        }
        rest = text.trim(opened[end + 1..]);
        if rest != "" {
            let .some(next) := text.strip_prefix(rest, ",") else {
                return false;
            };
            rest = text.trim(next);
        }
    }
    return false;
};
