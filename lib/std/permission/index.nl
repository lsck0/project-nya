//! Who may do what to which thing, answered from roles and overwrites alone: Discord's model, for a guild of a game and
//! a route of a service alike. The program brings its own types: an enum of what may be done, who does it and to what.
//!
//! ```nya
//! const Permission := enum { play; kick; roles_manage; administrator; };
//!
//! const guild := scope "std/permission"(.{
//!     Permission = Permission,
//!     Subject = PlayerId,
//!     Resource = RoomId,
//!     administrator = .administrator,
//!     roles_manage = .roles_manage,
//! });
//!
//! let mut table := guild.Table.create(.{ name = "guild" })!;
//! let added := table.change(.program, .role_add(.{ name = "officer", position = 10, allow = .{ .kick } }))!;
//! _ = table.change(.program, .role_grant(.{ subject = player, role = added.role().or(guild.EVERYONE) }))!;
//! if table.has(player, .kick, room) { ... }
//! io.println(f"{table.explain(player, room, context.temporary)!}");
//! ```
//!
//! To lock a room, deny `@everyone` there, and before that allow it there to the roles of the moderators, the one who
//! locks included: what `@everyone` is denied on a resource is taken from everything its roles allow in general, and
//! only an overwrite on that resource gives it back. Someone above a moderator sets the one for its highest role. A
//! lock that would shut out its own maker is refused with `actor_shut_out`, for the maker could not open it again, and
//! one that would shut out a moderator above with `above_touched`.
//!
//! What a subject may do to a resource is found in this order, and changing the order changes what every table means:
//!
//! 1. the owner may do everything, whatever follows
//! 2. everything a held role allows, `@everyone` being a role each subject holds
//! 3. `administrator` is everything, on every resource, and skips to 7, unless it is itself forbidden
//! 4. the overwrite of `@everyone` on the resource: what it denies, then what it allows
//! 5. the overwrites of the other held roles: all they deny, then all they allow, so a role never takes from another
//! 6. the subject's own overwrite: what it denies, then what it allows
//! 7. without everything a held role forbids and everything the subject is forbidden, which nothing puts back
//!
//! The owner and the program itself are bound by nothing. A change by any other actor follows from two sentences:
//!
//! - Nobody level with the actor or above it, the actor itself aside, may do more or less by it, on any resource. A
//!   change of a role, `@everyone` among them, is judged by that effect: `Refused.above_touched` names one whom it
//!   would touch and in what. A change of one subject needs that subject below the actor.
//! - It gives nobody what the actor could not do in that place itself. Lifting a forbid or a deny is giving, and giving
//!   `administrator` is giving everything.
//!
//! The first is judged by the table as it stands, which leaves what a change does to those above only later. A forbid
//! would hold back whatever they are given later, so only the owner and the program add one to `@everyone`, and nobody
//! else adds one to a role that the owner, or another subject level with the actor or above, holds. An `allow` may
//! outlast: where a subject above may kick as an administrator and the actor lets `@everyone` kick, it still may once
//! it is no administrator any more. `explain` names the role that allows it, and taking the `allow` from that role
//! undoes it.
//!
//! `resolve` and `explain` run the same steps, so an explanation cannot differ from the answer. Each table stands in
//! `context.live`; each change is an `Entry`, kept in the table's audit, handed to a `Store` and logged, and each
//! refused one is logged with its reason. Of an answer that says no, whoever asked logs the explanation.
scope permission(
    /// A closed enum whose values are all below 64: what a subject may do is one word, a bit for each.
    Permission: type,
    Subject: type,
    Resource: type,
    /// Holding it is holding every permission.
    administrator: ?Permission = .none,
    /// Changing the table takes it. Without one only the owner and the program change anything.
    roles_manage: ?Permission = .none,
) requires Permission: Enumeration
    and Subject: Hashable + Equatable + Formattable + Sendable
    and Resource: Hashable + Equatable + Formattable + Sendable;

const arena := scope "std/arena";
const bits := scope "std/bits";
const container := scope "std/container";
const error := scope "std/error";
const flags := scope "std/flags";
const io := scope "std/io";
const list := scope "std/list";
const live := scope "std/live";
const log := scope "std/log";
const map := scope "std/map";
const math := scope "std/math";
const meta := scope "std/meta";
const set := scope "std/set";
const text := scope "std/text";
const thread := scope "std/thread";
const time := scope "std/time";

/// The parameters, for a scope that builds on this one.
pub const PermissionType := Permission;
pub const SubjectType := Subject;
pub const ResourceType := Resource;

/// The roles one table holds at once, `@everyone` among them, so that the roles of a subject are one word.
pub const ROLES_MAX: u64 = 64;

pub const ROLE_NAME_BYTES_MAX: u64 = 64;

/// The role every subject holds, at position 0. It is there from the start and allows nothing.
pub const EVERYONE: RoleId = 0;

/// Of `RoleId`, the bits that say where in the table the role stands.
const SLOT_BITS: u64 = 6;

const EVERYONE_BIT: u64 = 1;

const ROLES: u64 = 0;
const SUBJECTS: u64 = 1;
const OVERWRITES: u64 = 2;
const AUDITED: u64 = 3;
const CHANGES: u64 = 4;
const REFUSALS: u64 = 5;
const CHECKS: u64 = 6;

const TABLE: live.Kind = .{
    name = "permissions",
    numbers = .{
        .{ name = "roles" },
        .{ name = "subjects" },
        .{ name = "overwrites" },
        .{ name = "audited", bound = .overwrites },
        .{ name = "changes" },
        .{ name = "refusals" },
        .{ name = "checks", measured_only = true },
    },
};

// Sets.

/// Permissions together, `.{ .play, .kick }`, one word, and no word of another program's permissions. A store keeps the
/// text and not the word, which would mean other permissions once the enum changes.
pub const Set := flags.flags(Permission, u64);

// Roles and overwrites.

/// Names one role for as long as its table's audit counts: the number of the change that added it above the 6 bits of
/// its place, so the id of a removed role never names the one that took its place. As text it is a decimal number.
pub const RoleId := pub distinct u64;

const RoleId.slot := fn(id: RoleId) -> u64 {
    return u64.(id) & (ROLES_MAX - 1);
};

const RoleId.bit := fn(id: RoleId) -> u64 {
    return u64.(1) << id.slot();
};

pub const RoleName := struct {
    bytes: u8[ROLE_NAME_BYTES_MAX] = .{};
    count: u64 = 0;
};

/// 1 to `ROLE_NAME_BYTES_MAX` bytes and no control character, which could forge a line of a log.
pub const RoleName.parse := fn(name: String) -> Result(RoleName, union { name_invalid; }) {
    if name.count == 0 or name.count > ROLE_NAME_BYTES_MAX {
        return .error(.name_invalid);
    }
    let mut kept: RoleName = .{ count = name.count };
    let bytes := name.bytes();
    for index in 0 .. bytes.count {
        if bytes[index] < 0x20 or bytes[index] == 0x7F {
            return .error(.name_invalid);
        }
        kept.bytes[index] = bytes[index];
    }
    return kept;
};

pub const RoleName.text := fn(name: *RoleName) -> String {
    return .{ start = &name.bytes[0], count = name.count };
};

pub const RoleName.format := fn(name: *RoleName, out: *mut io.Writer, _: text.Options) -> Result(void, error.Error) {
    out.write(name.text())!;
};

pub const Role := struct {
    // The fields that the walk over a subject's roles reads stand first, in one cache line with `id`, the name last.
    id: RoleId = 0;
    allow: Set = .{};
    /// Taken from every holder on every resource, whatever else allows it. Only the owner stands above it.
    forbid: Set = .{};
    /// Its rank. 0 is `@everyone`'s alone; two roles at one position do not outrank each other.
    position: u16 = 0;
    name: RoleName = .{};
};

/// What one role or subject is denied and allowed on one resource, over what its roles say.
pub const Overwrite := struct {
    allow: Set = .{};
    deny: Set = .{};
};

pub const Overwrite.is_empty := fn(overwrite: Overwrite) -> b8 {
    return overwrite.allow.is_empty() and overwrite.deny.is_empty();
};

/// Whom an overwrite is about.
pub const Target := union {
    role: RoleId;
    subject: Subject;
};

/// Who changes the table. No text parses into `.program`, so nothing from outside can pass for it.
pub const Actor := union {
    /// The program itself, a migration or a console command, bound by nothing.
    program;
    @implicit subject: Subject;
};

pub const Membership := struct {
    subject: Subject;
    role: RoleId;
};

// Changes.

/// What is `.none` stays as it is.
pub const RoleEdit := struct {
    role: RoleId;
    name: ?String = .none;
    position: ?u16 = .none;
    allow: ?Set = .none;
    forbid: ?Set = .none;
};

/// What an actor asks for.
pub const Change := union {
    role_add: struct { name: String; position: u16; allow: Set = .{}; forbid: Set = .{}; };
    role_edit: RoleEdit;
    /// Takes it from everyone who holds it, and its overwrites with it.
    role_remove: RoleId;
    role_grant: Membership;
    role_revoke: Membership;
    /// Replaces what the subject is forbidden, whatever its roles allow.
    subject_forbid: struct { subject: Subject; forbid: Set; };
    /// Replaces the overwrite that stands there. An empty one clears it. Denying `@everyone` locks the resource to all
    /// but the roles and subjects allowed there, moderators and the actor not excepted, so theirs come first.
    overwrite_set: struct { resource: Resource; target: Target; allow: Set = .{}; deny: Set = .{}; };
    owner_set: ?Subject;
};

