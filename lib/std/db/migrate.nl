//! Performs a migration. What it consists of is `std/orm`'s, which compares the models with the tables.
scope migrate;

const connections := scope "std/db/connection";
const failure := scope "std/db/failure";
const log := scope "std/log";
const meta := scope "std/meta";
const queries := scope "std/sql";
const sqlite := scope "sqlite";

const sql := queries.sql;

/// How many rows without a parent are logged one by one.
const ORPHANS_LOGGED: u64 = 8;

pub const Step := struct {
    /// What a person reads in the log: `add column todos.due`.
    name: String;
    query: queries.Query;
};

pub const Plan := struct {
    steps: Slice(*Step) = .{};
    /// Why it must not run by itself, a column that would be dropped for one. Any reason stops the whole plan.
    blocked: Slice(*String) = .{};
};

pub const StepFailure := struct {
    /// The step's name, empty where the transaction or the plan failed.
    step: String;
    reason: failure.Error;
};

/// A row that refers to one that is not there. The texts stand in `context.temporary`.
pub const Orphaned := struct {
    table: String;
    /// `.none` for a `without rowid` table.
    rowid: ?s64;
    /// The table it refers to.
    parent: String;
    /// How many such rows there are, this one and all others.
    count: u64;
};

pub const MigrationError := union {
    /// The first reason. Each one is logged.
    blocked: String;
    /// The steps ran and left rows without a parent. Nothing of the plan is left, as after `failed`. Rows that had none
    /// before the migration count too.
    orphaned: Orphaned;
    failed: StepFailure;
};

/// Runs the steps `plan` gives, all of them or none, and tells how many there were. `plan` is called inside the
/// transaction, so of two programs that start at once the second one plans from what the first one made.
///
/// Foreign keys are off meanwhile and checked at the end, which is how SQLite says to rebuild a table: with them on,
/// dropping the old one deletes every row that refers to it with `on delete cascade`. SQLite turns them off only outside
/// a transaction, so inside one a migration fails before it begins.
pub const run := fn(
    connection: connections.Connection,
    $plan: fn() -> Result(Plan, failure.Error),
    site: meta.Location = meta.caller(),
) -> Result(u64, MigrationError) {
    let state := connection.state;
    if state.is_in_transaction() {
        return .error(
            from_failure(failure.create(sqlite.SQLITE_MISUSE, "a migration cannot run inside a transaction")),
        );
    }
    if let .error(reason) := state.foreign_keys_set(false) {
        // Whichever half of it failed, they must be on for what follows.
        foreign_keys_restore(state);
        return .error(from_failure(reason));
    }
    defer foreign_keys_restore(state);

    state.begin(site).map_error(from_failure)!;
    let ran := steps_run(connection, plan(), site);
    if let .error(problem) := ran {
        state.undo("the migration did not run through");
        return .error(problem);
    }
    if let .error(reason) := state.commit() {
        state.undo(reason.reason());
        return .error(from_failure(reason));
    }
    return ran;
};

const from_failure := fn(reason: failure.Error) -> MigrationError {
    return .failed(.{ step = "", reason });
};

const foreign_keys_restore := fn(state: *mut connections.State) {
    let .error(refused) := state.foreign_keys_set(true) else {
        return;
    };
    // A stop that hit a statement still open beside the migration refuses this too.
    state.cursors_end(&refused);
    if let .error(problem) := state.foreign_keys_set(true) {
        state.give_up("foreign keys could not be turned on again after a migration", &problem);
    }
};

const steps_run := fn(
    connection: connections.Connection,
    planned: Result(Plan, failure.Error),
    site: meta.Location,
) -> Result(u64, MigrationError) {
    let path := connection.state.database.path;
    let plan := planned.map_error(from_failure)!;
    for reason in plan.blocked {
        log.error("a migration is blocked", .{ path, reason = *reason });
    }
    if plan.blocked.count > 0 {
        return .error(.blocked(plan.blocked[0]));
    }
    for step in plan.steps {
        log.info("migrating", .{ path, step = step.name });
        if let .error(reason) := connection.execute(step.query, site) {
            return .error(.failed(.{ step = step.name, reason }));
        }
    }
    if plan.steps.count > 0 {
        let orphaned := orphans_find(connection, site).map_error(from_failure)!;
        if let .some(found) := orphaned {
            log.error("a migration leaves rows without their parent", .{ path, rows = found.count });
            return .error(.orphaned(found));
        }
    }
    return plan.steps.count;
};

/// The first row that refers to a parent that is not there, and how many do. It fails where a column referred to is no
/// longer unique.
const orphans_find := fn(connection: connections.Connection, site: meta.Location) -> Result(?Orphaned, failure.Error) {
    let mut statement := connection.statement(sql"pragma foreign_key_check", site)!;
    defer statement.close();
    let mut first: ?Orphaned = .none;
    let mut count: u64 = 0;
    while let .some(row) := statement.next()! limit none {
        count += 1;
        if count > ORPHANS_LOGGED {
            continue;
        }
        let orphan: Orphaned = .{
            table = name_read(row, 0)!,
            rowid = if let .integer(rowid) := row.value(1) { .some(rowid) } else { .none },
            parent = name_read(row, 2)!,
            count = 1,
        };
        let rowid := if let .some(number) := orphan.rowid { f"{number}" } else { "none" };
        log.error("a row's parent is missing", .{ table = orphan.table, rowid, parent = orphan.parent });
        if count == 1 {
            first = .some(orphan);
        }
    }
    let .some(orphan) := first else {
        return .value(.none);
    };
    let mut counted := orphan;
    counted.count = count;
    return .value(.some(counted));
};

const name_read := fn(row: connections.Row, index: u64) -> Result(String, failure.Error) {
    let name := if let .text(words) := row.value(index) { words } else { "" };
    return name.copy(context.temporary)!;
};
