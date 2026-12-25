//! Bytes kept in the database under the SHA-256 of what they are. The same bytes are stored once, and bytes that no
//! longer match their name are never given out.
scope blob;

const arena := scope "std/arena";
const connections := scope "std/db/connection";
const crypto := scope "std/crypto";
const error := scope "std/error";
const failure := scope "std/db/failure";
const io := scope "std/io";
const list := scope "std/list";
const log := scope "std/log";
const math := scope "std/math";
const queries := scope "std/sql";
const sqlite := scope "sqlite";
const text := scope "std/text";
const time := scope "std/time";

const sql := queries.sql;

/// How many bytes of a blob are read and hashed at once.
const CHUNK_BYTES: u64 = 65536;

pub const BLOB_BYTES_MAX: u64 = 134217728;

pub const ID_BYTES: u64 = 32;

/// How many one page of `list` holds.
pub const PAGE_MAX: u64 = 256;

/// What a blob is called: 64 lower-case hexadecimal digits of its SHA-256.
pub const BlobId := struct {
    bytes: u8[ID_BYTES];
};

pub const BlobIdError := union {
    malformed;
};

/// Lower case alone, so a blob has one name.
pub const BlobId.parse := fn(source: String) -> Result(BlobId, BlobIdError) {
    let digits := source.bytes();
    if digits.count != 2 * ID_BYTES {
        return .error(.malformed);
    }
    let mut id: BlobId = .{ bytes = .{} };
    for index in 0 .. ID_BYTES {
        let high := digit_value(digits[2 * index]).or_error(.malformed)!;
        let low := digit_value(digits[2 * index + 1]).or_error(.malformed)!;
        id.bytes[index] = high * 16 + low;
    }
    return id;
};

const digit_value := fn(digit: u8) -> ?u8 {
    if digit >= '0' and digit <= '9' {
        return .some(digit - '0');
    }
    if digit >= 'a' and digit <= 'f' {
        return .some(digit - 'a' + 10);
    }
    return .none;
};

/// The name of `bytes`, whether they are stored or not.
pub const BlobId.of := fn(bytes: Slice(*u8)) -> BlobId {
    return .{ bytes = crypto.hash.sha256(bytes).bytes };
};

pub const BlobId.format := fn(id: *BlobId, out: *mut io.Writer, _: text.Options) -> Result(void, error.Error) {
    for byte in id.bytes {
        out.write(f"{byte:0>2x}")!;
    }
};

pub const BlobId.to_sql := fn(id: *BlobId) -> queries.Value {
    return .text(f"{*id}");
};

pub const BlobId.from_sql := fn(value: queries.Value) -> Result(BlobId, queries.Mismatch) {
    return BlobId.parse(String.from_sql(value)!).map_error(fn(_) queries.Mismatch.mismatch);
};

pub const BlobError := union {
    missing;
    /// More than `BLOB_BYTES_MAX`, or a range of `read` that reaches past the end of the blob.
    too_large;
    /// What is stored is not what was put.
    damaged;
    failed: failure.Error;
};

const from_failure := fn(problem: failure.Error) -> BlobError {
    return .failed(problem);
};

/// A table of blobs on one connection, for that connection's thread.
pub const BlobStore := struct {
    connection: connections.Connection;
    table: queries.Name;
};

pub const BlobInformation := struct {
    id: BlobId;
    size_bytes: u64;
    created: time.Instant;
};

/// Makes the table where it is missing. `table`'s text must outlive the store.
pub const BlobStore.open := fn(
    connection: connections.Connection,
    table: queries.Name = queries.name("blobs"),
) -> Result(BlobStore, failure.Error) {
    let mut builder := queries.Builder.create(context.temporary);
    builder.write("create table if not exists ")!;
    builder.write_name(table)!;
    // With a rowid: without one the bytes would lie in the index of the names, and a look at a size would read them.
    builder.write(
        " (id text primary key not null, size integer not null, created integer not null, data blob not null)",
    )!;
    _ = connection.execute(builder.finish())!;
    return .{ connection, table };
};

/// Stores the bytes and gives their name. Bytes that are there already are kept as they are, and not read: the name is
/// their hash, so what is stored under it is the same unless it was damaged, which `get` and `verify` find. A damaged
/// one is deleted and put again.
pub const BlobStore.put := fn(store: *BlobStore, bytes: Slice(*u8)) -> Result(BlobId, BlobError) {
    // Before a byte is hashed.
    if bytes.count > BLOB_BYTES_MAX {
        return .error(.too_large);
    }
    let id := @trace("db.blob.hash") { BlobId.of(bytes) };
    store.insert(id, bytes).map_error(from_failure)!;
    return id;
};

