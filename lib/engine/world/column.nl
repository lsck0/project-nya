//! One array per field of a struct, `meta.soa`, R-170, as a table of rows: what a world's entities and the world's own
//! notes about them lie in. The arrays take their whole capacity at `create` and never move, so a pointer to a field
//! lives as long as the table. Reserved room is address space alone; memory comes with the rows written.
scope column;

const arena := scope "std/arena";
const hash := scope "std/hash";
const meta := scope "std/meta";
const storage := scope "std/memory";
const value := scope "engine/world/value";

pub const Table := struct(T: type) {
    lists: meta.soa(T);
    /// Rows ever used, the length of every list.
    count: u32 = 0;
    capacity: u32 = 0;
};

/// The list `meta.soa` keeps a field in: it lists them as `T` declares them.
const list_of := fn(T: type, $field: meta.Field(T)) -> meta.Field(meta.soa(T)) {
    return meta.fields(meta.soa(T))[meta.enum_value(field)];
};

pub const Table.create := fn(
    memory: *mut arena.Arena,
    capacity: u32,
    site: meta.Location = meta.caller(),
) -> Result(Table($T), arena.OutOfMemory)
requires value.is_plain(T) and capacity > 0
{
    let mut table: Table(T) = .{ lists = .{}, capacity };
    unroll for field in meta.fields(T) {
        const LIST := list_of(T, field);
        let mut list := LIST.type.create(memory, site);
        list.reserve(u64.(capacity), site)!;
        meta.field_set(&mut table.lists, LIST, list);
    }
    return .value(table);
};

/// Adds a row. The caller has looked at `capacity`, within which no list grows and so none can fail.
pub const Table.push := fn(table: *mut Table($T), row: T) -> u32
requires table.count < table.capacity
{
    unroll for field in meta.fields(T) {
        const LIST := list_of(T, field);
        let mut list := meta.field_get(table.lists, LIST);
        let .value(_) := list.push(meta.field_get(row, field)) else {
            unreachable("the list was reserved at `create`");
        };
        meta.field_set(&mut table.lists, LIST, list);
    }
    table.count += 1;
    return table.count - 1;
};

/// Drops the rows from `count` on.
pub const Table.truncate := fn(table: *mut Table($T), count: u32)
requires count <= table.count
{
    unroll for list in meta.fields(meta.soa(T)) {
        let mut shortened := meta.field_get(table.lists, list);
        shortened.truncate(u64.(count));
        meta.field_set(&mut table.lists, list, shortened);
    }
    table.count = count;
};

pub const Table.column := fn(table: *Table($T), $field: meta.Field(T)) -> Slice(*field.type) {
    return meta.field_get(table.lists, list_of(T, field)).items;
};

pub const Table.column := fn(table: *mut Table($T), $field: meta.Field(T)) -> Slice(*mut field.type) {
    return meta.field_get(table.lists, list_of(T, field)).items;
};

pub const Table.read := fn(table: *Table($T), row: u32) -> T
requires row < table.count
{
    let mut gathered := meta.zero(T);
    unroll for field in meta.fields(T) {
        meta.field_set(&mut gathered, field, table.column(field)[row]);
    }
    return gathered;
};

pub const Table.write := fn(table: *mut Table($T), row: u32, values: T)
requires row < table.count
{
    unroll for field in meta.fields(T) {
        table.column(field)[row] = meta.field_get(values, field);
    }
};

/// Makes the first rows those of `source`, column after column. Both tables were created over the same capacity.
pub const Table.copy_from := fn(table: *mut Table($T), source: *Table(T))
requires source.count <= table.capacity
{
    unroll for field in meta.fields(T) {
        const LIST := list_of(T, field);
        let mut list := meta.field_get(table.lists, LIST);
        list.clear();
        let .value(_) := list.append(source.column(field)) else {
            unreachable("the list was reserved at `create`");
        };
        meta.field_set(&mut table.lists, LIST, list);
    }
    table.count = source.count;
};

/// Makes rows `first` to before `end` those of `source`, one copy of the run for each column. Both hold them already.
pub const Table.rows_copy_from := fn(table: *mut Table($T), source: *Table(T), first: u32, end: u32)
requires first <= end and end <= table.count and end <= source.count
{
    unroll for field in meta.fields(T) {
        storage.copy(table.column(field)[u64.(first) .. u64.(end)], source.column(field)[u64.(first) .. u64.(end)]);
    }
};

/// Adds the rows of `source` from `first` on, at the end, one append for each column.
pub const Table.rows_append_from := fn(table: *mut Table($T), source: *Table(T), first: u32)
requires first <= source.count and table.count + (source.count - first) <= table.capacity
{
    unroll for field in meta.fields(T) {
        const LIST := list_of(T, field);
        let mut list := meta.field_get(table.lists, LIST);
        let .value(_) := list.append(source.column(field)[u64.(first)..]) else {
            unreachable("the list was reserved at `create`");
        };
        meta.field_set(&mut table.lists, LIST, list);
    }
    table.count += source.count - first;
};

pub const Table.digest := fn(table: *Table($T), row: u32, hasher: *mut hash.Hasher) {
    unroll for field in meta.fields(T) {
        value.digest(hasher, &table.column(field)[row]);
    }
};

/// What one row takes over all columns, which is less than the struct's size where that has padding.
pub const row_bytes := fn(T: type) -> u64 {
    let mut bytes: u64 = 0;
    unroll for field in meta.fields(T) {
        bytes += meta.size_of(field.type);
    }
    return bytes;
};
