//! Loot tables over the program's own items: guaranteed and weighted entries, tables inside tables, and pity, an entry
//! that comes for sure after enough misses. A book made as a constant is checked while compiling, and its odds are
//! known then too.
//!
//! ```nya
//! const Table := enum { chest; gems; };
//! const LOOT := loot.Book(Item, Table).create(Keyed.from(Table, loot.Table(Item, Table), fn(table) switch table {
//!     case .chest: { .{ entries = .{
//!         .{ gives = .item(.gold), is_guaranteed = true, minimum = 10, maximum = 50 },
//!         .{ gives = .table(.gems), weight = 1.0, pity = 9 },
//!         .{ gives = .nothing, weight = 9.0 },
//!     } } };
//!     case .gems: { ... };
//! }))!;
//! let found := LOOT.roll(.chest, &mut misses, context.random, context.temporary)!;
//! ```
scope loot;

const arena := scope "std/arena";
const .{ convert, io, list, live, math, meta, random, text } := scope "std";
const error := scope "std/error";
const explain := scope "engine/rules/explain";
const keyed := scope "std/keyed";

pub const ENTRIES_MAX: u64 = 16;
pub const TABLES_MAX: u64 = 32;
pub const ROLLS_MAX: u32 = 64;
pub const COUNT_MAX: u32 = 1000;

/// The most picks of one roll, nested tables' included, so tables of tables stay bounded.
pub const PICKS_MAX: u64 = 4096;

pub const Entry := struct(Item: type, Name: type) {
    gives: union { item: Item; table: Name; nothing; };
    /// Its share of the weighted picks. Not read on a guaranteed entry.
    weight: f32 = 1.0;
    /// How many of the item, or how often the table is rolled, every count equally likely.
    minimum: u32 = 1;
    maximum: u32 = 1;
    /// Given once by every roll of the table, beside its weighted picks.
    is_guaranteed: b8 = false;
    /// After this many picks in a row that missed this entry the next one is it, without a draw.
    pity: ?u32 = .none;
};

pub const Table := struct(Item: type, Name: type) {
    entries: Slice(*Entry(Item, Name)) = .{};
    /// How many weighted picks one roll makes.
    rolls_minimum: u32 = 1;
    rolls_maximum: u32 = 1;
};

pub const Problem := union {
    too_many_entries;
    /// More than `ROLLS_MAX`, or the least above the most.
    rolls;
    /// A most of zero, more than `COUNT_MAX`, or the least above the most.
    count;
    /// Negative, infinite or a NaN.
    weight;
    /// It picks by weight, and no entry has any, or their sum is infinite.
    nothing_to_pick;
    /// Of zero misses, on a guaranteed entry, on one without weight, or a second one in its table.
    pity;
    /// The table reaches itself.
    cycle;
};

/// A mistake in a book: the table's place in its enum, and the entry's where one is at fault.
pub const Invalid := struct {
    problem: Problem;
    table: String;
    entry: ?u64 = .none;
};

@opaque
pub const Book := struct(Item: type, Name: type) {
    tables: keyed.Keyed(Name, Table(Item, Name));
} requires Item: Equatable and meta.values(Name).count <= TABLES_MAX;

/// Picks in a row that missed the entry with pity, by table. The program keeps one per player and saves it.
pub const Misses := fn(Name: type) -> type {
    return keyed.Keyed(Name, u32);
};

pub const Book.create := fn(
    tables: keyed.Keyed($Name, Table($Item, Name)),
) -> Result(Book(Item, Name), union { invalid: Invalid; }) {
    let mut visits: keyed.Keyed(Name, Visit) = .{};
    for (name, table) in tables {
        table_check(name, table)!;
        if reaches_itself(&tables, name, &mut visits) {
            return .error(.invalid(.{ problem = .cycle, table = keyed.name_of(name) }));
        }
    }
    return .value(.{ tables });
};

