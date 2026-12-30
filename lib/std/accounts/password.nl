//! Passwords as accounts keep them: Argon2id under a pepper, a secret no database holds, so a stolen table alone cannot
//! be guessed at.
//!
//! ```nya
//! let keeper := password.Keeper.create(.{ secret = storage_secret })!;
//! let stored := keeper.store(typed, .known(account), memory)!;
//! switch keeper.check(typed, .some(stored), .stranger(name_key), memory)! {
//!     case .right(proven): { if proven.is_outdated() { store_again(typed); } };
//!     case .wrong: { };
//! }
//! ```
//!
//! `check` hashes once whatever it is given, no stored password and a password too long included, so its time never
//! says that an account does not exist. One thing shows: after `COST` of `std/crypto/password` was raised, a row of the
//! older cost takes another time than a name nobody has, until its account's next login stores it anew. A new secret
//! shows nothing, since the cost stays.
scope password;

const arena := scope "std/arena";
const argon2id := scope "std/crypto/password";
const error := scope "std/error";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const secrets := scope "std/crypto/secret";
const .{ secret } := scope "std/text";
const thread := scope "std/thread";
const time := scope "std/time";

pub const BYTES_MIN: u64 = 12;
/// Past what anyone types, and short enough that nobody makes the server read a book per guess.
pub const BYTES_MAX: u64 = 1024;
pub const SECRET_BYTES_MIN: u64 = argon2id.PEPPER_SOURCE_BYTES_MIN;

const RUNNING: u64 = 0;
const CHECKED: u64 = 1;
const WRONG: u64 = 2;
const STORED: u64 = 3;
const BUSY: u64 = 4;
const KEEPER: live.Kind = .{
    name = "password keeper",
    numbers = .{
        .{ name = "running", bound = .refuses },
        .{ name = "checked" },
        .{ name = "wrong" },
        .{ name = "stored" },
        .{ name = "turned away" },
    },
};

/// A password as a person typed it. A request's body may hold one: its length is judged by `store` and never by
/// `check`, which would tell a guesser how long passwords are.
#secret
@not(Equatable)
@not(Hashable)
@not(Formattable)
pub const Typed := distinct String;

/// What an account's row holds.
pub const Stored := argon2id.Stored;
pub const Proven := argon2id.Proven;
pub const Checked := argon2id.Verified;

pub const StoreError := union {
    too_short;
    too_long;
    /// Every slot was taken for the whole of `Options.patience`.
    busy;
    entropy_unavailable;
    out_of_memory;
};

pub const CheckError := union {
    busy;
    /// The row is no text `store` wrote, or asks for more memory than any it wrote. The password has to be reset.
    malformed;
    /// The row was made with a secret this program no longer has. Give it back as `previous`, or reset the password.
    pepper_unknown;
    out_of_memory;
};

pub const Options := struct {
    /// At least `SECRET_BYTES_MIN` random bytes, kept outside the database. Losing it loses every password.
    secret: secrets.Sensitive;
    /// The secret before this one. A row made with it still checks, and is outdated.
    previous: ?secrets.Sensitive = .none;
    /// Hashes at one time, at most `HASHES_AT_ONCE_MAX` of `std/crypto/password`. Each takes 64 MiB, which the keeper
    /// keeps mapped between logins, so this is what bounds the memory a flood of logins can take.
    concurrent: u32 = 4;
    /// How long a caller waits for a slot. Its thread waits along, so a server wants more workers than the callers that
    /// may wait, two strangers and four known ones for each of `concurrent`, and those at work.
    patience: time.Duration = time.seconds(5);
};

@synchronizes
pub const Keeper := struct {
    /// The current one, then the one before it, if there is one.
    peppers: Slice(*mut argon2id.Pepper);
    /// Every hash takes one, which bounds their memory.
    slots: thread.Semaphore;
    /// The memory of those hashes, which stays mapped between them: the same number of places as `slots`.
    hashing: argon2id.Hashing;
    /// One less than there are `slots`: strangers cannot take the last one from those who are known.
    strangers: thread.Semaphore;
    /// Strangers that may wait at one time. The next is turned away at once.
    places: thread.Semaphore;
    /// One for each of `LANES`, which a name always finds the same: strangers at one name hold one slot, and the others
    /// are left to other names.
    lanes: Slice(*mut thread.Semaphore);
    /// The strangers that wait in each lane.
    waiting: thread.Mutex(Slice(*mut u32));
    /// The account of each known caller that waits or hashes, 0 for a free place. The next past the end, and the next
    /// of one account past `KNOWN_EACH_MAX`, is turned away at once.
    known: thread.Mutex(Slice(*mut u64));
    patience: time.Duration;
    object: live.Object;
};

