//! How the clients of a server share what it has few of: connections, websockets, streams that wait for their client,
//! counted windows, kept answers. One rule for all of them:
//!
//! - One client holds no more than its bound, and past it that client alone is refused or loses its own oldest.
//! - A full table gives up the oldest entry of whoever holds most, the newcomer counted in. So one client, or a few,
//!   never lock the others out.
//! - Where giving one up breaks what somebody uses, a websocket or a request under way, `Reason` says who loses one:
//!   strangers before accounts, a client or a network that has more than the newcomer's, and past `GRACE` whoever only
//!   holds its place. Where there is none of these the newcomer is refused, since it would only trade places.
//!
//! A client is an account where one is known. Otherwise it is an address, `net.Host.customer`: one of IPv4, or the /64 of
//! an IPv6 one, since whoever has one address of a /64 has all of them. Many people may share an address, so its bound is
//! the larger one. Behind a trusted proxy it is whom the proxy names, and nobody where it names none.
scope share;

const arena := scope "std/arena";
const hash := scope "std/hash";
const meta := scope "std/meta";
const net := scope "std/net";
const secrets := scope "std/crypto/secret";
const time := scope "std/time";

/// This machine itself, which is bound by nothing here: a test, a tool, a tunnel. A proxy that runs here is named in
/// `ServerOptions.trusted_proxies`, and then its clients are counted and not it.
pub const is_loopback := fn(host: net.Host) -> b8 {
    return switch host.customer() {
        case .v4(octets): { octets[0] == 127 };
        case .v6(_): { host == net.Host.loopback_v6 };
    };
};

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
    return .value(.{ key = (drawn[0], drawn[1]), entries = memory.push_slice(Entry, places_max * 2, site)! });
};

/// The number a holder is counted under, never 0.
pub const Shares.holder_of := fn(shares: *Shares, name: Slice(*u8)) -> u64 {
    return hash.siphash(name, shares.key) | 1;
};

