//! What `std/http` has to know after a restart, in the program's own database: the answers of `#http.Once`, committed
//! with what the handler wrote, and the deliveries of `#http.Webhook`.
//!
//! ```nya
//! const table := scope "std/http/table"; // on its own, so a program without a database links none
//!
//! // `connection_here` gives the calling thread's own connection, the one its handlers write through.
//! table.create(connection_here()!)!;
//! let store := http.OnceStore.create(.{ durable = .some(table.once(connection_here)) })!;
//! ```
//!
//! A request with a key runs inside one `BEGIN IMMEDIATE`, so at each crash either both the write and its answer are there or
//! neither is, and one keyed request writes at a time. A handler that writes through another connection waits for itself
//! and answers 503 after the `busy_timeout`.
scope table;

const convert := scope "std/convert";
const db := scope "std/db";
const error := scope "std/error";
const http := scope "std/http";
const idempotency := scope "std/http/idempotency";
const meta := scope "std/meta";
const queries := scope "std/sql";
const time := scope "std/time";
const webhook := scope "std/http/webhook";

const sql := queries.sql;

/// How long an answer stands. Rows older than this go with the next answer that is written.
const KEEP_DEFAULT: time.Duration = time.hours(24);

const Connect := fn() -> Result(db.Connection, error.Error);

pub const create := fn(connection: db.Connection) -> Result(void, error.Error) {
    _ = connection.execute(
        sql"
            create table if not exists http_once (
                key text primary key,
                content text not null,
                status integer not null,
                media_type integer,
                location text not null,
                body blob not null,
                is_whole integer not null,
                answered integer not null
            ) strict
        ",
    )!;
    _ = connection.execute(sql"create index if not exists http_once_answered on http_once (answered)")!;
    _ = connection.execute(
        sql"
            create table if not exists http_delivery (
                key text primary key,
                expires integer not null
            ) strict, without rowid
        ",
    )!;
    _ = connection.execute(sql"create index if not exists http_delivery_expires on http_delivery (expires)")!;
};

/// `connect` is called on the thread of each request.
pub const once := fn($connect: Connect) -> idempotency.Durable {
    const CONNECT: Connect = connect;
    return .{ state = meta.any(&CONNECT), find = once_find, begin = once_begin, end = once_end };
};

const connection_of := fn(state: meta.Any) -> Result(db.Connection, error.Error) {
    let .some(connect) := meta.cast(Connect, state) else {
        unreachable("`once` or `deliveries` sets the state");
    };
    return (*connect)();
};

const once_find := fn(
    state: meta.Any,
    exchange: *mut http.Exchange,
    request: *idempotency.Fingerprint,
) -> Result(?idempotency.Found, error.Error) {
    return found_in(connection_of(state)!, exchange, request);
};

/// Looks inside the transaction, so nobody can write the key between the look and the handler.
const once_begin := fn(
    state: meta.Any,
    exchange: *mut http.Exchange,
    request: *idempotency.Fingerprint,
) -> Result(?idempotency.Found, error.Error) {
    let connection := connection_of(state)!;
    connection.begin()!;
    switch found_in(connection, exchange, request) {
        case .value(.none): {
            return .value(.none);
        };
        case .value(.some(found)): {
            connection.rollback();
            return .value(.some(found));
        };
        case .error(failure): {
            connection.rollback();
            return .error(failure);
        };
    }
};

const once_end := fn(
    state: meta.Any,
    exchange: *mut http.Exchange,
    request: *idempotency.Fingerprint,
    answer: ?idempotency.Answer,
    keeps_writes: b8,
) -> Result(void, error.Error) {
    let connection := connection_of(state)!;
    if not connection.is_in_transaction() {
        return .error(error.create(.transaction_lost, "the handler ended the transaction its request runs in"));
    }
    let .some(kept) := answer else {
        undo(connection);
        return .value(.{});
    };
    if not keeps_writes {
        // The refusal is kept in a transaction of its own. The key still runs in memory, so nothing of this process comes
        // between the two.
        undo(connection);
        connection.begin()!;
    }
    if let .error(failure) := answer_write(connection, exchange.now, request, &kept) {
        undo(connection);
        return .error(failure);
    }
    connection.commit()!;
    if connection.is_in_transaction() {
        // What was committed is a savepoint of the handler's: the request's own transaction is still open around it.
        undo(connection);
        return .error(error.create(.transaction_left_open, "the handler began a transaction and never ended it"));
    }
    return .value(.{});
};

