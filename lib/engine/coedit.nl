//! Several people editing one thing at once, a level or a table of numbers. The host puts all edits in one order and
//! everyone ends with the same; who types sees their own edit at once and gives it back if the host says no.
//!
//! The thing is a list of values by path, `entity.12:3.health`, each a line of JSON. A session sends nothing itself: it
//! says what is to be sent, and the game puts that into its own events. Only fields tagged for it can be edited:
//!
//! ```nya
//! const Event := union { said: String; edited: coedit.Message; };
//! const Monster := struct {
//!     #coedit.Editable
//!     health: s16 = 10;
//!     owner: ?replicate.Player = .none;
//! };
//!
//! // A person moves a slider:
//! session.world_edit(&mut monsters, row, .health, 80)!;
//! // Once a tick that person sends what the pace allows. The rest stays, the newest value of each path:
//! let mut sent: u64 = 0;
//! for letter in session.outgoing() {
//!     if client.say(.edited(letter.message)) is .error(_) { break; }
//!     sent += 1;
//! }
//! session.outgoing_clear(sent);
//! // The host answers what it dropped too, or that person's copy would stay another for good:
//! case .said(word): { _ = session.world_receive(&mut monsters, word.player, &word.event.edited, &mut level); };
//! case .dropped(word): {
//!     _ = session.world_receive(&mut monsters, word.player, &word.event.edited, &mut level, true);
//! };
//! // Some was not even read, so that person starts over:
//! case .unread(player): { session.person_again(player); };
//! // And once a tick:
//! session.newcomers_serve(&host)!;
//! for letter in session.outgoing() { host.tell(letter.to, .edited(letter.message)); }
//! session.outgoing_clear();
//! ```
scope coedit;

const arena := scope "std/arena";
const container := scope "std/container";
const convert := scope "std/convert";
const error := scope "std/error";
const handle := scope "std/handle";
const hash := scope "std/hash";
const io := scope "std/io";
const list := scope "std/list";
const live := scope "std/live";
const log := scope "std/log";
const map := scope "std/map";
const math := scope "std/math";
const memory := scope "std/memory";
const meta := scope "std/meta";
const replicate := scope "engine/replicate";
const serde := scope "std/serde";
const slice := scope "std/slice";
const text := scope "std/text";
const world := scope "engine/world";

const Player := replicate.Player;

pub const PEOPLE_MAX: u64 = 16;
pub const LOCKS_MAX: u64 = 256;
pub const SELECTED_MAX: u64 = 16;
pub const SUBJECT_BYTES_MAX: u64 = 63;
pub const PATH_BYTES_MAX: u64 = 255;
/// So that an edit fits an event of a player's.
pub const VALUE_BYTES_MAX: u64 = 3072;
/// Steps back a person has.
const UNDO_MAX: u64 = 128;
/// A newcomer gets the document in parts of so many bytes.
const PART_BYTES: u64 = 65536;
/// The people and the host's own.
const SELECTIONS_MAX: u64 = PEOPLE_MAX + 1;
/// What a part can come to with its last value, the locks and the selections.
const PART_BYTES_MOST: u64 = 98304;
/// Old values are left where they lie until they are half of it all, and at least this much.
const WASTE_BYTES_MIN: u64 = 1048576;
/// Letters that were sent lie where they are until they are at least this many and as many as those that wait.
const LETTERS_MOVE_MIN: u64 = 64;

/// On a field of an entity: people may edit it. All others are out of their reach, whatever path they send.
pub const Editable := struct {};

pub const Rule := enum u8 {
    /// Whoever writes last is right.
    last_writer;
    /// What one holds nobody else writes.
    locks;
};

pub const Value := struct {
    path: String;
    /// One line of JSON.
    value: String;
};

/// A place and what it holds now, `.none` for one that is gone.
pub const Change := struct {
    path: String;
    value: ?String;
};

pub const Selection := struct {
    person: Player;
    /// The game's own numbers for what is selected.
    selected: Slice(*u64);
};

/// What goes between a person and the host, for a variant of the game's `Event`.
pub const Message := union {
    // To the host.
    edit: struct {
        /// The person's own count, which the answer repeats.
        number: u64;
        change: Change;
    };
    lock: String;
    unlock: String;
    select: Slice(*u64);
    // From the host.
    /// `number` is the author's own.
    applied: struct { sequence: u64; author: Player; number: u64; change: Change; };
    /// The edit does not stand, and this does.
    rejected: struct { number: u64; stands: Change; };
    locked: struct { subject: String; owner: Player; };
    unlocked: String;
    selection: Selection;
    left: Player;
    /// All of it, for one who has just come, in parts. The first one empties what stood there.
    state: struct {
        sequence: u64;
        values: Slice(*Value);
        locks: Slice(*Lock);
        selections: Slice(*Selection);
        is_first: b8;
        is_last: b8;
    };
};

pub const Letter := struct {
    /// What a host tells; a person's goes to the host whatever stands here.
    to: replicate.Listeners;
    message: Message;
    /// The number the session gave it, rising with each letter, so that it is found again by it. It is the session's
    /// own: leave it as it is.
    serial: u64 = 0;
};

pub const Error := union {
    /// Someone else holds it.
    held: Player;
    /// There is nothing of this person's to undo.
    nothing;
    /// Someone wrote over it since, and an undo would take that away.
    written_since;
    /// Not `is_path`, or nothing `subject_of` gives.
    path_invalid;
    /// Longer than `VALUE_BYTES_MAX`, empty, refused by `Options.accepts`, or none for a field of an entity, which
    /// always holds something.
    value_invalid;
    /// `LOCKS_MAX`, `PEOPLE_MAX`, `Options.person_locks_max` or `Options.accounts_max`.
    full;
    /// The host does not know the person, or the message goes the other way.
    not_allowed;
    out_of_memory: arena.OutOfMemory;
};

pub const Lock := struct {
    subject: String;
    owner: Player;
};

/// Who somebody is beyond one visit: the key they proved, or an account's number in the first bytes.
pub const Who := u8[32];

/// What one of them holds of the document: what they wrote and nobody wrote over. It outlasts their visits, and its
/// place goes to another only when it is empty.
const Account := struct {
    who: Who = .{};
    bytes: u64 = 0;
};

/// A value and whose it is, a place in `Session.accounts`, `.none` for what was loaded, for the host's own person and
/// for what a host said.
const Entry := struct {
    path: String;
    value: String;
    author: ?u64;
};

const Person := struct {
    player: Player;
    account: u64;
    /// The first value this person was not sent yet, `.none` once they have them all.
    next: ?u64 = .some(0);
    is_begun: b8 = false;
};

const Selected := struct {
    person: Player;
    numbers: list.Fixed(u64, SELECTED_MAX) = .{};
};

/// An edit of this person's the host has not answered yet, the newest to that path.
const Flying := struct {
    path: String;
    /// `hash.of(path)`, so that the search for a path compares numbers first.
    path_hash: u64;
    newest: u64 = 0;
    /// The newest one before it that was answered.
    answered: u64 = 0;
};

const Undo := struct {
    path: String = "";
    /// Of the edit it takes back.
    number: u64 = 0;
    before: ?String = .none;
    after: ?String = .none;
};

const VALUES: u64 = 0;
const BYTES: u64 = 1;
const LOCKS: u64 = 2;
const EDITS: u64 = 3;
const REJECTED: u64 = 4;
const WAITING: u64 = 5;

const SESSION: live.Kind = .{
    name = "coedit session",
    numbers = .{
        .{ name = "values" },
        .{ name = "texts", unit = .bytes },
        .{ name = "locks" },
        .{ name = "edits" },
        .{ name = "edits rejected" },
        .{ name = "messages to send" },
    },
};

