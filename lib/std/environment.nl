//! What a program was started with. `context.environment` points at one, read only, and a test gives its own.
scope environment;

const arena := scope "std/arena";
const build := scope "std/build";
const cpu := scope "std/cpu";
const file := scope "std/file";
const meta := scope "std/meta";
const paths := scope "std/path";
const text := scope "std/text";
const .{ secret } := scope "std/text";

pub const Variable := struct {
    name: String;
    value: String;
};

pub const Platform := struct {
    os: build.Os;
    arch: build.Arch;
    features: Slice(*cpu.Feature);
    page_size: u64;
    processor_count: u32;
};

pub const Environment := struct {
    /// The name the program was started under.
    program: String;
    /// Without the program's name.
    arguments: Slice(*String);
    /// In the order the system gave them.
    variables: Slice(*Variable);
    variables_lost: Slice(*String) = .{};
    /// The path of the running file.
    executable: String;
    working_directory: String;
    process_id: u32;
    platform: Platform;
    /// The user the process acts as, where the system has users and whoever started the program found it out. `std/file`
    /// tells what belongs to this user with it, and asks the system, one call for each file looked at, when it is
    /// `.none`.
    user_id: ?u32 = .none;
};

/// The longest secret `Environment.secret` reads, a newline at its end included.
pub const SECRET_BYTES_MAX: u64 = 1024;

pub const Environment.variable := fn(environment: *Environment, name: String) -> ?String {
    return variable_find(environment.variables, name);
};

/// The first of `variables` called `name`, as C's `getenv` finds it. Windows takes `Path` and `PATH` for one name.
pub const variable_find := fn(variables: Slice(*Variable), name: String) -> ?String {
    for index in 0 .. variables.count {
        let is_found := if build.target.os == .windows {
            text.equal_ignore_ascii_case(variables[index].name, name)
        } else {
            variables[index].name == name
        };
        if is_found {
            return variables[index].value;
        }
    }
    return .none;
};

/// A key or a password. The mark keeps its text out of a crash report, a log line and a debug print, R-208.
#secret
pub const Secret := struct {
    text: String;
};

pub const SecretError := union {
    /// Neither `name` nor `name_FILE` is set to anything.
    missing;
    /// Longer than `SECRET_BYTES_MAX`.
    too_long;
    /// The first byte that is no UTF-8.
    invalid_utf8: u64;
    out_of_memory;
    not_found: file.NotFound;
    failed: file.Failure;
};

/// The secret `name`: the contents of the file the variable `<name>_FILE` points at, as a container is handed one,
/// without a newline at its end, or else the variable `name`. No error holds any byte of it.
pub const Environment.secret := fn(
    environment: *Environment,
    name: String,
    memory: *mut arena.Arena,
    site: meta.Location = meta.caller(),
) -> Result(Secret, SecretError) {
    let path := environment.variable(f"{name}_FILE").or("");
    if path.count == 0 {
        let value := environment.variable(name).or("");
        if value.count == 0 {
            return .error(.missing);
        }
        if value.count > SECRET_BYTES_MAX {
            return .error(.too_long);
        }
        return .{ text = value.copy(memory)! };
    }

    let mut opened := file.File.open(path, .{}, site)!;
    defer opened.close();
    // One byte more than fits, so a secret that is too long differs from one that just fits.
    let mut bytes: u8[SECRET_BYTES_MAX + 1] = .{};
    let mut count: u64 = 0;
    while count < bytes.count limit iterations bytes.count {
        let taken := opened.read(bytes[count..])!;
        if taken == 0 {
            break;
        }
        count += taken;
    }
    if count > SECRET_BYTES_MAX {
        return .error(.too_long);
    }
    let whole := text.from_utf8(bytes[..count])!;
    let line := text.strip_suffix(whole, "\n").or(whole);
    let value := text.strip_suffix(line, "\r").or(line);
    if value.count == 0 {
        return .error(.missing);
    }
    return .{ text = value.copy(memory)! };
};

/// Where the system keeps temporary files, which any user may write to.
pub const Environment.temporary_directory := fn(environment: *Environment) -> String {
    let (name, fallback) := switch environment.platform.os {
        case .windows: { ("TEMP", ".") };
        case _: { ("TMPDIR", "/tmp") };
    };
    let directory := environment.variable(name).or("");
    return if directory.count > 0 { directory } else { fallback };
};

