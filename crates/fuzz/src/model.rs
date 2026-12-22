//! The generator's own typed model and the C twin clang builds, R-346: an oracle outside the checker. The model knows
//! each generated expression's type, evaluates its own tree for the expected output and trap, and keeps a typed value
//! model that picks operands in range and plants traps at a set rate; it reads nothing of `frontend`, `backend` or
//! `cli`, so the checker every executor shares is not its blind spot.

use harness::not_supported;
use harness::sim::Seed;

/// What a program does when it runs, by the model's evaluation of its own tree.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ExpectedRun {
    /// Every byte the program writes to standard output, in order.
    pub stdout: Vec<u8>,
    /// The `meta.TrapKind` the run ends in, by its name in R-121's list, or `None` when `main` returns.
    pub trap: Option<&'static str>,
}

/// One generated program beside its two oracles outside the checker.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ModelCase {
    /// The nya program, opening with its scope line, `scope main;`.
    pub source: Vec<u8>,
    /// The C twin, one C17 translation unit with its own `main` that clang builds alone: it writes what the program
    /// writes, and at the program's trap writes `trap: <kind>` and a newline to standard error and exits with status
    /// 101, as R-121's default handler does.
    pub c_twin: Vec<u8>,
    /// The model's evaluation of the program's tree.
    pub expected: ExpectedRun,
}

/// The set rate of R-346's value model: of every thousand generated programs, how many the model plants a trap in;
/// below 500, so most programs run to their end.
pub fn trap_per_mille() -> u16 {
    not_supported("P1a")
}

/// The `first_light`-shaped program the generator builds from `seed`, over P1a's core: structs, functions and calls,
/// `switch`, `loop`, places through `meta.element` and `@c_import` calls, with its C twin and the model's expected run.
pub fn first_light_case(_seed: Seed) -> ModelCase {
    not_supported("P1a")
}