pub const Options := struct {
    name: String = "coedit";
    rule: Rule = .last_writer;
    /// Whether a value may stand at a path of the game's own. Without one a host takes any text there. A path of an
    /// entity is held against the world by `world_receive`.
    accepts: ?fn(path: String, value: ?String) -> b8 = .none;
    bytes_max: u64 = 256 * memory.MEBIBYTE;
    /// What the messages of one tick may take: each of the two memories that hold the letters has this much, since what
    /// stays unsent moves to the other. Half of it is the budget a tick is expected to stay in.
    letters_bytes_max: u64 = 16 * memory.MEBIBYTE;
    /// How many keys the host keeps an account for, `person_bytes_max` of each. A key that wrote something keeps its
    /// account, so a host that admits any key stops at this many, and `person_add` answers `.full` for another.
    accounts_max: u64 = 4096;
    /// What one person at another machine may hold at once.
    person_locks_max: u64 = 32;
    /// How much of the document may be one such person's, by the `who` of `person_add`, however often they come back.
    /// A key costs nothing to make, so this holds against strangers only where the game admits keys it knows.
    person_bytes_max: u64 = 4 * memory.MEBIBYTE;
};

pub const Session := struct {
    options: Options;
    is_host: b8;
    person: Player;
    /// How many edits the host has ordered. Two copies that took them up to one number hold the same, but for what one
    /// of them still waits to hear about.
    sequence: u64 = 0;
    /// Edits this person made at another machine, and those without an answer.
    edits_made: u64 = 0;
    flying: list.DynamicArray(Flying);
    accounts: list.DynamicArray(Account);
    /// Where each key's account stands in `accounts`, by `who_hash`; the first of keys that hash alike.
    accounts_index: map.Map(u64, u32);
    /// Whether two keys hashed alike once, after which an account is also looked for by a walk over all.
    accounts_collided: b8 = false;
    /// What the hashes of this session are keyed by, taken from the context once: stored hashes stay good.
    hash_key: (u64, u64);
    /// By path.
    values: list.DynamicArray(Entry);
    locks: list.Fixed(Lock, LOCKS_MAX) = .{};
    people: list.Fixed(Person, PEOPLE_MAX) = .{};
    selections: list.Fixed(Selected, SELECTIONS_MAX) = .{};
    undos: container.Ring(Undo, UNDO_MAX) = .{};
    /// Where all texts lie, and where they go when too many of them are old.
    texts: arena.Arena;
    spare: arena.Arena;
    /// Bytes the values and locks use, of those in `texts`. The few steps back come on top.
    used: u64 = 0;
    written: u64 = 0;
    /// The letters and changes lie in one of them, and `outgoing_clear` moves what stays into the other.
    letters_memories: arena.Arena[2];
    letters_at: u64 = 0;
    letters: list.DynamicArray(Letter) = .{};
    /// The letters before it were sent. They lie where they are until all of them are, or until they are as many as
    /// those that wait, when what waits moves.
    letters_head: u64 = 0;
    /// The `serial` of the next letter.
    letters_serial: u64 = 0;
    /// The `serial` of the newest letter that a newer one of its `letter_key` takes the place of. An entry of a letter
    /// that went is no harm: it is not found among the letters.
    letters_index: map.Map(u64, u64);
    changes: list.DynamicArray(Change) = .{};
    object: live.Object;
};

/// `into` holds the table of values and what is kept for each person. A host starts with what `values_load` gives it,
/// and everyone else with what it sends.
pub const Session.create := fn(
    into: *mut arena.Arena,
    person: Player,
    is_host: b8,
    options: Options = .{},
    site: meta.Location = meta.caller(),
) -> Result(Session, arena.OutOfMemory) {
    let capacity_bytes := options.bytes_max;
    let mut texts := arena.Arena.create(.{ name = "coedit texts", capacity_bytes }, site)!;
    defer(.error) texts.destroy(site);
    let mut spare := arena.Arena.create(.{ name = "coedit texts spare", capacity_bytes }, site)!;
    defer(.error) spare.destroy(site);
    // A tick's messages are few; what passes the budget is logged.
    let letters_budget: ?u64 = .some(options.letters_bytes_max / 2);
    let mut letters := arena.Arena.create(
        .{
            name = "coedit letters",
            capacity_bytes = options.letters_bytes_max,
            budget_bytes_per_reset = letters_budget,
        },
        site,
    )!;
    defer(.error) letters.destroy(site);
    let letters_spare := arena.Arena.create(
        .{
            name = "coedit letters spare",
            capacity_bytes = options.letters_bytes_max,
            budget_bytes_per_reset = letters_budget,
        },
        site,
    )!;
    return .value(
        .{
            options,
            is_host,
            person,
            values = .create(into, site),
            flying = .create(into, site),
            accounts = .create(into, site),
            accounts_index = .create(into, site),
            hash_key = context.hash_key,
            texts,
            spare,
            letters_memories = .{ letters, letters_spare },
            letters_index = .create(into, site),
            object = context.live.open(&SESSION, options.name, site),
        },
    );
};

#resource.Release
pub const Session.close := fn(session: *mut Session, site: meta.Location = meta.caller()) {
    context.live.close(session.object, site);
    session.texts.destroy(site);
    session.spare.destroy(site);
    for letters in &mut session.letters_memories {
        letters.destroy(site);
    }
};

// WHAT IS EDITED

/// What stands at `path`, until the next call that changes the session.
pub const Session.find := fn(session: *Session, path: String) -> ?String {
    let at := session.place_of(path);
    let is_there := at < session.values.items.count and session.values[at].path == path;
    return if is_there { .some(session.values[at].value) } else { .none };
};

