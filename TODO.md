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

Landed on 2026-12-22 from reviewed branches: `cargo xtask lines` with the 24 component rows; `./ci fast` and `./ci
full` with `cargo xtask parent` and `cargo xtask trace`, `./ci` re-entering `fence devenv shell` from any shell and
reading LLVM's version from `$LLVM_SYS_231_PREFIX/bin/llvm-config`; the `fuzz/` package with the `lex` wrapper and
`cargo xtask fuzz-smoke` through the devenv's `cargo-fuzz-nightly` (every wrapper each run; `names_pick` dropped with
the sample mode); the reducer, `crates/fuzz/src/reduce.rs`; week 4's `std/core.nl`, `std/io.nl` and `std/meta.nl`;
week 4's backend, `crates/backend` and `crates/nya_native`, its `nya_native/build.rs` reading LLVM only from the
devenv's prefix. `./ci fast` and `./ci full` print `ci: PASS`; 10 listed gate tests stay `ci: open`:
`r044`, `r057`, `r106_string_literal_*` and both `r401_*` wait for `check.rs`, the three `r106_hello_*` and
`r106_literal_*` for `nya build` and `nya run`, `r145` for `N0001`'s golden, `r378_checklist_*` for the `parse`,
`load` and `check` rows and `-compiler_dump codegen`.

## Next

