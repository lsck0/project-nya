//! Argon2id, RFC 9106, for storing a password and for making a key of one.
//!
//! ```nya
//! let mut peppers: password.Pepper[2] = .{};
//! peppers[0].set(secret_now);
//! peppers[1].set(secret_before);
//! let stored := password.store(typed, &peppers[0], memory)!;
//! switch password.verify(typed, .some(stored), peppers[..], memory)! {
//!     case .right(proven): { if proven.is_outdated() { store_again(typed); } };
//!     case .wrong: { };
//! }
//! ```
//!
//! A server that hashes for many logins at once shares one `Hashing` among its threads: it bounds how many hashes run, so
//! how much memory they hold, and keeps their memory mapped between them.
//!
//! A pepper is a secret kept outside the database, so a stolen table alone cannot be guessed at. A stored password
//! names its cost and its pepper: raise `COST`, or put a new pepper before the old one, and every password still
//! verifies and says that it is outdated, so the login that has it stores it anew. A pepper can go
//! once no row names it.
scope password;

const arena := scope "std/arena";
const convert := scope "std/convert";
const encoding := scope "std/encoding";
const error := scope "std/error";
const hash := scope "std/crypto/hash";
const log := scope "std/log";
const meta := scope "std/meta";
const monocypher := scope "monocypher";
const secrets := scope "std/crypto/secret";
const slice := scope "std/slice";
const text := scope "std/text";
const thread := scope "std/thread";
const .{ secret } := scope "std/text";

/// Argon2 works on blocks of 1 KiB, so the memory cost is a count of them.
const BLOCK_BYTES: u64 = 1024;
const BLOCK_WORDS: u64 = BLOCK_BYTES / 8;

/// The second choice of RFC 9106 section 4, which every machine this runs on has room for: 64 MiB, 3 passes, 4 lanes.
/// Monocypher computes the lanes one after another, so they raise nothing but the answer's compatibility.
pub const COST: Cost = .{ memory_kibibytes = 65536, passes = 3, lanes = 4 };

pub const SALT_BYTES: u64 = 16;
pub const HASH_BYTES: u64 = 32;

/// Below this a pepper can be guessed.
pub const PEPPER_SOURCE_BYTES_MIN: u64 = 32;
const PEPPER_BYTES: u64 = 32;
/// The most the stored form's `keyid` may have.
const PEPPER_ID_BYTES: u64 = 8;
const PEPPER_DOMAIN := "nya-crypto-password-pepper-v1";
const PEPPER_ID_DOMAIN := "nya-crypto-password-pepper-id-v1";

/// What the arena of one hash holds beside Argon2's blocks: what an allocation is rounded up to.
const ARENA_SPARE_BYTES: u64 = 1048576;

/// The most hashes one `Hashing` lets run at once.
pub const HASHES_AT_ONCE_MAX: u64 = 64;

/// What `Cost` may be at all. How much of it a stored password may ask for is `verify`'s `cost_max`.
const MEMORY_KIBIBYTES_MAX: u32 = 1048576;
const PASSES_MAX: u32 = 16;
const LANES_MAX: u32 = 255;

pub const Cost := struct {
    memory_kibibytes: u32;
    passes: u32;
    lanes: u32;
};

/// Whether RFC 9106 allows the cost and this program is ready to pay it.
const Cost.is_valid := fn(cost: Cost) -> b8 {
    return cost.passes >= 1 and cost.passes <= PASSES_MAX and cost.lanes >= 1 and cost.lanes <= LANES_MAX and
        cost.memory_kibibytes >= 8 * cost.lanes and cost.memory_kibibytes <= MEMORY_KIBIBYTES_MAX;
};

/// A password as a database holds it, `$argon2id$v=19$m=65536,t=3,p=4,keyid=<id>$<salt>$<hash>`, the last three in
/// base64 without padding.
#secret
@not(Formattable)
pub const Stored := distinct String;

/// A secret from outside the database, as `store` and `verify` take it. The key and the id are both derived from it, so
/// the id, which stands in every stored password, says nothing about the key. None until `set` fills it where it
/// stands.
pub const Pepper := struct {
    key: secrets.Secret(PEPPER_BYTES) = .{};
    id: u8[PEPPER_ID_BYTES] = .{};
};