/// What a change did, with what was there before, so that a store can write it and a reader undo it.
pub const Effect := union {
    role_added: Role;
    role_edited: struct { before: Role; after: Role; };
    /// With how many held it and how many overwrites named it.
    role_removed: struct { role: Role; subjects: u64; overwrites: u64; };
    role_granted: Membership;
    role_revoked: Membership;
    subject_forbidden: struct { subject: Subject; before: Set; after: Set; };
    /// `after` is empty where the overwrite was cleared.
    overwrite_set: struct { resource: Resource; target: Target; before: Overwrite; after: Overwrite; };
    owner_set: struct { before: ?Subject; after: ?Subject; };
};

/// One change in the audit: who, what and when.
pub const Entry := struct {
    /// From 1, one more for each change, without a gap.
    number: u64;
    at: time.Instant;
    actor: Actor;
    effect: Effect;
};

/// The role the change is about.
pub const Entry.role := fn(entry: *Entry) -> ?RoleId {
    return switch &entry.effect {
        case .role_added(role): { role.id };
        case .role_edited(edited): { edited.after.id };
        case .role_removed(removed): { removed.role.id };
        case .role_granted(membership), .role_revoked(membership): { membership.role };
        case .overwrite_set(overwritten): {
            switch overwritten.target {
                case .role(id): { id };
                case .subject(_): { .none };
            }
        };
        case .subject_forbidden(_), .owner_set(_): { .none };
    };
};

pub const Bounded := enum {
    roles;
    subjects;
    overwrites;
};

/// One of the answers a change would change.
pub const Touched := struct {
    subject: Subject;
    /// `.none` for everywhere no overwrite stands.
    resource: ?Resource;
    permission: Permission;
    /// Whether the subject would gain it, or else lose it.
    is_gained: b8;
};

/// Why a change does not happen. The table is then as it was.
pub const Refused := union {
    /// The actor does not hold `roles_manage`.
    not_allowed;
    /// Only the owner and the program choose the owner and add to what `@everyone` is forbidden.
    not_owner;
    role_unknown: RoleId;
    /// Every subject holds `@everyone`: it cannot be removed, granted, revoked, renamed or moved.
    role_is_everyone;
    name_invalid;
    name_taken: RoleId;
    /// Position 0 is `@everyone`'s.
    position_invalid;
    /// The role stands at or above the actor's highest one, or would.
    role_not_below: RoleId;
    /// The change of a role would give to a subject that is not below the actor, or take from it.
    above_touched: Touched;
    /// The role would forbid more, and this holder is the owner or not below the actor.
    forbid_held_above: Subject;
    /// The overwrite would take this from the actor on the resource, who then could not undo it. Someone above first
    /// allows it there to a role of the actor.
    actor_shut_out: Set;
    /// The subject is the actor itself, or its highest role is at or above the actor's.
    subject_not_below: Subject;
    /// What the change would give and the actor does not hold.
    not_held: Set;
    /// What the overwrite both allows and denies.
    allowed_and_denied: Set;
    /// `administrator` holds everywhere or nowhere, so no overwrite names it.
    administrator_overwritten;
    full: Bounded;
    out_of_memory;
};

// The table.

const Member := struct {
    /// A bit for each role held, but for `@everyone`'s.
    roles: u64 = 0;
    forbid: Set = .{};
};

const OverwriteKey := struct {
    resource: Resource;
    target: Target;
};

/// Which roles and how many subjects have an overwrite on a resource, so a role without one costs no search.
const Overwritten := struct {
    roles: u64 = 0;
    subjects: u64 = 0;
};

pub const TableOptions := struct {
    /// What `context.live` and every log line call the table.
    name: String = "";
    memory: ?*mut arena.Arena = .none;
    /// Subjects that hold a role or are forbidden something. Any other resolves as `@everyone` does and takes no room.
    subjects_max: u64 = 1 << 20;
    overwrites_max: u64 = 1 << 16;
    /// The entries the table itself keeps, the oldest dropped first. A store keeps them all.
    audited_max: u64 = 1024;
    /// Of a `Shared` whose store other processes write too: the longest one of their changes may go unseen here,
    /// counted while the machine is awake. Shorter asks the store for its version more often, zero before every answer.
    unseen_max: time.Duration = time.seconds(1);
};

/// The roles, who holds them, the overwrites and the last changes. One thread's; threads share a `Shared`.
@opaque
pub const Table := struct {
    options: TableOptions;
    roles: Role[ROLES_MAX] = .{};
    /// A bit for each place of `roles` in use.
    roles_used: u64 = EVERYONE_BIT;
    members: map.Map(Subject, Member);
    overwrites: map.Map(OverwriteKey, Overwrite);
    resources: map.Map(Resource, Overwritten);
    owned_by: ?Subject = .none;
    audited: container.Queue(Entry);
    audited_dropped: u64 = 0;
    /// The number of the last entry.
    version_last: u64 = 0;
    /// Of a `Shared`: when, by `context.clock.elapsed`, the rows were last known to be the store's.
    confirmed: ?time.Duration = .none;
    object: live.Object = .{};
};

/// Gives the table the rows of another, which then differs in its audit alone.
const Table.rows_copy := fn(table: *mut Table, from: *Table) -> Result(void, arena.OutOfMemory) {
    table.rows_clear();
    table.members.reserve(from.members.count)!;
    for (subject, member) in from.members.walk() {
        table.members.put(*subject, *member)!;
    }
    table.overwrites.reserve(from.overwrites.count)!;
    for (key, overwrite) in from.overwrites.walk() {
        table.overwrites.put(*key, *overwrite)!;
    }
    table.resources.reserve(from.resources.count)!;
    for (resource, overwritten) in from.resources.walk() {
        table.resources.put(*resource, *overwritten)!;
    }
    // Last, for without its roles a table half copied allows nothing.
    table.roles = from.roles;
    table.roles_used = from.roles_used;
    table.owned_by = from.owned_by;
    table.version_last = from.version_last;
    table.counted();
};

/// A table in which nobody may do anything.
pub const Table.create := fn(
    options: TableOptions = .{},
    site: meta.Location = meta.caller(),
) -> Result(Table, arena.OutOfMemory) {
    let mut table := Table.empty(options, site)!;
    table.audited.reserve(options.audited_max, site)!;
    table.object = context.live.open(&TABLE, options.name, site);
    context.live.capacity_set(table.object, ROLES, ROLES_MAX);
    context.live.capacity_set(table.object, SUBJECTS, options.subjects_max);
    context.live.capacity_set(table.object, OVERWRITES, options.overwrites_max);
    context.live.capacity_set(table.object, AUDITED, options.audited_max);
    table.counted();
    return table;
};

/// Listed nowhere and without room for an audit.
const Table.empty := fn(options: TableOptions, site: meta.Location) -> Result(Table, arena.OutOfMemory) {
    let memory := if let .some(given) := options.memory { given } else { context.allocator };
    let mut table: Table = .{
        options,
        members = map.Map(Subject, Member).create(memory, site),
        overwrites = map.Map(OverwriteKey, Overwrite).create(memory, site),
        resources = map.Map(Resource, Overwritten).create(memory, site),
        audited = container.Queue(Entry).create(memory, site),
    };
    table.roles[0].name = everyone_name();
    return table;
};

/// Takes the table off `context.live`. Its memory goes with its arena.
#resource.Release
pub const Table.destroy := fn(table: *mut Table) {
    context.live.close(table.object);
    table.object = .{};
};

/// Forgets everything, the audit too: nobody may do anything again.
pub const Table.clear := fn(table: *mut Table) {
    table.audited.clear();
    table.audited_dropped = 0;
    table.rows_clear();
};

const Table.rows_clear := fn(table: *mut Table) {
    table.roles = .{};
    table.roles[0].name = everyone_name();
    table.roles_used = EVERYONE_BIT;
    table.members.clear();
    table.overwrites.clear();
    table.resources.clear();
    table.owned_by = .none;
    table.version_last = 0;
    table.confirmed = .none;
    table.counted();
};

/// One row of a stored table.
pub const Row := union {
    role: Role;
    membership: Membership;
    forbidden: struct { subject: Subject; forbid: Set; };
    overwrite: struct { resource: Resource; target: Target; overwrite: Overwrite; };
    owner: Subject;
    /// The number of the last entry written, without which ids of roles would come twice.
    version: u64;
};

