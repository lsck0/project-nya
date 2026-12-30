//! Finds the route a request is for and runs it.
//!
//! ```nya
//! const ROUTES := meta.tagged_in(meta.module(), http.Route);
//! pub const TODOS := http.router("todos", ROUTES);
//! pub const API := http.routers("api", .{ TODOS, ACCOUNTS });
//!
//! let status := API.answer(&mut exchange); // in a test; a server calls it for each request
//! ```
//!
//! A router is a constant: its routes are read, checked and ordered while compiling, two that answer one request fail the
//! build, and the call of a handler is direct. `io.println(f"{API}")` lists every route with what guards it.
scope router;

const build := scope "std/build";
const cross_origin := scope "std/http/cross_origin";
const error := scope "std/error";
const guard := scope "std/http/guard";
const http := scope "std/http";
const io := scope "std/io";
const iter := scope "std/iter";
const list := scope "std/list";
const log := scope "std/log";
const meta := scope "std/meta";
const route := scope "std/http/route";
const slice := scope "std/slice";
const text := scope "std/text";
const time := scope "std/time";

/// Whether an answer its route does not state ends the program: where a person watches. Elsewhere it is logged, since a
/// client could steer a handler there.
const IS_STRICT: b8 = switch build.mode {
    case .debug, .test, .fuzz: { true };
    case .dev, .profile, .release, .bench, .coverage: { false };
};

pub const RouterOptions := struct {
    /// For every route without its own `#http.CrossOrigin`.
    cross_origin: ?cross_origin.CrossOrigin = .none;
};

pub const Entry := struct {
    information: route.Information;
    /// The router that declares the route.
    router: String;
    /// The route's place in the list its router was made from, what `call` takes.
    position: u64;
    call: fn(position: u64, step: route.Step, exchange: *mut http.Exchange) -> ?http.Status;
};

pub const Router := struct {
    name: String;
    /// In the order they are tried, a fixed segment before a part, the methods of one path side by side.
    entries: Slice(*Entry);
};

/// Reads the tags of `routes` while compiling. Two routes that answer one request fail the build here.
pub const router := fn(
    $name: String,
    $routes: Slice(*meta.Tagged(route.Route)),
    $options: RouterOptions = .{},
) -> Router
requires meta.require(routes_problem(name, routes, options) == "", routes_problem(name, routes, options))
{
    const ENTRIES := entries_of(name, routes, options);
    return .{ name, entries = ENTRIES };
};

/// Several routers as one, held to the same rule.
pub const routers := fn($name: String, $parts: Slice(*Router)) -> Router
requires meta.require(entries_problem(entries_merged(parts)) == "", entries_problem(entries_merged(parts)))
{
    const ENTRIES := entries_merged(parts);
    return .{ name, entries = ENTRIES };
};

const routes_problem := fn(name: String, $routes: Slice(*meta.Tagged(route.Route)), options: RouterOptions) -> String {
    if let .some(policy) := options.cross_origin and let .some(problem) := policy.problem() {
        return problem;
    }
    return entries_problem(entries_of(name, routes, options));
};

const entries_of := fn(
    name: String,
    $routes: Slice(*meta.Tagged(route.Route)),
    options: RouterOptions,
) -> Slice(*Entry) {
    let mut entries := list.DynamicArray(Entry).create(meta.arena());
    let call := fn(position: u64, step: route.Step, exchange: *mut http.Exchange) -> ?http.Status {
        return dispatch(routes, position, step, exchange);
    };
    for (position, tagged) in routes |> iter.enumerate() {
        let information := route.describe(tagged, options.cross_origin);
        entry_add(&mut entries, .{ information, router = name, position, call });
    }
    return ordered(entries.items);
};

const entries_merged := fn(parts: Slice(*Router)) -> Slice(*Entry) {
    let mut entries := list.DynamicArray(Entry).create(meta.arena());
    for part in parts {
        for entry in part.entries {
            entry_add(&mut entries, *entry);
        }
    }
    return ordered(entries.items);
};

const entry_add := fn(entries: *mut Entry[], entry: Entry) {
    if entries.push(entry) is .error(_) {
        meta.trap(.out_of_memory, "no memory to lay out a router");
    }
};

/// The order `find` relies on.
pub const ordered := fn(entries: Slice(*mut Entry)) -> Slice(*Entry) {
    slice.sort_by(entries, fn(left, right) left.information.form_compare(&right.information) == .less);
    return entries;
};

/// Which two routes cannot both stand in one router, "" where all can.
const entries_problem := fn(entries: Slice(*Entry)) -> String {
    for (index, left) in entries |> iter.enumerate() {
        for right in entries[index + 1..] {
            let first := &left.information;
            let second := &right.information;
            if first.method == second.method and first.is_same_form(second) {
                let one := f"{first.path} of `{left.router}`";
                return f"{one} and {second.path} of `{right.router}` answer the same {first.method.name()}";
            }
            if first.identifier == second.identifier {
                return f"{first.path} and {second.path} are both called `{first.identifier}` by a client";
            }
        }
    }
    return "";
};