/// `source` is random bytes and stays the caller's to wipe. One source always makes one pepper.
pub const Pepper.set := fn(pepper: *mut Pepper, source: secrets.Sensitive, site: meta.Location = meta.caller()) {
    if source.bytes.count < PEPPER_SOURCE_BYTES_MIN {
        meta.trap(.bounds, f"a pepper is made of {PEPPER_SOURCE_BYTES_MIN} bytes at least, not {source.bytes.count}");
    }
    let mut key: secrets.Scratch(hash.BLAKE2B_KEY_BYTES_MAX) = .{};
    defer secrets.wipe(key.bytes[..]);
    let count := hash.blake2b_key(source, &mut key);
    let mut derived: secrets.Scratch(PEPPER_BYTES) = .{};
    defer secrets.wipe(derived.bytes[..]);
    hash.blake2b_fill(derived.bytes[..], key.bytes[0 .. count], PEPPER_DOMAIN.bytes());
    let id := hash.blake2b_code(PEPPER_ID_BYTES, key.bytes[0 .. count], PEPPER_ID_DOMAIN.bytes());
    pepper.key.set("password pepper", derived.bytes[..], site);
    pepper.id = id.bytes;
};

#resource.Release
pub const Pepper.destroy := fn(pepper: *mut Pepper, site: meta.Location = meta.caller()) {
    pepper.key.destroy(site);
};

/// The proof that a password was right. Only `verify` makes one.
@opaque
pub const Proven := struct {
    outdated: b8;
};

/// Whether the password was stored at another cost than `COST` or under another pepper than the current one.
pub const Proven.is_outdated := fn(proven: *Proven) -> b8 {
    return proven.outdated;
};

pub const Verified := union {
    right: Proven;
    wrong;
};

pub const StoreError := union {
    entropy_unavailable;
    out_of_memory;
};

pub const VerifyError := union {
    /// No text `store` wrote. A hash without a pepper is one too, since whoever can write a row can make it.
    malformed;
    /// The pepper it was made under is not in the list. Add it back, or the password has to be reset.
    pepper_unknown;
    /// It asks for more memory or passes than `cost_max`. Whoever can write a row chose that, to use the machine up.
    too_costly;
    out_of_memory;
};

/// Hashes `password` at `COST` under `pepper`, the current one. The salt is fresh, so two users with one password store
/// two texts. With a `hashing` it waits for a place among the hashes that run, and uses the memory of that place.
pub const store := fn(
    password: secrets.Sensitive,
    pepper: *Pepper,
    memory: *mut arena.Arena,
    hashing: ?*Hashing = .none,
) -> Result(Stored, StoreError) {
    let mut salt: u8[SALT_BYTES] = .{};
    secrets.entropy_fill(salt[..])!;
    let mut computed: secrets.Scratch(HASH_BYTES) = .{};
    defer secrets.wipe(computed.bytes[..]);
    stretch_apart(password, salt[..], pepper, COST, computed.bytes[..], hashing)!;
    let id_text := base64_unpadded(memory, pepper.id[..])!;
    let salt_text := base64_unpadded(memory, salt[..])!;
    let hash_text := base64_unpadded(memory, computed.bytes[..])!;
    let cost_text := f"m={COST.memory_kibibytes},t={COST.passes},p={COST.lanes}";
    return Stored.(arena.print(memory, f"$argon2id$v=19${cost_text},keyid={id_text}${salt_text}${hash_text}")!);
};

