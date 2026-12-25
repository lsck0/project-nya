//! Slows guessing down, per name: a few attempts are free, then each has to wait twice as long as the one before.
//!
//! ```nya
//! if let .error(.wait(left)) := throttle.admit(.login, username, now) { return refuse_until(left); }
//! // ... check the password ...
//! throttle.cleared(.login, username);
//! ```
//!
//! What is named decides whom it can hold up: a name that strangers know, as an account's, may only ever cost them more
//! work, and a wait goes to a name with something of the caller's own in it, `f"{account} {device}"`.
//!
//! An attempt counts when it is admitted, not when it fails, so a hundred requests at one moment are a hundred attempts
//! and not one. It lives in memory: a restart forgets, and two processes count apart.
scope throttle;

const error := scope "std/error";
const hash := scope "std/crypto/hash";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const secrets := scope "std/crypto/secret";
const text := scope "std/text";
const thread := scope "std/thread";
const time := scope "std/time";

const KEY_BYTES: u64 = 16;
/// Entries of one set, which is what one `admit` looks at: 320 bytes.
const WAYS: u64 = 8;
const SPACES_COUNT: u64 = meta.values(Space).count;

/// What is being attempted. A name is counted within one space, so no login under an odd username can use up another
/// person's password mails.
pub const Space := enum u8 {
    /// By the account's name and where it is tried from.
    login;
    /// By the account's name alone, from devices it does not know. Too many ask for work and never for patience.
    login_name;
    /// Proving again who one is, by the session.
    proof;
    mail;
};

pub const Options := struct {
    /// Attempts before the first wait.
    free: u32 = 3;
    first_wait: time.Duration = time.seconds(1);
    longest_wait: time.Duration = time.minutes(5);
    /// A name without an attempt for this long starts over.
    forget_after: time.Duration = time.hours(1);
    /// Names counted at one time in each space, rounded up to whole sets of `WAYS`. A name has one set, by its key, and a
    /// newcomer to a full one takes the place of the name with the fewest attempts in it. Whoever fills it with names
    /// tried again and again can so wash out one that comes in between: no wait is the last word against guessing,
    /// `risk.work_bits` and the slots of `password.Keeper` are.
    names: u64 = 1024;
};

pub const Refused := union {
    /// How long until the next attempt is looked at.
    wait: time.Duration;
};

const Entry := struct {
    key: u8[KEY_BYTES] = .{};
    attempts: u32 = 0;
    last: time.Duration = .{};
    open_from: time.Duration = .{};
};

const NAMES: u64 = 0;
const ADMITTED: u64 = 1;
const TURNED_AWAY: u64 = 2;
const EVICTED: u64 = 3;
const THROTTLE: live.Kind = .{
    name = "throttle",
    numbers = .{
        .{ name = "names", bound = .evicts },
        .{ name = "admitted" },
        .{ name = "turned away" },
        .{ name = "evicted while counting" },
    },
};

@synchronizes
pub const Throttle := struct {
    options: Options;
    key: *mut secrets.Secret(32);
    /// Sets of `WAYS` entries in each space, the names of `options` rounded up to them.
    sets: u64;
    /// The sets of each space, one after another, so none fills another's.
    entries: thread.Mutex(Slice(*mut Entry));
    object: live.Object;
};

pub const Throttle.create := fn(
    options: Options = .{},
    site: meta.Location = meta.caller(),
) -> Result(Throttle, error.Error)
requires options.names > 0 and options.first_wait > time.seconds(0) and options.longest_wait >= options.first_wait
{
    // Keyed anew by every process, so nobody can work out which names share a fate.
    let key := context.allocator.push(secrets.Secret(32), site)!;
    key.draw("throttle key", site)!;
    defer(.error) key.destroy();
    let sets := (options.names + WAYS - 1) / WAYS;
    let places := sets * WAYS * SPACES_COUNT;
    let held := context.allocator.push_slice(Entry, places, site)!;
    let entries := thread.Mutex.create(Slice(*mut Entry), held, .{ name = "throttle" }, site)!;
    let object := context.live.open(&THROTTLE, "throttle", site);
    context.live.capacity_set(object, NAMES, places);
    return Throttle.{ options, key, sets, entries, object };
};

#resource.Release
pub const Throttle.destroy := fn(throttle: *mut Throttle) {
    throttle.entries.destroy();
    throttle.key.destroy();
    context.live.close(throttle.object);
};

