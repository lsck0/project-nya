//! How much a login looks like an attack: what an address and an account went through in the last day, weighed into one
//! answer with its reasons.
//!
//! A wrong password is refused whatever the history. A right one from a strange device owes a second factor, or a code
//! mailed to the owner when much else speaks against it and there is no factor to ask for. A busy address, and a name
//! many have failed on, pay with work before any password is hashed.
//!
//! Strangers can raise every count here against a name they know. So nothing a count says refuses a right password: it
//! costs work, a mail step or a second factor, and a device the account knows pays none of it.
scope risk;

const convert := scope "std/convert";
const error := scope "std/error";
const flags := scope "std/flags";
const hash := scope "std/crypto/hash";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const moment := scope "std/accounts/internal/moment";
const secrets := scope "std/crypto/secret";
const text := scope "std/text";
const thread := scope "std/thread";
const time := scope "std/time";
const work := scope "std/accounts/work";

/// Counts are kept by the hour over a day.
const HOURS: u64 = 24;
const HOUR_SECONDS: u64 = 3600;
const WINDOW_SECONDS: u64 = HOURS * HOUR_SECONDS;

const ENTRIES: u64 = 4096;
/// Places a key may take, so that a flood pushes out little beside itself.
const WAYS: u64 = 8;
const SETS: u64 = ENTRIES / WAYS;

/// Different names one address failed on, or addresses that failed on one account, that an entry tells apart.
pub const DIFFERENT_MAX: u32 = 16;

/// So the sum of every weight stays far inside its type.
const POINTS_MAX: u32 = 1000;

const NAME_BYTES_MAX: u64 = 256;

pub const Reason := enum u8 {
    new_device;
    new_network;
    /// The address fails on many names, or often: a list of stolen passwords.
    address_hot;
    /// Many addresses fail on the account.
    account_hot;
    /// The slow guesser who stays below the throttle.
    account_failures;
    /// Many attempts after a long quiet.
    burst;
    password_common;
};

pub const Reasons := flags.flags(Reason);

pub const Verdict := enum u8 {
    allow;
    /// Solve a puzzle first. Only before a password is hashed.
    work;
    /// Let in with a second factor.
    second_factor;
    /// Let in with a code that was mailed to the owner.
    mail;
    refuse;
};

pub const Policy := struct {
    /// Names one address may fail on before it is hot, at most `DIFFERENT_MAX`, and failures.
    address_names: u32 = 5;
    address_failures: u32 = 20;
    /// Addresses that may fail on one account, at most `DIFFERENT_MAX`, and failures.
    account_addresses: u32 = 5;
    account_failures: u32 = 10;
    /// This many attempts on an account that saw none for `quiet` before them.
    burst_attempts: u32 = 5;
    quiet: time.Duration = time.hours(30 * 24);

    points_new_device: u32 = 30;
    points_new_network: u32 = 10;
    points_address_hot: u32 = 40;
    points_account_hot: u32 = 40;
    points_account_failures: u32 = 50;
    points_burst: u32 = 20;
    points_password_common: u32 = 30;

    /// Points from which a right password owes a second factor, and from which an account without one has a code
    /// mailed.
    second_factor_from: u32 = 30;
    mail_from: u32 = 80;
    /// Of a puzzle at the first failures that ask for one. Each doubling of them adds a bit, up to `work_bits_max`,
    /// which the owner's own phone has to solve too when others guess at their name. `work.BITS_MAX` at most.
    work_bits: u32 = work.BITS_DEFAULT;
    work_bits_max: u32 = work.BITS_GROWN_MAX;
    /// Failures at one name within a day of which its owner hears, once a day.
    failures_told: u32 = 100;
};

pub const Policy.is_valid := fn(policy: *Policy) -> b8 {
    let weights: u32[7] = .{
        policy.points_new_device,
        policy.points_new_network,
        policy.points_address_hot,
        policy.points_account_hot,
        policy.points_account_failures,
        policy.points_burst,
        policy.points_password_common,
    };
    for weight in weights {
        if *weight > POINTS_MAX {
            return false;
        }
    }
    let can_fire := policy.address_names >= 1 and policy.address_names <= DIFFERENT_MAX and policy.address_failures >= 1 and
        policy.account_addresses >= 1 and policy.account_addresses <= DIFFERENT_MAX and policy.account_failures >= 1 and
        policy.burst_attempts >= 1 and policy.quiet > time.seconds(0);
    let is_ordered := policy.second_factor_from >= 1 and policy.second_factor_from <= policy.mail_from;
    return can_fire and is_ordered and policy.work_bits >= 1 and policy.work_bits <= policy.work_bits_max and
        policy.work_bits_max <= work.BITS_MAX and policy.failures_told >= 1;
};

