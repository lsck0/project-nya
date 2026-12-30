//! Ends the websockets and the resumable streams of a session with it. `std/http/auth/routes` has it do so for every
//! upgrade a session or its access token asks for, so a program does nothing.
//!
//! One thread looks at the sessions behind what is open. It hears of each commit of this process that touches a session
//! or an account, whichever way one ended, and looks at once at each session that holds a websocket. What another
//! process on the same database ended, and what expired, it finds when it looks at all of them, every `CHECK_EVERY`. A
//! session is not used by a socket that stays open: without requests it expires as ever, and its sockets with it.
//!
//! A new password or second factor keeps the caller's session and gives it another token. What the session opened until
//! then ends too, `REPLACED_AFTER` later, since a copy of the old cookie may have opened it. The owner's page connects
//! again with the new cookie. A token refresh and a proof end nothing.
//!
//! The thread holds a connection until the server closes, so the server closes before the database.
//!
//! While the database cannot be asked nothing is ended for `UNCONFIRMED_MAX`, and then everything is.
scope session_sockets;

const arena := scope "std/arena";
const atomic := scope "std/atomic";
const callers := scope "std/accounts/caller";
const db := scope "std/db";
const error := scope "std/error";
const guard := scope "std/http/guard";
const http := scope "std/http";
const list := scope "std/list";
const live := scope "std/live";
const log := scope "std/log";
const meta := scope "std/meta";
const people := scope "std/accounts/base";
const session := scope "std/accounts/session";
const slice := scope "std/slice";
const thread := scope "std/thread";
const time := scope "std/time";

/// How long a websocket may outlive a session that another process ended, or that expired. Up to `WAIT` and the look
/// itself come on top.
pub const CHECK_EVERY: time.Duration = time.seconds(5);

/// The longest a websocket stays open while nobody can say whether its session holds.
pub const UNCONFIRMED_MAX: time.Duration = time.seconds(60);

/// How long after its token was replaced a session's websockets end. A page that lost its own at once would come back
/// before the answer with the new cookie reached it, and the old token shown again ends the session.
pub const REPLACED_AFTER: time.Duration = time.seconds(5);

/// Sessions that wait for that. Those of one more end at once.
const REPLACED_MAX: u64 = 64;

/// Address space for what the thread allocates, the most of it its connection.
const MEMORY_BYTES: u64 = 4194304;

/// How long the thread waits before it looks whether it has to stop.
const WAIT: time.Duration = time.milliseconds(250);

/// Changes, and of those sessions that are over, that one round takes up by themselves. More are found by looking at
/// all sessions, so that no flood of them keeps the thread from that or fills the hub's memory of who left.
const CHANGES_PER_ROUND: u64 = 1024;
const OVER_PER_ROUND: u64 = 256;

const HELD: u64 = 0;
const OVER: u64 = 1;
const WATCH: live.Kind = .{
    name = "websocket session watch",
    numbers = .{ .{ name = "sessions with websockets" }, .{ name = "sessions over" } },
};

const Replaced := struct {
    session: s64;
    /// By `context.clock.elapsed()`.
    due: time.Duration;
};

const Watch := struct {
    /// What this value itself stands in, and all that the thread allocates. The arena of the worker that starts the
    /// thread is shared with others.
    memory: arena.Arena;
    hub: http.Hub;
    shared: *people.Shared;
    database: db.Database;
    changes: db.Subscription;
    /// Room for every session the hub can hold.
    sessions: Slice(*mut s64);
    replaced: thread.Mutex(list.Fixed(Replaced, REPLACED_MAX));
    is_stopping: atomic.Atomic(b8) = .{};
    runner: ?thread.Thread = .none;
    object: live.Object;
};

/// Starts the thread where `exchange` asks for a websocket and none runs yet. Called before its session is looked at:
/// what ended before is seen there, and what ends after is seen here.
pub const watch := fn(exchange: *mut http.Exchange, accounts: *people.Accounts) -> Result(void, error.Error) {
    if not exchange.request.headers.lists("Upgrade", "websocket") {
        return;
    }
    let .some(hub) := guard.sockets_hub(exchange) else {
        return;
    };
    hub.sessions_watch(fn[hub, accounts]() { begin(hub, accounts) })!;
};

