//! The statements a database ran, the last ones kept to read: what, from where, how long, and why it was slow.
scope record;

const io := scope "std/io";
const error := scope "std/error";
const math := scope "std/math";
const meta := scope "std/meta";
const text := scope "std/text";
const thread := scope "std/thread";
const time := scope "std/time";

/// How many statements a database keeps, every connection's together.
pub const RECORDS_KEPT: u64 = 64;

/// The bytes kept of a statement's text.
pub const TEXT_BYTES_MAX: u64 = 192;

/// Of a longer one, its beginning and its end are kept: a select says first what it gives and last what it looks for.
const TEXT_HEAD_BYTES: u64 = 64;
const TEXT_CUT: String = " ... ";

pub const Record := struct {
    text_bytes: u8[TEXT_BYTES_MAX] = .{};
    text_count: u64 = 0;
    /// The place that ran it.
    site: meta.Location = meta.zero(meta.Location);
    /// The index of its thread.
    thread: u32 = 0;
    /// `context.clock.elapsed()` when it began.
    started: time.Duration = .{};
    /// Until it was closed. What its caller did between two rows is in it.
    duration: time.Duration = .{};
    /// Of `duration`, the time inside SQLite, and of that, how long it waited for another connection's lock and how long
    /// for the disk to have written.
    worked: time.Duration = .{};
    waited: time.Duration = .{};
    flushed: time.Duration = .{};
    /// Rows it gave, or changed where it gives none.
    rows: u64 = 0;
    /// Rows it looked at without an index, and sorts it did for want of one.
    scanned: u64 = 0;
    sorts: u64 = 0;
    is_slow: b8 = false;
    /// SQLite's code, 0 where nothing failed.
    code: s32 = 0;
};

/// The statement, `?` where a value was bound, its middle left out where it is longer than `TEXT_BYTES_MAX`. `begin
/// immediate`, `commit` and `rollback` are those of a transaction.
pub const Record.source := fn(kept: *Record) -> String {
    return .{ start = &kept.text_bytes[0], count = kept.text_count };
};

pub const Record.source_set := fn(kept: *mut Record, source: String) {
    kept.text_count = 0;
    if source.count <= TEXT_BYTES_MAX {
        kept.text_add(source);
        return;
    }
    let mut start := source.count - (TEXT_BYTES_MAX - TEXT_HEAD_BYTES - TEXT_CUT.count);
    while not source.is_boundary(start) limit iterations text.CHARACTER_BYTES_MAX {
        start += 1;
    }
    kept.text_add(text.truncate(source, TEXT_HEAD_BYTES));
    kept.text_add(TEXT_CUT);
    kept.text_add(source[start..]);
};

const Record.text_add := fn(kept: *mut Record, part: String) {
    let bytes := part.bytes();
    for index in 0 .. bytes.count {
        kept.text_bytes[kept.text_count + index] = bytes[index];
    }
    kept.text_count += bytes.count;
};

pub const Record.format := fn(kept: *Record, out: *mut io.Writer, _: text.Options) -> Result(void, error.Error) {
    out.write(f"{kept.worked}, {kept.rows} rows")!;
    if kept.duration > kept.worked {
        out.write(f", open for {kept.duration}")!;
    }
    if kept.scanned > 0 {
        out.write(f", {kept.scanned} scanned")!;
    }
    if kept.sorts > 0 {
        out.write(f", {kept.sorts} sorts")!;
    }
    if kept.waited.nanoseconds() > 0 {
        out.write(f", waited {kept.waited}")!;
    }
    if kept.flushed.nanoseconds() > 0 {
        out.write(f", flushed for {kept.flushed}")!;
    }
    if kept.code != 0 {
        out.write(f", failed with {kept.code}")!;
    }
    out.write(if kept.is_slow { ", slow: " } else { ": " })!;
    out.write(f"{kept.source()} from {kept.site.file}:{kept.site.line}:{kept.site.column} on thread {kept.thread}")!;
};

@synchronizes
pub const Log := struct {
    guard: thread.Lock;
    slow: time.Duration;
    records: Record[RECORDS_KEPT] = .{};
    /// How many there have ever been.
    count: u64 = 0;
};

pub const Log.create := fn(slow: time.Duration) -> Log {
    return .{ guard = thread.Lock.create("database statements"), slow };
};

pub const Log.destroy := fn(kept: *mut Log) {
    kept.guard.destroy();
};

pub const Log.slow_set := fn(kept: *mut Log, slow: time.Duration) {
    kept.guard.acquire();
    defer kept.guard.release();
    kept.slow = slow;
};

pub const Log.slow_limit := fn(kept: *mut Log) -> time.Duration {
    kept.guard.acquire();
    defer kept.guard.release();
    return kept.slow;
};

pub const Log.push := fn(kept: *mut Log, latest: *Record) {
    kept.guard.acquire();
    defer kept.guard.release();
    kept.records[kept.count % RECORDS_KEPT] = *latest;
    kept.count += 1;
};

/// Copies the newest into `out`, the newest first, and gives the part it filled.
pub const Log.read := fn(kept: *mut Log, out: Slice(*mut Record)) -> Slice(*Record) {
    kept.guard.acquire();
    defer kept.guard.release();
    let count := math.min(math.min(kept.count, RECORDS_KEPT), out.count);
    for index in 0 .. count {
        out[index] = kept.records[(kept.count - 1 - index) % RECORDS_KEPT];
    }
    return out[..count];
};