/// Puts back a row a store kept, without an entry. Roles come before what names them. A row that no change could have
/// made is refused, and a table half filled is one to `clear`. The counters of `context.live` are brought up by
/// `load_done`, once after the last row.
pub const Table.load := fn(table: *mut Table, row: Row) -> Result(void, Refused) {
    switch row {
        case .role(role): {
            let slot := role.id.slot();
            if role.id == EVERYONE {
                if role.position != 0 {
                    return .error(.position_invalid);
                }
                table.roles[0] = role;
                table.roles[0].name = everyone_name();
            } else {
                if slot == 0 or table.role_at(slot) is .some(_) {
                    return .error(.role_unknown(role.id));
                }
                if role.position == 0 {
                    return .error(.position_invalid);
                }
                let name := RoleName.parse(role.name.text())!;
                table.name_reach(name.text(), role.id)!;
                table.roles[slot] = role;
                table.roles_used |= role.id.bit();
            }
        };
        case .membership(membership): {
            let role := table.role_known(membership.role)!;
            if role.id == EVERYONE {
                return .error(.role_is_everyone);
            }
            let member := table.member_make(membership.subject)!;
            member.roles |= role.id.bit();
        };
        case .forbidden(.{ subject, forbid }): {
            if not forbid.is_empty() {
                let member := table.member_make(subject)!;
                member.forbid = forbid;
            }
        };
        case .overwrite(.{ resource, target, overwrite }): {
            table.overwrite_check(target, overwrite)!;
            if not overwrite.is_empty() {
                table.overwrite_make(.{ resource, target })!;
                table.overwrite_put(.{ resource, target }, overwrite);
            }
        };
        case .owner(subject): {
            table.owned_by = subject;
        };
        case .version(version): {
            table.version_last = version;
        };
    }
};

/// The end of a load: the counters of `context.live` say what the rows are now, once and not for each row.
pub const Table.load_done := fn(table: *Table) {
    table.counted();
};

// Reading it.

/// Different after every change, for whoever keeps answers.
pub const Table.version := fn(table: *Table) -> u64 {
    return table.version_last;
};

pub const Table.name := fn(table: *Table) -> String {
    return table.options.name;
};

pub const Table.owner := fn(table: *Table) -> ?Subject {
    return table.owned_by;
};

/// `.none` for a role that was removed, whatever stands in its place now.
pub const Table.role := fn(table: *Table, id: RoleId) -> ?*Role {
    let .some(role) := table.role_at(id.slot()) else {
        return .none;
    };
    return if role.id == id { .some(role) } else { .none };
};

pub const Table.role_named := fn(table: *Table, name: String) -> ?*Role {
    for role in table.roles_all() {
        if role.name.text() == name {
            return .some(role);
        }
    }
    return .none;
};

/// `@everyone` first, then the others by their place.
pub const Table.roles_all := fn(table: *Table) -> RoleWalk {
    return .{ table, rest = table.roles_used };
};

pub const Table.roles_held := fn(table: *Table, subject: Subject) -> RoleWalk {
    return .{ table, rest = table.members.get(subject).or(.{}).roles | EVERYONE_BIT };
};

pub const RoleWalk := struct {
    table: *Table;
    rest: u64;
};

pub const RoleWalk.Item := *Role;

pub const RoleWalk.next := fn(walk: *mut RoleWalk) -> ?*Role {
    if walk.rest == 0 {
        return .none;
    }
    let slot := bits.trailing_zeros(walk.rest);
    walk.rest &= walk.rest - 1;
    return .some(&walk.table.roles[slot]);
};

pub const RoleWalk.walk := fn(walk: RoleWalk) -> RoleWalk {
    return walk;
};

/// What the subject itself is forbidden, beside what its roles forbid.
pub const Table.forbidden := fn(table: *Table, subject: Subject) -> Set {
    return table.members.get(subject).or(.{}).forbid;
};

pub const SubjectWalk := struct {
    members: map.Walk(Subject, Member);
};

pub const SubjectWalk.Item := *Subject;

pub const SubjectWalk.next := fn(walk: *mut SubjectWalk) -> ?*Subject {
    let (subject, _) := walk.members.next()?;
    return .some(subject);
};

pub const SubjectWalk.walk := fn(walk: SubjectWalk) -> SubjectWalk {
    return walk;
};

/// Every subject that holds a role or is forbidden something.
pub const Table.subjects := fn(table: *Table) -> SubjectWalk {
    return .{ members = table.members.walk() };
};

/// Empty where none stands.
pub const Table.overwrite := fn(table: *Table, resource: Resource, target: Target) -> Overwrite {
    return table.overwrites.get(.{ resource, target }).or(.{});
};

pub const OverwriteWalk := struct {
    overwrites: map.Walk(OverwriteKey, Overwrite);
};

pub const OverwriteWalk.Item := struct { resource: Resource; target: Target; overwrite: Overwrite; };

pub const OverwriteWalk.next := fn(walk: *mut OverwriteWalk) -> ?OverwriteWalk.Item {
    let (key, overwrite) := walk.overwrites.next()?;
    return .some(.{ resource = key.resource, target = key.target, overwrite = *overwrite });
};

pub const OverwriteWalk.walk := fn(walk: OverwriteWalk) -> OverwriteWalk {
    return walk;
};

pub const Table.overwrites_all := fn(table: *Table) -> OverwriteWalk {
    return .{ overwrites = table.overwrites.walk() };
};

/// The last changes, oldest first. Of a table that several processes store, those made here; the store has all.
pub const Table.audit := fn(table: *Table) -> container.SlotWalk(*Entry) {
    return table.audited.walk();
};

/// How many entries the table made and no longer keeps.
pub const Table.audit_dropped := fn(table: *Table) -> u64 {
    return table.audited_dropped;
};

/// `guild: 4 roles, 31 subjects, 2 overwrites, owner 7, at change 58`, and a line for each role.
pub const Table.format := fn(table: *Table, out: *mut io.Writer, _: text.Options) -> Result(void, error.Error) {
    out.write(f"{table.options.name}: {bits.count_ones(table.roles_used)} roles, {table.members.count} subjects, ")!;
    out.write(f"{table.overwrites.count} overwrites, ")!;
    if let .some(owner) := table.owned_by {
        out.write(f"owner {owner}, ")!;
    }
    out.write(f"at change {table.version_last}")!;
    for role in table.roles_all() {
        out.write(f"\n  {role.name} {role.id} at {role.position} allows [{role.allow}]")!;
        if not role.forbid.is_empty() {
            out.write(f", forbids [{role.forbid}]")!;
        }
    }
};

// Resolving.

/// Everything `subject` may do to `resource`, or, without one, everywhere no overwrite stands.
#pure
pub const Table.resolve := fn(table: *Table, subject: Subject, resource: ?Resource = .none) -> Set {
    return table.resolve_stepwise(subject, resource, &NOW, fn(_) {});
};

pub const Table.has := fn(table: *Table, subject: Subject, permission: Permission, resource: ?Resource = .none) -> b8 {
    if live.IS_MEASURING {
        context.live.add(table.object, CHECKS);
    }
    return permission in table.resolve(subject, resource);
};

/// Whether `subject` holds `any` on `resource`, or holds `own` there and is `maker`, whose thing it is: editing any
/// post against editing one's own, as one question, so that nobody asks only half of it.
pub const Table.may_act := fn(
    table: *Table,
    subject: Subject,
    resource: Resource,
    maker: Subject,
    any: Permission,
    own: Permission,
) -> b8 {
    if live.IS_MEASURING {
        context.live.add(table.object, CHECKS);
    }
    let held := table.resolve(subject, resource);
    return any in held or (subject == maker and own in held);
};

/// What a step goes by.
pub const Rule := union {
    owner;
    role_allows: RoleId;
    administrator;
    overwrite_denies: Target;
    overwrite_allows: Target;
    role_forbids: RoleId;
    subject_forbidden;
};

/// One step on the way to an answer.
pub const Step := struct {
    rule: Rule;
    /// Everything the rule names.
    named: Set;
    /// What it changed: nothing where an earlier step had done it.
    added: Set;
    removed: Set;
    /// What the subject may do once the step is taken.
    after: Set;
};

pub const Explanation := struct {
    subject: Subject;
    resource: ?Resource;
    /// In the order they were taken, those that changed nothing among them.
    steps: Slice(*Step);
    answer: Set;
    /// The roles the steps name, as they were.
    roles: Slice(*Role);
    /// The table's version it was made at.
    version: u64;
};

/// `resolve` with every step it took. A subject holding roles without number costs a step for each.
pub const Table.explain := fn(
    table: *Table,
    subject: Subject,
    resource: ?Resource,
    memory: *mut arena.Arena,
) -> Result(Explanation, arena.OutOfMemory) {
    let held := table.members.get(subject).or(.{}).roles | EVERYONE_BIT;
    let held_count := bits.count_ones(held);
    let mut roles := list.DynamicArray(Role).create(memory);
    roles.reserve(held_count)!;
    for role in table.roles_held(subject) {
        _ = roles.push(*role)!;
    }
    // A role allows, forbids, and is denied and allowed on the resource; four more steps are nobody's role.
    let mut steps := list.DynamicArray(Step).create(memory);
    steps.reserve(held_count * 4 + 4)!;
    let answer := table.resolve_stepwise(
        subject,
        resource,
        &NOW,
        fn[mut steps](step) {
            // Within the room reserved, so it cannot fail.
            _ = steps.push(step);
        },
    );
    return Explanation.{
        subject,
        resource,
        steps = steps[..],
        answer,
        roles = roles[..],
        version = table.version_last,
    };
};