const table_check := fn(name: $Name, table: *Table($Item, Name)) -> Result(void, union { invalid: Invalid; }) {
    let named := keyed.name_of(name);
    if table.entries.count > ENTRIES_MAX {
        return .error(.invalid(.{ problem = .too_many_entries, table = named }));
    }
    if table.rolls_minimum > table.rolls_maximum or table.rolls_maximum > ROLLS_MAX {
        return .error(.invalid(.{ problem = .rolls, table = named }));
    }
    let mut total: f32 = 0.0;
    let mut has_pity := false;
    for position in 0 .. table.entries.count {
        let entry := &table.entries[position];
        let at: ?u64 = .some(position);
        if entry.maximum == 0 or entry.maximum > COUNT_MAX or entry.minimum > entry.maximum {
            return .error(.invalid(.{ problem = .count, table = named, entry = at }));
        }
        if not (entry.weight >= 0.0 and math.is_finite(entry.weight)) {
            return .error(.invalid(.{ problem = .weight, table = named, entry = at }));
        }
        if let .some(misses) := entry.pity {
            if misses == 0 or entry.is_guaranteed or entry.weight == 0.0 or has_pity {
                return .error(.invalid(.{ problem = .pity, table = named, entry = at }));
            }
            has_pity = true;
        }
        total += entry.pool_weight();
    }
    if table.rolls_maximum > 0 and not (total > 0.0 and math.is_finite(total)) {
        return .error(.invalid(.{ problem = .nothing_to_pick, table = named }));
    }
};

/// The weight it is picked with.
const Entry.pool_weight := fn(entry: *Entry($Item, $Name)) -> f32 {
    return if entry.is_guaranteed { 0.0 } else { entry.weight };
};

const Visit := enum {
    unseen;
    /// On the way down from the first table.
    open;
    /// Reaches no open table.
    done;
};

const reaches_itself := fn(
    tables: *keyed.Keyed($Name, Table($Item, Name)),
    name: Name,
    visits: *mut keyed.Keyed(Name, Visit),
) -> b8
limit depth TABLES_MAX + 1
{
    switch (*visits)[name] {
        case .open: { return true; };
        case .done: { return false; };
        case .unseen: {};
    }
    visits[name] = .open;
    for entry in (*tables)[name].entries {
        if let .table(nested) := entry.gives {
            if reaches_itself(tables, nested, visits) {
                return true;
            }
        }
    }
    visits[name] = .done;
    return false;
};

pub const Book.table := fn(book: *Book($Item, $Name), name: Name) -> *Table(Item, Name) {
    return &book.tables[name];
};

// ROLLING

pub const Drop := struct(Item: type) {
    item: Item;
    count: u64;
};

pub const Reason := union {
    guaranteed;
    /// So many misses forced it.
    pity: u32;
    /// Drawn, with this chance.
    drawn: f32;
};

/// One entry that was given: which, why and how often.
pub const Pick := struct(Name: type) {
    table: Name;
    entry: u32;
    /// How many tables stand above it.
    depth: u32;
    reason: Reason;
    count: u32;
};

/// What a roll gave and how it came to it.
pub const Loot := struct(Item: type, Name: type) {
    /// One entry per item, in the order each first fell.
    drops: Slice(*Drop(Item));
    /// In the order they were made, a table's pick before those inside it.
    picks: Slice(*Pick(Name));
    origin: explain.Origin;
};

const Rolling := struct(Item: type, Name: type) {
    book: *Book(Item, Name);
    generator: *mut random.Generator;
    misses: *mut Misses(Name);
    drops: list.DynamicArray(Drop(Item));
    picks: list.DynamicArray(Pick(Name));
    /// Nested tables rolled more than once count each time.
    spent: u64 = 0;
};

/// A roll that fails leaves the generator and the misses as they were, so the next one rolls the same.
pub const Book.roll := fn(
    book: *Book($Item, $Name),
    name: Name,
    misses: *mut Misses(Name),
    generator: *mut random.Generator,
    memory: *mut arena.Arena,
) -> Result(Loot(Item, Name), union { too_many_picks; out_of_memory; }) {
    let generator_before := *generator;
    let misses_before := *misses;
    let origin := explain.Origin.of(generator);
    let mut rolling: Rolling(Item, Name) = .{
        book,
        generator,
        misses,
        drops = list.DynamicArray(Drop(Item)).create(memory),
        picks = list.DynamicArray(Pick(Name)).create(memory),
    };
    // Room for what the table's own rolls pick, which is all of most rolls, so they come to no growth; a nested table
    // may grow it further.
    let table := book.table(name);
    let mut expected: u64 = u64.(table.rolls_maximum);
    for position in 0 .. table.entries.count {
        expected += if table.entries[position].is_guaranteed { 1 } else { 0 };
    }
    rolling.picks.reserve(math.min(expected, PICKS_MAX))!;
    rolling.drops.reserve(math.min(expected, PICKS_MAX))!;
    if let .error(failure) := rolling.table_roll(name, 0) {
        *generator = generator_before;
        *misses = misses_before;
        return .error(failure);
    }
    return .value(.{ drops = rolling.drops.items, picks = rolling.picks.items, origin });
};