/// Where the holder stands, or the free place it would take.
const Shares.place_of := fn(shares: *Shares, holder: u64) -> u64 {
    let mut place := holder % shares.entries.count;
    while shares.entries[place].holder != 0 and shares.entries[place].holder != holder
        limit iterations shares.entries.count {
            place = (place + 1) % shares.entries.count;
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
    let mut hole := shares.place_of(holder);
    if shares.entries[hole].count > amount {
        shares.entries[hole].count -= amount;
        return;
    }
    shares.entries[hole] = .{};
    // Those behind it move up, so that a search still finds them without a gap.
    let mut next := (hole + 1) % count;
    while shares.entries[next].holder != 0 limit iterations count {
        let home := shares.entries[next].holder % count;
        let distance_now := (next + count - home) % count;
        let distance_hole := (next + count - hole) % count;
        if distance_now >= distance_hole {
            shares.entries[hole] = shares.entries[next];
            shares.entries[next] = .{};
            hole = next;
        }
        next = (next + 1) % count;
    }
};

/// One entry of a full table that may be given up.
pub const Held := struct {
    holder: u64;
    /// The older of two goes first, in any one unit.
    since: s64;
};

/// Which of a table's `places` a newcomer takes the place of, `.none` where nothing may be given up. `held` tells what
/// stands at one, `.none` for what has to stay.
pub const Shares.given_up := fn(shares: *Shares, places: u64, newcomer: u64, $held: fn(index: u64) -> ?Held) -> ?u64 {
    let mut chosen: ?u64 = .none;
    let mut chosen_count: u64 = 0;
    let mut chosen_since: s64 = 0;
    for index in 0 .. places {
        let .some(known) := held(index) else {
            continue;
        };
        let own: u64 = if known.holder == newcomer and newcomer != 0 { 1 } else { 0 };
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

// Who gives way where it hurts.

/// How long a place may be held without progress before it can go to somebody else.
pub const GRACE: time.Duration = time.seconds(10);

/// An account, or a stranger by address.
pub const Holder := struct {
    /// As `Shares` counts, 0 for one that is not counted.
    number: u64 = 0;
    /// The number of a stranger's network: the /48 of an IPv6 address, of which one customer may have every /64, or the
    /// IPv4 address itself.
    network: u64 = 0;
    is_account: b8 = false;
};

/// How many entries of one table each client and each network has. The table's lock guards it.
pub const Clients := struct {
    each: Shares;
    networks: Shares;
};

pub const Clients.create := fn(
    memory: *mut arena.Arena,
    places_max: u64,
    site: meta.Location = meta.caller(),
) -> Result(Clients, union { unavailable; out_of_memory; })
requires places_max > 0
{
    let each := Shares.create(memory, places_max, site)!;
    let networks := Shares.create(memory, places_max, site)!;
    return .value(.{ each, networks });
};

/// The holder that `host` is. Loopback and nobody are not counted.
pub const Clients.holder_at := fn(clients: *Clients, host: ?net.Host) -> Holder {
    let .some(known) := host else {
        return .{};
    };
    if is_loopback(known) {
        return .{};
    }
    let address := known.customer();
    return .{
        number = clients.each.holder_of(f"{address}".bytes()),
        network = clients.networks.holder_of(f"{network_of(address)}".bytes()),
    };
};

/// The holder that the account `subject` is, or `host` where that is "".
pub const Clients.holder_for := fn(clients: *Clients, subject: String, host: ?net.Host) -> Holder {
    if subject == "" {
        return clients.holder_at(host);
    }
    return .{ number = clients.each.holder_of(f"account {subject}".bytes()), is_account = true };
};

const network_of := fn(address: net.Host) -> net.Host {
    return switch address {
        case .v4(_): { address };
        case .v6(found): {
            let mut bytes := found.bytes;
            bytes[6] = 0;
            bytes[7] = 0;
            .v6(.{ bytes, zone = found.zone })
        };
    };
};

pub const Clients.count := fn(clients: *Clients, holder: Holder) -> u64 {
    return clients.each.count(holder.number);
};

pub const Clients.add := fn(clients: *mut Clients, holder: Holder) {
    clients.each.add(holder.number);
    clients.networks.add(holder.network);
};

pub const Clients.remove := fn(clients: *mut Clients, holder: Holder) {
    clients.each.remove(holder.number);
    clients.networks.remove(holder.network);
};

/// Why an entry goes to a newcomer. The last that holds of any entry decides, and no stranger ever gets what an account
/// uses.
pub const Reason := enum u8 {
    /// An account has more than the newcomer, another account, would.
    account_has_more = 1;
    /// It is past `GRACE` and makes no progress.
    stalled = 2;
    /// A stranger has it and the newcomer is an account.
    stranger = 3;
    /// A stranger's network has more than the newcomer's would.
    network_has_more = 4;
    /// A stranger has more than the newcomer would.
    client_has_more = 5;
};

/// One entry of a full table that is in use.
pub const Used := struct {
    holder: Holder;
    /// The older of two goes first, in any one unit.
    since: s64;
    is_stalled: b8;
};

pub const GivenUp := struct {
    index: u64;
    reason: Reason;
};

/// Which of a table's `places` a newcomer takes the place of, `.none` where nobody gives way. `used` tells what stands
/// at one, `.none` for what has to stay.
pub const Clients.given_up := fn(
    clients: *Clients,
    places: u64,
    newcomer: Holder,
    $used: fn(index: u64) -> ?Used,
) -> ?GivenUp {
    let wanting := Newcomer.{
        holder = newcomer,
        count = clients.count(newcomer),
        network_count = clients.networks.count(newcomer.network),
    };
    let mut chosen: ?GivenUp = .none;
    let mut chosen_count: u64 = 0;
    let mut chosen_since: s64 = 0;
    for index in 0 .. places {
        let .some(known) := used(index) else {
            continue;
        };
        let .some((reason, count)) := clients.reason_of(&wanting, &known) else {
            continue;
        };
        let is_chosen := switch chosen {
            case .none: { true };
            case .some(before): {
                if reason != before.reason {
                    meta.enum_value(reason) > meta.enum_value(before.reason)
                } else if count != chosen_count {
                    count > chosen_count
                } else {
                    known.since < chosen_since
                }
            };
        };
        if is_chosen {
            chosen = .some(.{ index, reason });
            chosen_count = count;
            chosen_since = known.since;
        }
    }
    return chosen;
};

/// What is asked of the table by whom: the newcomer and how much of it the newcomer and its network already have, counted
/// once for all the entries that are weighed.
const Newcomer := struct {
    holder: Holder;
    count: u64;
    network_count: u64;
};

/// Why `used` may go to `newcomer`, and what ranks it among those that go for the same reason, the highest first.
const Clients.reason_of := fn(clients: *Clients, newcomer: *Newcomer, used: *Used) -> ?(Reason, u64) {
    let holder := used.holder;
    let count := clients.count(holder);
    let has_more := count > newcomer.count + 1;
    if not holder.is_account {
        let network_count := clients.networks.count(holder.network);
        if has_more {
            return .some((.client_has_more, count));
        }
        if network_count > newcomer.network_count + 1 {
            return .some((.network_has_more, network_count));
        }
        if newcomer.holder.is_account {
            return .some((.stranger, 0));
        }
    }
    if used.is_stalled {
        return .some((.stalled, if holder.is_account { 0 } else { 1 }));
    }
    return if holder.is_account and newcomer.holder.is_account and has_more {
        .some((.account_has_more, count))
    } else {
        .none
    };
};

/// How often one kind of trouble that a client can cause at will is logged.
const NOTICE_EVERY: time.Duration = time.seconds(10);

/// Lets one line in `NOTICE_EVERY` through, so that nobody floods the log. The counters tell of each. Whoever owns it
/// guards it.
pub const Notice := struct {
    last: ?time.Duration = .none;
    unsaid: u64 = 0;
};

/// `.some` where the line is due, with how many went unsaid since the last one.
pub const Notice.take := fn(notice: *mut Notice) -> ?u64 {
    let now := context.clock.elapsed();
    if notice.last.map(fn[now](last) now - last < NOTICE_EVERY).or(false) {
        notice.unsaid += 1;
        return .none;
    }
    let unsaid := notice.unsaid;
    *notice = .{ last = .some(now) };
    return .some(unsaid);
};
