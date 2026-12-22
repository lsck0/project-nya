phase: P0
week: 1 of First four weeks
started: 2026-12-22
timebox_days: 28
designer_days: 0

## Now

P0, week 1. Landed: the skeleton, P0's gate commit, `sim.rs` and `jobs.rs` (simulated platform, thread and simulated
executors, job context hooks), `trace.rs`, `log.rs` and `crash.rs` (trace rings, logger, crash funnel; every job
enters its spawner's trace session), and the lexer with the diagnostic renderer's first cut. `./ci` passes; all 19
listed gate tests are still `ci: open`.

## Next

- Week 1's remaining items in order: the CLI, `crates/fuzz`, the benches and `budgets.toml`, `tests/checklist.rs`,
  `tests/determinism.rs`, the dotfiles request.
- The `lex` fuzz target's `cargo fuzz` wrapper, `fuzz/fuzz_targets/lex.rs`, with week 3's `fuzz/` package and
  `cargo xtask fuzz-smoke`.
- `RealEnvironment::variable` reads a variable that is not UTF-8 as absent; decide whether it should be an error, as
  `Environment::arguments` is.

## Spec gaps decided by the agent

- 2026-12-22, trace levels and ring sizes: spans and counters at every level, rings of 2^20 events and bytes
  per thread, at most 256 threads a session; PROJECT_SPEC, Decisions.
- 2026-12-22, the lexer's edges, the scope line from tokens and the `lex` fuzz wrapper waiting for week 3: PROJECT_SPEC,
  Decisions.

## Questions

## Last stop

2026-12-22: landed `sim.rs`, `jobs.rs`, `trace.rs`, `log.rs`, `crash.rs` and the lexer on `master`, each as one
commit; integration wired `JobContext` into every executor task so jobs record into the spawning session, with a test.
Next is the CLI.
