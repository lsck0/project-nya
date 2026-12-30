//! Routes: functions tagged with the method and path they answer, and the requirements that run before them.
//!
//! ```nya
//! #http.Route.{ method = .delete, path = "/rooms/{id}", statuses = .{ .no_content, .not_found } }
//! #auth.SignedIn.{}
//! const room_delete := fn(exchange: *mut http.Exchange, caller: auth.Caller, id: RoomId) -> Result(
//!     http.Status,
//!     error.Error,
//! ) { }
//! ```
//!
//! What stands above a handler is what runs before it, top to bottom, and nothing else does. The tags are checked while
//! compiling: the path against the parameters, a requirement against what stands above it, and a route that changes
//! something has to say who may call it.
scope route;

const arena := scope "std/arena";
const cross_origin := scope "std/http/cross_origin";
const error := scope "std/error";
const guard := scope "std/http/guard";
const http := scope "std/http";
const io := scope "std/io";
const iter := scope "std/iter";
const list := scope "std/list";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const rules := scope "std/http/rules";
const schema := scope "std/http/schema";
const text := scope "std/text";
const .{ secret } := scope "std/text";
const time := scope "std/time";

/// The segments and the `{parts}` one path may have.
pub const SEGMENTS_MAX: u64 = 64;
pub const PARTS_MAX: u64 = 16;

/// The parameters one handler takes after its exchange.
pub const ARGUMENTS_MAX: u64 = 7;

/// Tags a function that answers one method and path. The function takes the exchange, then in any order the parts of its
/// path by name, `id: TodoId` for `/todos/{id}`, each read by its type's `parse`; its `request` and its `query` by type;
/// and what a requirement above it gives, by type. Any other parameter fails the build.
pub const Route := struct {
    #tag.Key
    method: http.Method;
    /// Absolute and unescaped, a whole segment at a time fixed or a `{part}`. `/todos` and `/todos/` are two paths.
    #tag.Key
    path: String;
    /// The struct the query is read into. A field that has no default and is no `?T` is required, and an unknown or
    /// repeated name is a 400.
    query: type = void;
    /// The struct the body is read into, once every requirement is met.
    request: type = void;
    /// The most bytes its body may have, `.none` for the server's own `RequestLimits.body_bytes_max`. A longer one is a
    /// 413 before it is read.
    body_bytes_max: ?u64 = .none;
    response: type = void;
    /// What the handler answers. What its requirements and parameters can answer is added to it.
    statuses: Slice(*http.Status);
};

/// What a requirement takes that has to see the body, as a signature over it does. It came whole and within its bound, and
/// nothing has read it.
pub const Body := struct {
    #secret
    bytes: Slice(*u8);
};

/// Tags the type of a tag that may stand on a route without being a requirement. Every other tag on a route has to be
/// one, so a guard that is wrongly written fails the build and does not leave the route open.
pub const Passive := struct {};

// Requirements.

/// A struct that, as a tag on a route, decides whether a request reaches the handler: a sign-in, a permission, a limit,
/// a signature. They run in the order they are written, and the first that does not give answers the request.
///
/// Those that need the head alone run as soon as it is in: before the client is told to send its body, and before a buffer
/// for one is taken. The first one that takes a `Body` waits for it, and so do all below it. So what decides who may call
/// stands above what reads the body, and only a route whose caller is known by the body itself, a webhook, reads one from
/// a stranger.
pub const Requirement := struct {};

/// What it gives when it is met. The handler and the requirements below it may take a value of this type. `void` for one
/// that only lets pass. No two requirements of a route give one type. It lives in `exchange.memory` or longer, never in
/// `context.temporary`: the handler may run on another thread, once the body came.
pub const Requirement.Given: type;

/// What it takes itself: the `Given` of a requirement above it, as a permission takes `auth.Caller`; `Body` for one that
/// reads the body; `void` for nothing.
pub const Requirement.Takes: type;

/// Whether it decides who may call. Every route has one that does, `#http.Anyone` among them, or says
/// `#http.Unguarded` with the reason.
pub const Requirement.decides_caller: b8;

/// Every status it can answer with. A route that answers another one is a bug.
pub const Requirement.statuses: fn(requirement: *Self) -> Slice(*http.Status);

/// Lets the request pass with `.given`, or answers it itself through `http.refuse` or `.answered`. An error is answered
/// as a handler's is, `Exchange.failed`.
pub const Requirement.meet: fn(
    requirement: *Self,
    exchange: *mut http.Exchange,
    taken: Self.Takes,
) -> Result(Met(Self.Given), error.Error);

/// Where a client puts what it checks, for the OpenAPI document and the tools made from it. One of them is enough.
pub const Requirement.credentials := fn(_: *Self) -> Slice(*Credential) {
    return .{};
};

pub const Credential := union {
    /// `Authorization: Bearer ...`.
    bearer;
    /// The cookie of this name.
    cookie: String;
    /// The header of this name.
    header: String;
};

/// Runs once a request it let pass is answered, the last requirement first, and may change the answer. Where the body
/// never came whole, one that needs the head alone still runs it, on the server's own thread, so there it does not wait.
pub const Requirement.finish := fn(_: *Self, _: *mut http.Exchange, status: http.Status) -> http.Status {
    return status;
};

pub const Met := union(Given: type) {
    @implicit
    given: Given;
    /// The answer stands in the exchange, and nothing below runs.
    answered: http.Status;
    /// The answer stands in the exchange and goes out in the handler's place, but only once every requirement below let
    /// the request pass too. For a requirement that gives nothing.
    instead: http.Status;
};

pub const RefuseOptions := struct {
    /// Why, for the developer: it is logged and never sent. It holds no secret.
    reason: String = "";
    /// `WWW-Authenticate`.
    challenge: String = "";
    retry_after: ?time.Duration = .none;
};