/// What one side, an address or an account, went through inside the window.
pub const Counts := struct {
    attempts: u32 = 0;
    failures: u32 = 0;
    different: u32 = 0;
    /// How long nothing had come before the present run of attempts.
    quiet: time.Duration = .{};
};

/// What is on record about the login being weighed. `account` is counted by the name as typed, and the rest stays empty
/// for a name that names nobody.
pub const History := struct {
    address: Counts = .{};
    account: Counts = .{};
    /// Whether the account has had a login. Without one nothing can be new.
    has_logged_in: b8 = false;
    is_device_known: b8 = false;
    is_network_known: b8 = false;
    has_second_factor: b8 = false;
    is_password_common: b8 = false;
};

pub const Score := struct {
    verdict: Verdict;
    reasons: Reasons;
    points: u32 = 0;
};

const is_address_hot := fn(policy: *Policy, address: *Counts) -> b8 {
    return address.different >= policy.address_names or address.failures >= policy.address_failures;
};

const is_guessed_at := fn(policy: *Policy, account: *Counts) -> b8 {
    return account.different >= policy.account_addresses or account.failures >= policy.account_failures;
};

/// Before the password is looked at: a hot address and a name many have failed on cost work, unless the account knows
/// the device, which no list of stolen passwords brings along. It goes by the name as typed, so a name nobody has is
/// answered alike.
pub const gate := fn(policy: *Policy, history: *History, has_worked: b8) -> Score
requires policy.is_valid()
{
    let mut score := Score.{ verdict = .allow, reasons = .{} };
    if history.is_device_known or has_worked {
        return score;
    }
    score.note(.address_hot, is_address_hot(policy, &history.address), 0);
    score.note(.account_hot, is_guessed_at(policy, &history.account), 0);
    if score.reasons != Reasons.{} {
        score.verdict = .work;
    }
    return score;
};

/// How much a puzzle asks for now, by the failures of the name and of the address, whichever says more. A guess gets
/// dearer the longer it goes on. The bound is for the owner; against many machines it is the few slots for strangers in
/// `password.Keeper` that count.
pub const work_bits := fn(policy: *Policy, history: *History) -> u32
requires policy.is_valid()
{
    let of_name := history.account.failures / policy.account_failures;
    let of_address := history.address.failures / policy.address_failures;
    let mut times := math.max(of_name, of_address);
    let mut bits := policy.work_bits;
    while times > 1 and bits < policy.work_bits_max limit none {
        times /= 2;
        bits += 1;
    }
    return bits;
};

/// After a failure. True for every `failures_told`th alone, since asking costs a look at the table.
pub const is_worth_telling := fn(policy: *Policy, of_account: *Counts) -> b8
requires policy.is_valid()
{
    return of_account.failures > 0 and of_account.failures % policy.failures_told == 0;
};

/// After it was right.
pub const weigh := fn(policy: *Policy, history: *History) -> Score
requires policy.is_valid()
{
    let mut score := Score.{ verdict = .allow, reasons = .{} };
    let is_known := history.has_logged_in;
    let account := &history.account;
    score.note(.new_device, is_known and not history.is_device_known, policy.points_new_device);
    score.note(.new_network, is_known and not history.is_network_known, policy.points_new_network);
    score.note(.address_hot, is_address_hot(policy, &history.address), policy.points_address_hot);
    score.note(.account_hot, account.different >= policy.account_addresses, policy.points_account_hot);
    score.note(.account_failures, account.failures >= policy.account_failures, policy.points_account_failures);
    let is_burst := account.quiet >= policy.quiet and account.attempts >= policy.burst_attempts;
    score.note(.burst, is_burst, policy.points_burst);
    score.note(.password_common, history.is_password_common, policy.points_password_common);
    // Whoever has a factor is asked for it: it proves what a score only guesses.
    if history.has_second_factor {
        score.verdict = if score.points >= policy.second_factor_from { .second_factor } else { .allow };
    } else if score.points >= policy.mail_from and not history.is_device_known {
        score.verdict = .mail;
    }
    return score;
};