pub const Keeper.create := fn(options: Options, site: meta.Location = meta.caller()) -> Result(Keeper, error.Error)
requires
    options.secret.bytes.count >= SECRET_BYTES_MIN and options.concurrent > 0
    and u64.(options.concurrent) <= argon2id.HASHES_AT_ONCE_MAX
{
    let slots := thread.Semaphore.create(.{ count = options.concurrent, name = "password slots" }, site)!;
    defer(.error) slots.destroy();
    let mut hashing := argon2id.Hashing.create(u64.(options.concurrent), context.allocator, site)!;
    defer(.error) hashing.destroy(site);
    let open := math.max(options.concurrent, 2) - 1;
    let strangers := thread.Semaphore.create(.{ count = open, name = "password slots for strangers" }, site)!;
    defer(.error) strangers.destroy();
    let places := thread.Semaphore.create(.{ count = options.concurrent * 2, name = "password places to wait" }, site)!;
    defer(.error) places.destroy();
    let mut made: u64 = 0;
    let lanes := context.allocator.push_slice(thread.Semaphore, LANES, site)!;
    defer(.error) lanes_destroy(lanes[0 .. made]);
    for index in 0 .. LANES {
        lanes[index] = thread.Semaphore.create(.{ count = 1, name = "password lane of some names" }, site)!;
        made += 1;
    }
    let counts := context.allocator.push_slice(u32, LANES, site)!;
    let waiting := thread.Mutex.create(Slice(*mut u32), counts, .{ name = "password lanes" }, site)!;
    defer(.error) waiting.destroy();
    let held := context.allocator.push_slice(u64, u64.(options.concurrent) * KNOWN_PLACES, site)!;
    let known := thread.Mutex.create(Slice(*mut u64), held, .{ name = "password callers" }, site)!;
    defer(.error) known.destroy();
    let pepper_count: u64 = if options.previous is .some(_) { 2 } else { 1 };
    let peppers := context.allocator.push_slice(argon2id.Pepper, pepper_count, site)!;
    peppers[0].set(options.secret, site);
    if let .some(previous) := options.previous {
        peppers[1].set(previous, site);
    }
    let object := context.live.open(&KEEPER, "passwords", site);
    context.live.capacity_set(object, RUNNING, options.concurrent);
    return Keeper.{
        peppers,
        slots,
        hashing,
        strangers,
        places,
        lanes,
        waiting,
        known,
        patience = options.patience,
        object,
    };
};

#resource.Release
pub const Keeper.destroy := fn(keeper: *mut Keeper) {
    for pepper in keeper.peppers {
        pepper.destroy();
    }
    keeper.slots.destroy();
    keeper.hashing.destroy();
    keeper.strangers.destroy();
    keeper.places.destroy();
    lanes_destroy(keeper.lanes);
    keeper.waiting.destroy();
    keeper.known.destroy();
    context.live.close(keeper.object);
};

const lanes_destroy := fn(lanes: Slice(*thread.Semaphore)) {
    for lane in lanes {
        lane.destroy();
    }
};

/// Two names meet in one of so many, by a number that changes with every process.
const LANES: u64 = 64;
/// Strangers that may wait at one name, so that a flood there leaves places to the others.
const LANE_WAITING_MAX: u32 = 2;

/// Places for known callers, for each hash at one time.
const KNOWN_PLACES: u64 = 4;
/// Of one account, so that it cannot take every slot by asking many times at once.
const KNOWN_EACH_MAX: u64 = 2;

/// Who asks for a hash. A stranger can ask as often as they like, and is served after the others.
pub const Asker := union {
    /// `risk.Watch.name_key` of the name they give.
    stranger: u64;
    /// The account of someone signed in, on a device it knows, or with a secret that is theirs alone.
    known: u64;
};

/// Two accounts with one password store two texts, since every salt is fresh.
pub const Keeper.store := fn(
    keeper: *Keeper,
    typed: Typed,
    asker: Asker,
    memory: *mut arena.Arena,
) -> Result(Stored, StoreError) {
    let password := String.(typed);
    if password.count < BYTES_MIN {
        return .error(.too_short);
    }
    if password.count > BYTES_MAX {
        return .error(.too_long);
    }
    keeper.slot_take(asker)!;
    defer keeper.slot_give(asker);
    let stored := argon2id.store(password, &keeper.peppers[0], memory, .some(&keeper.hashing))!;
    if live.IS_MEASURING {
        context.live.add(keeper.object, STORED);
    }
    return stored;
};