/// Answers a problem with `detail`, which the client reads, and logs the refusal with its reason, which it does not.
///
/// ```nya
/// return .value(http.refuse(exchange, .unauthorized, "this route needs you signed in", .{ reason = "session expired" }));
/// ```
pub const refuse := fn(
    exchange: *mut http.Exchange,
    status: http.Status,
    detail: String,
    options: RefuseOptions = .{},
    site: meta.Location = meta.caller(),
) -> Met($Given) {
    let answered := exchange.problem(status, detail);
    if options.challenge != "" {
        header_put(exchange, "WWW-Authenticate", options.challenge);
    }
    if let .some(wait) := options.retry_after {
        retry_after_put(exchange, wait);
    }
    log.count("http.refused", 1);
    log.info(
        "request refused",
        .{
            request = exchange.id,
            method = exchange.request.method,
            route = exchange.route,
            status,
            subject = exchange.subject,
            detail,
            reason = options.reason,
        },
        site,
    );
    return .answered(answered);
};

/// `refuse` where nothing is given: what the router itself answers.
pub const refused := fn(
    exchange: *mut http.Exchange,
    status: http.Status,
    detail: String,
    reason: String = "",
    site: meta.Location = meta.caller(),
) -> http.Status {
    let met: Met(void) = refuse(exchange, status, detail, .{ reason }, site);
    return switch met {
        case .answered(answered): { answered };
        case .given(_), .instead(_): { unreachable("a refusal lets nothing pass") };
    };
};

/// Sets a header the program itself wrote, which fails only for want of memory or of a place. The answer goes without it
/// then, and the log says so.
pub const header_put := fn(exchange: *mut http.Exchange, name: String, value: String) {
    if let .error(failure) := exchange.response.header_set(name, value) {
        log.warn("a header was left out of an answer", .{ request = exchange.id, header = name, reason = failure });
    }
};

/// Whole seconds, rounded up, and at least one: a client told 0 comes back at once.
pub const retry_after_put := fn(exchange: *mut http.Exchange, wait: time.Duration) {
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    let seconds := math.max((wait.nanoseconds() + 999999999) / 1000000000, 1);
    header_put(exchange, "Retry-After", f"{seconds}");
};

// What a requirement or a handler finds out about the call.

/// What the router keeps of one exchange, attached to it.
pub const Routing := struct {
    route: *Information;
    /// The values of the path's parts, in the order of `route.parts`.
    parts: String[PARTS_MAX] = .{};
    /// What a requirement answers in the handler's place.
    instead: ?Instead = .none;
    /// Whether every requirement let the request pass and its arguments could be read, so that the handler was called
    /// or the answer in its place given.
    is_handled: b8 = false;
};

/// It is kept aside until every requirement below let the request pass, so one that answers itself never sends any of it.
const Instead := struct {
    status: http.Status;
    response: http.Response;
};

/// Whether `status` is that of an answer given in the handler's place, which goes out as it was kept.
pub const is_given_instead := fn(exchange: *http.Exchange, status: http.Status) -> b8 {
    let .some(routing) := exchange.attached(Routing) else {
        return false;
    };
    return routing.is_handled and routing.instead.map(fn[status](kept) kept.status == status).or(false);
};

/// Whether the request is dealt with for good, for a requirement that remembers what ran. It is not where the handler was
/// never asked, or where the status tells the client to come back signed in, later or to a server that works.
pub const is_settled := fn(exchange: *http.Exchange, status: http.Status) -> b8 {
    let was_handled := exchange.attached(Routing).map(fn(routing) routing.is_handled).or(false);
    return switch status {
        case .unauthorized, .forbidden, .request_timeout, .too_early, .too_many_requests: { false };
        case _: { was_handled and status.code() < 500 };
    };
};

/// Says who is calling, an account's id and never a secret. The log lines of the request, `#http.Throttle` and
/// `#http.Once` go by it. A requirement that finds out who is calling calls it before it gives. `session` is the number
/// of the session they came in by, for `Hub.session_disconnect`.
pub const identify := fn(exchange: *mut http.Exchange, subject: String, session: ?s64 = .none) {
    exchange.subject = subject;
    exchange.session = session;
};

/// Who a limit counts: the subject, or else the client's address, `net.Host.customer`. The first letter keeps an account
/// that is named like an address apart from it. A call within the process has neither.
pub const caller_key := fn(exchange: *http.Exchange) -> String {
    if exchange.subject != "" {
        return f"s{exchange.subject}";
    }
    return switch exchange.client {
        case .some(host): { f"a{host.customer()}" };
        case .none: { "p" };
    };
};

/// The text of `{name}` in the request's path, decoded and not empty, for a requirement that names the resource it
/// guards. `.none` where the route has no such part, which a requirement's own `check` finds through `path_names`.
pub const path_part := fn(exchange: *http.Exchange, name: String) -> ?String {
    let routing := exchange.attached(Routing)?;
    for (index, part) in routing.route.parts |> iter.enumerate() {
        if part == name {
            return .some(routing.parts[index]);
        }
    }
    return .none;
};

/// Whether a requirement that decides who may call stands above the tag of type `Below` on `target`, for the `check` of
/// one that goes by who is calling.
pub const is_caller_decided := fn(target: meta.Declaration, Below: type) -> b8 {
    for found_tag in meta.tags(target) {
        if meta.type_of(*found_tag) == Below {
            return false;
        }
        if let .some(needed) := requirement_in(meta.type_of(*found_tag), found_tag) and facts_of(
            needed,
        ).decides_caller {
            return true;
        }
    }
    return false;
};