const Rolling.table_roll := fn(
    rolling: *mut Rolling($Item, $Name),
    name: Name,
    depth: u32,
) -> Result(void, union { too_many_picks; out_of_memory; })
limit depth 2 * TABLES_MAX
{
    let table := rolling.book.table(name);
    // In `f64`, since a draw in `f32` has steps of 2^-24 and an entry rarer than that would never fall.
    let mut weights: f64[ENTRIES_MAX] = .{};
    let mut total: f64 = 0.0;
    let mut pity_at: ?u64 = .none;
    for position in 0 .. table.entries.count {
        let entry := &table.entries[position];
        weights[position] = entry.pool_weight();
        total += weights[position];
        if entry.pity is .some(_) {
            pity_at = .some(position);
        }
        if entry.is_guaranteed {
            rolling.entry_give(name, position, .guaranteed, depth)!;
        }
    }

    for _ in 0 .. count_draw(rolling.generator, table.rolls_minimum, table.rolls_maximum) {
        let missed := rolling.misses[name];
        let mut picked: u64 = 0;
        let mut reason: Reason = .pity(missed);
        if let .some(position) := pity_at and missed >= table.entries[position].pity.or(u32.maximum) {
            picked = position;
        } else {
            picked = switch rolling.generator.pick_weighted(weights[0 .. table.entries.count]) {
                case .value(position): { position };
                case .error(_): { meta.trap(.unreachable, "`Book.create` checked the weights") };
            };
            reason = .drawn(convert.round_nearest(f32, weights[picked] / total));
        }
        if let .some(position) := pity_at {
            rolling.misses[name] = if picked == position { 0 } else { math.add_saturate(missed, 1) };
        }
        rolling.entry_give(name, picked, reason, depth)!;
    }
};

const Rolling.entry_give := fn(
    rolling: *mut Rolling($Item, $Name),
    name: Name,
    position: u64,
    reason: Reason,
    depth: u32,
) -> Result(void, union { too_many_picks; out_of_memory; })
limit depth 2 * TABLES_MAX
{
    rolling.pick_spend()!;
    let entry := &rolling.book.table(name).entries[position];
    let count := count_draw(rolling.generator, entry.minimum, entry.maximum);
    _ = rolling.picks.push(.{ table = name, entry = convert.exact(u32, position), depth, reason, count })!;
    switch entry.gives {
        case .nothing: {};
        case .item(item): { rolling.drop_add(item, count)!; };
        case .table(nested): {
            for repeat in 0 .. count {
                if repeat > 0 {
                    rolling.pick_spend()!;
                }
                rolling.table_roll(nested, depth + 1)!;
            }
        };
    }
};

const Rolling.pick_spend := fn(rolling: *mut Rolling($Item, $Name)) -> Result(void, union { too_many_picks; }) {
    if rolling.spent == PICKS_MAX {
        return .error(.too_many_picks);
    }
    rolling.spent += 1;
};

const Rolling.drop_add := fn(
    rolling: *mut Rolling($Item, $Name),
    item: Item,
    count: u32,
) -> Result(void, arena.OutOfMemory) {
    if count == 0 {
        return;
    }
    for drop in &mut rolling.drops {
        if drop.item == item {
            drop.count += count;
            return;
        }
    }
    _ = rolling.drops.push(.{ item, count })!;
};

/// Draws nothing where there is nothing to choose.
const count_draw := fn(generator: *mut random.Generator, minimum: u32, maximum: u32) -> u32 {
    return if minimum == maximum { minimum } else { generator.range(minimum ..= maximum) };
};

pub const Loot.format := fn(
    loot: *Loot($Item, $Name),
    out: *mut io.Writer,
    _: text.Options,
) -> Result(void, error.Error)
requires Item: Formattable
{
    if loot.drops.count == 0 {
        out.write("nothing, ")!;
    }
    for drop in loot.drops {
        out.write(f"{drop.count} {drop.item}, ")!;
    }
    out.write(f"{loot.origin}")!;
};

/// `gems[2] x1, 10% drawn`, indented by its depth.
pub const Pick.format := fn(pick: *Pick($Name), out: *mut io.Writer, _: text.Options) -> Result(void, error.Error) {
    for _ in 0 .. pick.depth {
        out.write("  ")!;
    }
    out.write(f"{keyed.name_of(pick.table)}[{pick.entry}] x{pick.count}, ")!;
    switch pick.reason {
        case .guaranteed: { out.write("guaranteed")!; };
        case .pity(misses): { out.write(f"forced after {misses} misses")!; };
        case .drawn(chance): { out.write(f"drawn at {chance * 100.0:.2}%")!; };
    }
};