/// The first place not before `path`.
const Session.place_of := fn(session: *Session, path: String) -> u64 {
    let mut low: u64 = 0;
    let mut high := session.values.items.count;
    while low < high limit iterations 64 {
        let middle := low + (high - low) / 2;
        if session.values[middle].path < path {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    return low;
};

/// Whether `path` can name a value: printable ASCII without a space, and for a field of an entity the one spelling
/// `world_path` gives it. With two spellings of one place, a lock on the one would leave the other open.
pub const is_path := fn(path: String) -> b8 {
    if path.count > PATH_BYTES_MAX or not is_printable(path) {
        return false;
    }
    return not text.starts_with(path, ENTITY) or world_split(path) is .some(_);
};

const is_printable := fn(name: String) -> b8 {
    for byte in name.bytes() {
        if *byte <= ' ' or *byte > '~' {
            return false;
        }
    }
    return name.count > 0;
};

/// What `subject_of` could give for some path. Nothing else is worth a lock.
const is_subject := fn(subject: String) -> b8 {
    if not is_printable(subject) or subject_of(subject).count != subject.count {
        return false;
    }
    let .some(named) := text.strip_prefix(subject, ENTITY) else {
        return true;
    };
    return reference_read(named) is .some(_);
};

const is_value := fn(value: ?String) -> b8 {
    let .some(line) := value else {
        return true;
    };
    return line.count > 0 and line.count <= VALUE_BYTES_MAX;
};

const Session.accepts := fn(session: *Session, path: String, value: ?String) -> b8 {
    // Without a value a newcomer's world would keep what its level says, and everyone else's would not.
    if not is_value(value) or (value is .none and text.starts_with(path, ENTITY)) {
        return false;
    }
    return if let .some(rule) := session.options.accepts { rule(path, value) } else { true };
};

/// What of a path one holds: its first two steps, `entity.12:3` of `entity.12:3.health`.
pub const subject_of := fn(path: String) -> String
requires is_printable(path)
{
    let mut dots: u32 = 0;
    let bytes := path.bytes();
    for index in 0 .. math.min(bytes.count, SUBJECT_BYTES_MAX) {
        if bytes[index] == '.' or bytes[index] == '[' {
            dots += 1;
            if dots == 2 {
                return path[0 .. index];
            }
        }
    }
    return path[0 .. math.min(path.count, SUBJECT_BYTES_MAX)];
};

const Session.text_keep := fn(session: *mut Session, source: String) -> Result(String, arena.OutOfMemory) {
    session.written += source.count;
    return arena.print(&mut session.texts, source);
};

const Session.optional_keep := fn(session: *mut Session, source: ?String) -> Result(?String, arena.OutOfMemory) {
    let .some(line) := source else {
        return .value(.none);
    };
    return .value(.some(session.text_keep(line)!));
};

const Session.letters_memory := fn(session: *mut Session) -> *mut arena.Arena {
    return &mut session.letters_memories[session.letters_at];
};

/// Puts `change` into the document. All that can fail comes first, so a failure changes nothing.
const Session.write := fn(
    session: *mut Session,
    change: Change,
    author: ?u64 = .none,
) -> Result(void, arena.OutOfMemory) {
    let at := session.place_of(change.path);
    let is_there := at < session.values.items.count and session.values[at].path == change.path;
    if let .some(value) := change.value {
        let kept := session.text_keep(value)!;
        if is_there {
            session.entry_uncount(at);
            session.values[at].value = kept;
            session.values[at].author = author;
        } else {
            let path := session.text_keep(change.path)!;
            session.values.insert(at, .{ path, value = kept, author })!;
            session.newcomers_shift(at, true);
        }
        let bytes := change.path.count + value.count;
        session.used += bytes;
        if let .some(account) := author {
            session.accounts[account].bytes += bytes;
        }
    } else if is_there {
        session.entry_uncount(at);
        _ = session.values.remove(at);
        session.newcomers_shift(at, false);
    }
    if session.written > WASTE_BYTES_MIN and session.written / 2 > session.used {
        if let .error(failure) := session.texts_compact() {
            // The old texts stay for now. The next write tries again.
            log.warn("no memory to tidy a shared document", .{ written = session.written, reason = failure });
        }
    }
    context.live.set(session.object, VALUES, session.values.items.count);
    context.live.set(session.object, BYTES, session.used);
};

const entry_bytes := fn(entry: *Entry) -> u64 {
    return entry.path.count + entry.value.count;
};

/// Before the value at `at` goes or becomes another's.
const Session.entry_uncount := fn(session: *mut Session, at: u64) {
    let bytes := entry_bytes(&session.values[at]);
    session.used -= bytes;
    if let .some(account) := session.values[at].author {
        session.accounts[account].bytes -= bytes;
    }
};

/// Keeps the place up to which a newcomer has the document when a value before it comes or goes.
const Session.newcomers_shift := fn(session: *mut Session, at: u64, is_insert: b8) {
    for person in &mut session.people {
        if let .some(next) := person.next and at < next {
            person.next = .some(if is_insert { next + 1 } else { next - 1 });
        }
    }
};

/// Copies every text still in use into the other memory and empties this one. A failure changes nothing: the room for
/// all of them is taken at once, before the first one moves.
const Session.texts_compact := fn(session: *mut Session) -> Result(void, arena.OutOfMemory) {
    @trace("coedit.compact") {
        let mut count := session.used;
        for undo in session.undos {
            count += undo.path.count + undo.before.or("").count + undo.after.or("").count;
        }
        for one in session.flying {
            count += one.path.count;
        }
        session.spare.reset();
        let mut mover: Mover = .{ into = session.spare.push_uninitialized(u8, count)! };
        for entry in &mut session.values {
            entry.path = mover.move(entry.path);
            entry.value = mover.move(entry.value);
        }
        for lock in &mut session.locks {
            lock.subject = mover.move(lock.subject);
        }
        for undo in &mut session.undos {
            undo.path = mover.move(undo.path);
            undo.before = mover.optional_move(undo.before);
            undo.after = mover.optional_move(undo.after);
        }
        for one in &mut session.flying {
            one.path = mover.move(one.path);
        }
        let emptied := session.texts;
        session.texts = session.spare;
        session.spare = emptied;
        session.written = count;
    }
};

/// Fills memory that was measured before with one text after the other.
const Mover := struct {
    into: Slice(*mut u8);
    count: u64 = 0;
};

const Mover.move := fn(mover: *mut Mover, source: String) -> String {
    let place := mover.into[mover.count .. mover.count + source.count];
    memory.copy(place, source.bytes());
    mover.count += source.count;
    return String.{ start = place.start, count = place.count };
};

const Mover.optional_move := fn(mover: *mut Mover, source: ?String) -> ?String {
    return .some(mover.move(source?));
};

const optional_print := fn(into: *mut arena.Arena, source: ?String) -> Result(?String, arena.OutOfMemory) {
    let .some(line) := source else {
        return .value(.none);
    };
    return .value(.some(arena.print(into, line)!));
};

/// Fills an empty host's document. It tells nobody: people who come later get it all.
pub const Session.values_load := fn(session: *mut Session, values: Slice(*Value)) -> Result(void, Error)
requires session.is_host and session.people.count == 0
{
    for entry in values {
        if not is_path(entry.path) {
            return .error(.path_invalid);
        }
        if not is_value(.some(entry.value)) {
            return .error(.value_invalid);
        }
    }
    // In the order of the paths each new one goes behind the others: a document of any size loads in one pass. A path
    // that comes twice keeps the later, as the sort is stable.
    let scratch := context.temporary;
    let mark := scratch.scope_begin();
    defer scratch.scope_end(mark);
    let mut sorted := Value[].create(scratch);
    sorted.append(values)!;
    slice.sort_by(sorted.items, fn(left, right) left.path < right.path, .some(arena.scratch(scratch)));
    session.values.reserve(session.values.items.count + sorted.items.count)!;
    for entry in sorted.items {
        session.write(.{ path = entry.path, value = .some(entry.value) })!;
    }
    return .value(.{});
};

// WHAT A PERSON DOES

/// Writes a value, or takes one away with `.none`. It stands here at once; the host has the last word, and a `Change`
/// of `receive` says so when it is another.
pub const Session.edit := fn(session: *mut Session, path: String, value: ?String) -> Result(void, Error) {
    return session.edit_from(path, value, .none);
};

/// `stood` is what an undo writes back where the document held nothing yet.
const Session.edit_from := fn(
    session: *mut Session,
    path: String,
    value: ?String,
    stood: ?String,
) -> Result(void, Error) {
    let before := session.edit_make(path, value)!;
    let undo: Undo = .{
        path = session.text_keep(path)!,
        number = session.edits_made,
        before = if before is .some(_) { before } else { session.optional_keep(stood)! },
        after = session.optional_keep(value)!,
    };
    _ = session.undos.push_overwriting(undo);
    return .value(.{});
};

/// The edit without its step back. Returns what stood there, kept.
const Session.edit_make := fn(session: *mut Session, path: String, value: ?String) -> Result(?String, Error) {
    if not is_path(path) {
        return .error(.path_invalid);
    }
    if not session.accepts(path, value) {
        return .error(.value_invalid);
    }
    if let .some(owner) := session.held_by_other(path, session.person) {
        return .error(.held(owner));
    }
    // Copied before `write`, which may move the texts.
    let before := optional_print(session.letters_memory(), session.find(path))!;
    if session.is_host {
        session.order(session.person, 0, .{ path, value })!;
    } else {
        // An entry whose edit then fails waits for nothing, and goes with the next answer.
        let at := if let .some(there) := session.flying_find(path) {
            there
        } else {
            let kept := session.text_keep(path)!;
            session.flying.push(.{ path = kept, path_hash = hash.of_keyed(kept, session.hash_key) })!;
            session.flying.items.count - 1
        };
        let number := session.edits_made + 1;
        session.letter_push(.everyone, .edit(.{ number, change = .{ path, value } }))!;
        if let .error(failure) := session.write(.{ path, value }) {
            _ = session.letters.pop();
            return .error(.out_of_memory(failure));
        }
        session.edits_made = number;
        session.flying[at].newest = number;
        session.letters_coalesce();
    }
    context.live.add(session.object, EDITS);
    return .value(session.optional_keep(before)!);
};

/// Takes this person's last edit back, unless somebody wrote there since. It is an edit like any other to everyone
/// else, and there is no way forward again. Returns what stands there now, for whatever the document describes; it is
/// valid until `outgoing_clear`.
pub const Session.undo := fn(session: *mut Session) -> Result(Change, Error) {
    let .some(last) := session.undos.pop_newest() else {
        return .error(.nothing);
    };
    if session.find(last.path) != last.after {
        return .error(.written_since);
    }
    if let .error(failure) := session.edit_make(last.path, last.before) {
        // Held for the moment or out of memory: the step stays for another try. What may not be written never may.
        if not (failure is .value_invalid or failure is .path_invalid) {
            _ = session.undos.push_overwriting(last);
        }
        return .error(failure);
    }
    let into := session.letters_memory();
    return .value(.{ path = arena.print(into, last.path)!, value = optional_print(into, last.before)! });
};

/// Asks for `subject`. The host's own person has it when this returns; anyone else once `owner_of` says so.
pub const Session.lock := fn(session: *mut Session, subject: String) -> Result(void, Error) {
    if not is_subject(subject) {
        return .error(.path_invalid);
    }
    if session.is_host {
        return session.lock_order(session.person, subject);
    }
    session.letter_push(.everyone, .lock(subject))!;
    return .value(.{});
};

pub const Session.unlock := fn(session: *mut Session, subject: String) -> Result(void, Error) {
    if session.is_host {
        return session.unlock_order(session.person, subject);
    }
    session.letter_push(.everyone, .unlock(subject))!;
    return .value(.{});
};

pub const Session.owner_of := fn(session: *Session, subject: String) -> ?Player {
    let at := session.lock_find(subject)?;
    return .some(session.locks[at].owner);
};

/// Shows the others what this person has selected, the first `SELECTED_MAX` of it.
pub const Session.select := fn(session: *mut Session, selected: Slice(*u64)) -> Result(void, Error) {
    let shown := selected[0 .. math.min(selected.count, SELECTED_MAX)];
    session.selection_keep(session.person, shown)!;
    if session.is_host {
        session.letter_push(.everyone, .selection(.{ person = session.person, selected = shown }))!;
    } else {
        session.letter_push(.everyone, .select(shown))!;
    }
    session.letters_coalesce();
    return .value(.{});
};

pub const Session.selection_of := fn(session: *Session, person: Player) -> ?Slice(*u64) {
    for index in 0 .. session.selections.count {
        if session.selections[index].person == person {
            return .some(session.selections[index].numbers.view());
        }
    }
    return .none;
};

// WHAT IS KEPT ABOUT PEOPLE

const Session.person_find := fn(session: *Session, person: Player) -> ?u64 {
    for index in 0 .. session.people.count {
        if session.people[index].player == person {
            return .some(index);
        }
    }
    return .none;
};

/// The account of `who`, a new one or the place of an empty one nobody here has when there is none. Keys are found by a
/// hash of them in `accounts_index`; where `Options.accounts_max` stand and none is empty, `.full`.
const Session.account_open := fn(session: *mut Session, who: Who) -> Result(u64, Error) {
    let key := session.who_hash(who);
    if let .some(place) := session.accounts_index.get(key) and session.accounts[u64.(place)].who == who {
        return .value(u64.(place));
    }
    if session.accounts_collided {
        for at in 0 .. session.accounts.items.count {
            if session.accounts[at].who == who {
                return .value(at);
            }
        }
    }
    let mut free: ?u64 = .none;
    for at in 0 .. session.accounts.items.count {
        if session.accounts[at].bytes == 0 and not session.account_is_held(at) {
            free = .some(at);
        }
    }
    if let .some(at) := free {
        session.account_unindex(at);
        session.accounts[at] = .{ who };
        session.account_index(key, at)!;
        return .value(at);
    }
    if session.accounts.items.count >= session.options.accounts_max {
        log.warn(
            "a host keeps no more accounts",
            .{ session = session.options.name, accounts_max = session.options.accounts_max },
        );
        return .error(.full);
    }
    session.accounts.push(.{ who })!;
    let at := session.accounts.items.count - 1;
    session.account_index(key, at)!;
    return .value(at);
};

const Session.who_hash := fn(session: *Session, who: Who) -> u64 {
    let mut hasher := hash.Hasher.create_keyed(session.hash_key);
    hasher.write(who[..]);
    return hasher.finish();
};

/// Whether one of the people here has the account.
const Session.account_is_held := fn(session: *Session, at: u64) -> b8 {
    for person in &session.people {
        if person.account == at {
            return true;
        }
    }
    return false;
};

/// Files the account at `at` under `key`. A key that another account has filed already stays with it, and the walk over
/// all accounts finds the rest.
const Session.account_index := fn(session: *mut Session, key: u64, at: u64) -> Result(void, arena.OutOfMemory) {
    let filed := session.accounts_index.ensure(key, convert.exact(u32, at))!;
    if not filed.is_new and u64.(*filed.value) != at {
        session.accounts_collided = true;
    }
};

/// Takes the account at `at` out of the index, before its place is another key's.
const Session.account_unindex := fn(session: *mut Session, at: u64) {
    let key := session.who_hash(session.accounts[at].who);
    if session.accounts_index.get(key) == .some(convert.exact(u32, at)) {
        _ = session.accounts_index.remove(key);
    }
};

const Session.account_of := fn(session: *Session, person: Player) -> ?u64 {
    let at := session.person_find(person)?;
    return .some(session.people[at].account);
};

const Session.flying_find := fn(session: *Session, path: String) -> ?u64 {
    let path_hash := hash.of_keyed(path, session.hash_key);
    for at in 0 .. session.flying.items.count {
        if session.flying[at].path_hash == path_hash and session.flying[at].path == path {
            return .some(at);
        }
    }
    return .none;
};

/// Whether an answer to this person's edit `number`, 0 for word of another's, comes before that of a newer edit of
/// theirs to the same place. That one ends as what stands, or its own answer says what does, so nothing else is written
/// over it meanwhile.
const Session.is_outrun := fn(session: *Session, path: String, number: u64) -> b8 {
    let .some(at) := session.flying_find(path) else {
        return false;
    };
    return number < session.flying[at].newest;
};

/// The host answered the edit `number`, and with it those before that never left. Refused, they are no steps to take
/// back.
const Session.answer_note := fn(session: *mut Session, path: String, number: u64, is_refused: b8) {
    let mut answered: u64 = 0;
    if let .some(at) := session.flying_find(path) {
        answered = session.flying[at].answered;
        if number < session.flying[at].newest {
            session.flying[at].answered = math.max(answered, number);
        } else {
            _ = session.flying.remove_swap(at);
        }
    }
    if is_refused {
        session.undos_forget(path, answered, number);
    }
};

const Session.lock_find := fn(session: *Session, subject: String) -> ?u64 {
    for index in 0 .. session.locks.count {
        if session.locks[index].subject == subject {
            return .some(index);
        }
    }
    return .none;
};

const Session.held_by_other := fn(session: *Session, path: String, author: Player) -> ?Player {
    if session.options.rule != .locks {
        return .none;
    }
    let owner := session.owner_of(subject_of(path))?;
    return if owner == author { .none } else { .some(owner) };
};

const Session.lock_set := fn(session: *mut Session, subject: String, owner: Player) -> Result(void, Error) {
    if let .some(at) := session.lock_find(subject) {
        session.locks[at].owner = owner;
        return .value(.{});
    }
    if session.locks.count == LOCKS_MAX {
        return .error(.full);
    }
    let kept := session.text_keep(subject)!;
    session.used += kept.count;
    _ = session.locks.push(.{ subject = kept, owner });
    context.live.set(session.object, LOCKS, session.locks.count);
    return .value(.{});
};

const Session.lock_clear := fn(session: *mut Session, subject: String) {
    if let .some(at) := session.lock_find(subject) {
        session.used -= session.locks[at].subject.count;
        _ = session.locks.remove_swap(at);
        context.live.set(session.object, LOCKS, session.locks.count);
    }
};

const Session.selection_keep := fn(
    session: *mut Session,
    person: Player,
    selected: Slice(*u64),
) -> Result(void, Error) {
    let mut place := session.selections.count;
    for index in 0 .. session.selections.count {
        if session.selections[index].person == person {
            place = index;
        }
    }
    if place == session.selections.count and session.selections.push(.{ person }) is .error(_) {
        return .error(.full);
    }
    let kept := &mut session.selections[place].numbers;
    kept.clear();
    for number in selected[0 .. math.min(selected.count, SELECTED_MAX)] {
        _ = kept.push(*number);
    }
    return .value(.{});
};

const Session.selection_forget := fn(session: *mut Session, person: Player) {
    session.selections.retain(fn[person](kept) kept.person != person);
};

// THE HOST

/// Puts an edit in its place in the order and tells everyone, its author too. `number` is the author's own.
const Session.order := fn(session: *mut Session, author: Player, number: u64, change: Change) -> Result(void, Error) {
    // Told first: a write nobody hears of would leave this copy unlike all others for good.
    session.letter_push(.everyone, .applied(.{ sequence = session.sequence + 1, author, number, change }))!;
    if let .error(failure) := session.write(change, session.account_of(author)) {
        _ = session.letters.pop();
        return .error(.out_of_memory(failure));
    }
    session.sequence += 1;
    session.letters_coalesce();
    return .value(.{});
};

const Session.lock_order := fn(session: *mut Session, author: Player, subject: String) -> Result(void, Error) {
    if let .some(owner) := session.owner_of(subject) and owner != author {
        if author != session.person {
            // Only who asked is told whose it is.
            session.letter_push(.player(author), .locked(.{ subject, owner }))!;
        }
        return .error(.held(owner));
    }
    if author != session.person and session.owner_of(subject) is .none
        and session.locks_count(author) >= session.options.person_locks_max {
            session.letter_push(.player(author), .unlocked(subject))!;
            return .error(.full);
        }
    session.letter_push(.everyone, .locked(.{ subject, owner = author }))!;
    if let .error(failure) := session.lock_set(subject, author) {
        _ = session.letters.pop();
        if author != session.person {
            session.letter_push(.player(author), .unlocked(subject))!;
        }
        return .error(failure);
    }
    return .value(.{});
};

const Session.locks_count := fn(session: *Session, owner: Player) -> u64 {
    let mut count: u64 = 0;
    for lock in session.locks {
        if lock.owner == owner {
            count += 1;
        }
    }
    return count;
};

/// Letting go of what one does not hold is nothing.
const Session.unlock_order := fn(session: *mut Session, author: Player, subject: String) -> Result(void, Error) {
    if session.owner_of(subject) == .some(author) {
        session.letter_push(.everyone, .unlocked(subject))!;
        session.lock_clear(subject);
    }
    return .value(.{});
};

/// Lets a person in. `newcomers_serve` sends them the document. `who` says who they are when they come back as another
/// `Player`, for `Options.person_bytes_max`: the key their connection proved, `Server.players`, or an account. All who
/// come without one share what one person may write.
pub const Session.person_add := fn(session: *mut Session, person: Player, who: Who = .{}) -> Result(void, Error)
requires session.is_host and person != session.person
{
    if session.person_find(person) is .some(_) {
        return .value(.{});
    }
    if session.people.count == PEOPLE_MAX {
        return .error(.full);
    }
    _ = session.people.push(.{ player = person, account = session.account_open(who)! });
    log.info("someone edits too", .{ session = session.options.name, person = u32.(person) });
    return .value(.{});
};

/// Sends a person all of the document again, one whose messages were lost unread. Edits without an answer they
/// send again on their own. A lock asked for, one let go and a selection are lost, and theirs to ask for again.
pub const Session.person_again := fn(session: *mut Session, person: Player)
requires session.is_host
{
    if let .some(at) := session.person_find(person) {
        session.people[at].next = .some(0);
        session.people[at].is_begun = false;
    }
};

/// Sends whoever does not have all of the document yet as much of it as there is room for on the way to them, half of
/// what is free, so that what others edit meanwhile still gets through. Once a tick; it costs nothing when nobody is
/// new.
pub const Session.newcomers_serve := fn(
    session: *mut Session,
    host: *replicate.Server($E, $Input, $Event, $C),
) -> Result(void, Error)
requires session.is_host
{
    for index in 0 .. session.people.count {
        if session.people[index].next is .none {
            continue;
        }
        let room := host.room(session.people[index].player);
        let mut bytes := room.bytes / 2;
        for _ in 0 .. room.messages / 2 {
            if bytes < PART_BYTES_MOST or session.people[index].next is .none {
                break;
            }
            session.part_push(index)!;
            bytes -= PART_BYTES_MOST;
        }
    }
    return .value(.{});
};

/// The next part for the person at `index`. A value that changes later goes to them as to everyone, after this one.
const Session.part_push := fn(session: *mut Session, index: u64) -> Result(void, Error) {
    let mark := context.temporary.scope_begin();
    defer context.temporary.scope_end(mark);
    let person := session.people[index];
    let start := person.next.or(0);
    let count := session.values.items.count;
    let mut end := start;
    let mut bytes: u64 = 0;
    // What a value takes when it is read counts too, since many short ones are long there.
    while end < count and bytes < PART_BYTES limit iterations count {
        bytes += entry_bytes(&session.values[end]) + meta.size_of(Value);
        end += 1;
    }
    let mut values := list.DynamicArray(Value).create(context.temporary);
    values.reserve(end - start)!;
    for entry in session.values[start .. end] {
        values.push(.{ path = entry.path, value = entry.value })!;
    }
    let mut selections := list.DynamicArray(Selection).create(context.temporary);
    let mut locks: Slice(*Lock) = .{};
    if not person.is_begun {
        locks = session.locks.view();
        for shown in &session.selections {
            selections.push(.{ person = shown.person, selected = shown.numbers.view() })!;
        }
    }
    let part: Message = .state(
        .{
            sequence = session.sequence,
            values = values.items,
            locks,
            selections = selections.items,
            is_first = not person.is_begun,
            is_last = end == count,
        },
    );
    session.letter_push(.player(person.player), part)!;
    session.people[index].is_begun = true;
    session.people[index].next = if end == count { .none } else { .some(end) };
    return .value(.{});
};

/// Lets a person go, with all they held. After a failure they are still here, for another try.
pub const Session.person_remove := fn(session: *mut Session, person: Player) -> Result(void, Error)
requires session.is_host
{
    let .some(at) := session.person_find(person) else {
        return .value(.{});
    };
    // From the last one down, since the last takes the place of one that goes.
    let held := session.locks.count;
    for back in 0 .. held {
        let index := held - 1 - back;
        if session.locks[index].owner == person {
            session.letter_push(.everyone, .unlocked(session.locks[index].subject))!;
            session.used -= session.locks[index].subject.count;
            _ = session.locks.remove_swap(index);
        }
    }
    context.live.set(session.object, LOCKS, session.locks.count);
    session.letter_push(.everyone, .left(person))!;
    session.selection_forget(person);
    _ = session.people.remove_swap(at);
    return .value(.{});
};

// MESSAGES

/// Copies what the message points to, so it stands until `outgoing_clear` whatever becomes of the document.
const Session.letter_push := fn(
    session: *mut Session,
    to: replicate.Listeners,
    message: Message,
) -> Result(void, arena.OutOfMemory) {
    if session.letters.items.count == 0 and session.letters.capacity == 0 {
        session.letters = .create(session.letters_memory());
    }
    let serial := session.letters_serial;
    session.letters.push(.{ to, message = serde.plain_copy(&message, session.letters_memory())!, serial })!;
    session.letters_serial += 1;
    context.live.set(session.object, WAITING, session.letters.items.count - session.letters_head);
};

/// Takes out what the newest letter makes old: of a slider dragged for a tick, only where it ended is sent. The older
/// letter is found by its `letter_key` in `letters_index` and not by a walk over all the letters.
const Session.letters_coalesce := fn(session: *mut Session) {
    let count := session.letters.items.count;
    if count > session.letters_head {
        session.letter_older_take(&session.letters[count - 1]);
    }
    context.live.set(session.object, WAITING, session.letters.items.count - session.letters_head);
};

/// `newer` is the last letter. There is one older letter at most that it takes the place of, since that one took out
/// those before it.
const Session.letter_older_take := fn(session: *mut Session, newer: *Letter) {
    let .some(key) := letter_key(newer, session.hash_key) else {
        return;
    };
    let serial := newer.serial;
    // A letter that cannot be filed is sent as it is.
    let .value(filed) := session.letters_index.ensure(key, serial) else {
        return;
    };
    if filed.is_new {
        return;
    }
    let older := *filed.value;
    *filed.value = serial;
    let .some(place) := session.letter_place(older) else {
        return;
    };
    let last := session.letters.items.count - 1;
    if is_replaced(&session.letters[place], &session.letters[last]) {
        _ = session.letters.remove(place);
    }
};

/// Where the letter of `serial` stands among those that wait, which lie in the order of their serials.
const Session.letter_place := fn(session: *Session, serial: u64) -> ?u64 {
    let mut low := session.letters_head;
    let mut high := session.letters.items.count;
    while low < high limit iterations 64 {
        let middle := low + (high - low) / 2;
        let found := session.letters[middle].serial;
        if found == serial {
            return .some(middle);
        }
        if found < serial {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    return .none;
};

/// What makes a letter take the place of an older one: a hash of its kind and of the path or the person it is about,
/// `.none` for a letter that takes the place of none. `is_replaced` is the exact test; this finds the candidate.
const letter_key := fn(letter: *Letter, hash_key: (u64, u64)) -> ?u64 {
    let mut hasher := hash.Hasher.create_keyed(hash_key);
    switch &letter.message {
        case .edit(now): {
            hasher.write_word(1);
            hasher.write(now.change.path.bytes());
        };
        case .applied(now): {
            hasher.write_word(2);
            hasher.write_word(u64.(u32.(now.author)));
            hasher.write(now.change.path.bytes());
        };
        case .selection(now): {
            hasher.write_word(3);
            hasher.write_word(u64.(u32.(now.person)));
        };
        case .select(_): { hasher.write_word(4); };
        case _: { return .none; };
    }
    return .some(hasher.finish());
};

const is_replaced := fn(older: *Letter, newer: *Letter) -> b8 {
    if older.to != newer.to {
        return false;
    }
    if let .edit(now) := newer.message and let .edit(before) := older.message {
        return now.change.path == before.change.path;
    }
    // Another author's stays, since that one waits for an answer. So does each `.rejected`: an edit between two of them
    // may have been taken, and each takes out its own steps back.
    if let .applied(now) := newer.message and let .applied(before) := older.message {
        return now.author == before.author and now.change.path == before.change.path;
    }
    if let .selection(now) := newer.message and let .selection(before) := older.message {
        return now.person == before.person;
    }
    return newer.message is .select(_) and older.message is .select(_);
};

/// What is to be sent, in this order.
pub const Session.outgoing := fn(session: *Session) -> Slice(*Letter) {
    return session.letters.items[session.letters_head..];
};

/// The first `sent` letters are gone, all of them unless it is told, and the others wait for the next time. Those
/// that wait stay where they lie, until all are sent and the memory is emptied, or until moving them is worth it.
pub const Session.outgoing_clear := fn(session: *mut Session, sent: ?u64 = .none) {
    let waiting := session.letters.items.count - session.letters_head;
    let gone := math.min(sent.or(waiting), waiting);
    session.changes = .{};
    session.letters_head += gone;
    if session.letters_head == session.letters.items.count {
        session.letters_forget();
    } else if session.letters_is_worth_moving() {
        session.letters_compact();
    }
    context.live.set(session.object, WAITING, waiting - gone);
};

/// Every letter was sent: nothing stands in the memory of the letters any more.
const Session.letters_forget := fn(session: *mut Session) {
    session.letters = .{};
    session.letters_head = 0;
    session.letters_index.clear();
    session.letters_memory().reset();
};

/// Moving the letters that wait costs what they take, so it is done once the letters before them are as many, which
/// makes it cost a copy for each letter in all; or once the memory holds more than a tick is expected to take.
const Session.letters_is_worth_moving := fn(session: *mut Session) -> b8 {
    let waiting := session.letters.items.count - session.letters_head;
    if session.letters_head >= LETTERS_MOVE_MIN and session.letters_head >= waiting {
        return true;
    }
    return session.letters_memory().used_bytes >= session.options.letters_bytes_max / 2;
};

/// Copies the letters that wait into the other memory, which becomes the memory of the letters.
const Session.letters_compact := fn(session: *mut Session) {
    if session.letters_move(session.letters_head) is .error(_) {
        // They stay where they are, and are moved another time.
        return;
    }
    session.letters_head = 0;
    session.letters_index_rebuild();
};

const Session.letters_move := fn(session: *mut Session, gone: u64) -> Result(void, arena.OutOfMemory) {
    let next := 1 - session.letters_at;
    let into := &mut session.letters_memories[next];
    into.reset();
    let mut kept: list.DynamicArray(Letter) = .{};
    if gone < session.letters.items.count {
        kept = .create(into);
        kept.reserve(session.letters.items.count - gone)!;
        for letter in session.letters[gone .. session.letters.items.count] {
            kept.push(.{ to = letter.to, message = serde.plain_copy(&letter.message, into)!, serial = letter.serial })!;
        }
    }
    session.letters = kept;
    session.letters_memories[session.letters_at].reset();
    session.letters_at = next;
    return .value(.{});
};

/// Files the letters again, after they moved: of each kind the newest.
const Session.letters_index_rebuild := fn(session: *mut Session) {
    session.letters_index.clear();
    for index in 0 .. session.letters.items.count {
        let letter := &session.letters[index];
        let .some(key) := letter_key(letter, session.hash_key) else {
            continue;
        };
        if session.letters_index.put(key, letter.serial) is .error(_) {
            log.warn(
                "letters are sent as they are, for none is left to file them",
                .{ session = session.options.name },
            );
            return;
        }
    }
};

/// Takes a message, from a person at the host and from the host anywhere else. What it returns has changed here and
/// stands until `outgoing_clear`: apply it to what the document describes. A message that is refused changes nothing.
///
/// `is_dropped` is for a message the host's server gave up as `.dropped`: an edit is answered with what stands, and
/// anything else is as if it was never sent. When paths name entities of a world, `world_receive` is the call.
pub const Session.receive := fn(
    session: *mut Session,
    from: Player,
    message: *Message,
    is_dropped: b8 = false,
) -> Slice(*Change) {
    return session.message_take(from, message, is_dropped, .none);
};

/// `stood` is what a refused edit is answered with where the document holds nothing.
const Session.message_take := fn(
    session: *mut Session,
    from: Player,
    message: *Message,
    is_refused: b8,
    stood: ?String,
) -> Slice(*Change) {
    session.changes = .create(session.letters_memory());
    let taken := if session.is_host {
        session.host_take(from, message, is_refused, stood)
    } else {
        session.person_take(message)
    };
    if let .error(failure) := taken {
        context.live.failed(session.object, f"{failure:?}");
        log.warn("a message of a shared document was refused", .{ from = u32.(from), why = f"{failure:?}" });
    }
    return session.changes.items;
};

const Session.changed := fn(session: *mut Session, change: Change) -> Result(void, arena.OutOfMemory) {
    let into := session.letters_memory();
    session.changes.push(.{ path = arena.print(into, change.path)!, value = optional_print(into, change.value)! })!;
};

const Session.host_take := fn(
    session: *mut Session,
    from: Player,
    message: *Message,
    is_refused: b8,
    stood: ?String,
) -> Result(void, Error) {
    if session.person_find(from) is .none {
        return .error(.not_allowed);
    }
    if is_refused and not (*message is .edit(_)) {
        return .value(.{});
    }
    switch *message {
        case .edit(asked): {
            let number := asked.number;
            let change := asked.change;
            // No session sends such a path, so nobody waits for an answer.
            if not is_path(change.path) {
                return .error(.path_invalid);
            }
            let is_allowed := not is_refused and session.accepts(change.path, change.value)
                and session.held_by_other(change.path, from) is .none and session.has_room(from, &change);
            if not is_allowed or session.order(from, number, change) is .error(_) {
                context.live.add(session.object, REJECTED);
                let stands := session.find(change.path);
                let value := if stands is .some(_) { stands } else { stood };
                let word: Message = .rejected(.{ number, stands = .{ path = change.path, value } });
                session.letter_push(.player(from), word)!;
                session.letters_coalesce();
                return .value(.{});
            }
            context.live.add(session.object, EDITS);
            session.changed(change)!;
        };
        case .lock(subject): {
            if not is_subject(subject) {
                return .error(.path_invalid);
            }
            // Someone else having it is no fault, and neither is having too many. The asker was told.
            switch session.lock_order(from, subject) {
                case .value(_), .error(.held(_)), .error(.full): {};
                case .error(failure): { return .error(failure); };
            }
        };
        case .unlock(subject): { session.unlock_order(from, subject)!; };
        case .select(selected): {
            session.selection_keep(from, selected)!;
            let shown := selected[0 .. math.min(selected.count, SELECTED_MAX)];
            session.letter_push(.everyone, .selection(.{ person = from, selected = shown }))!;
            session.letters_coalesce();
        };
        case _: { return .error(.not_allowed); };
    }
    return .value(.{});
};

/// Whether the document may hold `change` as `author`'s, by `Options.person_bytes_max`.
const Session.has_room := fn(session: *mut Session, author: Player, change: *Change) -> b8 {
    let .some(value) := change.value else {
        return true;
    };
    let .some(account) := session.account_of(author) else {
        return false;
    };
    // What it takes the place of, when that is theirs as well.
    let at := session.place_of(change.path);
    let is_own := at < session.values.items.count and session.values[at].path == change.path
        and session.values[at].author == .some(account);
    let freed := if is_own { entry_bytes(&session.values[at]) } else { 0 };
    let bytes := session.accounts[account].bytes - freed + change.path.count + value.count;
    // One at the most they may have can still make it less.
    return bytes <= session.options.person_bytes_max or bytes <= session.accounts[account].bytes;
};

/// A host can be no friend either, and what this copy holds has to be fit for its own checks.
const is_change := fn(change: *Change) -> b8 {
    return is_path(change.path) and is_value(change.value);
};

const Session.person_take := fn(session: *mut Session, message: *Message) -> Result(void, Error) {
    switch *message {
        case .applied(ordered): {
            // Already in the state this person came with.
            if ordered.sequence <= session.sequence {
                return .value(.{});
            }
            if not is_change(&ordered.change) {
                return .error(.path_invalid);
            }
            let number := if ordered.author == session.person { ordered.number } else { 0 };
            let is_outrun := session.is_outrun(ordered.change.path, number);
            if not is_outrun {
                session.write(ordered.change)!;
            }
            session.sequence = ordered.sequence;
            if ordered.author == session.person {
                session.answer_note(ordered.change.path, number, false);
            }
            if not is_outrun {
                session.changed(ordered.change)!;
            }
        };
        case .rejected(refused): {
            let number := refused.number;
            let stands := refused.stands;
            if not is_change(&stands) {
                return .error(.path_invalid);
            }
            context.live.add(session.object, REJECTED);
            let is_outrun := session.is_outrun(stands.path, number);
            if not is_outrun {
                session.write(stands)!;
            }
            session.answer_note(stands.path, number, true);
            if not is_outrun {
                session.changed(stands)!;
            }
        };
        case .locked(lock): { session.lock_set(lock.subject, lock.owner)!; };
        case .unlocked(subject): { session.lock_clear(subject); };
        case .selection(shown): { session.selection_keep(shown.person, shown.selected)!; };
        case .left(person): { session.selection_forget(person); };
        case .state(part): {
            if part.is_first {
                // What this person did and nobody answered goes to the host again, and stands here until it is.
                let waiting := session.flying_again()!;
                // Steps back from another document would write its values into this one.
                session.values.clear();
                session.undos.clear();
                session.locks.clear();
                session.selections.clear();
                session.used = 0;
                // What is ordered from here on comes on its own, in between the parts.
                session.sequence = part.sequence;
                for lock in part.locks {
                    session.lock_set(lock.subject, lock.owner)!;
                }
                for shown in part.selections {
                    session.selection_keep(shown.person, shown.selected)!;
                }
                for change in waiting {
                    session.write(*change)!;
                }
            }
            for entry in part.values {
                let change: Change = .{ path = entry.path, value = .some(entry.value) };
                if not is_change(&change) {
                    return .error(.path_invalid);
                }
                if session.is_outrun(change.path, 0) {
                    continue;
                }
                session.write(change)!;
                session.changed(change)!;
            }
            if part.is_last {
                log.info("the shared document is whole", .{ values = session.values.items.count });
            }
        };
        case _: { return .error(.not_allowed); };
    }
    return .value(.{});
};

/// Pushes a letter for each edit without an answer, with what stands here now, and returns those.
const Session.flying_again := fn(session: *mut Session) -> Result(Slice(*Change), arena.OutOfMemory) {
    let into := session.letters_memory();
    let mut waiting := list.DynamicArray(Change).create(into);
    for at in 0 .. session.flying.items.count {
        let one := session.flying[at];
        if one.newest == 0 {
            continue;
        }
        let change: Change = .{
            path = arena.print(into, one.path)!,
            value = optional_print(into, session.find(one.path))!,
        };
        waiting.push(change)!;
        session.letter_push(.everyone, .edit(.{ number = one.newest, change }))!;
        session.letters_coalesce();
    }
    return .value(waiting.items);
};

/// Takes out the steps of the edits to `path` after `after` and up to `until`, which the host refused. What stood
/// before the first of them is what the next step there goes back to.
const Session.undos_forget := fn(session: *mut Session, path: String, after: u64, until: u64) {
    let count := session.undos.count;
    let mut stays: u64 = 0;
    let mut before: ?String = .none;
    let mut is_gap := false;
    for index in 0 .. count {
        let mut undo := session.undos[index];
        if undo.path == path {
            if undo.number > after and undo.number <= until {
                before = if is_gap { before } else { undo.before };
                is_gap = true;
                continue;
            }
            if is_gap {
                undo.before = before;
                is_gap = false;
            }
        }
        session.undos[stays] = undo;
        stays += 1;
    }
    for _ in stays .. count {
        _ = session.undos.pop_newest();
    }
};

// A WORLD AS WHAT IS EDITED

const ENTITY := "entity.";

/// The path of a field of an entity: `entity.12:3.health`, its slot and the generation in it, so that an edit never
/// meets another entity that came to stand there. In `context.temporary`.
pub const world_path := fn(named: replicate.Reference, E: type, $field: meta.Field(E)) -> String
requires meta.tag_find(field, Editable) is .some(_)
{
    return f"{ENTITY}{named.slot}:{named.generation}.{field.name}";
};

/// What holds an entity, for `lock`: `entity.12:3`. In `context.temporary`.
pub const world_subject := fn(named: replicate.Reference) -> String {
    return f"{ENTITY}{named.slot}:{named.generation}";
};

/// The entity and the field a path names, `.none` for any other path and any other spelling.
const world_split := fn(path: String) -> ?(replicate.Reference, String) {
    let (named, name) := text.cut(text.strip_prefix(path, ENTITY)?, '.')?;
    let reference := reference_read(named)?;
    return if name.count == 0 { .none } else { .some((reference, name)) };
};

const reference_read := fn(named: String) -> ?replicate.Reference {
    let (slot_text, generation_text) := text.cut(named, ':')?;
    let slot := number_read(slot_text)?;
    let generation := number_read(generation_text)?;
    // No entity has generation 0.
    return if generation == 0 { .none } else { .some(.{ slot, generation }) };
};

/// Digits without a sign and without a zero before them, the one way a number is written here.
const number_read := fn(digits: String) -> ?u32 {
    let bytes := digits.bytes();
    if bytes.count == 0 or (bytes[0] == '0' and bytes.count > 1) {
        return .none;
    }
    for byte in bytes {
        if *byte < '0' or *byte > '9' {
            return .none;
        }
    }
    return u32.parse(digits).value();
};

/// Edits a field of an entity for everyone. The world follows with the changes `world_receive` applies, and here at
/// once.
pub const Session.world_edit := fn(
    session: *mut Session,
    kept: *mut world.World($E),
    row: world.Row(*mut world.World(E)),
    $field: meta.Field(E),
    value: field.type,
) -> Result(void, Error)
requires meta.tag_find(field, Editable) is .some(_)
{
    let mut line := text.Buffer.create(context.temporary);
    if serde.json_write(&mut line, value) is .error(_) {
        return .error(.value_invalid);
    }
    let named: replicate.Reference = .{ slot = row.slot, generation = row.handle().generation };
    let path := world_path(named, E, field);
    session.edit_from(path, .some(line.view()), world_value(kept, path))!;
    *kept[row.handle()].at(field) = value;
    return .value(.{});
};

pub const ApplyError := union {
    /// The path is no field of an entity that is there, or one nobody may edit. It may be the game's own.
    not_there;
    value: serde.Error;
};

/// The row and the name of the field a path means in this world, whether or not there is such a field.
const world_find := fn(kept: *mut world.World($E), path: String) -> ?(world.Row(*mut world.World(E)), String) {
    let (named, name) := world_split(path)?;
    let entity: handle.Handle(E) = .{ slot = named.slot, generation = named.generation };
    return .some((kept.find(entity)?, name));
};

/// Reads what `change` puts into the field it names, and writes it when `is_written`. Touches nothing else.
const world_take := fn(
    kept: *mut world.World($E),
    change: *Change,
    into: *mut arena.Arena,
    is_written: b8,
) -> Result(void, ApplyError) {
    let (row, name) := world_find(kept, change.path).or_error(.not_there)!;
    unroll for field in meta.fields(E) {
        if meta.tag_find(field, Editable) is .some(_) {
            if name == field.name {
                let value: field.type = if let .some(line) := change.value {
                    serde.json_parse(field.type, line.bytes(), into, change.path)!
                } else {
                    meta.field_default(field).or(meta.default(field.type))
                };
                if is_written {
                    *row.at(field) = value;
                }
                return .value(.{});
            }
        }
    }
    return .error(.not_there);
};

/// Writes a change into the field it names and touches nothing else. A value that was taken away gives the field its
/// default. Everyone's worlds were loaded from one level, so a slot and its generation are the same entity everywhere.
pub const world_apply := fn(
    kept: *mut world.World($E),
    change: *Change,
    into: *mut arena.Arena,
) -> Result(void, ApplyError) {
    return world_take(kept, change, into, true);
};

/// What the field at `path` holds in the world, as the document would hold it. In `context.temporary`.
const world_value := fn(kept: *mut world.World($E), path: String) -> ?String {
    let (row, name) := world_find(kept, path)?;
    unroll for field in meta.fields(E) {
        if meta.tag_find(field, Editable) is .some(_) {
            if name == field.name {
                let mut line := text.Buffer.create(context.temporary);
                let is_written := serde.json_write(&mut line, *row.at(field)) is .value(_);
                return if is_written { .some(line.view()) } else { .none };
            }
        }
    }
    return .none;
};

/// `receive` for a document that describes a world. An edit the world would not take is refused before the document
/// holds it, and what does change is in the world when this returns. The changes it returns are for the game's own
/// paths; those of entities are among them, and done. `into` holds the texts of the fields.
pub const Session.world_receive := fn(
    session: *mut Session,
    kept: *mut world.World($E),
    from: Player,
    message: *Message,
    into: *mut arena.Arena,
    is_dropped: b8 = false,
) -> Slice(*Change) {
    let mut is_refused := is_dropped;
    let mut stood: ?String = .none;
    if session.is_host and let .edit(asked) := *message
        and text.starts_with(asked.change.path, ENTITY) {
            let change := asked.change;
            is_refused = is_refused or not is_value(change.value)
                or world_take(kept, &change, context.temporary, false) is .error(_);
            stood = world_value(kept, change.path);
        }
    let changes := session.message_take(from, message, is_refused, stood);
    for change in changes {
        if not text.starts_with(change.path, ENTITY) {
            continue;
        }
        if let .error(failure) := world_apply(kept, change, into) {
            log.warn("a change found no place in this world", .{ path = change.path, why = f"{failure:?}" });
        }
    }
    return changes;
};

// LOOKING AT IT

pub const Session.format := fn(session: *Session, out: *mut io.Writer, _: text.Options) -> Result(void, error.Error) {
    let side := if session.is_host { "host" } else { "with a host" };
    out.write(f"{session.options.name}, {side}: {session.values.items.count} values, edit {session.sequence}\n")!;
    for lock in session.locks {
        out.write(f"  {lock.subject} is held by {u32.(lock.owner)}\n")!;
    }
    for shown in session.selections {
        out.write(f"  {u32.(shown.person)} has {shown.numbers.count} selected\n")!;
    }
};
