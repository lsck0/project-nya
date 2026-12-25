//! The statements a database ran, the last ones kept to read: what, from where, how long, and why it was slow.
scope record;

const io := scope "std/io";
const atomic := scope "std/atomic";
const error := scope "std/error";
const math := scope "std/math";
const meta := scope "std/meta";
const storage := scope "std/memory";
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
    storage.copy(kept.text_bytes[kept.text_count .. kept.text_count + bytes.count], bytes);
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

/// Statements go to the ring of their thread's shard, so threads on other shards never meet and the lock one holds is
/// that of a copy of one record.
const SHARDS: u64 = 4;

const Shard := struct {
    guard: thread.SpinLock = .{};
    records: Record[RECORDS_KEPT] = .{};
    /// How many there have ever been in this shard.
    count: u64 = 0;
};

@synchronizes
pub const Log := struct {
    /// The longest a statement may work before it is slow, in nanoseconds. Read by every statement and every progress
    /// step, so no lock stands before it.
    slow: atomic.Atomic(s64) = .{};
    shards: Shard[SHARDS] = .{};
};

/// Makes the log where it stands, which it is too big to be returned. Records are read only below a shard's count, so
/// none needs to be cleared.
pub const Log.start := fn(kept: *mut Log, slow: time.Duration) {
    for index in 0 .. SHARDS {
        kept.shards[index].guard = .{};
        kept.shards[index].count = 0;
    }
    kept.slow_set(slow);
};

pub const Log.slow_set := fn(kept: *mut Log, slow: time.Duration) {
    kept.slow.store(slow.nanoseconds(), .release);
};

pub const Log.slow_limit := fn(kept: *Log) -> time.Duration {
    return time.nanoseconds(kept.slow.load(.relaxed));
};

pub const Log.push := fn(kept: *mut Log, latest: *Record) {
    let shard := &mut kept.shards[u64.(context.thread.index) % SHARDS];
    shard.guard.acquire();
    defer shard.guard.release();
    shard.records[shard.count % RECORDS_KEPT] = *latest;
    shard.count += 1;
};

/// Copies the newest into `out`, the newest first by when they began, and gives the part it filled.
pub const Log.read := fn(kept: *mut Log, out: Slice(*mut Record)) -> Slice(*Record) {
    for index in 0 .. SHARDS {
        kept.shards[index].guard.acquire();
    }
    defer kept.shards_release();
    let mut taken := u64[SHARDS].{};
    let count := math.min(out.count, RECORDS_KEPT);
    for filled in 0 .. count {
        let .some(newest) := kept.shard_newest(&taken) else {
            return out[..filled];
        };
        let shard := &kept.shards[newest];
        out[filled] = shard.records[(shard.count - 1 - taken[newest]) % RECORDS_KEPT];
        taken[newest] += 1;
    }
    return out[..count];
};

const Log.shards_release := fn(kept: *mut Log) {
    for index in 0 .. SHARDS {
        kept.shards[index].guard.release();
    }
};

/// The shard whose next record that `taken` leaves is the one that began last, `.none` where none has one left.
const Log.shard_newest := fn(kept: *Log, taken: *u64[SHARDS]) -> ?u64 {
    let mut newest: ?u64 = .none;
    let mut newest_started := time.Duration.{};
    for index in 0 .. SHARDS {
        let shard := &kept.shards[index];
        if (*taken)[index] >= math.min(shard.count, RECORDS_KEPT) {
            continue;
        }
        let started := shard.records[(shard.count - 1 - (*taken)[index]) % RECORDS_KEPT].started;
        if newest is .none or started > newest_started {
            newest = .some(index);
            newest_started = started;
        }
    }
    return newest;
};