/// The names in the path of the route that `target` is, for the `check` of a requirement's tag, R-175.
pub const path_names := fn(target: meta.Declaration) -> Slice(*String) {
    return switch meta.tag_find(target, Route) {
        case .some(route): { names_in(segments_of(route.path)) };
        case .none: { .{} };
    };
};

// What is known of a route at run time.

pub const Segment := union {
    fixed: String;
    /// `{name}`, the index of its value in `Routing.parts`.
    part: struct { name: String; index: u64; };
};

/// One route as its tags and its function say, a constant.
pub const Information := struct {
    method: http.Method;
    path: String;
    segments: Slice(*Segment);
    /// The names of the path's parts.
    parts: Slice(*String);
    /// Unique in a program, `rooms_id_delete`: what a generated client calls the route.
    identifier: String;
    /// The doc comment above the handler.
    documentation: String;
    /// Its requirements in the order they run, with what each asks: `Throttle.{ per_minute = 10 }`. For the developer: the
    /// public document has `requirement_names`, since a program's own tag may say more than strangers should read.
    requirements: Slice(*String);
    requirement_names: Slice(*String);
    credentials: Slice(*Credential);
    /// Whether one of them decides who may call.
    decides_caller: b8;
    /// All it can answer, the requirements' and the parameters' statuses among them.
    statuses: Slice(*http.Status);
    path_parameters: Slice(*schema.Property);
    query_parameters: Slice(*schema.Property);
    request: ?*schema.Schema;
    body_bytes_max: ?u64;
    response: ?*schema.Schema;
    /// The route's own policy, or its router's. `.none` lets no other site read an answer.
    cross_origin: ?cross_origin.CrossOrigin;
    /// The lists of that policy as its headers write them, joined once here.
    cross_origin_text: cross_origin.CrossOriginText;
    span: meta.Span;
};

pub const Information.answers := fn(information: *Information, status: http.Status) -> b8 {
    return information.statuses |> iter.any(fn(known) *known == status);
};

/// `DELETE /rooms/{id} SignedIn, Needs`, as the list of a server's routes shows it.
pub const Information.format := fn(
    information: *Information,
    out: *mut io.Writer,
    _: text.Options,
) -> Result(void, error.Error) {
    out.write(f"{information.method.name():<7} {information.path}")!;
    for (index, requirement) in information.requirements |> iter.enumerate() {
        out.write(if index == 0 { "  " } else { ", " })!;
        out.write(*requirement)!;
    }
    if information.requirements.count == 0 {
        out.write("  open read")!;
    }
};

/// Compile time: what the tags and the function of `entry` say. `policy` is the router's.
pub const describe := fn(entry: *meta.Tagged(Route), policy: ?cross_origin.CrossOrigin) -> Information {
    let route := &entry.tag;
    let segments := segments_of(route.path);
    let mut requirements := list.DynamicArray(String).create(meta.arena());
    let mut requirement_names := list.DynamicArray(String).create(meta.arena());
    let mut statuses := list.DynamicArray(http.Status).create(meta.arena());
    let mut credentials := list.DynamicArray(Credential).create(meta.arena());
    let mut decides_caller := false;
    let mut own_policy := policy;
    for status in route.statuses {
        status_add(&mut statuses, *status);
    }
    for status in implied_statuses(route, segments) {
        status_add(&mut statuses, *status);
    }
    for found_tag in meta.tags(entry.target) {
        if let .some(needed) := requirement_in(meta.type_of(*found_tag), found_tag) {
            let facts := facts_of(needed);
            push(&mut requirements, facts.shown);
            push(&mut requirement_names, facts.name);
            for credential in facts.credentials {
                push(&mut credentials, *credential);
            }
            decides_caller = decides_caller or facts.decides_caller;
            for status in facts.statuses {
                status_add(&mut statuses, *status);
            }
        }
    }
    if let .some(stated) := meta.tag_find(entry.target, cross_origin.CrossOrigin) {
        own_policy = .some(stated);
    }
    return .{
        method = route.method,
        path = route.path,
        segments,
        parts = names_in(segments),
        identifier = identifier_of(route.method, segments),
        documentation = meta.documentation(entry.target),
        requirements = requirements.items,
        requirement_names = requirement_names.items,
        credentials = credentials.items,
        decides_caller,
        statuses = statuses.items,
        path_parameters = path_parameters_of(entry.target, segments),
        query_parameters = query_parameters_of(route.query),
        request = schema_or_none(route.request),
        body_bytes_max = route.body_bytes_max,
        response = schema_or_none(route.response),
        cross_origin = own_policy,
        cross_origin_text = if let .some(stated) := &own_policy { stated.text() } else { .{} },
        span = entry.target.span,
    };
};

/// Compile time: a GET of a library's own, which has no function with a tag, as a bundled file.
pub const information_of := fn(path: String, statuses: Slice(*http.Status), documentation: String) -> Information {
    let segments := segments_of(path);
    return .{
        method = .get,
        path,
        segments,
        parts = names_in(segments),
        identifier = identifier_of(.get, segments),
        documentation,
        requirements = .{},
        requirement_names = .{},
        credentials = .{},
        decides_caller = false,
        statuses,
        path_parameters = .{},
        query_parameters = .{},
        request = .none,
        body_bytes_max = .none,
        response = .none,
        cross_origin = .none,
        cross_origin_text = .{},
        span = meta.type_span(Information),
    };
};

/// `auth.SignedIn` for `std.http.auth.signed_in.SignedIn` is its last word: a list of routes is read by people.
const short_name := fn(symbol: String) -> String {
    return switch text.find_last(symbol, ".") {
        case .some(at): { symbol[at + 1..] };
        case .none: { symbol };
    };
};

const status_add := fn(statuses: *mut http.Status[], status: http.Status) {
    if not (statuses.items |> iter.any(fn[status](known) *known == status)) {
        push(statuses, status);
    }
};

