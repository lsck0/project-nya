//! The tags `#test` and `#traps`, and what each may stand on.
scope tags;

const error := scope "std/error";
const meta := scope "std/meta";
const time := scope "std/time";

/// The tag `#test`, R-009. On a function with parameters it is a property, run on drawn arguments, R-166.
pub const Test := struct {
    /// How many inputs a property runs on. When its parameters have at most 65536 values together it runs on each.
    cases: u32 = 100;
    /// The hash of the test's stable symbol when left out, R-332.
    seed: ?u64 = .none;
    /// How long the test may take, all its cases and shrinking together. A minute when left out; `build.Test`
    /// goes first.
    timeout: ?time.Duration = .none;
};

pub const Test.check := fn(tag: *Test, target: meta.Declaration) -> Slice(*meta.Diagnostic) {
    if tag.cases == 0 {
        return meta.refused(target.span, "`cases` is at least 1, or the test passes without having run");
    }
    if let .some(timeout) := tag.timeout and timeout <= time.nanoseconds(0) {
        return meta.refused(target.span, "`timeout` is longer than nothing");
    }
    let answers := meta.result(target);
    if answers == void or answers == Result(void, error.Error) {
        return .{};
    }
    return meta.refused(target.span, "a `#test` returns nothing or `Result(void, error.Error)`");
};

/// The tag `#traps(.bounds)`, R-207: the test passes only by ending in a trap of this kind.
pub const Traps := struct {
    kind: meta.TrapKind;
};

@implicit
pub const traps := fn(kind: meta.TrapKind) -> Traps {
    return .{ kind };
};

pub const Traps.check := fn(_: *Traps, target: meta.Declaration) -> Slice(*meta.Diagnostic) {
    if meta.tag_find(target, Test) is .some(_) {
        return .{};
    }
    return meta.refused(target.span, "`#traps` stands beside `#test`; without it nothing runs the function");
};