const Score.note := fn(score: *mut Score, reason: Reason, does_apply: b8, points: u32) {
    if does_apply {
        score.reasons = score.reasons.with(reason);
        score.points += points;
    }
};

const Entry := struct {
    last: u64 = 0;
    run_started: u64 = 0;
    run_quiet: u64 = 0;
    /// Each slot's hour since 1970 plus one, 0 where it holds nothing.
    hours: u32[HOURS] = .{};
    attempts: u16[HOURS] = .{};
    failures: u16[HOURS] = .{};
    /// Who failed here, and in which hour last.
    marks: u32[DIFFERENT_MAX] = .{};
    mark_hours: u32[DIFFERENT_MAX] = .{};
};

const Side := enum u8 {
    address;
    account;
};

/// The keys are apart from the entries they name, so that the eight ways of a set are found in one cache line and only
/// the entry that matches is read. A key of 0 is a free entry.
const Tables := struct {
    address_keys: Slice(*mut u64);
    account_keys: Slice(*mut u64);
    addresses: Slice(*mut Entry);
    accounts: Slice(*mut Entry);
};

const ADDRESSES: u64 = 0;
const ACCOUNTS: u64 = 1;
const EVICTED: u64 = 2;
const WATCH: live.Kind = .{
    name = "login watch",
    numbers = .{
        .{ name = "addresses", bound = .evicts },
        .{ name = "accounts", bound = .evicts },
        .{ name = "evicted while counting" },
    },
};

/// The counts, in memory: a restart forgets them, and what is stored of each attempt stays.
@synchronizes
pub const Watch := struct {
    key: *mut secrets.Secret(32);
    tables: thread.Mutex(Tables);
    object: live.Object;
};

pub const Watch.create := fn(site: meta.Location = meta.caller()) -> Result(Watch, error.Error) {
    let key := context.allocator.push(secrets.Secret(32), site)!;
    key.draw("login watch key", site)!;
    defer(.error) key.destroy();
    let address_keys := context.allocator.push_slice(u64, ENTRIES, site)!;
    let account_keys := context.allocator.push_slice(u64, ENTRIES, site)!;
    let addresses := context.allocator.push_slice(Entry, ENTRIES, site)!;
    let accounts := context.allocator.push_slice(Entry, ENTRIES, site)!;
    let tables := thread.Mutex.create(
        Tables,
        .{ address_keys, account_keys, addresses, accounts },
        .{ name = "login watch" },
        site,
    )!;
    let object := context.live.open(&WATCH, "logins", site);
    context.live.capacity_set(object, ADDRESSES, ENTRIES);
    context.live.capacity_set(object, ACCOUNTS, ENTRIES);
    return Watch.{ key, tables, object };
};

#resource.Release
pub const Watch.destroy := fn(watch: *mut Watch) {
    watch.tables.destroy();
    watch.key.destroy();
    context.live.close(watch.object);
};

/// Both sides as they stand, for an attempt that is not counted yet.
pub const Watch.counts := fn(watch: *Watch, address: String, name: String, now: time.Instant) -> (Counts, Counts) {
    let address_key := watch.key_of(.address, address);
    let name_key := watch.key_of(.account, name);
    let seconds := moment.seconds(now);
    let mut of_address: Counts = .{};
    let mut of_account: Counts = .{};
    watch.tables.locked(
        fn[watch, address_key, name_key, seconds, mut of_address, mut of_account](tables) {
            if let .some(place) := watch.entry_find(tables, .address, address_key) {
                of_address = place.entry.counts(seconds);
            }
            if let .some(place) := watch.entry_find(tables, .account, name_key) {
                of_account = place.entry.counts(seconds);
            }
        },
    );
    return (of_address, of_account);
};

/// A number that stands for the name while this process runs, and tells nobody outside which names share one.
pub const Watch.name_key := fn(watch: *Watch, name: String) -> u64 {
    return watch.key_of(.account, name);
};

pub const Attempt := struct {
    /// What counts as one client: a whole network where one caller holds many addresses.
    address: String;
    /// As typed, whether or not somebody has it.
    name: String;
    has_failed: b8;
    /// When the account was last tried, from its stored attempts, which outlive a restart.
    last_stored: ?time.Instant = .none;
};

