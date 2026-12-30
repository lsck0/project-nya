//! `std/permission` on routes: what the caller must be allowed stands above the handler, and the build checks it.
//!
//! ```nya
//! const access := scope "std/http/permissions"(.{
//!     rules = guild,
//!     store = kept.Kept,
//!     table = guild_table,
//!     subject_of = player_of,
//! });
//!
//! #http.Route.{ method = .delete, path = "/rooms/{id}", statuses = .{ .no_content } }
//! #auth.SignedIn.{}
//! #access.Needs.{ permission = .room_delete, resource = "id" }
//! const room_delete := fn(exchange: *mut http.Exchange, id: RoomId) -> Result(http.Status, error.Error) { ... };
//! ```
//!
//! A route whose permission is no value of the enum does not compile, nor one whose resource is no part of its path, or
//! whose part is of another type than the handler takes. Of a handler that takes several resources, each is asked about
//! or excused by name.
//!
//! The table is asked anew for each request, so a role revoked in this process counts from the next one. One that another
//! process revoked in the same store counts after at most `unseen_max` of the table's options, a second by default. Where
//! the store cannot be asked for longer than that, guarded routes answer 500. The client learns that it may not; the log
//! learns why, step by step. `guards()` lists what every route needs.
scope permissions(
    /// The program's `std/permission`.
    rules: scope,
    /// What keeps the table: `rules.Unstored`, or a `Kept` of `std/permission/store`.
    store: type,
    /// The table to ask, or `.none` while there is none, as before a game's session begins: guarded routes are then not
    /// there.
    table: fn() -> ?*rules.Shared(store),
    /// Whom the caller is in the table, `.none` for one it does not know.
    subject_of: fn(caller: *auth.Caller) -> ?rules.SubjectType,
);

const auth := scope "std/http/auth";
const error := scope "std/error";
const http := scope "std/http";
const io := scope "std/io";
const list := scope "std/list";
const log := scope "std/log";
const meta := scope "std/meta";
const text := scope "std/text";

const Permission := rules.PermissionType;
const Subject := rules.SubjectType;
const Resource := rules.ResourceType;

/// Requirement: 403 for a caller who may not. It stands below `#auth.SignedIn`, whose caller it takes, and gives the
/// handler, where it wants one, a `Granted`.
pub const Needs := struct {
    permission: Permission;
    /// Needed beside it, every one.
    also: Slice(*Permission) = .{};
    /// Enough by itself where the caller made the thing: editing any post against editing one's own. Only the handler
    /// knows who made it, so it must take the `Granted` and ask its `may_act`.
    or_own: ?Permission = .none;
    /// The part of the path that names the resource, without its braces. Overwrites count only on a resource.
    resource: String = "";
    /// The variant of `Resource`, where that is a union of the things a program guards: `room` for a `room: RoomId`.
    /// Without it the part's name is the variant's.
    kind: String = "";
    /// The other resources the caller must be allowed it on: of a move from room to room, the second room.
    also_on: Slice(*On) = .{};
    /// The names of the handler's other parameters that are resources and that this asks nothing about, on purpose.
    excused: Slice(*String) = .{};
    /// Says on purpose that a route which takes resources asks about none, so that their overwrites do not count.
    is_everywhere: b8 = false;
    /// Answers a refusal with the 404 of a thing that is not there, for a caller who should not learn that it is.
    is_hidden: b8 = false;
};

/// One more resource, named as `Needs.resource` and `Needs.kind` name the first.
pub const On := struct {
    resource: String;
    kind: String = "";
};

/// What the caller may do, for a handler that asks more than its route did.
pub const Granted := struct {
    subject: Subject;
    /// The one `Needs.resource` names.
    resource: ?Resource;
    /// On every resource the route asked about.
    held: rules.Set;
    /// Only `or_own` let the caller in, so only its own things are its to touch.
    is_own_only: b8;
};