/// The step that settled whether the answer holds `permission`: the last that added or removed it. `.none` where no
/// rule ever allowed it.
pub const Explanation.decided_by := fn(explanation: *Explanation, permission: Permission) -> ?*Step {
    let mut decided: ?*Step = .none;
    for step in explanation.steps {
        if permission in step.added or permission in step.removed {
            decided = .some(step);
        }
    }
    return decided;
};

/// ```text
/// 7 on 3 may [.play], at change 58
///   role @everyone allows [.play]: adds [.play]
///   role officer allows [.play .kick]: adds [.kick]
///   overwrite of role officer denies [.kick]: removes [.kick]
/// ```
pub const Explanation.format := fn(
    explanation: *Explanation,
    out: *mut io.Writer,
    _: text.Options,
) -> Result(void, error.Error) {
    out.write(f"{explanation.subject}")!;
    if let .some(resource) := explanation.resource {
        out.write(f" on {resource}")!;
    }
    out.write(f" may [{explanation.answer}], at change {explanation.version}")!;
    for step in explanation.steps {
        out.write("\n  ")!;
        switch step.rule {
            case .owner: { out.write("owner, allowed")!; };
            case .administrator: { out.write("administrator, allowed")!; };
            case .subject_forbidden: { out.write("the subject is forbidden")!; };
            case .role_allows(id): {
                explanation.role_write(out, id)!;
                out.write(" allows")!;
            };
            case .role_forbids(id): {
                explanation.role_write(out, id)!;
                out.write(" forbids")!;
            };
            case .overwrite_denies(target): {
                explanation.target_write(out, target)!;
                out.write(" denies")!;
            };
            case .overwrite_allows(target): {
                explanation.target_write(out, target)!;
                out.write(" allows")!;
            };
        }
        out.write(f" [{step.named}]: ")!;
        if not step.added.is_empty() {
            out.write(f"adds [{step.added}]")!;
        } else if not step.removed.is_empty() {
            out.write(f"removes [{step.removed}]")!;
        } else {
            out.write("changes nothing")!;
        }
    }
};

const Explanation.role_write := fn(
    explanation: *Explanation,
    out: *mut io.Writer,
    id: RoleId,
) -> Result(void, error.Error) {
    out.write("role ")!;
    for role in explanation.roles {
        if role.id == id {
            out.write(role.name.text())!;
        }
    }
};

const Explanation.target_write := fn(
    explanation: *Explanation,
    out: *mut io.Writer,
    target: Target,
) -> Result(void, error.Error) {
    out.write("overwrite of ")!;
    switch target {
        case .role(id): { explanation.role_write(out, id)!; };
        case .subject(_): { out.write("the subject")!; };
    }
};

/// The roles and overwrites as they stand.
const Now := struct {};

const NOW: Now = .{};

const Now.held := fn(_: *Now, held: u64) -> u64 {
    return held;
};

const Now.role := fn(_: *Now, role: *Role) -> *Role {
    return role;
};

const Now.overwritten := fn(_: *Now, table: *Table, resource: Resource) -> Overwritten {
    return table.resources.get(resource).or(.{});
};

const Now.overwrite := fn(_: *Now, table: *Table, resource: Resource, target: Target) -> Overwrite {
    return table.overwrite(resource, target);
};

/// As they would stand with one role changed, without changing it.
const Revision := struct {
    role: Role;
    /// Nobody holds it any more, so its overwrites do not count either.
    is_removed: b8 = false;
    /// The role's overwrite on one resource.
    place: ?Resource = .none;
    overwrite: Overwrite = .{};
};

const Revision.held := fn(revision: *Revision, held: u64) -> u64 {
    return if revision.is_removed { held & ~revision.role.id.bit() } else { held };
};

const Revision.role := fn(revision: *Revision, role: *Role) -> *Role {
    return if role.id == revision.role.id { &revision.role } else { role };
};

const Revision.overwritten := fn(revision: *Revision, table: *Table, resource: Resource) -> Overwritten {
    let mut overwritten := table.resources.get(resource).or(.{});
    if revision.place == .some(resource) {
        // The empty overwrite of a role changes nothing, so the bit may stand for one.
        overwritten.roles |= revision.role.id.bit();
    }
    return overwritten;
};

const Revision.overwrite := fn(revision: *Revision, table: *Table, resource: Resource, target: Target) -> Overwrite {
    if revision.place == .some(resource) and target == Target.role(revision.role.id) {
        return revision.overwrite;
    }
    return table.overwrite(resource, target);
};

/// The order at the top of this file, over the table as `view` shows it, telling `observe` each step. `resolve` passes
/// one that does nothing, which leaves no trace of the steps in its code.
const Table.resolve_stepwise := fn(
    table: *Table,
    subject: Subject,
    resource: ?Resource,
    view: *$V,
    $observe: fn(step: Step),
) -> Set {
    if table.is_owner(subject) {
        observe(Step.of(.owner, Set.all, .{}, Set.all));
        return Set.all;
    }
    let member := table.members.get(subject).or(.{});
    let held := view.held(member.roles | EVERYONE_BIT);
    let mut may: Set = .{};
    let mut forbidden := member.forbid;
    for place in RoleWalk.{ table, rest = held } {
        let role := view.role(place);
        let before := may;
        may = may | role.allow;
        forbidden = forbidden | role.forbid;
        observe(Step.of(.role_allows(role.id), role.allow, before, may));
    }
    let is_administrator := if let .some(everything) := administrator {
        everything in may and not (everything in forbidden)
    } else {
        false
    };
    if is_administrator {
        observe(Step.of(.administrator, Set.all, may, Set.all));
        may = Set.all;
    } else if let .some(place) := resource {
        may = table.overwrites_apply(subject, place, held, may, view, observe);
    }
    if forbidden.is_empty() {
        return may;
    }
    for place in RoleWalk.{ table, rest = held } {
        let role := view.role(place);
        if not role.forbid.is_empty() {
            let before := may;
            may = may.without(role.forbid);
            observe(Step.of(.role_forbids(role.id), role.forbid, before, may));
        }
    }
    if not member.forbid.is_empty() {
        let before := may;
        may = may.without(member.forbid);
        observe(Step.of(.subject_forbidden, member.forbid, before, may));
    }
    return may;
};

const Table.overwrites_apply := fn(
    table: *Table,
    subject: Subject,
    resource: Resource,
    held: u64,
    start: Set,
    view: *$V,
    $observe: fn(step: Step),
) -> Set {
    let overwritten := view.overwritten(table, resource);
    let mut may := start;
    // `@everyone` first and alone, then the other roles together.
    let groups: u64[2] = .{ overwritten.roles & EVERYONE_BIT, overwritten.roles & held & ~EVERYONE_BIT };
    for group in groups[..] {
        for role in RoleWalk.{ table, rest = *group } {
            may = overwrite_deny(view.overwrite(table, resource, .role(role.id)), .role(role.id), may, observe);
        }
        for role in RoleWalk.{ table, rest = *group } {
            may = overwrite_allow(view.overwrite(table, resource, .role(role.id)), .role(role.id), may, observe);
        }
    }
    if overwritten.subjects > 0 {
        let own := table.overwrite(resource, .subject(subject));
        may = overwrite_deny(own, .subject(subject), may, observe);
        may = overwrite_allow(own, .subject(subject), may, observe);
    }
    return may;
};

const overwrite_deny := fn(overwrite: Overwrite, target: Target, before: Set, $observe: fn(step: Step)) -> Set {
    let after := before.without(overwrite.deny);
    if not overwrite.deny.is_empty() {
        observe(Step.of(.overwrite_denies(target), overwrite.deny, before, after));
    }
    return after;
};

const overwrite_allow := fn(overwrite: Overwrite, target: Target, before: Set, $observe: fn(step: Step)) -> Set {
    let after := before | overwrite.allow;
    if not overwrite.allow.is_empty() {
        observe(Step.of(.overwrite_allows(target), overwrite.allow, before, after));
    }
    return after;
};

const Step.of := fn(rule: Rule, named: Set, before: Set, after: Set) -> Step {
    return .{ rule, named, added = after.without(before), removed = before.without(after), after };
};

const Table.is_owner := fn(table: *Table, subject: Subject) -> b8 {
    return if let .some(owner) := table.owned_by { owner == subject } else { false };
};

// Rank.

/// Above the position of any role.
const RANK_OWNER: u32 = u32.maximum;

const Table.rank := fn(table: *Table, subject: Subject) -> u32 {
    if table.is_owner(subject) {
        return RANK_OWNER;
    }
    let mut highest: u32 = 0;
    for role in table.roles_held(subject) {
        highest = math.max(highest, role.position);
    }
    return highest;
};

/// The highest role held, `@everyone` where there is no other: the title beside a name.
pub const Table.role_highest := fn(table: *Table, subject: Subject) -> *Role {
    let mut highest := &table.roles[0];
    for role in table.roles_held(subject) {
        if role.position > highest.position {
            highest = role;
        }
    }
    return highest;
};

/// Whether `actor` may act on `subject` at all, to kick or to demote it. Equals do not outrank each other and nobody
/// outranks itself. The program asks this beside `has`: a permission says what may be done, never to whom.
pub const Table.outranks := fn(table: *Table, actor: Actor, subject: Subject) -> b8 {
    return switch actor {
        case .program: { true };
        case .subject(acting): { acting != subject and table.rank(acting) > table.rank(subject) };
    };
};

