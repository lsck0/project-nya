//! The record of a match that somebody who does not trust the host can check. Every arrival, departure, command and
//! digest extends a chain of hashes, and the host signs its end. A record that was cut, edited or put together again
//! does not reach the signed end, and two runs of one match part at the first entry in which they differ.
//!
//! It stops no cheat while it happens, which is the host's own judgement, and does not vouch for a player, whose
//! commands stand as they came. The signature is worth as much as the key: keep it off the host's disk where the host
//! itself is in doubt.
scope ledger;

const arena := scope "std/arena";
const crypto := scope "std/crypto";
const error := scope "std/error";
const file := scope "std/file";
const hash := scope "std/crypto/hash";
const identity := scope "std/net/identity";
const io := scope "std/io";
const live := scope "std/live";
const log := scope "std/log";
const meta := scope "std/meta";
const secret := scope "std/crypto/secret";
const signature := scope "std/crypto/signature";
const slice := scope "std/slice";
const text := scope "std/text";
const wire := scope "std/wire";
const frame := scope "engine/replicate/frame";
const message := scope "engine/replicate/message";
const plain := scope "std/serde/plain";

const HASH_BYTES: u64 = 32;
/// Every use of a hash or the key says what it is for, so none can stand for another.
const START := "nya replicate ledger 1";
const SEAL := "nya replicate ledger seal 1";
const KEY := "nya replicate ledger key 1";
const FILE_START := "NYALEDG2";
const HEAD_BYTES: u64 = HASH_BYTES + 24;
/// The longest entry, a command with its input. An `Input` that could take more does not compile.
pub const ENTRY_BYTES_MAX: u64 = 1024;

pub const Digest := hash.Digest(HASH_BYTES);

pub const Entry := struct(Input: type) {
    tick: u64;
    act: Act(Input);
};

pub const Act := union(Input: type) {
    joined: frame.Player;
    left: frame.Player;
    /// As the host applied it.
    command: struct { player: frame.Player; input: Input; };
    /// The game's own digest of its state.
    state: u64;
};

/// The end of the chain, and what the signature covers.
pub const Head := struct {
    chain: u8[HASH_BYTES];
    entries: u64 = 0;
    first: u64 = 0;
    last: u64 = 0;
};

const Head.write := fn(head: *Head, out: *mut wire.Writer) {
    out.append(head.chain[..]);
    out.fixed(head.entries);
    out.fixed(head.first);
    out.fixed(head.last);
};

const Head.read := fn(reader: *mut wire.Reader) -> Head {
    let mut head: Head = .{ chain = .{} };
    let chain := reader.take(HASH_BYTES);
    for index in 0 .. chain.count {
        head.chain[index] = chain[index];
    }
    head.entries = reader.fixed(u64);
    head.first = reader.fixed(u64);
    head.last = reader.fixed(u64);
    return head;
};

const ENTRIES: u64 = 0;
const BYTES: u64 = 1;
const NOT_KEPT: u64 = 2;

const LEDGER: live.Kind = .{
    name = "replicate ledger",
    numbers = .{ .{ name = "entries" }, .{ name = "kept", unit = .bytes }, .{ name = "entries not kept" } },
};

pub const Ledger := struct(Input: type) {
    head: Head;
    /// Entries one after another, each behind its length.
    records: Slice(*mut u8);
    used: u64 = 0;
    /// An entry found no room. The chain covers it, so the seal stays true, and the record says it is not whole.
    is_whole: b8 = true;
    object: live.Object;
} requires message.is_input(Input) and plain.plain_bytes_max(Entry(Input)).or(u64.maximum) <= ENTRY_BYTES_MAX;

/// An hour of four players is about 16 MiB.
pub const Ledger.create := fn(
    memory: *mut arena.Arena,
    bytes_max: u64 = 16777216,
    site: meta.Location = meta.caller(),
) -> Result(Ledger($Input), arena.OutOfMemory) {
    let object := context.live.open(&LEDGER, "ledger", site);
    defer(.error) context.live.close(object, site);
    context.live.capacity_set(object, BYTES, bytes_max);
    return .value(
        .{
            head = .{ chain = hash.blake2b(HASH_BYTES, START.bytes()).bytes },
            records = memory.push_uninitialized(u8, bytes_max)!,
            object,
        },
    );
};

#resource.Release
pub const Ledger.close := fn(ledger: *mut Ledger($Input), site: meta.Location = meta.caller()) {
    context.live.close(ledger.object, site);
    ledger.object = .{};
};

