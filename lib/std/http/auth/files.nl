//! Files that belong to accounts: put there, listed, fetched and deleted by their owner alone.
//!
//! ```nya
//! const file_routes := scope "std/http/auth/files"(.{ files = this_thread_files });
//!
//! let mut files := file_routes.Files.open(connection)!;     // one for each thread
//! ```
//!
//! `Options.is_deleting = fn(id) { this_thread_files().forget(id) }` of `std/accounts` lets an account's files go with
//! it.
//!
//! The number of a file is guessable and never permission: a file of someone else is not there. A file is always
//! offered for saving and never shown, so a page someone put there does not run as this site.
scope files(
    /// The files opened by the calling thread.
    files: fn() -> *Files,
    /// The bytes of one file. The server's own bound on a body holds beside it.
    file_bytes_max: u64 = 16777216,
    /// The bytes all files of one account take together.
    account_bytes_max: u64 = 268435456,
    /// Files of one account, however small: each costs a row and a place in the store.
    account_files_max: u64 = 4096,
);

const answers := scope "std/http/auth/answers";
const arena := scope "std/arena";
const auth := scope "std/http/auth/signed_in";
const callers := scope "std/accounts/caller";
const convert := scope "std/convert";
const db := scope "std/db";
const error := scope "std/error";
const http := scope "std/http";
const log := scope "std/log";
const meta := scope "std/meta";
const model := scope "std/accounts/model";
const orm := scope "std/orm";
const people := scope "std/accounts/base";
const queries := scope "std/sql";
const text := scope "std/text";
const time := scope "std/time";

const Exchange := http.Exchange;

const NAME_BYTES_MAX: u64 = 127;
const LISTED_MAX: u64 = 64;
const NAME_DEFAULT := "file";

/// The row that binds bytes to their owner. The bytes lie in `account_file_bytes`, once however many rows name them.
#orm.Model.{ table = "account_files" }
pub const StoredFile := struct {
    id: orm.Id(Self);
    #orm.Index
    #orm.References.{ on_delete = .cascade }
    account: orm.Id(model.Account);
    #orm.Index
    blob: String;
    name: String;
    size: u64;
    #orm.CreatedAt
    created: time.Instant = .{};
};

const .{ sql, Store } := scope "std/orm/schema"(.{ models = .{ model.Account, StoredFile } });

pub const Files := struct {
    connection: db.Connection;
    store: Store;
    bytes: db.BlobStore;
};

/// Beside `Accounts` on the same connection, since a file goes with its account.
pub const Files.open := fn(
    connection: db.Connection,
    site: meta.Location = meta.caller(),
) -> Result(Files, error.Error) {
    let store := Store.open(connection, .{}, site)!;
    return Files.{ connection, store, bytes = db.BlobStore.open(connection, queries.name("account_file_bytes"))! };
};

#resource.Release
pub const Files.close := fn(opened: *mut Files) {
    opened.store.close();
};

pub const Kept := union {
    file: StoredFile;
    too_large;
    /// `account_bytes_max` or `account_files_max`.
    full;
};

/// Keeps `bytes` for `owner`. `name` is a label from outside: it is made harmless and never opened as a path.
pub const Files.put := fn(
    opened: *Files,
    owner: callers.AccountId,
    name: String,
    bytes: Slice(*u8),
    memory: *mut arena.Arena,
) -> Result(Kept, error.Error) {
    if bytes.count > file_bytes_max {
        return .value(.too_large);
    }
    let account := people.key_of(owner);
    let safe := name_safe(name, memory)!;
    let size := bytes.count;
    // The bytes go in inside the transaction, under the writer lock: a `sweep` or the `forget` of another account that
    // shares the bytes cannot take them before the row names them.
    return opened.connection.transaction(
        fn[opened, owner, account, safe, bytes, size]() -> Result(Kept, error.Error) {
            if not opened.has_room(owner, size)! {
                return .value(.full);
            }
            let blob := opened.bytes.put(bytes)!;
            let mut row := StoredFile.{ id = .{}, account, blob = f"{blob}", name = safe, size };
            opened.store.account_files.insert(&mut row)!;
            return .value(.file(row));
        },
    )!;
};

/// Whether the account may take `size` more bytes and one more file: one query for both counts.
const Files.has_room := fn(opened: *Files, owner: callers.AccountId, size: u64) -> Result(b8, error.Error) {
    let account := people.key_of(owner);
    let counted := opened.store.first(
        context.temporary,
        sql"select count(*) as files, coalesce(sum(size), 0) as size from account_files where account = {account}",
    )!;
    let .some(row) := counted else {
        return .value(true);
    };
    if convert.exact(u64, row.files) >= account_files_max {
        return .value(false);
    }
    return .value(convert.exact(u64, row.size) + size <= account_bytes_max);
};

