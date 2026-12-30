//! What `follow` names: a variable, a metric or an open object, found once and looked at on every tick for the caller who
//! follows it.
scope follow;

const calls := scope "std/console/call";
const error := scope "std/error";
const io := scope "std/io";
const live := scope "std/live";
const shell := scope "std/console/shell";
const text := scope "std/text";
const variables := scope "std/console/variable";

pub const Subject := union {
    variable;
    /// Its place among the metrics, which keep theirs.
    metric: u64;
    object: live.Object;
};

/// `.none` for a name nothing has, or nothing that `caller` may see.
pub const find := fn(console: shell.Console, caller: *calls.Caller, name: String) -> ?Subject {
    if let .some(digits) := text.strip_prefix(name, "#") {
        let sequence := u64.parse(digits).value()?;
        let entry := object_find(sequence)?;
        return .some(.object(entry.object));
    }
    for index in 0 .. context.live.metrics.count {
        let .some(metric) := context.live.metric_read(index) else {
            break;
        };
        if metric.name == name {
            return .some(.metric(index));
        }
    }
    return if variables.is_readable(console, caller, name) { .some(.variable) } else { .none };
};

/// Writes what it is now, and says whether there still is one that `caller` may see.
pub const write := fn(
    console: shell.Console,
    caller: *calls.Caller,
    subject: Subject,
    name: String,
    out: *mut io.Writer,
) -> Result(b8, error.Error) {
    switch subject {
        case .variable: { return variables.read(console, caller, name, out); };
        case .metric(index): {
            if let .some(metric) := context.live.metric_read(index) {
                out.write(f"{metric}")!;
                return .value(true);
            }
        };
        case .object(object): {
            if let .some(entry) := context.live.read(object) {
                out.write(f"{entry}")!;
                return .value(true);
            }
        };
    }
    return .value(false);
};

pub const object_find := fn(sequence: u64) -> ?live.Resource {
    for entry in context.live.walk() {
        if entry.sequence == sequence {
            return .some(entry);
        }
    }
    return .none;
};