pub const Purpose := enum u8 {
    configuration;
    /// What the user made and would miss.
    data;
    /// What may be lost without harm to the user's work, as a log or a window's place.
    state;
    /// What the program can make again.
    cache;
};

pub const DirectoryError := union {
    /// The environment names no home.
    no_home;
    /// `application` is no single directory name.
    invalid_application;
    out_of_memory;
};

/// The user's directory for what `application` keeps, as the XDG base directory rules or Windows place it. It may not
/// exist yet.
pub const Environment.user_directory := fn(
    environment: *Environment,
    purpose: Purpose,
    application: String,
    memory: *mut arena.Arena,
) -> Result(String, DirectoryError) {
    if application.count == 0 or application == "." or application == ".." {
        return .error(.invalid_application);
    }
    if text.contains(application, "/") or text.contains(application, "\\") {
        return .error(.invalid_application);
    }

    if environment.platform.os == .windows {
        let name := switch purpose {
            case .configuration, .data: { "APPDATA" };
            case .state, .cache: { "LOCALAPPDATA" };
        };
        let base := environment.variable(name).or("");
        if base.count == 0 {
            return .error(.no_home);
        }
        return paths.join(memory, base, application)!;
    }

    let (name, below_home) := switch purpose {
        case .configuration: { ("XDG_CONFIG_HOME", ".config") };
        case .data: { ("XDG_DATA_HOME", ".local/share") };
        case .state: { ("XDG_STATE_HOME", ".local/state") };
        case .cache: { ("XDG_CACHE_HOME", ".cache") };
    };
    let base := environment.variable(name).or("");
    // The rules say to ignore a relative one.
    if paths.is_absolute(base) {
        return paths.join(memory, base, application)!;
    }
    let home := environment.variable("HOME").or("");
    if home.count == 0 {
        return .error(.no_home);
    }
    return paths.join(memory, home, f"{below_home}/{application}")!;
};

/// The name and the value of one entry, `.none` without a `=` between them.
const entry_cut := fn(entry: String) -> ?(String, String) {
    if build.target.os != .windows or not text.starts_with(entry.bytes(), "=".bytes()) {
        return text.cut(entry, "=");
    }
    let .some((name, value)) := text.cut(entry[1..], "=") else {
        return .none;
    };
    return .some((entry[..name.count + 1], value));
};

/// What `variables_read` made of the system's entries.
pub const VariablesRead := struct {
    kept: Slice(*Variable);
    /// The name of each entry that is not UTF-8, U+FFFD where the name is not either. Empty for one without a `=`,
    /// which may be a value alone.
    lost: Slice(*String);
};

/// The variables of the array C hands a program, `NAME=value` texts with `.none` after the last, copied into `memory`.
/// An entry without a name is left out, and one that is not UTF-8 cannot be a `Variable` and leaves its name. On
/// Windows a name may start with `=`, as `=C:` does, where the drive's own working directory stands for the programs
/// this one starts.
pub const variables_read := fn(memory: *mut arena.Arena, entries: *?*u8) -> Result(VariablesRead, arena.OutOfMemory) {
    let mut entry_count: u64 = 0;
    while *meta.element(entries, entry_count) is .some(_) limit none {
        entry_count += 1;
    }
    let variables := memory.push_uninitialized(Variable, entry_count)!;
    let mut lost: String[] = .create(memory);
    let mut count: u64 = 0;
    for index in 0 .. entry_count {
        let .some(entry) := *meta.element(entries, index) else {
            break;
        };
        let .value(whole) := text.from_c(entry) else {
            lost.push(name_lossy(memory, entry)!)!;
            continue;
        };
        if let .some((name, value)) := entry_cut(whole) and name.count > 0 {
            variables[count] = .{ name = name.copy(memory)!, value = value.copy(memory)! };
            count += 1;
        }
    }
    return .{ kept = variables[..count], lost = lost.items };
};

const name_lossy := fn(memory: *mut arena.Arena, entry: *u8) -> Result(String, arena.OutOfMemory) {
    let mut count: u64 = 0;
    while *meta.element(entry, count) != '=' limit none {
        if *meta.element(entry, count) == 0 {
            return "";
        }
        count += 1;
    }
    return text.from_utf8_lossy(memory, .{ start = entry, count })!;
};
