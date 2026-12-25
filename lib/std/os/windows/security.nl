//! Who this program runs as, and who else may read or change what it opens. The files and pipes beside this one ask here.
scope security;

const code := scope "std/os/windows/code";
const atomic := scope "std/atomic";
const convert := scope "std/convert";
const meta := scope "std/meta";
const raw := scope "std/os/raw";
const storage := scope "std/memory";
const text := scope "std/text";
const thread := scope "std/os/windows/thread";

const TERMINATOR := "\0";

/// The text of an identity is at most 184 bytes.
const IDENTITY_TEXT_BYTES_MAX: u64 = 184;

const KNOWN_UNASKED: u32 = 0;
const KNOWN_ASKING: u32 = 1;
const KNOWN_READY: u32 = 2;

/// Stands for this program's token, as long as it runs.
const OWN_TOKEN: u64 = 0xFFFFFFFFFFFFFFFC;
const TOKEN_USER: s32 = 1;
const TOKEN_OWNER: s32 = 4;

/// What a handle is, as `GetSecurityInfo` asks.
pub const FILE_OBJECT: s32 = 1;
pub const KERNEL_OBJECT: s32 = 6;

const OWNER_INFORMATION: u32 = 1;
const LIST_INFORMATION: u32 = 4;
const LIST_PROTECTED: u32 = 0x80000000;
const LIST_UNPROTECTED: u32 = 0x20000000;
const DESCRIPTOR_REVISION: u32 = 1;
const DESCRIPTOR_LIST_PROTECTED: u16 = 0x1000;

const ENTRY_ALLOWS: u8 = 0;
const ENTRY_ALLOWS_ON_CONDITION: u8 = 9;
/// The entry is for what a directory will hold and not for the directory.
const ENTRY_INHERIT_ONLY: u8 = 8;
/// Where an entry's identity starts.
const ENTRY_IDENTITY: u64 = 8;

/// To read the contents, or anything.
const RIGHTS_READ: u32 = 0x90000001;
/// To write or append, to delete it or what it holds, to change its list or its owner, or anything. A file in a
/// directory whose entries another may delete can be replaced by theirs.
const RIGHTS_WRITE: u32 = 0x500D0046;

const IDENTITY_SYSTEM: s32 = 22;
const IDENTITY_ADMINISTRATORS: s32 = 26;
/// Whoever the owner is.
const IDENTITY_OWNER_RIGHTS: s32 = 71;

/// `S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464`, the installer of the system, which owns its own
/// directories and is no user.
const INSTALLER: InstallerIdentity = .{};

/// The words an identity of 68 bytes, the longest, takes with the 16 bytes at most that point at it.
const IDENTITY_WORDS: u64 = 10;

@c_layout
pub const SecurityAttributes := struct {
    bytes: u32 = 24;
    descriptor: ?*mut u8 = .none;
    is_inherited: s32 = 0;
};

/// `TOKEN_USER` and `TOKEN_OWNER` alike, the identity itself behind the pointer in the same room.
@c_layout
const TokenIdentity := struct {
    identity: ?*u8 = .none;
    room: u64[IDENTITY_WORDS] = .{};
};

@c_layout
const InstallerIdentity := struct {
    revision: u8 = 1;
    part_count: u8 = 6;
    authority: u8[6] = .{ 0, 0, 0, 0, 0, 5 };
    parts: u32[6] = .{ 80, 956008885, 3418522649, 1831038044, 1853292631, 2271478464 };
};

/// The head of an access list. This one alone grants nobody anything.
@c_layout
const AccessList := struct {
    revision: u8 = 2;
    padding: u8 = 0;
    bytes: u16 = 8;
    count: u16 = 0;
    padding_end: u16 = 0;
};

@c_layout
const AccessEntry := struct {
    kind: u8 = 0;
    flags: u8 = 0;
    bytes: u16 = 0;
    rights: u32 = 0;
};

@c_import(.{ library = "kernel32", symbol = "LocalFree" })
const local_release: fn(memory: *mut u8) -> u64;

@c_import(.{ library = "advapi32", symbol = "GetTokenInformation" })
const token_read: fn(token: u64, asked: s32, into: *mut TokenIdentity, bytes: u32, needed: *mut u32) -> s32;

@c_import(.{ library = "advapi32", symbol = "ConvertSidToStringSidA" })
const identity_text: fn(identity: *u8, out: *mut ?*mut u8) -> s32;

@c_import(.{ library = "advapi32", symbol = "EqualSid" })
const identity_equal: fn(left: *u8, right: *u8) -> s32;

