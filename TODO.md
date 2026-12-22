phase: P0
week: 1 of First four weeks
started: 2026-12-22
timebox_days: 28
designer_days: 0

## Now

P0, week 1. Landed: the skeleton, P0's gate commit, `sim.rs` and `jobs.rs` (simulated platform, thread and simulated
executors, job context hooks), `trace.rs`, `log.rs` and `crash.rs` (trace rings, logger, crash funnel; every job
enters its spawner's trace session), the lexer with the diagnostic renderer's first cut, and the CLI: `cli::run`, the
command table of R-001 with R-178's flags and `-help`, `version`, `check` with `N0001`, `N0002` and `-compiler_dump
tokens`, and `crates/cli/build.rs` recording R-010's metadata. `./ci` passes; `r010_*`, the three `r337_*`, both
`r378_trace_sequence_*` and `r378_job_graph_*` pass, the other 13 listed gate tests are `ci: open`. R-010 and R-337
stay unticked: P0 closes only part of each.

## Next

- Week 1's remaining items in order: `crates/fuzz`, the benches and `budgets.toml`, `tests/checklist.rs`,
  `tests/determinism.rs`, the dotfiles request.
- The `lex` fuzz target's `cargo fuzz` wrapper, `fuzz/fuzz_targets/lex.rs`, with week 3's `fuzz/` package and
  `cargo xtask fuzz-smoke`.
- The driver's infrastructure row and its bench `compile_frontend::command_parse` with the benches item.
- `-completions` for bash, zsh and nushell from the command table, COMPILER_SPEC, Dependencies.
- `N0002`'s golden by P2, R-145: the golden runner renders on a fault-free platform, so it needs a way to fail a read.
- A panic in a `ThreadExecutor` worker prints through the default hook before `catch` reports it, since the hook's
  catch depth is per thread; the worker's job catch should count as a catch.
- `RealEnvironment::variable` reads a variable that is not UTF-8 as absent; decide whether it should be an error, as
  `Environment::arguments` is.

## Spec gaps decided by the agent

- 2026-12-22, the week-1 CLI: each declared command's phase, `N0002` for a failed read, a simulated read faulting only
  inside a trace session, the `version` event and the summary's lines; PROJECT_SPEC, Decisions.
- 2026-12-22, trace levels and ring sizes: spans and counters at every level, rings of 2^20 events and bytes
  per thread, at most 256 threads a session; PROJECT_SPEC, Decisions.
- 2026-12-22, the lexer's edges, the scope line from tokens and the `lex` fuzz wrapper waiting for week 3: PROJECT_SPEC,
  Decisions.

## Questions

## Last stop

2026-12-22: landed the CLI on `wip/cli`: `cli::run`, the command table and its parser in `commands.rs`, `version`,
`check`, the three output forms and `build.rs`; a simulated read now faults only inside a trace session. Next is
`crates/fuzz`.