- Week 1's remaining items in order: `tests/checklist.rs`, `tests/determinism.rs`, the dotfiles request.
- Week 4's backend, landed ahead of the checker: `crates/backend` (`ir.rs`, `ir/opcode.rs`, `codegen_llvm.rs`,
  `link.rs`), `crates/nya_native` and `crates/fuzz/src/generate_ir.rs`, its `[stage.codegen]` row measured through
  `compile_frontend::codegen` and fuzzed by the `codegen` target over generated IR, COMPILER_SPEC, Fuzzing's 20th row.
  The row fails the checklist on one item until `check.rs` and `lower.rs` land: `-compiler_dump codegen` gives no dump
  event, since `nya check` over hello reaches no IR before the lowering; `Module::items` is the dump's data, and `check`
  adds `codegen` to its dump stages when it lowers. The `codegen` target's `cargo fuzz` wrapper lands with week 3's
  `fuzz/` package, as `lex`'s does. Open around it: `lower.rs` with `check.rs`; `nya
  build` and `nya run` calling `modules_generate` and `executable_link`; the diagnostic code a `LinkError` becomes when
  `nya build` reports it, COMPILER_SPEC's failed spawn naming the tool, held until then by `codegen_schedules`
  checking the error names `cc`; `check` lowering and generating every success; FastISel fallbacks counted, R-294; the
  trap kind reaching the crash handler, R-158.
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

- 2026-12-22, P2's query-counter gate: a body edit executes `file_parse`, `file_summary` and `file_diagnostics` once
  each and no other query of the table outside its body's; the language server's jobs run on the seed's
  `SimulatedExecutor` on a simulated platform; PROJECT_SPEC, Decisions.
- 2026-12-22, week 4's nya IR, code generation and link: the module's symbol table, the flat function arrays and
  constant records, aggregates as addresses, an aggregate argument by address and only an aggregate result waiting for
  P1a, the bitwise rows over integers and `b1`, the module-name and symbol rules, the context added by codegen, traps
  as `llvm.trap`, C imports declared `void()`, text once per byte string, a module split over 100 functions and
  verified once, FastISel's two `llvm_sys` calls, `cc` given objects sorted by name, hello's IR and the IR generator in
  `crates/fuzz/src/generate_ir.rs`; PROJECT_SPEC, Decisions.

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
- 2026-12-22, week 4's `std`: the operator set before P1a and the shifts waiting on R-116's `$U`, `@precedence` on
  every overload, `.none` on `range`, `compare` and `equal`, R-269's literal, `compare_` intrinsics returning `b8`,
  the checker skipping `PRECEDENCE`'s value, `std/meta.nl` opening with its scope line alone, `std/io`'s `write`
  import, `std/` in the marker scan, the `print_line_function` temporary; PROJECT_SPEC, Decisions.
- 2026-12-22, the golden document's format, decided by the designer's format: a section left out of an expected block is
  not compared, an empty one means no output; `check` and `error` cases compare the exit code and the `diagnostic`
  events of `-format json`, never nya's rendering of them; `build` cases list the files that must exist after the build
  under `artifacts:`; PROJECT_SPEC, Decisions.
- 2026-12-22, P1a's gate for declarations, control and integer conversions: R-044's integer rest as every widening
  pair run natively and a sign-crossing pair an error, R-198 split over P1a, P3, P5 and P10, R-210 over P1a, P2, P5
  and P6, and R-221 over P1a, P1b, P5 and P8, each by the phase landing its clauses; PROJECT_SPEC, Decisions and
  Phases.
- 2026-12-22, the rest of P1a's gate: R-030, R-113 and R-121 split by phase and a trap's column the failing
  operator's; the codegen stage's `codegen.functions` and FastISel fallback counters and `-compiler_dump llvm`, and one
  code for every unmarked write, R-047; P1a's part of R-140 named and `5.` and `.5` fixed to `5.0` and `0.5`; two
  files stating one name one error at both and `-format short`'s note lines, R-021, R-336; the harness column's
  `fuzz::model`, `fuzz::differential` and `parse_differential` surfaces; the `cli` target in the full tier with the
  executable's tests in `tests/cli/executable.rs`; PROJECT_SPEC, Decisions, Phases and File system structure.

## Questions

- `io.print_line` drops `write`'s results until it can branch, so a broken pipe, another write failure and a short
  write pass silently and exit 0, where Decisions E1 has a broken pipe exit 141 quietly and other write failures exit
  74 at exit, R-178. Options: (a) P1a's `print_line` loops over short writes with `loop` and `switch` and traps on a
  failure, E1's exits joining with `std/process` at P7; (b) all of it at P5 with R-209's macro, which removes the
  `print_line_function` temporary; (c) all of it at P7 with R-178's exit codes, a temporary row until then.
  Recommendation: (a) then (c): the short-write loop and a failure that never passes silently from P1a, E1's exact
  codes at P7 where their exit criterion lives.
- The frozen gate `lang::r401_lang_items_found_by_mark_and_only_in_std`, tests/frontend/lang.rs, checks a decoy file
  declaring `const String := struct { length: u8; };` at file scope and expects 0 diagnostics. R-258 puts `String` in
  the prelude whatever `std/core.nl` writes, and makes a file-scope binding of a prelude name R-210's shadowing error,
  so that decoy is 1 error by the language and `std` cannot make both hold. Options: (a) rename the gate's decoy to a
  name outside the prelude, a file-local `const Text := struct { length: u8; };`, keeping what the test means, a
  literal typed by the marked item and never by a lookalike; (b) exempt `String` or every `@lang` item from R-258's
  shadowing rule, which reverses R-258 for a name every file sees; (c) keep the gate and drop `String` from the
  prelude, contradicting R-258 and R-107. Recommendation: (a), the gate edited once by the designer, since gate tests
  are frozen to the agent. Week 4's `std/core.nl` keeps `String` `pub` as R-258 asks meanwhile.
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
- Golden document gaps, 2026-12-22: the fragments of `tests/golden/language.md` found 616 clauses the specs leave open,
  listed below by LANGUAGE_SPEC section. Options for each: (a) the designer states the clause, the reading a case took
  where it took one, and the case stands or is added; (b) the clause stays open, no case tests it, and a case that took
  a reading leaves the field out so it is not compared. Recommendation: (a) for each, so the golden document fixes the
  behaviour; meanwhile the cases stand as written, and a reading the designer rejects changes its case in the same
  decision.
  - Purpose and principles:
    - locations: diagnostic codes other than N0001 are allocated in order of first use (R-145), so no other code is
      fixed; each error location is the start of the token the case's sentence names (the misused name, the operator,
      the call's callee, the declared name of a declaration-level error, the import's `scope` word), by R-143's rule
      that errors point at the code the reader wrote; the spec does not fix the primary span's start for these, so a
      runner may need to accept the span containing that token
    - s01_scope_line_without_semicolon: skipped; PROJECT_SPEC says N0001 fires and the fix inserts `;`, but not whether
      the location is the `scope` word or the end of the name
    - s01_compile_time_trap_in_constant: skipped; a trap while a constant's initializer runs is a compile error naming
      the kind and the compile time call stack (R-121, R-143), but its primary location (the constant, the call or the
      trapping line) is not fixed
    - s01_compile_time_literal_bad_digit: skipped for the same reason; a literal function that asserts fails the build,
      location not fixed, and R-195 fixes the byte only for an error the function reports as a diagnostic
    - s01_tag_check_rejects_empty_command: skipped; `Command.check` reports at `target.span`, and whether a
      declaration's span starts at its tag line or its `const` is not fixed
    - s01_named_argument_is_an_error: skipped; R-063 says there are no named arguments, but whether `heal(amount = 5)`
      fails as a parse error at `=` or as an unknown name `amount` is not fixed
    - s01_private_field_is_an_error: skipped; `private` is not a word, but whether the error lands on `private` or on
      the following `weight` is not fixed
    - s01_build_message_loop_reports_editor_file: skipped; R-260's handler reports at `file.span`, and where a file's
      span starts (line 1 column 1, or its scope line) is not fixed
    - s01_build_options_frozen_after_messages: skipped; R-260 makes changing a grant after the first `build.messages`
      call an error, but not whether it lands at the `build.grant` call or at `build.messages`
    - s01_build_message_order_observed: skipped; a handler is compile time code, and the spec names no way for it to
      print, so R-260's message order is not observable in a golden case except through `out/gen` data whose `.nc`
      rendering of a list is not fixed here
    - s01_program_writes_its_own_control_form: rewritten over `repeat count {}` with a `u32` operand; an `unless
      condition {}` form takes a `b8` operand, and whether R-138's "no `b8` parameter switching behaviour" check flags a
      control form's condition is not fixed
    - s01_single_file_target_none: skipped; R-008 says a single file builds for every target but `none`, without saying
      whether `-target none` on one file is a usage error (exit 2) or a diagnostic (exit 1)
    - s01_scope_make: skipped; R-243 says `meta.scope_make` takes compile time tuples of name and value but not the
      name's type (String or a `meta` name)
    - s01_struct_make and meta.soa: skipped; R-170 and R-252 name `meta.struct_make` and `meta.soa` without the field
      list's form
    - s01_build_grant: the build.nl case grants `std/terminal` on the assumption that `std/io`'s print reaches it; R-130
      does not say whether `std/io` is itself pure or reaches a platform module, and a module no grant covers is pure,
      so without a grant the case might fail
    - s01_simulated_disk: `sim.platform(.{ seed = 7 })` assumes `files` and `faults` default to an empty disk and no
      faults; R-224 lists them as options without stating defaults
    - s01_fault_injection: skipped; with one fault entry of weight 1, the spec does not fix how often a weighted fault
      fires, so no seeded outcome is derivable by hand
    - s01_seeded_replay: skipped; "a seeded simulation run replays byte for byte" needs two runs compared, which one
      golden case cannot state, and no draw value of `context.random` is fixed by the spec
    - f-string formatting: cases print integers and Strings through `f"{...}"` assuming `Formattable` writes an integer
      in plain decimal and a String as its text; R-281 does not spell the integer format out
    - review rejected: adding `stderr:` to trap cases (s01_requires_violation_traps_at_run_time,
      s01_named_return_violated_traps): R-121 fixes only the first stderr line, and the handler then prints the report
      and the stack of R-242, one frame a line, whose frames and columns the spec does not fix, so any stderr section
      would compare text the spec leaves open; the section stays out, pending the orchestrator adopting the
      omitted-means-not-compared convention above
    - review rejected: adding `stderr:` to main-error cases (s01_main_error_exits_with_payload_exit_code,
      s01_main_error_without_payload_exits_one, s01_realistic_command_line_adder_bad_number): R-242 prints an error
      trace for an error leaving main without fixing its text, so stderr is not derivable; same convention applies
    - review rejected: adding stdout and stderr to `nya test` and `nya build` command cases: the spec fixes their exit
      codes (R-337) but not their human output, so those sections stay out under the same convention
  - Modules, scopes and packages:
    - R-021/R-306/R-086/R-229/R-240: the spec does not fix the primary span of loader, import and scope-argument errors;
      cases here put it at the import's path literal or `scope` expression, at a .ni file's line 1 for a .ni beside an
      .nl, and at the later binding for a name bound twice, which the runner should confirm.
    - R-021: two files of one directory stating one name: the file whose stated name differs from its file name also
      meets R-238's std/check error, and whether that second diagnostic appears beside the duplicate error is not fixed,
      so the case is skipped.
    - R-306: a file name holding `.` or `-` (`level.1.nl`, `my-lib.nl`) is allowed, but its stated name would be
      `level.1` or `my-lib`, which R-122 identifiers cannot spell; how such a file's scope line reads is not fixed, so
      no case uses one.
    - R-306: whether a reserved name with an extension such as `con.backup.nl`, a reserved directory name, or a C source
      differing from another only in case is refused at load, and where, is not fixed for files no import reaches;
      skipped.
    - R-306: whether the loader refuses a rule-breaking file that no import reaches is not stated; every R-306 case
      imports the file.
    - R-238: whether `scope "pool"` without a `(.{ })` call is an error or the default instance for a file with
      parameters is not stated; skipped.
    - R-238: whether `meta.declarations(s)` counts unexported declarations and the scope's own import constants is not
      stated; the cases use scopes holding only `pub` functions.
    - R-238: a `///` doc comment above the scope line is neither listed as allowed nor named as an error; skipped.
    - R-133 vs R-028: `@opaque` exports a struct's name and not its layout, while R-028 makes every field readable
      wherever the struct is; whether field access to an `@opaque` struct from another module is an error is not
      settled; skipped.
    - R-024: a real cycle across files (a constant in one file needing itself through another) is an error naming each
      declaration, but which declaration carries the primary span is not fixed; skipped.
    - R-124: whether one unused name of a scope pattern, `const .{ print_line, print_fields } := scope "std/io";` with
      `print_fields` unused, is an unused import is not stated; skipped.
    - R-025, R-065: no command or `meta` call in the spec prints a function's stable symbol text in a fixed form (`nya
      query symbols` uses R-336's forms, whose human layout is not fixed), so the symbol strings themselves have no
      golden case; only overload coexistence is covered.
    - R-286, R-291, R-292: the case format has no simulated git remote, submodule state or offline switch, so fetching,
      pinning, `@` resolution, diamond `@` conflicts, renamed upstreams and refused checkouts have no case here.
    - R-293: the edition statement's form is a dated decision at P11 not yet made; no case.
    - R-286: an SSH remote is an error, but no import text the spec gives reaches an SSH remote without git
      configuration (`url.<base>.insteadOf` or a `.gitmodules` URL), which the case format cannot state; skipped.
    - R-291: a package's import without `@` is an error, but a package exists only as a submodule checkout under the
      root's `vendor/` with a recorded commit, which the case format cannot state; skipped.
    - R-124: an import used only for a shape default has no case; the spec gives no example of a shape default declared
      in one scope and applied in another.
    - R-269: whether a library group is named in `@precedence` through the importer's binding (`groups.combine`) or the
      declaring scope's stated name is not fully fixed; the precedence-group case binds the scope under its stated name
      so both readings agree.
    - R-124: an import whose only use is the precedence group an operator joins, with the group not named through the
      import, has no case: the spec gives no way to join an imported group other than naming it, which is an ordinary
      use.
    - R-086: whether a `.ni` constant with a value (`pub const BODIES_MAX: u32 = 64;`) is an error is unclear: R-086
      says a declaration has a type and no value, yet lists constants and enums among what a `.ni` holds and its own
      example declares `pub const Body := struct { ... };`; skipped.
    - R-238: `meta.module().name`'s type is not fixed, so the `meta.module()` case only checks the call and prints
      nothing.
  - Declarations and blocks:
    - Locations of parse errors are not fixed by the spec; a missing `;` is placed at the insertion point right after
      the last token of the statement or declaration (where the certain fix of R-141 inserts it), and a statement-level
      error (continue on a block, break with a value on a loop, break out of a function) at the statement's first token.
      A runner may need to relax these columns.
    - R-027: whether a `;` after a statement that ends in a block (`loop { ... };`, `if c { ... };`) is accepted as an
      empty statement or is an error is not stated; no case.
    - R-027: `with` is in the list of forms that end in a block, but every `with` example in the spec needs an arena or
      simulated effect table whose construction the spec does not name in full; no case.
    - R-221: what `xs [i]` (a space before an index) reports is not stated, only that it opens a capture list; the error
      and its location are unknown, no case.
    - R-066: capturing a read-only `let` local as `mut` (`[mut x]` over `let x`) is not stated as an error in the
      section; no case.
    - R-066: whether an empty capture list `[] { ... }` is allowed (a block seeing only constants) is not stated; no
      case.
    - R-066: whether `break name;` inside a capture block may leave an enclosing labelled block is not stated (the text
      names only the enclosing function and loop); no case.
    - R-066: the move of a capture block into a named function is a language server action whose request and edit format
      this section does not fix; no case.
    - R-284: a labelled block used as a value whose body ends in a statement (`block:b { break b 1; }`) is not stated as
      accepted or rejected; no case.
    - R-284: a function returning a value whose body ends in a `loop` with no `break` (noreturn) is not stated to need
      no `return`: R-050 exempts only a body ended by a noreturn call; no case.
    - R-284: the core `loop`'s own label syntax is not shown, so "with a value on a loop" is covered only through `for`
      labels and loop variables.
    - R-241: the value of an `asm` block with no `out` operand, and whether the operand list may be left out when empty,
      are not stated; the statement case uses a `clobber`-only list and never uses the block as a value.
    - R-154: the location of the compile error for a literal failing a distinct predicate is not fixed; the case places
      it at the literal.
    - R-281: whether an f-string hole balances braces (a `.{ ... }` inside `{...}`) is not stated; no case puts a brace
      inside a hole.
  - Values and types:
    - Trap sites: R-121 fixes the line `trap: <kind> at path:line:column` but not which column of the trapping
      expression it names; these cases take the operator token of a binary operator or compound assignment, the `[` of
      an index and the first character of the callee path of a call, and the alias check's site as the call's callee.
    - Diagnostic columns: where the spec does not say which token an error points at, these cases take the offending
      operator, the value or argument that does not convert, the type name, the field or swizzle name, the `&` of an
      address-of, the `switch` keyword of an incomplete switch, the pattern of an unreachable arm and the start of the
      place of a refused assignment.
    - R-041: the diagnostic columns take the argument `Header` of `meta.size_of` and the `[` of the index, as the trap
      sites do; the spec fixes neither.
    - R-116 and R-045: the designer answered that shifts move to P5 (a generic `$U: Unsigned` count), but the spec's
      Phases table does not record it yet; the vector shift cases stay at P3 until it does, then move to P5.
    - R-032: `math.sum_wrap(values)` names neither the parameter type (slice or array, of which elements) nor the result
      type (the element type or a wider one), so its result for a given input is not derivable; no case.
    - R-032 and R-042: the shader exception (wrapping integers, GPU float precision) needs a shader entry, R-095,
      outside this section; no case.
    - R-239: `bits.BitSlice` and `bits.ones(column)` are named but the spec does not say how a `BitSlice` is made from a
      `b1` array or a struct-of-arrays column, so `bits.ones` has no case; the struct-of-arrays bit column, R-170,
      likewise.
    - R-239: the packing integer of a struct with fewer than 32 `b1` fields, `Tile` of three `b1` and a `u8`, is not
      fixed, so only the 32-switch struct's 4 bytes is asserted.
    - R-045 and R-110: R-110 attaches all six comparison operators to every float vector, while R-045 says only `==` and
      `!=` compare whole vectors and a lane-wise comparison is a named call; what `a < b` over two `f32x4` is (an error,
      one `b8`, or a `b8x4`) is unclear, so no case.
    - R-045: no `meta` call for a type's alignment is named, so the alignment clauses (`f32x8` aligned 32, `f32x3x3`
      aligned 16) have no case.
    - R-042: `math.close`'s third argument is shown only with both fields set; whether it may be left out or written
      `.{}` to take the defaults is not said, so the default tolerances are exercised through `~=` only.
    - R-042: `math.mul_add_fast` is outside the seed guarantee and has no fixed result; the `wasm64-web` relaxed SIMD
      and C-call control register clauses are not observable from a program's output.
    - R-214: `meta.clone_deep(value, memory)` needs an arena, whose creation this section does not give; no case.
    - R-327: an access outside a pointer's provenance is illegal behaviour with no fixed outcome outside the sanitizer
      modes, so no run case exercises it; two zero-sized values sharing an address is unspecified per run.
    - R-087: the alias-scope metadata and the absence of `noalias` are properties of the emitted LLVM, not of program
      output; no golden case.
    - R-046: the coverage check's fixed budget of matrix rows has no number in the spec, so no case builds a `switch`
      past it or fixes the text naming the budget.
    - R-212: the column of the `..` in a scope pattern is taken at the `..` itself, as the spec names no token for that
      error.
    - Phases: cases using `assert` are at P7, since the Decisions entry on P1a's part of R-121 leaves `assert` with the
      rows naming R-121 later; the R-327 `meta.same` and `meta.address_order` error cases stay at P3 with R-327, which
      names them, though R-247 places the `meta` primitives at P5.
    - R-212: whether a trailing comma may end a multi-line `.{ ... }` literal is not said, so the cases write none.
  - The core written as library:
    - stderr of a main returning an error is not fixed by the spec, and a trap's first line `trap: <kind> at
      path:line:column` (R-121, the byte column of the operator whose check failed) is followed by a stack trace, R-242,
      whose text is not fixed; those cases leave out the `stderr:` header, meaning stderr is not compared. If the runner
      can compare a stderr prefix, s05_result_parse_overflow_traps's first line is `trap: overflow at main.nl:21:28`,
      the `+` of `total * 10 + digit` (429496729 * 10 fits in u32, adding 6 overflows).
    - nya test and nya bench output formats are not fixed; those command cases leave out `stdout:` and `stderr:` and
      compare the exit status only (R-337: 0 passed, 1 failed test).
    - Diagnostic columns: the spec rarely fixes a diagnostic's location; error cases anchor at the construct the
      requirement names (the `?` or `!` operator, the `_`, the declared name, the attachment, the `switch`, the `or`
      default, the reserved word, the discarded call); the runner should confirm this convention.
    - R-035 `T ! E` does not exist: the location and form of the parse error are not fixed (at the `!` or at the
      following `union`); case skipped.
    - R-236 a `for` over `'a'..'e'` (exclusive char range, no walk) and indexing with a non-Integer range are errors,
      but where the error stands (the `for`, the range, the index) is not fixed; cases skipped.
    - R-236 `random.within(4..=12)`: whether `within` is a free function of std/random using the context generator or a
      `Generator` method is not stated; case skipped.
    - R-236 a generic `from_residual` in `$R` "that states what R must be": the form of that statement (a `requires`
      clause over `R`) is not shown; case skipped.
    - R-253 an inferred union with one variant name under two payload types is an error naming both, but its location
      (the `_`, the second return) is not fixed; case skipped.
    - R-253 `Result(T, _)` on a call cycle is an error offering the inferred union, but a recursive function also draws
      R-144's warning at a location not fixed; case skipped.
    - R-253 "A switch over an error union names every variant": whether a `case _` arm is refused there, beyond the
      coverage check, is not stated; only the missing-arm error is cased.
    - R-253 `_` in a generic type argument (for example `Option(Result(u32, _))`) is an error, but the spec shows no
      generic form beyond the function value and field types, and a let bound only to exercise it may draw an
      unused-binding warning whose presence is not fixed; cased for a field and a function value only.
    - R-253 tag numbering in sorted name order has no observable output fixed by the spec (meta.variant gives the name
      enum, not the tag number); not cased beyond structural equality.
    - R-034 `nya fix` rewriting `if let .some(v) := x { v } else { d }` to `x.or(d)`: what `nya fix` prints and whether
      a check reports the pattern first is not fixed; case skipped.
    - R-034 the std/check warning on a non-constant `or` default: the case assumes `nya check` runs std's registered
      checks by default and that a call with a run-time argument counts as not constant.
    - R-036 a compile-time `!` failure "fails the build with its trace": the trace text is not fixed, so the case lists
      the error at the `!` only.
    - R-036 Propagating and the trace ring recording each `!` (R-242, P10): the printed trace format is not fixed; not
      cased.
    - R-259 measuring-build call sites, fuzz edge counters and comparison operands, DWARF and jitdump, race
      instrumentation, the floating point control register assert after `@c_import` calls, AddressSanitizer and
      `testing.boundary` have no output the spec fixes for a golden case; only `#test`, `#bench` and `keep` are cased.
    - R-400 is a table of where each feature lives; only its observable consequences (prelude names without import,
      prelude shadowing, a program's own operator) are cased.
    - R-281 a string literal inside an f-string hole (`f"{f("x")}"`) may end the prefixed literal token; cases bind such
      values to locals first.
  - Structs, shapes and distinct types:
    - R-033: the reviewer's free-operator case used `3 * Sale.(10)`; an untyped literal converts into `Sale` and meets
      `Sale`'s inherited `(_ * _)`, so the case uses a typed `s64` operand instead.
    - Diagnostic columns: the spec fixes no column for any of this section's errors; every case places the error at the
      first byte of the expression, call or `let` the rule names, or at the declared name for a declaration error. A
      runner whose convention differs must rewrite the columns, not the cases.
    - R-033, R-044, R-154: a run time conversion into a predicated distinct that fails traps with kind `predicate`, but
      the spec fixes neither the column of `trap: predicate at path:line:column` nor whether the site is `T.(` or its
      operand, so no trap case is written.
    - R-223: whether `Ordered.total(f32)`'s `<` is the inherited IEEE `f32.(_ < _)` or `Ordered`'s default from the
      total `compare` is not stated (a member's own attachment wins, and the inherited operator is an attachment), so
      `-0.0 < 0.0` and NaN ordering under `Ordered.total(f32)` are not tested; and whether `std/core`'s module counts as
      the declaring module for converting a run time `f32` into it is not stated.
    - R-223: a bodiless attachment whose type does not mention `Self` is a forward declaration, R-256, but the spec
      shows no form defining it later on a struct, so the requirement-versus-forward-declaration split has no case.
    - R-223: "the shapes in the subject's declaring scope tried before those in the caller's" gives no example of two
      shapes at different steps defaulting one name outside `std/types`, so the step order has no case beyond the
      one-step ambiguity.
    - R-223: the requirement generic in `$R`, `from_residual: fn(residual: $R) -> Self`, met by overloads together,
      needs `!` and `?` residual typing from other sections; no case written.
    - R-223: the text of `nya check`'s listing of types meeting two shapes defaulting one name is not fixed, so no
      command case.
    - R-237: whether attaching `(_ == _)` without a `hash` or `@not(Hashable)` is itself an error, or only drops
      `Hashable`, is not stated; an error case passing such a type to `requires T: Hashable` would list one diagnostic
      or two depending on it, so it is not written (reviewer's request rejected for this reason).
    - R-375: `requires M: types.Functor` names an imported shape through its scope; the spec shows no `requires` clause
      naming a shape of another scope, only `types.Sum(u32)` naming a type, so s06_constructor_shape_result_map assumes
      the same member access.
    - R-209: the debug form of a `b8` field and whether `Type` in `Type.{ ... }` is qualified by its scope are not
      stated; the Formattable cases use only integer and enum fields and the bare name.
    - R-045, R-199: whether untyped literals type an `f16x4`, which has no arithmetic, is not stated, so only the `b8`
      vector is tested against `Addable`.
    - R-237: the signature of a program shape's attached compile time `induced` function is not given, so no
      program-induced shape case; `Defaultable`'s `default` call form is not given either.
    - R-237: induced `hash` walking parts rather than bytes is not observable through any named `std` call in this
      section, so no case.
    - R-373: a member parameter marked `$` where the requirement's is plain errors "at that use" in run time code, but
      whether the use is the generic body's call or the caller's call is unclear, so no case.
    - R-373: whether passing a generic function to a plain function-typed parameter is an error or instantiates from the
      parameter's function type, R-186, is unclear; only the `$` case is written.
    - R-373: the missing-attachment message is given in the spec's own backticked form; whether the backticks are part
      of the emitted text is not stated, and the error's column is not fixed.
    - R-373: whether `Option.map` is an attachment `std/core` makes or `Monad`'s default reached through an import of
      `std/types` is unclear ("calls the attachment as a method" against "takes `map` from it"), and an import used for
      nothing is an error, R-124, so the `maybe_port.map` case is not written.
    - R-374: `$A` binding the first parameter of kind `type` and `$M` never binding a function returning a type have no
      observable case without further unification rules.
    - R-234: `parse_prefix`'s signature and result are not given; `radix = .auto` reading `0x` prefixes is implied but
      not stated, so only `underscores = true` is tested; whether `s32.parse` accepts a leading `+` is not stated.
    - R-234: the round trip property `std/check` tests, and `std/serde` reading a foreign type through a wrapping
      distinct, need P8 libraries whose calls this section does not name.
  - The requires clause:
    - The site printed by the default handler's `trap: predicate at path:line:column` for a failed entry (the entry, the
      call, or the function for a return entry) is not fixed, so every trapping run case leaves its stderr section out.
    - Whether a variable's clause is checked on its initializer is not stated (only "after every assignment"); no case
      starts a clause variable outside its clause.
    - Whether a write through a `*mut` inside the callee is checked at the end of that statement or only when the call
      returns is not fixed; no case restores the clause inside a callee before it returns, except where a pointer store
      traps either way.
    - The context-write purity cases are phased P7 by R-138 (the check every build runs); context itself, R-200 but its
      per-thread split, lands at P5, not P9.
    - `sim.run`'s report of a stored-pointer write is covered only by its `failures` count: the failure's message, seed
      and step are not fixed, and whether a run goes on after its first failure is not stated, so no case counts
      failures exactly.
    - The rejection budget of property tests and the 50 percent failure rule belong to R-166; no case here relies on the
      reject share.
    - The location of a compile-time clause failure (literal, instantiation, import, or call) and of the clause syntax
      errors is not fixed by the section; cases place it at the construct the reader wrote: the literal, the type
      instantiation, the `scope` import expression, the callee name, the offending `or`, `&mut`, entry or name.
    - The site of the failure for a constant struct that breaks its clause is taken as its `.{` literal.
  - Sharing between threads:
    - R-333 "deadlock" finding when every thread is blocked with no pending timer: whether it occurs depends on the
      seeded schedule (a lock-order inversion deadlocks only under some interleavings), so no case fixes its exit; nor
      does the spec say which stream the finding and its thread stacks print to.
    - R-333 compare_exchange and compare_exchange_weak: argument order, how the optional failure ordering is passed and
      the result type are not stated, so the default failure ordering and the seeded spurious failures have no case.
    - R-333 Atomic(T) over std/mmio memory is a compile error: std/mmio's API for obtaining device memory is not named
      in the spec, so no error case can be written without inventing it.
    - R-333 atomic.fence(.relaxed) and loads with .release or stores with .acquire: the spec does not say whether these
      are compile errors, so they are left out.
    - R-202/R-333 add, subtract, exchange and the bitwise operations: whether they return the previous value is not
      stated; the cases use them as statements only.
    - R-202 overflow of Atomic add or subtract (wrap or trap) is not stated, so the cases stay inside each type's range.
    - R-235 slice.split_at_mut with an index past the count: the result (trap kind or other) is not stated.
    - R-235/R-318 a second destroy of a Mutex (through a copy): the spec says destroy is called once but does not say
      whether a double destroy is a reported finding for resources (R-188 names double free for allocations).
    - R-297/R-337 the text of a race, leak or no-progress finding and the stream it goes to are not fixed, so command
      cases compare only the exit code (1 for a failed test, 0 for a pass).
    - R-278 the message of the let mut error is fixed only for "a write through a let array"; whether passing to a
      Slice(*mut T) parameter reports that same text is not explicit, so the diagnostic carries no message.
    - R-235 names the channel of std/thread among the @synchronizes types, but the spec names no channel API
      (constructor, send, receive), so channel sharing has no case.
    - R-250 thread.start's signature is not given, so the "takes Sendable values only" compile error has no case here.
  - Inline assembly:
    - inout: the requirement names `inout` but writes no example of its form (`inout name: T = reg`, or a local bound in
      place?), so no case uses it.
    - empty operand list: whether a block with no operands writes `[]` or leaves the list out, as R-221 does for
      functions, is not stated, so every case has at least one operand.
    - x86_64 operand syntax in the text: whether `x86_64` text is Intel or AT&T syntax is not stated, so x86_64 cases
      use only operand-free instructions (rdtsc, rdtscp, rdpmc, mfence).
    - diagnostic location: the spec fixes no code and no span for an assembler error; cases assume the primary span
      starts at the opening quote of the text for a mnemonic or in-text register error, at the register token for an
      operand's register, and at `.wasm64` for an `asm(.wasm64)` block.
    - asm(.wasm64) scope: R-241 says `asm(.wasm64)` is an error and R-285 says it is an error "on this target",
      wasm64-web; whether it is also an error when checking for a host target is not stated, so both wasm64 cases build
      with `-target wasm64-web` only, where both readings give the one error at `.wasm64`, and no host-target case is
      written.
    - @naked: whether a `@naked` function whose one block names another architecture than the target's is checked and
      left out or an error is not stated, so no `@naked` case (R-180) is written here.
    - no call cost: "every build emits the block as LLVM inline assembly ... so it costs no call" fixes no observable
      artifact or dump format, so no build case checks it.
    - same register in and out: whether an `in` and an `out` operand may name the same register without `inout` is not
      stated, so cases keep them on distinct registers.
    - riscv64 extensions: only `.v` is named; other extension names (`.zbb`) are not, so no other extension case is
      written.
  - Names and declarations:
    - Diagnostic primary spans: the spec fixes no column for these errors; every case puts it at the first byte of the
      name or token at fault (the second or inner binding for shadowing, the forward declaration's name, the
      definition's name for an unmatched overload, the first non-ASCII byte, the `/` of `/*`), which the runner should
      confirm against R-140's primary span once diagnostics land.
    - R-210: whether a name breaking the case convention (a type in snake_case, a function in PascalCase) is a compile
      error, a std/check warning or nothing is not stated, so no negative case is written.
    - R-210: whether a `let` at a function body's top level may shadow a parameter (the parameters' block versus the
      body's block) is not stated; only inner blocks are covered.
    - R-210: whether a parameter of a function declared in a body may reuse the name of an enclosing body's local (the
      function never sees it) is not stated.
    - R-210: the positive case of `const _` needs a tag type with `#tag.Key` fields, which this section does not define;
      only the untagged error is covered.
    - R-256: whether an import line, `const io := scope "std/io";`, counts as the first definition after which a forward
      declaration is an error is not stated; every case puts the header block above the imports.
    - R-256: a definition whose type differs from its header line may report one error (the unmatched definition naming
      the closest) or two (that and the header line without a definition); R-142 suggests one but the spec does not say
      which, so the case is skipped.
    - R-256: a default written in a forward declaration's function type is implied an error by "a function type has
      none", but whether it is a parse error or a type error and where it points is not stated, so the case is skipped.
    - R-256: a header line for a `pub` definition: whether the header line must carry `pub` too is not stated, so no
      case covers exported definitions in a header block.
    - R-256: `requires` and `limit` on header lines, and a shape requirement's `requires` clause weakened by a member,
      need syntax for a clause on a bodiless declaration the section does not show, so they are skipped.
    - R-256: `const main: fn() -> Result(void, error.Error);` from the section needs a return form for `.ok` of
      `Result(void, E)` not shown here, so main's header uses `fn()`.
    - R-210: whether a `let mut` initialized from an untyped `const`, `let mut position := START;` with `const START :=
      5;`, counts as initialized only from untyped literals is not stated, so the case is skipped.
    - R-210: a body `const` initialized from a run-time local (`let count: u32 = 3; const COPY: u32 = count;`) breaks
      "always evaluated at compile time", but the spec states neither that this is a compile error nor where its span
      points, so no error case is written.
    - R-122: the non-ASCII identifier case necessarily holds non-ASCII bytes in its source block; its prose stays ASCII.
    - R-122: whether `//!` standing anywhere but above the scope line is an error is not stated.
    - R-256, R-086: "the declaration form stands in a `.ni` file" has no case: the spec never says how an importer
      reaches a `.ni` (R-021 and R-026 resolve `scope "..."` to a `.nl` only), and where a value-less `const name:
      Type;` constant of a `.ni` gets its value is not stated, so no complete program can be written without guessing.
  - Functions:
    - R-258/R-209/R-281: PROJECT_SPEC's Phases table closes R-209 (the `io.print_line` macro) and R-281 (f-strings) at
      P5, but P2 closes R-258 "but `f"..."`" and only R-258 (rest) at P6 adds `f"..."` to the prelude, so the Plan
      contradicts itself on when `f"..."` is usable; cases using `f"..."` are set to P6, the later reading.
    - R-063: `meta.caller()` as an implicit conversion's wrap site, R-120, and the `!` where such a conversion serves
      its early return, need a conversion function with a site default whose declaration form this section does not
      give, and inside a macro's expansion need a macro, R-255, written in another section; neither has a case. The
      operator-symbol clause is cased through `(_ + _)` and a program's own `(_!)`.
    - R-390: an `@interrupt` callee needs a `@naked` function with an `asm` body, R-180, whose syntax this section does
      not give; no case.
    - R-140/R-143: further span placements these cases assume: a branch used as a value that ends in `;`, the `;`; a
      capture in a constant's literal, the captured name; a `?` or `!` inside a deferred statement, the operator.
    - R-121/R-164: only the default handler's first stderr line of a trap, `trap: <kind> at path:line:column`, is fixed;
      the locals of R-164 and the stack of R-242 that may follow have no fixed text, so trap cases list that one line
      and the runner should compare a trap's first stderr line only.
    - R-067/R-054: the site a `limit` trap reports (the entry, the call or the back edge) is not fixed, so the trap at
      the N+1th back edge, the second call under `limit calls 1` and a `limit depth` overflow have no case.
    - R-140/R-143: the primary span is not fixed for several diagnostics; these cases place it at: a missing return, the
      body's closing brace; a bare value ending a body, the value; `else 2`, the operand; two `const _` with equal keys,
      the second declaration's `const`; a non-trailing default, the parameter's name; a `tail` that cannot take the
      frame, the word `tail`; a missing case, the `switch`; the recursion warning, the recursive call; a `while` or
      `loop` without a limit, its first word.
    - R-216: `todo` standing for "a whole function body" shows no syntax (`fn(...) -> T todo;` or a body block), so only
      `return todo;` and branch-value holes are cased.
    - R-216/R-340: the human output of `nya query holes` (ids, types, names in scope, tests) and its JSON field names
      are not fixed, so no case lists holes or shows that `unimplemented` is left out of the list.
    - R-054/R-390: the text of the maximum stack depth `nya build` prints per thread entry is not fixed, so no case
      compares it, and no case compares a successful `nya build -mode release` whose stdout would hold it.
    - R-390: whether slicing a `Slice` parameter, `values[1..]`, counts as slicing a parameter of the caller is unclear,
      since the slice's elements are not in the frame; no case uses it.
    - R-054/R-067: whether a cycle of two functions without a clause warns once per function or once per cycle is not
      fixed; no mutual recursion warning case.
    - R-067/R-311: no program form is given for nesting a type constructor's instantiations past the default depth of
      64; no case.
    - R-050: whether a body ending in a `loop` without `break`, of type `noreturn` but not a call, needs a `return` is
      not stated; no case.
    - R-219: whether a field initializer in a struct literal, `.{ keep = fn(value) value > 3 }`, counts as "the right
      side of `=`" is unclear, so that position has no case; the misplaced-position error is cased at the operand of
      `>>-`. The cases place its primary span at the literal's `fn`.
    - R-064: how a tag "attaches `label`" for traces and crashes is not shown; no case.
    - R-060: no size-of reflection name is given in this section, so `noreturn`'s size 0 and an empty `Slice(*noreturn)`
      have no case.
    - R-216/R-337: `nya fix` refusing a program with holes is cased with exit 1, R-337's code for a wrong program; the
      refusal's message is not fixed.
  - Arrays, slices and loops:
    - Trap site of a check inside `std`: the bounds check is `meta.trap(.bounds, ...)` inside `std/core`'s `(_[_])`, and
      R-121 says the line names "the operator whose check failed" without saying whether that is the user's index
      expression or the `meta.trap` call in `std/core`; the bounds cases encode the user's `[` column, the limit cases
      the column of `while` (the `limit` clause's check belongs to the template, and which token it reports is not fixed
      either). Trap cases print nothing before the trap, since the spec does not say whether buffered standard output is
      flushed when a trap ends the process.
    - Error locations are the start of the offending expression or token (the place written, the literal, the range
      expression, the name after break/continue); no section fixes the column a diagnostic points at, and no diagnostic
      code is fixed, so only `error` and the location are listed; only R-278's "`values` must be `let mut`" text is
      given.
    - R-277 uninitialized storage (kind `uninitialized`, the interpreter's mask naming the read, `freeze` under checks
      off): a user struct may declare a `meta.storage` field, but the spec gives no way to build a value of it with a
      slot left unwritten: a struct literal must give every field without a default, `meta.storage` states no default,
      `meta.storage_literal` and `Array`'s `.{}` hook write every slot, and no `let` without an initializer is stated;
      so `meta.element(meta.storage_start(&x.items), 0)` before a write has no `x` to read, and no case.
    - R-277 `DynamicArray` capturing `context.allocator` at first growth while a push runs under another allocator: the
      syntax for running code under a different `context.allocator` is in another section and not used here;
      `.create(memory)` needs an arena value whose construction (`arena.Arena.create(.{ capacity_bytes })` returns a
      Result) and pass convention are not fixed for this use, so no case.
    - R-277 `slice.of_one(&value)`: the spec names it but not the module that declares it or its import line, so no
      case.
    - R-277 `meta.storage_bit` / `meta.storage_bit_set` as user calls: covered only indirectly through `b1[N]`; the
      default value of a `b1` element for `.{}` is not stated, so the bit array cases spell every element.
    - R-278 map assignment `m[a][b] = v` over a map of maps: the map type's import path and creation API are not in this
      section, so no case.
    - R-278 slicing with an inclusive range (`values[1..=3]`) and with the standalone `(..)` outside an index: the spec
      says slicing is indexing with a range of an integer type but lists only the exclusive and open forms, so no case.
    - R-217 `zip`, `windows`, `chunks`, `scan`, `step`, `flat_map`, `filter_map`, `fold`, `reduce`, `min_by`, `max_by`,
      `for_each`: the spec names them but fixes neither their argument shape nor what they yield (tuples, slices, a
      start value), so no case; `collect(memory)`, `counts(memory)` and `group(memory, key)` and their arena-full
      failure need an arena whose creation for this use is not fixed, so no case.
    - R-217 whether `take` pulls one entry past its count, and whether `find` and `any` stop pulling at the first match:
      not stated, so the laziness case counts calls only before and after a full `sum`.
    - R-231 removal during a walk over a handle pool deferring the free (R-187, P9): the pool's API is in another
      section, so no case. R-231's trap when popping from a `list.Fixed` during its own walk: the `assert` sits in
      `std/list`'s `next`, so the stderr line `trap: assert at path:line:column` names a site inside `std/list` whose
      path, line and column the spec does not fix (nor whether it reports the user's `for` instead), and no text states
      that `list.Fixed` attaches `walk`; the case is skipped rather than written with a guessed site.
    - R-277 `xs[_]` in a body is a hole (R-216): the case is skipped. The text does not say whether the hole is the `_`
      argument or the whole `xs[_]`; as the argument, its expected type is the generic `$I: Integer` of `std/core`'s
      `(_[_])`, which no rule fixes for a hole, and the `trap: hole at main.nl:L:C` column differs between the two
      readings.
    - R-275 "a `for` over a value known at compile time stays a run time loop" is not observable in run output, and the
      cycle error of a definition whose expansion needs itself (R-198) needs a user template, so no case.
    - R-230 `while let`'s label is excluded from P1b and its form `(while let:_ ...)` is not written in the spec, so no
      case.
  - Expressions and literals:
    - R-121: a trap's stderr line `trap: <kind> at path:line:column` takes the byte column of the operator whose check
      failed, but a failed `assert` has no operator, so its column is not pinned; the run-time assert failure has no
      case. Custom handler cases list only what the handler prints.
    - Diagnostic columns: where the spec says an error is "at the literal", "at the operator" or "at the instantiation",
      the cases point at the first byte of that literal, operator or type; R-262's lexical errors point at the first
      wrong byte (`5.` at its `.`, `0755` at its leading `0`), and R-210/R-117/R-121 fix no column for a missing type, a
      missing initializer, a failed constant assert or a second crash handler.
    - R-262: a hexadecimal float without its `p` exponent, `0x1.8`, has no single wrong byte (the token is wrong only by
      what it lacks), so its column is not fixed; skipped.
    - R-121: `assert` lowers to `meta.check`, and the compile-time decision of both is delivered with R-121's rest at P7
      (P1a carries only the run time `overflow`, `division` and `shift` checks), so every case using `assert` or a
      constant `meta.check` is phased P7; run-time cases of earlier phases check values with `if` instead.
    - R-102: an anonymous `$T` literal never converts to a nominal type, but the error stands inside a generic body
      (`let size: Size = value;` in a `fn(value: $T)` given `.{ width, height }`), and the spec does not say whether it
      is reported at that line or at the instantiating call; skipped.
    - R-120: two `OneOf` payloads sharing a name: the only way to write two distinct types of one plain name is two
      modules' `Point`s, and whether `shapes.Point`'s written name is `Point` is not stated; a repeated name in the
      named form, `OneOf(.{ count = u32, count = u64 })`, may instead be a duplicate-field error of the literal at the
      second name; skipped.
    - R-261: an untyped shift by a negative amount, `1 << -1`, does not fold, and the spec does not say whether it is an
      error or which overload it takes; skipped.
    - R-261: whether `>>` of a negative untyped integer floors is stated only through "infinite two's complement" for `&
      | ^ ~`; skipped.
    - R-261: `0.1 + 0.2 ~= 0.3` is conditioned on a library where only `f32` attaches `~=`, and no `std` module is named
      for it; skipped.
    - R-261: `lanes.fold(u32.(0), fn(total, lane) total + lane)` needs std/iter's fold signature and the short closure
      form, which this section does not state; a local generic function stands in.
    - R-262: the float bound "exponent at most 100,000 in magnitude" does not say whether the exponent is decimal or
      binary; no case for the float bound.
    - R-262: `nya format`'s rewrites (uppercase hex digits, lowercase prefixes and exponents, and R-102's `.{ ... }` for
      a redundant `T.{ ... }` and the shorthand) have no stated command output or flag; no command case.
    - R-262: whether `0X`, `0B`, `0O` and a decimal `E` are accepted spellings, given that `nya format` lowercases
      prefixes and exponents; skipped.
    - R-262: `0xFF.abs()` needs an `abs` attached to the type an untyped receiver takes, which is not named; skipped.
      Prefixed literals in other bases, `base36"ZZ"`, name no `std` module; skipped.
    - R-102: the logfmt text `io.print_fields` writes is not fixed, so its case is check only; anonymous struct instance
      sharing is not observable in output.
    - R-107, R-112: the return types of `text.join`, `text.Buffer.create`, `Buffer.write`, `text.from_utf8_lossy`,
      `text.c_string`, `part.copy` and `iter.collect` are not stated (each may allocate and fail), so no case calls
      them, and R-112 has only its error case.
    - R-107: `text.fields`'s separator is not stated, nor whether `text.split` yields empty parts between adjacent
      separators; skipped.
    - R-107: a view read after its storage is gone traps with `memory` only in R-188's instrumented builds, which this
      format cannot select; skipped.
    - R-108: whether a `switch` over a `char` takes character literal cases is not stated; the classifier uses
      comparisons.
    - R-209: whether the `x` type prints lowercase or uppercase hex digits is not stated; the cases use values whose hex
      digits are all decimal digits.
    - R-209: rounding of a tie under `.precision` is not stated; the cases avoid ties. Whether the shortest float form
      switches to an exponent for very large or small values is not stated; no case prints one.
    - R-209: an attached `format` needs `io.Writer`'s write calls, which are not named; no case attaches one. Whether
      `{x}` of an enum without `format` prints `.name` is not stated; the cases use `{x:?}`.
    - R-281: whether a lone `}` in an f-string needs doubling is not stated; the cases use only `{{`. A hole cannot hold
      a `"`, since the prefixed token ends there, so string arguments are bound to locals first.
    - R-195: the parameter type of a prefixed literal's compile time function is taken as `$text: String`; the
      `meta.Literal` API a macro uses to report an error at a byte is not given, so no case reports one; `sql"..."` and
      `html"..."` name no import path here.
    - R-105: a symlink escape and an embed of a file another package under `vendor/` owns need a symlink or a package
      checkout, which this format cannot write; only the `..` escape has a case. Whether the runner's file block keeps a
      trailing newline is not stated, so the embed cases trim.
    - R-115: `Map(K, void)` needs std/map's construction API; skipped. Whether a `b8` converts to `b1` is not stated;
      skipped.
    - R-118: `Json.array <$> items` and `iter.map(Shape.circle)` need std/json and std/iter; a local function taking
      `fn(payload: Circle) -> Shape` stands in.
    - R-120: `$M($A)` binding of type constructors, R-374, and the two-way conversion of `?u8` into `??u32` have no
      case; "called by name" is read as an ordinary call, not an operator.
    - R-121: `checks = .off` needs `build.nl` syntax from another section, so the removable kinds have no case;
      `crash.is_sound`, `crash.can_draw`, `crash.viewer_spawn` and status 70 for a trap inside the handler need
      std/crash and a window; skipped. Whether `{trap.kind:?}` prints `.bounds` assumes `meta.TrapKind` is an enum.
    - R-325: the illegal behaviours are found by the reference mode, AddressSanitizer runs and the race detector, and
      the attribute scan is a compiler test; none is a run, check or error case of this format, so R-325 has no case.
    - R-316: guard pages and the `stack` trap need std/thread and R-054's recursion bounds, which decide whether an
      unbounded recursion even compiles; R-316 has no case.
    - The cases discard a `puts` result as std/io's own `print_line` discards `write`'s; that a discarded non-void
      result is allowed is assumed from it.
  - Methods and overloading:
    - R-185: the spec does not say whether a receiver that is no place (a call result) may be materialized for a `*mut
      T` receiver; only the `*T` case is covered.
    - R-185: the spec does not fix the location of an attachment-resolution error (the receiver, the member name or the
      whole call); cases anchor it at the member name or the receiver as noted.
    - R-185: f32 and f64 `minimum` is not defined as the most negative finite value or the smallest positive normal; no
      case reads it.
    - R-185: struct-of-arrays receivers (R-170) are left to the struct-of-arrays fragment, P10.
    - R-185: `u16.parse(text)!` and `Result.from_residual` need `std/text` and error unions not in this section; not
      covered here.
    - R-222: `nya check` lists every attachment of a type, but the spec fixes no output format for the listing; no
      command case.
    - R-222: whether a foreign attachment must be `pub` to reach a direct importer is not stated; cases mark it `pub` to
      stay on the side the visibility rule of R-022 clearly allows.
    - R-222: go to definition landing on the attachment is an LSP behaviour with no golden format here.
    - R-186: the `std/check` warning for a one-value form beside a batch form that does not call it (R-246) has no fixed
      text or code; no case.
    - R-186: the stable symbol carrying the signature (R-025) and headers naming every overload (R-256) have no golden
      output format in this section.
    - R-186: a cycle through resolution and a constructed scope feeding its own overload set (R-243) need syntax the
      section does not show; no case.
    - R-282: the location of the error for a parameter both members of a mutability pair fit is not fixed; the case
      anchors it at the argument.
    - R-282: the location of the error naming a set the expected type is in no member of is not fixed; the case anchors
      it at the call.
    - R-186: a compile time literal function is never overloaded, R-195, but the spec names no mark that makes a
      function one apart from its use in `name"text"` (any compile time function of a `$text`), so whether a second
      declaration beside such a function is an error at the declaration or only at a literal use is not fixed; no case.
    - R-282: `port <|> Option.pure(80)` relies on `<|>` and `Option.pure`, whose declarations are outside this section;
      no case.
    - R-282: the trap column for `let t: u64 = a * b` overflowing in `u32` is not fixed (operator or expression start),
      so no run case shows the trap.
    - R-282: the location of a derivation ambiguity (the root call or the inner node where choices diverge) is not
      fixed; the case anchors it at the root call.
    - R-313: `(_ < _)` as a postponed value needs the signature of the scalar `<`, which the section does not give; no
      case.
    - R-279: the message naming the import to add (R-141) has no fixed text, so the case gives the location only.
    - R-279: the `std/check` lint on an `@implicit` whose body allocates or loops (R-246) has no fixed text or code; no
      case.
    - R-279: `Result(u32, arena.OutOfMemory)` into a union and `Handle(Player)` need `std/arena` and handle declarations
      outside this section; no case.
  - Operators:
    - R-121/R-116: a trap's line names the operator whose check failed; cases with the operator in main.nl give its
      token's column.
    - R-116/R-121: `math.div_truncate(s64.minimum, -1)`, `math.div_euclid(s32.minimum, -1)` (trap kind `overflow`) and
      `math.shl_exact(u8.(129), 1)` (kind `overflow`) trap at a check inside `std/math`; the default handler's stderr
      line `trap: overflow at <path>:<line>:<column>` names a std file whose path, as diagnostics name it, the spec does
      not fix, and the format has no 'stderr not compared' marker, so the three cases (exit 101, empty stdout) are
      withheld until the path form or the marker is fixed.
    - R-257: after `.` any word is a field name, keywords included; whether a struct may declare a field named by a
      keyword (`struct { in: u32; }`) is not stated, so only a keyword member after `.` (`Option`'s `or`) is cased.
    - R-269: the qualified group name inside `@precedence`, `@precedence(order.merge)` for a group `lib/order` declares,
      is read from "a group's name is qualified by its declaring scope, `types.alternative`"; the spec shows no
      `@precedence` with a qualified group.
    - R-204/R-249: how a program names `std/flags`'s `flags(E)` (the spec writes it unqualified, outside the prelude)
      and how a set prints are not fixed, so `& | ^ ~` on a type that attaches them is cased on a user struct instead.
    - Diagnostic anchors are not fixed by the spec: cases assume an operator error at the operator token, a declaration
      error at its `const`, an unrelated-group or chaining error at the second operator, and an import conflict at the
      second import.
    - R-110/R-226: a `Map`'s constructor is not named (only `DynamicArray(T).create(memory)`), so `m[k]` returning `?V`,
      `map.put(key, value)!` and a map of maps `m[a][b] = v` have no run case.
    - R-193: `@allocates` marking, the language server's mark on each use and a `std/check` check forbidding it are tool
      behaviours with no golden form fixed.
    - R-193: the "`m[a]` is `?V`, not a place" message is given as a template; the case instantiates it as
      "`registry[0]` is `?Board`, not a place".
    - R-270: "After a block, a name continues the form only on the line of the closing `}` ..., so `if a { b } c = 1;`
      ends the form before `c`" contradicts itself, since `c` stands on that line; skipped.
    - R-270: whether `if 5 in span {` (with `in` a word inside the form) is an error or reads as a membership is not
      stated outright; only the parenthesized form is cased.
    - R-270: the rule that a declared group tighter than a trailing hole's loosest expression is "checked after the
      fold" names no concrete std form to test; skipped.
    - R-269: "never a relation between two imported groups" gives no syntax for the attempt (redeclaring `.add` in a
      program may declare a new local group); skipped.
    - R-269: "Assignment is a statement and has no value" fixes no diagnostic location for `let y := (x = 1);`; skipped.
    - R-116: `math.div_exact` on an inexact quotient: the outcome (trap kind or result) is not stated; skipped.
    - R-116: whether buffered standard output is flushed before a trap's exit 101 is not stated, so trap cases print
      nothing before the trap.
    - R-209/R-033: how a `distinct` value prints in an f-string hole is not stated; the case converts back with
      `s64.(sum)`.
    - R-110: `f32.total_order`'s return type is not stated; skipped.
    - R-268: whether a `for` over a `let mut` local array yields `*mut` bindings ("a place stays a place") is not
      observable without that; skipped.
  - Types and their tools:
    - Diagnostic primary spans are not fixed per error; cases anchor each error at the first byte of the offending
      expression, argument, field or declaration.
    - Whether `io.print_line` output written before a trap is flushed is not fixed; trap cases print nothing before the
      trap.
    - R-199: the `std/convert` functions that convert `f16` to and from `f32` are not named; no case converts an `f16`,
      and literals of type `f16` are avoided.
    - R-303: `f16` crossing as `_Float16` only where clang defines it is target dependent, and `u128`, `f32x4` and
      variadic `.ni` calls need a C library other than libc, which a single file cannot link and whose `build.nl` C
      source request is not named; skipped.
    - R-225: the members of `meta.type_info` are fixed only as `name`, `size`, `fields` with `name` (from the section's
      example); the spelling of alignment, offsets, marks, tags, variants and element types is not, so no case reads
      them.
    - R-225: the `name` a nominal struct reports (with or without its scope path) is not fixed; cases print the names of
      scalars only.
    - R-226: the entry form a `map.Map` iteration yields is not fixed, so insertion order and O(1) removal have no case;
      a `Map` is made with `.{}`, assumed from R-277's rule that every std container holds its allocator as
      `DynamicArray` does.
    - R-204: how an empty set prints and whether `~` complements within the enum's values or over the raw word are not
      fixed; cases test `~` only through membership and print only non-empty sets.
    - R-204: the import line for `flags` is not written in the spec; cases use `const .{ flags } := scope "std/flags";`.
    - R-201: the spelling of a `c_fn` parameter type is not written; cases use `c_fn(fn(left: *u32, right: *u32) ->
      c_int)`. Whether passing a `c_fn` to a nya parameter errors at the parameter or the call is not fixed; skipped.
    - R-233: `build.add_library(.{ kind = .shared })` names no builder, name or root argument and no artifact path, and
      `build.link_optional(...)` states no arguments; no build case.
    - R-227: `nya bind header.h` output text, the module that provides `c.callback`, the foreign-thread template API and
      reading `meta.c_union_read` over a bound library are not fixed enough for a golden case; only the `.ni`-only
      errors and a C callback through libc's qsort are covered.
    - R-304: `nya bind` per-target `.ni` selection and macro binding need a header and `nya bind` output; skipped.
    - R-200: `thread.start`, `workers.spawn` and `context.for_thread(.{ ... })` take arguments the section does not
      spell out, so the per-thread split (P9), the `Sendable` state error and the child random streams have no case;
      `nya check +context` output format is not fixed.
    - R-232: `cpu.has` under a simulation needs the `sim.platform` features option, which is not named; `cpu.x86.popcnt`
      and `cpu.arm.crc32` signatures are not given.
    - R-330: `@layout(.packed)` fixes no offsets beyond reordering for size; the case checks only the minimal size.
    - R-229 and R-228: a multi-file program needs `build.nl`, and from P7 R-130 makes every ungranted module pure with a
      warning, so the multi-file cases carry grants and sit at P7 or later. Whether `std/io` needs a `std/terminal`
      grant is not fixed; each case grants `main.nl` `std/terminal` and each library `.{}`.
    - R-121 and R-031: a `convert.exact` that fails traps, but its check sits in `std/convert` over the `convert`
      intrinsic, not at an operator in main.nl, so the trap site the report names is not fixed; the out-of-range
      `convert.exact` case is dropped, and u128 traps are covered through operators.
    - R-057 and R-130: the span of the error for an `@c_import` reached by a module whose grant lacks its
      `"c/<library>"` is not fixed; the case anchors it at the call of the imported function.
    - R-229: the `@single` error names both imports but its primary span is not fixed; the case anchors it at the second
      import in the depth-first walk, in `render.nl`.
    - R-144 and R-233: whether `nya check +strict` renders its diagnostics to stderr is not fixed; the command case
      lists them under diagnostics only.
  - Compile time:
    - R-078, R-105: the spec writes `file.embed` but never names the scope `file` comes from; if it is `std/file`, that
      is a platform module R-077 forbids at compile time, so no embed case is written.
    - R-079: the field names of `build.metadata` and the functions of `std/clock` and `std/entropy` are not named, so
      neither the timestamp nor a refused clock read has a case.
    - R-290: no compile time call the spec names returns a `*mut` into `meta.arena()` (`copy` gives `Slice(*T)`), so the
      `*mut` field path error has no case.
    - R-290: comparing pointers across allocations has a case through `meta.same` (R-110, R-327); ordering them through
      `meta.address_order` is left out since `Order`'s printing is not fixed here, turning one into an integer has no
      compile time spelling (`meta.address` is run time only), and zeroed padding and shared addresses are not
      observable.
    - R-289: the 64 byte hash rule and closure-literal encoding are not observable from a program.
    - R-311: `limit depth N` trails a constructor's body where `requires` does (R-067, R-052), and a lowered bound has a
      case; a raised bound that lets a finite recursion pass needs a compile time type branch inside a field type, which
      the section does not show, so it has no case. The instantiation chain text is not fixed.
    - R-077: the spellings of a GPU builtin, `asm`, `std/mmio` calls, a pointer made from an integer and platform module
      calls are not given here, so only the `@c_import` path has a case; whether a single file's own `@c_import` needs a
      `build.nl` grant (R-130) is unstated and the cases assume none.
    - R-080: the step budget's value is not fixed; the case assumes 10^12 iterations exceed it. Charging memo hits is
      not observable.
    - R-081: language server behaviour is not expressible in this format; the output of a passing `nya check
      +all_targets` is assumed empty.
    - R-085: the output of `nya explain +instances` is not fixed, so instance counts have no case.
    - R-376: the output of `nya test` law runs and of `nya check` untested listings is not fixed, so the section has no
      case for it.
    - R-377: the `Count` type `cardinality` returns, and the use of `Iso`, `absurd` and `fold_derive`, are not specified
      enough to write expected output.
    - R-375: a `CheckedSum` overflow trap prints locals by R-164 in a form not fixed, so it has no case; which operator
      groups need parentheses with `compose` reads two ways, so it has no case.
    - Locations: where the spec does not place an error (an undefined mark or tag, the R-290 field error, a per instance
      body error, `unroll for` over a run time slice, a tag check's `target.span`), the cases use the start of the
      offending token; whether `target.span` starts at the tag line or the `const` line is not fixed.
    - Calling a function-typed field as `value.field(x)` reads like a method call; the cases bind the field to a local
      first.
    - R-074: no syntax exists for a compile time function adding a declaration, so it has positive cases only; R-078's
      copied `dist/game` is not expressible beyond the build's exit status.
  - Reflection and debugging:
    - Diagnostic primary spans: the spec fixes no column for these errors; every case puts it at the first byte of the
      token at fault: the misspelt or undefined name, the `assert` keyword of a compile time assertion failing "at its
      site" (R-121), the name `main` for a wrong `main` type ("a compile error at `main`"), and the attached name
      (`HandlerFailed` of `HandlerFailed.exit_code`) for a rejected exit_code ("at the attachment").
    - R-242/R-253: a `main` returning an error "prints its chain with its notes" and, outside release, the trace, to
      standard error, with neither text fixed. The document format compares stderr exactly and has no 'not compared'
      marker, so the 12 error-return cases (no payload exits 1, payload without exit_code exits 1, payload exit_code,
      failing variant picks its code, usage variant exits 64, defers run before exit, error.error keeps the exit code,
      direct variant, error.create exits 1, context converting a const union, context keeping the exit code, context
      keeping an anonymous union) are withheld until the coordinator adds such a marker to the format.
    - R-160: the name of a `scope { ... }` declared in place, as `meta.scope().name` sees it inside, is not stated (the
      binding constant's name or none), so no case reads `meta.scope()` inside a scope block.
    - R-160: whether `meta.function().name` of an attached function (`Settings.clamp`) is `clamp` or `Settings.clamp`,
      and of a generic instance, is not stated; skipped.
    - R-160: whether `meta.function()` outside any function (in a top-level constant's initializer) is a compile error
      is not stated; skipped.
    - R-160: `meta.Function.frame_size_estimate` is written as a member path but whether it is a field of the value
      `meta.function()` returns or an attached function is not stated, and its value is the IR's estimate with no fixed
      number; the member names for signature, callers, callees, documentation and source location are not named;
      skipped.
    - R-160: `meta.Union`, `meta.Enum`, `meta.Constant` and `meta.Local` have no stated way to obtain one for a named
      declaration (`meta.declaration(name)`'s argument form is not shown), so no case reflects over them.
    - R-072: no member names are stated for a field's type, marks, offset or padding (only `field.name` and
      `field.default`, and `meta.type_info`'s `name`, `size` and `fields`), so fields' types, marks and padding are
      covered only through `meta.size_of`; `meta.type_info(T).name` for a program's struct (`Pair` or `main.Pair`) is
      not fixed and is not printed.
    - R-072: whether a tag type needs `#tag.Key` on a field to be used as a tag at all is not stated; the empty-tag case
      uses a tag type without one.
    - R-072/R-175: the order of `meta.tagged`'s entries is not stated, so the cases compare only counts and dispatch by
      name.
    - R-072/R-175: a failing tag `check` reports at `target.span`, whose start (the tag line or the declaration's
      `const`) is not stated; skipped.
    - R-161: `debug.print`'s output format, its stream (standard output or error) and the bound on a printed slice are
      not stated, and `io.print_fields`'s logfmt rendering of its label is not fixed, so those cases are `check` only.
    - R-161: `debug` is used by the section without an import line; PROJECT_SPEC's std layout lists `debug/` as
      nyangine's debug plugin ported in P13. The cases bind it with `const .{ debug } := scope "std";`, which must
      resolve to the module holding `debug.print` by P10.
    - R-162: the debug information (DWARF, CodeView, separate debug file of release and bench) has no stated artifact
      name or content a golden case can compare; no case.
    - R-163: `nya debug` serves the Debug Adapter Protocol; breakpoints, probes and conditions are set through DAP
      messages with no command line form or fixed output, so no golden case (a DAP session simulation covers it,
      PROJECT_SPEC P10).
    - R-164: a failed `assert a == b` in a debug build traps and the default handler exits 101 (R-121) with fixed
      stdout, but it prints the locals and both sides to standard error in no fixed text; the format compares stderr
      exactly and has no 'not compared' marker, so exit 101 alone cannot make a valid golden case. The case (`let
      expected: u32 = 3; let found: u32 = 4; io.print_line("before"); assert expected == found;`, exit 101, stdout
      `before`, phase P10) waits for that marker. Whether a program's own `@crash_handler` still gets them printed is
      not stated.
    - R-165: `nya run -record <file>` and `nya debug -replay <file>` give no combined form with the program path, the
      recording format and the divergence report's surrounding text are not fixed beyond "diverged at crossing N", and a
      case needs two commands (record, then replay) where the format holds one; no case.
    - R-208: the crash report's file name under `out/crash/program/` is a hash not fixed by the spec and its contents
      have no stated text format; `@secret` values are never rendered, with no fixed rendering to compare; no case.
    - R-242: the 4096-site trace ring, the "how many sites it lost" message, the `path:line:column function` frame lines
      and the release hint line need fixed message text around them that the spec does not give; no case. `NYA_TRACE=1`
      likewise.
    - R-242: whether an `exit_code` of 0, or one of a type other than `u8`, is an error is not stated; skipped. Whether
      `process.Exit.(101)` or `(70)` is refused is not stated; skipped.
    - R-242: `cli.Usage`'s fields are named only as "the message and the flag", so the 64 case uses a program's own
      `Usage` payload instead of `cli.Usage`.
    - R-273: the DWARF policy (collapsed glue lines, inlined macro frames, `@debug_info(.collapse)` and
      `@debug_info(.inline)`) is observable only through a debugger or debug info, with no golden form; only the origin
      half is covered, through diagnostics.
  - Extending the compiler:
    - Location convention assumed throughout: an error about a declaration, and a `target.span` or `declaration.span`,
      stands at the declared name; an error about a call at the callee's first token; `file.span` at 1:1; a write
      through a const pointer at the place's first token.
    - Location convention for an unresolved member, assumed: the error stands at the member name, so `build.add_check`
      in s19_build_has_no_add_check is at `add_check`, build.nl:8:11.
    - R-243: what `meta.scope_make` does with two entries of one name is unstated; no case.
    - R-243: mixing entry kinds (a value, a type, a function) in one `meta.scope_make` slice needs one element type the
      spec does not name; each case uses one kind.
    - R-243, R-255: how a macro such as `setters_derive` builds a function entry for `meta.scope_make` (an entry whose
      value is a `meta.Code` tree of kind entries) is not spelt out; no case.
    - R-243, R-074: no syntax adds a declaration to an existing scope, so "never adds to a scope someone wrote" has no
      negative case.
    - R-252: the argument form of `meta.struct_make`'s layout (offsets, size, alignment) is unstated, so a library
      computing a packed layout cannot be written; only the `@gpu.layout` marks are tested.
    - R-244: the node fields of the tree `meta.body` returns (statement kind, type, span, callee, conversion target) are
      unnamed, so no case reads a node; s19_body_read_in_check_function shows only that the call is accepted in a
      `@check`.
    - R-244, R-245: whether `meta.uses` takes a `meta.Declaration` or a function value, and whether it yields spans or
      use records, is unstated; no case.
    - R-246: the element type of `checked.calls(function)` is unnamed; the cases assume each call site carries `.span`.
    - R-246: the edge fields' types for `meta.imports(checked)` (`source`, `target`) are unstated, so a layering check
      comparing them cannot be written.
    - R-246, R-141: the constructor of a diagnostic's edit (`meta.Edit`) is unnamed, so no `nya fix` case for a `@check`
      edit.
    - R-255: the Code kinds are listed as expression, statements, arms, pattern, type, entries, while the spec's own
      `if` template reads `.block`; the cases use `.statements`.
    - R-255: whether a wrong kind at `code.append` or at a quote splice is reported at the macro's definition or at the
      use is unclear; no case.
    - R-255: the form that splices a `meta.name(...)` as a binding in a quote is not shown; no case.
    - R-255: whether `meta.Code` in a run time `let` is reported at the type or the value is unclear; no case.
    - R-255, R-271: whether an unresolved free name in a template's quote is reported at the quote or at the use is
      unclear; no case.
    - R-271: the `std/check` warning for a lazy operand spliced twice outside a loop has no stated location (template or
      use), and `std/check` runs in every build, R-138, so s19_operand_spliced_twice_runs_twice compares exit and stdout
      only, with no stderr or diagnostics section.
    - R-274: whether depth 64 means 64 expansions pass and the 65th fails is not pinned; only an unbounded expansion is
      tested.
    - R-274: native and interpreted macros return the same tree, which no program output distinguishes; the
      vendored-package grant is not tested.
    - R-260: whether `round_limit` counts all rounds or the rounds after the first is unstated; the cases use 4 where
      two rounds run.
    - R-260: how a constructed scope carries a tagged declaration, needed for the stale `meta.tagged` set error, is
      unstated; no case.
    - R-260: the order of `.checked`, `.linked` and `.complete` is not observable from a handler without a span to
      report at; untested.
    - R-260: the error for a request writing a source file has no stated location; no case.
    - R-251: "a function that does not return `meta.Code` never splices the tree" has no clean error case: a plain
      function holding `quote { $condition }` also holds a `meta.Code` in run time code, a second error of R-255 whose
      location is unclear, so the expected diagnostics are not fixed; no case.
    - R-009: `nya test`'s report text, and whether a test's own prints reach stdout, are not fixed, so
      s19_root_chosen_by_mode_test and s19_atomic_counter_race_free carry no stdout or stderr section and compare exit
      only.
    - R-297: the text of a race finding (both stacks and the seed) is not fixed, so s19_race_found_in_test_build carries
      no stdout or stderr section and compares exit only.
    - R-260, build kind: the build prints nothing for `build.copy_file`, so s19_loop_linked_default_subscription
      compares exit and diagnostics only; that `dist/tool` holds the bytes of the executable `.linked` names is not
      expressible in the format.
    - R-401: duplicate, mistyped and missing items arise only inside `std`, which a project cannot edit; only the mark
      outside `std` is tested.
    - R-250: `thread.start`'s argument form is not shown, so the non-`Sendable` refusal has no case.
    - R-249: the `(.{ _ })` hook is a macro over `meta.Literal`, whose element reading API is unnamed; no user hook
      case.
    - R-248: the `Slice` language item's overlap trap, R-087, prints a column for "the operator whose check failed",
      unclear for a call; no case.
    - R-255, R-195, R-186: an overloaded compile time literal function is an error, but whether it stands at the second
      declaration or at the literal `digits"80"` is unstated: a function is a literal function only by that use, and
      R-186 puts overload errors at uses; no case.
  - Memory:
    - R-189: the spec names no call by which a function "asks std for a scratch arena", so no case can reach the
      aliasing assert; no case.
    - R-187: `std/handle`'s pool API (insert, read, free) is not named, so the trap on a freed or reused slot and the
      retirement of a slot at generation wrap have no case; only the layout and the type distinction are tested.
    - R-187: whether `meta.zero(handle.Handle(T))`, generation 0 being the niche, is refused, `.none`, or traps with
      `tag` is not stated; no case.
    - R-379: R-379 has no phase in the Phases table (PROJECT_SPEC says the libraries of R-379 are std with no phase);
      each case's phase is the latest of its other requires.
    - R-379: the column of a struct-of-arrays and its indexing by `Index(T)`, and `Relative(T, W)`'s construction and
      `.get()`, have no named API; only `Relative`'s size and its not being `Plain` are tested. Whether indexing by a
      `RangeInclusive(Index(T))` is declared is not stated (only `Range(Index(T))`); no case indexes by one.
    - R-379: s20_index_is_not_integer assumes `std/index` attaches no `(_ + _)` to `Index(T)`; the spec states only that
      it is no member of `Integer`.
    - R-392: the return types of `List.head`, `List.rest`, `Vector.get` and `Vector.set`'s signature are not stated, nor
      Map and Set insert and lookup names, nor the builder's edit calls, so element values, the write-after-seal trap
      and the Monoid and Foldable members (`<>`, `types.fold`) have no case; cases read only `count`.
    - R-392: P7 delivers `std/persistent` but `persistent.X.create(memory)` takes an arena, whose `create` is R-188
      (rest) at P9; persistent cases are marked P9.
    - R-328: R-328 says debug, test and fuzz bytes of `push_uninitialized` read `0xaa` until written, and that the
      interpreter traps on such a read, while R-277 says a run time mask traps with `uninitialized` wherever checks are
      on; what a native debug build does on a read before the write is unclear, so no case reads an unwritten slot.
    - R-188: whether the quarantine of `Q` bytes delays reuse of an arena's own capacity after `scope_end` or `reset` in
      debug is not stated, so the reuse cases run with `-mode release`; the `build.nl` setting's name for `Q` is not
      given, so no case sets it.
    - R-188: whether a leak or double free report changes the exit status, and the report's text, are not fixed; no run
      case leaks. The same holds for R-318's three leak kinds (resource, freeing allocator, arena growth past its
      budget): `nya test`'s output and exit status on a leak are not fixed, and no API declares an arena's per-reset
      byte budget, so no failing leak fixture has a case.
    - R-266: the type syntax of `?c_fn(...)` is not shown in full (`c_fn(signature)`), so `meta.zero(?c_fn(...))` has no
      case.
    - R-392: an update into a full arena traps with `out_of_memory`, but the site of `trap: out_of_memory at
      path:line:column` lies inside `std/persistent` or `std/arena`, whose path and column the spec does not fix; the
      trap case is dropped.
    - R-188: the four AddressSanitizer traps (a stale pointer into an arena reset and refilled, an overflow past one
      push, a stack local kept past its frame, a pointer into a `std/list` buffer kept across its growth) exit 101 with
      kind `memory`, but stderr also carries the sanitizer's report with the allocating and freeing stacks in a form not
      fixed, and which operator's column a sanitizer finding names is not stated; the format has no not-compared marker,
      so these run cases are dropped and only the `#traps(.memory)` check case stays.
    - R-253: a `main` returning an error prints its chain to stderr in a form not fixed, so no run case lets an error
      leave `main`; propagation through `!` is shown into a caller that switches on it.
    - R-207, R-318: the output `nya test` prints for a passing `#traps(.memory)` test and for a test passing the leak
      check is not fixed, so those two cases are kind check and claim only that the test type checks.
    - Diagnostic columns: the spec does not say whether a `meta.zero`/`meta.default`/instantiation error sits at the
      call, its argument or the type; cases place it at the start of the call expression, and a type error on an
      argument or index at that operand.
  - Systems:
    - R-180: the parameters of an @interrupt function, the x86_64 frame pointer and error code, are not stated;
      s21_interrupt_x86_64_linux_runs and s21_interrupt_x86_64_windows_builds use the zero-parameter form, which the
      designer should confirm builds.
    - R-180: @interrupt without @naked is not said to be an error or to mean anything; no case.
    - R-180: "no other convention is written" names no syntax for writing a convention on a naked function (c_fn is not
      defined in the spec's examples); no negative case.
    - R-180: the checker treating a naked function as opaque (proves nothing, call graph ends there) has no observable
      output the spec fixes; no case.
    - R-180, R-181, R-305: build.nl's API for a none executable's memory layout (section load addresses, alignment,
      entry symbol, stack size) is not named, so no none program, kernel boot, vector table at address zero or
      undefined-builtin link error case can be written.
    - R-181: std/mmio names no function, so no device read or write, no address-zero access, no Atomic over std/mmio
      memory compile error and no interrupt-handler context restriction case can be written.
    - R-181: an interrupt handler's dedicated context (no allocator, only std/mmio) conflicts in form with R-180's body
      of one asm block; how a handler reaches std/mmio is not said.
    - R-182: std/jit names no function (mapping, handle type, call), so no JIT call case, and the format of the list of
      calls through it that nya build prints is not fixed.
    - R-305: whether a wasm64-web program's standard output reaches the runner's stdout is not fixed, so the nya-defined
      memcpy/memset on wasm64-web has no run case.
    - R-305: stack probes have no observable output the spec fixes; no case.
    - Format: stdout of a successful nya build is not fixed; build-only command cases list empty stdout and stderr
      sections per the format, asserting that a build prints nothing.
    - Format: diagnostic columns are not fixed by the spec; the cases anchor an error at the mark (@naked, @interrupt),
      the mark's argument, the first extra statement of a naked body, the asm text's string token, and the granted
      module's string in build.nl. The none single-file error has no source location and lists severity only.
    - Trap: whether std's default handler writes anything to stderr after the one trap line when no window is open is
      not fixed; s21_u128_division_by_zero_traps expects only that line.
  - The nya command:
    - Format: there is no stdin section, so `nya format -` (stdin to stdout) and the in-place output of `nya format`
      cannot be compared; s22_r004_format_in_place_then_clean checks only the exit code.
    - N0001's location is not fixed; cases place it at 1:1, the start of the first declaration standing where the scope
      line belongs.
    - R-337: "a declared command that has not landed exits 2 with `not supported yet`" depends on the phase the compiler
      is at, so it has no golden case.
    - R-337: exit 3 (missing runner, unreachable host, refused credential) depends on the host; the runner cases
      (s22_r287_*) assume qemu-user is installed, and no missing-runner case is written.
    - R-337: exit 4 needs `-compiler_fault <probe>`, whose probe names the spec does not list; no case.
    - R-288/R-008: a single file built with `-target <arch>-none` "is an error saying so", but whether that is a usage
      error (2) or a diagnostic (1) is not stated; skipped.
    - R-288: the output paths of wasm64-web (`index.html`, the `.js` loader and the `.wasm` module under out/bin/) and
      of a Windows executable (with or without `.exe`) are not fixed; no artifact cases for them. The `.apk` name
      `out/bin/game.apk` is read from "under the executable's name".
    - R-307: the grant names for a write outside out/ are not given (only `.run` is), and std/build names no request to
      run a process, so no positive vendored-grant case is written; the negative case checks only exit 1, the
      diagnostic's location being unstated.
    - R-338's example `-only game.mailbox_loses_nothing_under_stalls` writes a symbol without its signature, while R-025
      makes the stable symbol `<scope>.<name>(<parameter types>) -> <return type>`; cases use the R-025 form.
    - Which platform module `std/io`'s `print_line` reaches (R-130) is not stated; build.nl cases grant `std/terminal`
      to the module that prints.
    - `context.environment.arguments`: whether it holds the program name first is not stated; argument cases read
      through `std/cli` instead.
    - `nya eval` prints its value "through reflection"; the rendering of an integer as its decimal digits is assumed for
      s22_r340_eval_constant and s22_r340_eval_function_call.
    - R-285 `build.web.threads = false`: how build.nl sets it (an assignment to the scope or a Builder field) is not
      stated; no case.
    - R-013: std/build names no function or field for C sources and static C archives; no case.
    - R-134: the span names `context.profiler.spans()` reports for functions are not fixed, and String equality is not
      named, so no case reads the spans; the out/profile/ file names are not fixed.
    - R-012 none targets need build.nl to state an entry and memory layout (R-181), whose API this section does not
      give; no none case.
    - R-001 `nya test -only s -match x` given together: whether that is a usage error is not stated; skipped.
    - s22_r337_parse_from_*: `cli.parse_from(T, arguments)` needs an argument list; the spec gives neither the type of
      that list nor a literal for it, and does not say whether `context.environment.arguments` starts with the program
      name, so the exit 64 and exit 0 outcomes cannot be fixed; no case. `cli.parse(T)` cases cover exit 64 instead.
    - R-134: no spec text says which mode `nya run` uses when `-mode` is absent; the default-mode case is dropped (the
      explicit `-mode debug` case stays).
    - R-001 `-compiler_seed <n>`: the seed also seeds the fault points (COMPILER_SPEC, Deterministic simulation), and
      the spec does not say which seeds inject no fault, so a fixed output under a seed cannot be stated; the format has
      no "two runs equal" comparison; no case.
    - R-010: the `human` and `short` line of `nya version` is fixed as `nya commit <hex> dirty <bool> built <time> mode
      <mode>` (PROJECT_SPEC, Decisions), but its values vary per build and the format compares stdout lines exactly,
      with no pattern; s22_r010_version checks the exit code only.
    - R-010: the build metadata stored inside every executable (commit, dirty flag, timestamp, mode) is not readable by
      any command or library the spec names, so it gets no golden case.
    - R-340 phase: the Phases table gives `type`, `definition`, `references` and `symbols` to P2, while PROJECT_SPEC's
      Decisions entry on declared commands lands the `query` command at P5; cases follow the Phases table.
    - R-307 vendored cases (s22_r307_vendored_build_nl_does_not_run, s22_r307_vendored_write_without_grant): R-021 and
      R-286 resolve a dotted path under `vendor/` only inside a git repository whose `vendor/` holds a submodule; the
      runner must make the case directory a git repository with `vendor/github.com/someone/engine` as a submodule, or
      the import goes to the per-user cache over HTTPS.
    - R-005 (`nya lsp`): a language server session over stdio is an LSP message exchange, not a program, a command line
      and its output; no golden case.
    - R-007 (tree-sitter grammar): a grammar test over `std/` and `examples/` with the tree-sitter tool, outside `nya`;
      no golden case.
    - R-402 (Neovim plugin): a headless Neovim test of an editor plugin, outside the compiler; no golden case.
    - R-302 (vendor SOURCE records): a property of the toolchain repository's `vendor/` files, not of any program; no
      golden case.
    - R-308 (`std/platform` table): the section names the library but not its declarations' names or the form a program
      reads them in; no golden case.
    - R-011, R-013, R-300, R-301 internals (built-in lld, no system linker, the manifest's content, the APK's form) are
      artifacts' internals the format cannot compare beyond existence; only output paths are checked.
    - R-001 `nya watch`, `nya debug` and `nya mcp`: each is an interactive session (a file watcher patching a running
      program, a Debug Adapter Protocol session, an MCP exchange over stdio), not one command line with a fixed output;
      no golden case.
    - R-001 `nya explain +instances`: "shared instances" is not defined in this section, nor what program the command
      reads without a path; no case.
    - R-285 `asm(.wasm64)`: R-241 gives no wasm64 mnemonic or operand form, so a block for that architecture cannot be
      written from the spec; only the `@naked` error has a case, written with an `x86_64` block, which R-241 checks and
      leaves out on another target.
    - R-001 warning cases (s22_r001_check_*, s22_r001_build_with_warning, s22_r001_boolean_cleared) take the warning
      from recursion, R-054, P9. An unbounded `while` warns through a `std/check` check, R-067, R-246, but R-246 runs a
      `@check` only in a program importing its scope, and whether a program that never imports `std/check` gets that
      warning is not stated, so the P5 form was not used.
  - Diagnostics:
    - R-140: only N0001 has a code the spec fixes; N0142 appears in the rendering example but codes are allocated in
      order of first use (R-145), so no other case states a code.
    - R-140: no message text, label, note, help text or candidate list is fixed by the spec, so the 32-candidate cap
      with the count beyond, closest-first order and types in source syntax have no case.
    - R-140, R-336: the human rendering, colour, `-format short` lines and `diagnostic` json events (byte ranges, end
      columns, text, source, the [package] prefix and 1 KiB cap) carry message texts the spec does not fix, so no case
      compares them.
    - R-140, R-001: `nya explain N0001` and `nya explain +list` print texts the spec does not fix; no case. PROJECT_SPEC
      also places `nya explain`'s texts in P7 and `nya fix` both in P2 (command landing decision) and P7 (Plan prose).
    - R-141: `nya fix` output and the rewritten file are not comparable in this format (one command, no file
      comparison), so fixes are shown as broken/restored pairs instead.
    - R-141: the primary location of a missing `;`, a missing `mut`, a missing struct field, a type mismatch, an untyped
      `.{ }` literal and an unimported `@implicit` is not fixed by the spec (R-309 only targets 90% overlap with the
      mutated bytes), so those negative cases are skipped; positive restored forms are given where possible.
    - R-140: the location of an unresolved enum variant written `.nroth` (at the `.` or at the name) is not fixed;
      skipped.
    - R-142: whether an import whose only use is misspelt also gets the unused-import error of R-124 (two diagnostics)
      or is silenced as one cause is not stated; skipped.
    - R-143: the primary location of an exhaustiveness or initialization error (the `switch`, the scrutinee, or the
      first missing path) and how the breaking path is shown are not fixed; only the exhaustive positive case is given.
    - R-143: the location of a compile time error and the form of the compile time call stack are not fixed; skipped.
    - R-143: whether a chain `if ... else if ...` used as a value without its final `else` is reported at the outer or
      the inner `if` is not fixed; skipped.
    - R-144, R-233: R-233 says a `@deprecated` use "is an error under nya check +strict" while R-144 says warnings fail
      `+strict`; the severity under `+strict` is unclear, so no `+strict` case for `@deprecated`.
    - R-144: `+strict` failing on warnings is assumed to exit 1 (R-337 lists no code for it explicitly).
    - R-144, R-336: command cases list exit and diagnostics but no stdout, since diagnostics go to stdout in a rendering
      whose message text the spec does not fix; the runner is assumed to compare diagnostics from the events.
    - R-145: the golden files under tests/diagnostics/ and the rendered human output are a repository test layout, not a
      program behaviour; covered only by the N0001 case.
    - R-146: language server completion after `value.` is not a check, run, build or command outcome; no case.
    - R-309: the mutation generator and its pass rate are a tracked budget, not a golden case, and R-309 has no row in
      the Phases table; the broken/restored pairs follow its rename shape without claiming it.
    - R-272: the note showing a user operator's or macro's expansion, hover, go to definition and `nya query expand -at`
      output are not fixed texts or are editor features; no case.
    - R-272: the P2 row lists `R-272 (diagnostics)` and the P5 row `R-272 (nya query expand, hover)`; diagnostic cases
      take P2 as the floor and the latest phase of their other requires.
    - R-141, R-238: `scope main` without its `;` is a scope line missing its `;`, a certain `;` insertion; where a
      missing `;` is reported is not fixed, so no case.
    - R-140, R-238: an empty file lacks both a scope line and `main`; whether `nya check` reports only N0001 is not
      stated, so no case.
  - Speed and hot reload:
    - R-014: every row of the speed table (1M lines/s frontend, 0.7 s body check, 3 s target and 6 s gate cold build, 1
      s warm build) is a benchmark budget over the 1M-line corpus, not a golden output; no case.
    - R-014: `nya build` writing every function ahead of time has no fixed artifact path or message in this section for
      a build case to compare.
    - R-016: the 8 ms rebuild, 10 ms pending and 60 ms executable rewrite are timings of `benches/hot_reload`; the
      format has no way to express a save during a session or a timing.
    - R-016, R-018, R-029: every `nya watch` behaviour (patch on save, printed patched names with file and line,
      revisions, the events pending/applied/rejected/rerun/held, `running 14, source 15`, a failed save keeping the old
      program, the `hole` stub of a deleted function, coalesced patches, `#program.Startup` not rerun, rerun of `main`
      with state carried field by field, `migrate` hooks, a refused rerun naming the field) needs a sequence of edits to
      a running program; the case format has one source snapshot and no save steps, and the spec fixes no exact text for
      the patch line or the rerun and refusal messages.
    - R-018: on `none` and `wasm64-web` watch restarts instead of patching; needs runners and edit steps, not
      expressible.
    - R-019: a thread that never reaches a safe point being named after one second, and code kept mapped while a frame
      runs it, need a watch session with a patch; not expressible.
    - R-019: whether `hot.safe_point()` exists in a release build (R-135 says it exists in every debug and dev build;
      release is unstated) is unclear; no case calls it in release.
    - R-019, R-135: an `#invariant` failing at a safe point in a debug build: the spec says a failure prints the seed
      that reached it, but not the line format, whether it ends the process with the trap handler's 101, or which seed a
      plain `nya run` uses; skipped. `#invariant(.{ every = N })`'s counting start (whether the first or the Nth safe
      point runs it) is unstated; skipped.
    - R-019: the `c_fn` trampoline through its slot (R-201) needs a C callback case whose observable result does not
      differ from a direct call; left to the C interop section.
    - R-063 via R-016: calling a function value while leaving out a defaulted argument is an error, but the spec fixes
      neither its code nor its primary span; skipped.
    - R-312: language server and warm `nya check` latencies are p99 timings in the simulated session suite, not golden
      outputs; no case.
  - One program for every build:
    - R-198: the cycle error's primary span is not fixed by the spec; the cycle cases take it as the use, inside the
      step with the smallest stable key (COMPILER_SPEC: a declaration's stable symbol, scope then name), through which
      that step needs the next one (the field type, the constant reference). Only the location is compared; the message,
      which names each step, is not fixed and is left out.
    - R-198: the 100-schedule-seed identity of P2's gate is not expressible as one golden case; s25_cycle_threads_one
      and s25_cycle_threads_host compare -compiler_threads 1 against the default host count instead.
    - R-198: a type or declaration constructed by another compile time function, R-170, needs `meta.struct_make`'s
      signature, not stated in this section's reach; skipped.
    - R-197: a requires entry over constants failing on the live side fails the build, but where the diagnostic stands
      (the call or the clause) is not fixed; the negative of s25_windows_only_requires_passes is skipped.
    - R-197: an `asm` block for the other architecture with a bad mnemonic is an assembler error, but its diagnostic
      location (block, string, or line inside the string) is not fixed; skipped.
    - R-197: the linker dropping every function the exact call graph never reaches is observable only in the
      executable's symbols, which the expected format cannot state; skipped.
    - R-197: inside `build.nl`, `build.target` versus `builder.target` and the compile time cache keyed twice are not
      observable: compile time code has no effects (R-078) and the format names no artifact list; skipped.
    - R-197: the R-075 exception (an `if let` over a compile time `.none` in an `unroll for` copy dropped unchecked)
      needs the tag-read form over `meta.fields`, not shown with a value type here; skipped.
    - R-197: "no feature flags" has no syntax to test against; no case.
    - R-197: `build.mode`'s enum values are assumed to be the mode names of R-134 (`.release`, `.debug`, `.dev`); the
      spec names the type `build.Mode` but never lists its values.
    - R-256 via R-198: a forward declaration after the first definition and one without a definition are errors, but
      their primary span is not fixed; skipped.
    - R-197 via R-081: `nya check +all_targets` checks every target pair of R-012, which includes `<arch>-none`, but
      R-288 makes targeting `none` from a single file an error; whether +all_targets skips pairs a single file cannot
      target is not stated, so both all-targets cases (passing check, dead-side bug found) are skipped.
  - Porting support:
    - R-191, R-196 and R-179 state how the port is run, oracled and generated (C twins, pinned commits,
      -ffp-contract=off, build.nl, Lua bindings); no golden program in this document can observe them, so they have no
      case.
    - R-190's "a ported module passes nya fix and std/check with nothing to change": the spec fixes no output text for
      nya fix or std/check on a clean file, so no command case was written.
    - Trap cases (math.div_truncate(s64.minimum, -1) traps overflow; math.div_truncate(a, 0) traps division): the
      default handler writes "trap: <kind> at path:line:column" with the column of "the operator whose check failed",
      but for a call to math.div_truncate the spec does not say whether the site is the call in main.nl or the check
      inside std, so the stderr line cannot be derived; skipped.
    - math.shift_right_arithmetic(x, n): the type of n and whether n >= the bit width traps with kind shift as the plain
      shifts do is not stated; edge cases at n = 32 skipped.
    - Diagnostic columns for operator errors (signed / % >> & ~) are placed at the operator's byte, and for declaration
      errors (duplicate overload, non-trailing default) at the declaration's name or the parameter; the spec does not
      fix the anchor of these errors; likewise a `!` error is anchored at the `!`, a failed generic `requires` at the
      instance's type, a capture-placement error at the literal's `fn`, a missing attachment at the called name, so
      these columns rest on that convention.
    - f-string escapes: the spec gives `{{` for a brace but no form for a literal closing brace, so no brace-escape case
      was written.
    - f-string defaults: the default fill character, the case of `x` hex digits and the split of odd padding under `^`
      are not stated; the print case uses explicit fills, a digit-only hex value and even centre padding instead.
    - The table rows mapping to P5 to P10 forms (nya_pp metaprograms R-170, std/meta reflection R-072, .nc files R-177,
      @c_export R-058, meta.tagged systems R-175, #if components R-197, @crash_handler R-121, context R-200, flags(E)
      R-204, #program.Startup R-206, c_fn R-201, Atomic(T) R-202, arena parameters R-189, error call chains R-036,
      R-063) belong to their own sections' fragments and are not repeated here; the rows for container macros (R-051),
      NYA_TRY (R-035, R-036), nya_lambda (R-053), functions over the entity struct (R-185, R-186) and nya_print (R-209,
      R-281) have one small case each here, their full coverage staying with their own sections.
  - Effects and simulation:
    - R-130/R-132: the primary span of the std/check grant errors is not fixed; the cases assume the start of the
      offending expression (the `scope "..."` import expression, the `context.clock.now()` call, the grant's string
      literal).
    - R-130: a module no grant covers is pure with a warning naming the closest grant; the warning's span is not fixed,
      so no case states it.
    - R-130: a pure module's own `@c_import` of a library it was not granted is implied to be an error, but neither the
      rule nor its span is stated; skipped.
    - R-130: whether a module granted some platform modules may call an effect table of the context it was not granted
      (context.clock from a module granted only std/file) is not stated; skipped.
    - R-132: a vendored package's grant path form (`build.grant(builder, "codeberg.org/someone/thing", ...)`) is not
      stated, and a test directory outside a git repository resolves git imports in the per-user cache, so the
      vendored-package cases are skipped.
    - R-224: `file.write`'s signature is not given (only that it is atomic by default), so the atomic
      temporary-and-rename write has no case.
    - R-224: no directory listing API is named, so the non-UTF-8 directory entry error item has no case.
    - R-224: the fields of an effect table struct are not named, so a hand-written forwarding wrapper interposed with
      `with` has no case.
    - R-224: how often a weighted platform fault fires (relative to the faultless outcome) is not fixed, so no case
      states the outcome of a write_fails, short_read or power_loss run; the spec's own `save_survives_a_failing_disk`
      example `!`-propagates the injected failure, which reads as a failing test.
    - R-224: `sim.record`, `sim.replay` of crossings and `std/workflow` (`workflow.Queue`, `#workflow.Workflow`,
      `workflow.Run`) have no stated API beyond their names; skipped.
    - R-224: the type of `context.allocator` is assumed to be the `*mut arena.Arena` that `file.read_all(path, memory)`
      takes; not stated outright.
    - R-264: whether `run.step` counts from 0 or 1 is not fixed; the heal-window case is written to hold either way.
    - R-264: `sim.Options` field defaults (heal_steps when unset) and `options.files`'s literal form are not stated;
      cases always set heal_steps and start from an empty disk.
    - R-339: the format of `sim.replay(model, .{ steps = .{ ... } })` steps and the file name written under `out/sim/`
      are not fixed; skipped.
    - R-322: the conformance suites are std's own tests with no user-facing form; no case.
    - R-321: a statement of what a pass guarantees; it has no observable behaviour of its own beyond R-332, R-135 and
      R-240's cases.
    - R-341: the trust section's text and its json keys are not fixed; skipped.
    - R-314: the PCT depth option's field name, the per-thread step budget and its finding text are not fixed; only the
      trap-is-a-failure clause has cases.
    - R-135: whether a direct call of an `#invariant` function by the program is an error is not stated; skipped.
    - R-135: the failing-invariant trap's stderr text (the seed it prints) is not fixed, so that case leaves stderr
      uncompared.
    - R-009: the position of `-seeds <n>` relative to the file argument of `nya test` is not fixed; the case writes `nya
      test main.nl -seeds 3`, path first as the usage line `nya test [path] ... [+reference]` puts it.
    - R-242: main returning an error prints its chain to stderr in text the spec does not fix; those cases leave the
      stderr section out so it is not compared.
    - R-339: under `nya test` a failing `sim.run` is shrunk, reported and written to `out/sim/`, but whether that fails
      the enclosing `#test` is not fixed; s27_sim_run_check_failure_counted, s27_invariant_broken_is_failure and
      s27_check_trap_is_failure assume the exit code follows the test's own asserts (exit 0).
    - R-224: the form and primary span of the error for a store into the read-only `context.environment` are not fixed;
      s27_environment_store_is_error assumes the start of the assignment statement, and whether `with
      context.environment = ...` is allowed (as `testing.main` implies) is not stated, so it has no case.
    - R-130: the primary span of the `std/os/*` reach error is assumed to be the import's `scope "std/os/none"`
      expression, as for the other grant errors.
    - Rejected review finding (s27_environment_arguments_empty): R-200 fixes `arguments` as "the rest of argv" after
      `program`, argv's first entry, so `0 arguments` for a run without arguments follows from the spec; the case stays.
  - Tests, fuzzing and benchmarks:
    - Command cases: the human form of nya test, nya fuzz and nya bench output and the summary's `counts` keys are not
      fixed by the spec, so command cases compare the exit code only and leave out stdout and stderr sections; the
      runner must treat an absent section as not compared.
    - R-338: the `repro` and `artifact` fields of a failure event are fixed in form, but the seed in `repro`, the crash
      file's `<hash>` and the JSON event layout around them are not, so no case compares them; only the repro command
      form is run.
    - R-168: the form of a code block in a `///` comment (fence tag, whether it holds statements or a whole scope, which
      names it sees) is not stated, so doc-example tests are skipped; `meta.documentation`'s return type is not stated
      either.
    - R-168: the primary span of a broken doc link is not stated; the cases use the first byte of the name inside the
      brackets.
    - R-121: the site of a constant-false assert's build failure is not fixed to a column; the case uses the column of
      `assert`.
    - R-009: whether a test returning a type other than nothing or `Result(void, error.Error)` is a compile error is not
      stated; skipped.
    - R-009: `testing.main`'s `files` and `input` option types and whether `output` includes print_line's line ending
      are not stated; cases avoid comparing output text.
    - R-009: `nya test +affected`, `nya watch +test`, `nya test +reference` and `-input <file>` need state across runs
      (`out/`, a corpus file) that a single-command case cannot set up; skipped.
    - R-009: what `nya test -only` does with a symbol that names no test (exit code) is not stated; skipped.
    - R-166: the shape `Arbitrary`'s generator signature and `testing.Source`'s draw functions are not named; no
      custom-generator case.
    - R-166: the printed shrunk `#test` text and the corpus entry layout are not fixed; no case compares them.
    - R-166: a property's default number of cases is not stated; cases fix `cases` where a finding depends on it.
    - R-166, R-371: whether a predicate like `value % 2 == 2` is narrowed (it compares an expression of `value`, not
      `value`) is not explicit; the rejection case relies on no u8 meeting it, so it fails either way.
    - R-207: the `none` and `wasm64-web` restart behaviour needs targets and runners of later phases; skipped. `#traps`
      without `#test` beside it is not stated; skipped.
    - R-207, R-318: the leak check a `#traps` test skips needs an allocation API from another section; skipped.
    - R-334: an unsound trap (`stack`, `fault`, `out_of_memory`) restarting the child cannot be produced portably from
      nya alone (recursion may be optimized to a loop), and that `defer` does not run on abandon is observable only
      through unfixed output; skipped.
    - R-323: whether a surviving mutant makes `nya test +mutants` exit 1, and how the module is chosen, are not stated;
      R-323 is P9 and has no case.
    - R-167: the `build.nl` syntax stating a regression threshold and `std/bench`'s default threshold are not stated,
      and a regression needs a stored previous run; no regression case. The verdict with no previous run is not stated;
      the first-run case assumes exit 0 since nothing regressed.
    - R-167: whether a `#bench` function of the wrong signature is a compile error is not stated; skipped.
    - R-265: the default level, the default exporter and how a test reads captured records are not stated, so no case
      observes log output or the lazy hole evaluation; exporter APIs (text, JSON lines, OTLP) are not named.
    - R-265: the parameter type of `log.count`'s `n` and of gauge and histogram values are not stated; the cases pass
      u64 values and a literal.
  - Proofs, dropped:
    - R-154/R-121: the default handler's line names "the operator whose check failed"; for `T.(x)` the column is taken
      as the `.` that starts the conversion operator `.(` (R-044, LANGUAGE_SPEC "T.(x) is the conversion operator"), for
      an inherited `+` or `*` as that operator.
    - R-121/R-208: whether the default handler writes anything to standard error beyond the one `trap:` line (the report
      path of R-208, the viewer of crash.viewer_spawn) is not stated; the trap cases expect that line alone.
    - R-121/R-206: whether standard output is flushed when a trap ends the process is not stated, so no trap case prints
      before trapping.
    - R-154/R-310: the primary span of a predicate failure on a literal is taken as the literal (R-310: "a compile error
      at the literal"); the spec says only "naming the clause".
    - R-154/R-261: for an untyped `const` (`const BOILING := 100;`) the span is taken as the use where it converts (`let
      t: Celsius = BOILING;`), since R-154 checks it "wherever the literal converts", not at the declaration's literal.
    - R-130/R-132: which platform module `std/io`'s `print_line` reaches is not stated; the checks-off cases grant
      `std/terminal` (`context.output`) to main.nl.
    - R-154: primary spans of the other compile errors (meta.zero/meta.default at the call's start, the range at `..`,
      the `*mut` view at `distinct`, the bare `or` at `or`, the cross-module R-044 conversion at the expression's start)
      are not fixed by the spec.
    - R-154/R-033: whether an inherited constant such as `Score.maximum` (255 from `u8.maximum`) is a compile error
      under the clause is not stated; skipped.
    - R-154: `Sorted(T)` wrapping `Slice(*T)` needs a pure sortedness call the spec does not name in std; skipped.
    - R-154: an inherited function returning `?` of the predicated type (yielding `.none`) needs a named std function on
      a scalar returning `?T`; none is named, so only the Result form (`parse`) is covered.
    - R-154: a field default the clause rejects (`level: Level = 0;`) may fail at the literal or "at the use" of
      meta.default; which one, or both, is not fixed; skipped.
    - R-154/R-240: a run time predicate whose operand is a `let` initialized from a literal might be decided while
      compiling; cases pass run time values through parameters to avoid the question.
    - R-134/R-002: the default mode of `nya run` is not stated, so the checks-off cases name `-mode release` explicitly;
      how the runner passes the program directory (`.`) is assumed.
  - Engineering support:
    - R-324: `nya version +skill` prints `skills/nya/SKILL.md`, but the spec fixes none of the file's text, so no
      expected stdout can be written; no case.
    - R-138: the severity (error or warning) and the primary span of the house checks' findings (`Array(T, N)` outside
      `std/core`, `slice.contains`, `T.(literal)` or `T.{ ... }` where a type is expected, `for x in &xs`, `.{ x = x }`,
      a misplaced loop label, a `b8` switch parameter, callbacks not last, function length, one fact per `assert`) are
      not stated, so no error case is written for them.
    - R-138: "one fact per `assert`" contradicts the spec's own example in R-264, `assert first.failures == 0 and
      first.digest == again.digest;`; unclear whether that example would draw a finding.
    - R-138/R-246: whether importing a scope only for its `@check` counts as a use under R-124 is unstated, so a check
      declared in `lib/` and imported by `main` would hit the unused-import error; no multi-file check case.
    - R-138: `std/slice` attaches nothing to `Slice`, but the diagnostic for `values[..].sort()` (code, location) is
      unstated.
    - R-133: R-028 makes every field of every struct readable wherever the struct is, while R-133 says an `@opaque`
      struct exports its name and not its layout; the error in s30_opaque_field_read_rejected is the fragment's reading
      of R-133 over R-028.
    - R-133: whether an importer may hold an `@opaque` struct by value (`let mut bag := inventory.Bag.create();`)
      without knowing its layout is unstated; s30_opaque_used_through_functions and s30_opaque_fields_inside_scope hold
      it by value as the fragment's reading.
    - R-133: the location of the error for constructing an `@opaque` struct with `.{ ... }` in an importer is unstated;
      only the field-read case is written, at the field name.
    - R-139: no `std/thread` or `std/io` queue, cancellation or parallel-reduction API is named in the section, so those
      clauses have no case; the cases use the section's user-level `Mailbox`.
    - R-317: a broken pipe exiting 141 and a failed write exiting 74 need a closed pipe or a failing stdout, which the
      case format cannot set up.
    - R-317: the case format has no standard-input field, so `io.input()`, `Reader.line()` with `.too_long`, `line_copy`
      and `Reader.read` returning 0 at the end have no case; whether `testing.main` may be called outside a test build
      is unstated.
    - R-317: the argument type of `io.output().write(...)` is not stated, so the checked form has no case.
    - R-317: `terminal.color(stream)` depends on `NO_COLOR`, `FORCE_COLOR` and a terminal, which the case format cannot
      set; `process.run`'s signature and result are unstated; the signal queue's API is unnamed.
    - R-317: whether standard output is flushed when a trap ends the process is unstated, so trap cases print nothing to
      stdout before the trap.
    - R-372: a `Duration` overflow, `math.normalize` of a zero vector, `math.abs` of a signed minimum, and an integer
      lane overflow in `math.dot` trap inside `std`, and the `path:line:column` of the trap line for a check inside
      `std` is unstated.
    - R-372: `math.sin`, `math.cos` and `math.tan` need only be correctly rounded or within the bound each documents,
      and no bound is given, so their values (even at 0) are not fixed; no trig case.
    - R-372: `context.clock.now()` is wall time against `time.EPOCH` and may jump backwards (R-314), so only `elapsed()`
      is tested as monotonic.
    - R-372: the names and signatures of `Generator`'s draw functions, `Generator.child`'s use, and the golden
      ChaCha8Rand values are not given, so only stateless repetition of `random.draw` is tested.
    - R-372: the return types of `slice.search`, `slice.split_first` and `slice.split_last`, and the meaning of `value`
      attached to `?T` and `Result`, are unstated; `map_error`'s use with a new error union is not shown.
    - R-372: stability of `slice.sort` is only observable with elements equal under the order but distinguishable, which
      needs an order the section does not show how to give `slice.sort`.
    - R-372: a `bits.count_ones` over a signed type, or `math.min` over two different types, is presumably an error, but
      the spec states neither the error nor its location.
    - R-202: `compare_exchange`, `compare_exchange_weak` and `exchange` return values and parameter order are unstated,
      so only their effect on a later `load` is used.
    - R-202: the compile error for a `T` wider than the target's lock-free compare and exchange depends on the target,
      and the misaligned-field error needs a layout the section does not show; their locations are unstated. The error
      for a non-integer, non-pointer `T` (such as `f32`) and for a plain assignment to an `Atomic` field are not given
      locations either.
    - R-202: the spec never states that `atomic.Atomic(T)` is built with `.{}` or what value it starts at; the cases use
      `.{}` and store before every first load, the fragment's reading.
    - R-202: whether the writing calls (`store`, `add`, `exchange`) need a `let mut` binding under R-047 is unstated;
      the cases declare the bindings `let mut`, the fragment's reading.
    - R-202: the litmus suite runs under `nya test` of `std/atomic`, whose output format is not fixed.
    - R-206: the unjoined-thread leak report's text is not fixed (R-318); the order of two `#program.Startup` functions
      within one module is unstated; `nya watch`'s message about a changed startup function is not fixed.
    - R-206: whether `std`'s default trap line is still written when a custom `@crash_handler` is present is unstated;
      the crash-handler case assumes it is not.
  - Shaders:
    - R-090, R-095: a GPU run compared bitwise with the CPU run needs a device, its float controls and the per-device
      report, none of which the golden format captures; no case.
    - R-090: the ULP bounds "stated per operation elsewhere" are not stated in LANGUAGE_SPEC, so no transcendental or
      non-exact float case.
    - R-090: `@shader(.compute)` has no case: whether `@gpu.workgroup(n)` marks the entry with its workgroup size or a
      shared variable, and where it stands beside `@shader`, is not stated, and `@gpu.invocation` is not said to be
      compute's only builtin.
    - R-091: the column of "an error at the entry naming the call path" is not fixed; the cases use the entry's name
      (column 7) and give no message text, since the path's wording is not fixed.
    - R-091: "no registry callback" and "no allocation" have no case: neither says what form a registry callback takes,
      and an allocation in a shader (an `f"..."`, an arena call) also reads `context` or passes a pointer, so the number
      of diagnostics is not fixed.
    - R-091: "a shader never sees context" states no error, location or count; no case.
    - R-091: `requires gpu.int64` with a `wasm64-web` target needs a `build.nl` whose target form this section does not
      show; no case.
    - R-091, R-121: a trap in a shader on the GPU, its error buffer and the CPU re-raise need a device; no case.
    - R-091: whether the CPU run of a shader takes a host `Slice` (u64 count) for a storage parameter (u32 count) is not
      stated, so storage-slice entries are checked but not run.
    - R-092: which field of `meta.type_info`'s fields holds the offset is not named, so offsets are shown only through
      sizes.
    - R-092: whether the marks may be spelled through a renamed import of `std/gpu` (`@graphics.layout`) is not stated;
      no case.
    - R-092: how a struct marked with a layout lays out an unmarked nested struct field is not stated; no case.
    - R-093: the location of `gpu.pipeline`'s mismatch error is not fixed; the cases put it at the call's first byte.
      Whether a fragment input may omit the vertex output's `@gpu.position` field is not stated; no case.
    - R-093: the byte order of `gpu.spirv`'s `Slice(*u8)` is not stated, so the magic number is not checked.
    - R-094: `gpu.dxil` without DXC "fails with an error naming it", but whether that is a diagnostic (exit 1) or an
      environment failure (exit 3, R-337) and where it stands is not stated, and the golden host's DXC is not fixed; no
      case.
    - R-094: the types `gpu.hlsl` and `gpu.wgsl` return are not stated.
    - R-094: `gpu.wgsl` translates "to WGSL for WebGPU on `wasm64-web`", and whether it is callable on a native build is
      not stated, while a `wasm64-web` build needs a `build.nl` target form this section does not show; no `gpu.wgsl`
      case.
    - R-122: `limit` is a reserved word, yet the `while count < limit {}` example near line 3059 uses it as a name; the
      cases avoid `limit` as a name.
    - R-095: whether a shader's CPU run keeps subnormals or flushes them as the device may is not stated; no denormal
      case.
    - R-095: a shift by the bit width or more in a shader (WGSL takes the count modulo the width) is not stated; no
      case.
    - R-095: the `std/check` check flagging overflow-sensitive code in `@shader` bodies has no stated severity, location
      or trigger; no case.
    - R-095: whether a function reached from an entry and also called from host code compiles twice (wrapping and
      trapping) is not stated; the cases call only entries or host-only functions.
    - R-096: the field names of `gpu.shader_info`'s result are not stated, so only its compile time evaluation is
      checked.
    - R-097: hot reload of a shader needs `nya watch`, a device and a pipeline API this section does not name; no case.
  - Every kind of program:
    - R-173, R-174, R-176 have no case: std/template, std/db and std/ui name no function a program calls (no template
      constructor, no model or query API, no presenter or widget call), so no complete program can be written without
      inventing library API; they also have no Phases-table row (PROJECT_SPEC, Phases: libraries with no phase; R-173,
      R-174 past v1).
    - R-172 has no case: like R-173, R-174 and R-176 it has no Phases-table row (PROJECT_SPEC: the libraries of R-172 to
      R-174, R-176 and R-379 are std and have no phase), and the format defines no marker for a phase-less case. Its
      writable cases wait for one: an html"..." literal accepted where html.Safe is expected (check), and a String
      passed where html.Safe, sql.Query, shell.Command or url.Url is expected (each a type error at the argument).
    - R-172: whether std/core's String attaches html.Render is not stated, so no case puts a String into an html"..."
      hole; html.each's render function signature is not stated.
    - R-172: whether a plain "..." string literal (not html"...") is accepted where html.Safe is expected is not stated;
      skipped.
    - R-172/R-174: whether sql"..." with no models in the program checks (or is rejected by the SQL checker) is not
      stated; no positive sql literal case.
    - R-175: the span of meta.Declaration.span (target.span) is not fixed; tag check cases assume it starts at the
      `const` keyword of the tagged declaration (column 1 of the line after the tag). The same assumption is used for
      the R-064 `_` errors (equal keys reported at the second declaration, missing tag at the declaration).
    - R-175: the location of the error for a signature depending on meta.tagged's count is not stated; the case assumes
      the start of the `COMMANDS` operand inside the array type.
    - R-175: the order in which meta.tagged lists entries is not stated; no case depends on it except
      s32_struct_make_from_tagged_fields, which assumes meta.fields keeps declaration order.
    - R-175: meta.tags(declaration) and meta.declaration(name) have no case: the argument form of meta.declaration (a
      String or a name) and its result for a non-overloaded name (one value or a list) are not stated.
    - R-175: tags on constructed declarations reached through meta.tagged_in on a meta.scope_make scope have no case:
      how a scope_make entry carries a tag is not stated.
    - R-170: meta.union_make and meta.enum_make with an explicit list have no direct case: the form of "a list of names"
      and whether union_make over fields gives each variant its field's type as payload are not stated; enum_make is
      covered through meta.Field.
    - R-170: meta.soa has no case; its column API is an open question (R-185).
    - R-171: whether `meta.Field(T)` of a struct with no fields (an empty enum) is valid is not stated; skipped.
    - R-177: serde.nc_write(out, value) has no case: the type of `out` and how the written text is observed are not
      stated.
    - R-177: the error type and variant names returned by serde.nc_parse are not stated, so rejection cases match
      `.error(_)` only; a compile time `!` failure's diagnostic location is not stated, so rejection is observed at run
      time from a constant Result.
    - R-177: an .nc file holding a scope line or a non-literal value has no case: the diagnostic and its location are
      not stated.
    - R-178: the text of -help, of a usage error (closest flag and usage line) and of a propagated error chain is not
      fixed, so the usage error, -help and propagated-error cases run the program through testing.main (R-009) and print
      only its exit code and whether each stream is empty.
    - R-178: testing.main is described as what a test calls; the cases assume it may be called from a program's main,
      with a .{ arguments } literal leaving files and input at their defaults.
    - R-178: -completions has no case: whether it takes the shell as a value (-completions bash) and what it prints are
      not stated.
    - R-178: the environment-variable fallback (#cli.Flag.{ environment }) has no case: the case format cannot set an
      environment variable for a command, and the tag's field type is not stated.
    - R-178: duplicate names failing the build has no case: a struct or union cannot hold two fields of one name, and no
      other source of duplicates is stated; the reserved-name case assumes the error is at the field name.
    - R-178: whether a value that does not parse as the field's type (-count abc, or a u32 overflow) is a usage error
      exiting 64 is not stated; skipped.
    - R-178: whether a #cli.Positional slice with no default and no words given is "absent" (a usage error) is not
      stated; cases give it a default.
    - R-178: how a subcommand is selected on the line (assumed: the variant's name as the first word) is not stated in
      R-178.
    - R-178: the type of cli.parse_from's arguments parameter is not stated; cases pass a constant `.{ "...", ... }`
      literal.
    - R-178: cli.given needs the field enum of R-171 (P10), so its cases are phased P10 while R-178 sits at P7.
    - R-175: a check about each use of the target through meta.uses(target), R-245, has no case: the element type
      meta.uses returns (its span field, a caller name) is not stated.
    - R-175: tags written in .ni files and in scopes the build's loop adds, R-260, have no case: the .ni syntax for a
      tag and how a build.nl loop adds a scope are not stated in a form a case can reproduce, and a run case cannot hold
      a build.nl.
    - R-175: meta.tagged(testing.Test) over the whole program also collects every doc example of std, whose count is not
      stated, so the tests-as-tags case uses meta.tagged_in(meta.module(), testing.Test).
    - R-175: that adding a #context.Field tag reruns only the functions that read context is an incremental-build
      property; no golden case observes query reruns.
    - R-177: JSON on the web wire has no case: no serde function for JSON (its name, arguments or result) is stated.
- How a core `loop` takes a label. R-267 puts labelled `break` and `continue` in the core and R-230's templates
  `(while:_ _ limit _ {_})` expand to "a labelled `loop`", but no requirement writes the label on `loop` itself, and
  `continue name;` needs one, since R-284 makes it an error on a block. Options: (a) `loop:outer limit iterations N {
  ... }`, the label before the `limit` clause as R-230's template orders it and as `block:name` writes it, added to
  R-284; (b) the label after the clause, `loop limit iterations N :outer { ... }`; (c) only `std/core`'s templates
  label a loop, through a form of their own. Recommended: (a), the one order the templates already show. P1a's gate
  leaves nested loops through `block:rows` meanwhile, and the gate test of `continue outer;` lands with the answer.
- What enforces the names' case of R-210: types in `PascalCase`, other constants `snake_case` or `SCREAMING_CASE`.
  No requirement says whether a wrong case is an error, a warning or a lint. Options: (a) a compile error at the
  declaration from P1a, the checker knowing whether each constant is a type, `@c_import` names kept as C spells them;
  (b) a warning from P2 with R-140's diagnostics; (c) a library check, R-246, from P5, with its `nya fix` rewrite.
  Recommended: (a), since R-210 makes the case what a reader tells a type from a value by, which a lint left off
  would not keep; its gate test lands with the answer.

- Whether `limit` is reserved. R-122 lists `limit` among the reserved words, but R-270 says only a leading word is
  reserved, so in `while count < limit {}` `limit` is a variable. Options: (a) `limit` is reserved only as a leading
  word, `const limit: u32 = 1;` valid, R-122's list changed to say so; (b) reserved everywhere, R-270's example
  changed. Recommended: (a), the rule R-270 states with its example. P1a's gate test
  `r122_reserved_words_are_no_names_and_limit_words_are` leaves `limit` out meanwhile, asserting neither.
- When `f32` and `f64` enter `std/core`. R-262 closes whole at P1a, and its gate test
  `r262_decimal_floats_round_into_float_types_and_the_rest_are_exact_or_name_the_nearest` checks float literals into
  `f32` and `f64` through `nya check`, but no phase says when the float types are declared and R-042's float semantics
  are P3. Options: (a) P1a's checker gets `f32` and `f64` for literal checking only, float code generation at P3; (b)
  R-262 split, its float clauses at P3 and that test retagged P3. Recommended: (a), checking a literal needs no float
  code generation.
- What R-262's "100,000 in magnitude" bounds: the written decimal exponent or the binary exponent of the exact
  rational. Options: (a) the written exponent, as a reader sees it; (b) the binary exponent, as the checker stores it.
  Recommended: (a). No gate test depends on it: P1a's uses 1e30000 within and 1e100001 past either reading.
- No P1a diagnostic carries a note, so R-140's notes are tested by the renderer's unit tests only, never through `nya
  check`. Options: (a) leave the clause to the unit tests until P2's diagnostics bring the first note; (b) name a P1a
  diagnostic with a note now, the cycle error of R-198 noting each step. Recommended: (b), the cycle's steps being
  what a reader needs and the first diagnostic able to carry them.
- Where R-050's missing-return error points. P1a's gate asserts one diagnostic within the function's lines, since no
  requirement fixes the span. Options: (a) the function's closing `}`; (b) the return type, the closing `}` a
  secondary span; (c) unpinned. Recommended: (b), the type being the promise the body breaks.
- Whether one C symbol may be imported twice under two nya types. P1a's gate programs import C's `write` once each,
  so no test depends on it. Options: (a) a compile error naming both imports unless their types are equal; (b) allowed,
  each import its own declaration. Recommended: (a), since C itself gives a symbol one type.
- Which part of R-267 P1a closes; its row says only "(part)". P1a's gate builds and runs a core program natively,
  labelled `break` out of blocks included. Options: (a) name it "the core forms but a labelled `loop`", the loop label
  following the question above; (b) close R-267 whole once that question is answered. Recommended: (a) now, then (b).
- P1a's CPU hours. Development has each later gate's CPU hours written with its gate tests, and no number is stated,
  so `benches/budgets.toml` has `[gate.P1a.tests]` but no `[gate.P1a]` `cpu_hours`. Options: (a) 2, as P0; (b) 4, for
  the 10k-seed model, twin and build differential, the 10k format seeds and the parallel builds; (c) the first green
  gate run's measurement. Recommended: (b), checked against (c) at the gate.
- P2's Plan row places R-144 whole, but the one warning the specs give before P5, R-067's for a recursive function
  without `limit`, needs R-054's cycles of the exact call graph, R-053, which land at P5, and R-054 at P9; every other
  warning, `@deprecated` (R-233), `std/check`'s (R-246) and the package warnings (R-291), lands at P5 or later. The
  gate test `r144_warning_passes_check_fails_strict_and_is_silenced_only_by_its_form` uses a directly recursive
  function. Options: (a) P2 warns on a function calling itself directly, the rest of the cycle check at P5; (b) move
  R-144 to P5; (c) keep R-144 at P2 with `+strict` over errors only. Recommended: (a), the self-call needing no call
  graph.
- R-141 at P2 includes three fixes P2 cannot reach: "a missing shape attachment as its signature", shapes being R-223
  at P6; a missing `case`, which needs R-046's coverage of a closed enum at P6; and "the copying call for a container
  that does not convert", the containers, `T[]` and `std/list` of R-277, landing at P5. P2's gate has no test of the
  three. Options: (a) R-141 (but the shape attachment, the missing case and the container copy) at P2, the first two
  at P6 and the copy at P5; (b) keep R-141 whole at P2 and wait. Recommended: (a).
- R-272's "an arm, a binding or a temporary a template generates never warns" has nothing to hold it at P2: the one
  warning before P5 is R-067's recursion warning, which nothing `for`, `if` or `if let` generates can raise, so a gate
  test of it passes as soon as those forms check, vacuously. Options: (a) R-272 (diagnostics but the never-warn
  clause) at P2, the clause at P6 with R-046's exhaustiveness and the first warnings a generated arm could raise; (b)
  keep it at P2 untested. Recommended: (a).
- R-140's `source` other than `compiler`, with a vendored package's `[path]` prefix and 1 KiB cap: the renderer holds
  both already, but nothing before P5 emits a diagnostic from `std`, a project's compile time code or a package, R-175,
  R-246, so P2's gate cannot test that clause through `nya check`. Options: (a) R-140 (rest but `nya explain`'s texts
  and `source` other than `compiler`) at P2, the clause at P5; (b) keep it at P2 tested on the renderer alone, which
  passes today. Recommended: (a).
- The frozen P0 gate `tests/diagnostics.rs::r145_runner_reads_every_golden` renders each golden through
  `golden_render` on a bare simulated platform, no `std/` and no `NYA_STD`, so once a golden needs the prelude, every
  code past N0002, it renders a missing-prelude error and fails. P2's gate leaves it as frozen and checks every golden
  through its own runner, `r145_every_golden_renders_its_expected_with_std`, on a platform holding `std/` with the
  `.read_fails` of N0002 honoured. Options: (a) the designer approves `golden_render` placing `std/` and honouring
  `.read_fails`, the gate's body and hash unchanged; (b) retire the P0 runner by a dated decision once P2's passes; (c)
  keep both, the P0 one failing from the first prelude code. Recommended: (a).
- R-381 counts `function_code` where nothing lowers. R-381, its Live invariants line and P2's exit criterion ("10k
  LSP session seeds ... every body edit executes `body_check` and `function_code` once each") count a body edit's
  `function_code` in the language server's sessions, but COMPILER_SPEC, Pipeline and data structures, has the
  check-only path `nya lsp` reads lower nothing, so a conforming server never runs it. Options: (a) count
  `function_code` once per body edit in a session that lowers, a `nya watch` or build session of the simulated session
  suite, and 0 in `nya lsp`; (b) the LSP invariant asserts `function_code` 0 and R-381's "once" moves to P4's `nya
  watch` criterion; (c) the language server lowers each edited body to hash its IR, the Live invariants' IR hashes,
  which the measured "an LSP open lowering every body, 35% more work" argues against. Recommended: (a), keeping both
  texts' intent. P2's gate counts `body_check` and `declaration_signature` meanwhile, and `function_code` only as 0
  after an inserted line, true under every option.
- The memory budget table's surface. R-003 reports the type pool's and every interned kind's count and bytes in the
  memory budget table, COMPILER_SPEC, Speed and memory budgets, but no spec names where that table is printed: a
  `-compiler_dump` stage, trace counters, or `cargo xtask bench`. Options: (a) trace counters `intern.<kind>.count` and
  `intern.<kind>.bytes` at a session's end, the counters R-378 already exports; (b) a `-compiler_dump memory` view; (c)
  a `memory` section of `cargo xtask bench`'s report beside the instruction counts. Recommended: (a), read by the
  memory rows of `benches/budgets.toml` and testable in a session. P2's gate has no test of the clause until then.
- R-014's instruction-count half at P2. Its gate needs `[stage]` rows for the frontend and the body check over the 1M
  corpus with a measured `instructions`, and no row may hold an unmeasured number. Options: (a) the rows land with the
  first frontend that checks the corpus, their `instructions` measured by `cargo xtask bench --save`, and the gate
  test names them; (b) the rows land now with the gate, failing as open until measured. Recommended: (a).
- Where P2's gate declares the language server's entry point. File system structure places the LSP in
  `crates/lsp/src/language_server.rs`, R-005, and Week 1 has `lsp` join at P2 "with its first stage", so no crate holds
  code without a `[stage]` row; a stage row names a measured `instructions`, a bench and a fuzz target that P2's gate
  commit cannot have, and `r378_checklist_passes_over_every_crate` fails a crate holding code without one. The gate
  declares `cli::language_server` in `crates/cli/src/lib.rs`, under the driver's row, meanwhile. Options: (a) the gate
  keeps `cli::language_server`, `nya lsp`'s entry, and it calls into `crates/lsp` once the crate lands with its stage
  row, the gate tests unchanged; (b) `crates/lsp` lands with the gate commit and an open `[stage.language_server]` row
  the checklist excepts until measured, a checklist change; (c) the layout row moves the entry point to
  `crates/cli/src/lib.rs`. Recommended: (a), the frozen tests calling the command's entry as they call `cli::run`.
- Two-session query counts and opens that repeat a file's text. P2's gate counts an edit's queries as the trace of a
  session ending after it less that of one ending before it; the client opens every file of the program, std's
  included, and waits for each publish, so nothing is left at priority one, COMPILER_SPEC, LSP and the tool surface.
  The counts are exact only if no query is cancelled mid-execution, and an open bumping the revision while an earlier
  file's priority-one work runs would cancel it, its span beginning twice. No spec says whether `didOpen` with the
  text the loader read sets an input. Options: (a) an open or change whose text equals the input's sets nothing and
  bumps no revision, salsa's equal-value set skipped; (b) the trace marks a cancelled query's span, and the counters
  skip it; (c) the client opens only `main.nl` and the counts exclude std's and other files' queries by a span
  argument naming the file. Recommended: (a), which also saves an editor's reopen a revision.
- The `shuttle` gate of R-003. P2's harness column names "salsa's `shuttle` feature under `--cfg shuttle` for readers
  on clones", but no spec names how `./ci` builds and runs a `--cfg shuttle` target, which tests run under it, or what
  readers on clones run at P2, the executor's threads staying off shuttle until P4. Options: (a) `./ci full` runs
  `RUSTFLAGS="--cfg shuttle" cargo test --test simulation shuttle_` into `target/shuttle/`, salsa's `shuttle` feature
  and `shuttle` 0.9.12 behind `[target.'cfg(shuttle)'.dependencies]`, its one test
  `r003_readers_on_clones_under_shuttle` running hovers on database clones against a change for 300 schedules of
  `check_random_with_seed` and comparing them with a fresh database; (b) a gate test spawning that `cargo test`
  itself, as the checklist spawns `cargo xtask`. Recommended: (a), with the cancelling-writer case left to output
  hashes until salsa's poison fix lands, as COMPILER_SPEC, Deterministic simulation with seeds and faults, says. P2's
  gate has no test of it until then.

- `cargo-mutants`' reach at P2. P2's harness column runs it "over the checker and resolver", PROJECT_SPEC
  Development "over the checker, resolver, expansion and lowering from P2". P2's gate test
  `checklist::r346_ci_full_fails_a_surviving_mutant_share_over_its_budget` asks `[mutants.frontend]`'s `files` to hold
  `check.rs` and `resolve.rs` and allows more. Options: (a) Development's list from P2, `expand.rs` and
  `crates/backend/src/lower.rs` joining, the backend's share a `[mutants.backend]` row; (b) the checker and resolver at
  P2, expansion and lowering joining at P3 with the interpreter's differential, Development's text dated so; (c) P2's
  row widened to Development's list. Recommendation: (a), since Development states the rule and lowering exists from
  week 4.
- `benches/compile_body`. LANGUAGE_SPEC's budget table measures the body check by `benches/compile_body`, and
  PROJECT_SPEC's layout gives a stage its own bench file in time, but the frozen P0 gate
  `checklist::r378_checklist_passes_over_every_crate` accepts only a `compile_frontend::<input>` bench in a `[stage]`
  row. P2's gate tests read the `check` row's input by name after any `<file>::`, so either holds them. Options: (a) a
  dated decision rehashing the P0 gate to accept `compile_<file>::<input>`, the `check` row naming
  `compile_body::check`; (b) `compile_body` stays the name of the measurement and the row keeps
  `compile_frontend::check`; (c) a second, non-stage budget section for `compile_body` beside `[stage]`.
  Recommendation: (a), the layout's own rule.
- Floats at P2. P2's row holds R-116 (but the shifts) and R-261 whole, and their gate tests check float operators,
  IEEE 754 division and negation at run time and an untyped float literal defaulting to `f64`, but R-043, "`f32` and
  `f64` exist with the rules of R-030 and R-031", is P3's; P2's gate commit moved R-031's, R-261's float folds and
  R-282's float clauses to P3 by a dated decision, following R-043's text. Options: (a) `f32` and `f64` as types with
  their operators land at P2 with R-116, R-043 at P3 keeping the conversions and the rest; (b) every float clause moves
  to P3, the R-116 float tests and `r261_untyped_literal_defaults_to_s32_and_f64_where_nothing_decides` retagged P3.
  Recommendation: (b), one phase for floats, as R-043 reads.
- R-222's "`nya check` lists every attachment of a type" names no flag or output. Options: (a) `nya check -attachments
  <type>` printing one `attachment` event per attachment, R-336, with its stable symbol, declaring scope, visibility
  and span; (b) the clause reads as `nya query symbols '<Type>.*'`, R-340, at P2, and R-222 is reworded to say so.
  Recommendation: (b), no new public flag. P2's gate has no test of the clause until then.
- Completion on a `distinct` of a struct, R-033, R-146: R-033 gives the distinct the base's layout and inherits its
  attached functions and operators, but says nothing of field access. Options: (a) the base's fields are the
  distinct's, read and completed as on the base; (b) a distinct has no fields of its own, reaching them only through a
  conversion to the base. Recommendation: (a), the layout being the base's. P2's gate asserts only the inherited and
  own attachments meanwhile.
- R-336 names no summary field for `nya query`'s `attached` or `cold` database, R-351, nor for a `stale` answer,
  R-340. Options: (a) the summary's `database` is `"attached"` or `"cold"`, and an answer from a last good tree carries
  `stale: true`; (b) both said in the summary's message text only. Recommendation: (a), machine-readable. P2's gate
  accepts either meanwhile.
- The renderer's bench row. `benches/inputs.rs` gains the `render` input and `benches/compile_frontend_ir.rs` its
  `#[bench::render]`, but `crates/frontend/src/diagnostic.rs` sits in `[stage.lex]` and no row measures it, AGENTS.md
  reserving `infrastructure = true` for the harness, the driver and the generator. Options: (a) a `[stage.render]`
  infrastructure row, `instructions = 0` until `render_terminal` lands; (b) a full stage row with fuzz, probes and
  dump; (c) a second bench under `[stage.lex]`. Recommendation: (a). The input stays unmeasured until a row names it.
- P2's gate CPU hours. Development has each later gate's CPU hours "written with its gate tests and reviewed with
  them", and no spec states P2's; `[gate.P2]` has no `cpu_hours` yet. Options: (a) the designer states a figure now;
  (b) the first passing `./ci full` at P2's gate measures it and records it there by a dated decision. Recommendation:
  (b), since P2's 100k overload, 10k mutation, 10k session and 1M-line runs have no measurement yet.
- Overlapping P2 gate tests from parallel groups, each listed: R-003's salsa-macro fence
  (`r003_structure_finds_salsa_macros_only_in_database_rs`, `r003_salsa_macros_only_in_the_database_module`), R-014's
  1M lines (`simulation/main.rs::r014_frontend_over_1m_lines_...`, `frontend/check.rs::r014_frontend_over_a_million_...`),
  R-346's 100k agreement (`r346_overload_brute_force_and_two_pass_agree_for_100k_seeds`,
  `r346_brute_force_and_two_pass_resolvers_agree_for_100k_seeds`), R-381's sessions (`simulation/main.rs` and
  `simulation/session.rs`) and R-309's suite (`frontend/diagnostic.rs` and `diagnostics.rs`). Options: (a) keep both of
  each pair; (b) a dated decision retires the narrower of each pair, rehashing the gate. Recommendation: (b) once P2's
  implementation shows which body is the stronger, the full run otherwise paying each seed budget twice. The shuttle
  Question above is answered in part by `r003_salsa_readers_on_clones_under_shuttle`, which takes its option (b).
- Seed budgets read in every mode. New P2 tests set `seeds_full` to their whole budget, `r401_native_widen_...` 1M,
  and `seeds_pick` reads `seeds_full` in both modes, so `./ci fast` would pay it once the native mirrors exist.
  Options: (a) the designer's "nightly budgets at each gate's full run" applied by fast running a fixed slice; (b) fast
  skips these targets, as it skips the full tier. Recommendation: (a), in the change removing `seeds_nightly`.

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
2026-12-22: integrated `wip/lines`, `wip/ci-checks`, `wip/cargo-fuzz`, `wip/reduce`, `wip/std` and `wip/backend` onto
master as one commit each. Adjusted while landing: the frozen-hash `hash` slices the text `syn` parsed past a byte
order mark or shebang (`cargo xtask hash --check` unchanged); fuzz-smoke runs through `cargo-fuzz-nightly` with the
nightly's `rustc` named by the devenv's new `NYA_FUZZ_RUSTC`; the `codegen` row's first budget is its devenv count,
183924500, recorded in the backend Decisions entry; its log names `link.failed`, the event the bench emits. `./ci
full` passed with reference, nya-sim, mutants and nvim skipped. Open: the TODO Questions (shifts, `print_line`'s write
results, the `String` decoy in the r401 gate, the removed modes in frozen gates), `lower.rs` and `check.rs`.
2026-12-22: added the golden language document, `tests/golden/language.md`, 2736 cases over the 32 sections of
LANGUAGE_SPEC, and its runner `tests/golden.rs`, the full tier; P0's two cases run, `nya version` passes and the `@lang`
mark outside std waits for `check.rs`, so the listed test is `ci: open`. The fragments' gaps are under Questions.
2026-12-22: assembled P2's gate commit from the seven reviewed groups: 165 gate tests over 45 requirements, listed in
`tests/requirements.toml` and hashed under `[gate.P2.tests]` (P3, P5 and P6 for the clauses moved by the dated
decision), the `overload` target's one API, `cli::language_server` as `nya lsp`'s one entry, `[mutants.frontend]` and
`[diagnostics]` in `benches/budgets.toml`. Every new test is `ci: open`; the shifts Question closed by the designer's
answer. New Questions: floats at P2, R-222's listing, a distinct's fields, the query summary's fields, the render row,
P2's CPU hours, overlapping tests and seed budgets.
