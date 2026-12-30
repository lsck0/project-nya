//! Keeps the tables of a `std/permission` in a database, over `std/orm`, with every change ever made to them.
//!
//! ```nya
//! const kept := scope "std/permission/store"(.{ rules = guild });
//! // The program's own schema makes and migrates the tables, `kept.RoleRow` to `kept.EntryRow` among its models.
//!
//! let shared := guild.Shared.create(.{ name = "guild" }, kept.Kept.of(database, "guild"))!;
//! defer shared.destroy();
//! ```
//!
//! One database keeps any number of tables, each under its name. A change and its entry are one transaction, so a crash
//! leaves both or neither, and an entry's number is part of its key, so of two processes changing one table at once the
//! second fails, and asks again with the first one's change in its table. An answer counts what another process changed
//! after at most `TableOptions.unseen_max`, a second unless the program says otherwise. Permissions are kept by their names: one the enum no longer has makes `load` fail, never
//! pass over a rule.
scope store(
    /// The program's `std/permission`. Its subjects and resources read back what they print.
    rules: scope,
) requires rules.SubjectType: Parseable and rules.ResourceType: Parseable;

const arena := scope "std/arena";
const convert := scope "std/convert";
const db := scope "std/db";
const error := scope "std/error";
const log := scope "std/log";
const meta := scope "std/meta";
const orm := scope "std/orm";
const time := scope "std/time";

const Subject := rules.SubjectType;
const Resource := rules.ResourceType;

/// Rows read at once.
const PAGE: u64 = 1024;

/// What one page of rows may hold, which is address space until it is written.
const PAGE_BYTES_MAX: u64 = 1 << 26;

// In each model `table_name` is the table the row belongs to and stands in the key too.

#orm.Model.{ table = "permission_roles" }
pub const RoleRow := struct {
    #orm.Key
    key: String;
    #orm.Index
    table_name: String;
    role: s64;
    name: String;
    position: u16;
    allow: String;
    forbid: String;
};

/// A role a subject holds.
#orm.Model.{ table = "permission_memberships" }
pub const MembershipRow := struct {
    #orm.Key
    key: String;
    #orm.Index
    table_name: String;
    subject: String;
    #orm.Index
    role: s64;
};

/// What a subject is forbidden, whatever its roles allow.
#orm.Model.{ table = "permission_forbidden" }
pub const ForbiddenRow := struct {
    #orm.Key
    key: String;
    #orm.Index
    table_name: String;
    subject: String;
    forbid: String;
};

/// Either `role` or `subject` says whom it is about.
#orm.Model.{ table = "permission_overwrites" }
pub const OverwriteRow := struct {
    #orm.Key
    key: String;
    #orm.Index
    table_name: String;
    resource: String;
    #orm.Index
    role: ?s64;
    subject: ?String;
    allow: String;
    deny: String;
};

#orm.Model.{ table = "permission_owners" }
pub const OwnerRow := struct {
    #orm.Key
    key: String;
    table_name: String;
    subject: String;
};

/// The audit: who, what and when. Rows are added and never changed.
#orm.Model.{ table = "permission_audit" }
pub const EntryRow := struct {
    #orm.Key
    key: String;
    #orm.Index.{ group = "order" }
    table_name: String;
    #orm.Index.{ group = "order" }
    number: s64;
    at: time.Instant;
    /// `.none` for the program itself.
    actor: ?String;
    /// `role_granted`, a variant of `Effect`.
    change: String;
    #orm.Index
    subject: ?String = .none;
    role: ?s64 = .none;
    resource: ?String = .none;
    /// What stood there and what stands there now, to be read by a person.
    before: String = "";
    after: String = "";
};

/// The store of one table.
pub const Kept := struct {
    database: db.Database;
    /// The table's name among those the database keeps.
    name: String;
};

pub const Kept.of := fn(database: db.Database, name: String) -> Kept {
    return .{ database, name };
};

pub const Kept.load := fn(kept: *mut Kept, table: *mut rules.Table) -> Result(void, error.Error) {
    // A connection belongs to one thread, and changes come from any, so each load and write has its own.
    let connection := kept.database.connect(context.temporary)!;
    defer connection.close();
    let name := kept.name;
    connection
        .transaction(
            fn[connection, name, table]() -> Result(void, error.Error) {
                rows_load(RoleRow, connection, name, table)!;
                rows_load(MembershipRow, connection, name, table)!;
                rows_load(ForbiddenRow, connection, name, table)!;
                rows_load(OverwriteRow, connection, name, table)!;
                let owners := orm.Table.bind(OwnerRow, connection);
                if let .some(owner) := owners.find(context.temporary, prefix(name))! {
                    row_load(table, .owner(subject_read(owner.subject)!), name)!;
                }
                row_load(table, .version(version_read(connection, name)!), name)!;
                table.load_done();
            },
        )!;
};

