//! Looking at values while a program runs. Every type prints, R-161, and a `#secret` one as `<redacted>`.
scope debug;

const io := scope "std/io";
const log := scope "std/log";
const meta := scope "std/meta";

/// Any value, `meta.locals()` among them, as one line to standard error in the debug form, R-209.
pub const print := fn(value: $T) {
    io.eprintln(f"{value:?}");
};

/// Logs `source = value` at the call and is the value, so it goes around any part of an expression:
/// `let speed := debug.show(velocity.length() * scale);`. The expression runs once.
pub const show := fn(expression: meta.Expression) -> meta.Code {
    let source := meta.source(expression);
    return quote {
        let shown := $expression;
        log.info(f"{$source} = {shown:?}");
        shown
    };
};
