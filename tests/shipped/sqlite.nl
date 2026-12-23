//! Opens a database of the shipped SQLite, R-403, and reads through FTS5, the R-tree and sqlite-vec. A null pointer is
//! passed as the address 0, since these declarations are written by hand.
scope main;

@c_import(.{ library = "sqlite" }) const sqlite3_libversion: fn() -> *u8;
@c_import(.{ library = "sqlite" }) const sqlite3_malloc: fn(size: s32) -> *mut u8;
@c_import(.{ library = "sqlite" }) const sqlite3_open: fn(path: *u8, database: *mut *mut u8) -> s32;
@c_import(.{ library = "sqlite" }) const sqlite3_vec_init: fn(database: *mut u8, message: u64, routines: u64) -> s32;
@c_import(.{ library = "sqlite" })
const sqlite3_exec: fn(database: *mut u8, text: *u8, row: u64, argument: u64, message: u64) -> s32;
@c_import(.{ library = "sqlite" })
const sqlite3_prepare_v2: fn(database: *mut u8, text: *u8, size: s32, statement: *mut *mut u8, rest: u64) -> s32;
@c_import(.{ library = "sqlite" }) const sqlite3_step: fn(statement: *mut u8) -> s32;
@c_import(.{ library = "sqlite" }) const sqlite3_column_text: fn(statement: *mut u8, column: s32) -> *u8;
@c_import(.{ library = "sqlite" }) const sqlite3_errmsg: fn(database: *mut u8) -> *u8;
@c_import const puts: fn(text: *u8) -> s32;

const row_print := fn(database: *mut u8, text: *u8) {
    let mut statement := sqlite3_malloc(1);
    let prepared := sqlite3_prepare_v2(database, text, -1, &mut statement, 0);
    if sqlite3_step(statement) == 100 {
        let printed := puts(sqlite3_column_text(statement, 0));
    } else {
        let printed := puts(sqlite3_errmsg(database));
    }
};

const main := fn() {
    let printed := puts(sqlite3_libversion());
    let mut database := sqlite3_malloc(1);
    let opened := sqlite3_open(":memory:", &mut database);
    let registered := sqlite3_vec_init(database, 0, 0);
    let words := sqlite3_exec(database, "create virtual table f using fts5(x); insert into f values('hello nya')", 0, 0, 0);
    row_print(database, "select x from f where f match 'nya'");
    let boxes := sqlite3_exec(database, "create virtual table r using rtree(id, a, b); insert into r values(7, 2, 3)", 0, 0, 0);
    row_print(database, "select id from r where a < 5");
    row_print(database, "select vec_distance_l2('[1,2]', '[4,6]')");
};