/// What a route answers by itself before its handler runs.
const implied_statuses := fn(route: *Route, segments: Slice(*Segment)) -> Slice(*http.Status) {
    let mut implied := list.DynamicArray(http.Status).create(meta.arena());
    if names_in(segments).count > 0 or route.query != void or route.request != void {
        push(&mut implied, .bad_request);
    }
    if route.request != void {
        push(&mut implied, .payload_too_large);
        push(&mut implied, .unsupported_media_type);
        push(&mut implied, .unprocessable_content);
    }
    if not route.method.is_safe() {
        push(&mut implied, .forbidden);
    }
    // What the server answers for every route: out of memory, full or stopping.
    push(&mut implied, .service_unavailable);
    return implied.items;
};

const schema_or_none := fn(T: type) -> ?*schema.Schema {
    return if T == void { .none } else { .some(schema.of(T)) };
};

const path_parameters_of := fn(target: meta.Declaration, segments: Slice(*Segment)) -> Slice(*schema.Property) {
    let mut found := list.DynamicArray(schema.Property).create(meta.arena());
    for name in names_in(segments) {
        let mut described := schema.of(String);
        for parameter in meta.parameters(target) {
            if parameter.name == *name {
                described = schema.of(parameter.type);
            }
        }
        push(
            &mut found,
            .{
                name = *name,
                documentation = "",
                schema = described,
                is_required = true,
                is_secret = false,
                rules = .{},
            },
        );
    }
    return found.items;
};

const query_parameters_of := fn(T: type) -> Slice(*schema.Property)
requires T == void
{
    return .{};
};

const query_parameters_of := fn(T: type) -> Slice(*schema.Property)
requires T != void
{
    let mut found := list.DynamicArray(schema.Property).create(meta.arena());
    for field in meta.fields(T) {
        push(&mut found, schema.property(field, schema.of(field.type)));
    }
    return found.items;
};

/// `/rooms/{id}` and DELETE are `rooms_id_delete`, a byte no name may hold being `_`. Two paths that differ only in such a
/// byte would meet, so the router refuses two routes of one identifier.
const identifier_of := fn(method: http.Method, segments: Slice(*Segment)) -> String {
    let mut name := text.Buffer.create(meta.arena());
    for segment in segments {
        let word := switch *segment {
            case .fixed(word): { word };
            case .part(part): { part.name };
        };
        for character in word {
            append(&mut name, if text.is_letter_or_digit(character.value()) { character } else { '_' });
        }
        append(&mut name, '_');
    }
    append(&mut name, f"{method}"[1..]);
    return name.view();
};

// Paths.

/// The segments of a pattern that `Route.check` found well formed. `/` has one, empty.
const segments_of := fn(path: String) -> Slice(*Segment) {
    let mut segments := list.DynamicArray(Segment).create(meta.arena());
    let mut index: u64 = 0;
    for word in text.split(path[1..], '/') {
        if word.count > 2 and text.starts_with(word, "{") {
            push(&mut segments, .part(.{ name = word[1 .. word.count - 1], index }));
            index += 1;
        } else {
            push(&mut segments, .fixed(word));
        }
    }
    return segments.items;
};

const names_in := fn(segments: Slice(*Segment)) -> Slice(*String) {
    let mut names := list.DynamicArray(String).create(meta.arena());
    for segment in segments {
        if let .part(part) := *segment {
            push(&mut names, part.name);
        }
    }
    return names.items;
};

/// Whether `path`, decoded and with its leading `/`, is of the route's form, its parts written to `parts`. No decoded
/// path holds an escaped `/`, so a segment of it is a segment of what the client sent.
pub const Information.matches := fn(information: *Information, path: String, parts: *mut String[PARTS_MAX]) -> b8 {
    let mut words := text.split(path[1..], '/');
    for segment in information.segments {
        let .some(word) := words.next() else {
            return false;
        };
        if not segment_meets(segment, word, parts) {
            return false;
        }
    }
    return words.next() is .none;
};

/// `matches` for a path that was split once, which is how the router asks it of every route in turn: a route with
/// another number of segments is passed over at once.
pub const Information.matches_words := fn(
    information: *Information,
    words: Slice(*String),
    parts: *mut String[PARTS_MAX],
) -> b8 {
    if information.segments.count != words.count {
        return false;
    }
    for index in 0 .. words.count {
        if not segment_meets(&information.segments[index], words[index], parts) {
            return false;
        }
    }
    return true;
};

/// Whether `word` is what the segment takes, a part's value written to `parts`.
const segment_meets := fn(segment: *Segment, word: String, parts: *mut String[PARTS_MAX]) -> b8 {
    switch *segment {
        case .fixed(expected): {
            return word == expected;
        };
        case .part(part): {
            if word == "" {
                return false;
            }
            parts[part.index] = word;
            return true;
        };
    }
};

/// Whether two patterns answer the very same paths: the same form, whatever their parts are called.
pub const Information.is_same_form := fn(left: *Information, right: *Information) -> b8 {
    return left.form_compare(right) == .equal;
};

/// Orders patterns so that the first to match is the one to answer: where two differ first, a fixed segment before a
/// part, so `/rooms/new` answers before `/rooms/{id}`.
pub const Information.form_compare := fn(left: *Information, right: *Information) -> Order {
    let shared := math.min(left.segments.count, right.segments.count);
    for index in 0 .. shared {
        let order := switch (left.segments[index], right.segments[index]) {
            case (.fixed(mine), .fixed(other)): { mine.compare(&other) };
            case (.fixed(_), .part(_)): { Order.less };
            case (.part(_), .fixed(_)): { Order.greater };
            case (.part(_), .part(_)): { Order.equal };
        };
        if order != .equal {
            return order;
        }
    }
    return left.segments.count.compare(&right.segments.count);
};