const BlobStore.insert := fn(store: *BlobStore, id: BlobId, bytes: Slice(*u8)) -> Result(void, failure.Error) {
    let mut builder := queries.Builder.create(context.temporary);
    builder.write("insert into ")!;
    builder.write_name(store.table)!;
    builder.write(" (id, size, created, data) values (")!;
    builder.bind(id)!;
    builder.write(", ")!;
    builder.bind(bytes.count)!;
    builder.write(", ")!;
    builder.bind(context.clock.now())!;
    builder.write(", ")!;
    builder.bind(bytes)!;
    builder.write(") on conflict (id) do nothing")!;
    _ = store.connection.execute(builder.finish())!;
};

const BlobStore.select := fn(
    store: *BlobStore,
    $columns: String,
    id: BlobId,
) -> Result(queries.Query, arena.OutOfMemory) {
    let mut builder := queries.Builder.create(context.temporary);
    builder.write("select ")!;
    builder.write(columns)!;
    builder.write(" from ")!;
    builder.write_name(store.table)!;
    builder.write(" where id = ")!;
    builder.bind(id)!;
    return builder.finish();
};

/// The bytes, copied into `memory` once they have proved to be the ones that were put. They are read from the cell in
/// pieces of `CHUNK_BYTES` straight to `memory`, and hashed as they come, so no second copy of the whole is made.
pub const BlobStore.get := fn(
    store: *BlobStore,
    memory: *mut arena.Arena,
    id: BlobId,
) -> Result(Slice(*u8), BlobError) {
    let .some(found) := store.locate(id)! else {
        return .error(.missing);
    };
    if found.size > BLOB_BYTES_MAX {
        return .error(store.damaged(id));
    }
    let bytes := memory.push_uninitialized(u8, found.size).map_error(fn(_) BlobError.failed(.out_of_memory))!;
    let actual := store.read_hashed(found, bytes, true).map_error(from_failure)!;
    if actual != id {
        return .error(store.damaged(id));
    }
    return bytes;
};

/// `count` bytes from `offset`, copied into `memory`, with no hash look over what is not read: a blob is checked by `get`
/// and `verify`, and a ranged read is trusted as SQLite's own. `.missing` where it is not there, and `.too_large` where
/// the range reaches past its end.
pub const BlobStore.read := fn(
    store: *BlobStore,
    memory: *mut arena.Arena,
    id: BlobId,
    offset: u64,
    count: u64,
) -> Result(Slice(*u8), BlobError) {
    let .some(found) := store.locate(id)! else {
        return .error(.missing);
    };
    if offset > found.size or count > found.size - offset {
        return .error(.too_large);
    }
    let bytes := memory.push_uninitialized(u8, count).map_error(fn(_) BlobError.failed(.out_of_memory))!;
    if count == 0 {
        return bytes;
    }
    let cell := queries.name("data");
    let mut reader := store.connection.cell_open(store.table, cell, found.row).map_error(from_failure)!;
    defer reader.close();
    let mut done: u64 = 0;
    for _ in 0 .. (count + CHUNK_BYTES - 1) / CHUNK_BYTES {
        let piece := bytes[done .. done + math.min(CHUNK_BYTES, count - done)];
        reader.read(piece, offset + done).map_error(from_failure)!;
        done += piece.count;
    }
    return bytes;
};

/// Whether what is stored under `id` still is what it is called, read in pieces and not kept. `.missing` where it is
/// not there, `.damaged` where it is not what it was.
pub const BlobStore.verify := fn(store: *BlobStore, id: BlobId) -> Result(void, BlobError) {
    let .some(found) := store.locate(id)! else {
        return .error(.missing);
    };
    if found.size > BLOB_BYTES_MAX {
        return .error(store.damaged(id));
    }
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    let chunk_bytes := math.min(found.size, CHUNK_BYTES);
    let chunk := context.temporary.push_uninitialized(u8, chunk_bytes).map_error(
        fn(_) BlobError.failed(.out_of_memory),
    )!;
    let actual := store.read_hashed(found, chunk, false).map_error(from_failure)!;
    if actual != id {
        return .error(store.damaged(id));
    }
};

