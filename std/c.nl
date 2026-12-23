//! What a call between nya and C needs beside the declarations of the C side.
scope c;

const library := scope "std/context";
const meta := scope "std/meta";

/// `function` for C to keep and call later, on this thread or on one the system starts, with `running` as the context
/// it sees, R-315. It must outlive the last call, as the program's own context does and a thread's own does for that
/// thread. One thread at a time may run with it: `temporary`, the random numbers and the last log lines in it are not
/// shared, though each thread keeps its own record in `std/thread` whatever context it runs with. `function` is
/// marked `@c_export`, so its value is a `c_fn`, R-201.
///
/// `console_handler_set(c.callback(handler, context), 1);`
pub const callback := fn($function: $F, running: *library.Context) -> F
requires meta.generic(F) == c_fn
{
    return meta.callback(function, running);
};