// Running a route. Every call below is direct: the declaration and the index of the tag are known while compiling.

/// What `run` does of a request. A server admits it on its head, handles it once its body came, and gives it up where the
/// body did not.
pub const Step := union {
    /// Runs the requirements that need the head alone. `.none` where they all let it pass.
    admit;
    /// Runs the rest and the handler.
    handle;
    /// Tells the requirements that let it pass how it was answered.
    give_up: http.Status;
};

/// Runs one step of `target`, and answers what fails.
pub const run := fn($target: meta.Declaration, step: Step, exchange: *mut http.Exchange) -> ?http.Status {
    const SPLIT := body_from(target);
    return switch step {
        case .admit: { admit_run(target, 0, SPLIT, exchange) };
        case .handle: {
            let status := tags_run(target, SPLIT, exchange);
            .some(finish_run(target, SPLIT, status, exchange))
        };
        case .give_up(status): { .some(finish_run(target, SPLIT, status, exchange)) };
    };
};

/// The index of the first tag that reads the body, or how many tags there are.
const body_from := fn(target: meta.Declaration) -> u64 {
    let found := meta.tags(target);
    for (index, found_tag) in found |> iter.enumerate() {
        if let .some(needed) := requirement_in(meta.type_of(*found_tag), found_tag) and facts_of(needed).takes == Body {
            return index;
        }
    }
    return found.count;
};

const admit_run := fn($target: meta.Declaration, $index: u64, $split: u64, _: *mut http.Exchange) -> ?http.Status
requires index == split
{
    return .none;
};

const admit_run := fn($target: meta.Declaration, $index: u64, $split: u64, exchange: *mut http.Exchange) -> ?http.Status
requires index < split
{
    const TAG := meta.tags(target)[index];
    let .some(needed) := requirement_in(meta.type_of(*TAG), TAG) else {
        return admit_run(target, index + 1, split, exchange);
    };
    if let .some(status) := met_run(needed, exchange) {
        return .some(status);
    }
    return switch admit_run(target, index + 1, split, exchange) {
        case .some(status): { .some(needed.finish(exchange, status)) };
        case .none: { .none };
    };
};

/// `finish` of the requirements above `index`, the last one first.
const finish_run := fn(
    $target: meta.Declaration,
    $index: u64,
    status: http.Status,
    _: *mut http.Exchange,
) -> http.Status
requires index == 0
{
    return status;
};

const finish_run := fn(
    $target: meta.Declaration,
    $index: u64,
    status: http.Status,
    exchange: *mut http.Exchange,
) -> http.Status
requires index > 0
{
    const TAG := meta.tags(target)[index - 1];
    let changed := if let .some(needed) := requirement_in(meta.type_of(*TAG), TAG) {
        needed.finish(exchange, status)
    } else {
        status
    };
    return finish_run(target, index - 1, changed, exchange);
};

const tags_run := fn($target: meta.Declaration, $index: u64, exchange: *mut http.Exchange) -> http.Status
requires index == meta.tags(target).count
{
    if let .some(routing) := exchange.attached(Routing) {
        if let .some(kept) := &routing.instead {
            routing.is_handled = true;
            // With the cookies the requirements set, a renewed session's above all.
            let mut cookies := exchange.response.headers;
            cookies.keep_only("set-cookie");
            exchange.response = kept.response;
            exchange.response.headers.remove("set-cookie");
            for header in &cookies {
                if exchange.response.headers.push(*header) is .error(_) {
                    log.warn("a cookie was left out of an answer", .{ request = exchange.id, route = exchange.route });
                }
            }
            return kept.status;
        }
    }
    let answered := @trace("http.handler") { handler_run(target, exchange) };
    return switch answered {
        case .value(status): { status };
        case .error(failure): { exchange.failed(failure) };
    };
};

const tags_run := fn($target: meta.Declaration, $index: u64, exchange: *mut http.Exchange) -> http.Status
requires index < meta.tags(target).count
{
    const TAG := meta.tags(target)[index];
    let .some(needed) := requirement_in(meta.type_of(*TAG), TAG) else {
        return tags_run(target, index + 1, exchange);
    };
    if let .some(status) := met_run(needed, exchange) {
        return status;
    }
    return needed.finish(exchange, tags_run(target, index + 1, exchange));
};

/// Asks one requirement and keeps what it gives. The status is the answer where it does not let the request pass.
const met_run := fn(needed: *$R, exchange: *mut http.Exchange) -> ?http.Status
requires R: Requirement
{
    let met := @trace("http.requirement") { needed.meet(exchange, taken_for(R.Takes, exchange)) };
    return switch met {
        case .value(.answered(status)): { .some(status) };
        case .value(.instead(status)): {
            if R.Given == void and let .some(routing) := exchange.attached(Routing) {
                routing.instead = .some(.{ status, response = exchange.response });
                exchange.restart();
                .none
            } else {
                // What it should have given would be missing below.
                let words := "a requirement that gives something answered in the handler's place";
                .some(needed.finish(exchange, exchange.failed(error.create(.given_missing, words))))
            }
        };
        case .value(.given(given)): {
            if given_keep(exchange, given) is .error(_) {
                let failure := error.create(.out_of_memory, "no memory for what a requirement gives");
                .some(needed.finish(exchange, exchange.failed(failure)))
            } else {
                .none
            }
        };
        case .error(failure): { .some(exchange.failed(failure)) };
    };
};

/// The tag as the requirement it is, or `.none` for one that says it is none. A tag that is neither fails to build where
/// this is used, naming what it lacks.
const requirement_in := fn(T: type, found_tag: *meta.Any) -> ?*T {
    if T == Route or meta.tag_find(T, Passive) is .some(_) {
        return .none;
    }
    return meta.cast(T, *found_tag);
};