/// Where a blob lies, which a read of its cell by pieces needs.
const Located := struct {
    row: s64;
    size: u64;
};

const BlobStore.locate := fn(store: *BlobStore, id: BlobId) -> Result(?Located, BlobError) {
    let query := store.select("rowid, size", id).map_error(fn(_) BlobError.failed(.out_of_memory))!;
    let mut statement := store.connection.statement(query).map_error(from_failure)!;
    defer statement.close();
    let .some(row) := statement.next().map_error(from_failure)! else {
        return .value(.none);
    };
    let place := row_read(row, s64, 0).map_error(from_failure)!;
    let size := row_read(row, u64, 1).map_error(from_failure)!;
    return .value(.some(Located.{ row = place, size }));
};

/// Reads the cell in pieces into `buffer`, one after the other where `is_whole`, else each over the one before, and
/// gives the name of what it read.
const BlobStore.read_hashed := fn(
    store: *BlobStore,
    found: Located,
    buffer: Slice(*mut u8),
    is_whole: b8,
) -> Result(BlobId, failure.Error) {
    let mut reader := store.connection.cell_open(store.table, queries.name("data"), found.row)!;
    defer reader.close();
    if reader.size != found.size {
        return .error(failure.create(sqlite.SQLITE_CORRUPT, "the size of a stored blob is not that of its bytes"));
    }
    let mut hasher := crypto.hash.Sha256.create();
    let mut done: u64 = 0;
    for _ in 0 .. (found.size + CHUNK_BYTES - 1) / CHUNK_BYTES {
        let count := math.min(CHUNK_BYTES, found.size - done);
        let start := if is_whole { done } else { 0 };
        let piece := buffer[start .. start + count];
        reader.read(piece, done)!;
        hasher.write(piece);
        done += count;
    }
    return BlobId.{ bytes = hasher.finish().bytes };
};

const BlobStore.damaged := fn(store: *BlobStore, id: BlobId) -> BlobError {
    log.error("a stored blob is damaged", .{ table = store.table.view(), id = f"{id}" });
    return .damaged;
};

/// Its size without reading it, `.none` when it is not there.
pub const BlobStore.size := fn(store: *BlobStore, id: BlobId) -> Result(?u64, failure.Error) {
    let mut statement := store.connection.statement(store.select("size", id)!)!;
    defer statement.close();
    let .some(row) := statement.next()! else {
        return .value(.none);
    };
    return .value(.some(row_read(row, u64, 0)!));
};

/// False when it was not there.
pub const BlobStore.delete := fn(store: *BlobStore, id: BlobId) -> Result(b8, failure.Error) {
    let mut builder := queries.Builder.create(context.temporary);
    builder.write("delete from ")!;
    builder.write_name(store.table)!;
    builder.write(" where id = ")!;
    builder.bind(id)!;
    return store.connection.execute(builder.finish())!.rows > 0;
};

/// The next blobs in the order of their names, at most `PAGE_MAX`. The next page starts after the last of this one, so
/// blobs may be put and deleted between pages.
pub const BlobStore.list := fn(
    store: *BlobStore,
    memory: *mut arena.Arena,
    after: ?BlobId = .none,
    count_max: u64 = PAGE_MAX,
) -> Result(Slice(*BlobInformation), failure.Error) {
    let mut builder := queries.Builder.create(context.temporary);
    builder.write("select id, size, created from ")!;
    builder.write_name(store.table)!;
    if let .some(last) := after {
        builder.write(" where id > ")!;
        builder.bind(last)!;
    }
    builder.write(" order by id limit ")!;
    builder.bind(math.min(count_max, PAGE_MAX))!;
    let mut statement := store.connection.statement(builder.finish())!;
    defer statement.close();
    let mut found: list.DynamicArray(BlobInformation) = list.DynamicArray.create(memory);
    while let .some(row) := statement.next()! limit iterations PAGE_MAX + 1 {
        _ = found.push(
            .{
                id = row_read(row, BlobId, 0)!,
                size_bytes = row_read(row, u64, 1)!,
                created = row_read(row, time.Instant, 2)!,
            },
        )!;
    }
    return found.items;
};

/// A column this module wrote, so another type in it is damage.
const row_read := fn(row: connections.Row, T: type, index: u64) -> Result(T, failure.Error)
requires T: queries.Bindable
{
    return row.read(T, index).map_error(
        fn(_) failure.create(sqlite.SQLITE_CORRUPT, "a row of the blob table holds what was never put there"),
    );
};
