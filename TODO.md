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

Week 2, landed ahead of week 1's last items: `crates/harness/src/intern.rs`, the sharded name interner, `NameId(u32)`
dense first come, names in never-moving chunks read without a lock, each slot owning its name's bytes so a dropped
interner frees them, its memory for R-003's table in `NameInterner::statistics`, thread caches included; tested at 1, 2
and 8 threads, against a first-seen model, and over 100 `SimulatedExecutor` schedules with and without faults. Its row
`[stage.intern]` gates `compile_frontend::intern` at 17 119 981 instructions, its input built outside the count.
Measured 2026-12-22 on the reference machine under `fence`, load average 27, 2^23 names over 4096, best of 7: 66.7 M
names/s on one thread against 36.4 M for a `Mutex<HashMap>`, 333.8 M against 14.6 M on 8 threads; PROJECT_SPEC,
Decisions.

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
- 2026-12-22, the name interner's edges: slots owning their names' bytes, freed with the interner, 64 shards on hash
  bits 32 to 37, dense first-come ids, counters recorded as a thread leaves its session, thread caches in its
  statistics, its own infrastructure row `[stage.intern]` with its input built outside the count; PROJECT_SPEC,
  Decisions, and COMPILER_SPEC, Interned ids and arenas.
- 2026-12-22, the lexer's edges, the scope line from tokens and the `lex` fuzz wrapper waiting for week 3: PROJECT_SPEC,
  Decisions.
- 2026-12-22, the line counter: what a code line is per language, `cfg(test)` items, a crate root no row names going
  to its crate's first row, the rows' names and globs, the diff against `HEAD`; PROJECT_SPEC, Decisions.