const given_keep := fn(_: *mut http.Exchange, _: void) -> Result(void, arena.OutOfMemory) {};

const given_keep := fn(exchange: *mut http.Exchange, given: $Given) -> Result(void, arena.OutOfMemory)
requires Given != void
{
    _ = exchange.attach(given)!;
};

const taken_for := fn(T: type, _: *mut http.Exchange) -> T
requires T == void
{};

const taken_for := fn(T: type, exchange: *mut http.Exchange) -> T
requires T == Body
{
    return .{ bytes = exchange.request.body };
};

/// `Route.check` found the requirement above that gives it, and it was met.
const taken_for := fn(T: type, exchange: *mut http.Exchange) -> T
requires T != void and T != Body
{
    let .some(given) := exchange.attached(T) else {
        unreachable("a requirement was met without what it gives");
    };
    return *given;
};

/// The handler is called now, its arguments read.
const handled_mark := fn(exchange: *mut http.Exchange) {
    if let .some(routing) := exchange.attached(Routing) {
        routing.is_handled = true;
    }
};

/// Calls the function with its arguments, each read in the order of the parameters. One declaration for each count, a
/// call having no form for a list of arguments built while compiling.
const handler_run := fn($target: meta.Declaration, exchange: *mut http.Exchange) -> Result(http.Status, error.Error)
requires meta.parameters(target).count == 1
{
    handled_mark(exchange);
    return target(exchange);
};

const handler_run := fn($target: meta.Declaration, exchange: *mut http.Exchange) -> Result(http.Status, error.Error)
requires meta.parameters(target).count == 2
{
    let first := argument(target, 1, exchange)!;
    handled_mark(exchange);
    return target(exchange, first);
};

const handler_run := fn($target: meta.Declaration, exchange: *mut http.Exchange) -> Result(http.Status, error.Error)
requires meta.parameters(target).count == 3
{
    let first := argument(target, 1, exchange)!;
    let second := argument(target, 2, exchange)!;
    handled_mark(exchange);
    return target(exchange, first, second);
};

const handler_run := fn($target: meta.Declaration, exchange: *mut http.Exchange) -> Result(http.Status, error.Error)
requires meta.parameters(target).count == 4
{
    let first := argument(target, 1, exchange)!;
    let second := argument(target, 2, exchange)!;
    let third := argument(target, 3, exchange)!;
    handled_mark(exchange);
    return target(exchange, first, second, third);
};

const handler_run := fn($target: meta.Declaration, exchange: *mut http.Exchange) -> Result(http.Status, error.Error)
requires meta.parameters(target).count == 5
{
    let first := argument(target, 1, exchange)!;
    let second := argument(target, 2, exchange)!;
    let third := argument(target, 3, exchange)!;
    let fourth := argument(target, 4, exchange)!;
    handled_mark(exchange);
    return target(exchange, first, second, third, fourth);
};

const handler_run := fn($target: meta.Declaration, exchange: *mut http.Exchange) -> Result(http.Status, error.Error)
requires meta.parameters(target).count == 6
{
    let first := argument(target, 1, exchange)!;
    let second := argument(target, 2, exchange)!;
    let third := argument(target, 3, exchange)!;
    let fourth := argument(target, 4, exchange)!;
    let fifth := argument(target, 5, exchange)!;
    handled_mark(exchange);
    return target(exchange, first, second, third, fourth, fifth);
};

const handler_run := fn($target: meta.Declaration, exchange: *mut http.Exchange) -> Result(http.Status, error.Error)
requires meta.parameters(target).count == 7
{
    let first := argument(target, 1, exchange)!;
    let second := argument(target, 2, exchange)!;
    let third := argument(target, 3, exchange)!;
    let fourth := argument(target, 4, exchange)!;
    let fifth := argument(target, 5, exchange)!;
    let sixth := argument(target, 6, exchange)!;
    handled_mark(exchange);
    return target(exchange, first, second, third, fourth, fifth, sixth);
};

const handler_run := fn($target: meta.Declaration, exchange: *mut http.Exchange) -> Result(http.Status, error.Error)
requires meta.parameters(target).count == 8
{
    let first := argument(target, 1, exchange)!;
    let second := argument(target, 2, exchange)!;
    let third := argument(target, 3, exchange)!;
    let fourth := argument(target, 4, exchange)!;
    let fifth := argument(target, 5, exchange)!;
    let sixth := argument(target, 6, exchange)!;
    let seventh := argument(target, 7, exchange)!;
    handled_mark(exchange);
    return target(exchange, first, second, third, fourth, fifth, sixth, seventh);
};

/// Where a parameter takes its value from.
const Source := enum {
    path;
    query;
    body;
    given;
    unknown;
};

const source_of := fn(target: meta.Declaration, index: u64) -> Source {
    let .some(route) := meta.tag_find(target, Route) else {
        return .unknown;
    };
    let parameter := meta.parameters(target)[index];
    if path_names(target) |> iter.any(fn[parameter](name) *name == parameter.name) {
        return .path;
    }
    if parameter.type != void and parameter.type == route.query {
        return .query;
    }
    if parameter.type != void and parameter.type == route.request {
        return .body;
    }
    for found_tag in meta.tags(target) {
        if let .some(needed) := requirement_in(meta.type_of(*found_tag), found_tag) and facts_of(
            needed,
        ).given == parameter.type {
            return .given;
        }
    }
    return .unknown;
};