/// Whether `password` is the one `stored` was made of, at the cost and under the pepper `stored` names. `peppers` holds
/// the current one first, then those that rows may still name.
///
/// `.none` is a user who does not exist or has no password. It is answered as a wrong password is and hashes once at
/// `COST`, as an error does, so the time does not say who exists. Only a row of another cost takes another time, until
/// its next login.
///
/// A row may ask for no more than `cost_max`. After `COST` went down, give what it was, or the older rows no longer
/// verify. With a `hashing` it waits for a place among the hashes that run, and a row that asks for more than the
/// memory of a place has is hashed in memory of its own.
pub const verify := fn(
    password: secrets.Sensitive,
    stored: ?Stored,
    peppers: Slice(*Pepper),
    memory: *mut arena.Arena,
    cost_max: Cost = COST,
    hashing: ?*Hashing = .none,
) -> Result(Verified, VerifyError)
requires peppers.count > 0
{
    let mark := memory.scope_begin();
    defer memory.scope_end(mark);
    let current := &peppers[0];
    let no_salt: u8[SALT_BYTES] = .{};
    let mut row := Row.{ cost = COST, pepper_id = .{}, salt = no_salt[..], hash = .{} };
    let mut pepper := current;
    let mut failure: ?VerifyError = .none;
    if let .some(written) := stored {
        switch row_read(String.(written), memory) {
            case .value(found): {
                if found.cost.memory_kibibytes > cost_max.memory_kibibytes or found.cost.passes > cost_max.passes {
                    failure = .some(.too_costly);
                } else if let .some(named) := pepper_find(peppers, found.pepper_id) {
                    row = found;
                    pepper = named;
                } else {
                    failure = .some(.pepper_unknown);
                }
            };
            case .error(.malformed): {
                failure = .some(.malformed);
            };
            case .error(.out_of_memory): {
                return .error(.out_of_memory);
            };
        }
    }

    let mut computed: secrets.Scratch(HASH_BYTES) = .{};
    defer secrets.wipe(computed.bytes[..]);
    stretch_apart(password, row.salt, pepper, row.cost, computed.bytes[..], hashing)!;
    if let .some(why) := failure {
        log.count("crypto.password.unreadable", 1);
        log.error(
            "a stored password cannot be verified",
            .{ is_pepper_unknown = why is .pepper_unknown, is_too_costly = why is .too_costly },
        );
        return .error(why);
    }
    // Without a row the hash is empty, which no computed one equals.
    if not secrets.equal(computed.bytes[..], row.hash) {
        log.count("crypto.password.refused", 1);
        return .value(.wrong);
    }
    let is_outdated := row.cost != COST or not meta.same(pepper, current);
    if is_outdated {
        log.count("crypto.password.outdated", 1);
    }
    return .value(.right(.{ outdated = is_outdated }));
};

const pepper_find := fn(peppers: Slice(*Pepper), id: Slice(*u8)) -> ?*Pepper {
    for pepper in peppers {
        if slice.equal(pepper.id[..], id) {
            return .some(pepper);
        }
    }
    return .none;
};

/// `stretch` in the memory of a place of `hashing`, or where there is none or it is too small, in memory of its own, as
/// large as `cost` needs and given back to the system at once. That arena is not listed, so that it does not take the
/// lock of `context.live` and read the clock to be made and destroyed.
const stretch_apart := fn(
    password: secrets.Sensitive,
    salt: Slice(*u8),
    pepper: *Pepper,
    cost: Cost,
    computed: Slice(*mut u8),
    hashing: ?*Hashing,
) -> Result(void, arena.OutOfMemory) {
    let capacity_bytes := blocks_capacity(cost);
    if let .some(shared) := hashing {
        if capacity_bytes <= shared.capacity_bytes {
            return shared.stretch(password, salt, pepper, cost, computed);
        }
    }
    let mut blocks := arena.Arena.create_unlisted(.{ name = "password hash", capacity_bytes })!;
    defer blocks.destroy();
    stretch(password, salt, pepper.key.view(), cost, &mut blocks, computed)!;
};

const blocks_capacity := fn(cost: Cost) -> u64 {
    return u64.(cost.memory_kibibytes) * BLOCK_BYTES + ARENA_SPARE_BYTES;
};

/// The memory of the hashes that run at once and their number, for every thread of a program that hashes passwords. The
/// memory stays mapped and resident between hashes, so a hash faults in no pages and maps none, and no more than the
/// count given to `create` run together, each holding 64 MiB: the others wait for a place. A program makes one and
/// passes it to `store` and `verify`.
pub const Hashing := struct {
    /// One token for each place that is free.
    gate: thread.Semaphore;
    /// Which of the places a running hash holds.
    held: thread.Mutex(Held);
    places: Slice(*mut Place);
    /// What each place's arena can hold.
    capacity_bytes: u64;
};