/// Whether the caller may do it to a thing `maker` made.
@must_use
pub const Granted.may_act := fn(granted: *Granted, maker: Subject) -> b8 {
    return not granted.is_own_only or granted.subject == maker;
};

pub const Needs.Given := Granted;
pub const Needs.Takes := auth.Caller;
pub const Needs.decides_caller: b8 = true;

pub const Needs.statuses := fn(needs: *Needs) -> Slice(*http.Status) {
    return if needs.is_hidden { .{ .not_found } } else { .{ .forbidden, .not_found } };
};

const HIDDEN := "nothing is here";

pub const Needs.meet := fn(
    needs: *Needs,
    exchange: *mut http.Exchange,
    caller: auth.Caller,
) -> Result(http.Met(Granted), error.Error) {
    let .some(asked) := table() else {
        return needs.refused(exchange, .not_found, HIDDEN, "there is no table of permissions now");
    };
    let .some(subject) := subject_of(&caller) else {
        return needs.refused(exchange, .forbidden, "you may not do this here", "the table knows no such caller");
    };
    let mut places := list.DynamicArray(?Resource).create(exchange.memory);
    places.reserve(needs.places_count() + 1)!;
    for index in 0 .. needs.places_count() {
        let on := needs.place(index);
        let named := resource_parse(on.kind_name(), http.path_part(exchange, on.resource).or(""));
        if named is .none {
            return needs.refused(exchange, .not_found, HIDDEN, f"the path names no resource in `{on.resource}`");
        }
        places.push(named)!;
    }
    if places.items.count == 0 {
        // Everywhere.
        places.push(.none)!;
    }
    let required := needs.all();
    let mut held := rules.Set.all;
    let mut why: ?rules.Explanation = .none;
    let memory := exchange.memory;
    let resources := places[..];
    let answered := @trace("permission.ask") {
        asked.ask(
            fn[needs, required, subject, resources, memory, mut held, mut why](permissions) {
                for place in resources {
                    held = held & permissions.resolve(subject, *place);
                    if why is .none and not needs.is_met(required, held) {
                        // Under one lock with the answer, so it explains this one and no later one.
                        why = switch permissions.explain(subject, *place, memory) {
                            case .value(explained): { .some(explained) };
                            case .error(.out_of_memory): { .none };
                        };
                    }
                }
            },
        )
    };
    if let .error(failure) := answered {
        // A hidden route does not tell itself from one that is not there by failing.
        if needs.is_hidden {
            return needs.refused(exchange, .not_found, HIDDEN, f"the permissions cannot be read: {failure}");
        }
        return .error(failure);
    }

    let missing := required.without(held);
    if not needs.is_met(required, held) {
        let reason := if let .some(explained) := &why {
            f"{subject} lacks {missing}: {explained}"
        } else {
            f"{subject} lacks {missing}"
        };
        return needs.refused(exchange, .forbidden, "you may not do this here", reason);
    }
    let first := resources[0];
    log.count("http.permission.granted", 1);
    return .value(.given(.{ subject, resource = first, held, is_own_only = not missing.is_empty() }));
};

/// Leaves the answer as it is.
pub const Needs.finish := fn(_: *Needs, _: *mut http.Exchange, status: http.Status) -> http.Status {
    return status;
};

const Needs.refused := fn(
    needs: *Needs,
    exchange: *mut http.Exchange,
    status: http.Status,
    detail: String,
    reason: String,
) -> Result(http.Met(Granted), error.Error) {
    log.count("http.permission.refused", 1);
    if needs.is_hidden {
        return .value(http.refuse(exchange, .not_found, HIDDEN, .{ reason }));
    }
    return .value(http.refuse(exchange, status, detail, .{ reason }));
};

const Needs.all := fn(needs: *Needs) -> rules.Set {
    return rules.Set.of(needs.also) | rules.Set.of(slice_of(&needs.permission));
};

const Needs.is_met := fn(needs: *Needs, required: rules.Set, held: rules.Set) -> b8 {
    if required.without(held).is_empty() {
        return true;
    }
    return if let .some(own) := needs.or_own {
        own in held and rules.Set.of(needs.also).without(held).is_empty()
    } else {
        false
    };
};