/// A comparison with each constant index, which becomes one switch, and a direct call in each arm.
const dispatch := fn(
    $routes: Slice(*meta.Tagged(route.Route)),
    position: u64,
    step: route.Step,
    exchange: *mut http.Exchange,
) -> ?http.Status {
    unroll for (index, tagged) in routes |> iter.enumerate() {
        if index == position {
            return route.run(tagged.target, step, exchange);
        }
    }
    unreachable("an entry's position is one of its router's routes");
};

/// Every route, a line each, what guards it beside it.
pub const Router.format := fn(table: *Router, out: *mut io.Writer, options: text.Options) -> Result(void, error.Error) {
    out.write(f"{table.name}: {table.entries.count} routes")!;
    for entry in table.entries {
        out.write("\n  ")!;
        entry.information.format(out, options)!;
        if entry.router != table.name {
            out.write(f"  ({entry.router})")!;
        }
    }
};

/// The route of an identifier, `rooms_id_delete`, for a tool or a test.
pub const Router.find_identifier := fn(table: *Router, identifier: String) -> ?*Entry {
    return table.entries |> iter.find(fn[identifier](entry) entry.information.identifier == identifier);
};

pub const Found := union {
    entry: *Entry;
    /// The path is there, and none of these entries answers the method.
    other_methods: Slice(*Entry);
    none;
};

/// The entry that answers `method` on the decoded `path`, the values of its parts written to `parts`. The first pattern
/// that fits the path decides, whatever methods it has. HEAD is answered by a route of its own, or else as GET is, or
/// else as QUERY is.
pub const Router.find := fn(
    table: *Router,
    method: http.Method,
    path: String,
    parts: *mut String[route.PARTS_MAX],
) -> Found {
    let entries := table.entries;
    // Split once, not once for each route that is tried. A path with more segments than a route may have fits none.
    let mut words: String[route.SEGMENTS_MAX] = .{};
    let mut word_count: u64 = 0;
    for word in text.split(path[1..], '/') {
        if word_count == route.SEGMENTS_MAX {
            return .none;
        }
        words[word_count] = word;
        word_count += 1;
    }
    for (start, first) in entries |> iter.enumerate() {
        if not first.information.matches_words(words[0 .. word_count], parts) {
            continue;
        }
        let mut end := start + 1;
        while end < entries.count and entries[end].information.is_same_form(&first.information) limit none {
            end += 1;
        }
        let same := entries[start .. end];
        for tried in methods_for(method) {
            for entry in same {
                if entry.information.method == *tried {
                    return .entry(entry);
                }
            }
        }
        return .other_methods(same);
    }
    return .none;
};

const methods_for := fn(method: http.Method) -> Slice(*http.Method) {
    return switch method {
        case .get: { .{ .get } };
        case .head: { .{ .head, .get, .query } };
        case .query: { .{ .query } };
        case .post: { .{ .post } };
        case .put: { .{ .put } };
        case .patch: { .{ .patch } };
        case .delete: { .{ .delete } };
        case .options: { .{ .options } };
    };
};

/// What `admit` found, attached to the exchange for `handle`.
const Admitted := struct {
    entry: *Entry;
};

/// Answers a request that is whole. The answer stands in `exchange.response`.
pub const Router.answer := fn(table: *Router, exchange: *mut http.Exchange) -> http.Status {
    return switch table.admit(exchange) {
        case .some(status): { status };
        case .none: { table.handle(exchange) };
    };
};

/// Answers what the head of a request settles: maintenance, a browser's question before a request of another site, a path
/// nobody has, a write from another site, and what the route's requirements refuse. `.none` where the body is wanted;
/// then `handle` or `give_up` follows.
pub const Router.admit := fn(table: *Router, exchange: *mut http.Exchange) -> ?http.Status {
    if let .some(held) := guard.maintenance_answer(exchange) {
        return .some(finished(held, .none, exchange));
    }
    if cross_origin.is_preflight(exchange.request) {
        return .some(table.preflight(exchange));
    }

    let mut parts: String[route.PARTS_MAX] = .{};
    let entry := switch table.find(exchange.request.method, exchange.request.path, &mut parts) {
        case .entry(entry): { entry };
        case .other_methods(entries): {
            let status := route.refused(exchange, .method_not_allowed, "that path does not answer this method");
            // Behind the refusal, which begins the answer anew.
            allow_put(exchange, entries);
            return .some(finished(status, .none, exchange));
        };
        case .none: {
            return .some(finished(route.refused(exchange, .not_found, "no route for that path"), .none, exchange));
        };
    };
    let information := &entry.information;
    exchange.route = information.path;
    // So `context.live` tells what a handler that hangs is answering.
    context.live.rename(exchange.object, information.path);
    let policy := information.cross_origin;
    let is_attached := exchange.attach(route.Routing.{ route = information, parts }) is .value(_)
        and exchange.attach(Admitted.{ entry }) is .value(_);
    if not is_attached {
        let failure := error.create(.out_of_memory, "no memory to route a request");
        return .some(finished(exchange.failed(failure), .some(information), exchange));
    }
    if let .some(reason) := cross_origin.write_problem(policy, exchange) {
        let detail := "a request from another site may not change anything here";
        return .some(finished(route.refused(exchange, .forbidden, detail, reason), .some(information), exchange));
    }

    let refused := @trace("http.admit") { (entry.call)(entry.position, .admit, exchange) };
    return switch refused {
        case .some(status): {
            answer_check(information, status, exchange);
            .some(finished(status, .some(information), exchange))
        };
        case .none: { .none };
    };
};