// Changing it.

/// Makes the change, or refuses it and leaves the table as it was. The entry is what a store would write; a table that
/// is stored and shared changes through `Shared`, which does both.
pub const Table.change := fn(table: *mut Table, actor: Actor, change: Change) -> Result(Entry, Refused) {
    let entry := table.prepare(actor, change)!;
    table.apply(&entry);
    return entry;
};

/// The first half of a change: whether `actor` may, and what it would do. It makes the room the change needs, so
/// `apply` cannot fail; an entry never applied is given to `discard`. Nothing may change the table in between.
pub const Table.prepare := fn(table: *mut Table, actor: Actor, change: Change) -> Result(Entry, Refused) {
    let judged := @trace("permission.judge") { table.effect_of(actor, change) };
    let made: Result(Effect, Refused) = switch judged {
        case .value(effect): {
            switch table.room_make(&effect) {
                case .value(_): { .value(effect) };
                case .error(refused): { .error(refused) };
            }
        };
        case .error(refused): { .error(refused) };
    };
    let effect := switch made {
        case .value(effect): { effect };
        case .error(refused): {
            table.refusal_count(refused);
            log.warn("a change of permissions was refused", .{ table = table.options.name, actor, change, refused });
            return .error(refused);
        };
    };
    return Entry.{ number = table.version_last + 1, at = context.clock.now(), actor, effect };
};

const Table.refusal_count := fn(table: *Table, refused: Refused) {
    // The text is copied into the slot of the table in `context.live`, so the scratch it was formatted in is given back.
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    context.live.add(table.object, REFUSALS);
    context.live.failed(table.object, f"{refused}");
};

/// The second half: makes the change and adds it to the audit.
pub const Table.apply := fn(table: *mut Table, entry: *Entry)
requires entry.number == table.version_last + 1
{
    table.rows_apply(entry);
    table.audit_push(entry);
    table.counted();
    context.live.add(table.object, CHANGES);
    log.info(
        "permissions changed",
        .{ table = table.options.name, number = entry.number, actor = entry.actor, effect = entry.effect },
    );
};

const Table.rows_apply := fn(table: *mut Table, entry: *Entry) {
    switch &entry.effect {
        case .role_added(role): {
            table.roles[role.id.slot()] = *role;
            table.roles_used |= role.id.bit();
        };
        case .role_edited(edited): {
            table.roles[edited.after.id.slot()] = edited.after;
        };
        case .role_removed(removed): {
            table.role_forget(removed.role.id);
        };
        case .role_granted(membership): {
            table.members.get_or_put(membership.subject, .{}).roles |= membership.role.bit();
        };
        case .role_revoked(membership): {
            table.members.get_or_put(membership.subject, .{}).roles &= ~membership.role.bit();
            table.member_prune(membership.subject);
        };
        case .subject_forbidden(forbidden): {
            table.members.get_or_put(forbidden.subject, .{}).forbid = forbidden.after;
            table.member_prune(forbidden.subject);
        };
        case .overwrite_set(given): {
            table.overwrite_put(.{ resource = given.resource, target = given.target }, given.after);
        };
        case .owner_set(given): {
            table.owned_by = given.after;
        };
    }
    table.version_last = entry.number;
};

/// Makes the row the effect fills, so that applying it cannot fail.
const Table.room_make := fn(table: *mut Table, effect: *Effect) -> Result(void, Refused) {
    switch effect {
        case .role_granted(membership), .role_revoked(membership): { _ = table.member_make(membership.subject)!; };
        case .subject_forbidden(forbidden): { _ = table.member_make(forbidden.subject)!; };
        case .overwrite_set(given): { table.overwrite_make(.{ resource = given.resource, target = given.target })!; };
        case .role_added(_), .role_edited(_), .role_removed(_), .owner_set(_): {};
    }
};

/// Gives back the room `prepare` made for an entry that is not to be applied.
pub const Table.discard := fn(table: *mut Table, entry: *Entry) {
    switch &entry.effect {
        case .role_granted(membership), .role_revoked(membership): {
            table.member_prune(membership.subject);
        };
        case .subject_forbidden(forbidden): {
            table.member_prune(forbidden.subject);
        };
        case .overwrite_set(given): {
            table.overwrite_put(.{ resource = given.resource, target = given.target }, given.before);
        };
        case .role_added(_), .role_edited(_), .role_removed(_), .owner_set(_): {};
    }
};

/// An actor that rank and holdings bind.
const Bound := struct {
    subject: Subject;
    rank: u32;
};

/// `.none` for the owner and the program.
const Table.bound_of := fn(table: *Table, actor: Actor) -> Result(?Bound, Refused) {
    return switch actor {
        case .program: { .value(.none) };
        case .subject(subject) if table.is_owner(subject): { .value(.none) };
        case .subject(subject): {
            if let .some(needed) := roles_manage and needed in table.resolve(subject) {
                .value(.some(.{ subject, rank = table.rank(subject) }))
            } else {
                .error(.not_allowed)
            }
        };
    };
};

const Table.effect_of := fn(table: *Table, actor: Actor, change: Change) -> Result(Effect, Refused) {
    // Before anything is said of a role or a subject, so whoever may change nothing learns nothing.
    let bound := table.bound_of(actor)!;
    return switch change {
        case .role_add(.{ name, position, allow, forbid }): {
            let name_kept := RoleName.parse(name)!;
            // A role is numbered with the change that adds it.
            let number := table.version_last + 1;
            let slot := bits.trailing_zeros(~table.roles_used);
            let role: Role = .{
                id = RoleId.((number << SLOT_BITS) | (slot & (ROLES_MAX - 1))),
                name = name_kept,
                position,
                allow,
                forbid,
            };
            if position == 0 {
                return .error(.position_invalid);
            }
            table.role_reach(bound, &role)!;
            table.allow_reach(bound, allow)!;
            table.name_reach(name, role.id)!;
            if table.roles_used == u64.maximum {
                return .error(.full(.roles));
            }
            .value(.role_added(role))
        };
        case .role_edit(asked): { table.role_edit_effect(bound, asked) };
        case .role_remove(id): {
            let role := table.role_below(bound, id)!;
            // What it forbids and denies ends with it.
            table.lift_reach(bound, role.forbid)!;
            table.role_overwrites_reach(bound, id, fn(overwrite) overwrite.deny)!;
            let without: Role = .{ id, name = role.name, position = role.position };
            let revision: Revision = .{ role = without, is_removed = true };
            table.above_reach(bound, &revision)!;
            let mut subjects: u64 = 0;
            for (_, member) in table.members.walk() {
                if (member.roles & id.bit()) != 0 {
                    subjects += 1;
                }
            }
            let mut overwrites: u64 = 0;
            for overwritten in table.overwrites_all() {
                if overwritten.target == Target.role(id) {
                    overwrites += 1;
                }
            }
            .value(.role_removed(.{ role = *role, subjects, overwrites }))
        };
        case .role_grant(membership): {
            let role := table.role_below(bound, membership.role)!;
            table.subject_reach(bound, membership.subject)!;
            table.allow_reach(bound, role.allow)!;
            table.role_overwrites_reach(bound, role.id, fn(overwrite) overwrite.allow)!;
            .value(.role_granted(membership))
        };
        case .role_revoke(membership): {
            let role := table.role_below(bound, membership.role)!;
            table.subject_reach(bound, membership.subject)!;
            table.lift_reach(bound, role.forbid)!;
            table.role_overwrites_reach(bound, role.id, fn(overwrite) overwrite.deny)!;
            .value(.role_revoked(membership))
        };
        case .subject_forbid(.{ subject, forbid }): {
            table.subject_reach(bound, subject)!;
            let before := table.forbidden(subject);
            table.lift_reach(bound, before.without(forbid))!;
            .value(.subject_forbidden(.{ subject, before, after = forbid }))
        };
        case .overwrite_set(.{ resource, target, allow, deny }): {
            let after: Overwrite = .{ allow, deny };
            table.overwrite_check(target, after)!;
            switch target {
                case .role(id): {
                    let role := table.role_known(id)!;
                    table.role_reach(bound, role)!;
                };
                case .subject(subject): { table.subject_reach(bound, subject)!; };
            }
            // On that resource, and of what stands there as well: clearing a deny gives.
            let before := table.overwrite(resource, target);
            table.held_reach(bound, .some(resource), allow | deny | before.allow | before.deny)!;
            if let .role(id) := target {
                let role := *table.role_known(id)!;
                let revision: Revision = .{ role, place = .some(resource), overwrite = after };
                table.inside_reach(bound, resource, &revision)!;
                table.above_reach(bound, &revision)!;
            }
            .value(.overwrite_set(.{ resource, target, before, after }))
        };
        case .owner_set(subject): {
            if bound is .some(_) {
                return .error(.not_owner);
            }
            .value(.owner_set(.{ before = table.owned_by, after = subject }))
        };
    };
};