pub const Kept.write := fn(kept: *mut Kept, entry: *rules.Entry) -> Result(void, error.Error) {
    // The connection and the texts of the rows are scratch once the change is stored; the connection is closed before
    // they go. A failure keeps them, for its message may stand in them.
    let mark := context.temporary.scope_begin();
    defer(.success) context.temporary.scope_end(mark);
    let connection := kept.database.connect(context.temporary)!;
    defer connection.close();
    let name := kept.name;
    connection
        .transaction(
            fn[connection, name, entry]() -> Result(void, error.Error) {
                // First, since it is what a second process's change meets.
                let mut audited := entry_row(name, entry);
                let entries := orm.Table.bind(EntryRow, connection);
                entries.insert(&mut audited)!;
                effect_write(connection, name, &entry.effect)!;
            },
        )!;
};

pub const Kept.version := fn(kept: *mut Kept) -> Result(?u64, error.Error) {
    let mark := context.temporary.scope_begin();
    defer(.success) context.temporary.scope_end(mark);
    let connection := kept.database.connect(context.temporary)!;
    defer connection.close();
    return .value(.some(version_read(connection, kept.name)!));
};

/// The number of the newest entry, one step in the index, or 0.
const version_read := fn(connection: db.Connection, name: String) -> Result(u64, error.Error) {
    let newest := orm.where(EntryRow, .table_name, .equal, name).order_by(.number, .descending);
    let entries := orm.Table.bind(EntryRow, connection);
    return if let .some(entry) := entries.first(context.temporary, newest)! {
        number_read(entry.number, entry.key)
    } else {
        .value(0)
    };
};

// Writing.

const effect_write := fn(connection: db.Connection, name: String, effect: *rules.Effect) -> Result(void, error.Error) {
    let roles := orm.Table.bind(RoleRow, connection);
    let memberships := orm.Table.bind(MembershipRow, connection);
    let overwrites := orm.Table.bind(OverwriteRow, connection);
    switch effect {
        case .role_added(role): {
            let mut row := role_row(name, role);
            roles.insert(&mut row)!;
        };
        case .role_edited(edited): {
            // `seed` writes over the row of that key. `@everyone` has none until it is first edited.
            let row := role_row(name, &edited.after);
            roles.seed(slice_of(&row))!;
        };
        case .role_removed(removed): {
            let role := number_write(removed.role.id);
            roles.delete(role_key(name, removed.role.id))!;
            _ = memberships.delete_where(
                orm.where(MembershipRow, .table_name, .equal, name).where(.role, .equal, role),
            )!;
            _ = overwrites.delete_where(orm.where(OverwriteRow, .table_name, .equal, name).where(.role, .equal, role))!;
        };
        case .role_granted(membership): {
            // A role may be granted twice.
            let row := membership_row(name, membership);
            memberships.seed(slice_of(&row))!;
        };
        case .role_revoked(membership): {
            // And revoked from one who does not hold it.
            let key := membership_row(name, membership).key;
            _ = memberships.delete_where(orm.where(MembershipRow, .key, .equal, key))!;
        };
        case .subject_forbidden(forbidden): {
            let table := orm.Table.bind(ForbiddenRow, connection);
            let subject := f"{forbidden.subject}";
            let row: ForbiddenRow = .{
                key = f"{prefix(name)}{subject}",
                table_name = name,
                subject,
                forbid = f"{forbidden.after}",
            };
            if forbidden.after.is_empty() {
                _ = table.delete_where(orm.where(ForbiddenRow, .key, .equal, row.key))!;
            } else {
                table.seed(slice_of(&row))!;
            }
        };
        case .overwrite_set(set): {
            let resource := f"{set.resource}";
            let mut row: OverwriteRow = .{
                key = "",
                table_name = name,
                resource,
                role = .none,
                subject = .none,
                allow = f"{set.after.allow}",
                deny = f"{set.after.deny}",
            };
            switch &set.target {
                case .role(id): {
                    row.role = .some(number_write(*id));
                    row.key = f"{prefix(name)}{prefix(resource)}role:{id}";
                };
                case .subject(subject): {
                    row.subject = .some(f"{subject}");
                    row.key = f"{prefix(name)}{prefix(resource)}subject:{subject}";
                };
            }
            if set.after.is_empty() {
                _ = overwrites.delete_where(orm.where(OverwriteRow, .key, .equal, row.key))!;
            } else {
                overwrites.seed(slice_of(&row))!;
            }
        };
        case .owner_set(set): {
            let owners := orm.Table.bind(OwnerRow, connection);
            if let .some(owner) := &set.after {
                let row: OwnerRow = .{ key = prefix(name), table_name = name, subject = f"{owner}" };
                owners.seed(slice_of(&row))!;
            } else {
                _ = owners.delete_where(orm.where(OwnerRow, .key, .equal, prefix(name)))!;
            }
        };
    }
};