@c_import(.{ library = "advapi32", symbol = "IsWellKnownSid" })
const identity_is: fn(identity: *u8, known: s32) -> s32;

@c_import(.{ library = "advapi32", symbol = "ConvertStringSecurityDescriptorToSecurityDescriptorA" })
const descriptor_parse: fn(source: *u8, revision: u32, out: *mut ?*mut u8, bytes: ?*mut u32) -> s32;

@c_import(.{ library = "advapi32", symbol = "GetSecurityDescriptorControl" })
const descriptor_control: fn(descriptor: *u8, control: *mut u16, revision: *mut u32) -> s32;

@c_import(.{ library = "advapi32", symbol = "GetSecurityDescriptorDacl" })
const descriptor_list: fn(
    descriptor: *u8,
    is_present: *mut s32,
    list: *mut ?*AccessList,
    is_defaulted: *mut s32,
) -> s32;

@c_import(.{ library = "advapi32", symbol = "GetAce" })
const list_entry: fn(list: *AccessList, index: u32, entry: *mut ?*mut u8) -> s32;

/// Answers the number itself, as `security_write` does.
@c_import(.{ library = "advapi32", symbol = "GetSecurityInfo" })
const security_read: fn(
    handle: u64,
    kind: s32,
    asked: u32,
    holder: ?*mut ?*u8,
    group: ?*mut ?*u8,
    list: ?*mut ?*AccessList,
    audit: ?*mut ?*u8,
    descriptor: *mut ?*mut u8,
) -> u32;

@c_import(.{ library = "advapi32", symbol = "SetSecurityInfo" })
const security_write: fn(
    handle: u64,
    kind: s32,
    given: u32,
    holder: ?*u8,
    group: ?*u8,
    list: ?*AccessList,
    audit: ?*u8,
) -> u32;

/// The answer's own number, for the calls that leave the thread's alone.
const answered := fn(number: u32) -> Result(void, code.Refused) {
    if number != 0 {
        return .error(.refused(convert.saturate(s32, number)));
    }
};

/// Who this program runs as, or whom it makes the owner of what it creates. It points into `into`.
const own_identity := fn(asked: s32, into: *mut TokenIdentity) -> Result(*u8, code.Refused) {
    let mut needed: u32 = 0;
    code.done(token_read(OWN_TOKEN, asked, into, convert.exact(u32, meta.size_of(TokenIdentity)), &mut needed))!;
    let .some(found) := into.identity else {
        return .error(.refused(code.INVALID_PARAMETER));
    };
    return found;
};

/// An identity as text, "S-1-5-21-…", at most 184 bytes.
pub const text_of := fn(identity: *u8) -> Result(String, code.Refused) {
    let mut out: ?*mut u8 = .none;
    code.done(identity_text(identity, &mut out))!;
    let .some(start) := out else {
        return .error(.refused(code.INVALID_PARAMETER));
    };
    defer local_release(start);
    // It is ASCII, so the only failure is a system that breaks its word.
    let shown := text.from_c(start).or("");
    // A copy, since the system's own goes with this call.
    return f"{shown}";
};

/// What the system says about this user, which is the same for the life of the process: its identity as text and the
/// two descriptors made from it. `platform.Table` holds one, and it is filled by the first call that needs it, so
/// every later pipe, file and child starts with no token query and no parse of a descriptor.
pub const Known := struct {
    state: atomic.Atomic(u32) = .{};
    identity: u8[IDENTITY_TEXT_BYTES_MAX] = .{};
    identity_count: u64 = 0;
    /// The descriptor `Descriptor.private` hands out, parsed once and never released.
    private_start: ?*mut u8 = .none;
    /// The descriptor of the pipes that wait for a client, parsed once and never released.
    pipe_start: ?*mut u8 = .none;
};

/// The table's `Known`, asked on the first call. A thread that finds another one asking waits for it to finish; where
/// the asking fails, the next call asks again.
const known_ready := fn() -> Result(*mut Known, code.Refused) {
    let table := context.platform;
    let known := &mut table.user;
    loop limit none {
        let state := known.state.load(.acquire);
        if state == KNOWN_READY {
            return known;
        }
        if state == KNOWN_ASKING {
            thread.yield();
            continue;
        }
        let .value(_) := known.state.compare_exchange(KNOWN_UNASKED, KNOWN_ASKING, .acquire) else {
            continue;
        };
        if let .error(refused) := known_ask(known) {
            known.state.store(KNOWN_UNASKED, .release);
            return .error(refused);
        }
        known.state.store(KNOWN_READY, .release);
        return known;
    }
};