const slice_of := fn(permission: *Permission) -> Slice(*Permission) {
    return .{ start = permission, count = 1 };
};

// The resource.

const On.kind_name := fn(on: *On) -> String {
    return if on.kind.count > 0 { on.kind } else { on.resource };
};

/// How many resources the permission is asked on.
const Needs.places_count := fn(needs: *Needs) -> u64 {
    return if needs.resource.count > 0 { needs.also_on.count + 1 } else { 0 };
};

/// Of these, `resource` first.
const Needs.place := fn(needs: *Needs, index: u64) -> On
requires index < needs.places_count()
{
    return if index == 0 { .{ resource = needs.resource, kind = needs.kind } } else { needs.also_on[index - 1] };
};

/// The type of the resources called `kind`, all of them where `Resource` is no union.
const kind_type := fn(kind: String) -> ?type {
    if not (meta.kind(Resource) is .union) {
        return .some(Resource);
    }
    for variant in meta.variants(Resource) {
        if variant.name == kind {
            return .some(variant.type);
        }
    }
    return .none;
};

const is_resource := fn(T: type) -> b8 {
    if T == Resource {
        return true;
    }
    if meta.kind(Resource) is .union {
        for variant in meta.variants(Resource) {
            if variant.type == T {
                return true;
            }
        }
    }
    return false;
};

const resource_parse := fn(kind: String, words: String) -> ?Resource {
    return resource_read(Resource, kind, words);
};

const resource_read := fn(R: type, _: String, words: String) -> ?R
requires not (meta.kind(R) is .union)
{
    return switch R.parse(words) {
        case .value(parsed): { .some(parsed) };
        case .error(_): { .none };
    };
};

const resource_read := fn(R: type, kind: String, words: String) -> ?R
requires meta.kind(R) is .union
{
    unroll for variant in meta.variants(R) {
        if variant.type == void {
            continue;
        }
        if variant.name == kind {
            return switch variant.type.parse(words) {
                case .value(parsed): { .some(meta.variant_make(R, variant, parsed)) };
                case .error(_): { .none };
            };
        }
    }
    return .none;
};

// What the build checks.

/// Runs for each route that carries the tag.
pub const Needs.check := fn(needs: *Needs, target: meta.Declaration) -> Slice(*meta.Diagnostic) {
    let .function(handler) := target else {
        return meta.refused(target.span, "`Needs` guards a route, which is a function");
    };
    if meta.tag_find(target, http.Route) is .none {
        return meta.refused(target.span, "`Needs` guards a route, and this function has no `#http.Route`");
    }
    if meta.tag_find(target, http.Unguarded) is .some(_) or meta.tag_find(target, http.Anyone) is .some(_) {
        return meta.refused(target.span, "a route that needs a permission is not open as well");
    }
    let parameters := meta.parameters(handler);

    if needs.or_own is .some(_) {
        let mut is_asked := false;
        for parameter in parameters {
            is_asked = is_asked or parameter.type == Granted;
        }
        if not is_asked {
            return meta.refused(
                target.span,
                "`or_own` lets in who made the thing, so the handler must take a `Granted` and ask its `may_act`",
            );
        }
    }

    if needs.is_everywhere {
        if needs.resource.count > 0 or needs.also_on.count > 0 or needs.excused.count > 0 {
            return meta.refused(target.span, "a permission is asked on named resources or everywhere, not both");
        }
        return .{};
    }
    if needs.resource.count == 0 and needs.also_on.count > 0 {
        return meta.refused(target.span, "`resource` names the first resource and `also_on` the others");
    }

    for index in 0 .. needs.places_count() {
        let on := needs.place(index);
        let mut is_in_path := false;
        for name in http.path_names(target) {
            is_in_path = is_in_path or *name == on.resource;
        }
        if not is_in_path {
            return meta.refused(target.span, f"the path has no part `{on.resource}` to name the resource");
        }
        for earlier in 0 .. index {
            if needs.place(earlier).resource == on.resource {
                return meta.refused(target.span, f"`{on.resource}` is named twice, so one of the two means another");
            }
        }
        let .some(expected) := kind_type(on.kind_name()) else {
            return meta.refused(
                target.span,
                f"`{meta.type_info(Resource).name}` has no variant `{on.kind_name()}`; `kind` names the one that is meant",
            );
        };
        for parameter in parameters {
            if parameter.name == on.resource and parameter.type != expected {
                return meta.refused(
                    target.span,
                    f"the handler takes `{on.resource}` as another type than the permission is asked on, `{meta.type_info(expected).name}`",
                );
            }
        }
    }

    for name in needs.excused {
        let mut is_taken := false;
        for parameter in parameters {
            is_taken = is_taken or (parameter.name == *name and is_resource(parameter.type));
        }
        if not is_taken or needs.is_asked_on(*name) {
            return meta.refused(target.span, f"`excused` names `{*name}`, which is no resource left to excuse");
        }
    }
    for parameter in parameters {
        if is_resource(parameter.type) and not needs.is_asked_on(parameter.name) and not needs.is_excused(
            parameter.name,
        ) {
            return meta.refused(
                target.span,
                f"nothing says whether the caller may do this to `{parameter.name}`: name it in `resource` or `also_on`, or in `excused` where the permission is not about it",
            );
        }
    }
    return .{};
};