/// Answers a request `admit` let pass, whose body is in now.
pub const Router.handle := fn(_: *Router, exchange: *mut http.Exchange) -> http.Status {
    let .some(admitted) := exchange.attached(Admitted) else {
        unreachable("`admit` attached it where it answered nothing");
    };
    let entry := admitted.entry;
    let answered := @trace("http.route") { (entry.call)(entry.position, .handle, exchange) };
    let .some(status) := answered else {
        unreachable("every route answers once it is handled");
    };
    answer_check(&entry.information, status, exchange);
    return finished(status, .some(&entry.information), exchange);
};

/// Ends a request `admit` let pass and `handle` will never see, since its body did not come. The answer is the caller's.
pub const Router.give_up := fn(_: *Router, exchange: *mut http.Exchange, status: http.Status) {
    if let .some(admitted) := exchange.attached(Admitted) {
        let entry := admitted.entry;
        _ = (entry.call)(entry.position, .give_up(status), exchange);
    }
};

const Router.preflight := fn(table: *Router, exchange: *mut http.Exchange) -> http.Status {
    let asked := http.Method.parse(exchange.request.header("Access-Control-Request-Method").or(""));
    let mut parts: String[route.PARTS_MAX] = .{};
    let .value(method) := asked else {
        return cross_origin.preflight(.none, .{}, .none, exchange);
    };
    return switch table.find(method, exchange.request.path, &mut parts) {
        case .entry(entry): {
            exchange.route = entry.information.path;
            cross_origin.preflight(
                entry.information.cross_origin,
                entry.information.cross_origin_text,
                .some(method),
                exchange,
            )
        };
        case .other_methods(_), .none: { cross_origin.preflight(.none, .{}, .some(method), exchange) };
    };
};

/// `Allow`, which a 405 carries.
const allow_put := fn(exchange: *mut http.Exchange, entries: Slice(*Entry)) {
    let mut names: list.Fixed(String, meta.values(http.Method).count) = .{};
    for entry in entries {
        if names.push(entry.information.method.name()) is .error(_) {
            break;
        }
    }
    route.header_put(exchange, "Allow", text.join(context.temporary, names.view(), ", ").or(""));
};

/// Holds an answer to what its route states. A 5xx but 503 is a bug by itself.
const answer_check := fn(information: *route.Information, status: http.Status, exchange: *http.Exchange) {
    if status.is_bug() {
        log.count("http.bugs", 1);
        log.error("a route broke", .{ request = exchange.id, route = information.identifier, status });
        return;
    }
    if information.answers(status) {
        return;
    }
    log.count("http.undeclared", 1);
    log.error(
        "a route answered a status it does not state",
        .{ request = exchange.id, route = information.identifier, status, at = information.span },
    );
    if IS_STRICT {
        meta.trap(.assert, f"{information.identifier} answered {status}, which its `statuses` lacks");
    }
};

/// What every answer goes through last: a refusal says something, unless it is one kept from before, a 503 says when to
/// come back, and another site's page can read even a refusal it is allowed to see. `routed` is the route that answers,
/// `.none` where no route does and no policy applies.
const finished := fn(status: http.Status, routed: ?*route.Information, exchange: *mut http.Exchange) -> http.Status {
    let mut answered := status;
    let is_silent := status.code() >= 400 and exchange.response.body.count == 0;
    if is_silent and not route.is_given_instead(exchange, status) {
        answered = exchange.problem(status, status.reason());
    }
    if answered == .service_unavailable and exchange.response.headers.count_of("Retry-After") == 0 {
        route.retry_after_put(exchange, time.seconds(1));
    }
    if let .some(information) := routed {
        cross_origin.apply(information.cross_origin, information.cross_origin_text, exchange);
    }
    return answered;
};