/// Counts an attempt, or says how long to wait; one that has to wait is not counted. ASCII case does not matter in
/// `name`.
pub const Throttle.admit := fn(throttle: *Throttle, space: Space, name: String) -> Result(void, Refused) {
    let key := throttle.key_of(space, name);
    let now := context.clock.monotonic();
    let mut wait: time.Duration = .{};
    throttle.entries.locked(
        fn[throttle, space, key, now, mut wait](entries) {
            let entry := throttle.entry_of(throttle.of_space(*entries, space), &key, now);
            if entry.open_from > now {
                wait = entry.open_from - now;
                return;
            }
            entry.attempts = math.add_saturate(entry.attempts, 1);
            entry.last = now;
            entry.open_from = now + throttle.wait_after(entry.attempts);
        },
    );
    if wait > time.seconds(0) {
        context.live.add(throttle.object, TURNED_AWAY);
        log.count("accounts.throttle.refused", 1);
        log.info("attempts come too fast", .{ space, wait });
        return .error(.wait(wait));
    }
    if live.IS_MEASURING {
        context.live.add(throttle.object, ADMITTED);
    }
};

/// Forgets the name's attempts, after the right secret or an administrator's word.
pub const Throttle.cleared := fn(throttle: *Throttle, space: Space, name: String) {
    let key := throttle.key_of(space, name);
    throttle.entries.locked(
        fn[throttle, space, key](entries) {
            let set := throttle.set_of(throttle.of_space(*entries, space), &key);
            for entry in set {
                if entry.attempts > 0 and entry.key == key {
                    *entry = .{};
                    context.live.subtract(throttle.object, NAMES);
                    return;
                }
            }
        },
    );
};

const Throttle.of_space := fn(throttle: *Throttle, entries: Slice(*mut Entry), space: Space) -> Slice(*mut Entry) {
    let places := throttle.sets * WAYS;
    let start := u64.(meta.enum_value(space)) * places;
    return entries[start .. start + places];
};

/// The few places a name's key may take.
const Throttle.set_of := fn(throttle: *Throttle, entries: Slice(*mut Entry), key: *u8[KEY_BYTES]) -> Slice(*mut Entry) {
    let bytes := *key;
    let mut word: u64 = 0;
    for byte in bytes[0 .. 8] {
        word = (word << 8) | *byte;
    }
    let start := (word % throttle.sets) * WAYS;
    return entries[start .. start + WAYS];
};

/// The name's entry, a free one, or that of the name with the fewest attempts in its set, the oldest among equals.
/// Entries of the set that were not used for `forget_after` start over, and no others are looked at.
const Throttle.entry_of := fn(
    throttle: *Throttle,
    entries: Slice(*mut Entry),
    key: *u8[KEY_BYTES],
    now: time.Duration,
) -> *mut Entry {
    let set := throttle.set_of(entries, key);
    let mut chosen := &mut set[0];
    for entry in set {
        if entry.attempts > 0 and now - entry.last > throttle.options.forget_after {
            *entry = .{};
            context.live.subtract(throttle.object, NAMES);
        }
        if entry.attempts > 0 and entry.key == *key {
            return entry;
        }
        let is_older := entry.attempts == chosen.attempts and entry.last < chosen.last;
        if entry.attempts < chosen.attempts or is_older {
            chosen = entry;
        }
    }
    if chosen.attempts == 0 {
        context.live.add(throttle.object, NAMES);
    } else {
        context.live.add(throttle.object, EVICTED);
        log.count("accounts.throttle.evicted", 1);
    }
    *chosen = .{ key = *key };
    return chosen;
};

const Throttle.wait_after := fn(throttle: *Throttle, attempts: u32) -> time.Duration {
    let mut wait: time.Duration = .{};
    let doublings := attempts - math.min(attempts, throttle.options.free);
    for step in 0 .. math.min(doublings, 63) {
        if wait >= throttle.options.longest_wait {
            break;
        }
        wait = if step == 0 { throttle.options.first_wait } else { wait + math.min(
            wait,
            throttle.options.longest_wait,
        ) };
    }
    return math.min(wait, throttle.options.longest_wait);
};

const Throttle.key_of := fn(throttle: *Throttle, space: Space, name: String) -> u8[KEY_BYTES] {
    // Its length is no secret and names past the longest one an account can have name nobody, so the first bytes do.
    let mut message: u8[1 + NAME_BYTES_MAX] = .{};
    message[0] = meta.enum_value(space);
    let count := math.min(name.count, NAME_BYTES_MAX);
    for index in 0 .. count {
        message[1 + index] = text.to_ascii_lower(name.bytes()[index]);
    }
    return hash.blake2b_code(KEY_BYTES, throttle.key.view(), message[0 .. 1 + count]).bytes;
};

const NAME_BYTES_MAX: u64 = 256;