/// `.none` for a file of another account as for one that is not there.
pub const Files.find := fn(
    opened: *Files,
    owner: callers.AccountId,
    id: orm.Id(StoredFile),
    memory: *mut arena.Arena,
) -> Result(?StoredFile, error.Error) {
    let own := orm.where(StoredFile, .id, .equal, id).where(.account, .equal, people.key_of(owner));
    return opened.store.account_files.first(memory, own)!;
};

/// The newest `LISTED_MAX` files of an account.
pub const Files.list := fn(
    opened: *Files,
    owner: callers.AccountId,
    memory: *mut arena.Arena,
) -> Result(Slice(*StoredFile), error.Error) {
    let own := orm.where(StoredFile, .account, .equal, people.key_of(owner)).order_by(.id, .descending);
    return opened.store.account_files.select(memory, own.take(LISTED_MAX))!;
};

/// Deletes the file, and its bytes with the last file that has them. False where the account has no such file.
pub const Files.delete := fn(
    opened: *Files,
    owner: callers.AccountId,
    id: orm.Id(StoredFile),
    memory: *mut arena.Arena,
) -> Result(b8, error.Error) {
    return opened.connection.transaction(
        fn[opened, owner, id, memory]() -> Result(b8, error.Error) {
            let .some(row) := opened.find(owner, id, memory)! else {
                return false;
            };
            opened.row_delete(&row)!;
            return true;
        },
    )!;
};

const Files.row_delete := fn(opened: *Files, row: *StoredFile) -> Result(void, error.Error) {
    opened.store.account_files.delete(row.id)!;
    if opened.store.account_files.count(orm.where(StoredFile, .blob, .equal, row.blob))! == 0 {
        _ = opened.bytes.delete(db.BlobId.parse(row.blob)!)!;
    }
};

/// Deletes every file of an account that is about to go, `Options.is_deleting` of `std/accounts`, in its transaction: one
/// query for the bytes only this account names, one delete of the rows, and one delete for each of those bytes.
pub const Files.forget := fn(opened: *Files, owner: callers.AccountId) -> Result(void, error.Error) {
    let account := people.key_of(owner);
    opened.connection.transaction(
        fn[opened, account]() -> Result(void, error.Error) {
            // Before the rows go, which tell what another account names too.
            let own_bytes := opened.store.all(
                context.temporary,
                sql"select distinct a.blob as blob from account_files a where a.account = {account} and not exists (select 1 from account_files b where b.blob = a.blob and b.account <> {account})",
            )!;
            _ = opened.store.account_files.delete_where(orm.where(StoredFile, .account, .equal, account))!;
            for row in own_bytes {
                _ = opened.bytes.delete(db.BlobId.parse(row.blob)!)!;
            }
        },
    )!;
};

/// Deletes bytes no file names any more, as those of an account that was deleted without `forget`. For now and then; it
/// gives how many.
pub const Files.sweep := fn(opened: *Files, memory: *mut arena.Arena) -> Result(u64, error.Error) {
    let mut after: ?db.BlobId = .none;
    let mut deleted: u64 = 0;
    loop limit none {
        let page := opened.bytes.list(memory, after, LISTED_MAX)!;
        if page.count == 0 {
            log.info("account files were swept", .{ deleted });
            return deleted;
        }
        for blob in page {
            // Asked and deleted in one transaction, so a file put there meanwhile keeps its bytes.
            deleted += opened.connection.transaction(
                fn[opened, blob]() -> Result(u64, error.Error) {
                    if opened.store.account_files.count(orm.where(StoredFile, .blob, .equal, f"{blob.id}"))! > 0 {
                        return 0;
                    }
                    return if opened.bytes.delete(blob.id)! { 1 } else { 0 };
                },
            )!;
            after = .some(blob.id);
        }
    }
};

/// Letters, digits, space, `.`, `_` and `-`; every other byte becomes `_`, so two names do not fall together. A name of
/// dots alone, which means a directory, becomes `file`.
const name_safe := fn(name: String, memory: *mut arena.Arena) -> Result(String, arena.OutOfMemory) {
    let kept := text.truncate(name, NAME_BYTES_MAX);
    let safe := memory.push_uninitialized(u8, kept.count)!;
    let mut has_letter := false;
    for index in 0 .. kept.count {
        let byte := kept.bytes()[index];
        let is_plain := text.is_letter_or_digit(byte);
        has_letter = has_letter or is_plain;
        safe[index] = if is_plain or byte == ' ' or byte == '.' or byte == '_' or byte == '-' { byte } else { '_' };
    }
    return .value(if has_letter { text.from_utf8(safe).or(NAME_DEFAULT) } else { NAME_DEFAULT });
};

// Routes.

pub const ROUTES := meta.tagged_in(meta.module(), http.Route);
pub const ROUTER := http.router("account files", ROUTES);

