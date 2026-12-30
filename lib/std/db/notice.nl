//! What was committed: every row a connection of this program inserted, updated or deleted, told once its transaction is
//! on the disk, so a cache is dropped or a page told anew without asking the database again and again.
//!
//! ```nya
//! let mut changes := database.subscribe()!;
//! while let .some(notice) := changes.wait(time.seconds(30)) limit none {
//!     switch notice {
//!         case .change(change): { page_refresh(change.table(), change.rowid); };
//!         case .missed(_): { pages_refresh_all(); };
//!         case .stopped: { break; };
//!     }
//! }
//! ```
scope notice;

const arena := scope "std/arena";
const atomic := scope "std/atomic";
const math := scope "std/math";
const meta := scope "std/meta";
const text := scope "std/text";
const thread := scope "std/thread";
const time := scope "std/time";

/// How many changes wait for the slowest subscriber before it misses the oldest.
pub const CHANGES_KEPT: u64 = 1024;

pub const TABLE_BYTES_MAX: u64 = 64;

/// The changes, and what every thread a program can have would wait on.
const MEMORY_BYTES_MAX: u64 = 8388608;

pub const Operation := enum u8 {
    insert;
    update;
    delete;
};

/// One row. SQLite tells of no row of a `without rowid` table, and of none that a `delete` without a `where` removed.
pub const Change := struct {
    operation: Operation = .insert;
    rowid: s64 = 0;
    table_bytes: u8[TABLE_BYTES_MAX] = .{};
    table_count: u64 = 0;
};

pub const Change.create := fn(operation: Operation, table: String, rowid: s64) -> Change {
    let mut change: Change = .{ operation, rowid };
    let kept := text.truncate(table, TABLE_BYTES_MAX).bytes();
    for index in 0 .. kept.count {
        change.table_bytes[index] = kept[index];
    }
    change.table_count = kept.count;
    return change;
};

pub const Change.table := fn(change: *Change) -> String {
    return .{ start = &change.table_bytes[0], count = change.table_count };
};

/// One thread in `Subscription.wait`, used again by the next.
@synchronizes
const Waiter := struct {
    told: thread.Semaphore;
    /// Posted, and taken from the list of those that wait.
    is_told: b8 = false;
    next: ?*mut Waiter = .none;
};

pub const Notice := union {
    change: Change;
    /// This many were gone before they were read. What they touched is unknown.
    missed: u64;
    /// Only `Subscription.wait` gives it, once `Subscription.stop` was called.
    stopped;
};

/// A database's committed changes, a ring that overwrites its oldest. Nothing is kept until the first subscriber.
@synchronizes
pub const Notices := struct {
    guard: thread.Lock;
    memory: ?arena.Arena = .none;
    changes: Slice(*mut Change) = .{};
    /// How many there have ever been, the missed among them.
    written: u64 = 0;
    /// Where the ring begins to hold what it says: nothing before the last loss is read again.
    readable_from: u64 = 0;
    is_wanted: atomic.Atomic(b8) = .{};
    /// The subscribers that wait, and what others waited on before.
    waiting: ?*mut Waiter = .none;
    free: ?*mut Waiter = .none;
};

pub const Notices.create := fn() -> Notices {
    return .{ guard = thread.Lock.create("database notices") };
};

/// Whether anybody ever subscribed, so a connection collects nothing before.
pub const Notices.are_wanted := fn(notices: *Notices) -> b8 {
    return notices.is_wanted.load(.acquire);
};

/// Tells one transaction's changes, `lost` more of which were not kept. With any lost, every subscriber misses them all,
/// since a part of a transaction would pass for the whole.
pub const Notices.publish := fn(notices: *mut Notices, changes: Slice(*Change), lost: u64) {
    if changes.count + lost == 0 or not notices.are_wanted() {
        return;
    }
    notices.guard.acquire();
    if lost > 0 {
        notices.written += changes.count + lost;
        notices.readable_from = notices.written;
    } else {
        for change in changes {
            notices.changes[notices.written % CHANGES_KEPT] = *change;
            notices.written += 1;
        }
    }
    while let .some(waiter) := notices.waiting limit none {
        notices.waiting = waiter.next;
        waiter.is_told = true;
        waiter.told.post();
    }
    notices.guard.release();
};

/// No thread may wait for a change any more, and no subscription be used afterwards.
pub const Notices.close := fn(notices: *mut Notices) {
    meta.check(notices.waiting is .none, .assert, "a database closes while a thread waits for its changes");
    while let .some(waiter) := notices.free limit none {
        notices.free = waiter.next;
        waiter.told.destroy();
    }
    notices.guard.destroy();
    if let .some(memory) := &mut notices.memory {
        memory.destroy();
    }
};

