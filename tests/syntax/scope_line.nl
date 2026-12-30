//! What a file can say once, or only about itself, and exposition.nl therefore cannot: a scope line with parameters and
//! a requirement, R-229, R-238, and a prelude form declared anew, R-270. The marks are those of exposition.nl, and the
//! scope line is itself not checked yet: P5.
scope scope_line(slots: u64 = 8, profiling: b8 = false) requires slots > 0;
@single
@override_syntax

const meta := scope "std/meta";

// Imports of a git repository: its default branch, a tag, a file in it, a host with subgroups, a commit: R-286.
// not checked yet: P5
const engine := scope "github.com/someone/engine";
// not checked yet: P5
const engine_tagged := scope "github.com/someone/engine@v2.1.0";
// not checked yet: P5
const physics := scope "github.com/someone/engine@v2.1.0/physics";
// not checked yet: P5
const renderer := scope "gitlab.com/group/sub/renderer@v1.0.0";
// not checked yet: P5
const parser := scope "codeberg.org/someone/parser@0123456789abcdef0123456789abcdef01234567";

const SLOT_COUNT := slots * 2;

// A form of the prelude, declared anew for this file: R-073, R-270.
// not checked yet: P2
const (if _ {_}) := fn(condition: b8, $then: meta.Code) -> meta.Code {
    return quote {
        switch $condition {
            case true: { $then };
            case false: {};
        }
    };
};

const run := fn() -> u64 {
    if profiling { return SLOT_COUNT; }
    return slots;
};