/// The host writes every arrival, departure and command itself; a game adds its digests.
pub const Ledger.push := fn(ledger: *mut Ledger($Input), entry: Entry(Input)) {
    let mut bytes := meta.unwritten(u8[ENTRY_BYTES_MAX]);
    let mut out: wire.Writer = .{ bytes = bytes[..] };
    if plain.plain_write(&mut out, &entry) is .error(_) {
        // A player's input was finite when it was read, so this is the host's own, and nothing a player can bring
        // about.
        log.error("an entry with a number that is not finite is left out of the ledger", .{ tick = entry.tick });
        ledger.not_kept();
        return;
    }
    let .some(written) := out.written() else {
        unreachable("the type bounds an entry's bytes");
    };
    chain_push(&mut ledger.head, entry.tick, written);
    context.live.set(ledger.object, ENTRIES, ledger.head.entries);
    let mut into: wire.Writer = .{ bytes = ledger.records[ledger.used .. ledger.records.count] };
    into.block(written);
    if into.is_full {
        ledger.not_kept();
        return;
    }
    ledger.used += into.count;
    context.live.set(ledger.object, BYTES, ledger.used);
};

const Ledger.not_kept := fn(ledger: *mut Ledger($Input)) {
    if ledger.is_whole {
        log.warn("the ledger is not whole from here on", .{ entries = ledger.head.entries, used = ledger.used });
        context.live.failed(ledger.object, "not whole");
    }
    ledger.is_whole = false;
    context.live.add(ledger.object, NOT_KEPT);
};

const chain_push := fn(head: *mut Head, tick: u64, record: Slice(*u8)) {
    let mut bytes := meta.unwritten(u8[HASH_BYTES + ENTRY_BYTES_MAX]);
    let mut out: wire.Writer = .{ bytes = bytes[..] };
    out.append(head.chain[..]);
    out.append(record);
    head.chain = hash.blake2b(HASH_BYTES, bytes[0 .. out.count]).bytes;
    if head.entries == 0 {
        head.first = tick;
    }
    head.last = tick;
    head.entries += 1;
};

/// The entries that were kept, in order.
pub const Walk := struct(Input: type) {
    reader: wire.Reader;
};

pub const Ledger.entries := fn(ledger: *Ledger($Input)) -> Walk(Input) {
    return .{ reader = .{ bytes = ledger.records[0 .. ledger.used] } };
};

pub const Walk.next := fn(walk: *mut Walk($Input)) -> ?Entry(Input) {
    if walk.reader.rest_count() == 0 {
        return .none;
    }
    let mut record: wire.Reader = .{ bytes = walk.reader.block(ENTRY_BYTES_MAX) };
    let entry := plain.plain_read(Entry(Input), &mut record, context.temporary).value()?;
    return if record.finish() { .some(entry) } else { .none };
};

pub const Walk.walk := fn(walk: Walk($Input)) -> Walk(Input) {
    return walk;
};

/// Fills `key` with the signing key kept in `path`, made there on the first run. Its public half is what a host
/// publishes, so a stranger checks every match it recorded.
pub const key_load := fn(
    path: String,
    key: *mut signature.KeyPair,
    site: meta.Location = meta.caller(),
) -> Result(void, identity.Error) {
    let mut kept: identity.KeyPair = .{};
    identity.load_or_create(path, &mut kept, site)!;
    defer kept.destroy(site);
    // Derived, so the same file never serves as two sorts of key.
    let mut seed: secret.Scratch(signature.SEED_BYTES) = .{};
    defer crypto.wipe(seed.bytes[..]);
    hash.blake2b_fill(seed.bytes[..], kept.secret.view(), KEY.bytes());
    key.set(seed.bytes[..], site);
    return .value(.{});
};

const seal_message := fn(head: *Head, whole: b8, into: *mut wire.Writer) {
    into.append(SEAL.bytes());
    head.write(into);
    into.byte(if whole { 1 } else { 0 });
};

/// Signs the end of the chain and writes all of it, in one step.
pub const Ledger.save := fn(
    ledger: *Ledger($Input),
    key: *signature.KeyPair,
    path: String,
) -> Result(void, union { file: file.Error; out_of_memory: arena.OutOfMemory; }) {
    let mut sealing: u8[SEAL.count + HEAD_BYTES + 1] = .{};
    let mut sealed: wire.Writer = .{ bytes = sealing[..] };
    seal_message(&ledger.head, ledger.is_whole, &mut sealed);
    // The start of the file is small and stands here; the records are written from where they are.
    let mut start: u8[FILE_START.count + HEAD_BYTES + 1 + signature.SIGNATURE_BYTES] = .{};
    let mut out: wire.Writer = .{ bytes = start[..] };
    out.append(FILE_START.bytes());
    ledger.head.write(&mut out);
    out.byte(if ledger.is_whole { 1 } else { 0 });
    out.append(key.sign(sealing[..]).bytes[..]);
    let parts: Slice(*u8)[2] = .{ start[0 .. out.count], ledger.records[0 .. ledger.used] };
    file.write_parts(path, parts[..])!;
    log.info("a ledger was sealed", .{ path, entries = ledger.head.entries, is_whole = ledger.is_whole });
};