const Table.role_edit_effect := fn(table: *Table, bound: ?Bound, asked: RoleEdit) -> Result(Effect, Refused) {
    let before := table.role_known(asked.role)!;
    if before.id == EVERYONE {
        if asked.name is .some(_) or asked.position.or(0) != 0 {
            return .error(.role_is_everyone);
        }
    } else if asked.position.or(before.position) == 0 {
        return .error(.position_invalid);
    }
    table.role_reach(bound, before)!;
    let mut after := *before;
    if let .some(name) := asked.name {
        after.name = RoleName.parse(name)!;
        table.name_reach(name, before.id)!;
    }
    after.position = asked.position.or(before.position);
    after.allow = asked.allow.or(before.allow);
    after.forbid = asked.forbid.or(before.forbid);
    table.role_reach(bound, &after)!;
    table.allow_reach(bound, after.allow.without(before.allow))!;
    table.lift_reach(bound, before.forbid.without(after.forbid))!;
    if not after.forbid.without(before.forbid).is_empty() {
        table.forbid_reach(bound, before.id)!;
    }
    // A name and a position change nobody's permissions, and a position below the actor's leaves those above in place.
    if after.allow != before.allow or after.forbid != before.forbid {
        let revision: Revision = .{ role = after };
        table.above_reach(bound, &revision)!;
    }
    return .role_edited(.{ before = *before, after });
};

// What binds an actor. Each lets the owner and the program pass.

const Table.role_known := fn(table: *Table, id: RoleId) -> Result(*Role, Refused) {
    let .some(role) := table.role(id) else {
        return .error(.role_unknown(id));
    };
    return role;
};

/// The role, which is not `@everyone` and stands below the actor.
const Table.role_below := fn(table: *Table, bound: ?Bound, id: RoleId) -> Result(*Role, Refused) {
    if id == EVERYONE {
        return .error(.role_is_everyone);
    }
    let role := table.role_known(id)!;
    table.role_reach(bound, role)!;
    return role;
};

const Table.role_reach := fn(_: *Table, bound: ?Bound, role: *Role) -> Result(void, Refused) {
    if let .some(actor) := bound and role.position >= actor.rank {
        return .error(.role_not_below(role.id));
    }
};

/// Whether the role may forbid more: it is not `@everyone`, whom the future holds, and no holder but the actor itself
/// is the owner or level with the actor or above.
const Table.forbid_reach := fn(table: *Table, bound: ?Bound, id: RoleId) -> Result(void, Refused) {
    let .some(actor) := bound else {
        return .value(.{});
    };
    if id == EVERYONE {
        return .error(.not_owner);
    }
    for (holder, member) in table.members.walk() {
        if (member.roles & id.bit()) != 0 and *holder != actor.subject and table.rank(*holder) >= actor.rank {
            return .error(.forbid_held_above(*holder));
        }
    }
};

/// Whether the actor keeps on the resource what it may do there.
const Table.inside_reach := fn(
    table: *Table,
    bound: ?Bound,
    resource: Resource,
    revision: *Revision,
) -> Result(void, Refused) {
    if let .some(actor) := bound {
        let after := table.resolve_stepwise(actor.subject, .some(resource), revision, fn(_) {});
        let lost := table.resolve(actor.subject, resource).without(after);
        if not lost.is_empty() {
            return .error(.actor_shut_out(lost));
        }
    }
};

/// A subject that stands level with the actor or above it, all who hold the same being answered alike.
const Judged := struct {
    roles: u64;
    forbid: Set;
};

/// Compares every answer the revision could change for the subjects level with the actor or above. The owner may do
/// everything before and after, and what the actor takes from itself by a role is its own affair.
///
/// It walks the members once and resolves twice for each different set of roles among those above, and for each subject
/// above with an overwrite of its own: on one resource for an overwrite, on none for a changed `allow`, and on every
/// resource with an overwrite for a changed forbid, `administrator`, or a removed role.
const Table.above_reach := fn(table: *Table, bound: ?Bound, revision: *Revision) -> Result(void, Refused) {
    let .some(actor) := bound else {
        return .value(.{});
    };
    let is_everywhere := table.is_felt_by_resource(revision);
    // Both sets are scratch for this judgement alone.
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    let mut apart := set.Set(Subject).create(context.temporary);
    apart.reserve(table.overwrites.count)!;
    for overwritten in table.overwrites_all() {
        if let .subject(subject) := overwritten.target {
            _ = apart.insert(subject)!;
        }
    }
    let mut judged := set.Set(Judged).create(context.temporary);
    for (subject, member) in table.members.walk() {
        if ((member.roles | EVERYONE_BIT) & revision.role.id.bit()) == 0
            or *subject == actor.subject
            or table.is_owner(*subject)
            or table.rank(*subject) < actor.rank
            {
                continue;
            }
        if not apart.contains(*subject) {
            let alike: Judged = .{ roles = member.roles, forbid = member.forbid };
            // One hash: the set says whether the answers of this kind were judged already.
            if not (judged.insert(alike)!) {
                continue;
            }
        }
        if let .some(_) := revision.place {
            table.answer_reach(*subject, revision.place, revision)!;
            continue;
        }
        table.answer_reach(*subject, .none, revision)!;
        if is_everywhere {
            for (resource, _) in table.resources.walk() {
                table.answer_reach(*subject, .some(*resource), revision)!;
            }
        }
    }
};

/// Whether an answer on a resource can change where the one without a resource does not. A bit more or less in `allow`
/// cannot: either it changes both or a forbid holds it back on both.
const Table.is_felt_by_resource := fn(table: *Table, revision: *Revision) -> b8 {
    let before := table.roles[revision.role.id.slot()];
    let changed := before.allow ^ revision.role.allow;
    let is_administrator_changed := if let .some(everything) := administrator { everything in changed } else { false };
    if is_administrator_changed or before.forbid != revision.role.forbid {
        return true;
    }
    if revision.is_removed {
        for overwritten in table.overwrites_all() {
            if overwritten.target == Target.role(revision.role.id) {
                return true;
            }
        }
    }
    return false;
};

const Table.answer_reach := fn(
    table: *Table,
    subject: Subject,
    resource: ?Resource,
    revision: *Revision,
) -> Result(void, Refused) {
    let before := table.resolve(subject, resource);
    let after := table.resolve_stepwise(subject, resource, revision, fn(_) {});
    for permission in after ^ before {
        return .error(.above_touched(.{ subject, resource, permission, is_gained = permission in after }));
    }
};

const Table.subject_reach := fn(table: *Table, bound: ?Bound, subject: Subject) -> Result(void, Refused) {
    if let .some(actor) := bound and not table.outranks(.subject(actor.subject), subject) {
        return .error(.subject_not_below(subject));
    }
};

const Table.held_reach := fn(table: *Table, bound: ?Bound, resource: ?Resource, given: Set) -> Result(void, Refused) {
    if let .some(actor) := bound {
        let missing := given.without(table.resolve(actor.subject, resource));
        if not missing.is_empty() {
            return .error(.not_held(missing));
        }
    }
};

/// What a role allows counts on every resource, so the actor must hold it on each, but for one where `@everyone` is
/// denied it: there a role alone gives nobody anything.
const Table.allow_reach := fn(table: *Table, bound: ?Bound, given: Set) -> Result(void, Refused) {
    if bound is .none or given.is_empty() {
        return .value(.{});
    }
    let everything := with_administrator(given);
    table.held_reach(bound, .none, everything)!;
    for (resource, _) in table.resources.walk() {
        let denied := table.overwrite(*resource, .role(EVERYONE)).deny;
        table.held_reach(bound, .some(*resource), everything.without(denied))!;
    }
};

/// A forbid counts on every resource and after every overwrite, so the actor must hold what one held back on each.
const Table.lift_reach := fn(table: *Table, bound: ?Bound, lifted: Set) -> Result(void, Refused) {
    if bound is .none or lifted.is_empty() {
        return .value(.{});
    }
    let everything := with_administrator(lifted);
    table.held_reach(bound, .none, everything)!;
    for (resource, _) in table.resources.walk() {
        table.held_reach(bound, .some(*resource), everything)!;
    }
};

/// Everything, where `administrator` is in it.
const with_administrator := fn(given: Set) -> Set {
    return if let .some(everything) := administrator and everything in given { Set.all } else { given };
};

/// Holding a role is holding its overwrites, so the actor must hold what they give, each on its resource.
const Table.role_overwrites_reach := fn(
    table: *Table,
    bound: ?Bound,
    role: RoleId,
    $given: fn(overwrite: *Overwrite) -> Set,
) -> Result(void, Refused) {
    if bound is .some(_) {
        for overwritten in table.overwrites_all() {
            if overwritten.target == Target.role(role) {
                table.held_reach(bound, .some(overwritten.resource), given(&overwritten.overwrite))!;
            }
        }
    }
};

const Table.name_reach := fn(table: *Table, name: String, id: RoleId) -> Result(void, Refused) {
    if let .some(role) := table.role_named(name) and role.id != id {
        return .error(.name_taken(role.id));
    }
};

const Table.overwrite_check := fn(table: *Table, target: Target, overwrite: Overwrite) -> Result(void, Refused) {
    let both := overwrite.allow & overwrite.deny;
    if not both.is_empty() {
        return .error(.allowed_and_denied(both));
    }
    if let .some(everything) := administrator and everything in (overwrite.allow | overwrite.deny) {
        return .error(.administrator_overwritten);
    }
    if let .role(id) := target {
        _ = table.role_known(id)!;
    }
};