/// A place in the ring, for one thread. Another may only call `stop`, so it stays where both reach it, never copied,
/// until neither uses it any more.
@synchronizes
pub const Subscription := struct {
    notices: *mut Notices;
    read: u64;
    /// This and `waiter` are guarded by the guard of the notices.
    is_stopped: b8 = false;
    /// What its thread waits on now.
    waiter: ?*mut Waiter = .none;
};

pub const subscribe := fn(notices: *mut Notices) -> Result(Subscription, arena.OutOfMemory) {
    notices.guard.acquire();
    defer notices.guard.release();
    if notices.memory is .none {
        let mut memory := arena.Arena.create(.{ name = "database notices", capacity_bytes = MEMORY_BYTES_MAX })!;
        defer(.error) memory.destroy();
        notices.changes = memory.push_slice(Change, CHANGES_KEPT)!;
        notices.memory = .some(memory);
        notices.is_wanted.store(true, .release);
    }
    return .{ notices, read = notices.written };
};

/// The next one, `.none` when all are read.
pub const Subscription.next := fn(subscription: *mut Subscription) -> ?Notice {
    let guard := &subscription.notices.guard;
    guard.acquire();
    defer guard.release();
    return subscription.take();
};

/// The caller holds the guard.
const Subscription.take := fn(subscription: *mut Subscription) -> ?Notice {
    let notices := subscription.notices;
    let oldest := math.max(notices.readable_from, notices.written - math.min(notices.written, CHANGES_KEPT));
    if subscription.read < oldest {
        let missed := oldest - subscription.read;
        subscription.read = oldest;
        return .some(.missed(missed));
    }
    if subscription.read == notices.written {
        return .none;
    }
    let change := notices.changes[subscription.read % CHANGES_KEPT];
    subscription.read += 1;
    return .some(.change(change));
};

/// Ends the wait of the subscription's thread, and every later one before it begins, with `.stopped`. From any thread,
/// and as often as wanted.
pub const Subscription.stop := fn(subscription: *mut Subscription) {
    let notices := subscription.notices;
    notices.guard.acquire();
    defer notices.guard.release();
    subscription.is_stopped = true;
    if let .some(waiter) := subscription.waiter and not waiter.is_told {
        notices.waiting_remove(waiter);
        waiter.is_told = true;
        waiter.told.post();
    }
};

/// The next one, waiting for it; `.none` once `timeout` has passed. After `stop` it is `.stopped`, whatever is unread,
/// which `next` still gives.
pub const Subscription.wait := fn(subscription: *mut Subscription, timeout: time.Duration) -> ?Notice {
    let started := context.clock.elapsed();
    let notices := subscription.notices;
    @trace("db.notice.wait") {
        notices.guard.acquire();
        defer notices.guard.release();
        loop limit none {
            if subscription.is_stopped {
                return .some(.stopped);
            }
            if let .some(notice) := subscription.take() {
                return notice;
            }
            let left := timeout - (context.clock.elapsed() - started);
            if left <= time.Duration.{} {
                return .none;
            }
            subscription.commit_wait(left);
        }
    }
};

/// Waits for the next commit that is told, for `stop`, or until `timeout` has passed. The caller holds the guard, which
/// is free meanwhile.
const Subscription.commit_wait := fn(subscription: *mut Subscription, timeout: time.Duration) {
    let notices := subscription.notices;
    let waiter := notices.waiter_take();
    waiter.is_told = false;
    waiter.next = notices.waiting;
    notices.waiting = .some(waiter);
    subscription.waiter = .some(waiter);
    notices.guard.release();
    let was_posted := waiter.told.wait_for(timeout);
    notices.guard.acquire();
    if waiter.is_told and not was_posted {
        // Told between the end of the wait and here, and the next wait on it must not end for that.
        waiter.told.wait();
    }
    if not waiter.is_told {
        notices.waiting_remove(waiter);
    }
    subscription.waiter = .none;
    waiter.next = notices.free;
    notices.free = .some(waiter);
};

const Notices.waiter_take := fn(notices: *mut Notices) -> *mut Waiter {
    if let .some(free) := notices.free {
        notices.free = free.next;
        return free;
    }
    if let .some(memory) := &mut notices.memory {
        with context.allocator = memory {
            if let .value(told) := thread.Semaphore.create(.{ name = "database changes" })
                and let .value(room) := memory.push_uninitialized(Waiter, 1) {
                    *room.start = .{ told };
                    return room.start;
                }
        }
    }
    meta.trap(.out_of_memory, "no memory for a thread that waits for a database's changes");
};

const Notices.waiting_remove := fn(notices: *mut Notices, waiter: *mut Waiter) {
    let mut link := &mut notices.waiting;
    while let .some(found) := *link limit none {
        if meta.same(found, waiter) {
            *link = waiter.next;
            return;
        }
        link = &mut found.next;
    }
};