- 2026-12-22, the two modes' mechanics: the full tier in `[package.metadata.ci] full` and its check in `cargo xtask
  trace`, `NYA_CI` `fast` or `full` and `NYA_COMMIT` dropped, wall-time clauses only on the reference machine through
  `NYA_REFERENCE=1`, where nightly's work went, red on the parent over the change's `tests/` laid on the parent, vacuous
  tests reported (failing since the designer's answer when the change touches sources) and twice the timebox failing the run until `timebox_decision:` dates the decision, the traceability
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
- 2026-12-22, the golden document gaps the specs decide: the vector shifts with the shifts at P5, where the errors the
  requirements place stand, one cause one diagnostic, files and imports, statements and blocks, constants, types and
  reflection, formatting, a variable's clause on its initializer, `std`'s implied functions, grants and the standard
  streams, tests and the command; PROJECT_SPEC, Decisions and Phases.
- 2026-12-22, the P3 harness column's gate tests: `fuzz::executors::calls_run` and its outcomes, the edge-value corpus
  written in the test, memory programs reading only written bytes, `convert.checked` through presence and value, the
  compile time bench's per-item budgets under `[compile_time_execution.<item>]`, the aggregate C ABI differential left
  to the layout branch, the generated programs behind `fuzz::executors::program_generated` with the operations they
  cover, R-289's and R-290's gate tests left to the compile time branch, the oracle reporting the executable and
  command line that built each C twin, the memory corpus over locals until the arena question is answered, '`<<` with
  set high bits' moved to P5 with the shifts; PROJECT_SPEC, Decisions.
- 2026-12-22, the rest of P3's gate: a string `switch` as one IR `switch`, R-111; `f16` across C refused on `wasm64`,
  the pinned clang's measurement, R-303; `-compiler_dump constant`'s event; the niche trap at `.{`, R-330;
  `std/math`'s trigonometric bounds by `~=`'s defaults; R-263's refused function values; the `target_features` read
  of P8's `wasm64-web` test; one `LoweringBug` for every planted-bug path, R-347; PROJECT_SPEC, Decisions.
- 2026-12-22, P3's requirements split by the phase landing what their clauses need: R-032 (checked math P6, the run
  time lane P7), R-042 (`wasm64-web` P8), R-045 (the run time lane P7), R-080 (other targets' sizes P8), R-102, R-117,
  R-232, R-263 and R-290 (generic and `type`-handle parts P5), R-330 (tuples P6, anonymous unions P10), and R-191's
  oracle runner and arena and pool probe named in P3's row; PROJECT_SPEC, Decisions and Phases.

- 2026-12-22, the long run at a gate: `gate: <phase>` in this header naming the current phase makes `./ci full` the
  gate's run, `NYA_GATE=1`, a hundred times the seed budgets, ten times the input budgets, fuzz-smoke an hour each;
  PROJECT_SPEC, Decisions.
- 2026-12-22, `nya-sim` in `./ci full`: run through the simulation tier's tests that spawn it, no flag; PROJECT_SPEC,
  Decisions.

- 2026-12-22, P4's gate: ORC under `nya run` and per-file modules, R-002, R-069; cold, warm and stage budgets read from
  `benches/budgets.toml`, R-014; the watch session's revisions and events, R-018, R-352, with R-018's and R-352's
  later parts moved to P5, P7, P8 and P10; the call table, safe points and the owner-only agent socket with the
  `socket_refused` log, R-019, R-353; the last rewrite of a watch session and the `[speed]` rows, R-016; the harness
  column's names, `[bench]` rows and `std/hot.nl`'s functions; the Neovim plugin's names, R-402. One schema of the
  `watch` event across the four groups that wrote one: `kind`, `revision`, `symbols`, `time_ms` in milliseconds with
  microsecond precision, `rebuild_ms` on `pending`, `caller`, and `threads` on `held` by index in start order, a held
  event written once the patch waited 1000 ms; R-336, COMPILER_SPEC, Hot reload (compiler side), PROJECT_SPEC,
  Decisions.

- 2026-12-22, the `std/meta` names P5's reflection gate reads: `meta.marks`, `meta.parameters`, `meta.result`, a
  field's `padding`, `meta.body`'s `statements` and `expressions` with `type`, `span`, `callee` and `converted_to`, a
  clause entry's `names`, `operator`, `left` and `right`, `meta.type_info`'s fields, a `meta.scope_make` entry keeping
  its declaration's tags, a `meta.Expression` argument passing its tree on, R-251, `meta.Operator`'s variants, and the
  stale tagged-set error at its `build.add_scope`, R-260; PROJECT_SPEC, Decisions.

## Questions


- User templates at P1b. Three clauses of P1b's R-268 and R-271 show only through a template that splices an operand
  twice or names a free name, and no prelude template of R-275 is known to: an eager operand spliced twice still runs
  once, R-268; a template's free name resolves where it is defined, so a caller's local of that name never reaches it,
  R-271; a lazy operand spliced twice outside a loop runs twice, R-271. A user's operator whose body is one `quote` is a
  template, R-268, but user operators are R-192 and R-270 at P2 and `quote` R-267 (`quote`, macros) at P5, and P1b's
  text writes the templates in the core `quote` form in `std/core` alone. Options: (a) bring user templates, an
  operator a user scope declares whose body is one `quote`, forward to P1b through the same instantiator, user macros
  that run code staying at P5; (b) move the three clauses to P5 as part of P5's `R-268 (rest but ...)` and `R-271 (rest)`, the first
  phase where a user `quote` exists; (c) keep them at P1b over a `std/core` template written to splice twice, a
  prelude form added only for a test. Recommendation: (a): the instantiator and the `quote` form already land at P1b
  for `std/core`, and hygiene is the one P1b property a user's template exercises that the prelude's cannot. P1b's gate
  holds no test of the three clauses meanwhile; the others are rebuilt over `if`, `if let`, `while`, `while let`,
  `let ... else` and `for`.
- P3's exit criteria name three spikes, `first_light` on `wasm64-web` under headless Chromium and Firefox, a compute
  shader through `spirv-val`, naga, SPIRV-Cross and lavapipe, R-090, and SDL3's `.ni` offsets against clang's, but
  the devenv pins none of the browsers, `spirv-val`, the SPIRV-Cross command, lavapipe or SDL3's headers, and the
  shader, `wasm64-web` and `nya bind` requirements are P8's and P10's, so no P3 gate test holds them yet. Options: (a)
  a gate test per spike, with those tools and SDL3's headers pinned in `devenv.nix` and COMPILER_SPEC, Dependencies;
  (b) the spikes as dated measurements in Decisions beside the phase, not gate tests, since they exist to change the
  plan while it is cheap. Recommended: (a), the exit criteria stating each as pass or fail.
- P3's exit criterion has a module test find `Option._?`, `Result._!` and `Range.next` inlined at `-O2` and emitted
  `linkonce_odr`, R-069, but `?` and `!` are R-036 over R-035's `Result` and `Option` unions, both P6, so a P3 program
  cannot write them. Options: (a) move the `Option._?` and `Result._!` half of the criterion to P6's exit criteria,
  where the operators land, P3's gate keeping `Range.next`; (b) pull R-035 and R-036 into P3, ahead of unions; (c)
  keep the criterion, P3's gate unable to pass until P6. Recommendation: (a), a dated decision moving the two names;
  P3's gate test `r069_release_inlines_range_next_and_emits_it_linkonce_odr` covers `Range.next` meanwhile.

- Two of the designer's 2026-12-22 answers meet at `io.print_line`: the `print_line_write_results` temporary is
  removed at P7 with "E1's quiet 141 on a broken pipe and 74 on another write failure", but the R-178 answer ticks the
  quiet 141 at P8 with R-317 and exits by an error's `exit_code` at P10 with R-242, and E1 cites both. Options: (a)
  P7's `print_line` exits 141 and 74 itself through `context.processes`, R-224, and the short-write loop lands then,
  the row staying at P7, R-317's signal disposition joining at P8; (b) split the row, the loop and 74 at P7, the quiet
  141 at P8; (c) move the row's removal to P10. Recommendation: (a), since `print_line` returns nothing and so never
  needs R-242's `exit_code`, and R-224's process exit is P7's. The row stays at P7 meanwhile, as answered.
- Golden document gaps, 2026-12-22: of the 695 gaps the fragments of `tests/golden/language.md` found, the specs settle
  335, written into the specs and the document; these 360 wait on the designer, by theme, the largest first, each one
  question with its options and recommendation, then the gaps it covers, each with the reading its case takes. Meanwhile
  the cases stand as written, and a reading the designer rejects changes its case in the same decision.
  - Names, signatures and modules of `std` the specs do not spell, 112 gaps. The specs use or imply a `std` function,
    member, type, option or module without spelling its name, signature or home, so a case that calls it must guess.
    Options: (a) write each gap's recommended spelling, below, into the requirement it extends, in one dated decision,
    the cases standing as written; (b) the designer spells each one; (c) the names stay open and the cases that call
    them leave the document. Recommendation: (a). Each recommendation reuses a name or form the specs already use, and
    the designer reviews them as one list.
    - Purpose and principles: R-252 layout argument: (a) a trailing defaulted parameter,
      `meta.struct_make(fields, layout: ?meta.Layout = .none)`, with `meta.Layout.{ offsets, size, alignment }`; It is
      one value that a library such as `std/gpu` computes and hands over whole, and it leaves the field list of R-170
      unchanged.
    - Values and types: R-032: math.sum_wrap signature: (a)
      `math.sum_wrap(values: Slice(*$T)) -> T requires T: Integer`. It sums in `T`, wrapping as `+%` does, so it is the
      batch form of `+%` and LLVM can vectorize it. It keeps `+%`'s rule that the result type is the operand type, and
      the bench twin of `benches/runtime_release` then sums in one type on both sides.
    - Values and types: R-239: making a bits.BitSlice: (a) `Array(b1, N)` attaches the range overload of `(_[_])`
      returning `bits.BitSlice`. Then `flags[..]` and `flags[2..6]` are bit views, the same way slicing is indexing with
      a range, R-236, R-278. It needs no new public name, and it reads as every other slice does. The case below assumes
      (a). The struct-of-arrays column then follows at P10 with R-170.
    - Values and types: R-045: alignment query: (a) The member `meta.type_info(T).alignment`, in R-225's own word,
      beside `.size`, which cases already read. It adds no new function and settles the R-225 spelling at the same time.
      The case below assumes (a).
    - Values and types: R-214: meta.clone_deep: (a)
      `meta.clone_deep(value: *$T, memory: *mut arena.Arena) -> Result(T, arena.OutOfMemory)`. A full arena reports, as
      every push does. It follows R-188's rule that a push returns a `Result`, and it reads the tree through a pointer,
      as a walk does. The case below assumes (a).
    - Structs, shapes and distinct types: R-237: signature of a program shape's `induced` function, and `Defaultable`'s
      `default` call form: (b) One induced body per required function, for example `const Equatable.induced := fn(left:
      *$T, right: *T) -> b8 { unroll for field in meta.fields(T) { ... } }`, generic over the part types. and (i). (b)
      keeps an induced function a plain generic function the checker types once, R-084. (i) follows how every other
      associated function is called, `u16.parse(text)`.
    - Structs, shapes and distinct types: R-373: is `Option.map` a `std/core` attachment or `Monad`'s default through
      `std/types`: (a) `std/core` attaches `Option.map` and `Result.map` itself, as `pub` attachments of the declaring
      scope, so `.map` works with no import, and `Monad`'s default never applies to them, since their own attachment
      wins. It is the reading "calls the attachment" gives, it keeps `std/core` usable without `std/types`, and R-375's
      "its own attachment wins" already covers it.
    - Structs, shapes and distinct types: R-234: `parse_prefix`'s signature and result: (a)
      `parse_prefix: fn(text: String) -> Result((Self, String), convert.ParseError)`, the value and the rest of the
      text. , with an options overload as `parse_with` has. A caller parsing a sequence goes on with the rest, and the
      tuple is R-213's.
    - Structs, shapes and distinct types: R-234: `radix = .auto` and a leading `+` under strict parsing: (a) `.auto`
      reads the prefixes R-262 gives literals, `0x`, `0o` and `0b`, decimal otherwise. Strict `parse` takes the decimal
      digits with a leading `-` for a signed type only, so `+5` fails with `.invalid(0)`. It ties the text grammar to
      the literal grammar the reader already knows, and "strictly" then has one meaning.
    - Structs, shapes and distinct types: R-234: round trip property in `std/check`, and `std/serde` reading a foreign
      type through a distinct: (a) `nya test` runs the round trip for every type attaching both `parse` and `format`
      with no named call, as R-376 runs shape laws for every membership. , which follows R-376's model. The `std/serde`
      case waits for that library's field-filling API at P8.
    - Sharing between threads: R-333 compare_exchange and compare_exchange_weak signature: (a)
      `compare_exchange(expected: T, desired: T, success: Ordering, failure: Ordering = <derived>) -> Result(T, T)`:
      `.ok(previous)` on success, `.error(actual)` on failure, as Rust does. , with the spurious share a `std/sim`
      option given as a number, for example 1 in 8 by default.
    - Sharing between threads: R-333 Atomic(T) over std/mmio memory compile error: (a) `mmio.Register(T)` built by
      `mmio.at(T, address)`. The error is then an `Atomic(T)` placed in a `Register` or built from its pointer, reported
      at the `Atomic` instantiation. , with the error's message left to the designer. This error needs the mmio API
      named before any case can exist.
    - Sharing between threads: R-202/R-333 add, subtract, exchange and bitwise ops: return value: (a) Each returns the
      previous `T`, as C++'s `fetch_*` and `exchange` do, so a case may write `let before := counter.add(1, .relaxed);`.
      It adds no name, and the intrinsic of R-247 yields the previous value at no cost.
    - Sharing between threads: R-235 channel API of std/thread: (a)
      `thread.Channel.create(T, capacity) -> Result(thread.Channel(T), error.Error)`, a copyable handle like `Mutex`,
      with `send(value) -> Result(void, thread.Closed)`, `receive() -> ?T` (`.none` once closed and drained), `close()`,
      and `destroy` tagged `#resource.Release`. It mirrors `thread.Mutex(T)`'s handle and destroy rules in R-235 and
      R-318, which needs the fewest new rules.
    - Sharing between threads: R-250 thread.start signature and its Sendable compile error: (a) Mirror `workers.spawn`
      from the tour: `thread.start(.{ name, context }, fn[captures]() { ... }) -> Result(thread.Thread, error.Error)`,
      with `handle.join()`, where a capture whose type is not `Sendable` is a compile error at the capture. , with the
      error message from the designer.
    - Inline assembly: riscv64 extensions: (a) the list is a `Slice(*cpu.Feature)`, and `std/cpu` names each riscv64
      extension by LLVM's RISC-V target feature name (`.m`, `.a`, `.f`, `.d`, `.c`, `.v`, `.zba`, `.zbb`, `.zbs`, ...).
      It is the type R-232 already gives target features, and R-232 is what enables them for the function. LLVM's names
      need no table of nya's own.
    - Functions: R-064 a tag attaching `label`: (a) `const Tag.label: fn(value: *Tag) -> String`, printed in place of
      `_` wherever a symbol of the declaration is shown: traces, crash reports, `nya query` output. It matches `check`
      and needs no field. A golden case can observe it once `nya query symbols` or the trace text is fixed.
    - Arrays, slices and loops: R-277 slice.of_one module: (a) `std/slice` declares it,
      `of_one(value: *$T) -> Slice(*T)` and `of_one(value: *mut $T) -> Slice(*mut T)`, at P7 with `std/slice`; Add it to
      R-277 after 'its default `.{}` is the empty slice': '`std/slice` declares `of_one(value)`, a slice of count 1 over
      one pointer, reading or writing as that pointer'.
    - Arrays, slices and loops: R-277 meta.storage_bit / meta.storage_bit_set as user calls: (a)
      `meta.storage_bit(storage: *meta.storage(b1, $count), index: u64) -> b1` and
      `meta.storage_bit_set(storage: *mut meta.storage(b1, $count), index: u64, value: b1)`, called
      `meta.storage_bit(&flags.items, 3)`, the same convention as `meta.storage_start`; , written into R-277 where the
      primitives are named. A user case then reads `meta.storage_bit(&seen.items, 3)` on a `b1[8]`.
    - Arrays, slices and loops: R-217 adapter and consumer argument shapes: (a) the Rust shapes, each function argument
      a `$` literal: `zip(other)` yields a tuple `(a, b)` and stops at the shorter; `windows(n)` and `chunks(n)` yield
      `Slice(*T)` (chunks' last one shorter); `step(n)` yields every nth from the first;
      `scan(start, fn(state: *mut S, entry) -> ?U)`; `flat_map(fn(entry) -> W)` where `W` attaches `walk`;
      `filter_map(fn(entry) -> ?U)`; `fold(start, fn(total, entry) -> S) -> S`; `reduce(fn(total, entry) -> T) -> ?T`;
      `min_by(fn(entry) -> K)` and `max_by(fn(entry) -> K)` over an `Ordered` key, returning `?T`, the first of equal
      keys; `for_each(fn(entry))`; A key function matches R-110's `compare` and `Ordered`. Add it as one sentence per
      family to R-217 after 'Consumers end a pipeline'.
    - Arrays, slices and loops: R-217 counts(memory) and group(memory, key): (a)
      `counts(memory) -> Result(map.Map(T, u64), arena.OutOfMemory)` keyed by the entry;
      `group(memory, fn(entry) -> K) -> Result(map.Map(K, Slice(*T)), arena.OutOfMemory)`, groups in first-seen order
      (`map.Map` keeps insertion order, ls.md:4293); read by `m[k]`, a `?V` (R-193); , plus `std/map`'s import path and
      `map.Map(K, V)` built by `.{}` stated in R-193.
    - Arrays, slices and loops: R-231 handle pool deferring the free during its walk: (a) `handle.Pool(T)` with `.{}`
      capturing `context.allocator` like every container, `insert(value) -> Result(Handle(T), E)`, `destroy(handle)`,
      `get(handle) -> *T` (trapping `handle` on a stale one), a `walk` yielding `(Handle(T), *mut T)`, and the free
      deferred to the walk's next `next`; , stated in R-187. P9.
    - Expressions and literals: R-261 lanes.fold signature: (a)
      `iter.fold(walk: $W, initial: $A, $step: fn(total: A, item: W.Item) -> A) -> A`, the shape R-261's example writes
      (LANGUAGE_SPEC.md:2228); The local generic function then gives way to
      `lanes.fold(u32.(0), fn(total, lane) total + lane)` at P6.
    - Expressions and literals: R-107, R-112 return types of allocating text calls: (a) each call that may grow an arena
      returns `Result(T, arena.OutOfMemory)`, failing as an arena push does (R-188, LANGUAGE_SPEC.md:4311-4315),
      `iter.collect` included, and R-209's example becomes `.copy(allocator)!`; , the one failure shape of R-188's push
      and R-217's consumers. Then text.join gets a run case at P7.
    - Expressions and literals: R-107 text.fields separator and text.split empty parts: (a) `fields` splits at runs of
      ASCII whitespace and never yields an empty part, while `split` yields a part between every two separators, empty
      ones included, so `text.split("a..b", '.')` yields `a`, an empty part and `b`, as Go's `strings.Fields` and
      `strings.Split` do; It is byte-comparing like the rest of `std/text` (2374-2375), and `split` stays lossless.
    - Expressions and literals: R-209 io.Writer write calls for an attached format: (a)
      `io.Writer.write(writer: *mut Self, part: String) -> Result(void, error.Error)`, overloaded for `char` and
      `Slice(*u8)` as `text.Buffer.write` takes a `String` or a `char`; Its failure is the writer's, as R-209 says, and
      `format` can then `out.write(...)!` each part.
    - Expressions and literals: R-115 Map(K, void) as a set: (a) state std/map's API in LANGUAGE_SPEC
      (`map.Map(K, V).create(memory)`, `put`, `get`, `contains`, `remove`, `walk`) and add the set case at P7, where
      std/map lands;
    - Methods and overloading: R-185: f32 and f64 `minimum`: (a) the most negative finite value, `-f32.maximum`, as
      Rust's `f32::MIN`; It keeps one meaning with the integers' `minimum`, the least finite value of the type, so
      `math.clamp(value, T.minimum..=T.maximum)` reads alike for both.
    - Operators: R-110/R-226 Map constructor and scope not named: (a) `std/map` declares `Map(K, V)` and `Set(K)`, made
      by `.create(memory)` or `.{}` capturing `context.allocator`, as `DynamicArray`; It matches `map.Map`, keeps the
      prelude list of R-258 unchanged, and follows the container rule. The run cases for `m[k]` returning `?V`,
      `map.put(key, value)!` and `m[a][b] = v` then follow.
    - Operators: R-110 f32.total_order return type: (a) `fn(left: *f32, right: *f32) -> Order`, the shape of `compare`
      and of `meta.address_order` (:720), so `Ordered.total` attaches it directly; It fits `Ordered` with no adapter and
      matches Rust's `total_cmp`.
    - Types and their tools: R-303: f16, u128, f32x4 and variadic calls across C: (b) : a `c_sources` field in
      add_executable's options, .{ name, root, c_sources = .{ "src/helpers.c" } }. Option (c): build.add_c(builder, .{
      path, flags }). , data in the options struct the executable already takes, per 'states the executables, their
      grants, their C sources and their options as data' (:4550).
    - Types and their tools: R-225: members of meta.type_info beyond name, size, fields: (a) : the R-225 words as full
      names. `name`, `size`, `alignment`, `fields` (each `name`, `type_info`, `offset`, `marks`, `tags`), `variants`
      (each `name`, `type_info`) and `element` (?meta.TypeInfo, the element type of an array, slice, vector or pointer).
      , written into R-225. The words are already the requirement's own, and full names follow the style rule.
    - Types and their tools: R-226: map.Map iteration entry form and removal: (a) : a tuple of pointers,
      `for (key, value) in table`, key `*K` and value `*V`, like `for (place, entity) in ... |> iter.enumerate()`
      (:2114) and R-278's pointer bindings, plus `table.remove(key) -> ?V`. , since destructuring and pointer bindings
      already exist. Write it into R-226.
    - Types and their tools: R-233: build.add_library and build.link_optional arguments: (a) : mirror add_executable.
      `build.add_library(builder, .{ name = "tour", root = "src/lib.nl", kind = .shared })` writes `out/bin/libtour.so`
      on linux (`tour.dll` on windows) beside its .ni and the R-227 header. It reuses the executable's options form and
      R-288's directory.
    - Types and their tools: R-200: thread.start, workers.spawn, context.for_thread arguments and nya check +context
      output: (b) : both take an options struct, `.{ run = function, context = ... }`. It matches the pool form R-200
      already writes and leaves room for stack size and name.
    - Types and their tools: R-232: cpu.has under a simulation and the cpu.x86.popcnt and cpu.arm.crc32 signatures: (a)
      : `sim.platform(.{ seed, features = .{ .avx2 } })`, with `features: Slice(*cpu.Feature)` as build.Target holds it.
      `cpu.x86.popcnt(value: u64) -> u64`. A seed must be able to replay a feature set other than the build's, which is
      the point of R-232's last sentence.
    - Compile time: R-078, R-105: the scope of `file.embed`: (a) `file.embed` is `std/file`'s, a bodiless intrinsic that
      R-077 excepts as the one compile time read, so `const file := scope "std/file";` reaches it. Add to R-077, after
      'or a platform module, R-130': 'except `file.embed`, R-105, the one `std/file` function compile time code may
      reach'.
    - Compile time: R-079: field names of `build.metadata`: (a) `build.metadata.timestamp: time.Instant` and
      `build.metadata.seed: u64`, matching R-372's `Instant`. Once named, a case can print the seed's equality across
      two constants and compare the timestamp against a seeded SOURCE_DATE_EPOCH.
    - Compile time: R-079: a refused entropy read at compile time: (a)
      `context.entropy.fill(bytes: Slice(*mut u8)) -> void`, the getrandom shape. The refused-read case then mirrors
      s17_clock_read_at_compile_time, with the error at the call.
    - Compile time: R-077: a GPU builtin reached at compile time: settle the open question with (a). Until then no case
      is written.
    - Compile time: R-077: `std/mmio` calls and a pointer made from an integer: (a)
      `mmio.at(T: type, address: u64) -> *mut T` makes the foreign pointer, with `volatile.load(pointer: *$T) -> T` and
      `volatile.store(pointer: *mut $T, value: T)`. It keeps every foreign pointer in the one module R-327 names. Then
      two error cases mirror s17_c_import_at_compile_time.
    - Compile time: R-377: the `Count` type of `cardinality`: (a) `Count := union { finite: meta.Integer; unbounded; }`,
      exact for `u64[2]`'s 2^128. cardinality is compile time code, where `meta.Integer` lives (R-310).
    - Compile time: R-377: `Iso` and `fold_derive`: (a)
      `Iso(A, B) := struct { forward: fn(item: A) -> B; backward: fn(item: B) -> A; }`, `swap(iso) -> Iso(B, A)`, and
      the derived fold `Expr.fold(expr: *Expr, $step: fn(node: Expr.Layer($R)) -> $R) -> R`, a layer replacing each
      recursive field by `R`. , the plain function types the R-377 table uses elsewhere.
    - Reflection and debugging: R-160-function-name-attached-and-generic: (a) the path as written, `Settings.clamp`, and
      a generic instance's base name, `largest`, with its arguments only in the symbol; A trace line
      `{module}.{function}` then reads `main.Settings.clamp`, the same path as the R-025 symbol, and a generic name
      stays the one the reader wrote, R-143.
    - Reflection and debugging: R-160-function-outside-function: (a) a compile error at the call, because
      `meta.function()` returns a `meta.Function` and not an option; It needs no new name and changes no signature, and
      `meta.module()`/`meta.scope()` already cover top-level code.
    - Reflection and debugging: R-160-meta-function-members: (a) fields of the compile time value: `name`, `type`,
      `marks`, `tags`, `span`, `signature`, `frame_size_estimate: u64` (bytes), `callers` and `callees` as
      `Slice(*meta.Function)`, with documentation through `meta.documentation(f)`; It matches the member path R-160
      writes and the field reads `field.name`/`target.span` the section already uses.
    - Reflection and debugging: R-160-obtaining-union-enum-constant-local: (a) `meta.declaration("name")` returns
      `Slice(*meta.Declaration)`, and each `meta.Declaration` is a union over the kinds, `.union(u)`, `.enum(e)`,
      `.constant(c)`, `.function(f)`, `.struct(s)`, `.scope(s)`, matched with `if let`; It adds no per-kind function,
      and a library dispatches over the kinds with one `switch`.
    - Reflection and debugging: R-072-field-member-names-and-type-name: (a) `field.type`, `field.marks`, `field.tags`,
      `field.offset`, `field.size` and `field.padding_after`; with (i), with the stable symbol kept for the path. A case
      can then print offsets and padding next to the `meta.size_of` cases.
    - Reflection and debugging: R-161-debug-print-and-print-fields-format: (a) one line per call to standard error in
      R-209's `{x:?}` debug form (`Type.{ field = value }`, quoted strings, docs/LANGUAGE_SPEC.md:2411-2413), unions as
      `.live(payload)`, slices up to 16 elements then `, ... 4080 more }`, and `meta.locals()` as `name: Type = value`
      per local; with the bound stated as a number in R-161, and (ii), since `label` is the parameter's own name. The
      check-only cases then become run cases comparing stderr and stdout.
    - Reflection and debugging: R-161-debug-module-and-phase: (a) `std/debug.nl` exists from P10 holding `print`, and
      P13's port adds the nyangine parts to it, with layout and Plan rows to match; It keeps the spec's spelling
      `debug.print`, and the cases' `const .{ debug } := scope "std";` resolves at P10. Moving that part of std/debug
      earlier is a Plan change, so it is the designer's.
    - Extending the compiler: R-243: mixing entry kinds (value, type, function) in one meta.scope_make argument: (a)
      `entries` is any compile time sequence: a variadic tuple literal, whose elements keep their own types as in
      R-075's `unroll for`, or an iterator or `Slice` of one tuple type, so `.{ ("low", 3), ("Index", u32) }` is legal;
      It needs no new name, it fits R-075's variadic tuples, and the spec's iterator form still works.
    - Extending the compiler: R-252: argument form of meta.struct_make's layout (offsets, size, alignment): (b) each
      field entry carries its own `offset`, and the call takes `.{ size, alignment }` as a named option,
      `meta.struct_make(fields, .{ size = 16, alignment = 16 })`; The offset stays beside the field it places, and a
      packed layout is `alignment = 1` with offsets that follow one another.
    - Extending the compiler: R-244: node fields of the meta.body tree (statement kind, type, span, callee, conversion
      target): (a) `node.kind` (an enum of statement and expression kinds), `node.type`, `node.span`,
      `node.callee: ?meta.Declaration`, `node.converts_to: ?type`, `node.children: Slice(*meta.Node)`, with a new
      intrinsic type `meta.Node`; It mirrors the `.span` field the spec already uses on calls, files and declarations.
      `meta.Node` would be a new row in COMPILER_SPEC's Intrinsics table, which needs a dated decision.
    - Extending the compiler: R-246: types of meta.imports(checked) edge fields source and target: (a) both are
      `meta.Scope` handles with a `.path: String` field, the path as `scope "..."` names it without the extension, so
      `layer_index(edge.target.path)`; `meta.Scope` is already an intrinsic type (COMPILER_SPEC.md:835), and
      `meta.imports(scope)` composes with it. The spec example then reads `edge.target.path`.
    - Extending the compiler: R-246, R-141: constructor of a diagnostic's edit (meta.Edit): (b) one constructor
      `meta.Edit.of(.{ span, text, applicability })`, and `meta.Diagnostic.error(span, message, .{ edits = .{ ... } })`;
      It mirrors R-336's three fields and needs one intrinsic constructor.
    - Extending the compiler: R-274: native and interpreted macros return the same tree (unobservable); vendored-package
      grant untested: (a) a request `.native_macros` in `build.grant_requests`; , with a golden case showing that a
      vendored macro's output is the same with and without the grant.
    - Extending the compiler: R-250: thread.start's argument form, so the non-Sendable refusal has no case: (a)
      `thread.start(.{ name, context }, fn[captures]() { ... }) -> Result(thread.Thread, error.Error)`, mirroring
      `workers.spawn`, with every capture required to be `Sendable`; It is the same form as `workers.spawn`
      (LS.md:1450), and the refusal stands at the capture that is not `Sendable`.
    - Extending the compiler: R-249: the (.{ _ }) hook is a macro over meta.Literal, whose element reading API is
      unnamed: (a) `const T.(.{ _ }) := fn(literal: meta.Literal) -> meta.Code`, where
      `literal.elements: Slice(*meta.Expression)` holds a list and `literal.fields: Slice(*(String, meta.Expression))`
      holds named fields, `literal.is_list` telling them apart; R-280 says "Only the hook tells an element list from a
      field literal", so the hook needs both readings.
    - Memory: R-189 scratch arena call: (a) `arena.scratch(output: *mut arena.Arena) -> *mut arena.Arena` in
      `std/arena`. It returns `context.temporary`, or a second per-thread scratch arena when that one is `output`, and
      asserts at the call that the result is not `output`. A free function in `std/arena` matches R-189's "asks std" and
      gives the assert one call site to stand at.
    - Memory: R-187 pool API: (b) Like (a), but reads and writes go through `pool[h]` with `(_[_])`, as `std/index`
      indexes storage (R-379), and insert and free keep their names. plus the hook. It reuses R-379's indexing form, and
      the hook keeps the retirement testable in one case.
    - Memory: R-379 struct-of-arrays column: (c) Decide this with the open question of LANGUAGE_SPEC.md:6029, with no
      case meanwhile. The column's form is the same decision as the receiver's.
    - Memory: R-379 Relative construction: (a) `relative.set(target: *T)` through a `*mut Relative(T, W)` that is
      already in place, trapping with `overflow` when the offset does not fit in `W`. It keeps the value in place, which
      the spec's reason for the type demands, and uses an existing trap kind.
    - Memory: R-392 container API: (b) Mirror whatever `map.Map` and `list.DynamicArray` name for the same operations,
      R-277, and decide those first. , which becomes (a) where those containers name nothing. One vocabulary across
      `std` containers.
    - Memory: R-188 build.nl setting for Q: (a) a field of the executable's options,
      `build.add_executable(builder, .{ ..., quarantine_bytes = 1073741824 })`, the way `checks = .off` is written
      (LANGUAGE_SPEC.md:1409). It is the one existing form for a per-executable build option.
    - Memory: R-318 arena budget and freeing allocator APIs: (a) a field of the creation options,
      `arena.Arena.create(.{ capacity_bytes, budget_bytes_per_reset })`, and a `std/heap` `heap.Heap` with
      `allocate(T, count)` and `free(slice)`. The budget is a property fixed at creation, as `capacity_bytes` is, and a
      separate freeing allocator keeps `std/arena` arena-only.
    - Systems: R-180, R-181, R-305 build.nl API for a none executable's memory layout: (a) Fields of the executable's
      options: `build.add_executable(builder, .{ name = "kernel", root = "src/main.nl", layout = .{ entry = "start",
      stack_size = 65536, sections = .{ .{ name = ".text.boot", address = 0x80000000, alignment = 4096 } } } })`, with
      `build.Layout` and `build.Section` as std structs. docs/LANGUAGE_SPEC.md:4555 says build.nl states executables and
      "their options as data", and a missing `layout` on a `none` executable then becomes one error at `add_executable`.
    - Systems: R-181 std/mmio names no function: (b) A typed device handle:
      `mmio.at(T, address: u64) -> mmio.Register(T)`, a distinct type no plain load reads, with
      `mmio.load(register) -> T` and `mmio.store(register, value)`; `Atomic` over a `Register` is the compile error of
      R-333. It keeps every device access visibly volatile, gives R-333's error a type to name, and makes address zero
      reachable without `?*T`.
    - Systems: R-182 std/jit names no function and the list nya build prints: (a)
      `jit.map(capacity: u64) -> Result(jit.Region, jit.Error)`, `jit.write(region, offset, bytes)`,
      `jit.seal(region) -> Result(jit.Code, jit.Error)`, which turns writable into executable, and
      `jit.function(code, offset, fn(u64) -> u64) -> jit.Function(fn(u64) -> u64)` called as a value. , since the
      separate seal step makes W^X visible in the types.
    - The nya command: R-307-write-grant-name: (a) a request enum `build.Request` of `.run` and `.write`, `.write`
      covering any write outside `out/`, with `build.request_run(builder, .{ program, arguments })` returning nothing
      and carried out after `main`; One grant per kind of authority matches R-307's wording ('to run a process, or to
      write outside out/').
    - The nya command: R-285-web-threads-setting: (b) a field of the executable's options,
      `build.add_executable(builder, .{ name = "game", root = "src/main.nl", web = .{ threads = false } })`, per
      executable. Shared memory is a link property of one module, and options as data per executable match R-008's
      'states the executables ... and their options as data'.
    - The nya command: R-013-c-sources-api: (a) fields of the executable's options, `.{ name = "game", root =
      "src/main.nl", c_sources = .{ "c/sqlite3.c" }, c_archives = .{ "lib/libbox2d.a" } }`; , since R-008 states sources
      and options as data, and it needs no new call.
    - The nya command: R-012-none-build-nl-layout-api: (a) an option struct on the executable, `.{ name = "kernel", root
      = "src/main.nl", layout = .{ entry = "kernel.start() -> noreturn", sections = .{ .{ name = ".text", address =
      0x80000000, align = 4096 } } } }`, the entry a stable symbol, R-025; , as data, for R-008's reason.
    - The nya command: R-010-executable-metadata-reader: (b) no reader: a Rust test in tests/ reads the section from the
      ELF and PE, and there is no golden case. It adds no public surface, and the values vary per build anyway (see the
      version-line gap).
    - The nya command: R-308-std-platform-names: (b) the CI table check stays R-308's only test, the names are proposed
      at P8's start as a Questions entry, and there is no golden case until then. , since P8 owns the table and the
      names follow its columns.
    - Porting support: math.shift_right_arithmetic(x, n): type of n and n >= width: (a) Mirror the shifts: fn(x: $S, n:
      $U) with S signed and U requiring Unsigned. The result has x's type. n >= width traps with kind shift. It keeps
      one shift rule and the shift trap R-121 lists as kept in every build. Under (a), add the edge cases: s32 at n = 31
      gives -1 for a negative x, and n = 32 traps with kind shift.
    - Effects and simulation: R-224 file.write signature: (a)
      `file.write(path: String, bytes: Slice(*u8) | String) -> Result(void, file.Error)`, mirroring `file.read_all` and
      `File.write`; the temporary is `<path>.tmp<n>` in the same directory, renamed over `path`. , with the temporary's
      name left unobservable. A case can then check the content and that no other file stays under the project.
    - Effects and simulation: R-224 directory listing and non-UTF-8 entry: (b) An iterator `file.Directory.open(path)`
      with `entries()` yielding `Result(String, file.NotUtf8)`, `file.NotUtf8` holding `bytes`. It streams large
      directories and keeps the per-entry error an ordinary `Result`, as R-224's "error item" reads.
    - Effects and simulation: R-224 effect table struct fields: (a) each table's fields are named after its module's
      public operations (`files.open`, `files.read`, `files.write`, `files.rename`, `files.list`, `clock.now`,
      `clock.monotonic`), each `fn(table: *mut Self, ...)`, plus `inner: ?*mut Self` for the table it wraps. , listed in
      R-224 with each signature. It is what R-322's conformance suites are written against.
    - Effects and simulation: R-224 sim.record, sim.replay of crossings and std/workflow API: (a)
      `sim.record(inner: *mut T, log: *mut sim.Log) -> sim.Recorder(T)` and
      `sim.replay_crossings(log) -> sim.Replayer(T)`, keeping `sim.replay` for model steps only; workflows are
      `#workflow.Workflow.{ version }` on a `fn(run: *mut workflow.Run)`, enqueued with `workflow.Queue.push`. , so the
      two replays never share a name. The designer states the workflow signatures before P7's cases name them.
    - Effects and simulation: R-264 sim.Options defaults and options.files literal: (a) `step_count` has no default
      (required), `heal_steps = step_count / 10`, and `files` is `Slice(*sim.File)`, each
      `.{ path: String, bytes: String }`, empty by default. R-264's own example sets both counts, and a slice of path
      and bytes pairs reads as a disk.
    - Effects and simulation: R-314 PCT depth option, step budget and finding text: (b) As (a), with the budget a
      `sim.Options.thread_step_budget` field. The budget is a seeded option like the others in R-332, and the message
      stays as R-314 quotes it.
    - Tests, fuzzing and benchmarks: R-009 testing.main option types: (a) `arguments: Slice(String) = .{}`. `files` is
      the same in-memory disk type that `sim.platform`'s `options.files` takes (R-224, 5296), empty by default. It
      reuses the one in-memory disk R-224 already names, and `testing.main(main, .{})` stays valid as the cases write
      it.
    - Tests, fuzzing and benchmarks: R-009 testing.main output and print_line's line ending: (a) `output` holds the
      exact bytes written, and `io.print_line` ends each line with `\n` on every target, Windows included. Then
      `testing.main(main, .{}).output == "hello, world\n"` is a portable assertion, and a golden run case's `| ` lines
      map to one byte form.
    - Tests, fuzzing and benchmarks: R-166 Arbitrary and testing.Source signatures: (b) Hypothesis-style:
      `source.draw_bits(n: u8) -> u64` is the one primitive, and typed draws are built over it. for the primitive, so
      shrinking the choice sequence stays exact, plus (a)'s attached function as the shape. That enables a
      custom-generator case.
    - Tests, fuzzing and benchmarks: R-265 default level, default exporter, reading records, exporter names: (a) Default
      level `info` and default exporter text to `context.output`. A test reads records through `log.captured()`, a slice
      of `log.Record` of the test's context. with (b)'s `with` replacement as the capture mechanism, since R-224 already
      makes effect replacement the way to observe effects.
    - Tests, fuzzing and benchmarks: R-265 metric value parameter types: (b) `count` takes `u64`, while `gauge` and
      `histogram` are generic over any integer or float scalar. The cases as written (`log.count("requests", 1)`,
      `log.gauge("queue_depth", queue_depth)` with a u64) stand, and float latencies stay expressible.
    - Engineering support: R-133 importer holding an @opaque struct by value: (a) yes. The compiler sees the whole
      program, and `@opaque` hides fields from source, not the size from codegen. s30_opaque_used_through_functions and
      s30_opaque_fields_inside_scope stand. R-133 states an API-stability contract, the spec's own `job.Pool` example
      (LANGUAGE_SPEC:194-195) is a by-value pool, and nothing in nya separates compile units by layout.
    - Engineering support: R-139 std/thread and std/io queue, cancellation and parallel-reduction API: (b) leave them
      unnamed until P9's implementation proposes them as a Decisions entry. Name them in a P9 Decisions entry before
      P9's gate tests, and keep the `Mailbox` cases as the only golden coverage until then.
    - Engineering support: R-317 Reader.line, .too_long and line_copy: (a)
      `line() -> Result(?String, union { too_long; failed: io.Failure; })`, `.none` at the end, the newline stripped;
      `line_copy(memory) -> Result(?String, ...)`; `io.input()`'s buffer 4 KiB. It mirrors `read` returning 0 at the
      end, keeps the end a value rather than an error, and a stated buffer size makes `.too_long` testable through
      `testing.main`.
    - Engineering support: R-317 testing.main outside a test build: (b) no, it is a compile error outside `test` and
      `fuzz` builds. , so a shipped program never carries an in-memory disk harness. No golden case needs this: the
      stdin cases call it inside `#test`.
    - Engineering support: R-317 argument type of io.output().write: (a) as `File.write` (:5215-5216): a `Slice(*u8)` or
      a `String`, returning `Result(void, io.Error)`, `io.Error` carrying `exit_code` 74 and a `broken_pipe` variant
      with 141. It is one write signature across `std`, and `!` then propagates an error whose exit code is the one
      R-317 states.
    - Engineering support: R-317 process.run signature and result: (a) `process.run(arguments: Slice(*String), options:
      .{ input, environment, directory }) -> Result(.{ exit_code: u8, output: String, error_output: String },
      process.Error)`, mirroring `testing.main`'s result. at P7 with (b)'s handle at P9, so the result type matches
      `testing.main`'s.
    - Engineering support: R-317 signal queue API: (b) signals are entries of `std/io`'s completion queue, a `.signal`
      completion. It is one queue mechanism, as R-139 asks, and it simulates like every completion. Decide with the
      R-139 API question.
    - Engineering support: R-372 Generator draw functions, child and golden ChaCha8Rand values: (a) name them in R-372:
      `generator.next(u64)`, `generator.below(n)`, `generator.range(r)`, `generator.unit(f64)` and
      `generator.shuffle(items)`. for the names and the mapping to Go's ChaCha8, so golden values come from an external
      reference rather than from nya's own output.
    - Engineering support: R-372 slice.search, split_first, split_last, value and map_error: (a)
      `slice.search(values, key) -> Result(u64, u64)`, found index or insertion point, as Rust's `binary_search`.
      `split_first(items) -> ?(*T, Slice(*T))`, and `split_last` the same with the last element. It keeps the insertion
      point and the tuple split already used by `slice.split_at_mut`; `value`'s trap kind is to be confirmed by the
      designer.
    - Engineering support: R-202 compare_exchange, compare_exchange_weak and exchange results: (a)
      `exchange(value, ordering) -> T`, the old value.
      `compare_exchange(expected, desired, success, failure = default) -> Result(T, T)`, `.value` with the old value on
      success and `.error` with the current value on failure, as Rust's. It uses nya's `Result`, needs no out-parameter,
      and a spurious weak failure is `.error` holding the unchanged value.
    - Engineering support: R-202 starting value of Atomic(T) .{}: (a) `meta.default(T)`: 0 for an integer, and for a
      pointer `T` `.{}` is not offered, since `meta.zero` of a bare pointer is an error, only `?*U` starting at `.none`.
      It follows R-277's default rule without a special case, and cases may then load before the first store.
    - Shaders: R-092: field of meta.type_info holding the offset: (a) `info.fields[i].offset`, a `u64` in bytes, beside
      `name` and `type`; It matches R-252's wording "each field's offset". This is a cross-section name: decide it once
      for every section that reads offsets.
    - Shaders: R-096: field names of gpu.shader_info's result: (a) `stage`, `entry_name`, `sampler_count`,
      `storage_texture_count`, `storage_buffer_count` and `uniform_buffer_count`, all `u32` but `stage` and
      `entry_name`, plus `bindings`, a slice of `.{ kind, index }`; It uses full names (`*_count`, as `.count` does) and
      is one-to-one with SDL_GPUShaderCreateInfo.
    - Every kind of program: R-173, R-174, R-176 have no case: (b) the three stay without cases until each module is
      written, its API then entering its requirement and its cases entering the document in the same change. The
      libraries have no phase, and naming API now would be a decision that implementation is not allowed to make.
    - Every kind of program: R-172: String and html.Render; html.each's render signature: (a) std/html attaches
      html.Render to String, escaping its text, and to the scalar types; html.Safe attaches it as the identity;
      `$render: fn(item: *T) -> html.Safe`; An html"..." literal is useless for text without it, escaping is exactly
      what the shape is for, and returning html.Safe keeps html.each a join over Safe values.
    - Every kind of program: R-172/R-174: sql"..." with no models: (a) std/sql's literal checks only SQL syntax and
      binds holes as parameters; checking against models is std/db's addition, which runs only when std/db is imported;
      R-172 lists std/sql among the libraries that need nothing of std/db, and R-174 is past v1 (PROJECT_SPEC.md:1567),
      so a positive sql literal case would then not depend on models.
    - Every kind of program: R-175: meta.tags(declaration) and meta.declaration(name): (a) meta.declaration takes a name
      as written, resolved like any name (as R-168's doc links resolve), meta.declaration(command_quit), and always
      returns `Slice(*meta.Declaration)`, one entry for a name that is not overloaded; meta.tags takes a
      `meta.Declaration`; A name is checked like any name, a misspelling is an undefined name, and one result type
      serves overloads (R-186).
    - Every kind of program: R-175: tags on meta.scope_make entries: (a) an entry carries the tags of its value's source
      declaration: a function value is a generic instance (R-243) and keeps its generic's tags, so no new form is
      needed; It needs no new public form, and R-175 already names generic instances among the carriers.
    - Every kind of program: R-170: meta.union_make and meta.enum_make with an explicit list: (a) a list of names is a
      `Slice(*String)`, .{ "north", "south" }; enum_make takes names or fields, using the field names; union_make over
      fields gives each variant its field's type as payload, and over names gives void payloads; It makes meta.Field
      (R-171) enum_make over fields, as written, and mirrors struct_make.
    - Every kind of program: R-177: serde.nc_write(out, value): (a) `out: *mut text.Buffer` (R-107,
      LANGUAGE_SPEC.md:2365-2366), so a case reads `buffer.view()`, and the call returns `Result(void, serde.Error)` for
      a value it cannot write; text.Buffer is the one stated text sink, and a run case can print its view.
    - Every kind of program: R-177: nc_parse's error type and variants; location of a compile time `!` failure: (a)
      `serde.Error`, a union with `missing_field`, `unknown_field`, `type_differs` and `syntax`, each carrying the field
      name and the byte offset in the file; with (i). Variant names let cases match each rejection. The file is the code
      the reader wrote that is wrong (R-143), as R-018's 'a .nc file ... that fails' reports on the file.
    - Every kind of program: R-178: environment-variable fallback #cli.Flag.{ environment }: (a)
      `cli.Flag.environment: String`, the variable's name, and testing.main's options gain `variables`, mirroring
      context.environment.variables (LANGUAGE_SPEC.md:3347), so a run case sets it; It adds one public field beside the
      three R-009 already has and keeps the golden format unchanged.
    - Every kind of program: R-178: type of cli.parse_from's arguments parameter: (a) both are `Slice(*String)`, and a
      program started with an argument that is not UTF-8 stops before main with exit 64; The constant `.{ "...", ... }`
      of the cases then builds through Slice's hook (R-280), and cli.parse(T) is cli.parse_from(T,
      context.environment.arguments) with the usage error exiting.
    - Every kind of program: R-175: meta.uses(target) element type: (a) `Slice(*meta.Use)`, where meta.Use is
      `.{ span: meta.Span, user: meta.Declaration }` (the use site and the declaration containing it), and it joins
      COMPILER_SPEC's meta types row; A check can then report at the use and name its caller, which the R-175 example 'a
      system's signature against its phase' needs.
    - Every kind of program: R-175: tags in .ni files and in scopes the build loop adds: (a) answer the scope_make-tags
      question first, then add one `build` case at P5 whose build.nl adds a tagged scope and one P8 case with a .ni
      beside a C file; The mechanism exists, and only the tag carrier is missing.
    - Every kind of program: R-177: JSON on the web wire: (a)
      `serde.json_parse(T, bytes, memory) -> Result(T, serde.Error)` and `serde.json_write(out, value)`, mirroring
      nc_parse and nc_write, with the same field rules (missing, unknown or mistyped field rejected); It parallels the
      stated nc names, and a run case can parse a constant JSON text.
  - Where an error's primary span starts, 56 gaps. Where does an error's reported `file:line:column`, the start of its
    primary span, fall? R-140 gives only `--> file:line:column`, R-143 only that errors point at the code the reader
    wrote, and R-309 only that the primary span overlaps the mutated bytes, so no text fixes the start. Options: (a) one
    rule, added to R-143 after its first sentence: "An error's primary span starts at the first byte of the token its
    message is about: the unresolved or misused name, for a member the name after its `.`, the operator's token, a
    call's callee, the declared name of an error about a declaration, the later of two bindings of one name with the
    earlier a secondary span, an import's `scope` word, and the first token of the statement for an error at a
    statement's site"; (b) keep the start open and change the golden format so that a case's location matches when it
    falls inside the primary span; (c) cases name only file and line. Recommendation: (a). It is the reading the cases
    already take, it matches R-140's rendered example, whose underline starts at the callee, and it keeps locations
    exact for R-309 and the language server; each gap below then takes the option its own entry recommends where the
    rule leaves a choice.
    - Purpose and principles: locations: primary span start: (a) add to R-143 after its first sentence: "The primary
      span starts at the first byte of what the message is about: the unresolved or misused name, the operator's token,
      a call's callee, a declaration-level error's declared name, an import's `scope` word."; It is the reading every
      case in the section already took, it matches R-140's rendered example (the underline starts at the callee
      `entity_hael`), and it keeps locations exact for R-309 and the language server.
    - Purpose and principles: s01_compile_time_trap_in_constant: (a) the primary span is the trapping site, the
      innermost frame, with the stack as notes, innermost first, down to the constant; It matches R-121's rule that a
      decided check fails the build at its site (LANGUAGE_SPEC.md:2558-2560) and R-242's innermost-first frame order.
    - Purpose and principles: s01_tag_check_rejects_empty_command: (b) it runs from `pub` or `const` to the `;`, and
      each tag has its own span reached through `meta.tag_find`; A tag is a value with its own span, and the `const`
      start agrees with COMPILER_SPEC's declaration-relative positions. Then `Command.check` reports at the `const` line
      below `#Command.{ name = "" }`.
    - Purpose and principles: s01_named_argument_is_an_error: (c) a dedicated diagnostic at `amount` saying nya has no
      named arguments, with an options-struct help. It is the one cause the reader wrote, reported once by R-142, and it
      teaches R-063's rule.
    - Purpose and principles: s01_private_field_is_an_error: (a) on `private`, the word the reader added, with a help
      that removes it and cites R-028; R-309 asks that the primary span overlaps the mutated bytes, and the inserted
      word is those bytes.
    - Purpose and principles: s01_build_message_loop_reports_editor_file: (a) the whole file from byte 0, so the report
      lands at `file:1:1` even above `//!` comments; The span is the file's, and comments above the scope line belong to
      the file (R-122).
    - Declarations and blocks: statement-error-location: (a) the statement's first token (`continue` or `break`), the
      span covering the whole statement, and the label as a secondary span; The cases already take it (8:9, 8:13, 7:9),
      and it marks the one statement that has to change.
    - Declarations and blocks: R-221-space-before-index: (a) the primary span is the `[`, with a certain fix (R-141)
      that deletes the space, since a capture list with no block after it has no other reading; It points at the byte
      the reader got wrong and fixes it the way `nya format` writes an index.
    - Values and types: Diagnostic columns: (a) Add one sentence to R-140: "A primary span starts at the first byte of
      the token the error is about: the operator for an operator error, the value or argument for a conversion, the type
      name, the field or swizzle name, the `&` of an address-of, the `switch` keyword for coverage, as R-046 already
      says for its budget, the pattern of an unreachable arm, and the start of the place in a refused assignment." The
      cases then stand as written. It matches what the cases already assert and keeps R-145's renderings stable.
    - Values and types: R-041 diagnostic columns: (a) At the type argument, `Header` in `meta.size_of(Header)`, and at
      the index operator's `[` for `items[0]`. This follows the rule proposed under "Diagnostic columns" and "Trap
      sites" (an index is the operator `(_[_])`). It points at the type that has no size and at the operation that needs
      one, R-143. Cases s04_r041_link_sized_size_error (8:30) and s04_r041_link_sized_index_error (6:23) stand as
      written.
    - Values and types: R-212: column of `..` in a scope pattern: (a) At the `..` itself, the one token at fault. This
      follows the rule proposed under "Diagnostic columns". , which case s04_r212_scope_pattern_rest_error (12:20)
      already takes. Decide it together with "Diagnostic columns".
    - The core written as library: diagnostic columns convention: (a) LANGUAGE_SPEC's Diagnostics section states it: a
      diagnostic's primary span starts at the first byte of the token the error names (an operator's token, a call's
      callee, a declaration's declared name, a form's first word), and the cases keep their columns; , so the golden
      document fixes the behaviour and R-309's overlap still holds.
    - Structs, shapes and distinct types: Diagnostic columns of the section's errors: (a) Add to R-143: "The primary
      span of an error starts at the token its rule is about: the operator of an operator that does not resolve, the
      callee of a call, the argument of a misplaced argument, the declared name of a declaration-level error". It
      matches rustc, which R-140 uses as its yardstick: E0369 puts the primary span on the operator. It also matches the
      Purpose section, so all sections share one convention.
    - Names and declarations: Diagnostic primary spans (Names and declarations): the clause this section proposed: "An
      error's primary span starts at the first byte of the token at fault: the misused or unresolved name, the operator,
      a call's callee, the declared name of an error about a declaration, the later of two bindings of one name, the
      earlier one a secondary span, a forward declaration's name when it stands late or has no definition, the name of a
      definition no header line matches, and the first byte that does not lex." Principle: R-143, errors point at the
      code the reader wrote.
    - Functions: R-140/R-143 span placements (branch `;`, constant-literal capture, `?`/`!` in defer): (a) Add a rule to
      R-140: the primary span is the token the rule names. That is the `;` to delete, the captured name, and the
      operator, which matches the cases as written. It gives the golden document one exact column per error and agrees
      with R-141's certain edits, whose span is the text they change.
    - Functions: R-140/R-143 primary spans not fixed (missing return, bare value, `else 2`, equal `_` keys, non-trailing
      default, `tail`, missing case): (a) Adopt the cases' readings as a table in R-140: the body's closing brace for a
      missing return, the value for a bare value, the operand for `else 2`, the second declaration's `const` for equal
      `_` keys, the parameter's name for a bad default, the word `tail`, and the `switch` word for a missing case. ,
      stated as the general rule of (b) with this table as its examples. Decide it with the other primary-span items.
    - Arrays, slices and loops: error locations of this section's diagnostics: (a) state one rule in R-143: 'a
      diagnostic's primary span starts at the first byte of the smallest written expression or token the error names:
      the place written, the literal, the operator, the name after `break` or `continue`, the declared name of a
      declaration-level error'; the cases keep their columns; , the reading the cases already take (e.g. `main.nl:5:5`
      at `values` in `values[0] = 4;`). Give this the same answer as the Purpose and principles 'locations' gap.
    - Expressions and literals: s13_lex_leading_zero_error column: (a) the leading `0`, the byte that the rule "decimal
      without a leading `0` unless it is `0` itself" forbids (main.nl:4:21, as the case has it); The rule names the
      leading zero as what is wrong, and the message reads as a leading-zero error.
    - Expressions and literals: Columns of a missing type, a missing initializer and a second crash handler: (a) the
      declared name: 4:13, 4:9 and 12:7, as the cases have them, with the first handler as a secondary span; It matches
      the other declaration-level errors, which name the declared name (R-143, R-186's duplicate declaration naming
      both).
    - Expressions and literals: R-262 hex float without p, 0x1.8: (a) the whole token, from its first byte, as other
      errors "at the literal" do (`0` of `0x1.8`); It follows the at-the-literal rule the other literal errors use, and
      a certain fix can still insert `p0` at the end.
    - Methods and overloading: R-282: location of the error when both members of a mutability pair fit: (a) the start of
      the argument expression, `main.nl:9:23`, as the case stands; , the expression the fix, a typed `let`, replaces.
      Decide it together with the Operators section's anchor question, so one rule covers both.
    - Methods and overloading: R-282: location of a derivation ambiguity: (a) the root call, `main.nl:26:5`, with each
      diverging node as a secondary span, as the case stands; R-186's "at that use" names the expression being resolved,
      and secondary spans still show the reader where the choices split.
    - Operators: R-121/R-116 trap column at the operator token: (a) the first byte of the operator token (`/` in
      `total / parts`, prefix `-` in `-value`, `<<`), so the site is the operation whose check failed; It names exactly
      what failed, and every existing trap case (s15_integer_division_by_zero_traps 4:18, s15_negate_minimum_traps 4:12,
      s15_shift_by_width_traps 4:18) already reads it.
    - Operators: Diagnostic anchors of operator, declaration, group and import errors: (a) a rule in the Diagnostics
      section: an operator error starts at the operator token; a declaration-level error at the declared name; a
      chaining or unrelated-group error at the second operator; an import conflict at the second import's `scope` word;
      The declared name is what the reader looks for and what R-309's rename mutations touch, and the operator rules
      match what the cases already assume.
    - Types and their tools: Types and their tools: primary spans of errors in general: (a) : one rule in R-140. The
      primary span is the smallest construct as written that the message names: the operator of an operand join, the
      argument of a type mismatch, the declared name of a declaration-level error, the import's path string of an import
      error. It is one sentence, it matches R-143 and R-309, and the cases written so far already took that reading (the
      first byte of the offending expression, argument, field or declaration).
    - Types and their tools: R-057/R-130: span of the error for an ungranted @c_import: (a) : at the call of the
      imported function in the ungranted module (measure.nl:7:12 in s16_c_import_ungranted_library_error), by R-143. ,
      with the build.nl grant as a secondary span and a certain fix adding `"c/c"` (R-141). This follows the general
      primary-span rule.
    - Types and their tools: R-229: primary span of the @single error: (a) : the later import in a depth-first walk from
      the root in import-line order, with the earlier one as a secondary span (render.nl:3:17 in
      s16_scope_single_two_arguments_error). It matches how the reader meets the conflict and keeps both imports in the
      diagnostic.
    - Compile time: Locations: errors the spec does not place: (a) add to R-143: 'An error's primary span is the
      construct it names as written: an undefined name's span is the name, a mark's or tag's including its `@` or `#`;
      an error at a call is the callee; a field path error is the constant's declared name; an error found inside an
      instance is in the body, naming the instance; a form's error is the operand it rejects.' Meanwhile the cases keep
      the start of the offending token.
    - Compile time: Locations: where `target.span` starts: (a) at the `const` keyword, tags and marks being their own
      spans. A tag check then points at the declaration, and the tag's own span stays reachable for a fix.
    - Reflection and debugging: spans-named-token-and-statement-site: the clause this section proposed: "A diagnostic's
      location, its `--> file:line:column` and the start of its JSON span, is the first byte of its primary span.
    - Reflection and debugging: spans-at-the-attachment: (a) the attached path `HandlerFailed.exit_code`, from its first
      byte (6:7), the same as a declaration-level error at its declared name; The reader named the attachment by that
      path, and it matches the declared-name reading the other sections' declaration-level cases take.
    - Reflection and debugging: R-072-R-175-target-span-start: (a) at the declared name, `command_quit`, like the other
      declaration-level errors; , the same choice as 'at the attachment'. A failing `Command.check` then reports at the
      name the reader gave the command.
    - Extending the compiler: Location convention (declaration at declared name, call at callee's first token, file.span
      at 1:1, const-pointer write at the place's first token): the clause this section proposed: "A diagnostic's primary
      span starts at the first byte of the token its message is about. For an error about a declaration that is the
      declared name, and a `meta.Declaration`'s `.span` is that name too.
    - Extending the compiler: Unresolved member stands at the member name (s19_build_has_no_add_check at build.nl:8:11):
      the clause this section proposed: "A name, field, variant or member that does not resolve stands at that name, for
      a member the name after its `.`." This matches how rustc places E0599 and E0425.
    - Extending the compiler: R-255: meta.Code in a run time let, reported at the type or the value: (a) at the type
      annotation where one is written, otherwise at the initializer's first token; The reader wrote the wrong thing at
      the annotation, and when there is none, at the value, R-143. This also settles the case of the R-251 gap.
    - Extending the compiler: R-271: location of the std/check warning for a lazy operand spliced twice outside a loop:
      (a) at the template's second `$operand` splice, where the author fixes it by binding the operand once, with a note
      at the use; The warning is about the template's code, and R-144 asks for an explicit form that silences it, which
      only the template can write.
    - Memory: Diagnostic columns of meta.zero, meta.default and instantiation errors: (a) the start of the call
      expression, `meta` of `meta.zero(T)`, which the cases took, with a type error on an argument or index at that
      operand. It follows R-143's precedent of reporting at the call, and the Memory cases stand as written.
    - Systems: Format: diagnostic columns of the Systems errors: (a) Fix the cases' reading as the rule: an error about
      a mark at its `@`, about a mark's argument at the argument, about a body statement at that statement, about asm
      text at its string token, and about a grant at the module string. , stated once in R-143, so the golden document
      fixes behaviour. This is the same choice as the Purpose and principles locations gap and should be decided
      together with it.
    - Diagnostics: R-141: primary span of missing `;`, `mut`, field, type mismatch, untyped `.{ }`, unimported
      @implicit: (a) rustc's choices: a missing token is the empty span just past the previous token; a missing `mut` is
      the written place (`count` in `count = ...`) with the binding as a secondary span; a missing field is the
      literal's `.{` or `T.{`; a type mismatch is the expression whose type mismatches; an untyped `.{ }` is its `.{`;
      an unimported @implicit is the converted expression. , written as one rule in R-140 so the cases can state
      columns. Meanwhile the negative cases can use (c), since the format compares only the parts a line names.
    - Diagnostics: R-140: location of an unresolved variant `.nroth`: (a) at the name (`nroth`), as the field cases of
      this section take it (`hero.healht` at 8:17); Write it into R-140: `the primary span of a name, field, variant,
      overload or import that does not resolve is the name as written`.
    - Diagnostics: R-143: location of an exhaustiveness or initialization error and the breaking path: (a) as rustc
      does: exhaustiveness at the scrutinee, the missing values in the message; initialization at the read, with the
      path's branch (the `case` or `if` arm that skips the assignment) as a secondary span; A case can state the
      location only once this is in R-143. Meanwhile a case can list `- error` alone.
    - Diagnostics: R-143: location of a compile time error and form of the compile time call stack: (a) the innermost
      frame in code the reader wrote (the trapping line, or the `build.report` call), each outer frame a secondary span
      labelled as a call, up to the constant or use that started it, as rustc's const eval and Zig do; It keeps the
      stack as spans that -format json already carries, with no note text the designer must word.
    - Diagnostics: R-143: `if ... else if ...` used as a value without its final `else`: (a) the last `if`, where the
      fix (adding `else`) goes, as rustc reports the `if` with no `else`; Write it into R-061 or R-143:
      `a value if lacking its else is reported at the if that lacks it`.
    - Speed and hot reload: R-063 via R-016 function value called without a defaulted argument: (a) the start of the
      callee expression (`scale` in `scale(5)`); It matches the doc-wide convention proposed under Purpose and
      principles (the call's callee) and R-143's "code the reader wrote".
    - One program for every build: R-256 via R-198 misplaced or undefined forward declaration: (a) the declared name,
      `Entity` in `const Entity: type;`; It matches the reading the other declaration-level cases of the document take,
      and the name is what the message names.
    - Porting support: diagnostic anchors of operator, declaration, !, requires, capture and attachment errors: (a)
      State in R-140 that the primary span starts at the token the message names: the operator token, the declared name
      of a declaration-level error, the parameter's name for its default, the `!`, the instance's type name for a failed
      requires, the literal's `fn`, the called name for a missing attachment. It matches every column the s26 cases
      already state, and the Purpose and principles 'locations' gap asks the same question, so one decision closes both.
    - Effects and simulation: R-130/R-132 grant error spans (s27_grant_pure_module_reads_clock_error,
      s27_grant_pure_module_imports_file_error, s27_grant_pure_module_reaches_platform_transitively_error,
      s27_grant_module_imports_ungranted_platform_module_error, s27_grant_longest_path_wins_error,
      s27_grant_names_non_platform_module_error): (a) the primary span is the whole offending expression, and a case's
      location is its first byte: the `scope "..."` import expression, the table call `context.clock.now()`, the grant's
      string literal. It matches every case as written, keeps one rule for each kind of grant error, and puts the caret
      where the reader wrote the effect.
    - Effects and simulation: R-224 store into context.environment, and with on it (s27_environment_store_is_error): (a)
      the field is a read-only pointer, `*Environment`, so a store is R-047's store-through-read-only error with its
      span the assignment's target place `context.environment.arguments`; `with context.environment = &other` replaces
      the pointer for a block, and only `testing.main` and the runner use it. It reuses R-047's existing error, puts the
      caret at the start of the statement as the case assumes, and gives `testing.main` the `with` it needs.
    - Effects and simulation: R-130 std/os/* reach error span
      (s27_grant_std_os_reachable_only_from_platform_modules_error): (a) the import's `scope "std/os/none"` expression,
      its first byte as the location; , decided together with the other grant-error spans, so one sentence in R-130
      covers all of them.
    - Proofs, dropped: R-154/R-236/R-240 span of an operator-level compile error (`..` over a predicated type, a bare
      `or` in a clause): (a) the operator token: `..` at 8:27 in s29_range_over_predicated_is_error and `or` at 3:46 in
      s29_clause_bare_or_is_error, as the trap rule does. It matches the trap line's rule. It is also unique per site,
      which the trap rule's 'Rejected' line demands (ps.md:3979), and it overlaps the token a mutation would change,
      R-309.
    - Proofs, dropped: R-154 span of a predicate over a `*mut` base: (b) the `*mut` view inside the base at 3:34, with a
      secondary span on `requires`. R-309 (ls.md:4878-4882) scores a diagnostic by whether its primary span overlaps the
      mutated bytes. Changing `*u8` to `*mut u8` is a 'changed type' mutation, and only (b) overlaps it.
    - Proofs, dropped: R-154/R-044 span of a cross-module conversion into a plain distinct type: (b) the `.` of `.(` at
      7:24, the same byte as the trap column if the `T.(x)` trap question is answered (a). , decided together with the
      `T.(x)` trap column.
    - Engineering support: R-202 Atomic wider than lock-free CAS, misaligned Atomic field: (b) these two stay Rust tests
      per target, with no golden case. The golden runner uses one host target, and the error's location is the
      cross-section span question anyway.
    - Shaders: R-091: location and message of the error at the entry: (a) the entry's declared name (column 7), with
      each step of the path as a secondary span at its call and a note listing `entry -> helper -> construct`; It is
      what the cases already use, and it matches the section-wide reading of declaration-level errors.
    - Shaders: R-093: location of gpu.pipeline's mismatch error: (a) the call's first byte (column 24 in the cases),
      with the vertex output field and the fragment input field as secondary spans; , as the cases already assume: the
      call is the code the reader wrote, and the fields show as secondary spans. The message text is designer-owned too.
    - Every kind of program: R-175: span of meta.Declaration.span; location of the R-064 `_` errors: (a)
      meta.Declaration.span covers the declaration from its first keyword (`pub` or `const`) to its `;`, excluding tags
      and doc lines; the compiler's R-064 errors use the declared name like every other declaration-level error, so `_`
      is at column 7 (s32_unnamed_equal_keys_fail 17:7, s32_unnamed_without_tag_fails 5:7), and the tag-check cases stay
      at column 1; A library check can underline the whole declaration, and compiler declaration errors stay consistent
      across sections.
  - Language and library rules the specs leave open, 54 gaps. Each gap below is a rule no requirement states and no
    principle fixes uniquely. Options: (a) adopt each gap's recommendation, below, as requirement text in one dated
    decision; (b) the designer decides each; (c) the cases leave the behaviour out until decided. Recommendation: (a),
    reviewed as one list.
    - Purpose and principles: s01_program_writes_its_own_control_form: (a) the check exempts an operator pattern's
      condition operand, since branching on it is what a control form is; It keeps std's `if` and a program's own
      control form in one shape ("a core that writes the rest") with no allowlist entry.
    - Purpose and principles: s01_fault_injection: (b) a weight is a per-mille probability per crossing, so weight 1000
      always fires; A golden case can then write an always-firing fault (`weight = 1000`) and derive its outcome by
      hand, and the spec example's `weight = 1` reads as a rare fault.
    - Modules, scopes and packages: R-306 file names holding `.` or `-` cannot be stated: (a) narrow R-306 for `.nl` and
      `.ni` files, and for directories holding one, to identifier-shaped names, `[a-z_][a-z0-9_]*`, keeping `.` and `-`
      for `.nc` files and C sources, which have no scope line; Each name then has one spelling, a search for the name
      finds the file, R-238, and no mapping rule exists.
    - Modules, scopes and packages: R-238 what `meta.declarations(s)` counts: (b) what the calling site may name: every
      declaration from inside the scope and its nested scopes, only `pub` ones elsewhere, import constants counted under
      the same rule; It keeps R-238's visibility rule, "visible only inside the scope that declares it and the scopes
      nested in it", for reflection too.
    - Modules, scopes and packages: R-133 vs R-028 field access to an `@opaque` struct from another module: (a) no:
      outside its declaring scope and the scopes nested in it, an `@opaque` struct has no reachable fields, so no field
      access, no struct literal and no field pattern, and R-028 gains "except outside the declaring scope of an
      `@opaque` struct"; Under (b), code outside the module depends on the layout that R-133 says is not exported, so
      making the struct transparent later would not be "adding that contract".
    - Modules, scopes and packages: R-124 one unused name of a scope pattern: (a) yes: each unused name of a pattern is
      R-124's error at that name, with a `certain` fix deleting it, or the whole line when no name is used; Under (b), a
      directory pattern with an unused module keeps a false edge, against R-124's "only real edges", and one rule then
      covers both kinds of pattern.
    - Declarations and blocks: R-066-empty-capture-list: (a) allowed for a block, seeing only constants, and moving to a
      parameterless function; `fn[]` is still written `fn`; The empty list has its own meaning on a block, which R-221's
      rule for functions does not have. R-221 would get the clause "except a block's, where `[]` lists no locals".
    - Declarations and blocks: R-284-labelled-block-value-ending-in-break: (b) accepted: a block that a `noreturn`
      statement ends (`break`, `return`, `continue`, a call to a function returning `noreturn`) needs no trailing value,
      as R-050 already lets a function body ended by a `noreturn` call skip `return`; It is the rule R-050 applies to
      function bodies, and R-060 already ends a path at `noreturn`.
    - Declarations and blocks: R-284-function-ending-in-endless-loop: (a) no: any final statement of type `noreturn`
      ends the body, the loop included; The end of the body is unreachable either way, and (b) forces dead code. R-050
      would read "a body whose end a `noreturn` call or statement ends".
    - Values and types: R-046: coverage budget: (a) 10,000,000 rows, rustc's default pattern complexity limit, as a row
      of `benches/budgets.toml`, with the message "`switch` needs more than 10000000 coverage rows". , recorded in
      budgets.toml with a dated Decisions entry, the message text to be confirmed by the designer. A golden case then
      builds a generated table past the budget.
    - The core written as library: R-253 case _ over an error union: (a) yes: over an error union every variant is
      named, and `case _` is an error at the `case`, so a new variant forces each switch to decide; an arm
      `.error(failure)` over a `Result` still binds the whole union (LS.md:1018); The sentence would be redundant
      otherwise, and it keeps a module's error contract checked at each handler. Under (a) the case is below; its column
      follows the primary-span question.
    - Structs, shapes and distinct types: R-223: is `<` of `Ordered.total(f32)` the inherited IEEE `f32.(_ < _)` or
      `Ordered`'s default from the total `compare`: (a) `Ordered.total(T)` attaches its own `(_ < _)`, `(_ <= _)`,
      `(_ > _)` and `(_ >= _)` from `total_order` beside `(_ == _)`. It keeps R-033's rule that a distinct carrying a
      new order attaches what is consistent with it, and makes no general change.
    - Structs, shapes and distinct types: R-237: an own `(_ == _)` with neither a `hash` nor `@not(Hashable)`: (a) An
      error at the `(_ == _)` attachment naming the type, whose certain fix offers both forms, R-141. Passing such a
      type to `requires T: Hashable` is then a second, separate error. The sentence names exactly two forms the scope
      writes, and nya makes such a choice explicit rather than silent. The rejected reviewer case then lists two
      diagnostics.
    - Structs, shapes and distinct types: R-199, R-310: do untyped literals type an `f16` or `f16x4`: (a) `f16` is a
      float type for literals and constants only: `std/core` attaches `FloatLiteral` and `IntegerLiteral` to it, so
      `let half: f16x4 = .{ 0.5, 0.5, 0.5, 0.5 };` compiles, and the `Float` row reads "every float type but `f16`". A
      storage type still needs constants, and the narrowing is checked exactly at compile time through `.inexact`,
      R-310.
    - The requires clause: requires: writes through *mut inside the callee: (a) every statement or outermost bare block
      that writes into the struct is checked at its end, in any frame, the callee included. It matches the Decisions
      wording 'Struct clauses are checked at the end of each writing statement' (PROJECT_SPEC.md:1620), and the bare
      block stays the one explicit way to defer a check.
    - Sharing between threads: R-333 load with .release, store with .acquire or .acquire_release: (a) A compile error at
      the ordering argument, since the ordering is always a constant enum literal. It needs a message text from the
      designer, for example "`load` takes `.relaxed`, `.acquire` or `.sequential`".
    - Sharing between threads: R-202 overflow of Atomic add or subtract: (a) It wraps, documented as the one wrapping
      arithmetic outside `math.*_wrap`. , since R-202 says each operation is an intrinsic and every target's lock-free
      add wraps. A run case can then store `u8` 250, add 10 and print 4.
    - Sharing between threads: R-235/R-318 a second destroy of a Mutex through a copy: (a) A finding of the leak
      checker's family, "double release" with both stacks, that fails the test (exit 1) in test and fuzz builds and
      traps with kind `memory` in debug. , extending R-318's three kinds with a fourth, which needs the finding's text
      from the designer.
    - Names and declarations: R-210 case convention breaches: (a) a `std/check` check, R-246, reports it as an error
      with a `certain` fix that writes the conventional case. This matches how R-238 (LANGUAGE_SPEC.md:235-237) treats a
      stated scope name that differs from the file name. R-210 says "so the case shows what the name holds", and that is
      only true if the rule is enforced. A library check keeps the rule out of the compiler, as R-238's name check does.
    - Names and declarations: R-210 let mut initialized from an untyped const: (a) any untyped initializer in R-261's
      sense needs a stated type: literals, folded literal expressions, negated literals and untyped constants. R-210's
      stated reason, "so a counter never becomes an `s32` by default", applies equally to an untyped constant. The
      section's cases for `2 + 3` and `-1` already take the broad reading.
    - Names and declarations: R-256/R-086 the declaration form in a .ni file: (a) `scope "vendor/c/physics"` resolves
      the stem to the one file of `.nl` or `.ni` there, which is unique because R-086 forbids a `.ni` beside an `.nl`; ,
      since R-021 and R-026 keep paths without extensions.
    - Functions: R-390 slicing a `Slice` parameter in a tail call: (b) Only slicing storage held in the caller's frame
      fails: a by-value array local or parameter. Slicing a value of type `Slice` or a pointer is allowed, decided from
      the operand's type, which the check knows without flow analysis. Change R-390's 'slices one' to 'slices an array
      the frame holds'.
    - Functions: R-050 body ending in a `loop` without `break`: (a) Any expression of type `noreturn` ends its path: a
      call, a `loop` without `break`, and `return`, `break` and `continue`. Change R-050's exception to 'a `noreturn`
      expression'. It is the same rule the checker already applies to `return` and `break`, and an event loop then needs
      no dead code.
    - Arrays, slices and loops: R-217 laziness: take's pulls, find/any short-circuit: (a) `take(n)` pulls exactly `n`
      and never asks for the n+1th; `take_while` pulls one past the last kept entry; `find`, `any`, `position` stop at
      the first match, `all` at the first failure; It is what the hand-written loop does, and R-217's 'same code'
      promise makes it observable through a counting `map`. Add the sentence to R-217 after 'Nothing runs until a
      consumer or a `for` pulls'.
    - Expressions and literals: R-262 float bound's exponent base: (a) binary: a nonzero value's magnitude lies within
      2^-100000 to 2^100000, like the integer bound counted in bits; It matches the 65,536-bit integer bound and the
      binary float types the value lands in.
    - Expressions and literals: R-115 b8 into b1: (a) implicitly, since it keeps every value, R-031's definition of
      widening, so `flags.visible = is_visible;` holds; Without it every `b1` field written from a parameter needs a
      conversion.
    - Methods and overloading: R-186: compile time literal function never overloaded, no mark: (a) a literal use
      `name"..."` of a name with more than one declaration is an error at that use, and the declarations stand: reword
      R-186's sentence to "a name used as a compile time literal must have one declaration"; It follows R-186's general
      rule, needs no mark, and macros keep their declaration-time error since R-255 marks them by return type.
    - Operators: R-116 math.div_exact on an inexact quotient: (a) it traps with kind `division`; It is a division whose
      precondition failed, in the same kind as division by zero, and it matches `shl_exact`'s trap-on-loss without
      abusing `overflow`.
    - Operators: R-268 for over a let mut local array yields *mut bindings: (a) arrays and `DynamicArray` attach `walk`
      over both, and a mut place picks the `*mut` one, so the body may write `cell.* = 0`; It follows R-194's sentence
      and the receiver rule, and it makes R-268's place clause observable.
    - Types and their tools: R-330: offsets under @layout(.packed): (a) : a stable sort by alignment, largest first,
      declaration order among equals, with b1 fields packed into one word placed as a field of that word's alignment. ,
      stated in R-330 so that meta.type_info's offsets are fixed and a case can check them.
    - Compile time: R-080: the step budget's value: (a) a fixed number stated in R-080, such as 10^9 steps per top level
      evaluation. A fixed value keeps 'fails at the same point cold, warm and in `nya lsp`' testable, and
      s17_step_budget_exceeded stands under any value below 10^12.
    - Reflection and debugging: R-072-R-175-tagged-order: (a) sorted by each target's stable symbol, R-025, so moving a
      declaration within or between files leaves the order unchanged, matching 'declarations have no order'
      (docs/LANGUAGE_SPEC.md:5013-5018) and R-064's identity that survives a move; Order then never depends on where a
      declaration stands, and dispatch tables and generated docs are stable.
    - Extending the compiler: R-260: how a constructed scope carries a tagged declaration (stale meta.tagged set error):
      (b) `build.add_scope` also accepts a `scope { ... }` written in `build.nl`, R-238, whose declarations carry tags
      written in source; It adds no syntax, `scope { }` already stands wherever a constant may, and the tag stays
      visible in source.
    - Memory: R-188 quarantine of an arena's own capacity: (a) Yes. In debug, `test` and `fuzz`, the bytes given back by
      `scope_end` and `reset` stay poisoned for `Q`, and the arena refills from fresh address space reserved beyond
      `capacity_bytes`, which counts live bytes only. It keeps R-188's trap, and the reuse cases need no
      `-mode release`.
    - Systems: R-305 wasm64-web program stdout reaching the runner: (a) Add `std/terminal` to R-285's web list, writing
      to the browser console. The headless runner relays console lines as `output` events on stdout and stderr, so a
      case like s21_aggregate_copy_runs with `-target wasm64-web` runs and prints. It changes R-285's closed list, so it
      is the designer's call, and it lets the nya-defined memcpy and memset of R-305 have a run case on web.
    - Diagnostics: R-140, R-238: empty file: (a) N0001 only, at 1:1: `nya check` of a file never requires `main`, since
      a library file has none, and a missing `main` is an error of `build` and `run`; It needs a sentence in R-238 or
      R-008, and then the case is `- error N0001 main.nl:1:1` with exit 1.
    - Effects and simulation: R-132 vendored package grant path and case setup: (a) a grant path that is a git import
      path, R-286, without `@`, names that package and the modules under it, as `grant_requests` does. The grant form
      follows `grant_requests`, and the runner change keeps the cases inside the existing format.
    - Effects and simulation: R-224 weighted platform fault frequency: (a) each crossing that a fault kind applies to
      draws once against a faultless entry of fixed weight 1000, so weight w fires w/(1000+Σw) of the time. It needs no
      new name, keeps the example meaningful as "survives" under rare faults, and gives a case a fixed expectation per
      seed.
    - Effects and simulation: R-264 run.step origin: (a) from 0, so the steps of a run are `0..options.step_count`, the
      half-open range of R-236, and faults stop at step `step_count - heal_steps`. Steps are indices of a range, and the
      heal window is then `step >= step_count - heal_steps` with no off-by-one. The existing heal-window case holds
      either way and needs no change.
    - Effects and simulation: R-135 direct call of an #invariant function: (a) a compile error, emitted by `std/test`'s
      `@check`, R-246, at the call. It reads R-135's sentence as a rule and keeps invariants reached only from the test
      and debug roots (R-248).
    - Tests, fuzzing and benchmarks: R-166 default number of cases: (a) 100, Hypothesis's default, whose design R-166
      follows. Cases whose finding depends on the count keep fixing `cases`, as they do now.
    - Tests, fuzzing and benchmarks: R-207 #traps without #test: (a) `std/test`'s traps tag attaches a `check`, R-175,
      that makes `#traps` without `#test` a compile error naming the rule. R-175's purpose is that 'a misused tag is a
      compile error naming the rule' (5910-5911), and a forgotten `#test` would otherwise drop the test silently.
    - Tests, fuzzing and benchmarks: R-167 build.nl threshold syntax and default threshold: (a)
      `build.bench(.{ threshold = 0.05 })`, a relative rise of the median past the previous median plus spread, 5
      percent by default. The regression case then needs the stateful-steps decision of the R-009 state-across-runs gap.
    - Engineering support: R-317 flushing standard output when a trap ends the process: (a) the capture writes the
      unflushed stdout buffer with a raw `write` before the trap line, so output printed before a trap is never lost; It
      needs no lock, since the buffer is preallocated, and a reader seeing the trap line without the output printed just
      before it would be misled.
    - Engineering support: R-372 sin, cos and tan bounds: (a) state in R-372 that each is within 1 ULP over its whole
      domain and exact at 0 (`sin(0) = 0`, `cos(0) = 1`, `tan(0) = 0`, signs of zero kept). One `libm` makes the values
      deterministic anyway (R-042), and a stated bound lets the golden document test them.
    - Shaders: R-090: ULP bounds stated per operation elsewhere: (a) adopt the Vulkan spec's table "Precision and
      Operation of SPIR-V Instructions" as the bounds, copied per operation into COMPILER_SPEC beside the GPU backend;
      It is what a conforming device already guarantees, so the gate cannot fail on a correct driver. Either way, the
      golden document cannot test it, since it has no device.
    - Shaders: R-090: compute entry, @gpu.workgroup(n) and @gpu.invocation: (a) `@gpu.workgroup(64)` on the entry, on
      the line beside `@shader(.compute)`, giving the workgroup size; `@gpu.invocation` on a `u32x3` parameter, the
      global invocation id, which the CPU run takes as an argument (R-095); the builtins are exactly SPIR-V's; It
      matches the open question's first option, and every mark keeps one job (R-073).
    - Shaders: R-091: CPU run of a storage Slice parameter (u64 against u32 count): (a) an ordinary host `Slice(*T)`,
      narrowed at the call with a `bounds` trap when its count exceeds `u32.maximum`; Host code and shader share one
      declaration (R-092), and the narrowing is a checked conversion like every other one.
    - Shaders: R-092: unmarked nested struct field inside a layout-marked struct: (a) an error at the field: a
      struct-typed field of a struct marked `@gpu.layout(x)` must itself be marked `@gpu.layout(x)`; It keeps "host code
      and shader share one declaration" without two layouts of one type.
    - Shaders: R-095: function reached from an entry and also called from host code: (a) it compiles twice: under
      R-095's rules inside the entry's runs, and under R-032 and R-042 at host calls, so `a + b` there traps; Host code
      keeps R-032's traps, and the entry's CPU run still equals its GPU run.
    - Every kind of program: R-171: meta.Field(T) of a struct with no fields: (a) valid: meta.Field of a struct with no
      fields is an enum with no values, of size 0, meta.values of it is empty, and a switch over it needs no arm, as for
      `union {}`; Generic code over any struct should not fail on a fieldless one, and it parallels R-060.
    - Every kind of program: R-177: an .nc file holding a scope line or a non-literal value: (a) reading fails with
      serde's error (its `syntax` variant if the previous question takes (a)); the compiler reads an .nc file only
      through file.embed, so the failure surfaces as the Result or the `!` failure; It needs no new compiler pass. A run
      case can then embed a file whose first line is `scope window;` and one whose value is `400 * 2`, and print that
      each is `.error(_)`.
    - Every kind of program: R-178: -completions: (a) `-completions <shell>` takes a value of an enum { bash, zsh,
      nushell }, in the `-name value` form, and prints that shell's script; any other word is a usage error, exit 64; It
      is the one flag form R-178 has, and it keeps the output one script.
    - Every kind of program: R-178: duplicate names failing the build; location of the reserved-name error: (a) a
      duplicate is two fields whose #cli.Flag.{ environment } name the same variable, an error at the second tag;
      reserved names are `help` and `completions` (R-178's own flags), an error at the field name by R-143; It needs no
      new name, and it keeps the case s32_cli_reserved_name_fails_build at main.nl:7:5 as written.
  - What a `nya` command prints, writes and exits with, 34 gaps. R-001's table and the commands' requirements fix what a
    command does but often not its output's text, event fields, file names or exit code, which a command case compares.
    Options: (a) take each gap's recommendation, below, into R-001, R-336 or the command's requirement in one dated
    decision; (b) the designer states each output; (c) command cases compare the exit code and the artifacts only,
    leaving stdout and stderr out. Recommendation: (a), with (c) for a case meanwhile, since the format compares only
    the sections a case names.
    - Purpose and principles: s01_single_file_target_none: (a) exit 2, a usage error naming the missing `build.nl`, like
      a target pair that does not exist; The file itself is not wrong, the command asks for what one file cannot state,
      and R-337 already puts "a target pair that does not exist" there.
    - Declarations and blocks: R-066-move-into-function-action: (c) as (a), plus a run case that pairs a capture block
      with the named function it moves to, the `mut` capture as a `*mut` parameter, both printing the same output. It
      tests the equivalence the rename relies on without a new format kind or a fixed action text.
    - The core written as library: R-034 nya fix rewriting if let to or: (a) std/core's check reports it as a warning
      with the certain edit at the `if`, so `nya check` lists it and `nya fix` applies it; , cased as below. The same
      holds for R-064's `let _ :=` rewrite.
    - Structs, shapes and distinct types: R-223: text of `nya check`'s listing of types meeting two shapes that default
      one name: (a) a `note` diagnostic for each such type, with a fixed message
      `<type> meets <ShapeA> and <ShapeB>, which both default <name>`, the two defaults as secondary spans, and no
      effect on the exit code; It is a fact about the program, not a fault, so it must not fail `+strict`. It stays
      inside R-140's diagnostic event under `-format json`, so a golden command case can compare it.
    - The requires clause: requires: sim.run report of a stored-pointer write: (a) the failure is recorded as `run.fail`
      would record it, its message the failed entry as R-240's trap names it, with seed and step. A state that breaks
      its clause makes later steps noise, and R-240's 'the simulation reports the seed that reached it' asks for the
      first failure.
    - Sharing between threads: R-333 deadlock finding: stream and form of the finding and its stacks: (a) under
      `-format json` they go in the failing `test` event as a `finding` field holding its name and a stacks array; under
      human and short they go to stderr as a line `<test symbol>: deadlock` followed by indented stack frames in R-242's
      frame form. It keeps R-336's rule of one event per outcome, and a golden case can then compare stdout and stderr
      exactly.
    - Sharing between threads: R-297/R-337 text and stream of race, leak and no-progress findings: (a) One schema for
      every finding: in json a `finding` object on the failing `test` event with `kind`, `message`, `stacks` and `seed`;
      in short one line `file:line:column: error[<kind>]: <message>` per finding on stderr, with each stack frame an
      indented `note:` line. , in line with R-336's "one module renders the three forms from one schema". The designer
      then states each message text, for example "data race on `<place>`".
    - Functions: R-216/R-340 output of `nya query holes`: (a) Add a JSON event `hole` with the fields `id`, `type`,
      `scope` (a list of `{name, type}`), `predicates`, `tests` and `span`, plus a human form of one block per hole
      headed by its id. Agents consume this output, and it needs exact names. Then case the list, and that
      `unimplemented` is left out of it.
    - Functions: R-054/R-390 stack depth report text: (a) Under `-format json`, a `stack` event `{entry, bytes, frames}`
      per thread entry, or `{entry, unbounded: [symbols]}`. In human form, one line per entry:
      `stack: <entry> <bytes> bytes`. R-390's 'counts it as one frame' can then be tested, and a successful
      `-mode release` case can compare stdout.
    - Methods and overloading: R-222: `nya check` lists every attachment of a type: (c) reword R-222 so the listing is
      `nya query symbols <Type>.`, every attachment being a symbol, with no new command. It adds no public syntax and
      reuses a P2 query. A command case can then compare stdout once R-340's symbol output is fixed.
    - Types and their tools: R-227: nya bind output, c.callback's module, foreign-thread template API, meta.c_union_read
      over a bound library: (b) : bind writes to `vendor/<header stem>.ni`, and the skips go to stderr as `warning`
      diagnostics. Option (c): keep the .ni text open and test bind only through a program that imports the result. for
      the skip report, since diagnostics already have a JSON form under R-336, and (a) for the names.
    - Types and their tools: R-304: nya bind per-target .ni selection and macro binding: (a) : `<stem>.ni` holds the
      majority binding and one `<stem>.<arch>-<os>.ni` for each target that differs. A program imports `scope "sdl"`,
      which resolves to the file matching build.target. , which is what the example shows. A case can then list
      artifacts, the file names only.
    - Compile time: R-085: output of `nya explain +instances`: (a) one JSON event per generic function,
      `{"event":"instances","symbol","instances","bodies"}`, a line per function in human form, sorted by symbol. It
      makes s17_instances_split_by_attachment checkable by count.
    - Compile time: R-376: law run events and `nya check`'s untested listing: (a) each law is a `test` event named
      `<Shape>.<law>(<member>)`, and an untested membership is a warning diagnostic carrying the `observe` edit (R-141).
      A fix needs a diagnostic to carry it.
    - Reflection and debugging: R-162-debug-info-artifact: (a) `out/bin/<name>.debug` on ELF targets, linked by
      `.gnu_debuglink`, and `out/bin/<name>.pdb` on Windows, with a `build` case listing them under `artifacts:`, plus a
      `command` case `nya crash <report>` naming a local; It is the convention gdb and lldb find without flags, and
      `nya build -mode release` can then compare `| out/bin/main` and `| out/bin/main.debug`.
    - Memory: R-188 leak or double free in a run: (a) A double free is an AddressSanitizer finding and traps with kind
      `memory`, exit 101, R-121. A leak found at shutdown prints its report to standard error and leaves the program's
      exit status unchanged, since `nya run` exits with the program's own code (R-337). It reuses the trap of R-121 for
      the one finding ASan makes, and it keeps R-242's exit codes the program's own. The report's text stays the
      designer's, and cases leave `stderr:` out.
    - Systems: R-180 checker treats a naked function as opaque: (a) Add a `query` event kind to R-336 carrying the
      answer, and add a golden case `nya query callees main.spin_hint -format json` that expects no callees. R-340
      already promises R-336's forms, so only the event name and a runner section are missing, and it serves every query
      case.
    - The nya command: R-288-single-file-none-exit-code: (a) a usage error: exit 2, the message on standard error, no
      diagnostic event, since it is decided from the command line and the path kind before any source is read; Under it,
      the Purpose-section case that lists severity only changes to `exit: 2` with no diagnostics section.
    - The nya command: R-288-web-and-windows-output-paths: (a) Windows `out/bin/game.exe`; web, one directory per
      executable, `out/bin/game/index.html`, `out/bin/game/game.js` and `out/bin/game/game.wasm`, so two web executables
      never share an `index.html`; Windows finds executables by `.exe`, and a per-executable directory is what the
      runner serves as the page root.
    - The nya command: R-134-profiler-span-names-and-files: (a) a function span's name is its stable symbol, R-025, e.g.
      `main.square(u64) -> u64`, an `@trace("sum")` block's name is its string, and `profile` writes
      `out/profile/<executable>.perfetto-trace` and `out/profile/<executable>.svg`; The stable symbol is unique across
      overloads and is the name every other tool prints, R-340.
    - The nya command: R-001-only-and-match-together: (a) flags the table joins with `|` are one choice, and giving both
      is a usage error, exit 2, R-337; this also covers `fuzz -duration d | -runs n` and
      `explain <code> | +list | +instances`; , stated once for every `|` in the table. It keeps selection one form, as
      R-001 says.
    - The nya command: nya-run-default-mode: (a) `debug` for build, run, watch and debug, and the command's own mode for
      test, fuzz and bench (`test`, `fuzz`, `bench`), stated in R-134; debug is the ORC lazy path R-002 and R-014
      describe for `nya run`, and each test-like command already names its mode.
    - The nya command: explain-instances: (b) move it to `nya query instances <symbol>`, R-340. It is a question about
      the checked program, which is what `nya query` is for, and it frees `explain` to be diagnostics only.
    - Speed and hot reload: R-014/R-288 single-file executable name: (a) the root file's stem, so `main.nl` gives
      `out/bin/main` (`.exe` on windows); It needs no configuration, which R-143's single-file promise
      (docs/LANGUAGE_SPEC.md:143) asks for, and a build.nl name takes its place for projects.
    - One program for every build: R-197 via R-081 nya check +all_targets over a single file: (a) skip them, printing
      each skipped pair and why, as capability-dependent tests are skipped only where the table says so, the skip
      printed (PROJECT_SPEC.md:435); It keeps the single-file program checkable on every pair it can build, and the skip
      stays visible.
    - Effects and simulation: R-339 sim.replay steps format and out/sim file name: (a) each step is
      `.{ name = "send", draws = .{ 3, 17 } }`, the action or fault name and the values drawn in order, written to
      `out/sim/<test stable symbol>-<seed hex>.nl`. R-339 says the replay "survives a change of the weights", which
      needs names and drawn values, not raw choices. The file name ties to R-338's `artifact` and `repro`.
    - Effects and simulation: R-341 trust section text and json keys: (a) `trust` is an object keyed by kind in snake
      case, `holes`, `limit_none`, `clauses_off`, `traps_tests`, `allowlisted_checks`, `grants`, `c_imports`,
      `trusted_pure`, `bench_thresholds`, each a count, with `risen: [keys]`; human prints
      `trust: 2 grants, 1 c_import (unchanged)` on one line and one line per kind when one rose. Cases can then compare
      it by key, and the keys follow the requirement ids' own terms.
    - Tests, fuzzing and benchmarks: R-338 repro seed, crash hash and event layout: (b) The seed, the hash and the event
      layout stay open, and cases run only the repro command form, as now. now, since it needs no format change. Take
      (a) when the P7 runner's derived-seed rule is written, so that `repro` becomes a compared field.
    - Tests, fuzzing and benchmarks: R-009 -only naming no test: (a) exit 2, a usage error listing the closest test
      symbols as R-140's candidate list does. It is the analogue of a bad path, and it keeps a stale `repro` from
      passing silently.
    - Tests, fuzzing and benchmarks: R-166 shrunk #test text and corpus entry layout: (c) Both stay open and no golden
      case compares them. for the golden document now, since the format leaves stdout uncompared. Fix (a) when the P7
      runner lands, so R-338's `artifact` gains a compared form.
    - Tests, fuzzing and benchmarks: R-323 surviving mutant exit and module choice: (a) A survivor exits 1, as a failed
      test does under R-337, and the module is the `[path]` argument or `-only <scope symbol>`. , with `-only` naming
      the module, since R-001 makes `-only` the one selection form. The case waits for P9.
    - Proofs, dropped: R-134/R-002 default mode of `nya run`: (a) `debug` for `run`, `build` and `watch`, as Cargo does.
      R-121 makes `debug` ignore `checks = .off`, so the checks a reader expects stay on in the default run.
    - Engineering support: R-202 litmus suite under nya test of std/atomic: (b) keep the suite in
      tests/requirements.toml for R-202, run by `./ci`, with no golden case. The suite tests std's implementation over
      seed budgets, not a user program's outcome, and the command line form for a std module is not specified.
    - Shaders: R-094: gpu.dxil without DXC, exit code and location: (b) the same diagnostic at the call, with `nya`
      exiting 3 because the environment failed (a missing tool, like a missing runner); , with the simulated platform
      stated to have no DXC, so a golden case can pin it. The message text naming DXC is designer-owned.
  - Public syntax the specs leave open, 29 gaps. Each gap below needs a written form the specs do not give, and a public
    syntax is the designer's alone. Options: (a) adopt each gap's recommended form, below, in one dated decision; (b)
    the designer decides each form; (c) the forms stay out of the document until decided. Recommendation: (a). Each
    recommendation reuses a form the specs already have and adds no keyword.
    - Modules, scopes and packages: R-238 `///` doc comment above the scope line: (a) a compile error with a `certain`
      fix rewriting `///` to `//!`, R-141; One form per meaning, and R-238's "only" already excludes `///`; the fix
      keeps the text.
    - Declarations and blocks: R-284-core-loop-label-syntax: (a) `loop:name { ... }`, the `keyword:name` shape of every
      other label; It follows the one-shape principle (LANGUAGE_SPEC.md:84), and the templates of R-230 then expand to a
      written form. It would allow a case where `break outer 1;` on `loop:outer` is an error.
    - Declarations and blocks: R-241-empty-operand-list: (a) left out when empty, as a function's capture list is; It is
      the one shape R-221 gives bracket lists, and a block with no operands and no clobbers is rare enough that the
      shorter form costs no clarity.
    - Inline assembly: inout: (c) `inout total: u64 = rax = expression`: the input can be any value expression, as `in`
      operands take (see case s09_in_operand_expression_runs), and the result joins the block's value. , or (a) if a
      second `=` reads badly. Both keep the block's value as its only output channel, which fits the opaque checker of
      R-241/R-180.
    - Inline assembly: empty operand list: (a) the list is left out when empty: `asm(.x86_64) { "pause" }`; `[]` is then
      an error whose `certain` fix (R-141) deletes it. It is R-221's rule for every other `[]` list, and it gives one
      way to write the block. (c) adds a second spelling, which `nya fmt` would then have to normalize.
    - Inline assembly: x86_64 operand syntax in the text: (a) Intel syntax, with no `%` sigils and the destination first
      (LLVM's `inteldialect` on the inline asm). The operand list already names bare registers (`eax`, `rcx`), so the
      text names them the same way.
    - Inline assembly: @naked: (a) the block is checked and left out together with the whole function. A call to it that
      the exact call graph reaches (R-053, R-197) on this target is an error at the call, naming the block's
      architecture. It keeps R-197's 'no conditional compilation', since a program holding an x86_64 vector entry still
      checks for aarch64. Under (b) such a program could not be written for two architectures at all.
    - Inline assembly: same register in and out: (b) an error, with a `certain` fix (R-141) that rewrites the pair as
      one `inout` operand. `inout` already says it, so the error gives one form per meaning and keeps R-241's 'nothing
      is guessed'. It depends on the `inout` form decided above.
    - Names and declarations: R-256 header line for a pub definition: (a) the header line carries `pub` exactly when the
      definition does, and a difference is the unmatched-definition error of R-256 with a `certain` fix. R-256 says the
      list is there to be read, "the way a C header opens with what a file provides" (LANGUAGE_SPEC.md:1577), and what a
      scope provides is its `pub` declarations.
    - Names and declarations: R-122 //! anywhere but above the scope line: (a) a compile error with a `certain` fix
      moving the line above the scope line, matching R-238's treatment of misplaced lines around the scope line (a
      compile error whose fix edits the text, R-141). `nya doc` would otherwise drop file documentation silently, and
      the scope line's neighbourhood already has fixed rules with fixes.
    - Functions: R-216 todo as a whole function body: (a) Read 'a whole function body' as `{ return todo; }` and change
      R-216's text to say so. This needs no new syntax. It keeps R-050's one rule for every block and adds no syntax.
    - Functions: R-219 braceless literal as a struct-literal field initializer: (a) Yes. A field initializer counts,
      R-120's field wrap site gives it its types, and the body also ends at the `}` that closes the literal. It fits
      options structs of callbacks, R-117. Separately, the misplaced-literal error's primary span, which the cases put
      at the literal's `fn`, goes with the primary-span items.
    - Arrays, slices and loops: R-278 standalone (..) and open ranges outside an index: (b) the open forms are separate
      types (`RangeFrom(T)`, `RangeTo(T)`, `RangeFull`) whose `(_[_])` overloads read the container's count, and outside
      an index they neither walk nor convert, so `for i in ..` is a compile error; `values[1..]` must take its end from
      the slice's count, which no value of `Range(u64)` can carry, so R-278's 'the last a `Range(u64)`' changes.
    - Arrays, slices and loops: R-230 while let's label: (a) `(while:_ let _ := _ {_})` and
      `(while:_ let _ := _ limit _ {_})`, written `while:retry let .some(job) := queue.next() { ... }`, label before
      `let` as for `while`; , added to R-230's template list and phased with `while let` at P6.
    - Expressions and literals: R-120 two OneOf payloads sharing a name: (a) the written name is the last path segment,
      so `OneOf(shapes.Point, graph.Point)` is the shared-name error at the `OneOf`, and the named form's repeat is that
      same one error at the `OneOf` (R-142, one cause, one diagnostic);
    - Expressions and literals: R-262 uppercase prefixes and decimal E: (a) only the stated spellings: `0X`, `0B`, `0O`
      and `E` are errors at that byte, and the formatter's lowercasing applies to `P` alone; The token rule puts a sign
      only after `e` (2245-2246), so `1E-9` cannot lex as one token under (b) without a public-syntax change.
    - Expressions and literals: R-281 lone } in an f-string: (a) no: only `{` opens a hole, `{{` writes a `{`, and a
      lone `}` is text; The specs name only `{{`, and a `}` opens nothing, so it needs no escape.
    - Operators: R-270 `if a { b } c = 1;` contradicts its rule: (a) keep the rule and fix the example to `if a { b }`
      followed by `c = 1;` on the next line; It is the smallest change and keeps `} else {` working.
    - Operators: R-270 declared group tighter than a trailing hole: (a) a mixfix operator with a trailing hole may carry
      `@precedence(group)`; after the fold, a hole whose loosest expression holds an infix operator of a group not
      tighter than that group is an error whose fix parenthesizes the hole, for example
      `@precedence(.add) const (lazy _) := ...` with `lazy a + b`; , stated in R-269 with that example, so the clause
      has a testable form. If no library needs it, (b).
    - Operators: R-269 relation between two imported groups: (a) a new group whose `higher_than` and `lower_than` would
      add a path between two imported groups that had none is an error at its declaration, for example
      `.bridge = .{ lower_than = .{ .bit_and }, higher_than = .{ .add } }`; It keeps every unrelated pair that imported
      code relies on unrelated, and it gives a case.
    - Types and their tools: R-201: spelling of a c_fn type and where passing it to a nya parameter errors: (a) : a
      function type as its argument, `c_fn(fn(...) -> T)`, so c_fn is an ordinary type constructor over a type. Option
      (b): `c_fn` replaces `fn` in the type, `c_fn(left: *u32) -> c_int`. It needs no new grammar and matches how
      `Option(T)` and the other type constructors read.
    - Compile time: R-375: which groups `compose` needs parentheses with: (a) reading one, stated in R-375 as '`compose`
      sits below `annotation` and above `pipe`, and is unordered only against `apply`, `alternative` and `bind`'. , the
      literal reading. Then `f >=> g |> run` parses, and `f >=> g >>- h` is the parenthesis error.
    - Extending the compiler: R-243, R-255: how setters_derive builds a function entry for meta.scope_make (Code of kind
      entries): (a) `quote { ("name", fn(...) ...) }` is a tree of kind `entries`, `meta.Code.empty(.entries)`
      accumulates such trees, and the macro returns `quote { meta.scope_make(.{ $entries }) }`; It uses only R-255's
      stated kinds and R-243's tuple form.
    - Extending the compiler: R-255: the form that splices a meta.name(...) as a binding in a quote: (a)
      `let n := meta.name("total"); quote { let $n := 0; }`: the name binds in the caller's scope set for the
      declarations the caller binds (scope entries and the syntax parameters), and it never reaches an existing caller
      local; It keeps R-255's arguments-only rule for locals, and `$` stays the one splice form.
    - Memory: R-266 ?c_fn type syntax: (a) `c_fn(F)` over a function type `F`, as those cases write, so
      `meta.zero(?c_fn(fn(value: c_int) -> c_int))` is `.none`. It is a type constructor applied to a type, like
      `Slice(P)`, and it confirms the cases already written.
    - Systems: R-180 parameters of an @interrupt function: (a) Every `@naked @interrupt` function declares no parameters
      on every architecture. nya supplies the pointer parameter LLVM's x86_64 convention needs, and the asm handles any
      error code, e.g. It needs no new public name, it matches a body that is only asm, and it keeps
      s21_interrupt_x86_64_linux_runs and s21_interrupt_x86_64_windows_builds as written.
    - Systems: R-180 @interrupt without @naked: (b) `@interrupt` alone on a nya function is the interrupt handler of
      R-181: LLVM's interrupt convention with a prologue that saves registers, the dedicated context per interrupt
      level, and only `std/mmio` reachable. It makes R-181's handler writable without a new name and resolves the
      next-but-four gap with the same rule. Its case would be an x86_64-none kernel, which waits on the build.nl layout
      API.
    - Systems: R-181 interrupt handler's dedicated context against R-180's body of one asm block: (a) The handler is a
      nya function marked `@interrupt` without `@naked` (see the gap on @interrupt without @naked). It gets the
      per-level context, and calls to anything but `std/mmio` and `Atomic` are compile errors naming the handler. It
      needs no new name, it settles both R-180 gaps with one rule, and the call graph stays exact.
    - Porting support: f-string literal closing brace: (b) Rust and Python: `}}` writes `}`, and a lone `}` outside a
      hole is an error at its byte (R-195: an error the literal reports points at its byte). Every std literal shares
      the rule (sql, html), and symmetric escapes keep a ported printf/format text unambiguous. Its cases: f"{{{x}}}"
      with x = 7 prints {7}, and f"a}b" is an error at the `}`.
  - What the golden format cannot express, 18 gaps. The format writes only source files and compares exit, stdout,
    stderr, diagnostics and artifacts, so git remotes, standard input, file contents after a command, symlinks,
    environment variables, terminals, varying values such as a commit hash, closed outputs, state across runs and
    targets beyond the simulated platform have no case. Options: (a) extend the format and its runner where a gap
    recommends it, each addition a line of PROJECT_SPEC's golden decision; (b) keep the format, and test these
    behaviours in their own tier, listed in `tests/requirements.toml`; (c) both, as each gap below recommends.
    Recommendation: (c), each gap's own recommendation.
    - Purpose and principles: s01_build_message_order_observed: (c) leave the order to P5's message sequence test
      (PROJECT_SPEC.md:432, "the message sequence is identical across 100 schedule seeds") and have the golden document
      state no order case. The P5 harness already tests the order across schedules, and (a) or (b) would add format or
      ordering rules only for this case.
    - Modules, scopes and packages: R-286/R-291/R-292 no simulated git remote, submodule state or offline switch in the
      case format: (a) extend the format: a source block attribute `remote=<host>/<path>@<tag or 40-hex commit>` serving
      the file from the simulated remote; a `submodule: <path> <commit>` metadata line for recorded commits; an
      `offline` metadata flag; , added with R-286's phase as in (c). Then the document still holds every use case, and
      the simulated remote already exists for the replay R-286 requires.
    - Modules, scopes and packages: R-286 SSH remote error unreachable from import text alone: (a) under the remote
      extension of the gap above, allow a source block `path=.gitmodules` and a `gitconfig` block of `| ` lines that the
      simulated platform reads as the user's git configuration; , the same decision as the remote extension.
    - Modules, scopes and packages: R-291 a package's import without `@` needs a vendored submodule: (a) under the
      remote extension, a `submodule: vendor/<host>/<path> <commit>` metadata line marks the `vendor/` blocks below as
      that checkout; , the same decision as the remote extension.
    - The core written as library: R-253 tag numbering in sorted name order: (b) leave the order to a compiler unit
      test, and the golden document cases only its consequence, that both orders are one type with one layout (already
      cased by s05_error_union_order_insensitive). The order matters only for that layout identity, and (a) adds a
      public output for one test.
    - Expressions and literals: R-105 symlink escape: (a) add a block to the format, a fence `link path=<file>` whose
      one line is the target, which the runner makes a symlink; The document is meant to hold every feature.
    - Expressions and literals: Golden file block trailing newline: (a) a file is the block's lines, each ending in
      `\n`, as an editor saves it; The embed cases could then drop `text.trim` and compare the bytes.
    - Operators: R-193 @allocates marks and the std/check check: (a) name the check and its `build.nl` switch, for
      example a `std/check` check enabled per module whose finding is an error at the use, and case it as a `build`
      case; for the check, with its name and message stated in R-193 or R-246; the LSP mark stays in the LSP suite.
    - The nya command: format-stdin-and-in-place: (a) add a `stdin:` section of `| ` lines fed to the command and a
      `files:` section of `path:` headers followed by `| ` content lines, compared after the command; R-004's
      idempotence and `-` form are behaviour a reader of the document expects to see, and both sections are small runner
      additions.
    - The nya command: R-337-exit-3-missing-runner: (a) add a metadata field `| host: -qemu-user`, which removes that
      tool from the simulated `Processes`; every other runner is present by default, and a missing-runner case expects
      exit 3 with `nya build` still writing out/bin/ (Failure modes 22); , and state in R-337 that a missing runner is
      one diagnostic and exit 3.
    - The nya command: R-010-version-line-values: (a) add a pattern line prefix, `~ ` followed by a regular expression
      matched against the whole line, e.g. `~ nya commit [0-9a-f]{40} dirty (true|false) built \S+ mode \S+`; It is one
      small rule and reaches every varying line, crash report paths included.
    - The nya command: R-307-vendored-needs-git-submodule: (a) a runner rule in the format entry: a case with files
      under `vendor/<host>/<owner>/<repo>/` runs in a git repository holding that directory as a committed submodule,
      its URL `https://<host>/<owner>/<repo>`, and nothing is fetched; It is inferred from paths the case already has.
    - Tests, fuzzing and benchmarks: R-168 doc code block form and meta.documentation type: (a) A block fenced `nya`
      holds statements that run as the body of a test with no parameters. It sees the documented declaration's scope,
      the file's imports included, and its test symbol is `<declaration>.example_<n>`. It matches R-009's 'doc example
      as a test' and needs no new syntax beyond the fence tag the spec already uses.
    - Tests, fuzzing and benchmarks: R-009 state across runs (+affected, watch +test, +reference, -input): (c) Add a
      single-command `+reference` case now (it needs no state) and leave the rest to (b). together with (b): keep the
      format one command per case and add `nya test main.nl +reference` with exit 0 on a passing test.
    - Tests, fuzzing and benchmarks: R-207 restart on none and wasm64-web: (b) Keep them out of the golden document, and
      test them in R-287's own target tests in `tests/requirements.toml`. , with no format change. The golden document
      can still hold `nya test main.nl -target wasm64-web` with exit 3 for a missing runner (R-337, 4533), which the
      simulated platform can show.
    - Tests, fuzzing and benchmarks: R-334 unsound trap restart and defer on abandon: (a) Add `-format json` summary
      counts (R-336 `counts`, keys fixed by the designer: `passed`, `failed`) to what a command case can compare. Fixing
      the `counts` keys also closes the 'Command cases' gap for every runner command.
    - Engineering support: R-317 broken pipe exit 141 and failed write exit 74: (b) keep these clauses out of the golden
      document and test them in the tests/requirements.toml tests of R-317 over the simulated FileSystem with faults.
      The fault injection already exists in the simulation tier, and the golden format stays one setup per case.
    - Engineering support: R-317 terminal.color under NO_COLOR, FORCE_COLOR and a terminal: (c) keep it in the R-317
      Rust tests. for now. Each of (a) and (b) changes a format or a public API.
  - Whether a case compares message texts, 15 gaps. The spec quotes some message texts and leaves most open; a case that
    compares a message or a severity needs one fixed. Options: (a) one rule: a case compares a message only where a
    requirement quotes it, backticks included, and every other text stays the renderer's, a reviewed diff under R-145,
    with each severity as its gap recommends; (b) the designer fixes each text below; (c) cases never compare messages.
    Recommendation: (a). It matches the golden decision's rejection of comparing nya's wording per case, and R-309
    measures message quality.
    - Structs, shapes and distinct types: R-373: are the backticks of the missing-attachment message part of its text,
      and its column: (a) The backticks are part of the text, as rustc quotes code in its messages, and the error stands
      at the callee of the call that fails membership, R-143. It matches R-140's Rust yardstick, and the existing case
      stands. Decide it for every message the spec gives in backticks.
    - Methods and overloading: R-279: message naming the import to add: (b) the message stays R-140's to word, and the
      case compares the location only, as s14_implicit_not_transitive_error does now (`main.nl:6:32`). The golden
      decision (docs/PROJECT_SPEC.md:3906 and after) rejects comparing nya's wording per case, and R-309 measures
      message quality.
    - Methods and overloading: R-279: `std/check` lint on an `@implicit` that allocates or loops: (a) a warning, which
      never stops a build (R-144) and fails `nya check +strict`; It matches R-186's "warns" for the sibling `std/check`
      rule. A check-kind case with `- warning` (no code, no location), exit 0, then follows, P7 from R-138.
    - Compile time: R-311: the text of the instantiation chain: (b) Leave the wording to the diagnostic goldens of
      R-145, so language.md cases compare location and code only. R-145 already makes each rendering a reviewed diff.
    - Extending the compiler: R-297: text of a race finding (both stacks and the seed): (b) the text stays open: the
      case compares exit 1, an empty `stdout:` and an empty `diagnostics:` under `-format json`, R-336, with no
      `stderr:`. for now, (a) when R-297 lands at P9.
    - Diagnostics: R-144, R-233: severity of a @deprecated use under +strict: (a) one mechanism for every warning: the
      use stays `warning` and +strict exits 1; R-233 is reworded to `and fails nya check +strict, R-144`; , since
      AGENTS.md forbids a special case where the spec names a mechanism.
    - Speed and hot reload: R-018/R-352 watch event and message texts: (a) fix the JSON `watch` event schema in R-352,
      e.g.
      `{"nya":1,"event":"watch","kind":"applied","revision":15,"running":14,"symbols":[{"name","file","line"}],"ms":..}`
      plus `caller`, `field` or `thread` where a rule names one, and render the human line from it; fixtures compare
      JSON. It matches R-336's one-schema-three-renderings rule and makes the fixtures exact.
    - Speed and hot reload: R-135 invariant failure seed line: (a) a second stderr line `seed: <n>` after the trap line,
      `<n>` being `context.random`'s seed, which plain `nya run` draws from `context.entropy` and prints. It keeps
      R-121's trap line unchanged, and a debug-run failure still replays.
    - Effects and simulation: R-135 failing invariant trap stderr text: (a) the assert's trap line of R-121, then
      `invariant <stable symbol> failed, seed 0x<16 hex digits>`, then the frames of R-242. One line carries the
      invariant and the seed in the hex form R-338's `repro` uses. Until then s27_invariant_failing_at_safe_point_traps
      keeps stderr uncompared.
    - Effects and simulation: R-242 main returning an error: stderr chain text: (a)
      `error: <variant name>: <payload fields as name = value>`, one `note: <text>` line per `result.context` note
      innermost last, then the R-242 frames `path:line:column function`. It is greppable and one line per part, and a
      case can compare its first line. Until the designer decides, the cases leave stderr out.
    - Engineering support: R-138 severity and primary span of house-check findings: (a) a warning with a `certain`
      `nya fix` edit where R-138 names a canonical form. It never stops a build and fails `nya check +strict` (R-144),
      and an allowlist entry is the explicit form that silences it. The spelling checks have certain edits that
      `nya fix` applies, and R-144 makes `+strict` the CI gate. Write the severity and the span rule into R-138.
    - Engineering support: R-206 unjoined-thread leak report text: (a) one stderr line per leak,
      `leak: thread <name> not joined`, followed by the stack, with the exit status unchanged. R-206 says shutdown
      continues, which reads as leaving the status alone. The designer owns the text.
    - Engineering support: R-206 nya watch message for a changed startup function: (a) one stderr line,
      `watch: startup function <symbol> changed, not rerun; restart to apply`, using R-025's stable symbol, and a
      `watch` event under `-format json`. The designer owns the text, and the golden case needs it verbatim.
    - Shaders: R-095: std/check check for overflow-sensitive shader code: (a) a warning (R-144, so `nya check +strict`
      fails) at each `+`, `-` or `*` on signed integers in code an entry reaches whose operands are not compile time
      constants, with a `suggested` help writing `+%`, `-%` or `*%`; It is simple, it is silenced by the explicit
      wrapping operator as R-144 wants, and its location is the operator. The message text is designer-owned.
    - Every kind of program: R-178: text of -help, of a usage error, and of a propagated error chain: (b) the texts stay
      library-owned and unfixed, and cases keep comparing exit codes and stream emptiness through testing.main, as
      written. It matches the format decision's rejection of comparing rendered message text
      (PROJECT_SPEC.md:3937-3939). The texts can be fixed later by a dated decision if scripts come to depend on them.
  - The site a trap line names, 10 gaps. Which `path:line:column` does the default handler's
    `trap: <kind> at path:line:column` and `meta.Trap.site` name? R-121 fixes the line's form and, for an operator, "the
    operator whose check failed", but not the byte of a call, a conversion `T.(x)`, a check made inside `std` or a
    template's check. Options: (a) one rule in R-121: "A trap's site is the operation as written in the innermost frame
    outside `std`, as `meta.caller()` gives it, R-063, R-143: an operator's first byte, a compound assignment's `+=` and
    an index's `[` included; a call's first byte, its callee path's, for the call's own checks and for a check inside a
    `std` function it reached; a template's form as written, the `assert` or `while`, for a check the template makes";
    (b) the check's own line, inside `std` where it stands there, which golden cases cannot pin; (c) trap cases leave
    stderr out. Recommendation: (a), the reading the cases take; two choices stay inside it: a conversion `T.(x)` at `T`
    or at its `.(`, and a `limit` trap at the entry's `limit` word or at the call or loop that passed the bound.
    - Values and types: Trap sites: the clause this section proposed: a trap's site is the operation as written, as
      `meta.caller()` gives it, R-063, R-143: an operator's first byte, a compound assignment's `+=` and an index's `[`
      included, a call's first byte, its callee path's, the alias check of one call included, and for a check inside
      `std` the site in the caller's code.
    - Structs, shapes and distinct types: R-033, R-044, R-154: site of `trap: predicate` for a failed run time
      conversion into a predicated distinct: (a) The first byte of `T` in `T.(x)`, the conversion expression: it is a
      call of the operator `T.(_)`, R-044, and a call's site is its callee. The site is the code the reader wrote,
      R-143.
    - The requires clause: requires: trap site printed by the default handler: (a) the site is where the check runs and
      the fault lies, at the start of that construct: the call for an input entry; the `return` statement for an entry
      naming the return; the writing statement, or the outermost bare block, for a struct or variable clause; the
      literal for a build; the conversion for a distinct type; the store for a `*mut` store. It follows R-143 (point at
      the code the reader wrote, blame the call) and R-319's split of fault between caller and callee.
    - Functions: R-067/R-054 site of a `limit` trap: (b) The operation that passes the bound: the recursive call for
      `depth`, the call for `calls`, and the `while` or `loop` word for `iterations`, which is what the Arrays section's
      limit cases encode. The reader sees the call or loop that went past the bound, and the trap line already names the
      entry's kind.
    - Arrays, slices and loops: trap site of a check inside std (bounds cases): (a) the line names the innermost frame
      outside `std`, at the first byte of the operator token as written: the user's `[` for an index or slice, which is
      what the bounds cases encode (`main.nl:7:23`); `meta.Trap.site` holds the same, and the stack of R-242 still shows
      the `std/core` frame, marked inlined. Add it to R-121 after 'It first writes one line to standard error,
      `trap: <kind> at path:line:column`': 'whose site is the innermost frame outside `std`: for a trap raised inside a
      `std` operator or template, the first byte of that operator's token as the user wrote it, R-143, R-273'.
    - Arrays, slices and loops: trap site of a limit clause: (b) the first byte of the `limit` word of the entry,
      `main.nl:7:21`, since the trap names the entry; R-067 already says the trap names the entry, so the site should
      point at it. The two cases change to column 21.
    - Arrays, slices and loops: R-231 removing from a list.Fixed during its own walk: (a) state in R-277 'every
      `std/list` container attaches `walk`, yielding `*T`, or `*mut T` over a `*mut` container, R-194', and have the
      trap line follow the 'trap site column' decision: the innermost frame outside `std`, here the `for` as written,
      R-272; Then the case is `for value in &mut fixed { _ = fixed.pop(); }` printing `trap: assert at main.nl:L:5`.
    - Methods and overloading: R-282: trap column for `let t: u64 = a * b` overflowing in `u32`: (a) the operator token,
      `*`; The Operators section's cases already assume it, and it tells `a * b + c`'s two checks apart.
    - Porting support: math.div_truncate traps: site of the trap line: (a) The call as written in the caller, at the
      column meta.caller() gives for it (R-063, docs/LANGUAGE_SPEC.md:1703-1704), here the start of `math` in main.nl.
      std's checked math functions would then report their caller's site, as `!` does. R-143 says errors point at the
      code the reader wrote, and the port table makes the call stand where C's operator stood.
    - Proofs, dropped: R-154/R-121 trap column of a `T.(x)` conversion: (a) the `.` that opens `.(`, for example
      `Score.(raw)` at 8:17 and `scores.Score.(raw)` at 7:24. The cases use this reading today. The `.(` pair is the
      conversion's own punctuation. It differs between nested conversions such as `u8.(Score.(raw))`, as the decision
      asks of an operator token.
  - What stderr holds when a program traps or `main` returns an error, 10 gaps. R-121 fixes the trap line's form and
    R-242 that a failing `main` prints its chain, but neither fixes what else stderr holds, or whether buffered output
    is flushed first, so a case cannot compare stderr whole. Options: (a) one rule: the default handler writes the trap
    line, or the chain's head line, as its first line and flushes standard output before it; a case compares the leading
    lines it lists, and a closing `| ...` line, added to the golden format, accepts any further lines; (b) trap and
    failing-main cases leave stderr out; (c) the designer fixes the whole text. Recommendation: (a). It keeps the line
    machine-readable for tests and differentials and leaves the frames open.
    - The core written as library: s05_result_parse_overflow_traps (trap line on stderr): (a) the format gets a prefix
      form: a `stderr:` section whose last line is `| ...` compares only the lines above it; It is general, it also
      serves the failing-main stderr question, and it keeps the trace open.
    - The core written as library: stderr of a main returning an error: (a) R-242 fixes a first line
      `error: <variant name> at path:line:column`, the site where the error was created, then one line per note, then
      the frames, which mirrors the trap line of R-121; , together with the prefix form from the trap-line question, so
      a case compares the first line and leaves the frames open.
    - The core written as library: R-036 trace ring printed format: once those are answered with their option (a), add a
      P10 case whose stderr expects the head line, then `| main.nl:<line>:<column> level_load` and
      `| main.nl:<line>:<column> main`, one frame per `!` the error passed, then `| ...`.
    - Functions: R-121/R-164 trap stderr beyond the first line: (a) Extend the golden format: a final `| ...` line in a
      `stderr:` or `stdout:` section means further lines follow and are not compared. It is the smallest format change,
      and it tests exactly what the spec fixes. It changes the golden format, which is the designer's 2026-12-22
      decision.
    - Arrays, slices and loops: stdout flushed when a trap ends the process: (a) the default handler flushes `io`'s
      standard output buffer before writing the trap line, so output printed before a trap appears, in order, ahead of
      the stderr line; A program's last output before a crash is its most useful diagnostic.
    - Operators: R-116 buffered stdout before a trap's exit 101: (a) `std`'s default handler flushes standard output for
      a sound trap (`crash.is_sound`) before its stderr line, and never for `stack`, `fault` or `out_of_memory`; Output
      before a check failure is what a reader debugs from, and an unsound trap must not touch the heap. The same
      question stands in "Types and their tools".
    - Types and their tools: Types and their tools: io.print_line output before a trap: (a) : std's default handler
      flushes standard output on a sound trap (crash.is_sound) before its stderr line, and drops the buffer otherwise.
      Lines a program printed before a caught check stay visible, which tests and differentials rely on, and an unsound
      trap still does no work on memory it cannot trust.
    - Systems: Trap: stderr after the trap line: (b) stderr holds exactly the trap line. The stack and locals of R-164
      and R-242 render in the viewer or `nya crash`, from the report under `out/crash/program/`, never on the program's
      stderr; trap cases list that report under `artifacts:`. It matches R-208's rendering "outside the crashed process"
      and keeps every trap case's stderr to one comparable line.
    - Proofs, dropped: R-121/R-208 default handler's standard error beyond the trap line: (a) the trap line is the only
      output on the program's standard error; R-164's locals go to the viewer and the report, and with no display (a
      pipe, CI, the simulated platform) the viewer is not spawned. It keeps the line machine-readable for differentials
      and tests, which is why R-121 gives it a fixed form. R-164's output already has a home in the report and in
      `nya crash`.
    - Proofs, dropped: R-121/R-206 standard output flushed when a trap ends the process: (a) on a sound trap,
      `crash.is_sound`, the default handler flushes standard output before it writes the trap line; an unsound trap,
      `stack`, `fault` or `out_of_memory`, loses the buffer. The handler is plain nya on the sound path, so it can flush
      safely.
  - How values print, 8 gaps. R-209 fixes the default and debug forms for some values and options but not all, so a case
    printing them guesses. Options: (a) adopt each gap's recommended form, below, into R-209; (b) the designer fixes
    each; (c) cases avoid those values. Recommendation: (a). Each recommendation follows a form R-209 or R-262 already
    uses.
    - Structs, shapes and distinct types: R-209: is `Type` in the debug form `Type.{ ... }` qualified by its scope: (a)
      The declared name with its arguments in source syntax, `Box.{ side = 3 }` and `Bag(u32).{ only = 5 }`, with no
      scope. It is stable wherever the value prints, and (c) would make output depend on the binding name. R-140's scope
      path is for code to paste, which a debug print is not.
    - Arrays, slices and loops: R-277 xs[_] in a body is a hole: (c) `xs[_]` in a body is a compile error 'a length is
      inferred only in a type' whose help suggests `todo`, and only `todo` is a hole. It keeps R-216's one hole form and
      changes R-277's clause to an error, which is why the designer decides.
    - Expressions and literals: R-102 logfmt text of io.print_fields: (a) the label, then ` key=value` per field in
      written order, each value in R-209's no-option form, a `String` quoted with R-106's escapes only when it holds a
      space, `=` or `"`, so `io.print_fields("label", .{ small, rounded })` prints `label small=1 rounded=true`; , so
      the case can be run rather than check.
    - Expressions and literals: R-209 shortest float form for very large or small values: (a) never: always positional,
      so `1e300` prints 301 digits with `.0` and `1e-300` prints its leading zeros, as Rust's `Display` does; "With `.0`
      when integral" already reads as positional, and it keeps one form.
    - Expressions and literals: R-209 {x} of an enum without format: (a) `.name`, the one reflected form R-209 states; ,
      so it reads back as the literal.
    - Operators: R-204 how a flags set prints: (a) both forms print `.{ .read, .write }` in declaration order, `.{}`
      when empty; It is the one form R-204 names and it keeps reading and writing symmetric. State it in R-204 after
      "never as a number".
    - Operators: R-209/R-033 how a distinct value prints: (b) `{x}` prints as the base and `{x:?}` as the conversion,
      `Money.(7)`; Plain output reads naturally and the debug form shows the type, as `{x:?}` does for enums and
      structs. State it in R-209.
    - Porting support: f-string defaults: fill, hex case, odd centre padding: (a) Rust's std::fmt, whose option grammar
      R-209 copies: fill a space, `x` lowercase, `^` puts the smaller half on the left and the extra space on the right,
      and a number without align is right-aligned, a string left-aligned. It adds no new rule beyond the grammar's
      origin. Its cases: f"[{n:>4}]" with n = 7 prints [ 7]; f"{m:x}" with m = 255 prints ff; f"[{s:^6}]" with s = "rat"
      prints [ rat ].
  - Spec texts that contradict each other, 7 gaps. Each gap below is two texts of the specs that cannot both hold, or
    two settled readings that disagree. Options: (a) keep the reading each gap recommends and rewrite the other text in
    the same decision; (b) the designer picks each side. Recommendation: (a), each gap's own recommendation.
    - Values and types: R-045 and R-110: `<` over float vectors: (a) A compile error. R-110's text becomes "attaches the
      six operators to each float type, and `==` and `!=` to each float vector". It keeps R-045's rule that operators
      compare whole vectors and named calls compare lanes, and it matches R-030. The case below assumes (a).
    - Arrays, slices and loops: R-278 m[a][b] = v over a map of maps: (a) R-193 wins: `m[a][b] = v` is the error "`m[a]`
      is `?V`, not a place", and R-278's example changes to a map of arrays (`m[k][i] = v`, `m[k]` a map assignment's
      left side resolved through the array's writing index) or is dropped; It keeps one allocating operator and the
      stated error text.
    - Extending the compiler: R-255: Code kinds listed as expression, statements, arms, pattern, type, entries, while
      the if template reads .block: (a) add `block` to R-255's kinds as the kind of a `{ ... }` operand, which is
      distinct from a bare expression such as `2`, so `else 2` still fails; Without a block kind, R-061's `else 2`
      cannot be told apart from `else { 2 }`. Accumulators keep `.statements`, as the cases use.
    - Engineering support: R-138 one fact per assert versus R-264's example: (b) each `and` operand is a fact, so that
      example warns and R-264's example must be split; It is the only reading under which the check does anything.
      Rewrite R-264's example as two asserts in the same decision, so the spec stays clean under its own check.
    - Engineering support: R-133 @opaque field read versus R-028: (a) R-133 is an exception. Amend R-028 to "...
      readable wherever the struct's layout is visible, all of it but an `@opaque` struct outside its declaring scope,
      R-133". s30_opaque_field_read_rejected stands as an error at the field name. Otherwise `@opaque` has no observable
      meaning, and R-133's "making it transparent later is adding that contract" implies importers cannot depend on the
      fields now.
    - Every kind of program: R-170: meta.soa: the constructed column struct, in its constructor's scope as any
      constructed type is. Then `Bullets` from meta.soa(Bullet) attaches its own column functions and a case can read
      `bullets.position[i]`.
    - Modules, scopes and packages and One program for every build: R-198 primary span of a cycle
      (s25_cycle_struct_by_value_self, s25_cycle_two_structs_by_value, s25_cycle_constant_needs_itself,
      s25_cycle_constants_across_files, the cycle across a.nl and b.nl): two sections settled it differently: at the
      declared name of the step with the smallest stable key, each other step a secondary span, or at the use through
      which that step needs the next, the field's type or the reference to the constant; the use is the one a
      one-mutation case of R-309 overlaps, so it is recommended
  - Where a requirement's parts land in the Phases table, 6 gaps. The Phases table puts a part of a requirement in no
    row, or in two that disagree, so a case's phase is not fixed. Options: (a) move each part to the row each gap
    recommends, below, in one dated decision; (b) the designer places each. Recommendation: (a).
    - Values and types: Phases: assert at P7: (a) Name the parts. The P1a cell becomes "R-121 (part: the run time
      `overflow`, `division`, `shift` and `bounds` checks and the default handler's trap line)". It matches the cases as
      written and keeps trap cases running early.
    - Values and types: Phases: R-327 meta.same and meta.address_order at P3: (a) Pull the two primitives into P3,
      written "R-247 (`meta.same`, `meta.address_order`)". P1a already pulls `meta.element` the same way (427). It
      follows the `meta.element` precedent and keeps R-327 whole at P3, where the interpreter's provenance model lands.
    - Methods and overloading: R-185: struct-of-arrays receivers left to P10: (a) add "R-185 (the struct-of-arrays
      receiver)" to P10 beside R-170, and state `meta.soa(T)`'s layout there: one column per field of `T`, the
      attachment written `const Bullets.damage := fn(bullets: *mut Bullets, ...)` on the constructed type; R-170 lands
      at P10, and this matches where the golden author already put it.
    - Memory: R-392 phase of persistent cases: (a) `arena.Arena.create`, `destroy`, the pushes, `scope_begin`,
      `scope_end` and `reset` land with `std/arena` at P3, R-188 is ticked in part there, and the persistent cases are
      P7. It matches "`std/arena` from P3", and R-328's P3 pushes need it anyway. The cases now marked P9 then move to
      P3 or P7 by their other requirements.
    - Diagnostics: R-001, R-141: nya fix lands at P2 or at P7: (a) P2: change the prose at :1056 to name only the long
      texts of `nya explain` at P7. R-309 at P2 needs `applying the fix restores a program that checks`, so the
      edit-applying machinery exists at P2 anyway, and the P2 gate already checks `certain` edits.
    - Every kind of program: R-172 has no case (no marker for a phase-less case): (a) add a format value `phase: std`
      for cases of phase-less std libraries; the runner counts them as waiting and never runs them until the designer
      gives the module a row; It keeps the document whole and moves no work into a gate.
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
  P5's gate keeps (a): `benches/language_server_edit` drives a stepped server, `cli::LanguageServer` (`new`,
  `handle(message) -> Vec<Message>`), declared beside `cli::language_server` under the driver's row, and no
  `crates/lsp` lands with the gate.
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
- R-257 at P1b: its clause "an operator touching only its left operand, or followed by `.`, is postfix", shown by
  `x!.bytes()`, has no positive case at P1b. The only postfix operator then is `..`, and a `.` after a leading `..`
  joins the run, so `xs[1..].count` needs the `]`; user operators are R-192, P2, and `!` and `?` are R-036. P1b's gate
  covers only the negative half, `start-.ticks` erring at the run `-`. Options: (a) tick R-257 at P1b on that; (b)
  split the clause off as R-257 (part) and gate `x!.bytes()` where `!` lands. Recommended: (b), so the clause gets a
  test that shows a postfix operator working. The add and shift relation of `std/core`'s groups, `a + b << c`, also
  waits on the shifts at P5: P5's gate commit should fold it.
- P1b's first port probe, R-191, cannot be met as planned. Its exit criterion ports the generator core of nyangine's
  `math/math_random.c` at 44517b577 as `random.Nyangine`, but that core steps `u64x4` state with
  `__builtin_shufflevector`, `<<`, `>>` and wrapping `*` (`nya_rng_draw` is splitmix64: `x >> 30`, `* 0xBF58...`).
  Vectors, R-045, and the wrapping operators, R-032, are P3, R-116's operators P2, and the shifts P5 since the
  designer's answer on P1a. The gate test `tests/fuzz/port.rs::r191_random_nyangine_probe_equals_c_twin_for_100_seeds`
  is written to the criterion as it stands. Options: (a) pull the shifts, `*%` and `u64x4` with its shuffle into P1b,
  reversing three phase placements; (b) port another pure leaf of nyangine that needs only P1b's operators, if one
  exists, and rewrite the probe; (c) move the first probe, its exit criterion and the gate test to P5, where every
  operator it needs has landed. Recommended: (c), no phase order reversed and the probe kept on the file the Plan names.
- The core spelling of a labelled `loop`, which `(for:_ _ in _ {_})` and `(while:_ _ {_})` expand to, R-230, R-275,
  is unstated. Options: (a) `loop:name { ... }`, as `block:name` and `for:name` spell theirs; (b) no labelled `loop` in
  the source, the templates' labels reachable only through `meta`. Recommended: (a). Meanwhile P1b's differential
  writes the labelled `for:`'s twin with `block:` labels, R-284, which needs neither.

- P1b's gate CPU hours. PROJECT_SPEC, Development, writes each later gate's CPU hours with its gate tests, and the
  spec states none for P1b, so `[gate.P1b]` has no `cpu_hours` yet; a budget is the designer's. P1b's gate runs 10k
  fold and 10k hygiene seeds, 1k generated programs each built and run twice, and about 60 single program builds.
  Options: (a) 2, as P0; (b) 4, for the 2k builds of the differential; (c) measure at P1b's first `./ci full` and
  write that. Recommended: (c), then (b) if the first run is not yet possible.
- R-257 and `nya format` on an infix `..` touching both operands, `values[1..3]`: "spaces every infix operator on both
  sides" respaces it to `values[1 .. 3]`, but R-257's own example writes `[1..3]`. P1b's format test checks only the
  postfix `[1..]`, the prefix `[..3]` and the nullary `[..]`, each unchanged. Options: (a) respace, the example
  rewritten; (b) keep a range's `..` unspaced when it touches both operands, an exception in R-004's fixed style.
  Recommended: (a), one rule with no exception.
- R-401's `literal_struct` item and an untyped struct literal in an annotation argument, `std/io.nl`'s
  `@c_import(.{ library = "c" })`: whether that is a use needing the item is unstated, so P1b's missing-item test
  accepts it as the first need. Options: (a) it is a use, an annotation argument being checked as any expression; (b)
  annotation arguments read their literals natively, without the item. Recommended: (a). Also unstated: where a
  `switch` used as a value reports an arm of the wrong type, at the arm's value or at the `switch`; P1b's R-051 and
  R-211 tests use a statement `switch` meanwhile. Recommended: at the arm's value, the expression whose type is wrong.
- R-277 and R-278 clauses P1b's gate does not test, each needing a mechanism the specs do not name: (1) the
  interpreter's initialization mask naming an unwritten slot read at compile time, with no way named to make one at
  compile time; (2) `freeze` on loads from `meta.storage` with checks off, which needs `checks = .off`, P6, and reads
  P1a's `-compiler_dump llvm`; (3) the index's sign extension before the one unsigned compare, which
  `Array.(_[_])` reaching `convert.checked` in a callee `debug` does not inline hides from the debug IR, so the test
  checks the single compare alone; (4) a library building a range of its own type with its own `(_ .. _)`, while
  `Range(T)`'s field names are unstated and the prelude operators' `requires` wait for P5; (5) the types of the open
  forms `(_ ..)` and `(.. _)`, R-278 typing only `(..)` as `Range(u64)`; (6) the type of a hole `values[_]` whose only
  demand is the generic bound `$I: Integer`. The P6 uninitialized-slot test reaches the slot through R-328's
  `memory.push_uninitialized`, also unconfirmed as the mechanism. Recommended: (1) a Decisions entry naming a compile
  time `push_uninitialized` on a compile time arena, tested at P5; (2) a P6 gate test over `-compiler_dump llvm`; (3) gate the
  extension on that dump in `release`; (4) state `Range(T)`'s fields, `start` and `end`, and test at
  P5; (5) `RangeFrom(T)` and `RangeTo(T)`, each a `std/core` type; (6) the bound's default, `u64` for `Integer`, as an
  untyped literal takes; confirm `push_uninitialized`.
- R-191's first port probe needs port table rows R-190 lacks, a `nya_rng_` prefix becoming an attached function and
  `(u8 buffer[], u64 size)` becoming a `Slice(*mut u8)`, and two `@c_import`s of the C symbol `write` with different
  pointer types, which R-325 neither allows nor forbids. Options: (a) add the two rows to R-190's table and allow two
  imports of one symbol when each signature matches C's ABI; (b) one import, its pointer type a `*void` the callers
  convert. Recommended: (a). P1b's row now names `R-191 (the first probe)`, PROJECT_SPEC, Decisions; its gate test
  retags with the phase the probe moves to under the question above on its operators.
- Interning of prelude expansions across files, R-271: whether two files' uses of one template at one shape share one
  copy is unstated, so P1b's interning test asserts only that a second use of a shape in one file adds a hit and no
  copy. Options: (a) one table per compilation, shared across files; (b) per file. Recommended: (a), the copy being a
  property of the template and the shape alone.
- P3's arena gates need what lands at P6. R-188 has `arena.Arena.create` return `Result(arena.Arena,
  arena.OutOfMemory)` and every push fail with `arena.OutOfMemory`, so a program reaching R-328's fill, its `0xaa`
  pattern, R-327's step across pushes or ended lifetime after `reset`, and R-329's unwritten `b8`, needs `Result`, `!`
  and a `switch` over `.value` and `.error`; P2's row lands R-258 "but ... `!`, `?` and `Result`", which come at P6,
  and `Result` is generic, P5. P3's exit criteria name those arena cases, so the P3 gate stays red until P6. The
  fixtures `tests/semantics/cross_push_step.nl`, `ended_lifetime_reset.nl` and `push_uninitialized_read.nl` and
  `tests/backend/lower.rs`'s `ARENA_FILL`, `UNINITIALIZED_PATTERN` and `UNWRITTEN_B8` are written against R-188 as it
  stands and kept until this is answered, and the differential's memory corpus, `tests/fuzz/executors.rs`, leaves
  `push_uninitialized` slots out until then. Options: (a) pull `Result`, `!` and the generics `Result` needs to P3,
  moving part of P5 and P6 earlier; (b) give `std/arena` a P3 shape without `Result`, `create` and each push trapping
  with kind `out_of_memory`, R-121, a temporary row until P6, the fixtures rewritten to it; (c) move the arena cases of
  P3's exit criteria to P6, P3 keeping the local and constant cases. Recommendation: (b), since R-121's
  `out_of_memory` kind already names the failure and it moves no phase; the gate edited once to that shape.
- R-080 gives compile time execution "a step budget per top level evaluation" and no spec states its default or how a
  program raises it, but P3's exit criterion runs a tail cycle and a self call of 10⁸ calls each as one constant in the
  interpreter, R-390, about 10⁹ bytecode steps, and the gate test
  `interpret::r390_tail_cycle_and_self_call_run_in_constant_stack_in_the_interpreter` evaluates them so. Options: (a)
  state a default in R-080 large enough for the criterion, 2³² steps per top level evaluation, a budget of
  `benches/budgets.toml`; (b) a per-declaration raise, an `@steps(n)` mark on the constant, a new public syntax; (c) a
  `-compiler_steps <n>` flag of `nya build`, `nya run` and `nya check`, which the test passes. Recommendation: (a), since
  a constant then fails at the same step cold, warm and in `nya lsp` with no flag to forget, R-080, and (b) or (c) can
  follow when a program needs more.
- P3's row lists R-056 whole, but several of its clauses stand on later phases: `!` and `?` inside a deferred statement
  being errors and the `from_residual` a `return` builds before the defers, R-036 at P6; a failure dropped with `_ =`,
  R-064 at P6; `Fallible` as a shape, R-223 at P6, which `defer(.error)` and `defer(.success)` test, and `std/core`
  attaching it to `Result`, `Option` and `Branch`, R-035 at P6; `with` as a `defer`, R-200 at P5. Options: (a) split
  R-056 in the Plan: P3 keeps `defer` itself, last in first out, evaluation at the exit, every path, loops with `break`
  and `continue`, `return`, `break` and `continue` refused inside a deferred statement, and a trap running no defer;
  the `Fallible`, `!`, `?`, `_ =` and `from_residual` clauses move to P6 and `with`'s place in the order to P5, a dated
  decision; (b) pull R-223 and R-035 to R-037 into P3; (c) keep R-056 whole at P3, its gate unable to pass until P6.
  Recommendation: (a). Under (a) the gate tests `check::r056_error_and_success_defers_need_a_fallible_return` and
  `lower::r056_error_and_success_defers_follow_the_returned_value` move to P6's listing.
- Whether the `std/text` calls that write into an arena can fail. R-188 has every push fail with
  `arena.OutOfMemory`, but R-107 and R-112 give no result type for `text.Buffer.write`, `String.copy`,
  `text.from_utf8_lossy`, `text.c_string` and `text.join`, and R-107 names no type for what `text.c_string` gives.
  Options: (a) each returns `Result(T, arena.OutOfMemory)`, `text.c_string` a `*u8`, so R-064 asks `_ =` or a
  `switch`, `!` being R-036 at P6; (b) each is infallible and traps with kind `memory` when the arena is full.
  Recommended: (a), a push and what is built on it failing alike. P3's gate tests `r107_text_buffer_copy_lossy_and_c_string_write_into_an_arena`,
  `r112_join_writes_the_parts_into_an_arena` and `r112_strings_have_no_concatenation_operator_and_join_into_an_arena`
  are written to (a) and listed at P3 as the Plan stands; they move with the answer.
- R-110 at P3 asks for `String.hash` over the bytes, R-108 for `char`'s `Hashable`, and R-110 for `==` induced part
  by part over equatable parts, but `Hashable.hash` takes R-226's `*mut hash.Hasher` and `hash.of`, and induction is
  R-237, all P6. Options: (a) P3's gate checks that a pointer part refuses `==` and that a struct attaching its own
  `(_ == _)` compares through it; `String.hash`, `char.hash`, the hash over bytes and the induced `==` are tested at
  P6 with R-226 and R-237; (b) pull a `hash.Hasher` and struct `==` induction to P3. Recommended: (a), marking R-108
  and R-110 part at P3 and rest at P6. P3's gate tests `r108_char_attaches_hash` and `r110_string_attaches_hash` are
  listed at P3 as the Plan stands; under (a) they move to P6.
- Whether `Result` exists at P3. R-107's `text.from_utf8` and `text.from_c`, R-188's `arena.Arena.create` and every
  arena push the text tests build on return a `Result`, but P2 holds `Result`, `!` and `?` back from R-258 to its P6
  rest, and the `@implicit` `.value(.{})` at the end of a `Result(void, _)` body is R-035 and R-120, P6. P3's exit
  criteria meanwhile name `Result._!` inlined at `-O2`, R-069. Options: (a) pull `Result` with its `.value` and
  `.error` cases and their `switch` to P3, `!`, `?` and the implicit `.value(.{})` staying at P6; (b) move the
  validating constructors and the arena-writing calls of R-107 and R-112 to P6. Recommended: (a), so `std/text`
  validates where it lands and the `-O2` criterion has the type it names. P3's gate test
  `r107_from_utf8_and_from_c_validate_at_run_time` and the arena tests of the question above are listed at P3 as
  the Plan stands; under (b) they move to P6.
- R-107 has `text.cut` return `?(String, String)`, but tuples are R-213, P6. Options: (a) pull R-213's tuple type,
  its `(a, b)` construction and `.0`, `.1` to P3, destructuring by pattern staying at P6; (b) move `text.cut` to P6,
  marking R-107 rest there. Recommended: (b), the tuple being a type of the language and P6 the phase of products by
  pattern. P3's gate test `r107_text_cut_splits_at_the_first_separator` is listed at P3 as the Plan stands; under (b) it moves
  to P6.
- P3's CPU hours. Development has each later gate's CPU hours written with its gate tests, and no number is stated,
  so `benches/budgets.toml` has `[gate.P3.tests]` but no `[gate.P3]` `cpu_hours`. Options: (a) 4, as recommended for
  P1a; (b) 8, for the 10k generated programs through the interpreter, its reference mode and LLVM `-O0`, the oracle's
  100 seeds per probe and the aggregate C ABI seeds; (c) the first green gate run's measurement. Recommended: (b),
  checked against (c) at the gate.
- How a trap names a vector's lane at run time. R-032 has one trap of a vector operation name the first lane that
  overflowed, and R-045 a vector shift the first failing lane, but R-121 fixes the default handler's line as `trap:
  <kind> at path:line:column`, with no lane, R-208's report is P10's, and a `@crash_handler` printing `trap.message`
  needs `process.exit`, R-224, P7; no spec says how a message names the lane either. P3's gate checks the lane at
  compile time, the diagnostic naming `lane 1` and no other, and lists the run time checks at P7
  (`lower::r032_a_vector_overflow_trap_names_the_first_overflowing_lane`,
  `lower::r045_a_vector_shift_trap_names_the_first_failing_lane`), each requiring `lane <n>` in `meta.Trap`'s message.
  The Plan holds the split of (a) meanwhile, PROJECT_SPEC, Decisions. Options: (a) R-032 and R-045 at P3 but the run
  time lane, P7, and the message's text `lane <n>` written into R-032; (b) the default handler's line gains `lane <n>`
  after the site, a change to R-121's line, and the run time checks return to P3. Recommended: (a), R-121's line
  staying one format for every kind.
- The tag of `Option`'s `.none`. R-037 numbers a nominal union's tags from 0 in declaration order and R-034's listing
  declares `none;` before `@implicit some: T;`, so `.none` is tag 0, while R-266 says zero bytes in a `?T` never read
  as `.none` and COMPILER_SPEC's decision table says `.none is never a zero bit pattern`. Options: (a) reorder R-034's
  listing so `some` comes first, `.none` tag 1; (b) keep the order and drop R-266's and COMPILER_SPEC's wording.
  Recommended: (a), which drops nothing. P3's layout tests assert only that the two tags differ.
- `c_fn` and variadic C signatures have no written syntax. R-330's `?c_fn` niche and R-303's `c_fn` signatures need
  the type `c_fn(...)` spelled out, the spec giving only `c_fn(...)`, and R-303's variadic calls need a way to declare
  a C function variadic, which it gives only for `.ni` files, R-227, P8; whether nya may call a `c_fn` it got from C is
  unstated too, though COMPILER_SPEC's `call_c` opcode suggests it can. No gate test covers them. Options: (a) the
  designer writes the `c_fn` type form, `c_fn(parameters) -> result`, and a variadic mark, `...` as the last parameter of
  an `@c_import` declaration, at P3; (b) these clauses of R-303 and R-330 move to P8 with R-201 and R-227.
  Recommended: (b), since a `c_fn` value reaches nya only from C, P8's interop.
- How the oracle builds a C twin with nya's own clang before P5. P3's harness column builds each pinned C commit "with
  nya's own pinned clang", but clang is linked into `nya`, R-013, and no command compiles a C file before `build.nl`,
  P5. `fuzz::oracle::OracleOptions` names the executable and records the clang command line and leaves the mechanism
  open. Options: (a) a `nya develop cc <arguments>` command passing its arguments to the linked clang, `develop` being
  R-001's command for the compiler's own work; (b) the devenv's clang of the same pinned release until P5, then
  `build.nl`. Recommended: (a), the clang that builds the twin then being the one nya ships.
- R-336 states no JSON event for a `nya query` answer, so `check::r263_call_through_function_value_excludes_dollar_arguments`,
  P5, reads the raw output for `main.square` and the absence of `main.tripled`. Options: (a) a `query` event,
  `{event: "query", kind, answer}`, the answer the query's own JSON; (b) each query kind its own event. Recommended:
  (a), one shape for every kind.
- Whether `convert.round_nearest` from a float into a narrower float, `f32` to `f16`, traps on NaN and the infinities,
  R-031 naming "a value the target cannot hold" without saying whether a float target holds NaN. No gate test depends
  on it. Options: (a) a float target holds NaN and the infinities, and only a finite value past its range traps;
  (b) every NaN and infinity traps. Recommended: (a), IEEE conversion keeping both.
- R-014's clause "under `nya watch` on every other target that patches, R-287, code generation is lazy" needs R-287's
  runners (qemu-user, Wine, `adb`), which land at P8, so P4's gate has no test for it. Options: (a) move that clause
  to P8, R-014 ticked at P4 as part, P8 gating it with `nya watch -target aarch64-linux` under qemu-user; (b) pull the
  qemu-user runner into P4. Recommended: (a).
- A cross-target `nya build` before P8 generates its objects and exits 2 with `not supported yet: P8`, the link being
  R-012's from P8, and P4's folded `r014_run_in_debug_and_dev_generates_only_the_functions_that_run` accepts exactly
  that or 0. Options: (a) keep that outcome; (b) another pre-P8 outcome the designer names. Recommended: (a).
- R-019's "in a debug or dev build run through ORC, under `nya run` and `nya watch`, every call goes through a slot"
  has no public view: `-compiler_dump codegen` prints the IR before LLVM and no `nya query` kind names generated code,
  so the slot path is asserted through `CodegenOptions::orc` only. Options: (a) a dump event per generated function
  carrying its LLVM text under `run` and `watch`; (b) a `nya query` kind for a function's generated code; (c) accept
  codegen-level coverage. Recommended: (a); it changes a public dump form.
- R-353 does not say whether `nya watch` removes its socket and token file on exit; P4's gate does not depend on it.
  Options: (a) removed on every exit, stale ones replaced at start; (b) left, replaced at the next start.
  Recommended: (a).
- R-017's key components with no P4 test: target features, R-232, which only `build.target` in `build.nl` sets, R-197
  at P5, with no command line flag; the compiler version, since COMPILER_SPEC gives the cache header's fields but not
  their layout or the checksum's scope, so a test cannot tell a version miss from a checksum miss; and the bytes half
  of "each entry keeps the steps and bytes it charged", R-080, whose compile-time memory budget has no value and no
  allocating form at P4. Options: (a) state the header layout with the checksum's scope, and test target features at
  P5 with `build.nl`; (b) leave those components to review. Recommended: (a).
- Whether a std root of R-248 may inline a project's `main`: the R-016 test of an inlined callee under `-mode dev`,
  in `tests/frontend/cache.rs`, expects only the project's two modules regenerated. Options: (a) a std root never
  inlines project code; (b) it may, and the test counts std's root too. Recommended: (a).
- "An invariant or check failure names the revision it first failed in", R-018, is read as R-135's invariants and
  checks at safe points, P7; if it means R-121's trap checks, the revision goes through the crash report at P10.
  Options: (a) R-135, P7; (b) R-121, P10. Recommended: (a).
- R-208 and R-242 give no printed form of a crash frame's revision, so P10's `r352_` tests read it through
  `cli::CrashReport`. Options: (a) `[revision N]` after the frame's `file:line:column`; (b) the revision only in the
  JSON report. Recommended: (a).
- R-402's injected fixture is parse-only: LANGUAGE_SPEC names no module for `re"..."`, R-195, and does not say whether
  `scope "std/sql"` and `scope "std/html"` bring their literal functions into scope. Options: (a) name `std/re`, and
  have each scope bring its literal function; (b) the literal functions in the prelude. Recommended: (a).
- R-014's stage and memory rows in `benches/budgets.toml`: the stage and memory test in `tests/determinism.rs` reads
  `[stage_budget.<row>]` and `[memory.<row>]` with `probes` and `counter`, but the span and counter
  names are the implementation's, and `link_debug`, `codegen_release`, `salsa_bookkeeping` and `[speed.compile_check]`
  are "set at P4" from a measurement, so the rows are not written yet. Options: (a) P4's implementation adds them with
  the first measurement, a dated decision for each measured value; (b) the designer names the values now.
  Recommended: (a).
- P4's CPU hours, as P1a's above: no number is stated, so `[gate.P4]` has no `cpu_hours`. Options: (a) 4; (b) 8, for
  the five 1M-line builds, the 100 schedule seeds at 1 and 8 threads and the editor tests; (c) the first green gate
  run's measurement. Recommended: (c).
- P5's gate, R-065 against R-289: R-065 promises an instance symbol stable across builds, but R-289 keys a closure
  literal passed as a `$` argument by its source location, so moving the literal moves the instance's symbol.
  Options: (a) a `$` literal's key is the call and constant that hold it plus its captures' encoding, as R-065 names
  the literal itself, R-289 amended; (b) R-065's stability excludes instances keyed by a `$` literal, R-065 amended;
  (c) keep both, the symbol stable only while the literal does not move. Recommended: (a), one name for the literal
  and its instances. Meanwhile `lower::r065_*` leaves `apply`'s instances out of the stability comparison.
- P5's gate, R-085's `nya explain +instances counts the shared bodies`: `explain` lands at P7, PROJECT_SPEC
  Decisions, the week-1 CLI. Options: (a) move that clause to P7 as R-085 (`+instances`); (b) bring
  `nya explain +instances` alone to P5. Recommended: (a); P5's gate counts instances through the codegen dump.
- P5's gate, R-240's "except in `debug`, `test` and `fuzz` builds, which ignore `checks = .off`": an executable's root
  in a `test` or `fuzz` build calls the test root, R-248, which only `nya test` and `nya fuzz` run, both P7. Options:
  (a) gate the `test` and `fuzz` half at P7 with those commands; (b) bring `nya test` to P5. Recommended: (a); P5
  gates the `debug` half.
- P5's gate, R-084's "`type` grants copying, `size_of` and passing on, for every type but a `@link_sized` one": R-041,
  `@link_sized`, is placed at P9. Options: (a) gate that exception at P9 with R-041; (b) bring `@link_sized` to P5.
  Recommended: (a).
- P5's gate, R-082's `edit` of `meta.require`: `meta.Edit` is a compile time handle, COMPILER_SPEC Intrinsics, with no
  constructor or fields stated, so no program can build the `.some(...)` its `certain` edit needs. Options: (a) state
  `meta.Edit`'s constructor in `std/meta`, `meta.edit(span: meta.Span, text: String) -> meta.Edit`, and gate the edit
  then; (b) leave the clause to whichever phase writes `std`'s first `meta.require` with an edit. Recommended: (a) at
  P5, a new public syntax for the designer.
- P5's gate, R-311's "a closure as such a parameter's type is an error": a closure's type is written `fn(...) -> R`,
  the same as a function by its declaration and instance, which R-311 makes keyable, so no parameter type spells a
  closure. Options: (a) a function-typed constructor parameter takes only a function by declaration, a closure being
  refused at the argument; (b) a distinct spelling for closure types. Recommended: (a), the error then at the
  argument, R-311 amended.
- P5's gate, R-084's "a compile time call memoizes per instance, R-289": no public output shows a memo hit; R-378's
  counters reach `nya query compiler-stats` without a named memo counter. Options: (a) name a counter,
  `interpret.memo_hits`, in `nya query compiler-stats` and gate on it; (b) gate it through the `memo_identity` fuzz
  target of P5's harness column. Recommended: (b), already planned.

- P5's gate, R-051 against R-238: R-051 says a `scope` parameter is known at compile time without `$`, so `$T: type`
  is an error whose fix drops the `$`, and reads as making `$s: scope` one too; R-238 shows `$s: scope` as the way to
  pass a scope as a compile time argument. Options: (a) `$` on a `scope` parameter is the same error, R-238's example
  rewritten `s: scope`; (b) `$` on a `scope` parameter is allowed, R-051's error being for `type` alone. Recommended:
  (a), one spelling as for `type`. Meanwhile `check::r051_*` gates only `$T: type`.
- Clauses of P5's requirements that need a later phase's feature, so P5's gate leaves them untested: R-071's
  `meta.struct_make` types need R-252, P10; R-073's `#test`, `#bench`, `#invariant` and `#traps` reaching every file
  need `std/test` and `std/bench`, P7; R-248's test and bench roots by mode need `nya test` and the bench runner, P7;
  R-391's `holds no asm` needs R-241, P8, and what relies on it, `iter.memoize`, `iter.parallel_map` and
  `iter.parallel_fold` taking only `#pure` steps and R-376's laws, has no phase; and R-391's `*mut` capture has no form
  a `#pure` function can carry, since a constant's literal captures nothing, R-053, and a tag stands only before a
  declaration. Also open: whether a `@check`'s own `.diagnostic` messages arrive before the `.checked` it runs at,
  R-245, R-260, which a message-order test of "a tag's check on each `.declaration`, a `@check` at `.checked`" needs.
  Options: (a) the designer splits those clauses into the rows of the phases named, as P1a's decisions split R-198,
  R-210 and R-221, each tested there; (b) keep them at P5, untested until those phases, so the requirements tick only
  then. Recommendation: (a); for the order, R-260 stating where a `@check`'s `.diagnostic` messages fall.
- P5's gate needs `Result`, which Plan places at P6, R-258 (rest), and its shapes, R-223, also P6. R-310's hooks
  return `Result(Self, literal.Error)`, so R-310 and R-401's `integer_literal` and `float_literal` rows need it; R-209's
  attached `format` returns `Result(void, error.Error)`; R-277's `push` returns a `Result` and `arena.Arena.create`
  one too, which R-209's printing without allocating also needs for its small `context.temporary`; R-310's generic body reads `requires T: Integer`, a shape of R-223. Options: (a) bring `Result` as a
  generic union of `std/core` and the shapes R-310 names to P5, unwrapped with `switch` alone, `!`, `?` and
  `from_residual` staying at P6; (b) move R-310, R-401's literal items, R-209's attached `format` and R-277's `push`
  and allocator clauses to P6, where `Result` and shapes land. Recommendation: (b), since unions, patterns and shapes
  are P6's own work and P5 already holds compile time, generics and reflection. The tests are written on the P5 gate
  branch, `tests/frontend/exact.rs` whole, `r401_literal_items_found_by_mark_and_checked_against_their_rows` and
  `r401_missing_literal_item_is_an_error_where_first_needed`, `r209_attached_format_prints_a_bare_hole`,
  `r209_print_line_formats_into_the_stream_allocating_nothing`, `r277_dynamic_array_shorthand_and_fixed_list_run`
  and `r277_dynamic_array_keeps_the_allocator_of_its_first_growth`, and left out of `tests/requirements.toml` until
  this is answered.
- P5's gate cannot test three clauses whose API no spec states. R-195's literal macro over `meta.Literal` finding its
  own holes names `meta.parse_expression` and `text.holes` with no signature, and `meta.Literal` with no fields;
  R-209's `arena.print` formats "into memory the caller names" with no signature; R-307 says grants of native macros
  "are stated the same way" as `build.grant_requests(builder, package, .{ .run })` but names no request kind. Options:
  (a) state them: `meta.Literal` holding `text: String` and `span: meta.Span`, `text.holes(text) -> walk of
  text.Hole .{ offset: u64, text: String }`, `meta.parse_expression(literal, hole) -> meta.Code`,
  `arena.print(memory, f"...") -> String`, and the grant kind `.native_macros`; (b) leave the clauses untested until
  the phase that declares `std/meta` and `std/text` in full. Recommendation: (a), so the gate tests R-195, R-209 and
  R-274 whole; until answered the P5 gate holds no test of these three.
- R-195 at P5 names `sql"..."` and `html"..."` as `std` macros, `html` built on `std/xml` and `xml.tags(text)`
  walking `xml.Tag .{ name, offset, is_closing, is_void }`, and the language server colouring a literal "by the
  tree-sitter grammar the function's module names". `std/sql` and `std/html` are R-172's libraries, which Plan gives no
  phase, PROJECT_SPEC, Phases; no layout row or phase names `std/xml`; and no spec says how a module names a grammar.
  Options: (a) the P5 gate tests R-195 without those clauses, which land with R-172's libraries, and the colouring
  waits for a stated mark, say `@grammar("sql")` on the literal function's module, read by the server's semantic
  tokens; (b) bring `std/xml` with `xml.tags` and the grammar mark to P5, as a `std/xml` row of File system structure,
  `sql` and `html` staying with R-172. Recommendation: (b) for `std/xml` and the mark, since R-195 is P5's whole and
  both are small, `sql` and `html` with R-172; until answered the P5 gate holds no test of these clauses.

- How vendor paths escape in stable symbols, R-025, the open question COMPILER_SPEC lists, blocks P5's R-025 gate test
  (vendor paths): `github.com/x/y` under `vendor/` and a local `github/com/x/y` both turn `/` into `.` and give
  `github.com.x.y.<name>(...)`, and since the symbol is public, R-025, R-336, the choice changes its form. Options: (a)
  a fixed prefix before every vendored path, a segment no local path can spell, such as a leading `vendor:`, so
  `vendor:github.com.x.y.f() -> void`; (b) escaping the dots of the host segment, `github_com.x.y`, a local
  `github_com/x/y` then needing (c) as well; (c) a compile error when two paths map to one symbol, naming both, no
  symbol changing form. Recommendation: (a), since it makes the collision impossible rather than reported, keeps every
  local symbol as it is, and no `@` ever enters a symbol, the vendor directory holding none, R-286. The gate test, a
  vendored `github.com/x/y` and a local `github/com/x/y` giving distinct symbols holding no `@`, or the chosen error,
  is written once this is decided.

- When a moved tag fails the build, R-286 against P5's exit criterion "a remote moving a tag between two builds makes
  the second fail, never change". R-286 says a tag resolves to a commit once, at the first fetch, that a load with
  every repository in place never uses the network, and that a fresh clone fetches a listed submodule at its recorded
  commit, "the only network use of a pinned project"; so no build after the first can learn that the tag moved, while
  the same requirement wants a build that fails naming both commits, "saying the tag moved upstream where it did".
  Options: (a) a fresh clone, the one build that touches the network, also resolves the tag and, when it names another
  commit, fails at the import naming both and saying the tag moved, R-286's "fetched at its recorded commit" and "a
  tag resolves once" amended to say so; (b) builds never resolve a tag again, the moved tag being seen only by `nya
  update`, which names both commits before moving the submodule, and the exit criterion restated as "never change";
  (c) every build re-resolves the tags of its imports, against "never uses the network". Recommended: (a), which keeps
  the exit criterion, gives "saying the tag moved upstream" a build that can see it, and keeps in-place builds offline.
  `r286_a_tag_moved_upstream_never_changes_the_checkout` asserts what every option shares, the in-place build passing
  offline and no build fetching or checking out the moved commit; `r286_a_tag_moved_upstream_fails_the_next_build_naming_both_commits`
  asserts option (a)'s fresh clone, one error at the import naming both commits and the move, and is rewritten or
  dropped if the designer picks (b).
- P5's exit criterion has the trust section count allowlists, R-341, but the allowlist files are R-138's, at P7, so no
  P5 program can allowlist a check. P5's gate asserts the kind is listed at 0. Options: (a) keep that and count one at
  P7 with R-138; (b) move the allowlist count to P7's exit criteria; (c) pull R-138's allowlist files to P5.
  Recommended: (b), the criterion then testing a count that can rise.
- R-341 has `std/test`, `std/check` and `std/bench` count by `meta.Diagnostic`s of severity `trust` from a `@check`,
  but no requirement names how compile time code makes one, only `meta.Diagnostic.error(span, message)` in examples,
  nor which field names its kind in the summary. Options: (a) `meta.Diagnostic.trust(span, kind, message)`, the kind
  counted by its `code`; (b) a `severity` argument to one constructor. Recommended: (a), beside `.error`. P5's gate
  tests it once decided.
- R-081 has the server check "the host's or the one the project's settings name", and no requirement names the
  project's settings or where a target is set in them. Options: (a) `build.nl`'s `add_executable` `target` field, the
  first executable's; (b) a file of the project's, a new public format; (c) the client's `initializationOptions`, an
  editor setting. Recommended: (a), no format added. P5's gate tests it once decided.
- P5's exit criterion has the trust section count holes, R-341, but a hole is `todo`, R-216, which the Plan places at
  P7, so no P5 program can hold one. P5's gate asserts the kind is listed at 0 and shows a rise with a second `limit
  none`. Options: (a) keep that and count a hole at P7 with R-216; (b) move the hole count to P7's exit criteria; (c)
  pull `todo` and `meta.hole`, R-216's first sentence, to P5. Recommended: (c), the hole being the first kind an agent
  adds and `meta.hole` a P5 `meta` primitive anyway; P5's gate counts one once decided.
- R-080 gives compile time code a step budget per top level evaluation but no number, and P5's gate needs one: the
  heavy constant of `r081_heavy_constant_never_blocks_*` runs some 10^8 interpreter steps and assumes the budget is
  above that, while `r340_eval_refuses_*` relies on it stopping a `limit none` loop. Options: (a) a
  `[compile_time] steps_max` row in `benches/budgets.toml`, 2^32 steps, overridable per executable in `build.nl`'s
  options; (b) a fixed 2^30; (c) size the heavy constant at a tenth of whatever (a) or (b) names. Recommended: (a),
  then (c), a budget being a budget row.
- R-324 has every command of the skill's table run in CI against an example, but `nya version`, `nya explain`, `nya
  update`, `nya lsp` and `nya mcp` take no program, and `nya lsp`, `nya mcp`, `nya watch` and `nya debug` serve until
  their input or the user ends them. P5's gate requires an example only of a command taking a path or `-in` file, and
  runs every line with a console of no input under a hang guard. Options: (a) keep that, a serving command's line
  ending at the end of its input; (b) let a skill line give its input, `nya lsp < examples/lsp/session.frames`, a
  shell form the gate then reads; (c) leave the serving commands out of the run. Recommended: (b), so a serving
  command's line still runs against an example.
- `nya fix`'s phase: PROJECT_SPEC, Plan, has `nya fix` come in P7 with the rest of R-001's commands, while the
  Decisions entry of 2026-12-22 on the week-1 CLI has `fix` exit 2 naming P2, and R-340 has `nya mcp` serve fix beside
  the query table that P5 closes. P5's gate leaves `fix` out of the MCP tools it requires until this is decided.
  Options: (a) P7, the Plan's, the Decisions entry corrected and P5's MCP gate adding no fix tool; (b) P2, the entry's,
  the Plan corrected and P5's MCP gate requiring a fix tool; (c) P5, beside `nya mcp`. Recommended: (a), R-141's edits
  being applied first by the editor's code actions.
- `SeededTest::seeds_nightly`: the designer removed nightly mode with "Remove, rehash", but the field still exists, so
  P5's two seeded gate tests set it equal to `seeds_full`. Options: (a) the rehash that removes the field drops it from
  P5's gate tests too, their hashes rewritten with P1a's; (b) keep the field. Recommended: (a).
- R-351 has `nya check` attach to the database socket "when it exists and run cold otherwise", and R-353 has a
  connection without the token closed and logged, but neither says what `nya check` does when the socket exists and
  its connection is refused. P5's gate reads it as cold, said in the summary. Options: (a) cold, saying so; (b) an
  error, exit 3. Recommended: (a), the check's answer not depending on the server.

## Last stop

2026-12-22: landed P4's gate commit, `test(p4): add the p4 gate tests and the public api they call`: 91 tests listed
with their phases in `tests/requirements.toml`, 85 at P4, and hashed under `[gate.P4.tests]` and the later gates'
tables; the `[speed]` and `[bench.hot_reload]` rows and the codegen stage's three new counters in
`benches/budgets.toml`. The seven branches' `watch` event fields are one schema, the harness column's simulated
program is `ProgramModel` beside the slot group's step-driven `SimulatedProgram`, and R-014's cold build test is the
cold build group's alone.

2026-12-22: assembled P5's gate commit from the eight reviewed groups (generics, compile time, reflection, macros,
scopes, packages, the language server and the harness column): 310 gate tests listed in `tests/requirements.toml`,
phase P5 but for R-086's enum test at P6 and its `@c_layout` test at P8 and R-256's two shape tests at P6, hashed under
`[gate.P5.tests]`. Merged away as duplicates: the harness column's `crates/lsp` (its stepped server is
`cli::LanguageServer`), its `r071_memo_identity_*` and `r290_serialize_constant_*` (P3's and reflection's tests hold
them), the language server group's four native macro and p99 tests (the harness column's hold them) and its
`r324_skill_command_table_is_the_clis`. The macros group's parked tests, all of `tests/frontend/exact.rs` (R-310),
`lang::r401_literal_*`, `expand::r209_attached_format_prints_a_bare_hole`, `expand::r209_print_line_formats_*` and
`check::r277_dynamic_array_*`, are left out of the gate commit, since `./ci` fails an unlisted failing test; they wait
on branch `wip/p5-gate-macros-prefixed-literals-and-std-core-templates` for the Result question. R-080's budget
error in `nya lsp` moved from P3's row to P5's, its exit criterion, Decisions.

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

2026-12-22: landed P3's gate commit from its seven reviewed branches (IR, lowering, control flow and tail calls;
numerics; text; compile time execution and constants; memory model; layout, literals, initialization and the C ABI;
the harness column): 155 gate tests listed in `tests/requirements.toml` and hashed under `[gate.P3.tests]` and the
later phases' tables, the shared test helpers merged (`line_of` over text or bytes, one `mode_run`, one trap status,
one `platform_real_captured`), one `fuzz::executors::LoweringBug` for every planted-bug path, `./ci` reading a listed
test of a nested part, `tests/backend/ir/opcode.rs`, by its module path. P3's later clauses are split into P5 to P10
by a dated decision; P3's CPU hours and the open clauses are under Questions. `./ci fast` prints `ci: PASS` with every
new fast-tier test `ci: open`; the 30 full-tier ones were run and all fail.
2026-12-22: landed week 2's name interner from `wip/intern`, `crates/harness/src/intern.rs`, its `[stage.intern]` row and its
throughput against a `Mutex<HashMap>`; the names are freed with their interner, and its gate counts interning only.