pub const FileShown := struct {
    id: s64;
    name: String;
    size: u64;
    created: time.Instant;
};

const shown_of := fn(row: *StoredFile) -> FileShown {
    return .{ id = s64.(row.id), name = row.name, size = row.size, created = row.created };
};

/// Keeps the one file of a `multipart/form-data` body.
#http.Route.{
    method = .post,
    path = "/api/files",
    response = FileShown,
    statuses = .{ .created, .bad_request, .payload_too_large, .conflict },
}
#auth.SignedIn.{}
const file_put := fn(exchange: *mut Exchange, caller: auth.Caller) -> Result(http.Status, error.Error) {
    const BROKEN := "the upload is one file in a multipart form";
    let owner := answers.account_of(&caller)!;
    let .value(form) := exchange.request.multipart() else {
        return exchange.problem(.bad_request, BROKEN);
    };
    let mut parts := form;
    let mut found: ?http.Part = .none;
    loop limit none {
        // To the end before anything is kept, so a body cut off in the middle leaves nothing.
        let .value(next) := parts.next() else {
            return exchange.problem(.bad_request, BROKEN);
        };
        let .some(part) := next else {
            break;
        };
        if part.file_name is .some(_) {
            if found is .some(_) {
                return exchange.problem(.bad_request, BROKEN);
            }
            found = .some(part);
        }
    }
    let .some(sent) := found else {
        return exchange.problem(.bad_request, BROKEN);
    };
    return switch files().put(owner, sent.file_name.or(""), sent.body, exchange.memory)! {
        case .too_large: { exchange.problem(.payload_too_large, "the file is too large") };
        case .full: { exchange.problem(.conflict, "your files take all the room there is, delete some first") };
        case .file(row): {
            exchange.response.json(&shown_of(&row))!;
            .created
        };
    };
};

#http.Route.{ method = .get, path = "/api/files", response = Slice(*FileShown), statuses = .{ .ok } }
#auth.SignedIn.{}
const files_show := fn(exchange: *mut Exchange, caller: auth.Caller) -> Result(http.Status, error.Error) {
    let rows := files().list(answers.account_of(&caller)!, exchange.memory)!;
    let shown := exchange.memory.push_uninitialized(FileShown, rows.count)!;
    for index in 0 .. rows.count {
        shown[index] = shown_of(&rows[index]);
    }
    answers.secret_json(exchange, &shown)!;
    return .ok;
};

const MISSING := "you have no such file";

/// The file for saving, or the range of it that `Range` asks for.
#http.Route.{
    method = .get,
    path = "/api/files/{id}",
    statuses = .{ .ok, .partial_content, .not_modified, .not_found, .range_not_satisfiable },
}
#auth.SignedIn.{}
const file_get := fn(exchange: *mut Exchange, caller: auth.Caller, id: s64) -> Result(http.Status, error.Error) {
    let opened := files();
    let .some(row) := opened.find(answers.account_of(&caller)!, orm.Id(StoredFile).(id), exchange.memory)! else {
        return exchange.problem(.not_found, MISSING);
    };
    let etag := arena.print(exchange.memory, f"\"{row.blob}\"")!;
    // Decided from the size the row holds, so a range past the end reads no byte of the file.
    let asked := exchange.request.range(row.size, etag);
    if asked is .unsatisfiable {
        return exchange.range_refuse(row.size);
    }
    let response := &mut exchange.response;
    response.header_set("Cache-Control", "private, no-store")!;
    response.header_set("X-Content-Type-Options", "nosniff")!;
    // The name holds no quote and no control character, `name_safe`.
    let offered := arena.print(exchange.memory, f"attachment; filename=\"{row.name}\"")!;
    response.header_set("Content-Disposition", offered)!;
    let blob_id := db.BlobId.parse(row.blob)!;
    // The type its sender claimed was not kept: a browser only saves it, and trusts nobody's word.
    switch asked {
        case .partial(range): {
            // Only the bytes of the range leave the database.
            let window := opened.bytes.read(exchange.memory, blob_id, range.offset, range.size)!;
            return exchange.partial(window, range, row.size, .bytes);
        };
        case .whole: {
            let bytes := opened.bytes.get(exchange.memory, blob_id)!;
            return exchange.ranged(bytes, .bytes, etag);
        };
        case .unsatisfiable: { unreachable("the range was decided above") };
    }
};

#http.Route.{ method = .delete, path = "/api/files/{id}", statuses = .{ .no_content, .not_found } }
#auth.SignedIn.{}
const file_delete := fn(exchange: *mut Exchange, caller: auth.Caller, id: s64) -> Result(http.Status, error.Error) {
    let owner := answers.account_of(&caller)!;
    let is_done := files().delete(owner, orm.Id(StoredFile).(id), exchange.memory)!;
    return if is_done { .no_content } else { exchange.problem(.not_found, MISSING) };
};