pub const LoadError := union {
    file: file.Error;
    /// No ledger, one cut short, or one of another input type.
    malformed;
    /// The entries do not lead to the end that was signed: edited, dropped, swapped or added to.
    broken_chain;
    /// The end was not signed by this key: forged, or made anew after an edit.
    other_signature;
    out_of_memory: arena.OutOfMemory;
};

pub const LoadError.format := fn(
    failure: *LoadError,
    out: *mut io.Writer,
    options: text.Options,
) -> Result(void, error.Error) {
    switch *failure {
        case .file(cause): { out.write(f"{cause}")!; };
        case .malformed: { out.write("it is no ledger of this game")!; };
        case .broken_chain: { out.write("its entries were changed after the match")!; };
        case .other_signature: { out.write("the key given did not sign it")!; };
        case .out_of_memory(cause): { out.write(f"{cause}")!; };
    }
};

/// Reads a ledger, follows its chain and checks the signature. What it returns happened as it stands there, and
/// `is_whole` says whether all of it does. The chain is followed first, so the error names what is wrong.
pub const load := fn(
    Input: type,
    path: String,
    key: *signature.PublicKey,
    memory: *mut arena.Arena,
    site: meta.Location = meta.caller(),
) -> Result(Ledger(Input), LoadError) {
    // The file is read into scratch, so `memory` keeps the records once and not the whole file as well.
    let scratch := arena.scratch(memory);
    let scratch_mark := scratch.scope_begin();
    defer scratch.scope_end(scratch_mark);
    let bytes := file.read_all(path, scratch)!;
    let mut reader: wire.Reader = .{ bytes };
    if not slice.equal(reader.take(FILE_START.count), FILE_START.bytes()) {
        return .error(.malformed);
    }
    let head := Head.read(&mut reader);
    let whole := reader.bounded(1) == 1;
    let mut signed: signature.Signature = .{ bytes = .{} };
    let sent := reader.take(signature.SIGNATURE_BYTES);
    for index in 0 .. sent.count {
        signed.bytes[index] = sent[index];
    }
    if reader.is_broken {
        return .error(.malformed);
    }
    let start := reader.position;
    let mut reached: Head = .{ chain = hash.blake2b(HASH_BYTES, START.bytes()).bytes };
    while reader.rest_count() > 0 limit iterations bytes.count {
        let record := reader.block(ENTRY_BYTES_MAX);
        let mut parts: wire.Reader = .{ bytes = record };
        let .value(entry) := plain.plain_read(Entry(Input), &mut parts, context.temporary) else {
            return .error(.malformed);
        };
        if reader.is_broken or not parts.finish() {
            return .error(.malformed);
        }
        chain_push(&mut reached, entry.tick, record);
    }
    // One that is not whole ends before the signed end does, and only the signature speaks for the rest.
    if (whole and reached != head) or (not whole and reached.entries >= head.entries) {
        return .error(.broken_chain);
    }
    let mut sealing: u8[SEAL.count + HEAD_BYTES + 1] = .{};
    let mut sealed: wire.Writer = .{ bytes = sealing[..] };
    seal_message(&head, whole, &mut sealed);
    if key.verify(sealing[..], &signed) is .error(_) {
        return .error(.other_signature);
    }
    let kept := memory.copy(bytes[start .. bytes.count])!;
    return .value(
        .{ head, records = kept, used = kept.count, is_whole = whole, object = context.live.open(&LEDGER, path, site) },
    );
};

/// The tick of the first entry in which two records of one match differ, or that only one of them has.
pub const difference := fn(left: *Ledger($Input), right: *Ledger(Input)) -> ?u64 {
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    let mut first: wire.Reader = .{ bytes = left.records[0 .. left.used] };
    let mut second: wire.Reader = .{ bytes = right.records[0 .. right.used] };
    while first.rest_count() > 0 or second.rest_count() > 0 limit iterations left.used + right.used {
        let one := if first.rest_count() > 0 { first.block(ENTRY_BYTES_MAX) } else { .{} };
        let other := if second.rest_count() > 0 { second.block(ENTRY_BYTES_MAX) } else { .{} };
        if not slice.equal(one, other) {
            let mut parts: wire.Reader = .{ bytes = if one.count > 0 { one } else { other } };
            return if let .value(entry) := plain.plain_read(Entry(Input), &mut parts, context.temporary) {
                .some(entry.tick)
            } else {
                .some(0)
            };
        }
    }
    return .none;
};
