//! How those who ask share what a program has few of: the connections of a server, the kept answers of a console. One
//! rule for all such tables:
//!
//! - One holder has no more than its bound, and past it that holder alone is refused.
//! - A full table takes the newcomer and gives up the oldest entry of whoever holds most, the newcomer counted in. So one
//!   holder, or a few, never lock the others out.
//!
//! Who counts as one holder is the caller's to say, by a name: an account, an address, a connection. 0 stands for one
//! that is not counted.
scope share;

const arena := scope "std/arena";
const hash := scope "std/hash";
const meta := scope "std/meta";
const secrets := scope "std/crypto/secret";

const Entry := struct {
    /// 0 for a place that is free.
    holder: u64 = 0;
    count: u64 = 0;
};

/// How much of one table each holder has: its entries, or their bytes. The table's lock guards it.
pub const Shares := struct {
    /// Fresh in each process, so nobody can work out two holders that are counted as one.
    key: (u64, u64);
    /// Twice the table's places, so a search ends soon.
    entries: Slice(*mut Entry);
};

pub const Shares.create := fn(
    memory: *mut arena.Arena,
    places_max: u64,
    site: meta.Location = meta.caller(),
) -> Result(Shares, union { unavailable; out_of_memory; })
requires places_max > 0
{
    let mut drawn: u64[2] = .{};
    secrets.entropy_fill(meta.bytes_mut(&mut drawn))!;
    // A power of two, so that a place is a mask of the holder and no probe divides.
    let mut slots_count: u64 = 1;
    while slots_count < places_max * 2 limit iterations 64 {
        slots_count <<= 1;
    }
    return .value(.{ key = (drawn[0], drawn[1]), entries = memory.push_slice(Entry, slots_count, site)! });
};

/// The number a holder is counted under, never 0.
pub const Shares.holder_of := fn(shares: *Shares, name: Slice(*u8)) -> u64 {
    return hash.siphash(name, shares.key) | 1;
};

/// Where the holder stands, or the free place it would take.
const Shares.place_of := fn(shares: *Shares, holder: u64) -> u64 {
    let mask := shares.entries.count - 1;
    let mut place := holder & mask;
    while shares.entries[place].holder != 0 and shares.entries[place].holder != holder
        limit iterations shares.entries.count {
            place = (place + 1) & mask;
        }
    return place;
};

pub const Shares.count := fn(shares: *Shares, holder: u64) -> u64 {
    return if holder == 0 { 0 } else { shares.entries[shares.place_of(holder)].count };
};

pub const Shares.add := fn(shares: *mut Shares, holder: u64, amount: u64 = 1) {
    if holder != 0 and amount > 0 {
        let entry := &mut shares.entries[shares.place_of(holder)];
        *entry = .{ holder, count = entry.count + amount };
    }
};

/// Takes back what `add` counted.
pub const Shares.remove := fn(shares: *mut Shares, holder: u64, amount: u64 = 1) {
    if holder == 0 or amount == 0 {
        return;
    }
    let count := shares.entries.count;
    let mask := count - 1;
    let mut hole := shares.place_of(holder);
    if shares.entries[hole].count > amount {
        shares.entries[hole].count -= amount;
        return;
    }
    shares.entries[hole] = .{};
    // Those behind it move up, so that a search still finds them without a gap.
    let mut next := (hole + 1) & mask;
    while shares.entries[next].holder != 0 limit iterations count {
        let home := shares.entries[next].holder & mask;
        let distance_now := (next -% home) & mask;
        let distance_hole := (next -% hole) & mask;
        if distance_now >= distance_hole {
            shares.entries[hole] = shares.entries[next];
            shares.entries[next] = .{};
            hole = next;
        }
        next = (next + 1) & mask;
    }
};

/// One entry of a full table that may be given up.
pub const Held := struct {
    holder: u64;
    /// The older of two goes first, in any one unit.
    since: s64;
};

/// Which of a table's `places` a newcomer takes the place of, `.none` where nothing may be given up. `held` tells what
/// stands at one, `.none` for what has to stay. `amount` is what the newcomer brings, in the unit `add` counts.
pub const Shares.given_up := fn(
    shares: *Shares,
    places: u64,
    newcomer: u64,
    $held: fn(index: u64) -> ?Held,
    amount: u64 = 1,
) -> ?u64 {
    let mut chosen: ?u64 = .none;
    let mut chosen_count: u64 = 0;
    let mut chosen_since: s64 = 0;
    for index in 0 .. places {
        let .some(known) := held(index) else {
            continue;
        };
        let own: u64 = if known.holder == newcomer and newcomer != 0 { amount } else { 0 };
        // One that is not counted stands for itself.
        let count := if known.holder == 0 { 1 } else { shares.count(known.holder) + own };
        let is_larger := count > chosen_count or (count == chosen_count and known.since < chosen_since);
        if chosen is .none or is_larger {
            chosen = .some(index);
            chosen_count = count;
            chosen_since = known.since;
        }
    }
    return chosen;
};