const argument := fn(
    $target: meta.Declaration,
    $index: u64,
    exchange: *mut http.Exchange,
) -> Result(meta.parameters(target)[index].type, error.Error)
requires source_of(target, index) == .path
{
    const PARAMETER := meta.parameters(target)[index];
    let .some(part) := path_part(exchange, PARAMETER.name) else {
        unreachable("the router matched the path");
    };
    let .value(value) := value_read(PARAMETER.type, part) else {
        return exchange.refuse(.bad_request, f"the path's `{PARAMETER.name}` is not one");
    };
    return .value(value);
};

const argument := fn(
    $target: meta.Declaration,
    $index: u64,
    exchange: *mut http.Exchange,
) -> Result(meta.parameters(target)[index].type, error.Error)
requires source_of(target, index) == .query
{
    let query := exchange.request.target.query().or("");
    // The expiry and the signature of a signed link stand at its end and are no parameters of the route.
    let is_signed_link := meta.tag_find(target, guard.SignedLink) is .some(_);
    let own := if is_signed_link { guard.link_query(query) } else { query };
    return query_read(meta.parameters(target)[index].type, own, exchange);
};

const argument := fn(
    $target: meta.Declaration,
    $index: u64,
    exchange: *mut http.Exchange,
) -> Result(meta.parameters(target)[index].type, error.Error)
requires source_of(target, index) == .body
{
    return .value(@trace("http.body") { body_read(meta.parameters(target)[index].type, exchange)! });
};

const argument := fn(
    $target: meta.Declaration,
    $index: u64,
    exchange: *mut http.Exchange,
) -> Result(meta.parameters(target)[index].type, error.Error)
requires source_of(target, index) == .given
{
    return .value(taken_for(meta.parameters(target)[index].type, exchange));
};

// What a client sent, as values.

/// The query as a `T`, held to its rules. An unknown name is refused, since a misspelt filter would otherwise answer
/// with everything.
const query_read := fn(T: type, source: String, exchange: *mut http.Exchange) -> Result(T, error.Error) {
    return switch http.pairs_read(source, exchange.memory, T) {
        case .value(query): {
            rules.enforce(&query, .bad_request, exchange)!;
            .value(query)
        };
        case .error(.malformed(wrong)): {
            if wrong.field == "" {
                return exchange.refuse(.bad_request, f"the query is malformed: {wrong.message}");
            }
            exchange.field_note(wrong.field, wrong.message);
            exchange.refuse(.bad_request, f"the query's `{wrong.field}` {wrong.message}")
        };
        case .error(.out_of_memory): { .error(.out_of_memory) };
        case .error(_): { exchange.refuse(.bad_request, "the query is malformed") };
    };
};

/// A body read as `T`, held to its rules.
const body_read := fn(T: type, exchange: *mut http.Exchange) -> Result(T, error.Error) {
    let body := exchange.body(T)!;
    rules.enforce(&body, .unprocessable_content, exchange)!;
    return .value(body);
};

const Unreadable := union {
    unreadable;
};

const value_read := fn(F: type, source: String) -> Result(F, Unreadable)
requires F == String
{
    return .value(source);
};

/// An enum's value is its name, `newest`.
const value_read := fn(F: type, source: String) -> Result(F, Unreadable)
requires meta.kind(F) is .enum
{
    // The names are made while compiling, one constant for each value.
    unroll for one in meta.values(F) {
        const NAME := f"{*one:?}"[1..];
        if NAME == source {
            return .value(*one);
        }
    }
    return .error(.unreadable);
};

/// Infinity and what is no number are refused: no handler expects them, and every comparison with one is false.
const value_read := fn(F: type, source: String) -> Result(F, Unreadable)
requires F: Float
{
    let .value(value) := F.parse(source) else {
        return .error(.unreadable);
    };
    let is_finite := value - value == 0.0;
    return if is_finite { .value(value) } else { .error(.unreadable) };
};

const value_read := fn(F: type, source: String) -> Result(F, Unreadable)
requires F: Parseable and F != String and not (meta.kind(F) is .enum) and not is_float(F)
{
    return switch F.parse(source) {
        case .value(value): { .value(value) };
        case .error(_): { .error(.unreadable) };
    };
};

const is_float := fn(F: type) -> b8 {
    return F == f16 or F == f32 or F == f64;
};

// What fails the build.

/// What a requirement's type and tag say, in one type whatever the requirement is.
const Facts := struct {
    name: String;
    shown: String;
    credentials: Slice(*Credential);
    given: type;
    takes: type;
    decides_caller: b8;
    statuses: Slice(*http.Status);
};

const facts_of := fn(needed: *$R) -> Facts
requires R: Requirement
{
    let name := short_name(meta.type_info(R).name);
    let mut shown := text.Buffer.create(meta.arena());
    append(&mut shown, name);
    if meta.fields(R).count > 0 {
        append(&mut shown, f"{*needed:?}");
    }
    return .{
        name,
        shown = shown.view(),
        credentials = needed.credentials(),
        given = R.Given,
        takes = R.Takes,
        decides_caller = R.decides_caller,
        statuses = needed.statuses(),
    };
};