/// Counts the attempt on both sides and gives both counts, the attempt among them.
pub const Watch.count := fn(watch: *Watch, attempt: Attempt, now: time.Instant) -> (Counts, Counts) {
    let address_key := watch.key_of(.address, attempt.address);
    let name_key := watch.key_of(.account, attempt.name);
    let name_mark := convert.truncate(u32, name_key) | 1;
    let address_mark := convert.truncate(u32, address_key) | 1;
    let last := if let .some(stored) := attempt.last_stored { moment.seconds(stored) } else { 0 };
    let has_failed := attempt.has_failed;
    let seconds := moment.seconds(now);
    let mut of_address: Counts = .{};
    let mut of_account: Counts = .{};
    watch.tables.locked(
        fn[
            watch,
            has_failed,
            last,
            address_key,
            name_key,
            name_mark,
            address_mark,
            seconds,
            mut of_address,
            mut of_account,
        ](tables) {
            of_address = watch.side_count(tables, .address, address_key, name_mark, has_failed, 0, seconds);
            of_account = watch.side_count(tables, .account, name_key, address_mark, has_failed, last, seconds);
        },
    );
    return (of_address, of_account);
};

/// Forgets what counts against a name, on an administrator's word.
pub const Watch.clear := fn(watch: *Watch, name: String) {
    let key := watch.key_of(.account, name);
    watch.tables.locked(
        fn[watch, key](tables) {
            if let .some(place) := watch.entry_find(tables, .account, key) {
                *place.entry = .{};
                *place.key = 0;
                context.live.subtract(watch.object, ACCOUNTS);
            }
        },
    );
};

/// Entries one `sweep` looks at under one hold of the lock, so that counting waits for a slice and not for the tables.
const SWEEP_SLICE: u64 = 256;

/// Frees what a whole window passed over. Nothing is wrong without it, since an old entry gives way by itself.
pub const Watch.sweep := fn(watch: *Watch, now: time.Instant) {
    let seconds := moment.seconds(now);
    for first in 0 .. ENTRIES / SWEEP_SLICE {
        watch.tables.locked(
            fn[watch, seconds, first](tables) {
                for index in first * SWEEP_SLICE .. (first + 1) * SWEEP_SLICE {
                    let address := &mut tables.addresses[index];
                    if tables.address_keys[index] != 0 and address.last + WINDOW_SECONDS <= seconds {
                        *address = .{};
                        tables.address_keys[index] = 0;
                        context.live.subtract(watch.object, ADDRESSES);
                    }
                    let account := &mut tables.accounts[index];
                    if tables.account_keys[index] != 0 and account.last + WINDOW_SECONDS <= seconds {
                        *account = .{};
                        tables.account_keys[index] = 0;
                        context.live.subtract(watch.object, ACCOUNTS);
                    }
                }
            },
        );
    }
};

const Watch.side_count := fn(
    watch: *Watch,
    tables: *mut Tables,
    side: Side,
    key: u64,
    mark: u32,
    has_failed: b8,
    last_stored: u64,
    now: u64,
) -> Counts {
    let entry := watch.entry_of(tables, side, key, now);
    let is_fresh := entry.last == 0;
    let before := if is_fresh { last_stored } else { entry.last };
    let gap := if before != 0 and now > before { now - before } else { 0 };
    if is_fresh or gap >= WINDOW_SECONDS {
        entry.run_started = now;
        entry.run_quiet = gap;
    } else if now >= entry.run_started + WINDOW_SECONDS {
        entry.run_quiet = 0;
    }
    entry.last = now;

    let hour := hour_of(now);
    let slot := hour % HOURS;
    if entry.hours[slot] != hour {
        entry.hours[slot] = hour;
        entry.attempts[slot] = 0;
        entry.failures[slot] = 0;
    }
    entry.attempts[slot] = math.add_saturate(entry.attempts[slot], 1);
    if has_failed {
        entry.failures[slot] = math.add_saturate(entry.failures[slot], 1);
        entry.mark_add(mark, hour);
    }
    return entry.counts(now);
};

/// The oldest mark gives way when every slot holds another.
const Entry.mark_add := fn(entry: *mut Entry, mark: u32, hour: u32) {
    let mut chosen: u64 = 0;
    for index in 0 .. DIFFERENT_MAX {
        if entry.marks[index] == mark or entry.marks[index] == 0 {
            chosen = index;
            break;
        }
        if entry.mark_hours[index] < entry.mark_hours[chosen] {
            chosen = index;
        }
    }
    entry.marks[chosen] = mark;
    entry.mark_hours[chosen] = hour;
};