/// Has what the caller's session opened so far end, once its token was replaced.
pub const token_replaced := fn(exchange: *http.Exchange) {
    let (.some(hub), .some(id)) := (guard.sockets_hub(exchange), exchange.session) else {
        return;
    };
    // Without a watch no session has opened anything.
    hub.sessions_watched(
        fn[hub, id](state) {
            let .some(running) := meta.cast(Watch, state) else {
                unreachable("`begin` made it");
            };
            let due := context.clock.elapsed() + REPLACED_AFTER;
            let mut is_noted := false;
            running.replaced.locked(
                fn[id, due, mut is_noted](waiting) {
                    is_noted = waiting.push(.{ session = id, due }) is .value(_);
                },
            );
            if not is_noted {
                hub.session_disconnect(id, .token_replaced);
            }
        },
    );
};

const begin := fn(hub: http.Hub, accounts: *people.Accounts) -> Result(http.SessionWatch, error.Error) {
    let capacity_bytes := MEMORY_BYTES + hub.sessions_max() * 8;
    let mut memory := arena.Arena.create(.{ name = "websocket session watch", capacity_bytes })!;
    let made := switch memory.push_uninitialized(Watch, 1) {
        case .value(room): { room.start };
        case .error(failure): {
            memory.destroy();
            return .error(failure);
        };
    };
    // Moved into its own memory, from where alone it is used and destroyed.
    made.memory = memory;
    defer(.error) made.memory_destroy();
    with context.allocator = &mut made.memory {
        made.start(hub, accounts)!;
    }
    return http.SessionWatch.{ state = meta.any(made), stop };
};

/// Fills the value in and starts its thread, with `context.allocator` its own memory. Nothing is pushed there from
/// outside once the thread runs.
const Watch.start := fn(made: *mut Watch, hub: http.Hub, accounts: *people.Accounts) -> Result(void, error.Error) {
    let database := accounts.connection.database();
    made.hub = hub;
    made.shared = accounts.shared;
    made.database = database;
    made.changes = database.subscribe()!;
    made.sessions = made.memory.push_slice(s64, hub.sessions_max())!;
    made.is_stopping = .{};
    made.runner = .none;
    made.replaced = thread.Mutex.create(
        list.Fixed(Replaced, REPLACED_MAX),
        .{},
        .{ name = "sessions with a replaced token" },
    )!;
    defer(.error) made.replaced.destroy();
    made.object = context.live.open(&WATCH, "websocket sessions");
    defer(.error) _ = context.live.close(made.object);
    let runner := thread.start(
        .{ name = "websocket sessions", context = context.for_thread(.{ allocator = .some(&mut made.memory) }) },
        fn[made]() {
            made.run();
        },
    )!;
    made.runner = .some(runner);
};

/// The value stands in that memory, so it is taken out first.
const Watch.memory_destroy := fn(ended: *mut Watch) {
    let mut memory := ended.memory;
    memory.destroy();
};

const stop := fn(state: meta.Any) {
    let .some(held) := meta.cast(Watch, state) else {
        unreachable("`begin` made it");
    };
    let stopped := meta.cast(*mut Watch, held);
    stopped.is_stopping.store(true, .release);
    if let .some(runner) := stopped.runner {
        runner.join();
    }
    _ = context.live.close(stopped.object);
    stopped.replaced.destroy();
    stopped.memory_destroy();
};

const Watch.run := fn(running: *mut Watch) {
    let mut confirmed := context.clock.elapsed();
    while not running.is_stopping.load(.acquire) limit none {
        // Each try has a connection of its own, whose closing gives no memory back.
        let kept := running.memory.scope_begin();
        defer running.memory.scope_end(kept);
        let mark := context.temporary.scope_begin();
        defer context.temporary.scope_end(mark);
        let .error(failure) := running.rounds(&mut confirmed) else {
            return;
        };
        context.live.failed(running.object, failure.name);
        log.warn("the sessions behind open websockets cannot be looked at", .{ reason = failure });
        if context.clock.elapsed() - confirmed > UNCONFIRMED_MAX {
            for held in running.hub.sessions_held(running.sessions) {
                running.hub.session_disconnect(*held, .unconfirmed);
            }
        }
        let again := context.clock.elapsed() + CHECK_EVERY;
        while context.clock.elapsed() < again and not running.is_stopping.load(.acquire) limit none {
            context.clock.sleep(WAIT);
            running.replaced_run();
        }
    }
};