/// Undoes all of it, with any savepoint the handler left open inside.
const undo := fn(connection: db.Connection) {
    while connection.is_in_transaction() limit none {
        connection.rollback();
    }
};

const answer_write := fn(
    connection: db.Connection,
    now: time.Instant,
    request: *idempotency.Fingerprint,
    answer: *idempotency.Answer,
) -> Result(void, error.Error) {
    let key := f"{request.key}";
    let content := f"{request.content}";
    let status := answer.status.code();
    let media_type := answer.media_type.map(fn(media_type) convert.exact(s64, meta.enum_value(media_type)));
    let body := queries.hidden(answer.body);
    // Old rows go in the same transaction, so the table is swept as often as it is written.
    _ = connection.execute(sql"delete from http_once where answered <= {now - KEEP_DEFAULT}")!;
    // What another process answered under the key meanwhile stands.
    _ = connection.execute(
        sql"
            insert or ignore into http_once (key, content, status, media_type, location, body, is_whole, answered)
            values ({key}, {content}, {status}, {media_type}, {answer.location}, {body}, {answer.is_whole}, {now})
        ",
    )!;
};

const found_in := fn(
    connection: db.Connection,
    exchange: *mut http.Exchange,
    request: *idempotency.Fingerprint,
) -> Result(?idempotency.Found, error.Error) {
    let key := f"{request.key}";
    let oldest := exchange.now - KEEP_DEFAULT;
    let mut statement := connection.statement(
        sql"
            select content, status, media_type, location, body, is_whole
            from http_once
            where key = {key} and answered > {oldest}
        ",
    )!;
    defer statement.close();
    let .some(row) := statement.next()! else {
        return .value(.none);
    };
    if row.read(String, 0)! != f"{request.content}" {
        return .value(.some(.other_request));
    }
    let memory := exchange.memory;
    return .value(
        .some(
            .answer(
                .{
                    status = http.Status.from_value(row.read(u16, 1)!).or(.bad_gateway),
                    media_type = media_type_of(row.read(?s64, 2)!),
                    location = row.read(String, 3)!.copy(memory)!,
                    body = memory.copy(row.read(Slice(*u8), 4)!)!,
                    is_whole = row.read(b8, 5)!,
                },
            ),
        ),
    );
};

/// A number a later version of the program wrote is told as plain bytes.
const media_type_of := fn(stored: ?s64) -> ?http.MediaType {
    let number := stored?;
    for media_type in meta.values(http.MediaType) {
        if convert.exact(s64, meta.enum_value(*media_type)) == number {
            return .some(*media_type);
        }
    }
    return .some(.bytes);
};

// Deliveries.

/// `connect` is called on the thread of each delivery.
pub const deliveries := fn($connect: Connect) -> webhook.DurableDeliveries {
    const CONNECT: Connect = connect;
    return .{ state = meta.any(&CONNECT), is_known = delivery_is_known, remember = delivery_remember };
};

const delivery_is_known := fn(
    state: meta.Any,
    exchange: *mut http.Exchange,
    keys: *webhook.DeliveryKeys,
) -> Result(b8, error.Error) {
    let message := f"{keys.message}";
    // A delivery without a signed id is looked for by its message twice.
    let id := keys.id.map(fn(id) f"{id}").or(message);
    let mut statement := connection_of(state)!.statement(
        sql"select 1 from http_delivery where key in ({message}, {id}) and expires >= {exchange.now} limit 1",
    )!;
    defer statement.close();
    return .value(statement.next()! is .some(_));
};

const delivery_remember := fn(
    state: meta.Any,
    exchange: *mut http.Exchange,
    keys: *webhook.DeliveryKeys,
    expires: time.Instant,
) -> Result(void, error.Error) {
    let connection := connection_of(state)!;
    connection.transaction(
        fn[connection, exchange, keys, expires]() -> Result(void, error.Error) {
            _ = connection.execute(sql"delete from http_delivery where expires < {exchange.now}")!;
            key_remember(connection, f"{keys.message}", expires)!;
            if let .some(id) := keys.id {
                key_remember(connection, f"{id}", expires)!;
            }
        },
    )!;
};

const key_remember := fn(connection: db.Connection, key: String, expires: time.Instant) -> Result(void, error.Error) {
    _ = connection.execute(sql"insert or replace into http_delivery (key, expires) values ({key}, {expires})")!;
};