// ODDS

/// What one roll of a table gives of an item, nested tables counted and pity left out, which only ever adds to it.
pub const Odds := struct(Item: type) {
    item: Item;
    /// Of at least one.
    chance: f64;
    /// How many on average.
    mean: f64;
};

/// Of one item from one table: the chance of none, and the mean count.
const Yield := struct {
    none: f64;
    mean: f64;
};

/// Worked out, not sampled: a line for each item the table can give.
pub const Book.odds := fn(
    book: *Book($Item, $Name),
    name: Name,
    memory: *mut arena.Arena,
) -> Result(Slice(*Odds(Item)), arena.OutOfMemory) {
    let mut lines := list.DynamicArray(Odds(Item)).create(memory);
    // Every table is asked, and one that `name` does not reach gives nothing and is left out below.
    for (_, table) in book.tables {
        for entry in table.entries {
            let .item(item) := entry.gives else {
                continue;
            };
            let mut is_listed := false;
            for line in lines {
                is_listed = is_listed or line.item == item;
            }
            if is_listed {
                continue;
            }
            let mut known: keyed.Keyed(Name, ?Yield) = .{};
            let yields := book.yield_of(name, &item, &mut known);
            if yields.none < 1.0 {
                _ = lines.push(.{ item, chance = 1.0 - yields.none, mean = yields.mean })!;
            }
        }
    }
    return .value(lines.items);
};

const Book.yield_of := fn(
    book: *Book($Item, $Name),
    name: Name,
    item: *Item,
    known: *mut keyed.Keyed(Name, ?Yield),
) -> Yield
limit depth TABLES_MAX
{
    if let .some(yields) := (*known)[name] {
        return yields;
    }
    let table := book.table(name);
    let mut whole: Yield = .{ none = 1.0, mean = 0.0 };
    // One weighted pick: the entries' own yields, each by its chance.
    let mut pick: Yield = .{ none = 0.0, mean = 0.0 };
    let mut total: f64 = 0.0;
    for entry in table.entries {
        total += entry.pool_weight();
    }
    for entry in table.entries {
        let single: Yield = switch entry.gives {
            case .nothing: { .{ none = 1.0, mean = 0.0 } };
            case .item(given): if given == *item { .{ none = 0.0, mean = 1.0 } } else { .{ none = 1.0, mean = 0.0 } };
            case .table(nested): { book.yield_of(nested, item, known) };
        };
        let given := single.repeated(entry.minimum, entry.maximum);
        if entry.is_guaranteed {
            whole.none *= given.none;
            whole.mean += given.mean;
        } else if entry.weight > 0.0 {
            let chance := entry.weight / total;
            pick.none += chance * given.none;
            pick.mean += chance * given.mean;
        }
    }
    let picks := pick.repeated(table.rolls_minimum, table.rolls_maximum);
    let yields: Yield = .{ none = whole.none * picks.none, mean = whole.mean + picks.mean };
    known[name] = .some(yields);
    return yields;
};

/// Of `minimum` to `maximum` tries, every count equally likely.
const Yield.repeated := fn(single: Yield, minimum: u32, maximum: u32) -> Yield {
    let counts := convert.exact(f64, maximum - minimum + 1);
    let mut none: f64 = 0.0;
    let mut power := 1.0;
    for count in 0 ..= maximum {
        if count >= minimum {
            none += power;
        }
        power *= single.none;
    }
    let tries := (convert.exact(f64, minimum) + convert.exact(f64, maximum)) / 2.0;
    return .{ none = none / counts, mean = single.mean * tries };
};

const TABLES_MISSED: u64 = 0;
const MISSES_MOST: u64 = 1;
/// What `context.live` shows of it, see `show`.
pub const MISSES: live.Kind = .{
    name = "loot misses",
    numbers = .{ .{ name = "tables missed" }, .{ name = "most misses in a row" } },
};

/// Writes the counts into `object` for `context.live`. Whoever holds the misses opens the object with `MISSES` and
/// keeps it beside the misses, never inside them, calls this on its own thread after the last change of a frame and
/// after a load, and closes the object where the misses end. One is for a player somebody watches, not for every one of
/// a crowd.
pub const misses_show := fn(misses: *Misses($Name), object: live.Object) {
    let mut tables: u64 = 0;
    let mut most: u64 = 0;
    for (_, count) in *misses {
        if *count > 0 {
            tables += 1;
        }
        most = math.max(most, *count);
    }
    context.live.set(object, TABLES_MISSED, tables);
    context.live.set(object, MISSES_MOST, most);
};
