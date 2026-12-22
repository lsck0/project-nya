phase: P0
week: 1 of First four weeks
started: 2026-12-22
timebox_days: 28
designer_days: 0

## Now

P0, week 1: the skeleton.

## Next

- P0's gate commit: every P0 gate test with the public API it calls, listed in `tests/requirements.toml`.
- Week 1's items in order: `sim.rs`, `jobs.rs`, `trace.rs`, `log.rs`, `crash.rs`, the lexer, the CLI, `crates/fuzz`,
  the benches and `budgets.toml`, `tests/checklist.rs`, `tests/determinism.rs`, the dotfiles request.

## Spec gaps decided by the agent

- 2026-12-22, trace levels and ring sizes: spans and counters at every level, rings of 2^20 events and bytes
  per thread, at most 256 threads a session; PROJECT_SPEC, Decisions.
- 2026-12-22, the lexer's edges, the scope line from tokens and the `lex` fuzz wrapper waiting for week 3: PROJECT_SPEC,
  Decisions.

## Questions

## Last stop