// The rows. An empty member or overwrite means what an absent one does, so `prepare` may leave one for `apply` to fill.

const Table.role_at := fn(table: *Table, slot: u64) -> ?*Role {
    return if ((table.roles_used >> slot) & 1) != 0 { .some(&table.roles[slot]) } else { .none };
};

const Table.member_make := fn(table: *mut Table, subject: Subject) -> Result(*mut Member, Refused) {
    // One hash: the row is made at once, and taken out again where the table is full.
    let ensured := table.members.ensure(subject, .{})!;
    if ensured.is_new and table.members.count > table.options.subjects_max {
        _ = table.members.remove(subject);
        return .error(.full(.subjects));
    }
    return .value(ensured.value);
};

const Table.member_prune := fn(table: *mut Table, subject: Subject) {
    if let .some(member) := table.members.get(subject) and member.roles == 0 and member.forbid.is_empty() {
        _ = table.members.remove(subject);
    }
};

const Table.overwrite_make := fn(table: *mut Table, key: OverwriteKey) -> Result(void, Refused) {
    let made := table.overwrites.ensure(key, .{})!;
    if not made.is_new {
        return .value(.{});
    }
    if table.overwrites.count > table.options.overwrites_max {
        _ = table.overwrites.remove(key);
        return .error(.full(.overwrites));
    }
    let .value(_) := table.resources.ensure(key.resource, .{}) else {
        _ = table.overwrites.remove(key);
        return .error(.out_of_memory);
    };
};

/// Writes a row that `overwrite_make` made, an empty one by removing it, and what `resources` says of it.
const Table.overwrite_put := fn(table: *mut Table, key: OverwriteKey, after: Overwrite) {
    let row := table.overwrites.get_or_put(key, .{});
    let had := not row.is_empty();
    let has := not after.is_empty();
    *row = after;
    let overwritten := table.resources.get_or_put(key.resource, .{});
    switch key.target {
        case .role(id): {
            overwritten.roles = if has { overwritten.roles | id.bit() } else { overwritten.roles & ~id.bit() };
        };
        case .subject(_): {
            if has and not had {
                overwritten.subjects += 1;
            } else if had and not has {
                overwritten.subjects -= 1;
            }
        };
    }
    if not has {
        _ = table.overwrites.remove(key);
        // `overwritten` is of the other map, so it stands: no second look for what it says.
        if overwritten.roles == 0 and overwritten.subjects == 0 {
            _ = table.resources.remove(key.resource);
        }
    }
};

/// Clears the place of a role everywhere, so the next one there inherits nothing.
const Table.role_forget := fn(table: *mut Table, id: RoleId) {
    for (_, member) in (&mut table.members).walk() {
        member.roles &= ~id.bit();
    }
    table.members.retain(fn(entry) entry.1.roles != 0 or not entry.1.forbid.is_empty());
    table.overwrites.retain(fn[id](entry) entry.0.target != Target.role(id));
    for (_, overwritten) in (&mut table.resources).walk() {
        overwritten.roles &= ~id.bit();
    }
    table.resources.retain(fn(entry) entry.1.roles != 0 or entry.1.subjects != 0);
    table.roles_used &= ~id.bit();
    table.roles[id.slot()] = .{};
};

const Table.audit_push := fn(table: *mut Table, entry: *Entry) {
    if table.options.audited_max == 0 {
        table.audited_dropped += 1;
        return;
    }
    if table.audited.count == table.options.audited_max {
        _ = table.audited.pop();
        table.audited_dropped += 1;
    }
    // `create` made the room, so it cannot fail.
    _ = table.audited.push(*entry);
};

const Table.counted := fn(table: *Table) {
    context.live.set(table.object, ROLES, bits.count_ones(table.roles_used));
    context.live.set(table.object, SUBJECTS, table.members.count);
    context.live.set(table.object, OVERWRITES, table.overwrites.count);
    context.live.set(table.object, AUDITED, table.audited.count);
};

const everyone_name := fn() -> RoleName {
    let .value(name) := RoleName.parse("@everyone") else {
        meta.trap(.unreachable, "@everyone is a name");
    };
    return name;
};

/// Whether the rows agree with each other, for a simulation to ask after each step.
pub const Table.verify := fn(table: *Table) -> Result(void, union { broken: list.Broken; }) {
    table.members.verify()!;
    table.overwrites.verify()!;
    table.resources.verify()!;
    table.audited.verify()!;
    if (table.roles_used & EVERYONE_BIT) == 0 or table.roles[0].id != EVERYONE or table.roles[0].position != 0 {
        return .error(.broken(.{ rule = "a table has lost @everyone", position = 0 }));
    }
    for role in table.roles_all() {
        let slot := role.id.slot();
        if not meta.same(role, &table.roles[slot]) {
            return .error(.broken(.{ rule = "a role stands in another's place", position = slot }));
        }
        if role.id != EVERYONE and role.position == 0 {
            return .error(.broken(.{ rule = "a role shares the position of @everyone", position = slot }));
        }
        if u64.(role.id) >> SLOT_BITS > table.version_last {
            return .error(.broken(.{ rule = "a role is numbered after the last change", position = slot }));
        }
    }
    let mut position: u64 = 0;
    for (_, member) in table.members.walk() {
        if (member.roles & ~table.roles_used) != 0 or (member.roles & EVERYONE_BIT) != 0 {
            return .error(.broken(.{ rule = "a subject holds a role there is not", position }));
        }
        if member.roles == 0 and member.forbid.is_empty() {
            return .error(.broken(.{ rule = "a subject takes room for nothing", position }));
        }
        position += 1;
    }
    position = 0;
    for (key, overwrite) in table.overwrites.walk() {
        let overwritten := table.resources.get(key.resource).or(.{});
        let is_indexed := switch key.target {
            case .role(id): { table.role(id) is .some(_) and (overwritten.roles & id.bit()) != 0 };
            case .subject(_): { overwritten.subjects > 0 };
        };
        if not is_indexed or overwrite.is_empty() {
            return .error(.broken(.{ rule = "an overwrite is not found by its resource", position }));
        }
        position += 1;
    }
    let mut indexed: u64 = 0;
    for (_, overwritten) in table.resources.walk() {
        indexed += bits.count_ones(overwritten.roles) + overwritten.subjects;
    }
    if indexed != table.overwrites.count {
        return .error(.broken(.{ rule = "a resource counts overwrites there are not", position = indexed }));
    }
};

// Stored and shared.

/// What keeps a table between runs. `std/permission/store` is one over `std/orm`.
pub const Store := struct {};

/// Fills an empty table through `Table.load`, all rows as they stood at one moment.
pub const Store.load: fn(store: *mut Self, table: *mut Table) -> Result(void, error.Error);

/// Keeps what the entry did and the entry itself, both or neither. It fails where an entry of that number is kept
/// already, so of two processes that changed one stored table the second is told, instead of undoing the first.
pub const Store.write: fn(store: *mut Self, entry: *Entry) -> Result(void, error.Error);

/// The number of the last entry kept, 0 before the first, or `.none` for a store no other process writes. A `Shared`
/// asks at most once per `TableOptions.unseen_max`, and before each change.
pub const Store.version: fn(store: *mut Self) -> Result(?u64, error.Error);

/// The store of a table that ends with its process, as a session's in a game.
pub const Unstored := struct {};

pub const Unstored.load := fn(_: *mut Unstored, _: *mut Table) -> Result(void, error.Error) {};

pub const Unstored.write := fn(_: *mut Unstored, _: *Entry) -> Result(void, error.Error) {};

pub const Unstored.version := fn(_: *mut Unstored) -> Result(?u64, error.Error) {
    return .value(.none);
};

/// A table that threads share, and processes where its store is a database. Asking takes its lock for the length of one
/// answer. A change is judged on a second table with the same rows, stored, and only then made in the one that is
/// asked, so a long judgement holds up no answer. It costs the memory of the rows twice.
///
/// From the return of `change` on, every answer in this process counts it. In another process an answer counts every
/// change that was stored more than `TableOptions.unseen_max` before the question. Where the store cannot say whether
/// it changed for that long, nobody may do anything until it can. Once per that time an answer waits for the store, and
/// only where another process changed it for the change being judged here as well.
///
/// The locks are taken in the order `twin`, `store`, `table`.
@synchronizes
pub const Shared := struct(S: type) {
    /// Read it through `ask`, which knows how old it is, and change it through `change`.
    table: thread.Mutex(Table);
    store: thread.Mutex(S);
    /// The rows once more, for changes to be judged on. Held for a whole change, so changes come one after another.
    twin: thread.Mutex(Table);
} requires S: Store;