const Held := struct {
    is_busy: b8[HASHES_AT_ONCE_MAX] = .{};
};

const Place := struct {
    blocks: arena.Arena;
};

/// `count` places, whose arenas reserve address space and take memory as the first hashes write it. They are kept in
/// `memory`, which outlives the `Hashing`.
pub const Hashing.create := fn(
    count: u64,
    memory: *mut arena.Arena,
    site: meta.Location = meta.caller(),
) -> Result(Hashing, error.Error)
requires count > 0 and count <= HASHES_AT_ONCE_MAX
{
    let capacity_bytes := blocks_capacity(COST);
    let places := memory.push_uninitialized(Place, count)!;
    let mut made: u64 = 0;
    defer(.error) {
        for place in places[..made] {
            place.blocks.destroy(site);
        }
    }
    for place in places {
        *place = .{ blocks = arena.Arena.create_unlisted(.{ name = "password hash", capacity_bytes }, site)! };
        made += 1;
    }
    let gate := thread.Semaphore.create(.{ count = convert.exact(u32, count), name = "password hashes" }, site)!;
    defer(.error) gate.destroy();
    let held := thread.Mutex.create(Held, .{}, .{ name = "password hashes" }, site)!;
    return .value(.{ gate, held, places, capacity_bytes });
};

#resource.Release
pub const Hashing.destroy := fn(hashing: *mut Hashing, site: meta.Location = meta.caller()) {
    for place in hashing.places {
        place.blocks.destroy(site);
    }
    hashing.held.destroy();
    hashing.gate.destroy();
};

/// Waits for a free place and gives its number: the semaphore holds as many tokens as there are free places.
const Hashing.place_take := fn(hashing: *Hashing) -> u64 {
    hashing.gate.wait();
    let count := hashing.places.count;
    let mut taken: u64 = 0;
    hashing.held.locked(
        fn[mut taken, count](held) {
            for index in 0 .. count {
                if not held.is_busy[index] {
                    held.is_busy[index] = true;
                    taken = index;
                    break;
                }
            }
        },
    );
    return taken;
};

const Hashing.place_give := fn(hashing: *Hashing, index: u64) {
    hashing.held.locked(fn[index](held) { held.is_busy[index] = false; });
    hashing.gate.post();
};

const Hashing.stretch := fn(
    hashing: *Hashing,
    password: secrets.Sensitive,
    salt: Slice(*u8),
    pepper: *Pepper,
    cost: Cost,
    computed: Slice(*mut u8),
) -> Result(void, arena.OutOfMemory) {
    let index := hashing.place_take();
    defer hashing.place_give(index);
    stretch(password, salt, pepper.key.view(), cost, &mut hashing.places[index].blocks, computed)!;
};

/// A key from a password, the same for the same salt, which is stored beside what the key opens. `pepper`, empty or a
/// secret the database does not hold, makes a stolen database useless alone.
pub const derive := fn(
    password: secrets.Sensitive,
    salt: *u8[SALT_BYTES],
    pepper: secrets.Sensitive,
    memory: *mut arena.Arena,
    key: *mut secrets.Scratch(HASH_BYTES),
) -> Result(void, arena.OutOfMemory) {
    stretch(password, salt[..], pepper, COST, memory, key.bytes[..])!;
};