pub const Route.check := fn(route: *Route, target: meta.Declaration) -> Slice(*meta.Diagnostic) {
    let mut found := list.DynamicArray(meta.Diagnostic).create(meta.arena());
    let span := meta.tag_span(target, Route).or(target.span);
    if let .some(problem) := path_problem(route.path) {
        // The rest reads the path's parts, which are not known.
        report(&mut found, span, problem);
        return found.items;
    }
    if route.statuses.count == 0 {
        report(&mut found, span, "`statuses` names what the handler answers, and it is empty");
    }
    for status in route.statuses {
        if route.method.is_safe() and *status == .created {
            report(&mut found, span, "a method that changes nothing creates nothing: it cannot answer 201");
        }
        if status.is_bug() {
            report(&mut found, span, f"{*status} is a bug, not an answer to plan for");
        }
    }
    if route.request != void and not route.method.takes_body() {
        report(&mut found, span, f"{route.method.name()} has no body to read a `request` from");
    }
    if route.body_bytes_max is .some(_) and not route.method.takes_body() {
        report(&mut found, span, f"{route.method.name()} has no body to bound");
    }
    let parameters := meta.parameters(target);
    if parameters.count == 0 or parameters[0].type != *mut http.Exchange {
        report(&mut found, target.span, "a route's first parameter is `exchange: *mut http.Exchange`");
        return found.items;
    }
    if parameters.count - 1 > ARGUMENTS_MAX {
        report(&mut found, target.span, f"a route takes at most {ARGUMENTS_MAX} parameters after its exchange");
        return found.items;
    }
    if meta.result(target) != Result(http.Status, error.Error) {
        report(&mut found, target.span, "a route returns `Result(http.Status, error.Error)`");
    }
    requirements_check(route, target, span, &mut found);
    parameters_check(route, target, &mut found);
    return found.items;
};

const requirements_check := fn(
    route: *Route,
    target: meta.Declaration,
    span: meta.Span,
    found: *mut meta.Diagnostic[],
) {
    let mut given := list.DynamicArray(type).create(meta.arena());
    let mut decides_caller := false;
    for found_tag in meta.tags(target) {
        let .some(needed) := requirement_in(meta.type_of(*found_tag), found_tag) else {
            continue;
        };
        let facts := facts_of(needed);
        let tag_span := meta.tag_span(target, meta.type_of(*found_tag)).or(span);
        let name := facts.name;
        if facts.takes != void and facts.takes != Body and not (given.items
            |> iter.any(fn[facts](known) *known == facts.takes)) {
                report(found, tag_span, f"`{name}` takes a `{facts.takes}`, which no requirement above it gives");
            }
        if facts.given != void {
            if given.items |> iter.any(fn[facts](known) *known == facts.given) {
                report(found, tag_span, f"a requirement above `{name}` already gives a `{facts.given}`");
            }
            push(&mut given, facts.given);
        }
        decides_caller = decides_caller or facts.decides_caller;
    }
    if not decides_caller and meta.tag_find(target, guard.Unguarded) is .none {
        report(
            found,
            span,
            f"nothing says who may call `{route.path}`: add a requirement that does, as `#auth.SignedIn`, or `#http.Anyone`, or `#http.Unguarded` with the reason",
        );
    }
};

const parameters_check := fn(route: *Route, target: meta.Declaration, found: *mut meta.Diagnostic[]) {
    let names := path_names(target);
    let parameters := meta.parameters(target);
    let mut reads_query := route.query == void;
    let mut reads_body := route.request == void;
    for index in 1 .. parameters.count {
        let parameter := parameters[index];
        let source := source_of(target, index);
        reads_query = reads_query or source == .query;
        reads_body = reads_body or source == .body;
        if source == .unknown {
            report(
                found,
                parameter.span,
                f"`{parameter.name}` is no part of the path, no `query`, no `request` and nothing a requirement gives",
            );
        }
    }
    if not reads_query {
        report(found, target.span, "the route states a `query` that its function does not take");
    }
    if not reads_body {
        report(found, target.span, "the route states a `request` that its function does not take");
    }
    for name in names {
        // A requirement may be what reads it, as a permission on the room in the path does.
        let is_taken := parameters |> iter.any(fn[name](parameter) parameter.name == *name);
        if not is_taken and meta.tags(target).count == 1 {
            report(found, target.span, f"nothing takes `{*name}` of `{route.path}`");
        }
    }
};

/// What is wrong with a pattern, `.none` for one that `segments_of` reads.
const path_problem := fn(path: String) -> ?String {
    if not text.starts_with(path, "/") {
        return .some("a path starts with `/`");
    }
    let mut names := list.DynamicArray(String).create(meta.arena());
    let mut count: u64 = 0;
    for word in text.split(path[1..], '/') {
        count += 1;
        let starts := text.starts_with(word, "{");
        let ends := text.ends_with(word, "}");
        if starts != ends or (starts and word.count < 3) {
            return .some(f"`{word}` is no segment: a part is a whole one, `{{name}`");
        }
        let inner := if starts { word[1 .. word.count - 1] } else { word };
        if text.contains(inner, "{") or text.contains(inner, "}") {
            return .some(f"`{word}` is no segment: a part is a whole one, `{{name}`");
        }
        if word == "." or word == ".." {
            return .some(f"no request has the segment `{word}`");
        }
        for character in inner {
            // A pattern is held against the decoded path, so an escape in it would match nothing.
            if character.value() <= ' ' or character.value() == 0x7F or text.contains("%?#\\", f"{character}") {
                return .some(f"`{character:?}` cannot stand in a path; it is written decoded");
            }
        }
        if starts {
            if names.items |> iter.any(fn[inner](known) *known == inner) {
                return .some(f"two parts are called `{inner}`");
            }
            push(&mut names, inner);
        }
    }
    if count > SEGMENTS_MAX {
        return .some(f"a path has at most {SEGMENTS_MAX} segments");
    }
    if names.items.count > PARTS_MAX {
        return .some(f"a path has at most {PARTS_MAX} parts");
    }
    return .none;
};

const report := fn(found: *mut meta.Diagnostic[], span: meta.Span, message: String) {
    push(found, meta.Diagnostic.error(span, message));
};

/// Only compile time code of this file pushes, where a full arena fails the build.
const push := fn(items: *mut $T[], item: T) {
    if items.push(item) is .error(_) {
        meta.trap(.out_of_memory, "no memory to describe the routes");
    }
};

const append := fn(buffer: *mut text.Buffer, part: $P) {
    if buffer.write(part) is .error(_) {
        meta.trap(.out_of_memory, "no memory to describe the routes");
    }
};