/// The length first, so that no two pairs of names make one key.
const prefix := fn(part: String) -> String {
    return f"{part.count}:{part}:";
};

/// The first string after every key that begins with `prefix(part)`: its last byte, `:`, is followed by `;`.
const prefix_end := fn(part: String) -> String {
    return f"{part.count}:{part};";
};

const role_key := fn(name: String, id: rules.RoleId) -> String {
    return f"{prefix(name)}{id}";
};

const role_row := fn(name: String, role: *rules.Role) -> RoleRow {
    return .{
        key = role_key(name, role.id),
        table_name = name,
        role = number_write(role.id),
        name = f"{role.name}",
        position = role.position,
        allow = f"{role.allow}",
        forbid = f"{role.forbid}",
    };
};

const membership_row := fn(name: String, membership: *rules.Membership) -> MembershipRow {
    let subject := f"{membership.subject}";
    return .{
        key = f"{prefix(name)}{membership.role}:{subject}",
        table_name = name,
        subject,
        role = number_write(membership.role),
    };
};

const entry_row := fn(name: String, entry: *rules.Entry) -> EntryRow {
    let mut row: EntryRow = .{
        key = f"{prefix(name)}{entry.number}",
        table_name = name,
        number = convert.exact(s64, entry.number),
        at = entry.at,
        actor = switch &entry.actor {
            case .program: { .none };
            case .subject(subject): { .some(f"{subject}") };
        },
        change = f"{meta.variant(entry.effect)}"[1..],
    };
    if let .some(role) := entry.role() {
        row.role = .some(number_write(role));
    }
    switch &entry.effect {
        case .role_added(role): { row.after = role_words(role); };
        case .role_edited(edited): {
            row.before = role_words(&edited.before);
            row.after = role_words(&edited.after);
        };
        case .role_removed(removed): {
            row.before = f"{role_words(&removed.role)}; {removed.subjects} subjects, {removed.overwrites} overwrites";
        };
        case .role_granted(membership), .role_revoked(membership): { row.subject = .some(f"{membership.subject}"); };
        case .subject_forbidden(forbidden): {
            row.subject = .some(f"{forbidden.subject}");
            row.before = f"forbids [{forbidden.before}]";
            row.after = f"forbids [{forbidden.after}]";
        };
        case .overwrite_set(set): {
            row.resource = .some(f"{set.resource}");
            if let .subject(subject) := &set.target {
                row.subject = .some(f"{subject}");
            }
            row.before = f"allows [{set.before.allow}], denies [{set.before.deny}]";
            row.after = f"allows [{set.after.allow}], denies [{set.after.deny}]";
        };
        case .owner_set(set): {
            if let .some(before) := &set.before {
                row.before = f"{before}";
            }
            if let .some(after) := &set.after {
                row.subject = .some(f"{after}");
                row.after = f"{after}";
            }
        };
    }
    return row;
};

const role_words := fn(role: *rules.Role) -> String {
    return f"{role.name} at {role.position} allows [{role.allow}], forbids [{role.forbid}]";
};

const number_write := fn(id: rules.RoleId) -> s64 {
    return convert.exact(s64, u64.(id));
};

const slice_of := fn(row: *$T) -> Slice(*T) {
    return .{ start = row, count = 1 };
};

// Reading.