/// Until it has to stop. `confirmed` is when all sessions were last looked at.
const Watch.rounds := fn(running: *mut Watch, confirmed: *mut time.Duration) -> Result(void, error.Error) {
    let connection := running.database.connect()!;
    defer connection.close();
    let mut accounts := people.Accounts.open(running.shared, connection)!;
    defer accounts.close();
    // At once, for what changed while there was no connection.
    let mut is_due := true;
    while not running.is_stopping.load(.acquire) limit none {
        let mark := context.temporary.scope_begin();
        defer context.temporary.scope_end(mark);
        running.replaced_run();
        let now := context.clock.elapsed();
        if is_due or now - *confirmed >= CHECK_EVERY {
            let held := running.hub.sessions_held(running.sessions);
            context.live.set(running.object, HELD, held.count);
            running.sessions_check(&accounts, held)!;
            *confirmed = now;
            is_due = false;
        }
        let mut next := running.changes.wait(WAIT);
        // Those that wait before all are looked at, since a sweep deletes thousands of rows.
        let mut taken: u64 = 0;
        let mut over: u64 = 0;
        // The sessions that hold a websocket, taken when the first change needs them, as many as this has.
        let mut held_count: ?u64 = .none;
        while let .some(notice) := next limit none {
            switch notice {
                case .missed(_): { is_due = true; };
                case .stopped: { return .value; };
                case .change(change): {
                    let is_session := change.table() == "account_sessions";
                    if is_session and change.operation == .update and over < OVER_PER_ROUND {
                        // Only a session with a websocket has anything to end.
                        if running.is_held(&mut held_count, change.rowid)
                            and running.session_check(&accounts, change.rowid)! {
                                over += 1;
                            }
                    } else if change.operation != .insert and (is_session or change.table() == "accounts") {
                        is_due = true;
                    }
                };
            }
            taken += 1;
            if taken == CHANGES_PER_ROUND {
                break;
            }
            next = running.changes.next();
        }
    }
};

/// Has the hub end what sessions opened whose token was replaced long enough ago.
const Watch.replaced_run := fn(running: *mut Watch) {
    let now := context.clock.elapsed();
    let hub := running.hub;
    running.replaced.locked(
        fn[hub, now](waiting) {
            for one in waiting.view() {
                if one.due <= now {
                    hub.session_disconnect(one.session, .token_replaced);
                }
            }
            waiting.retain(fn[now](one) one.due > now);
        },
    );
};

/// Whether the hub holds a websocket of the session. The sessions it holds are taken once, when this is first asked in a
/// round, and kept in `sessions` in order: one that opens a websocket meanwhile is looked at by the opener, and by the
/// look at all sessions every `CHECK_EVERY`.
const Watch.is_held := fn(running: *mut Watch, held_count: *mut ?u64, id: s64) -> b8 {
    if *held_count is .none {
        let held := running.hub.sessions_held(running.sessions);
        slice.sort_unstable(running.sessions[0 .. held.count]);
        *held_count = .some(held.count);
    }
    let .some(count) := *held_count else {
        return false;
    };
    return slice.search(running.sessions[0 .. count], id) is .value(_);
};

/// Has the hub end what the session opened, where it is over, and says whether it is.
const Watch.session_check := fn(running: *mut Watch, accounts: *people.Accounts, id: s64) -> Result(b8, error.Error) {
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    let .some(why) := session.over(accounts, callers.SessionId.(id), context.temporary)! else {
        return false;
    };
    running.session_end(id, why);
    return true;
};

/// As `session_check` for each of `held`, which name each session once: two statements for every 500 of them.
const Watch.sessions_check := fn(
    running: *mut Watch,
    accounts: *people.Accounts,
    held: Slice(*s64),
) -> Result(void, error.Error) {
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    let ids := context.temporary.push_uninitialized(callers.SessionId, held.count)!;
    let reasons := context.temporary.push_uninitialized(?session.Reason, held.count)!;
    for index in 0 .. held.count {
        ids[index] = callers.SessionId.(held[index]);
    }
    session.over_many(accounts, ids, reasons, context.temporary)!;
    for index in 0 .. held.count {
        if let .some(why) := reasons[index] {
            running.session_end(held[index], why);
        }
    }
};

/// Has the hub end what the session opened, which is over for `why`.
const Watch.session_end := fn(running: *mut Watch, id: s64, why: session.Reason) {
    context.live.add(running.object, OVER);
    running.hub.session_disconnect(
        id,
        switch why {
            case .ended: { .session_ended };
            case .expired: { .session_expired };
            case .account_disabled: { .account_disabled };
            case .unknown: { .session_gone };
            case .malformed, .reused: { unreachable("a row is no token") };
        },
    );
};
