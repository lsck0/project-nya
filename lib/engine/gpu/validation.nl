//! Vulkan's validation layer, read back into the program. The layer writes to a file, since SDL keeps the layer's own
//! callback for itself, and `read` counts what the file gained since the last call, so a test fails on a validation
//! error instead of leaving it on a console.
scope validation;

const arena := scope "std/arena";
const file := scope "std/file";
const log := scope "std/log";
const sdl := scope "sdl";
const text := scope "std/text";

/// A line ends here.
const NEWLINE: u8 = 10;

/// Lines of one `read` that are logged. The rest are only counted.
const LINES_LOGGED_MAX: u32 = 16;

pub const Counts := struct {
    errors: u32 = 0;
    warnings: u32 = 0;
    /// Use that is right and slow.
    performance: u32 = 0;
};

pub const Validation := struct {
    /// Empty where nothing validates.
    path: String = "";
    /// How much of the file was read.
    position: u64 = 0;
    total: Counts = .{};
};

/// Sets the layer up for the device opened next.
pub const begin := fn(memory: *mut arena.Arena) -> Validation {
    let directory := context.environment.temporary_directory();
    let .value(path) := arena.print(memory, f"{directory}/nya-validation-{context.environment.process_id}.log") else {
        log.error("no memory for the validation layer's file, so nothing it says is counted", .{});
        return .{};
    };
    // One a run before this left would count as this run's.
    if file.exists(path).or(false) and file.remove(path) is .error(_) {
        log.warn("an old validation file stays", .{ path });
    }
    variable_set("VK_KHRONOS_VALIDATION_LOG_FILENAME", path);
    variable_set("VK_KHRONOS_VALIDATION_DEBUG_ACTION", "VK_DBG_LAYER_ACTION_LOG_MSG");
    variable_set("VK_LAYER_VALIDATE_SYNC", "1");
    return .{ path };
};

/// The layer is a library of the system's and reads the process's own environment, which `context.environment` is only
/// a copy of.
const variable_set := fn(name: String, value: String) {
    let .value(name_c) := text.c_string(context.temporary, name) else {
        return;
    };
    let .value(value_c) := text.c_string(context.temporary, value) else {
        return;
    };
    if sdl.SDL_setenv_unsafe(name_c, value_c, 1) != 0 {
        log.warn("the validation layer could not be told where to write", .{ variable = name });
    }
};

/// Counts and logs what came since the last call, from where the last one stopped: only what the file gained is read.
/// The layer makes the file with its first line, so none is nothing to report. A line it has not finished is read by
/// the call after the one that found it.
pub const read := fn(validation: *mut Validation) -> Counts {
    let mut counts: Counts = .{};
    if validation.path.count == 0 {
        return counts;
    }
    let mut opened := switch file.File.open(validation.path) {
        case .value(made): { made };
        case .error(_): { return counts; };
    };
    defer opened.close();
    let .value(size) := opened.seek(0, .end) else {
        return counts;
    };
    // Truncated from outside, so what stands there is new.
    if size < validation.position {
        validation.position = 0;
    }
    if size == validation.position or opened.seek(s64.(validation.position), .start) is .error(_) {
        return counts;
    }
    let .value(gained) := opened.read_all(context.temporary) else {
        return counts;
    };
    let mut complete := gained.count;
    while complete > 0 and gained[complete - 1] != NEWLINE limit none {
        complete -= 1;
    }
    let mut logged: u32 = 0;
    for line in text.lines(text.from_utf8_lossy(context.temporary, gained[..complete]).or("")) {
        let is_error := text.starts_with(line, "Validation Error:");
        let is_warning := text.starts_with(line, "Validation Warning:");
        let is_slow := text.starts_with(line, "Validation Performance Warning:");
        if not (is_error or is_warning or is_slow) {
            continue;
        }
        counts.errors += if is_error { 1 } else { 0 };
        counts.warnings += if is_warning { 1 } else { 0 };
        counts.performance += if is_slow { 1 } else { 0 };
        if logged < LINES_LOGGED_MAX {
            logged += 1;
            if is_error {
                log.error("the validation layer objects", .{ line });
            } else {
                log.warn("the validation layer warns", .{ line });
            }
        }
    }
    validation.position += complete;
    validation.total.errors += counts.errors;
    validation.total.warnings += counts.warnings;
    validation.total.performance += counts.performance;
    return counts;
};
