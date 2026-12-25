//! Deletes rows that have grown old. A row nobody needs is one nobody can leak.
scope retention;

const connections := scope "std/db/connection";
const failure := scope "std/db/failure";
const log := scope "std/log";
const queries := scope "std/sql";
const sqlite := scope "sqlite";
const time := scope "std/time";

/// How many deletes one `prune` runs. The next one goes on where it stopped.
pub const CHUNKS_MAX: u64 = 1000;

pub const Retention := struct {
    table: queries.Name;
    /// A column that holds a `time.Instant`, and that an index starts with: `prune` refuses a table it would read from
    /// its start for each chunk.
    age: queries.Name;
    /// Longer than zero.
    keep: time.Duration;
    /// Rows one delete takes, and so how long it keeps other writers waiting.
    chunk_rows: u64 = 500;
    /// Only rows this holds for: `queries.condition"is_read = 1"`, or what a `queries.Builder` was given.
    condition: ?*queries.Query = .none;
};

pub const Pruned := struct {
    rows: u64;
    /// False when `CHUNKS_MAX` deletes were not enough.
    is_complete: b8;
};

/// Whether SQLite would read the retention's table from its start for each chunk, which is what a delete finds the
/// oldest rows by when no index holds their age: a table of millions of rows is then read as many times as there are
/// chunks, each while it holds the one writer.
const is_table_scanned := fn(
    connection: connections.Connection,
    retention: Retention,
    query: queries.Query,
) -> Result(b8, failure.Error) {
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    let steps := connection.plan(context.temporary, query)!;
    let scan := f"SCAN {retention.table.view()}";
    for step in steps {
        // A scan that names an index walks that index from one end, as `age < ?` does, and is not what is looked for.
        if step.detail == scan {
            return .value(true);
        }
    }
    return .value(false);
};

/// Deletes them a chunk at a time, so that other writers get their turn between two deletes.
pub const prune := fn(connection: connections.Connection, retention: Retention) -> Result(Pruned, failure.Error) {
    if retention.keep.nanoseconds() <= 0 or retention.chunk_rows == 0 {
        // It would delete every row, or none for ever.
        return .error(
            failure.create(sqlite.SQLITE_MISUSE, "a retention keeps rows for some time and deletes some at once"),
        );
    }
    let mut builder := queries.Builder.create(context.temporary);
    builder.write("delete from ")!;
    builder.write_name(retention.table)!;
    builder.write(" where rowid in (select rowid from ")!;
    builder.write_name(retention.table)!;
    builder.write(" where ")!;
    builder.write_name(retention.age)!;
    builder.write(" < ")!;
    builder.bind(context.clock.now() - retention.keep)!;
    if let .some(condition) := retention.condition {
        builder.write(" and (")!;
        builder.append(condition)!;
        builder.write(")")!;
    }
    builder.write(" limit ")!;
    builder.bind(retention.chunk_rows)!;
    builder.write(")")!;
    let query := builder.finish();
    if is_table_scanned(connection, retention, query)! {
        log.warn(
            "a retention would read its whole table for each chunk: index the age column",
            .{ table = retention.table.view(), age = retention.age.view() },
        );
        return .error(
            failure.create(sqlite.SQLITE_MISUSE, "a retention needs an index on the column that holds the age"),
        );
    }

    let mut pruned: Pruned = .{ rows = 0, is_complete = false };
    for _ in 0 .. CHUNKS_MAX {
        let rows := connection.execute(query)!.rows;
        pruned.rows += rows;
        if rows < retention.chunk_rows {
            pruned.is_complete = true;
            break;
        }
    }
    log.count("db.pruned_rows", pruned.rows);
    if pruned.rows > 0 {
        log.info(
            "old rows deleted",
            .{ table = retention.table.view(), rows = pruned.rows, is_complete = pruned.is_complete },
        );
    }
    return pruned;
};