pub const Shared.create := fn(
    options: TableOptions,
    store: $S,
    site: meta.Location = meta.caller(),
) -> Result(Shared(S), error.Error)
requires S: Store
{
    let mut filled := Table.create(options, site)!;
    defer(.error) filled.destroy();
    let mut judged := Table.empty(options, site)!;
    let mut opened := store;
    let started := context.clock.elapsed();
    @trace("permission.load") {
        opened.load(&mut judged)!;
    }
    filled.rows_copy(&judged)!;
    filled.confirmed = started;
    log.info(
        "permissions loaded",
        .{ table = options.name, version = filled.version_last, subjects = filled.members.count },
    );
    let table := thread.Mutex.create(Table, filled, .{ name = "permissions" })!;
    defer(.error) table.destroy();
    let twin := thread.Mutex.create(Table, judged, .{ name = "permission changes" })!;
    defer(.error) twin.destroy();
    let kept := thread.Mutex.create(S, opened, .{ name = "permission store" })!;
    return Shared(S).{ table, store = kept, twin };
};

#resource.Release
pub const Shared.destroy := fn(shared: Shared($S)) {
    shared.table.locked(fn(table) { table.destroy(); });
    shared.table.destroy();
    shared.store.destroy();
    shared.twin.destroy();
};

/// Asks the table anything, several things as of one moment. The pointer must not outlive the call. An error is the
/// store's, and nothing was asked.
pub const Shared.ask := fn(shared: *Shared($S), $question: fn(table: *Table)) -> Result(void, error.Error) {
    let mut is_asked := false;
    // Read before the lock, so no thread waits for the lock of another to read the clock.
    let now := context.clock.elapsed();
    shared.table.locked(
        fn[mut is_asked, now](table) {
            if table.is_confirmed(now) {
                question(table);
                is_asked = true;
            }
        },
    );
    if not is_asked {
        shared.confirm()!;
        shared.table.locked(fn(table) { question(table); });
    }
};

/// Nothing where the store cannot be asked, which is logged.
pub const Shared.resolve := fn(shared: *Shared($S), subject: Subject, resource: ?Resource = .none) -> Set {
    let mut may: Set = .{};
    let asked := shared.ask(fn[subject, resource, mut may](table) { may = table.resolve(subject, resource); });
    return if asked is .value(_) { may } else { .{} };
};

/// False where the store cannot be asked, which is logged.
pub const Shared.has := fn(
    shared: *Shared($S),
    subject: Subject,
    permission: Permission,
    resource: ?Resource = .none,
) -> b8 {
    let mut has := false;
    let asked := shared.ask(
        fn[subject, permission, resource, mut has](table) { has = table.has(subject, permission, resource); },
    );
    return asked is .value(_) and has;
};

pub const Shared.explain := fn(
    shared: *Shared($S),
    subject: Subject,
    resource: ?Resource,
    memory: *mut arena.Arena,
) -> Result(Explanation, error.Error) {
    let mut explained: Result(Explanation, arena.OutOfMemory) = .error(.out_of_memory);
    shared.ask(
        fn[subject, resource, memory, mut explained](table) {
            explained = table.explain(subject, resource, memory);
        },
    )!;
    return explained!;
};

/// `Table.change`, stored before anyone sees it, and judged by the table as the store has it now. Where the store fails
/// the table stays as it was; whether the store kept the entry is then its secret, which the next question finds out.
pub const Shared.change := fn(
    shared: *Shared($S),
    actor: Actor,
    change: Change,
) -> Result(Entry, union { refused: Refused; not_stored: error.Error; }) {
    let mut changed: Result(Entry, union { refused: Refused; not_stored: error.Error; }) = .error(
        .refused(.not_allowed),
    );
    shared.twin.locked(
        fn[shared, actor, change, mut changed](twin) {
            // Else a role another process revoked a moment ago could still change something here.
            if let .error(failure) := shared.twin_confirm(twin) {
                changed = .error(.not_stored(failure));
                return;
            }
            // Neither the store nor the table is held meanwhile.
            let entry := switch twin.prepare(actor, change) {
                case .value(entry): { entry };
                case .error(refused): {
                    // The twin is listed nowhere.
                    shared.table.locked(fn[refused](table) { table.refusal_count(refused); });
                    changed = .error(.refused(refused));
                    return;
                };
            };
            changed = shared.entry_store(twin, &entry);
        },
    );
    return changed;
};

/// Stores what the twin prepared, then makes it in both tables.
const Shared.entry_store := fn(
    shared: *Shared($S),
    twin: *mut Table,
    entry: *Entry,
) -> Result(Entry, union { refused: Refused; not_stored: error.Error; }) {
    let mut made: Result(void, Refused) = .value(.{});
    shared.table.locked(fn[entry, mut made](table) { made = table.room_make(&entry.effect); });
    if let .error(refused) := made {
        twin.discard(entry);
        return .error(.refused(refused));
    }
    let mut written: Result(void, error.Error) = .value(.{});
    // The table follows before the lock is given back, so whoever asks the store for its version finds both alike.
    shared.store.locked(
        fn[shared, twin, entry, mut written](store) {
            written = @trace("permission.store") { store.write(entry) };
            let is_written := written is .value(_);
            if is_written {
                twin.rows_apply(entry);
            } else {
                twin.discard(entry);
            }
            shared.table.locked(
                fn[entry, is_written](table) {
                    if is_written {
                        table.apply(entry);
                    } else {
                        table.discard(entry);
                        table.confirmed = .none;
                    }
                },
            );
        },
    );
    if let .error(failure) := written {
        log.error("a change of permissions was not stored", .{ number = entry.number, actor = entry.actor, failure });
        return .error(.not_stored(failure));
    }
    return .value(*entry);
};

/// Asks the store now whether another process changed it, instead of within `TableOptions.unseen_max`.
pub const Shared.reload := fn(shared: *Shared($S)) -> Result(void, error.Error) {
    let mut reloaded: Result(void, error.Error) = .value(.{});
    shared.twin.locked(fn[shared, mut reloaded](twin) { reloaded = shared.twin_confirm(twin); });
    return reloaded;
};

const Table.is_confirmed := fn(table: *Table, now: time.Duration) -> b8 {
    let .some(confirmed) := table.confirmed else {
        return false;
    };
    return now - confirmed < table.options.unseen_max;
};

/// Of the threads that find the table too old at once, the first asks the store and the others wait for its answer. A
/// change being judged is waited for only where the store has moved on.
const Shared.confirm := fn(shared: *Shared($S)) -> Result(void, error.Error) {
    let mut is_confirmed: Result(b8, error.Error) = .value(true);
    shared.store.locked(
        fn[shared, mut is_confirmed](store) {
            let mut is_fresh := false;
            let now := context.clock.elapsed();
            shared.table.locked(fn[mut is_fresh, now](table) { is_fresh = table.is_confirmed(now); });
            if not is_fresh {
                is_confirmed = shared.version_confirm(store);
            }
        },
    );
    if not is_confirmed! {
        shared.reload()!;
    }
};

/// Under the lock of the store: whether it is at the table's version, which is then confirmed.
const Shared.version_confirm := fn(shared: *Shared($S), store: *mut S) -> Result(b8, error.Error) {
    // Before the store is asked, so that a slow answer counts as old as it is.
    let started := context.clock.elapsed();
    let kept := @trace("permission.confirm") { store.version() };
    let mut is_confirmed := false;
    shared.table.locked(
        fn[started, kept, mut is_confirmed](table) {
            is_confirmed = switch kept {
                case .value(.none): { true };
                case .value(.some(version)): { version == table.version_last };
                case .error(_): { false };
            };
            table.confirmed = if is_confirmed { .some(started) } else { .none };
            if let .error(failure) := &kept {
                table.unread(failure);
            }
        },
    );
    if let .error(failure) := kept {
        return .error(failure);
    }
    return .value(is_confirmed);
};

/// Under the lock of the twin: reads the rows anew where the store is not at the table's version. Where that fails both
/// tables are emptied, for one of which half is missing could lack a forbid.
const Shared.twin_confirm := fn(shared: *Shared($S), twin: *mut Table) -> Result(void, error.Error) {
    let mut confirmed: Result(void, error.Error) = .value(.{});
    shared.store.locked(
        fn[shared, twin, mut confirmed](store) {
            confirmed = switch shared.version_confirm(store) {
                case .value(true): { .value(.{}) };
                case .value(false): { shared.rows_read(twin, store) };
                case .error(failure): { .error(failure) };
            };
        },
    );
    return confirmed;
};

const Shared.rows_read := fn(shared: *Shared($S), twin: *mut Table, store: *mut S) -> Result(void, error.Error) {
    let started := context.clock.elapsed();
    twin.rows_clear();
    let mut read: Result(void, error.Error) = @trace("permission.load") { store.load(twin) };
    shared.table.locked(
        fn[twin, started, mut read](table) {
            let before := table.version_last;
            if read is .value(_) {
                read = switch table.rows_copy(twin) {
                    case .value(_): { .value(.{}) };
                    case .error(failure): { .error(failure) };
                };
            }
            if let .error(failure) := &read {
                table.rows_clear();
                table.unread(failure);
            } else {
                table.confirmed = started;
                log.info(
                    "permissions were changed by another process",
                    .{ table = table.options.name, from = before, to = table.version_last },
                );
            }
        },
    );
    if read is .error(_) {
        twin.rows_clear();
    }
    return read;
};

const Table.unread := fn(table: *Table, failure: *error.Error) {
    context.live.failed(table.object, f"{*failure}");
    log.error("permissions could not be read from their store", .{ table = table.options.name, failure = *failure });
};