const Needs.is_asked_on := fn(needs: *Needs, name: String) -> b8 {
    for index in 0 .. needs.places_count() {
        if needs.place(index).resource == name {
            return true;
        }
    }
    return false;
};

const Needs.is_excused := fn(needs: *Needs, name: String) -> b8 {
    for excused in needs.excused {
        if *excused == name {
            return true;
        }
    }
    return false;
};

const push := fn(found: *mut list.DynamicArray($T), item: T) {
    if found.push(item) is .error(_) {
        meta.trap(.out_of_memory, "no room for what the build finds");
    }
};

// What a developer sees.

pub const Guard := struct {
    method: http.Method;
    path: String;
    /// `.none` where no permission guards the route.
    needs: ?Needs;
    /// Of an unguarded one, why.
    why: String = "";
};

const GUARDS := guards_make();

/// Every route of the program with what it needs, for a page of the program's own or a test that holds the list still.
pub const guards := fn() -> Slice(*Guard) {
    return GUARDS;
};

const guards_make := fn() -> Slice(*Guard) {
    let mut guards_found := list.DynamicArray(Guard).create(meta.arena());
    for route in meta.tagged(http.Route) {
        let needs := meta.tag_find(route.target, Needs);
        let why := if let .some(unguarded) := meta.tag_find(route.target, http.Unguarded) {
            unguarded.why
        } else if meta.tag_find(route.target, http.Anyone) is .some(_) {
            "anyone may call it"
        } else {
            ""
        };
        push(&mut guards_found, .{ method = route.tag.method, path = route.tag.path, needs, why });
    }
    return guards_found[..];
};

/// `delete /rooms/{id} needs .{ .room_delete } on {id}`
pub const Guard.format := fn(guard: *Guard, out: *mut io.Writer, _: text.Options) -> Result(void, error.Error) {
    out.write(f"{guard.method} {guard.path} ")!;
    let .some(needs) := &guard.needs else {
        out.write(if guard.why.count > 0 { f"unguarded: {guard.why}" } else { "unguarded" })!;
        return .value(.{});
    };
    out.write(f"needs {needs.all()}")!;
    if let .some(own) := needs.or_own {
        out.write(f" or .{own} of one's own")!;
    }
    for index in 0 .. needs.places_count() {
        out.write(if index == 0 { " on " } else { " and " })!;
        out.write(needs.place(index).resource)!;
    }
    for excused in needs.excused {
        out.write(f", not asked on {*excused}")!;
    }
    if needs.is_hidden {
        out.write(", hidden")!;
    }
};