/// Whether `typed` is the password `stored` was made of. `.none` is an account that does not exist or has no password,
/// which is answered as a wrong password is and takes as long. A row of an older cost takes another time until its
/// account's next login.
pub const Keeper.check := fn(
    keeper: *Keeper,
    typed: Typed,
    stored: ?Stored,
    asker: Asker,
    memory: *mut arena.Arena,
) -> Result(Checked, CheckError) {
    let password := String.(typed);
    let is_in_bounds := password.count >= BYTES_MIN and password.count <= BYTES_MAX;
    let hashed := if is_in_bounds { password } else { "" };
    keeper.slot_take(asker)!;
    defer keeper.slot_give(asker);
    let verified := argon2id.verify(hashed, stored, keeper.peppers, memory, argon2id.COST, .some(&keeper.hashing));
    if live.IS_MEASURING {
        context.live.add(keeper.object, CHECKED);
    }
    switch verified {
        case .value(.right(proven)): {
            if is_in_bounds {
                return .value(.right(proven));
            }
        };
        case .value(.wrong): {};
        case .error(.malformed): {
            context.live.failed(keeper.object, "a stored password is malformed");
            return .error(.malformed);
        };
        case .error(.too_costly): {
            context.live.failed(keeper.object, "a stored password asks for more than any this program wrote");
            return .error(.malformed);
        };
        case .error(.pepper_unknown): {
            context.live.failed(keeper.object, "the secret of a stored password is gone");
            return .error(.pepper_unknown);
        };
        case .error(.out_of_memory): {
            return .error(.out_of_memory);
        };
    }
    if live.IS_MEASURING {
        context.live.add(keeper.object, WRONG);
    }
    return .value(.wrong);
};

const Keeper.slot_take := fn(keeper: *Keeper, asker: Asker) -> Result(void, union { busy; }) {
    let until := context.clock.elapsed() + keeper.patience;
    switch asker {
        case .stranger(name): {
            if not keeper.places.wait_for(time.seconds(0)) {
                return keeper.turned_away("too many wait");
            }
            let is_served := keeper.stranger_enter(name % LANES, until);
            keeper.places.post();
            if not is_served {
                return keeper.turned_away("none came free, or too many wait at one name");
            }
        };
        case .known(account): {
            if not keeper.known_enter(account) {
                return keeper.turned_away("too many known callers, or too many of one account");
            }
        };
    }
    if not keeper.slots.wait_for(left_until(until)) {
        keeper.asker_leave(asker);
        return keeper.turned_away("none came free");
    }
    context.live.add(keeper.object, RUNNING);
};

const left_until := fn(until: time.Duration) -> time.Duration {
    return math.max(until - context.clock.elapsed(), time.seconds(0));
};

/// Takes the lane and then one of the slots for strangers, so that whoever waits for their own name holds no slot.
const Keeper.stranger_enter := fn(keeper: *Keeper, lane: u64, until: time.Duration) -> b8 {
    let mut may_wait := false;
    keeper.waiting.locked(
        fn[lane, mut may_wait](counts) {
            let count := &mut (*counts)[lane];
            if *count < LANE_WAITING_MAX {
                *count += 1;
                may_wait = true;
            }
        },
    );
    if not may_wait {
        return false;
    }
    let mut is_served := keeper.lanes[lane].wait_for(left_until(until));
    if is_served and not keeper.strangers.wait_for(left_until(until)) {
        keeper.lanes[lane].post();
        is_served = false;
    }
    keeper.waiting.locked(
        fn[lane](counts) {
            (*counts)[lane] -= 1;
        },
    );
    return is_served;
};

const Keeper.known_enter := fn(keeper: *Keeper, account: u64) -> b8
requires account != 0
{
    let mut has_entered := false;
    keeper.known.locked(
        fn[account, mut has_entered](held) {
            let places := *held;
            let mut free: ?u64 = .none;
            let mut count: u64 = 0;
            for index in 0 .. places.count {
                if places[index] == account {
                    count += 1;
                } else if places[index] == 0 {
                    free = .some(index);
                }
            }
            if let .some(index) := free and count < KNOWN_EACH_MAX {
                places[index] = account;
                has_entered = true;
            }
        },
    );
    return has_entered;
};

/// Gives back what `asker` holds beside a slot.
const Keeper.asker_leave := fn(keeper: *Keeper, asker: Asker) {
    switch asker {
        case .stranger(name): {
            keeper.strangers.post();
            keeper.lanes[name % LANES].post();
        };
        case .known(account): {
            keeper.known.locked(
                fn[account](held) {
                    let places := *held;
                    for index in 0 .. places.count {
                        if places[index] == account {
                            places[index] = 0;
                            return;
                        }
                    }
                },
            );
        };
    }
};

const Keeper.turned_away := fn(keeper: *Keeper, why: String) -> Result(noreturn, union { busy; }) {
    context.live.add(keeper.object, BUSY);
    log.count("accounts.password.busy", 1);
    log.warn("no slot to hash a password in", .{ why });
    return .error(.busy);
};

const Keeper.slot_give := fn(keeper: *Keeper, asker: Asker) {
    context.live.subtract(keeper.object, RUNNING);
    keeper.slots.post();
    keeper.asker_leave(asker);
};