/// Page after page in the order of the keys, since the model answers no more than `orm.ROWS_MAX` rows at once. Every key
/// of a table begins with its `prefix`, so the keys of one table are those from there up to `prefix_end`: a page is a
/// range of the primary key's index, which other tables kept in the same file do not stand in.
///
/// The text of a page, its rows and what they hold, is read into an arena of its own that the next page resets, so a
/// load costs the room of one page and not that of the whole table. It is not `context.temporary`, in which the
/// connection keeps its own state. The key to go on from is copied out of the page first.
const rows_load := fn(
    M: type,
    connection: db.Connection,
    name: String,
    table: *mut rules.Table,
) -> Result(void, error.Error) {
    let source := orm.Table.bind(M, connection);
    let end := prefix_end(name);
    let mut page_memory := arena.Arena.create(.{ name = "permission page", capacity_bytes = PAGE_BYTES_MAX })!;
    defer page_memory.destroy();
    let mut last := prefix(name);
    loop limit none {
        page_memory.reset();
        let filter := orm.where(M, .key, .greater, last).where(.key, .less, end).order_by(.key).take(PAGE);
        let rows := source.select(&mut page_memory, filter)!;
        for row in rows {
            row_load(table, row.read()!, row.key)!;
        }
        if rows.count < PAGE {
            break;
        }
        last = rows[rows.count - 1].key.copy(context.temporary)!;
    }
};

const row_load := fn(table: *mut rules.Table, row: rules.Row, key: String) -> Result(void, error.Error) {
    if let .error(refused) := table.load(row) {
        log.error("a stored permission row is refused", .{ key, refused });
        return .error(error.create(.permission_row_refused, f"the row `{key}` is refused: {refused}"));
    }
};

const RoleRow.read := fn(row: *RoleRow) -> Result(rules.Row, error.Error) {
    let .value(name) := rules.RoleName.parse(row.name) else {
        return .error(unreadable(row.key, "the role's name"));
    };
    return .role(
        .{
            id = role_read(row.role, row.key)!,
            name,
            position = row.position,
            allow = set_read(row.allow, row.key)!,
            forbid = set_read(row.forbid, row.key)!,
        },
    );
};

const MembershipRow.read := fn(row: *MembershipRow) -> Result(rules.Row, error.Error) {
    return .membership(.{ subject = subject_read(row.subject)!, role = role_read(row.role, row.key)! });
};

const ForbiddenRow.read := fn(row: *ForbiddenRow) -> Result(rules.Row, error.Error) {
    return .forbidden(.{ subject = subject_read(row.subject)!, forbid = set_read(row.forbid, row.key)! });
};

const OverwriteRow.read := fn(row: *OverwriteRow) -> Result(rules.Row, error.Error) {
    let .value(resource) := Resource.parse(row.resource) else {
        return .error(unreadable(row.key, "the resource"));
    };
    let target: rules.Target = switch (row.role, row.subject) {
        case (.some(role), .none): { .role(role_read(role, row.key)!) };
        case (.none, .some(subject)): { .subject(subject_read(subject)!) };
        case (.some(_), .some(_)), (.none, .none): { return .error(unreadable(row.key, "whom it is about")); };
    };
    let overwrite: rules.Overwrite = .{ allow = set_read(row.allow, row.key)!, deny = set_read(row.deny, row.key)! };
    return .overwrite(.{ resource, target, overwrite });
};

const set_read := fn(words: String, key: String) -> Result(rules.Set, error.Error) {
    return switch rules.Set.parse(words) {
        case .value(permissions): { .value(permissions) };
        case .error(.unknown(word)): {
            .error(unreadable(key, f"the permission {word}, which the program no longer has"))
        };
        case .error(.malformed): { .error(unreadable(key, "its set")) };
    };
};

const subject_read := fn(words: String) -> Result(Subject, error.Error) {
    let .value(subject) := Subject.parse(words) else {
        return .error(unreadable(words, "the subject"));
    };
    return subject;
};

const role_read := fn(number: s64, key: String) -> Result(rules.RoleId, error.Error) {
    return rules.RoleId.(number_read(number, key)!);
};

const number_read := fn(number: s64, key: String) -> Result(u64, error.Error) {
    let .some(read) := convert.checked(u64, number) else {
        return .error(unreadable(key, "the number"));
    };
    return read;
};

const unreadable := fn(key: String, what: String) -> error.Error {
    log.error("a stored permission row is unreadable", .{ key, what });
    return error.create(.permission_row_unreadable, f"of the row `{key}`, {what} cannot be read");
};