/// Fills `known`: the identity as text first, then the descriptors that name it.
const known_ask := fn(known: *mut Known) -> Result(void, code.Refused) {
    let memory := context.temporary;
    let mark := memory.scope_begin();
    defer memory.scope_end(mark);
    let mut room: TokenIdentity = .{};
    let shown := text_of(own_identity(TOKEN_USER, &mut room)!)!;
    if shown.count > IDENTITY_TEXT_BYTES_MAX {
        return .error(.refused(code.INVALID_PARAMETER));
    }
    storage.copy(known.identity[0 .. shown.count], shown.bytes());
    known.identity_count = shown.count;
    let private := Descriptor.from(f"D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;{shown})")!;
    let pipe := Descriptor.from(f"O:{shown}D:P(A;;GA;;;SY)(A;;GA;;;{shown})")!;
    known.private_start = .some(private.start);
    known.pipe_start = .some(pipe.start);
};

/// Who this program runs as, as text that stays for the life of the process.
pub const user := fn() -> Result(String, code.Refused) {
    let known := known_ready()!;
    return text.from_utf8(known.identity[0 .. known.identity_count]).or("");
};

/// Who may do what with something that is about to be made. One that `Descriptor.private` or `Descriptor.pipe` gives is
/// shared by every caller and `release` leaves it, since it lives as long as the process.
pub const Descriptor := struct {
    start: *mut u8;
    is_shared: b8 = false;
};

/// `rules` are in the system's own language for them, as `D:P(A;;FA;;;SY)`.
pub const Descriptor.from := fn(rules: String) -> Result(Descriptor, code.Refused) {
    let memory := context.temporary;
    let mark := memory.scope_begin();
    defer memory.scope_end(mark);
    let mut out: ?*mut u8 = .none;
    let terminated := f"{rules}{TERMINATOR}";
    code.done(descriptor_parse(terminated.start, DESCRIPTOR_REVISION, &mut out, .none))!;
    let .some(start) := out else {
        return .error(.refused(code.INVALID_PARAMETER));
    };
    return .{ start };
};

/// This user and the system may do anything, and nobody else gets in, neither by the directory's own list. What is made
/// in a directory of this kind is of it too. Without it a file under `C:\ProgramData` is there for every user to read.
pub const Descriptor.private := fn() -> Result(Descriptor, code.Refused) {
    let known := known_ready()!;
    let .some(start) := known.private_start else {
        return .error(.refused(code.INVALID_PARAMETER));
    };
    return .{ start, is_shared = true };
};

/// What a pipe that waits for a client has: this user owns it, and the system and this user may do anything with it.
pub const Descriptor.pipe := fn() -> Result(Descriptor, code.Refused) {
    let known := known_ready()!;
    let .some(start) := known.pipe_start else {
        return .error(.refused(code.INVALID_PARAMETER));
    };
    return .{ start, is_shared = true };
};

#resource.Release
pub const Descriptor.release := fn(descriptor: *mut Descriptor) {
    if descriptor.is_shared {
        return;
    }
    local_release(descriptor.start);
};

pub const Descriptor.attributes := fn(descriptor: *Descriptor) -> SecurityAttributes {
    return .{ descriptor = .some(descriptor.start) };
};

/// Who owns what `handle` stands for, as text.
pub const owner := fn(handle: u64, kind: s32) -> Result(String, code.Refused) {
    let mut found: ?*u8 = .none;
    let mut descriptor: ?*mut u8 = .none;
    answered(security_read(handle, kind, OWNER_INFORMATION, .some(&mut found), .none, .none, .none, &mut descriptor))!;
    defer if let .some(memory) := descriptor { local_release(memory); }
    let .some(identity) := found else {
        return .error(.refused(code.NOT_FOUND));
    };
    return text_of(identity);
};

pub const Rights := struct {
    /// Its owner is this user, or whom this program makes the owner of what it creates, the administrators when raised.
    is_owned: b8 = false;
    /// Whether anyone but the owner, this user, the system, its installer and the administrators may read it.
    is_read_by_others: b8 = true;
    is_written_by_others: b8 = true;
};