const Entry.counts := fn(entry: *Entry, now: u64) -> Counts {
    let hour := hour_of(now);
    let mut counts := Counts.{ quiet = time.seconds(convert.exact(s64, entry.run_quiet)) };
    for index in 0 .. HOURS {
        if is_recent(entry.hours[index], hour) {
            counts.attempts += entry.attempts[index];
            counts.failures += entry.failures[index];
        }
    }
    for index in 0 .. DIFFERENT_MAX {
        if entry.marks[index] != 0 and is_recent(entry.mark_hours[index], hour) {
            counts.different += 1;
        }
    }
    return counts;
};

/// What `counts` says of failures, without the rest: all a choice of the entry to give way asks.
const Entry.failures_recent := fn(entry: *Entry, now: u64) -> u32 {
    let hour := hour_of(now);
    let mut failures: u32 = 0;
    for index in 0 .. HOURS {
        if is_recent(entry.hours[index], hour) {
            failures += entry.failures[index];
        }
    }
    return failures;
};

const hour_of := fn(seconds: u64) -> u32 {
    return convert.exact(u32, seconds / HOUR_SECONDS + 1);
};

const is_recent := fn(stamp: u32, hour: u32) -> b8 {
    return stamp != 0 and stamp + HOURS > hour;
};

/// The few places a key may take: its keys, and the entries they name.
const Set := struct {
    keys: Slice(*mut u64);
    entries: Slice(*mut Entry);
};

const set_of := fn(tables: *mut Tables, side: Side, key: u64) -> Set {
    let keys := if side == .address { tables.address_keys } else { tables.account_keys };
    let entries := if side == .address { tables.addresses } else { tables.accounts };
    let start := (key % SETS) * WAYS;
    return Set.{ keys = keys[start .. start + WAYS], entries = entries[start .. start + WAYS] };
};

/// An entry with the key that stands for it.
const Place := struct {
    key: *mut u64;
    entry: *mut Entry;
};

const Watch.entry_find := fn(_: *Watch, tables: *mut Tables, side: Side, key: u64) -> ?Place {
    let set := set_of(tables, side, key);
    for way in 0 .. WAYS {
        if set.keys[way] == key {
            return .some(Place.{ key = &mut set.keys[way], entry = &mut set.entries[way] });
        }
    }
    return .none;
};

/// The key's entry, made where it has none. In a full set the one with the fewest failures gives way, the oldest among
/// equals: a newcomer reads as unknown and never as hot, and a flood of fresh names does not wash out one that is
/// guessed at. A free way has no failures and is read from its key alone.
const Watch.entry_of := fn(watch: *Watch, tables: *mut Tables, side: Side, key: u64, now: u64) -> *mut Entry {
    if let .some(place) := watch.entry_find(tables, side, key) {
        return place.entry;
    }
    let set := set_of(tables, side, key);
    let mut chosen: u64 = 0;
    let mut chosen_failures: u32 = if set.keys[0] == 0 { 0 } else { set.entries[0].failures_recent(now) };
    for way in 1 .. WAYS {
        let failures: u32 = if set.keys[way] == 0 { 0 } else { set.entries[way].failures_recent(now) };
        if failures < chosen_failures or (failures == chosen_failures and set.entries[way].last < set.entries[
            chosen
        ].last) {
            chosen = way;
            chosen_failures = failures;
        }
    }
    let entry := &mut set.entries[chosen];
    if set.keys[chosen] == 0 {
        context.live.add(watch.object, if side == .address { ADDRESSES } else { ACCOUNTS });
    } else if entry.last + WINDOW_SECONDS > now {
        context.live.add(watch.object, EVICTED);
        log.count("accounts.watch.evicted", 1);
    }
    *entry = .{};
    set.keys[chosen] = key;
    return entry;
};

const Watch.key_of := fn(watch: *Watch, side: Side, value: String) -> u64 {
    let mut message: u8[1 + NAME_BYTES_MAX] = .{};
    message[0] = meta.enum_value(side);
    let count := math.min(value.count, NAME_BYTES_MAX);
    for index in 0 .. count {
        message[1 + index] = text.to_ascii_lower(value.bytes()[index]);
    }
    let mut key: u64 = 0;
    for byte in hash.blake2b_code(8, watch.key.view(), message[0 .. 1 + count]).bytes {
        key = (key << 8) | *byte;
    }
    return math.max(key, 1);
};
