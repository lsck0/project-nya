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
tokens`, and `crates/cli/build.rs` recording R-010's metadata; `crates/fuzz`'s seeded byte mutator and
`harness::jobs::watched_run`, which turns a hung call into a finding; the benches (`benches/inputs.rs` with `lex`,
`trace_ring`, `command_parse` and `mutate`, the divan and gungraun benches), `cargo xtask bench` with `--check` and the
ratchet, `cargo xtask structure`, and every row of `budgets.toml` measured. `./ci` passes; `r010_*`, the three
`r337_*`, both `r378_trace_sequence_*`, `r378_job_graph_*`, `r378_mutator_million_inputs_never_panic`,
`r378_bench_check_fails_planted_regression` and `r378_budgets_name_reference_machine_and_tools` pass, the other 10
listed gate tests are `ci: open`. R-010 and R-337 stay unticked: P0 closes only part of each.

Week 1's command, `cargo test --test determinism --test checklist -- --skip hello`, passes all but the tests that need
weeks 2 to 4: `r378_checklist_passes_over_every_crate` fails only on the missing `parse`, `load`, `check` and `codegen`
stage rows, and `r106_literal_has_a_zero_byte_after_its_count` needs `nya run`, week 4. Checked by hand: `nya version`,
`nya check` on a file without a scope line prints `N0001` and exits 1, `-compiler_trace out/trace.json` writes balanced
Chrome trace JSON, `-compiler_fault lex` exits 4 with a crash report and its replay line.

The devenv landed: every tool and LLVM, clang and lld 23.1.7 with static archives come from `devenv.nix`, `./ci` runs
inside `devenv shell`, and the week 1 dotfiles request is withdrawn.

## Next

- Week 1's remaining items in order: `tests/checklist.rs`, `tests/determinism.rs`, the dotfiles request.
- `r378_checklist_passes_over_every_crate` stays open through week 1: the `parse`, `load`, `check` and `codegen` stage
  rows arrive in weeks 2 to 4.
- `-completions` for bash, zsh and nushell from the command table, COMPILER_SPEC, Dependencies.
- `N0002`'s golden by P2, R-145: the golden runner renders on a fault-free platform, so it needs a way to fail a read.
- A panic in a `ThreadExecutor` worker prints through the default hook before `catch` reports it, since the hook's
  catch depth is per thread; the worker's job catch should count as a catch.
- The `mutate` bench calls `Mutator::batch` and the lex target directly, 16 batches of 4096 inputs, without
  `watched_run`, whose watchdog wakes as the scheduler lets it; `mutation_run` itself has no instruction gate.
- `RealEnvironment::variable` reads a variable that is not UTF-8 as absent; decide whether it should be an error, as
  `Environment::arguments` is.

## Spec gaps decided by the agent

- 2026-12-22, the week-1 CLI: each declared command's phase, `N0002` for a failed read, a simulated read faulting only
  inside a trace session, the `version` event and the summary's lines; PROJECT_SPEC, Decisions.
- 2026-12-22, trace levels and ring sizes: spans and counters at every level, rings of 2^20 events and bytes
  per thread, at most 256 threads a session; PROJECT_SPEC, Decisions.
- 2026-12-22, the lexer's edges, the scope line from tokens and the `lex` fuzz wrapper waiting for week 3: PROJECT_SPEC,
  Decisions.
- 2026-12-22, the line counter: what a code line is per language, `cfg(test)` items, a crate root no row names going
  to its crate's first row, the rows' names and globs, the diff against `HEAD`; PROJECT_SPEC, Decisions.
- 2026-12-22, the two modes' mechanics: the full tier in `[package.metadata.ci] full` and its check in `cargo xtask
  trace`, `NYA_CI` `fast` or `full` and `NYA_COMMIT` dropped, wall-time clauses only on the reference machine through
  `NYA_REFERENCE=1`, where nightly's work went, red on the parent over the change's `tests/` laid on the parent, vacuous
  tests reported and twice the timebox failing the run until `timebox_decision:` dates the decision, the traceability
  checks with full-tier ticks left to `./ci full`, and the poison-flag rule left to P1a's backend test; PROJECT_SPEC,
  Decisions.
- 2026-12-22, the cargo-fuzz package and `cargo xtask fuzz-smoke`: the manifest's own `[workspace]`, the toolchain
  check through the devenv, every wrapper each run, the 10 s hang limit and the outputs under `target/fuzz/`;
  PROJECT_SPEC, Decisions.

## Questions

- The removed modes in frozen gate tests. `tests/fuzz/fuzz.rs::r378_mutator_million_inputs_never_panic` matches
  `CiMode::Sample` and `CiMode::Nightly`, and five gate tests set `SeededTest::seeds_nightly`, so `harness::sim` keeps
  both variants and the field though no value of `NYA_CI` selects them since the designer's 2026-12-22 modes. Options:
  (a) a dated decision rehashing those gate tests with the variants and the field removed; (b) keep them, unreachable;
  (c) let `./ci full` run `seeds_nightly` and the 10M-input arm, in release. Recommended: (a), the budget of `full`
  being the million inputs R-378 names.
- Nightly's hour of fuzzing and its larger seed budgets have no mode now; `cargo-mutants` and `fuzz-smoke` moved to
  `./ci full`. Options: (a) drop them; (b) run them in the `./ci full` run of each gate only.
  Recommended: (b), so a gate still sees the long run.
- The gates of P3, P8 and P9 name `benches/runtime_release`, which only P10's harness column adds; `cargo xtask trace`
  fails P3's gate once P3 is current. Options: (a) move `benches/runtime_release` into P3's harness column; (b) drop it
  from those gates. Recommended: (a), P3 being where the interpreter and release speed first meet.
- Whether a vacuous test fails the run. Honesty rule 2 says it is reported, so `cargo xtask parent` prints `ci:
  vacuous <test>` and goes on; failing would turn red every test-only change over code that already works, a test
  tier, a property test over the lexer or a characterization test before a refactor. Options: (a) keep the report;
  (b) fail the run; (c) fail only a change that also touches sources outside `tests/`. Recommended: (c), a fix or
  feature with a test that never failed being what the rule is after.
- `./ci full` builds `nya-sim` in release, and no spec names a seeded run of it beyond `-replay <seed>`. Options: (a)
  the simulation tier's tests spawn it, each a replayable seed; (b) a `nya-sim -seeds <n>` run, a new public flag.
  Recommended: (a), no syntax added.

## Last stop

2026-12-22: landed week 3's `fuzz/` package: `fuzz/fuzz_targets/lex.rs` over `fuzz::targets::lex` and `cargo xtask
fuzz-smoke`, which `./ci` now runs; `parse.rs` lands with the `parse` target's body.

2026-12-22: ran week 1's command; the checklist named `crates/cli/build.rs` in no row, so the driver row now lists it.
`./ci` passes with 10 listed gate tests `ci: open`. `r145_runner_reads_every_golden` is open only for want of
`tests/diagnostics/N0001.nl` and its blessed `.expected`, which can land now. Next is the dotfiles request of week 1.
2026-12-22: landed the rest of week 3's `./ci` checks on `wip/ci-checks`: the designer's two modes, `./ci fast` and
`./ci full`, bare `./ci` printing its usage; the full tier in `Cargo.toml`, `cargo xtask parent` and `cargo xtask
trace`, the honesty and timebox checks. Rebased on master after review: an added test is one the parent lacks by name
and body, ticks are judged by the run alone, the honesty search covers `crates/` and the listed gate tests' files, and
the reference machine also needs no other `fence` job. `./ci fast` and `./ci full` print `ci: PASS`. `./ci full` ran
fmt, clippy, both builds, both tiers, frozen, honesty, markers, tools, structure, bench `--check`, trace, parent and
the days; it skipped lines (no `cargo xtask lines` yet), nvim (P4), reference (other `fence` jobs ran), nya-sim (no
`nya-sim.rs` yet), fuzz-smoke (no `fuzz/` yet) and mutants (P2).
2026-12-22: second review of `wip/ci-checks`: a vacuous test is reported, `ci: vacuous <test>`, as honesty rule 2 says,
whether it fails being a question; twice the timebox passes once the header's `timebox_decision:` dates the decision;
the reference check skips when the user's service manager cannot list `fence` jobs; the scratch repository of the
parent test reads no global git configuration or hooks. `./ci fast` and `./ci full` print `ci: PASS`.