/// What the access list of an open file says. A file without a list is anyone's, and one whose list cannot be read or
/// walked counts as that, the side on which a check refuses. An entry that denies is not taken off, for the same reason.
pub const rights := fn(handle: u64) -> Rights {
    let mut found: Rights = .{};
    let mut holder: ?*u8 = .none;
    let mut list: ?*AccessList = .none;
    let mut descriptor: ?*mut u8 = .none;
    let asked := OWNER_INFORMATION | LIST_INFORMATION;
    let answer := security_read(
        handle,
        FILE_OBJECT,
        asked,
        .some(&mut holder),
        .none,
        .some(&mut list),
        .none,
        &mut descriptor,
    );
    if answer != 0 {
        return found;
    }
    defer if let .some(memory) := descriptor { local_release(memory); }

    let mut room: TokenIdentity = .{};
    let .value(this_user) := own_identity(TOKEN_USER, &mut room) else {
        return found;
    };
    if let .some(identity) := holder {
        let mut maker_room: TokenIdentity = .{};
        found.is_owned = identity_equal(identity, this_user) != 0;
        if not found.is_owned and let .value(maker) := own_identity(TOKEN_OWNER, &mut maker_room) {
            found.is_owned = identity_equal(identity, maker) != 0;
        }
    }

    let .some(entries) := list else {
        return found;
    };
    let mut granted: u32 = 0;
    for index in 0 .. entries.count {
        let mut out: ?*mut u8 = .none;
        if list_entry(entries, index, &mut out) == 0 {
            return found;
        }
        let .some(start) := out else {
            return found;
        };
        let entry := raw.typed(AccessEntry, start);
        if entry.kind != ENTRY_ALLOWS and entry.kind != ENTRY_ALLOWS_ON_CONDITION {
            continue;
        }
        if (entry.flags & ENTRY_INHERIT_ONLY) == 0 and not is_trusted(
            meta.element(start, ENTRY_IDENTITY),
            holder,
            this_user,
        ) {
            granted |= entry.rights;
        }
    }
    found.is_read_by_others = (granted & RIGHTS_READ) != 0;
    found.is_written_by_others = (granted & RIGHTS_WRITE) != 0;
    return found;
};

/// Whether `identity` is one that nothing planted can come from.
const is_trusted := fn(identity: *u8, holder: ?*u8, this_user: *u8) -> b8 {
    if let .some(owner_identity) := holder and identity_equal(identity, owner_identity) != 0 {
        return true;
    }
    if identity_equal(identity, this_user) != 0 {
        return true;
    }
    for known in .{ IDENTITY_SYSTEM, IDENTITY_ADMINISTRATORS, IDENTITY_OWNER_RIGHTS } {
        if identity_is(identity, known) != 0 {
            return true;
        }
    }
    return identity_equal(identity, &INSTALLER.revision) != 0;
};

/// Closes an open file to all but this user and the system, or hands one that was closed back to the list its directory
/// passes down. A file nobody closed keeps the list it has. The handle needs the rights `READ_CONTROL` and `WRITE_DAC`.
pub const private_set := fn(handle: u64, is_private: b8) -> Result(void, code.Refused) {
    if is_private {
        let mut descriptor := Descriptor.private()!;
        defer descriptor.release();
        let mut is_present: s32 = 0;
        let mut is_defaulted: s32 = 0;
        let mut list: ?*AccessList = .none;
        code.done(descriptor_list(descriptor.start, &mut is_present, &mut list, &mut is_defaulted))!;
        // Writing no list would open the file to everyone.
        if list is .none {
            return .error(.refused(code.INVALID_PARAMETER));
        }
        return list_write(handle, LIST_PROTECTED, list);
    }
    if is_closed(handle)! {
        // An empty list that is not protected becomes what the directory passes down and nothing more.
        let inherited: AccessList = .{};
        return list_write(handle, LIST_UNPROTECTED, .some(&inherited));
    }
};

const list_write := fn(handle: u64, protection: u32, list: ?*AccessList) -> Result(void, code.Refused) {
    return answered(security_write(handle, FILE_OBJECT, LIST_INFORMATION | protection, .none, .none, list, .none));
};

/// Whether the list of an open file takes nothing from its directory.
const is_closed := fn(handle: u64) -> Result(b8, code.Refused) {
    let mut descriptor: ?*mut u8 = .none;
    answered(security_read(handle, FILE_OBJECT, LIST_INFORMATION, .none, .none, .none, .none, &mut descriptor))!;
    let .some(start) := descriptor else {
        return false;
    };
    defer local_release(start);
    let mut control: u16 = 0;
    let mut revision: u32 = 0;
    code.done(descriptor_control(start, &mut control, &mut revision))!;
    return (control & DESCRIPTOR_LIST_PROTECTED) != 0;
};