const stretch := fn(
    password: secrets.Sensitive,
    salt: Slice(*u8),
    pepper: secrets.Sensitive,
    cost: Cost,
    memory: *mut arena.Arena,
    computed: Slice(*mut u8),
) -> Result(void, arena.OutOfMemory)
requires cost.is_valid() and password.bytes.count <= u32.maximum and pepper.bytes.count <= u32.maximum
{
    let mark := memory.scope_begin();
    defer memory.scope_end(mark);
    // Pushed as words, since Monocypher reads the blocks as `uint64_t`.
    let blocks := memory.push_uninitialized(u64, u64.(cost.memory_kibibytes) * BLOCK_WORDS)!;
    let started := context.profiler.now();
    @trace("crypto.argon2id") {
        monocypher.crypto_argon2(
            computed.start,
            convert.exact(u32, computed.count),
            blocks.start,
            .{
                algorithm = monocypher.CRYPTO_ARGON2_ID,
                nb_blocks = cost.memory_kibibytes,
                nb_passes = cost.passes,
                nb_lanes = cost.lanes,
            },
            .{
                pass = password.bytes.start,
                salt = salt.start,
                pass_size = convert.exact(u32, password.bytes.count),
                salt_size = convert.exact(u32, salt.count),
            },
            .{ key = pepper.bytes.start, ad = .none, key_size = convert.exact(u32, pepper.bytes.count), ad_size = 0 },
        );
    }
    // The blocks are the password stretched, and Monocypher leaves them as they were computed.
    monocypher.crypto_wipe(meta.cast(*mut u8, blocks.start), blocks.count * 8);
    log.count("crypto.password.argon2id", 1);
    log.histogram("crypto.password.argon2id.ticks", context.profiler.now() -% started);
    log.debug("argon2id ran", .{ memory_kibibytes = cost.memory_kibibytes, passes = cost.passes, lanes = cost.lanes });
};

/// Base64 as the stored form writes it, without the padding.
const base64_unpadded := fn(memory: *mut arena.Arena, bytes: Slice(*u8)) -> Result(String, arena.OutOfMemory) {
    let encoded := encoding.base64_encode(memory, bytes)!;
    return encoded[0 .. (bytes.count * 4 + 2) / 3];
};

/// A stored password, read. Its slices stand in the memory it was read with.
const Row := struct {
    cost: Cost;
    pepper_id: Slice(*u8);
    salt: Slice(*u8);
    hash: Slice(*u8);
};

const row_read := fn(stored: String, memory: *mut arena.Arena) -> Result(Row, union { malformed; out_of_memory; }) {
    let mut parts := text.split(stored, '$');
    for expected in String[3].{ "", "argon2id", "v=19" } {
        if parts.next().or("-") != *expected {
            return .error(.malformed);
        }
    }
    let (cost_text, id_text) := text.cut(parts.next().or(""), ",keyid=").or_error(.malformed)!;
    let cost := cost_read(cost_text).or_error(.malformed)!;
    let pepper_id := base64_read(memory, id_text)!;
    let salt := base64_read(memory, parts.next().or(""))!;
    let expected_hash := base64_read(memory, parts.next().or(""))!;
    let is_whole := parts.next() is .none and pepper_id.count == PEPPER_ID_BYTES and salt.count >= 8 and
        salt.count <= 64 and expected_hash.count == HASH_BYTES;
    if not is_whole or not cost.is_valid() {
        return .error(.malformed);
    }
    return Row.{ cost, pepper_id, salt, hash = expected_hash };
};

/// `m=65536,t=3,p=4`, the names in that order.
const cost_read := fn(written: String) -> ?Cost {
    let mut values: u32[3] = .{ 0, 0, 0 };
    let names: String[3] = .{ "m=", "t=", "p=" };
    let mut fields := text.split(written, ',');
    for index in u64.(0) .. 3 {
        let digits := text.strip_prefix(fields.next()?, names[index])?;
        let .value(value) := u32.parse(digits) else {
            return .none;
        };
        values[index] = value;
    }
    if fields.next() is .some(_) {
        return .none;
    }
    return Cost.{ memory_kibibytes = values[0], passes = values[1], lanes = values[2] };
};

const base64_read := fn(
    memory: *mut arena.Arena,
    written: String,
) -> Result(Slice(*u8), union { malformed; out_of_memory; }) {
    switch encoding.base64_decode(memory, written) {
        case .value(bytes): {
            return bytes;
        };
        case .error(.out_of_memory): {
            return .error(.out_of_memory);
        };
        case .error(.malformed(_)): {
            return .error(.malformed);
        };
    }
};
