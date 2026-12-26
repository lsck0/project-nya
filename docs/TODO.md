phase: P0
week: 1 of First four weeks
started: 2026-12-22
timebox_days: 28
designer_days: 0

## Now

The designer's request of 2026-12-25, word for word: "check the TODO and finish and land on master ALL PARKED
UNFINISHED WORK. The order in docs/TODO.md: Parked compiler branches, in this order: networking refactor, faster
lowering (39% fewer instructions in that stage), LLVM memory trial, build words, new overload resolver with the call
fixes, stack fixes." That is item 1 of Order of work: `net`, `lower-local`, `llvm-arena-trial`, `build-words`,
`resolver` with the rest of `fix-calls` written anew over it, and `fix-stack`, each finished, reviewed, gated and landed
in that order. The gate for this landing, the designer's words: "do only fast ci". Each branch lands on `cargo xtask ci
fast` and a fresh review; `ci full` is not run for it.

Where it stands, 2026-12-26: on `master` and `origin` are `net` (`cargo xtask same`), `lower-local`, the end of the two
tests that never ended (`fix/hangs`), `build-words` with the designer's "pik sane defaults" for its eleven choices,
`fix-stack` rebuilt (slot sharing, `N0051`), the `driver` bench back under its budget, and `llvm-arena-trial`. Left:
`wip/resolver`, then the rest of `fix-calls` over it; see Open branches. The designer's words on the last row it
missed: "Raise salsa.files to 69,290 with a dated decision and land it now".

The request before it, word for word: "good. now in a single workspace, FIX ALL.", every finding of the performance and
memory audit of `lib/std` and `lib/engine`, landed on `master` as ten commits. What it left to the compiler stands under
Open work: compiler, and the rest waits with the library.

Phase P0, started 2026-12-22, timebox 28 days. Week 1 to week 4 of the first four weeks are on `master`, and parts of
P1a, P1b, P2, P3, P5, P6, P8 and P10 landed ahead of their phases. Git and PROJECT_SPEC, Decisions, hold what each
landing brought.

What stands on `master`:

- `nya check`, `build`, `run`, `format`, `fix`, `bind`, `query` with `type`, `definition`, `references` and `symbols`,
  the first `nya lsp`, and the Neovim plugin. `nya build` and `nya run` link the shipped archives of SDL and raylib on
  `x86_64` Linux.
- The checker, the lowering and code generation for the core, templates, generics in instances, shapes, tags, `Result`,
  `!` and `?`, nested patterns, enums, tuples, vectors, constants, the vertex and fragment entries of a shader and
  `gpu.spirv`. What is missing reports `not supported yet: P<n>` or stands under Open work.
- `lib/` with `language/`, `std/`, `engine/` and `bindings/`. Only `core.nl`, `io.nl` and `meta.nl` are the trunk's own;
  most of the other files have never been checked whole or run.

What P0's exit waits for:

- The refactor of R-378, by the designer's decision of 2026-12-25. Its gate tests stay open until it lands.
- `crates/cli/src/bin/nya-sim.rs`, wanted before the gate's run. It does not exist, so `cargo xtask ci full` skips its
  step.
- `speedup_8` of `[stage.parse]`, still 0. The first `cargo xtask ci full` on the idle reference machine writes it.
- The gate's own run: `gate: P0` in the header and `cargo xtask ci full` on a quiet machine. It was never run.

Measured against the ceilings, 2026-12-24, on a loaded machine: 107,000 lines of the corpus took 1.2 s in `debug`,
`clang -O0` took 0.63 s for as much C. `nya check` makes 36,181 allocator calls per 1,000 lines, 23,323 of them in the
checker. The rule is none per item, so the compiler breaks it today and the refactor is what ends that.

The designer's orders by voice that are in force, of 2026-12-25, and the order of work they give: land what is open,
then the refactor, the compiler alone.

- "Yes, focus on landing all open work and focus on fixing all mismatches to the skills." and "Get it done to master
  ASAP." A worktree goes once its branch has landed, and in the end only `master` is open, here and on `origin`.
- The refactor of R-378 comes next, and no new feature before its wave 5 ends.
- "ignore the library so far. We only focus on the compiler." and "Good. Continue iterating only on the compiler." Work
  on `lib/`, the examples, the ports and shaders is listed below and waits.
- Crashes "are unacceptable and they need to be fixed": one is fixed before any other work.
- "Move forward mostly independently, [...] do best effort um, decisions for now." So what is open gets decided.
- "Yes, I want the README logo centered in the top" and "remove the "fence" from the readme command": the two changes
  of `README.md` that are ordered, landed. Any other is the designer's own.

At most three `cargo xtask ci` run at once: at a load above 70 a gate took 93 minutes in place of 35. What the designer
approved, three downloads and 5,400 lines for `crates/nya_native`, stands in PROJECT_SPEC, Decisions, 2026-12-25; LLVM's
arena raised it to 5,850, which the designer confirmed: "allowed to raise."

## Next

### Order of work

Every branch that was open on 2026-12-25 is on `master`, and the designer ordered a stop there. Next, each after a
review that passes and a gate:

1. The parked branches with open work: `resolver`, then what is left of `fix-calls` written anew over it.
2. The refactor's next waves, its lane of the type checker once every branch that touches the checker has landed.
3. The report of the speedup to the designer, measured on a quiet machine, allocations and threads apart.
4. The trial of TPDE for `debug` on Linux, R-294.
5. The rest of Open work, then the next unticked item of the phase. Library work stays parked.

### Open branches

`master` is the only branch, here and on `origin`. Unfinished compiler work is kept under `refs/parked/1225/`, on this
machine alone, each with its name, and `.git/branch-backup-2026-12-25/` holds a bundle. `git log master..<ref>` says
what one holds.

- `wip/resolver`, worktree `.claude/worktrees/resolver`, overloads in two passes, R-282: the eight findings of its
  second review are fixed, the scratch pools of all workers stand in one reserve, every bench row is in its limit
  (`check_ahead` 191.8M against master's 191.2M), and `generator` is 12,221 lines by the designer's "yes it can". Left:
  the `salsa.files` row raised to 69,290 by the designer's word, the rebase onto `master`, `ci fast`, and a fresh review
  of its performance commits, which no review has seen.
- `fix-calls`, the rest, written anew over `wip/resolver` once it lands. A11 and A22 are on `master` (fc21490d2,
  9d1f5c627). What master and the resolver's binary give today, `.git/findings-2026-12-25/land-fix-calls.md`: A9 `a9`
  and A10 `a10` compile and print `WRONG`; `a9b`, `a10b`, `a10c`, `a23`, `a23b`, `a24`, `a84`, `a84b` and `a98` are
  refused with N0009 or N0015 where they are correct programs. `a10d` is itself a parse error, N0003 at line 14, and
  wants a look; A85 has no program. The programs are in `.git/findings-2026-12-25/fix-calls-programs/`.

A branch whose content landed, was replaced or waits for a later phase is a ref under `refs/parked/<old name>`, kept
local. `git for-each-ref refs/parked` lists them, and `.git/findings-2026-12-25/branches.md` holds the verdict on each.
What is worth taking:

- First after the refactor: `wip/prelude-char` 810f15f00, `char`, R-108; then `wip/prelude-scalars`, its commit
  b131aafaf; then the four commits of `wip/prelude-format`, once files of `std/` load by need, R-258.
- `wip/editors` 898c198ea, Emacs and VSCodium, after the refactor: a first review, `properties grammar`, determinism,
  checklist, clippy. R-441, new on that branch, may be taken twice, and its VSCodium test adds about two minutes to a
  run.
- With the library: `wip/raylib-targets` 7a2df0537, its last commit alone; `wip/raylib-targets-waiting`, whose headers
  may now be downloaded; `wip/std-prelude-2`, until `or_error`, `map_error`, `String.bytes` and `String.copy` are ported
  from it; `wip/one-file`, which holds `examples/image`.
- At their phase, gate tests: `wip/p5-gate-macros-prefixed-literals-and-std-core-templates`, 18 tests that can be listed
  now; `land/gates` for P7; `wip/p8-gate-nc-ns`; and `wip/p9-gate-assembly` to `wip/p13-gate-assembly` with P13's two
  others.
- The rest is replaced by what landed or by a branch above, and may go: `part1-before`, `wip/p2-resolver` 503bcdda5,
  `wip/p3-values`, `wip/p5-char-t33`, `wip/p5-format-land`, `wip/p5-format-scalars`, `wip/p7-gate-assemble`,
  `wip/triangle-frontend`, which is not `wip/triangle-frontend-enums`, `wip/triangle-spirv`, `wip/triangle-sdl`,
  `wip/triangle-std-by-need`, `worktree-agent-a474f734f93d5f3b5` and `wip/text-logo`.

### The refactor: no allocation per item, flat data, all threads

Approved by the designer on 2026-12-25, PROJECT_SPEC, Decisions. The design is COMPILER_SPEC's: The memory system, What
the queries keep, Parallelism, One lowering in a build, and Gates of memory and threads. A step is ticked once it is on
`master`. A measurement is named after the wave it ends.

Rules. The waves are the order by default and no wall, but for wave 3: a lane that is done goes on with steps that touch
no border. No feature lands between wave 0 and the end of wave 5. At most three `cargo xtask ci` run at once, and the
agent that lands tests candidates on top of each other, since two lanes at 6% each pass alone and fail together; it
alone writes the counts of `benches/budgets.toml`. Every step passes `cargo xtask same --parent` and keeps the seeds,
fuzz targets and golden tests; one that changes what a seed draws lands alone. A visible order gets its golden test
before its map goes. A speed step may be dropped if no gate falls, a step against an allocation never. Threads cost at
most 3% at one thread, or it is a finding. A difference at 8 threads is a bug of the step, never a flaky test.

Lanes, each with files of its own: harness, syntax, names, which owns `database.rs`, fold, check, constants, lowering,
code generation, and driver.

Wave 0, ground, in this order:

- [x] Land the open branches.
- [ ] Each lane finds its findings again, since lines have moved.
- [x] The decisions entry and the specs.
- [ ] Two rows take the square of their length in time: a struct of n fields whose types each hold a count,
  `const S1 := struct { v: u8[c1]; };`, 4.6 s at 200 in a debug build, and counts attached to a type,
  `const Counter.N1: u64 = Counter.N0;`.
- [ ] Types whose instances double at each level and end, R-311: 30 of `const A0 := struct(T: type) { l: A1(?T); r:
  A1(*T); };` do not finish, as each layout is asked for alone. A bound for what one type leads to, as calls have.
- [ ] Found by the fourth review of the crash stack, `.git/findings-2026-12-25/review-crash-stack-4.md`, inputs beside
  it, and left for after the landing; the parent is the base it was compared with:
  - A row of 1,000 functions whose clauses fail one after the other gives a message of 12 KB, `flrow1000.nl`:
    `entry_failure_of` counts "is in error", and the row says "has no value", R-140, R-142.
  - `const f := fn(v: $T) requires f(1) > 0` is two errors, at the clause and at the call, `rc3.nl`, and a circle of
    counts through a clause is N0041 with an N0012 beside it, `rcn1_0.nl`; the parent gives one for the first.
  - 528 calls to the allocator for each clause that needs another, 388 on the parent, `crow100.nl` and `crow200.nl`: a
    list for each entry and each join, three for each body looked at, and tables that are trees.
  - No axis of the scaling gate and no bench holds clauses that need each other. Those that double and end cost 1.6
    times the parent, 4.2 G instructions at 12 levels.
  - A circle through n types, constants and clauses takes the square of n, `rccl400.nl`: 73 G instructions at 400.
  - In a clause a tuple type of more than 256 parts is refused, and inferred it is not, `tpclfin8.nl`.
  - A conversion of a tuple that doubles at each level, `(u8, u8)` to `(u16, u16)` 28 levels deep, is lowered leaf by
    leaf and does not finish.
  - Functions whose own walks meet several earlier ones that share more than 2,048 lists of arguments are counted anew
    for each, 4,096 lists at most.
- [ ] Several threads that meet one long row of counts, more than eight evaluations deep, may evaluate parts of it
  beside each other: 47,000 calls to the allocator more for 400 counts on 8 threads in one run of six, 60 percent. Each
  keeps what it found for all, and what a row needs has to wait, but one that waits for another may be waited for
  through salsa. The axis `nested_counts` runs on one worker until then, R-378.
- [ ] Found by the fifth review, `.git/findings-2026-12-25/review-crash-stack-3.md`, inputs beside it:
  - Which errors a circle through clauses gives, and how many, follows from the order of the declarations,
    `order-count-0.nl` and `order-code-0.nl`: 74 of 300 random programs with circles, 29 on the parent, R-142, R-198.
    `circle_meet` reports the circle met first.
  - The bound of 4,096 lists of arguments, R-311, narrows the language: a program of 5,000 calls whose arguments are
    written over `T` ends and is N0050, `grown_refused.nl`, where the parent accepts it. For the designer to know.
  - `order-code-2.nl`, 17 lines with a circle, takes 1.5 to 4 seconds, where 0.02 did before: the evaluation runs to the
    limit of 1 GB, N0048, before the circle is reported.
- [ ] Two suspected crashes, each with its failing test first: `shape_requirement` can meet itself through a signature
  and has no `cycle_result`, which salsa answers with a panic, read and not reproduced; and the case at
  `check/scopes.rs:310`.
- [ ] The gates with today's numbers, the counting allocator and the bench rows that are missing.
  - `cargo xtask same --parent master` ran whole on 2026-12-25, over the compiler itself, no file of it differing: 5525
    programs, 161,582 runs, built in 1 s, compared in 6,157 s; 1525 end with exit 0, 2138 with 1, 1862 with 2; 754
    stop at an error in `lib/`, 3246 at one of their own or a refusal; 51,020 objects and 11,711 executables
    compared, no difference. No program with C libraries was compared: `cargo xtask archives` had not run. Its first
    whole run found the file of `-compiler_trace`, which holds times, and now compares it empty. A run against a
    compiler change is still to come, with the first step of the refactor.
  - The scaling gate stands. Open of it: LLVM's own calls, which no Rust allocator sees, as the row `scaling.llvm`, by
    DHAT until LLVM's arena lands; the calls of `gpu.spirv` through a build, whose axis calls the library until P10; and
    the axis of requests, which one session thread serves.
  - Two calls to the allocator for each edit that evaluates a program's constants, which came with the ends of a long
    row of constants: `InstanceNumbers::number_add` fills `page_starts` and `numbers`, and `ConstantEvaluator::new`
    makes `states`, `crates/frontend/src/constant_order.rs`. They end with wave 4, once these lists are scratch
    columns.
- [ ] Measure: before the refactor.

Wave 1, local fixes, side by side:

- [ ] All nine lanes: a borrow in place of a clone and one lookup in place of two, with no change of format. The code
  generation lane takes the vectors of the C ABI shim here.
- [x] `memory.rs` with its Miri and model tests, by one agent. It lands without a caller, before wave 2.
  - [ ] Miri as a command of `cargo xtask`, run by `ci full`: today the one line in COMPILER_SPEC, Dependencies, is
    typed by hand. It takes 13 to 28 minutes and needs `$NYA_FUZZ_TOOLCHAIN/bin` first on `PATH`, `RUSTC` and
    `RUSTC_WRAPPER` unset, a cache directory of its own through `XDG_CACHE_HOME`, and `MIRIFLAGS="-Zmiri-tree-borrows
    -Zmiri-ignore-leaks"`.
  - [ ] How text shared by threads uses a `Span`, to be decided before the lane of names starts: `Span::start` gives a
    raw pointer, which only `nya_native` may read through, and `OwnedColumn::over` covers one owner alone.
  - [ ] A mapping of its own for each take under the address sanitizer, `Memory::try_take`.
  - [ ] The clone, drop and append of `Rows` under `shuttle`, from P4, when the harness has it.
  - [ ] The mapping calls of another host, `mod pages`: the file refuses to compile for any but 64-bit Linux, and
    `harness` needs it, before a compiler for Windows, R-301.
- [x] The spike of LLVM's arena: the output is equal with it on, protected and without the teardown over a generated
  corpus in `debug` and `release`,
  `tests/determinism.rs::r378_build_is_byte_equal_with_llvm_arena_on_off_protected_and_without_teardown`, and a
  pointer that survives a reset is unreadable, `llvm_arena::tests`. Kept states without a known way out: one, LLVM's
  two pass timer groups, which are made before the first arena opens. The test builds one corpus of 40,000 lines under
  4 settings in 2 modes; a run by hand of 4 seeds of 60,000 lines at 1, 8 and 32 threads in both modes gave equal
  executables too. The 529 programs of the trial's corpus were not run again.
- [ ] A `cycle_result` for `variant_order`, if a cycle is found that its head is met at: the cycle tests of eight real
  threads over a union and an enum pass without one.
- [ ] Measure: after wave 1.

Wave 2, threads, in this order:

- [x] `batch_run`, with the bound for the calls that do not grow. Open of it:
  - `salsa_calls_per_handle_max` lets one salsa call per item pass that only several threads make: the axes hold 200 and
    400 items, the bound 588 calls. Either the growth from n to 2n is held at several threads, or the axes grow. That
    bound and `check_calls_per_worker_max` are measured maxima with a margin, so chance can fail them.
- [ ] Borrowed answers, and cache hits counted for each handle. Measure.
- [ ] The run ahead over declarations, instances, constants and names, with the serial walk before the first report. It
  stands but for the names used of outlined files, step 1 of Checking on all threads, which one thread still finds.
- [x] The reports of the files in parallel, with the serial fold of a file's declarations. Open of it: the test that
  they overlap compares the times of a trace and tries 20 times, where Gates of memory and threads asks for a meeting
  point, and the constants of a level are not in its list.
- [ ] Lowering in ranges, and beside it one lowering job for each file. The ranges of a check stand, those of a build do
  not.
- [ ] What the threads cost in memory, measured 2026-12-25 at 32 threads against one thread before them: 513 for 487 MB
  over 73,000 lines, 406 for 225 MB over 10,000 constants, 111 for 87 MB for an empty program.
- [ ] Still on one thread: `phase_awaited` in `nya fix`, `import_candidates`, and `declarations_held` of the walk.
- [ ] Measure: after wave 2. It says whether threads wait at the signatures, and gives the first real speedup of checks
  at 8 threads.

Wave 3, borders, by few hands while the lanes touched wait:

- [ ] The views `TreeView`, `BodyView`, `FunctionRef`, `ModuleRef` and that of values: about 267 uses of the tree, 157
  of bodies, 81 of functions and 77 of values.
- [ ] Measure: after wave 3.

Wave 4, scratch, all lanes side by side:

- [ ] Each stage's arrays move into scopes, with the tables of names, lists and types.
- [ ] Exact numbers, by one agent over the syntax and check lanes.
- [ ] Measure: after wave 4.

Wave 5, kept answers, by lane, the last two in order:

- [ ] The file and its copies; the lookup tables; signatures and bodies; fold and templates; constants; `ProgramIr`; the
  tables of code generation.
- [x] LLVM's arena, landed with LLVM's teardown kept, behind `NYA_LLVM_ARENA`.
- [ ] One lowering in a build, after `ProgramIr`. First a test, before any change: a function nothing reaches with too
  large a frame, one nothing reaches whose lowering raises a phase, and both beside a missing `main`.
- [ ] The rows of diagnostics, last.
- [ ] Measure: after wave 5. A peak above 1.18 GB at 843,005 lines puts a bounded number of files between lowering and
  code generation, at the cost of a second lowering.

Wave 6, the rest:

- [ ] `nya fix`, `nya format`, the dumps, the editor's queries, the language server, SPIR-V and the bindings, the macro
  rounds of `nya bind` among them.
- [ ] The arena tried around `nya_c_abi_classify`, and whether the language server renews its database, by the seeded
  long session.
- [ ] Measure: after wave 6. Every gate test of R-378 passes and P0's exit no longer waits for them.

At each measurement: the time at one thread, for work and allocations, the ratio of one thread to n within one commit,
for the threads, and their product, on an idle machine with pinned cores, ten runs. The numbers of 2026-12-24 are of
another tree on a loaded machine: they are quoted, never subtracted from.

Only a measurement can settle: whether the 802,000 allocator calls counted for lowering are one lowering or both; LLVM's
share of its 1,121,000; the 64 items of a range; whether the counts of shared answers are still felt once answers are
borrowed; and whether copying the target machine's image beats making a new one.

Left as it is and to be reported apart, since changing it changes behaviour: a receiver checked twice, duplicate rows of
callees, and what `bits_make` and `elements_make` do.

Open points that later work must settle:

- R-015's gate test `r015_only_the_link_waits_on_the_whole_program`, P4, does not fit a list of ten waits. It needs
  another content, holding the list of Parallelism, and another name.
- The machine code cache of P4 needs each function's hash in a build. Either the one lowering gives it, or
  `function_code` is asked, which would lower twice; R-017 and R-381 are to say which.
- Salsa's exit criterion first fuses `body_check` into `function_code` for `nya build`, but a build no longer asks
  `function_code`. COMPILER_SPEC, Salsa, with a fence around it, needs another first step.
- Modules between jobs and LLVM's arena: the arena is reset at the end of a module's part, while COMPILER_SPEC,
  Backends, lets modules pass between jobs as LLVM IR in memory. For `debug` and `dev` that sentence is to go or to say
  that one job makes and compiles a module, from the refactor on. How a unit of `release` reaches ThinLTO without IR
  that outlives its part is open, P10.
- The peak of IR memory in a build has no budget: all functions' IR lives at once, 131 MB of instructions at a million
  lines, the other columns not measured. The measurement after wave 5 sets the row.

The ceilings of R-014 are judged for each program by wall time on the reference machine; instruction counts only help to
find the cause.

### Open work: compiler

Raw findings and reviews that are not repeated here, since this file is public. Each open item they lead to stands in
this file:

- The build words, PROJECT_SPEC, Decisions, 2026-12-24: `lib/std/build/` holds what a build program states, the reader
  of its words and the default program. Left to P5: running a `build.nl`, the words of a project's own, the formatter's
  two settings, and the server reading its settings, whose rule of which `build.nl` a file belongs to is R-442's. The
  build programs under `examples/` call `default.line_read` when they come, since a word nobody reads is a usage error.
- The `r014_` tests of what a lazy run generates expect a function generated at its first call, while R-069 and the hot
  reload steps of COMPILER_SPEC say the first call into a file generates the functions of it that the program reaches,
  in one module. The commit parked under `refs/parked/1225/wip/build-words` has the form of the tests that holds: the
  functions that never run stand in a file of their own, `cold.nl`.
- `.git/findings-2026-12-24/audit.md`, the audit of `crates/`: 141 findings, A0 to A140. None is fixed on `master`.
  `wip/fix-crashes`, `wip/fix-calls` and `wip/fix-stack` name those they take, and the rest have no fixer.
- `.git/findings-2026-12-24/error-messages.md`: 59 causes of a bad error message. Four are on `wip/fix-crashes` and 55
  have no fix. 5 to 18 are the parser's and can start; 3 and 19 to 24 wait for `wip/resolver`.
- `.git/findings-2026-12-25/architecture.md`: 25 rules of the skills broken and 6 in conflict with the specs.
- `.git/findings-2026-12-25/code-style.md`: 22 broken, 2 in conflict.
- `.git/findings-2026-12-25/copy.md`, the texts a user reads: 9 broken, 4 in conflict.
- `.git/findings-2026-12-25/documents.md`: 11 broken, 6 in conflict. Answered by what landed.
- `.git/findings-2026-12-25/testing.md`: 23 broken, 7 in conflict.
- `.git/findings-2026-12-25/tooling.md`: 15 broken, 4 in conflict.
- `.git/findings-2026-12-25/data-oriented/`, seven reports on where the code is not data-oriented: 35 findings that no
  step of the refactor covered and 37 local ones.
- `.git/findings-2026-12-25/refactor-order.md`, the seven reports merged into the waves: 104 steps.
- `.git/findings-2026-12-25/review-project-root.md`: 6 findings.
- `.git/findings-2026-12-25/review-batch-and-log.md`: 4 findings, B1, B2, S1 and S2.
- `.git/findings-2026-12-25/review-threads.md`: B1 is fixed, T3 and T4 done, and T1, T2, T5 and T6 stand under Wave 2.
- `.git/findings-2026-12-25/review-codegen-and-constants.md`: 1 finding, K1.
- `.git/findings-2026-12-25/review-simulation-2.md`: 8 findings, 7 fixed; the fifth is the entry after this list.
- `.git/findings-2026-12-25/branches.md`: the verdicts on 35 old branches.
- `.git/findings-2026-12-25/fix-calls-programs/`: 25 programs that show findings of the audit.

- `nya fix` under two faults at once, in the simulator's model alone: the last sync of a directory fails with `EIO`, the
  run renames the old texts back and syncs nothing after that, and a loss of power may then leave a file with its new
  text and no old one beside it, in a program of two versions. 4 of 2,921 ended runs showed it, among them seed 81 ended
  at change 22 with `SyncError` at 120 in a thousand. Each file stays whole, and the model loses each name by itself,
  which a file system that keeps the renames of a directory in order does not. To decide: a sync after the undo, or the
  old texts left beside the files when that sync fails too.

Left by answers of the designer, PROJECT_SPEC, Decisions, 2026-12-24 where no other date stands:

- A clause's phase. Gate tests that hold clauses of two phases are to be split:
  `r112_strings_have_no_concatenation_...`, `r335_semantics_fixtures_...` and the two `r349_reference_mode_...`. Tests
  of the clauses that P2's row gave to P5 and P6 on 2026-12-25, R-140, R-141, R-144, R-272, are listed there. The
  adapters of `std/iter` that take only `#pure` steps, R-391, have no phase.
- Tests of the faults that were given a phase: a cancelled request, P2; running out of memory, P3; a refused spawn of
  the executor and an edit that races a build, P4; a refused spawn of a runner, P8.
- `cpu_hours` of `[gate.P1a]`, `[gate.P1b]`, `[gate.P2]`, `[gate.P3]` and `[gate.P4]`: each after its first green `cargo
  xtask ci full`.
- Chromium and Firefox pinned in `devenv.nix` and COMPILER_SPEC, Dependencies, with P3's gate test of `first_light` on
  `wasm64-web`.
- The checker refuses `$s: scope`, R-051, and imports of one C symbol that differ in their C ABI, R-057, R-325, which
  `wip/sdl-scope` brings. `some` stands first in `Option`, in `lib/language/core.nl` and `lang.rs`, R-034.
- `nya format` spaces a range, R-004, with golden cases. A lone `}` in an f-string is an error, R-281, in `syntax.rs`
  and `lib/std/text/hole.nl`. `0XFF` and `1E9` are errors with a fix, R-262. `convert.round_nearest`, R-031.
- Symbols, R-025, R-065: the name of an instance made for a closure, and the prefix `vendor:`. A fresh clone notices
  that a tag moved, R-286.
- A golden may name its command in `<code>.command`, R-145: the three runners of `tests/diagnostics.rs` read it, and
  `N0021`, `N0027`, `N0028`, `N0029`, `N0046` and `N0047` get their goldens that way.
- `tests/frontend/meta.rs` reads `.padding_after` in place of `.padding`, R-072. `c_fn(fn(...) -> R)`, R-201: neither
  the checker nor the lowering makes a `c_fn` value of a literal without captures or of a named function.
- The inlay hint at `!` and `?`, R-036; `meta.Diagnostic.trust`, R-341; `text.holes` and `meta.parse_expression`, R-195;
  `meta.Location`'s function, R-242; `iter`'s P6 test whose `Countdown` attaches its own `walk`, R-194; a hot reload
  that waits for every thread, R-019.
- R-081 says since 2026-12-25 what `nya check` alone shows, since `nya lsp` lowers nothing; its generated test has to
  except that, and a comment in `tests/session.rs` still says that this waits.
- The port table of R-190 needs its two rows in the code that reads it, and `PROBE_FILES` of `tests/fuzz/oracle.rs` P3's
  file and P5's.
- 2026-12-22, a `.` in the name of a file, R-306: whether the loader refuses it was not tried.
- 2026-12-22, a trap inside `std` names the innermost frame outside `std`:
  `r231_removing_from_a_container_during_its_walk_traps_through_assert` still expects `lib/std/list.nl`.
- 2026-12-22, the step budget of 10^9, R-080: whether P3's tail cycle of 10^8 calls,
  `r390_tail_cycle_and_self_call_run_in_constant_stack_in_the_interpreter`, fits was not measured.
- The ceilings of 1.5x C run time and 1.5x clang compile time in `release` and 2x in `debug`, R-014, have no row in
  `benches/budgets.toml`.
- Typed literals are written `let a := Type.{ ... }`; about 2,550 places in nya code have the old form. A `defer` of one
  statement takes no block, which `nya format` is to fold. Both after the refactor.

To build: what the specs say since the agent's entries of 2026-12-25, PROJECT_SPEC, Decisions, and no code does yet. A
gate test that changes with one is named again, in that change, by a line of its own in the entry; `cargo xtask hash`
writes its new hash.

- Loading, R-258: an import in a file of `std/` that is followed only once a reached declaration names it. To be
  narrowed in that change: a directory's scope is made of its files' stated names, R-021, so each of its files is still
  read for its first line; and an import whose scope declares free operators, foreign attachments, `@implicit`
  conversions or literal functions loads as today, with the file that states it. Which imports those are must be known
  without reading the imported file: a mark, a list that a test checks, or loading every import of a reached file that
  has such uses.
- P3's probe, R-191: `tests/fuzz/oracle.rs::r191_arena_and_pool_probe_equals_its_c_twin_for_100_seeds` moves to P5 in
  `tests/requirements.toml`, and P3 gets a test that ports a small file of the mathematics.
- LLVM's arena without the teardown: the test that both outputs are equal stands and passes, `forget`; the teardown
  goes when the designer takes it, R-378, for about one more point of the build's instructions in `debug`.
- Parsing: `{`, `;` and `}` as space, R-257; `pub` on a forward declaration, R-256; the place of `//!`, R-122; a field's
  initializer, R-219; the name of a `OneOf` payload, R-120.
- `nya format`: a list whose last item holds a block keeps its first line, R-004, with golden cases and
  `lib/language/core.nl` laid out anew.
- The grammar, R-007, R-402: a hole's content as an expression, and `scanner.c`, which needs its row in File system
  structure and its copy in the tests and in `:Nya parser`.
- Inline assembly and `@naked`, `@interrupt`, R-241, R-180, P8.
- `std/re` and the literal functions of an import, R-195; the order of `meta.Variant`, R-211; a closure refused at its
  argument, R-311.
- The arm of the wrong type told at its value, R-143. An unwritten slot at compile time, P5, and the tests over
  `-compiler_dump llvm` for `freeze` and an index's sign extension, R-277, R-278. A hole as an index is a `u64`.
- `lane <n>` in a trap's message, P7, R-032. A copy that moves its padding, R-330. A pointer to an empty type in the
  coverage of a `switch`, R-060.
- FastISel, R-294: `codegen.fastisel_fallbacks_apart` counts the listed shapes, and the tests of
  `tests/backend/codegen_llvm.rs` hold every other at zero. The narrow float conversions run at a wider signed integer,
  and leave the table of shapes with it.
- Tests: `golden_render` with `std/` and `.read_fails`, R-145; `command_line(input, run)`; `[mutants.backend]`;
  `BENCH_PREFIX` of `tests/checklist.rs` for `compile_<file>::<input>`; `[stage.render]`; the test of `!`'s cold path,
  R-036. The narrower of each doubled pair of P2 goes once both have run, R-003, R-014, R-309, R-346, R-381.
- The language server publishes an open file's own errors first and the whole program's after them. Its tests that take
  the first publish as settled are named in the entry of 2026-12-22 on `didChange`.
- `limit depth` counted per thread, R-067, P5.
- `nya query`'s summary with `stale`, R-336, and `nya check` that runs cold when the socket refuses it, R-351. The
  warning of a function that calls itself directly, R-144.
- One table of expansions for the compilation, R-271. A root of `std` that never inlines `main`, R-248. `nya develop
  cc`, R-191. The socket and token removed at every exit, R-353. The cache's header, R-017, P4, target features in its
  key at P5. `[revision N]`, R-018, R-242, P7.
- The target of `build.nl`'s first executable in the language server, R-081, and serving commands with their input in
  the skill's lines, R-324, both P5.
- The gate `reservation` for the growth of arenas, in the axes of `refactor/gates`. The rule on assertions and overflow
  checks in `release`: each one that costs a row more than 1% moves to the debug and fuzz builds and to `nya-sim`.
- Comments that say "TODO.md, Questions" in `crates/` and `tests/`, among them `syntax.rs`, `tests/session.rs`,
  `tests/incremental.rs`, `tests/cli/commands.rs` and `tests/fuzz/executors.rs`, now point to nothing.

New public syntax, which is the designer's to set. Each waits for the refactor's end and then for the designer's word;
until then the specs stay as they are:

- `-record <file>`, a fifth field `record: ?String = .none` of `cli.Diagnostics`, R-178, with which a built program
  writes the recording that `-replay` reads. Recommended, at P10 with `replay`: without it only `nya run` records.
- `@grammar("sql")`, a mark on a literal's function that names the tree-sitter grammar the language server colours the
  literal by, R-195, which says "the grammar the function's module names" and no form for it. Recommended: the mark, and
  plain text for a literal without one.
- `meta.payload(value, variant)` and `meta.elements(T)` in `std/meta`, R-237, which read a union's payload and walk an
  array's elements in an `induced` function. Recommended: both, since no primitive does either, and
  `r237_program_shape_induced_over_parts` covers structs, tuples and attachments alone until then.
- The inlay hint `allocates` behind an operator marked `@allocates`, a fourth kind under `nya.hints`, R-193, R-437.
  Recommended: the hint, since R-193 has the server mark every use and names no way to see it.
- `induced` for a shape that requires several functions or a constant, R-237, as `Monoid` with `empty`: the text shows
  the form of one function alone. Recommended: a struct literal of the shape's functions, each generic over the member.

Tests, gates and tools:

- The wall time of `cargo xtask ci fast`: 1,281 s at a load of about 90, 504 s of them the slow tests and 291 s the
  comparison with the parent. The gate keeps its whole seed and input budgets, so the time has to come from elsewhere,
  first from those two.
- The `SimulatedExecutor` runs each job to its end on one OS thread, so no seed shows one query waiting for another
  thread's run of it, or what a waiting thread is told when that run panics. Such a fault passed every simulated
  session. Two tests on real threads cover it, in `crates/frontend/src/database.rs` and in
  `crates/lsp/src/language_server.rs`.
- `DISALLOWED_EXEMPT` in `xtask/src/main.rs` still names `log.rs`. The golden case
  `s24_r014_unreached_function_still_checked` expects `N0142` where the compiler gives `N0008`. No test compares
  `lang.rs` with the specs' table of items.
- `tests/diagnostics/` has no golden for `N0002`, `N0014`, `N0018`, `N0022` to `N0026`, `N0041` and `N0051`, among
  others, R-145. `N0002`, `N0014` and `N0022` wait for `golden_render` with `std/`, `N0018` for the overload choice of
  R-186.
- R-004 and `r007_parse_differential_accepts_alike_on_generated_and_mutated_source` wait for
  `fuzz::model::first_light_case`, which answers "not supported yet: P1a". R-262 waits for the checker's literal rules.
- P1a's exit has clauses no gate test holds: `first_light` equal to its C twin; `hello` to an object for every target;
  `inkwell` and `llvm_sys` found in `crates/nya_native` alone; the scan of emitted IR for `nsw`, `nuw`, `exact`,
  `inbounds` and `noundef`; `benches/compile_cold` with its fallbacks and the two times of `cargo build`; the generator
  reaching each node kind, opcode and code 100 times; the trap of a core `loop`'s `limit`.
- The rows of R-046, R-120, R-211, R-212, R-236 and R-253 at P5 list no P5 test, so `cargo xtask trace` fails once P5 is
  the phase. The phases of R-408's, R-177's, R-035's, R-036's and R-060's golden cases follow the Phases table in the
  change that lands them. `tests/golden/language.md` waits for the cases that the entries of 2026-12-23 name, those of
  R-304 at P8 and of R-092 at P10 among them.
- R-309's mutation suite: a deleted `;` whose statement goes on on the same line passes with a suggested `;`. The
  generators in `tests/diagnostics.rs` and `tests/frontend/diagnostic.rs` still count every `;` as certain.
- `MCP_WORDS` of `tests/cli/queries.rs` gains `"fix"` at P5, R-340, with its comment and the test's hash.
- The generator of programs, `crates/fuzz/src/generate.rs`, needs P1a's typed value model, R-346: divisors, shift
  amounts and loop guards are drawn without control of their range, so programs trap early. Then `check` judges its
  programs and retires its own rules, and the interpreter and both builds run them. It draws no `not` before `(`,
  `.name` or a prefix symbol, no constants, no pointer types for the coverage of a `switch`, and no `quote` with a `let
  ... else`. No generator writes struct literals, blocks or loops as an index.
- Before the speed gates of P4 the corpus' root has to reach every function: a unit's `main` calls only some, and a
  build leaves the others out, R-197.
- A property that applies each edit a diagnostic of an expansion offers and parses again, `tests/properties.rs`.
  `parse_print_parse_equal` over 10,000 seeds of `program_generate`. The `parse` and `format` benches still take one
  hand-made input beside generated ones, and a change of input is a budget change.
- `language_server`'s fuzz sessions load a document's program three times, 15 s for a file of `std/`, so it starts from
  `examples/` alone. `cargo xtask fuzz-smoke` keeps what each run found and replays it before it looks at its time, so
  in an old worktree a target meets the kill at 100 s without a fault. It wants a bound.
- No test holds the end of a crash's echo in the language server, `READS_MAX` of `Shared::read`, nor a phase that
  `language_items` keeps, R-073, since no form is left that stops that query.
- `r014_frontend_over_a_million_generated_lines_under_one_second_on_one_core` writes its corpus in each `cargo xtask ci
  fast`; its share of the time is not measured.
- `xtask`: `vacuous_tests_report` misses an added test that cargo's own configuration hides on the parent;
  `not_run_line` counts the shuttle test but names a command that leaves it out; `change_parts_list` fails a later
  branch for a loosening that landed without its entry. The shuttle step skips only the shuttle tests, so two open P4
  tests on the watcher print `ci: FAIL` there in place of `ci: open`.
- An output event ends where one read of a pipe ends, so `r063_caller_default_...`, `r186_return_type_overloads_...`,
  `r031_std_convert_...` and `r043_std_convert_...`, which compare an event for each write, have to join its texts.
- `-completions` for bash, zsh and nushell, COMPILER_SPEC, Dependencies. `RealEnvironment::variable` reads a variable
  that is not UTF-8 as absent; decide whether it is an error, as for `Environment::arguments`. The `mutate` bench does
  not gate `mutation_run`.
- `expand.rs` and `codegen_spirv.rs` have not been swept for the rules on readable Rust.

Parser, names and constants:

- A parameter's default, R-063, P2: the parser reads it and `nya check` reports P2, or P5 for a macro. Its seven gate
  tests are listed. Missing, 1 to 4 being the core:
  1. a default read with the signature, and the error for one that is not trailing, R-143, or that stands in a function
     type or a forward declaration, R-256;
  2. a call that leaves out trailing arguments, the error where it fits two overloads, R-186, and for a function value;
  3. a default checked once in its own scope, whose edit checks again the callers that leave it out, R-016;
  4. its lowering at each call, a trap of it naming the call, R-121;
  5. the same for generic and attached functions, operators, a variadic parameter, R-209, and macros;
  6. `meta.caller()` as a whole default, and the error for it anywhere else;
  7. the error for a named argument, with its help to take an options struct, R-117.
- Two functions that only their `requires` tell apart, R-186, as `text_give` and `data_give` of
  `lib/std/console/call.nl`, are N0030: `function_duplicated` compares parameter and result types alone.
- `const u8.zed := fn(a: u8) -> s32 { ... };` written twice in one file is accepted, R-186, which wants N0030: a scalar
  is no declaration whose members `function_duplicated` looks up.
- A forward declaration, R-256, is `N0019`, and a body of one expression, R-219, is not supported yet, P6. Pattern
  names: an `as` in a user's form or in a call that is no variant, and `.width = w`, are not judged yet.
- A statement that may not stand at file scope, `let k := 1;`, is two `N0003` at one byte, and the declaration before it
  is silenced. A reserved word as a name, `const if := 1;`, silences every unknown name of its file.
- An operator in a type but a prefix `*` or `&`, as `-u8`, ends the check as not supported without a place.
- `..value` in a struct literal, R-280: `N0003` for it goes, with the test
  `parse_refuses_another_value_s_fields_in_a_struct_literal`. A `\` before a line end joins the grammar's
  `escape_sequence`, with a corpus case.
- A private declaration added to a file checks again every body that names one of its public ones, since a name holds
  the file's whole `DeclarationTable`: 1,002 `body_check`s for 1,000 callers. It wants a public table of its own.
- A mistake in a file of `std/` makes the check read the program twice, which no bench row measures. The defaults of
  `std/`'s structs are checked again in each pass; a query of their own ends that.
- Constants of struct, array, vector and slice type, R-070. Open: a count that calls a function; a constant with a
  function value for a `$step: fn(...)` parameter; a `$step` named in a list for a slice, P5; `char`; a count over
  compile time parameters, `u8[M + N]`; independent constants in parallel, R-015; a `b8` constant named by a `b1` one,
  P2. Equal data is copied where a pointer reaches it, so `&FAR` and a `NEAR` that is `&FAR` differ. A constant's
  alignment is guessed from its size, since `interpret::Object` does not say it.
- The evaluation of constants, `constant_order.rs`, R-070, R-080: suspended evaluations hold an entry for each callee
  outside the byte budget, 532 MB for 10,000 constants through one function; a constant in a circle of names is
  evaluated twice; a chain of counts costs the square of its length; counts in functions' locals nest evaluations to a
  depth the program chooses, and a deep one ends the compiler. NaNs or pointers past a slice's `count` stay as they are.
- The memory that the interning walk of constants takes, a few entries for each element of an array of structs with
  floats, stands outside the byte budget of R-080.
- At P2, with R-261: an integer literal past 65,536 bits in an untyped constant, R-262. `exact.rs` holds the bound;
  whether the constant reports it was not checked.
- At P3 the bitcast of a float, for `to_bits`, `from_bits`, `infinity` and `nan` of `f32` and `f64`, is missing, and so
  is a type as an attached constant, `u8.Bits := u8`, which `lib/std/convert.nl` reads as `T.Bits`.
- `names_lost` does not tell a name bound by a pattern at file scope, P6, from one a syntax error lost, so a caller that
  evaluates before the check sees `Code::Broken` in silence. It wants a test that expects `Cause::Awaits("P6")`.
- `instance_symbol` writes a function's symbol and each callee's into every `FunctionInput` twice, a quarter of
  `[stage.constants]`.
- `minimum` and `maximum` of each number type, R-185, are missing from `core.nl`; they stand on `wip/prelude-scalars`.
- `const L := 0755;` in error reads as no number, so `case L {` is also `N0030`, `names_number` in `patterns.rs`.
- A cycle through a type or a body, R-198, is told by the shortest way of names, which may name calls in place of the
  constant between them. `references` may miss a C import whose symbol holds a dot, `symbol_find` in `query.rs`. A
  template's quote answers no `definition`, `type` or `references`, `names_build`.

Types, calls and generics:

- Open fault, an entry of the program that only the back end refuses passes `nya check` when nothing takes its SPIR-V,
  against the rule that every declaration of the program is checked. The input, which has to be an error at `refused`
  and exits 0: `const gpu := scope "std/gpu"; const Far := struct { at: *f32x4; }; @shader(.vertex) const refused :=
  fn(@gpu.uniform(0) far: *Far) -> @gpu.position f32x4 { return .{ 0, 0, 0, 1 }; }; const main := fn() { };`. With
  `const MODULE := gpu.spirv(refused);` beside it the error is reported.
- A generic body is checked in its instances alone, not once at its definition against what its `requires` grants,
  R-084, three gate tests `r084_...`. So an arm that is dead in every instance is not reported, R-046.
- `requires`, R-084, R-222, R-240, reported as P5 or wrong today: a field or variant of a type constructor typed
  `T.Item`, or by another constructor whose clause is evaluated; an entry over run time values; a shape on a type's own
  parameters or on a type attached to `Self`; a type attached to a constructor by its parameter; the clause of a
  function without a body, R-256; an argument typed `T.Item` before the one that binds `T`; `T == u32[]`; a membership
  under an `or` or a `not` met by an attachment that is not `pub`. Clauses `T != b1` and `meta.kind(T) is ...` of a
  constructor are not asked of the instance, so a wrong argument passes. An attached type written out, `u32[4]` or
  `?u8`, is read as a value.
- Errors to repair there: a body that meets a shape through a private attachment is refused in the instance; a function
  in error that a clause and a body call has its error twice, R-380; an error for a `T.Item` names `$T.Item` and not the
  type; `T == Missing` gives a second, false error; a generic function passed to a `$` parameter whose `requires` fails
  is `N0009`, without the missed entry, R-052, R-373.
- Tags: `meta.tag_find` on fields and parameters, `meta.tagged`, `tag_span`, a tag type's `check` and `label`; a tag on
  a `let`, an enum value or a parameter of a generic or lambda, P5. Tags of an outlined file of `std/` are checked only
  where it is read whole.
- P5, reported as such: a constant or function literal in a body that names a compile time parameter around it, R-210;
  `{x:?}`, R-209, for want of reflection.
- Instances past 64, R-311: `limit depth N` and the whole chain of instantiations in the error. A value argument that
  grows, `f(n + 1)`, needs its bound in the same change that brings it, P5: its types do not nest. The bound of a
  function's arguments, 128, follows the deepest `limit depth N` once the checker reads one.
- An argument that never gives a value fits no overload, `values[{ stop(1); 0 }]`, against R-060. A receiver reached to
  be written keeps the reading `(_[_])` in `CheckedBody::callees`, so a function nothing calls is lowered. A template's
  operand is reached to be read, so a quote that writes it is an error, R-268.
- `b8.(OFF)` over an untyped constant and `b8.(true and false)` are `N0011`, against R-044 and R-261. The conversions
  between `b1` and `b8`, R-115, are P2's.
- `values[index] += 1` over a type that attaches `(_[_] = _)` is P2, R-116, R-326. The way agreed: the receiver's
  address and the index go into locals, both calls read them, and a conversion stands after the read. The rows this adds
  count in `rows_extra`.
- Shifts, R-116, P5: `1 << n` takes no type from a conversion, `u64.(1 << n)` is `N0042`; a call's parameter and a
  range's other end give one. `math.shl_exact` and `math.shift_right_arithmetic` do not check yet; a count that shifts
  bits out reports P3.
- `Result`, `!` and `?`, R-035, R-036, P5: `Result.(_!)` takes no `meta.caller()` and calls no `propagated`; `or` and
  `or_error`, R-034; an error union inferred as `Result(T, _)`, R-253; conversions through the parts of an array or
  struct, R-279; a bare `.none` arm, R-120; a `main` that returns a `Result`; the stopping path out of line; an
  `induced` without `requires`, R-237.
- Unions, R-118: `Shape.circle(...)` through its type reports P3 in a body; `const DOT := Shape.point;` and
  `Option(u32).none` are errors of a valid program. `r118_union_values_are_variants_and_payload_variants_are_functions`.
- Patterns, P6: struct, range and string patterns, and nested patterns in the interpreter. Enums: a value that needs the
  interpreter, an unnamed integer of an open enum as a pattern, `E.from_value` as a function value, `Hashable`,
  `Equatable` and `Ordered`, `meta.Variant`; the language server finds no declaration of an enum's value or a variant;
  enums in a `.ni` file, R-086. Tuples: a `let` pattern of a union's one variant, `b1` parts, tuples as constants,
  conversions in the interpreter, `==`, R-237.
- Vectors, P3: a vector among an array's values, `.{ position.xyz, 1 }`, R-045, whose row lays its lanes out. A struct
  whose field passes the largest size and takes a default is reported twice, R-142.
- An arm that never runs, R-197, `check/dead_arms.rs`: a function declared in it is still checked and its instances
  made; a constant only it names is evaluated; `requires` over values, `build.target` and `build.mode`; an `asm` block
  for another architecture; the arm of an `unroll for` copy, R-075; and shaders keep both sides.
- `constant_diagnostics` reads the failed constants of the whole program for a file with a generic function or a
  capturing literal, so an edit anywhere verifies them again, R-016.
- `generic_value` of `check/scopes.rs` reads the members of a struct or a union that a declaration writes. Once
  `const G := made();` binds a macro's generic, R-255, P5, it has to read those of the expansion, or a cycle through
  `G` is told as a row that is too long.
- Codegen still calls the allocator about 53 times for an added function, 64 for an instance and 52 for a file, R-378:
  `aggregates_passed_without_copy`, the new data blocks, `writes` of a tail call, `edge_argument_blocks_create` and
  `edges_required` in `codegen_llvm.rs`.
- `held_parameters` keeps no answer for a generic that a body declares, so each use of a chain of them walks the chain
  again: 1.2 s in a release build for 2,000 in one body, 4.9 s for 4,000.
- An inserted line runs `needs_past` once more where a row of needs is long enough to ask it, R-381:
  `NeedsGraph::of_whole_files` lists the declarations with their positions, those within bodies among them.
- Macros, R-255, P5. A call waits that runs code, that has a default, that is attached to a type, or that is declared in
  a body or in the prelude, and with it the notes of R-272 and R-274. The order of the work: a body that returns
  `meta.Code` is checked as any other; the interpreter holds a tree as an allocation of its own kind, keyed by its
  content, with `meta.Code.empty`, `append` and `kind`; a call asks `evaluation` with its operands' kinds; a splice is
  checked against its place. A tree lives in the memory of its evaluation, which amends COMPILER_SPEC, Compile time
  memory, by a dated entry of the change that builds it.
- `file.embed`, R-105, P5: a path from another constant expression, `embed` under another name, the warning of R-017, a
  save that reaches the running program, R-018, vendored packages, R-286, and an embedded file reached through a
  symbolic link that has unsaved changes. A package is known by its `.git` alone.
- A project's own `std/` or `std.nl` gets no error and is never reached, R-021; the check belongs into `import_resolve`
  once the bench row `load` has room. A project's own `sdl.nl` is refused only where it imports `sdl`.

Lowering, code generation and linking:

- C signatures, R-303: `@c_import` takes and gives structs, C unions and callbacks by value and calls variadic
  functions. Missing: `@c_export` in the checker, for which `tests/c_abi/aggregate.rs` waits; a checker error for `f16`
  where C has none; the widths of `c_int` and its kin on targets other than `x86_64` Linux.
- Two imports of one C function that disagree, R-057, `N0045`: every import of a file read whole is compared, and of a
  binding or a file of `std/` read by its outline those the program names. Decided: it stays so, since reading each
  import of a binding would parse all of it in every check, and a test reads each shipped binding whole. Left: that
  test, and R-057's text with its Decisions entry.
- An import that clang refuses and whose symbol no other import shares is silent in `nya check`.
- `shared_import_read` and `c_signature_lower` allocate for each import that shares its symbol, R-378.
- `shader_generate` writes the readable text of every shader, which only tests read: `rspirv`'s `disassemble` takes
  1,010,068,405 of the 1,452,333,780 instructions of the `shader` row. The module it is made from allocates a `Vec` for
  each instruction, R-378.
- The `tag` trap of R-329 for a closed enum that comes from C, P6: a result and a field are read by
  `FunctionBuilder::load_validated` over the ranges of `EnumSignature`. Left: an enum read out of a
  union and an array of `b8`, both refused as not supported; and a `b8` or a closed enum behind a plain pointer, which
  is loaded unchecked until P3.
- P4: clang classifies the C signatures of all modules at once, R-015; an edit in one module must not ask for every
  module's.
- On `wasm64` a module that holds the address of another module's function and never calls it is refused, since nothing
  there gives its type, `symbol_address`.
- The trap report, R-121: no trap of `aarch64` or `riscv64` Linux, Android or Windows has run. Left until P7 and R-316:
  a thread has no alternate signal stack, and an unloaded library leaves its handler. On glibc it names `gettid`,
  `timer_create` and `timer_settime`, which R-011's stubs have to give. The trap kind reaching the crash handler, R-158.
- A trap that a call of `std` reaches names std's own line beyond the index operators, and a walk's check does not name
  the `for`, until P7's stack, R-242.
- An index operator written in the place of its call has no bound on size: `map[k] = v` would hold all of `get_or_put`,
  `is_inlined_within`. A small function that indexes passes the 32 instructions of `is_small`, so units of a `release`
  build no longer copy it: 2,000 such functions take twice the bytes.
- `Range.next` and `Option._?` inlined at `-O2` although they check, P3's exit: a test for each once `std` has it.
- Copies of small functions that no link takes stay in a `debug` executable, R-069, at most 18 bytes a program beyond
  hello. A section for each, with `--gc-sections`, drops them; take it up with lld at P8.
- What `debug` costs, not worked on: 8,938 of 21,716 jumps of a corpus program go to a block nothing else enters; half
  its `phi`s have one value; a comparison is widened and compared again; an index of zero writes a `getelementptr`; each
  checked operation adds a block.
- `IrFunction::frame_bytes` counts a slot for each aggregate a `tail_call` passes, so it may say too much.
- inkwell 0.11.0's `run_passes` frees the string of `LLVMGetErrorMessage` with the wrong function where a pipeline
  fails. The dump of `llvm_passes` has no test for a function that differs or is missing on a side.
- `nya run dev`, R-002's `-O1`, is not supported yet. `runtime_release::sum_checked` and `::sum_wrap`, R-032, P3, and
  `checked_over_sum_wrap_max`.
- What R-011 asks and the shipped archives need: SDL's and raylib's archives name glibc 2.38, and a program that opens a
  window needs 2.43; the musl archive; a named error where two libraries share a symbol; `lib/bindings/sdl.inline.c`
  compiled into SDL's archive, R-304. A program linked inside the devenv finds no `libvulkan.so.1`.
- `nya bind`, R-227: the C headers of other targets, P8; clang ends the worker's stack at some 50,000 chained `else if`;
  a macro over a compound literal is skipped without a word; a callback with `va_list`. No test writes the bound structs
  back as C and compares call signatures, only layouts.

Language server:

- In a generic body, so in most of `std/`: every hint, a local's type on hover, fields after `value.`. P5.
- `r437_patterns_and_loops_show_the_types_of_their_names`: the hint of a `for`'s variable, P5's member calls.
  `r437_an_argument_written_with_its_name_has_no_hint`: named arguments, P2. A hover on an expansion, R-272, P5.
- Attached functions of another scope's type after `value.`, R-146. Variants after a bare `.` and fields not written
  yet, R-439, `member_context`; the vector and matrix types and a lane after a vector's `.`.
- Locals and the wanted type inside a function declared in another's body, `declaration_edited`.
- The first completions miss names until the background reading of `lib/` is done. An alias in a file the program does
  not hold is offered as a value and not as a type.
- `N0030` for a project's own `engine.nl` or `sdl.nl` stays after that file is gone, until an import changes.
- For a client without a watcher, Neovim on Linux, a file no program holds keeps its old public names, R-438.
- An error whose place is in another file is shown at that file's lines in the open document, `Report::diagnostic`. It
  wants a place in the open document and the rest as related information.
- Not advertised: the `nya/*` requests, R-351.
- `r005_rename_rewrites_the_declaration_and_every_use` and `r005_semantic_tokens_mark_user_operators` stay open until a
  project may declare an operator of its own, which their fixture does: the rename is refused at the first use the
  checker gives no meaning, and the tokens mark the operators `language/core` writes with a body alone, `a .. b`.
- A rename refuses six things that it could do: an attached function, `Box.area`, whose uses no query lists by the part
  of the name after the dot; one of several overloads that a scope pattern or an alias brings by one name, which would
  have to write both names there; a local of a generic function, whose names the checker reads only for a use's types;
  an enum's value, for whose uses the checker records no meaning, and with it a declaration named as one; a declaration
  with the name of a file's scope that a pattern or a path goes through, `shapes` in `.{ shapes = .{ twice } } := scope
  "geo"` and in `geo.shapes.twice`, since no declaration binds such a scope and the checker's `Walk` records nothing at
  its name, where a rename of the scope itself is refused as unknown too, not as the file's name; and, for every
  name but a local, a use in a file that is not read, R-005.
- A rename misses one importer without a word: a file that reaches the renamed one through a symbolic link of its own,
  `b/user.nl` over `b/link`, which leads to `a`, where `b` is in no project around `a` and no link of such a project
  leads to `b`. Nothing at `a` tells of the link, so only a walk over the whole disk would find it. More of what a
  rename passes over or refuses, all from `.git/findings-2026-12-25/review-rename-3.md` and `review-rename-4.md`:
  - An open document is known by the path it was opened with: its unsaved text is not seen by another path that a link
    makes of it. No file on disk changes its diagnostics.
  - Where `HOME` lies inside the file's own project, `out/` and `vendor/` of that project are not looked into, since the
    search ends at `HOME`.
  - Outside a project a link is looked at but its directory not walked, and a document opened through a link in no
    project is searched for where it stands alone, so a user beside the link is missed.
  - A link directly in a directory above the project, `~/code` to `~/data` around `~/data/p`, refuses every rename in
    `~/data/p`, as R-005 says.
- A link in a project to one source file outside every project has a rename walk all below that file's directory, all of
  the home directory where the file stands right in it, R-005.
- An import of a pipe hangs `nya check`, whose read never ends; a rename leaves such a file out.
  - An npm workspace that links its own root into `node_modules/` refuses every rename, by the same rule.
  - A link to `/usr` is accepted and takes 4.4 s in a debug build, one to `/run` 1.3 s.
- References and a rename load the whole project again for each request, which the rows `references` and `renames` of
  `scaling.*` hold. Of about 294 allocator calls that a rename makes for each file of the project, about 255 are the
  load's and salsa's, as for references, and 39 its own: 25 in `scaling.language_server` and 14 in `scaling.harness`.
  Both numbers grow with the files, which AGENTS.md does not allow a stage.
- The checker finds the marks of `std/gpu`, `Texture2D`, `position` and the others of `GPU_MARKS`, by their names,
  `check/shaders.rs`, so a rename of one there would leave the checker behind. No rename in today's `std/gpu.nl` gets
  that far, since forms of a later phase in `std/` refuse it. The refusal is to come with the phase that lifts the last
  of them. The `main` of a `build.nl`, R-008, is refused as any program's is.
- `textDocument/prepareRename` answers nothing where a rename is refused, and drops the reason, which the client shows
  only once the new name is typed. It also asks for no other file, so it can offer a name whose rename is refused.
- An import that names a pipe reads it, `nya check` and the server alike, and may wait for ever.
- A load is not cancelled by the next edit. Of two open files of a project that import each other the first opened is
  the root, so what shows can depend on the order. The dump shows no documents and programs of the server.
- A form of a later phase in a file of `std/`, met only by an instance or by another file's body, has no note; the
  remedy is one at the declaration passed over, `Database::names_diagnostics`. The same holds for a field's default.
- `r402_headless_every_example_and_std_file_parses_and_diagnostics_equal_check`, P4, waits for `std/` to check.
- The time from an edit of an import to its diagnostics on a million lines, R-312, is not measured since
  `Loaded::refresh` asks the disk for each held file.
- `nya watch` has to call `Database::precedence_hold` between a load and its check, as the server does.
- R-066's code action that moves a capture block into a function, P5.

#### What the last reviews of the simulation and the memory system left

- `memory.no_scope_left_open` misfires once production code uses `scratch_with`: a job that waits for a nested run
  inside a scope runs other jobs on its stack, and the law counts the outer scope. Before the first stage moves to
  scratch.
- `current_replace` gives no guard when the job's memory is the thread's already, so a guard leaked in such a job is
  neither reported nor undone. A guard kept past a caught refusal can match the number of a later one.
- Two guards of context hooks that both panic in one job end the process, `crates/harness/src/jobs.rs`. No production
  code sets a hook.
- `SimulatedBudget::take_refused` logs a refusal by the machine as `MemoryCeiling` whenever a ceiling is set, and
  `fault_add` logs under the lock of the faults, which would lock twice once trace rings take from a `Memory`.
- `nya bind`: of two runs on one header at once the second ends with "it changed during the run"; a `.ni` file that may
  be written but not read is refused; a new `.ni` file is written in place, so a failed write leaves a part of it until
  the next run.

#### What the audit of the library asks of the compiler

Left by the audit pass of 2026-12-25 over `lib/std` and `lib/engine`, whose summary, `~/projects/AUDIT_SUMMARY.md`
outside the repository, gives each with its options. The recommended option is taken, by "take the defaults", and enters
the specs with the change that builds it. Each is new to the language or its intrinsics, so none starts before the
refactor's wave 5 ends.

- The interpreter does `memory.copy`, `move` and `fill`, `hash.word_read` and `Arena.grow` itself, as intrinsics of
  R-247: they reach the C library and `meta.address`, which R-077 and R-327 bar at compile time. Not taken: a
  `meta.in_interpreter()` and a table of C functions the interpreter evaluates.
- `meta.in_shader`, R-095, still ends as a form of a later phase. Until it stands, `memory.copy`, `move`, `fill` and
  `hash.word_read` go element by element, which every formatted string, growing list and hash pays for. It is the first
  to do.
- `meta.field_pointer` is used by `std/validate`, `std/job`, `std/console/variable` and `engine/ui/form` and declared
  nowhere. It enters `std/meta` and COMPILER_SPEC's table of intrinsics, with a form that only reads, `meta.field_ref`.
- Intrinsics for `sqrt`, `floor`, `ceil`, `trunc`, `round`, `abs` and `copy_sign`, the cast between a float and its
  bits, `count_ones`, the counts of leading and trailing zeros and the swap of bytes. IEEE fixes the bits, so R-042
  holds.
  Choosing an instruction by the processor at run time is not taken: `build.target.features` says it.
- `nya bind` marks what gives a resource back with `#resource.Release`, by a list of pairs, wraps what C allocated, and
  links the generated `.inline.c` as bitcode before the optimizer.
- R-188's trap on a pointer into a list's buffer that is kept across its growth does not exist yet. The old block is
  poisoned where growth copies, and `Snapshot` skips it. Once the interpreter runs `std`.
- `io.println`'s one write for each line uses a form the lowering takes from P5.
- Two inputs take more than 10 s in the fuzz build, so `cargo xtask fuzz-smoke` ends their targets with a timeout:
  `examples/hello_cli` in `language_server` and `lib/std/text/bidi_table.nl` in `query`. A release `nya check` of either
  takes about 50 ms. The other 24 targets are clean.
  Measured 2026-12-26 at a load of 50 on 32 cores, `cargo xtask fuzz language_server` of `examples/hello_cli/main.nl`:
  5.8 to 7.2 s, `examples/hello` 0.15 s. About a quarter is `std_reached`, the target's own read of the library's
  closure once per process, and most of the rest the server's cold load of the same files, twice, once for the edited
  session and once for the fresh one, over a build that traces every comparison; no request is slow by itself. It
  passes the 10 s of the smoke only while the machine is not loaded, so it is no fault of the server and no fix lies
  there; a bound that does not move with the load wants a step count of the harness's meter, not a clock.
- From the review of the threads, `.git/findings-2026-12-25/review-threads-permit.md`: no test holds the permit for
  large constants in the lowering, `check_lowered.rs`; one `catch_unwind` stands around the whole list of
  `check_ahead.rs`, so one crash leaves the constants after it unasked; and the `one_large_*` tests fail under
  `cargo test --release`, whose meter counts nothing.
- From the review of the style rows, `.git/findings-2026-12-25/review-style-debt.md`: comments wider than 120 columns in
  `outline.rs` and `summary.rs`, and `ShaderError::Refused::function` in `codegen_spirv.rs` no longer says that it is an
  index of `Shader::module`.
- From the review of the prelude's move, `.git/findings-2026-12-25/review-language.md`: `effect_of` in `std/check.nl`
  tells the library by `std/` alone, so it passes over effects reached through the prelude, R-130; the labels of two
  errors about marks in `check/signatures.rs` name `std/` alone; and an import of `language/core` is refused as
  unreadable where a folder of `lib/` does not list.
- From the last review of the crash fixes, `.git/findings-2026-12-25/review-crash-stack-6.md`: before P6 lets a tuple of
  types be a constant's value, the circle `const X := (Node, u8);` with `const Node := struct { v: u8; next: X; };` has
  to be N0041 again. Now it is "not supported yet", and no test holds it.
- `r081_nya_check_equals_the_replayed_session_for_every_seed` and the two `r381_` session tests end now, and fail at
  P2's open work: the server answers neither `nya/type` nor `nya/compiler-stats`, the custom requests of the table in
  `crates/cli/src/queries.rs`, whose `compiler-stats` row is still `later`. Five tests of `tests/editors.rs` fail
  with a message: `r402_nya_test_fills_quickfix_from_diagnostic_events`, the text object test of `if`, the
  injection of an f-string hole, `r402_nya_watch_replaces_quickfix_at_each_watch_event`, and the headless walk over
  every file, which waits 120 s for the diagnostics of `examples/hello_cli/main.nl`.
- The designer on 2026-12-25: "code examples in doc strings can be compile checked and even tested with given expected
  output". R-168, at P7, already compiles a block fenced `nya` and runs it as a test. New is the expected output: how a
  comment writes it, as a block fenced `output` below the example for instance, enters R-168 with a Decisions entry
  before P7's gate tests are written. `nya test` then compares what the example prints and shows the difference.
  The designer again: "compiling examples is already part of ci, but small inline examples in doc strings are an
  overlook". Today nothing reads the 303 blocks fenced `nya` in 268 files of `lib/`, so one that no longer parses or
  checks goes unseen until P7. First step, before P7: `cargo xtask ci` parses each block as the body of a function in
  its declaration's scope, and checks it once its file checks whole.
- `examples/hello_engine` does not compile yet, since `engine/` waits for later phases.
- Left by the landing of the parked branches, 2026-12-26, reviews in `.git/findings-2026-12-25/review-land-*.md`:
  - `ci full` has not run on any of them, by the designer's "do only fast ci"; nor `cargo xtask parent --tier full`.
    The first `ci full` after them is owed, and so is a whole `cargo xtask same` over a real compiler change.
  - `cargo xtask same` prints only the first 20 differences, so one kind can hide another; and it has never compared a
    program with C libraries, since `cargo xtask archives` had not run.
  - `fix-stack`: a temporary whose address is kept past its statement shares its slot afterwards, which R-185 and R-327
    make illegal but which a debug build used to survive by accident; the language server's death on the long rows of
    A5 is not measured again; `N0051` has no golden, since reaching the bound needs the prelude (`golden_render`).
  - LLVM's arena: without `protect`, a stale pointer freed in the next part on the same slice is taken as its own; a
    thread-local whose constructor allocates may leave a block past a reset (its destructor is counted, `thread_exits`,
    held 0 by the corpus test); the arena's counters have no budget row of their own in `ci full`; the static LLVM test
    of the trial, M6, was not run; the 1 to 3% gain is the trial's measure, not taken again on the landed code; a
    thread that finds no slice runs its part on glibc, counted as `no_slice`.
  - `fix/hangs`: `r081_nya_check_equals_the_replayed_session_for_every_seed` and the two `r381_` session tests end and
    fail at P2's open requests (above); the rest of the simulation suite was not run after the fix.
  - A11 has its unit test but no golden run over a file with CRLF line ends, which the audit asked for.
  - `tests/frontend/project.rs:88` and `:104` name `lib/std/build.nl` as a made-up path in a simulated tree, where the
    file is now `lib/std/build/index.nl`; renaming it rehashes a gate test.
  - LANGUAGE_SPEC writes `develop corpus -lines n -seed s`, the `driver` bench line `develop lex -lines 100 -seed 1`.
  - `lib/std/test/run.nl` writes the flags `-child-first` and `-child-step` while its `Options` fields are
    `child_first` and `child_step`; whether a child process ever receives them is not checked.
- R-270's rule that an operator whose body applies its own shape, unconditionally, to arguments of its own parameter
  types is a compile error with a fix that adds parentheses is checked for the infix and prefix operators, in P2 where
  the resolver lands, `own_shape_report` of `check/operator_uses.rs`, `N0023` with the parentheses as its edits; the
  index `A.(_[_])` with `return a[i];` is not, a use that is a method of its receiver, and recurses for ever, as it did
  on `master`.
- The overload generator, `crates/fuzz/src/overloads.rs`, attaches shifts to unsigned integers, which `language/core`
  alone may do, R-222; the `overload` target therefore checks its cases over a prelude without the scalars' operators,
  and the oracle knows no core shift, no postfix operator and no vector. Before `r282_return_type_overload_differential`
  runs the same programs through `nya run` at P6, the generator draws a symbol of its own for them.
- `const (_ plus _) := fn(...)` and `const u8.(_ plus _) := ...`, names that lead with a hole and have words alone, read
  as patterns of names: the declaration is `not supported yet: P6` and a use of it is `N0003`, where R-192 wants the
  error of a form that no use reaches at the declaration. The hand parser and the tree-sitter grammar must learn it
  together, since `parse_compare` holds their trees equal.
- An attachment that names its type through a scope, `const money.Price.twice := ...`, is `not supported yet: P1b`
  where R-222 wants it to attach nothing and be no error; one over an imported name, `const Price.twice`, attaches.
- Two scopes that each declare a form of one shape and are imported together are `not supported yet: P2` at a use, and
  no error at the import, where R-270 wants the error at the import; its gate test is open.
- A member lookup in a template's quote, `$walked.walk()`, takes the attachments of the expansion site as R-271 says;
  an operator the quote writes is the free one of the template's own scope.
- A `$T` parameter given a pointer binds the pointer, where R-120 and R-283 read it as its pointee.
- An untyped literal alone binds a generic parameter to its default at once, R-261: with `id := fn(a: $T) -> T`,
  `id(5) + w` over a `u64` and `let y: u8 = id(id(5))` are errors, where R-282's hole takes the type of its place.
- A generic candidate over several arguments that wait has a fit for each choice of their types, and past 1,024 it is
  reported as not supported yet, P2: R-282 wants work that grows with the candidates, never with their combinations.
- The right operand of `and` and `or` is an arm of the template's `switch`, which wants no type where the whole
  expression stands in none: `let r := b and t(1)` with a `t` to `b8` and one to `u64` is ambiguous, R-101, R-282.
- `lib/std/http/auth/attestation.nl:110` divides an `s64` by an `s64`, which R-116 refuses;
  `accounts/internal/moment.nl` has the right form. The file stands in the list of files of `std/` that do not check
  yet, as `moment.nl` and `crypto/totp.nl` do, whose `Ordered` the prelude lacks until `wip/std-prelude-2`.


### Open work: library, engine and shaders, waiting

These wait by the designer's order of 2026-12-25, "ignore the library so far. We only focus on the compiler."

- C linking on `x86_64` Linux ahead of P8, decided on 2026-12-24: raylib and SDL link. Bindings are missing for SDL's
  image, mixer and ttf libraries, SQLite, Lua, monocypher, tomcrypt and curl.
- The audit pass of 2026-12-25 left about 250 findings done in part and 58 as questions, each with its options in
  `~/projects/AUDIT_SUMMARY.md`. Those over many files: the arena of an http worker, `context.allocator` of every
  handler, is never reset and grows until its cap, and a reset for each request breaks what a handler keeps for its
  thread, so it wants the designer's rule; a lock for many readers in `std/thread`, which no requirement names;
  `io.Writer.reserve`, with `io.Writer` at P5; and Ryu or Schubfach with Eisel-Lemire in `text/number.nl`, whose tables
  want a build to be checked.
- The library's answers of 2026-12-24 that no code follows yet: `std/capability` out of `std/platform`, the whole list
  of `std` modules that import C in `std/check`, with `PLATFORMS` of `lib/std/build/index.nl`, and `html.each` taking
  `html.Script`, R-172. `lib/std/meta.nl` lacks `Limit`, `LoopBody`, `written` and `names_bound`.
- `lib/language/core.nl`, whole at P9: at P5 the operators over generics and the templates that splice a label or a
  bound; at P6 the shapes, R-223, R-237; at P7 `Parseable`, printing and the test tags; at P9 `Sendable`, R-250. Its
  names `bench`, `Integer`, `OneOf`, `Plain` and `traps` are also constants of other files, which R-021 refuses.
  `lib/std/meta.nl` whole at P7; `lib/std/io.nl` at P9, with `eprint` and `eprintln` at P8, R-317. A part that imports
  `std/text` or `std/math` comes once those files check, since every program loads the prelude.
- `examples/hello_cli/` waits for `std/cli`, P5 and P7; `hello_raylib/` for `std/process`, P7; `hello_sdl/` for
  `io.eprintln`, P8, and a `main` that returns `process.Exit`, P10; `hello_engine/` for `engine/app`, whose files the
  compiler of 2026-12-25 meets with 655 errors. All need a `build.nl`, P5, one at the root too, which would stop
  `nya run examples/hello/main.nl` until it runs.
- `tests/shipped/raylib.nl` over the binding in place of its own imports. No test draws a frame of raylib: it wants a
  headless display in the devenv. No one has seen the triangle in a window.
- nyangine's `Aldrich.ttf` and `iconoir.svg` stay out of `assets/` until a licence is found for each.
- SDL's archive for Windows is built without Direct3D 12, R-404, R-406.
- A view of SQLite may not use `match` on a `vec0` or FTS5 table, since its `match` is not marked harmless.
- `std/bits`, R-239, does not say how a `BitSet` is made and filled. `lib/std/bits.nl` has `create`, `insert`, `remove`,
  `has` and `clear`; the requirement is to name them.
- Shaders, R-090 to R-096, P10, in the order they need each other: `requires is_texel(Texel)`, a clause that calls a
  function over types; a generic `@intrinsic`, one `Builtin` of `codegen_spirv.rs` each; `meta.in_shader()`, whose body
  is checked twice; the image's fragment entry; a `u32` index and an array of `b1`; a matrix column by a variable; a
  `switch` past 200 arms; a constant of a vector, struct or array; a bench for `shader_diagnostics`, `shader_code` and
  `lower.shader`, R-378, without which `tests/checklist.rs` refuses those probes in a stage's row; `math.sin` and its
  kin, whose clauses name `Float` and `Vector`, which the prelude does not declare yet; a `$entry: meta.Function`
  parameter passed on, P5; compute entries; `gpu.shader_info`, `gpu.pipeline` and `gpu.wgsl`; R-091's registry callback;
  atomics, barriers, `@gpu.local_invocation` and `@gpu.shared`. `tests/shaders.rs`, R-406, draws the shaders of
  `examples/`. No device has run `gpu.trap_read`, a shader's arithmetic against Vulkan's bounds, or `math.log1p`.
- Recommended, open until this work starts, and then stated in the specs with an entry: the names of `std/gpu` stay,
  `gpu.Texture3D`, `gpu.TrapSite` and `gpu.DISCARDED` among them; a second module, `gpu.spirv_traps(entry)`, counts
  dropped pixels, R-091; a `*T` to a local is allowed in a shader and `*mut T` is not; a binding says `is_loaded`,
  R-096; the SPIR-V of each function names a source of its own, its text embedded with `OpSource` and its lines counted
  from its first, since an absolute line in the bytes of `gpu.spirv` would change them with a comment above the entry,
  R-381, and today they name none; `build.link_optional` takes a `path`, R-233; `nya bind +cpp` reads Steam's flat
  header, R-227. SDL for Windows is built without the Windows Runtime's gamepads, since the check for symbols defined
  twice stays as it is by the designer's order.
- `lib/std/sim/process.nl`, `Program.run`: a child program that leaves does not close its files, so its locks stay.
- `lib/std/sim/schedule.nl`, `Schedule.threads_end`: a visitor that lost its host to the power and had no turn yet is
  told `.exited` where a second visitor's exit follows. It needs a value, set once, that says why the visit ended.
- `lib/std/sim/schedule.nl`, `Schedule.step_begin`: each step looks at every thread the run ever started.
- `lib/std/sim/record.nl`, `Log.start_refused`: each start walks to the caller's next entry, to the end for a thread
  that has none.
- `lib/std/sim/record.nl`, `record` around a simulated table: a thread ended between the inner join and `Thread.join`
  taking the arena over leaves an arena listed as joined that nobody holds.
- `lib/std/sim/record.nl`, `Log.turn_wait`: a replay past its recording says so only after some tens of seconds.
- `lib/std/db/notice.nl`, the timed wait of `Subscription.wait`: it is not recorded, so a replay of it can diverge.
- `lib/std/sim/record.nl`, `replay_start`: a crash of the replay before the end of the recording, as without memory,
  ends with the recorded status. That should count only at the entry `the crash`, any other crash being 101.
- `lib/std/sim/record.nl`, suspected: what a replay prints has the real result, so with `| head` a faithful replay may
  note a loss, change its status and report a divergence. Such a write should answer with the full count.
- `lib/std/sim/record.nl`, a replayed crash: the program's own crash handler does not run, so what it printed is not
  shown, and a supervised program that started again has no status in its recording, so its replay ends with 101.
- `lib/std/os/windows/signal.nl`, `handler`, suspected: it puts a signal into the outermost platform table and `next`
  takes it from the innermost, so a recorded program never receives Ctrl-C. All should use the innermost.
- `lib/std/http/transport.nl`, `curl_transfer`, R-165: HTTP is not recorded, so a replay refuses each request with
  `.not_recorded`. It needs a table for `context.http` beside those that `lib/std/sim/record.nl` records, whose entry
  holds the request's digest and the whole reply without its secret headers, and `Context.for_thread`,
  `lib/std/context.nl`, handing `http` on.
- `lib/std/sim/record.nl`, two tests to write for replays: a thread that nobody joins calls in a loop while the main
  thread exits, and one thread traps after a long computation while another calls in a loop.
- `lib/std/console/shell.nl`, `script_step` with `Refused.format`: who presses a key bound to a command they may not run
  is told its name, which `Console.binding_at` hides from them. It should say only that the key's line is not for them.
- `lib/std/console/shell.nl`, `binding_run` and `Console.fire`: where the key's script cannot begin, `fire` answers
  true, the presser is told nothing, and each press logs a warning without a bound.
- `lib/std/db/connection.nl`, `Statement.column_name` and `Row.value`: their `requires` calls SQLite, which is not pure,
  R-240.
- `lib/std/file.nl`, `name_draw`: with no entropy and a clock that stands, a second try draws the same name.
- `lib/std/file.nl`, the leftovers of a crash: the owner of the directory could put a pipe in place of one.

### Open in engine/

No file of `engine/` has been type checked, compiled or run: it is read, formatted and its names resolve against the
library's own `core.nl`, `io.nl` and `meta.nl`, `wip/std-prelude-2`, which have to reach the trunk first. It waits as
the library does. Nothing below holds a phase; each is a point a review left, by file and place.

- All of it: no script has looked for an integer passed or assigned where a float is wanted, R-031.
- All of it: no in-game console yet; nothing uses `std/console`, `std/control`, `std/mcp` or `std/share`.
- To run once it compiles: a lost audio device on pipewire, `ui/page.nl` in a real browser, a composition of ibus and
  fcitx with a press inside the field, every file of `ui/themes` against the least contrast, and a cut, a hit stop and
  an inertial change back in `skeleton/player.nl`.
- `asset/index.nl`, `Loading.decoding_begin`: a small embedded image first used in a frame waits there while the loaders
  hold all of `decoding_bytes_max`; decoded pixels behind a slow load are bounded by `LOADS_MAX` alone.
- `asset/index.nl`, `UPLOAD_BYTES_MAX`: one model with `keeps_vertices`, or an image decoded while compiling, passes it.
- `audio/index.nl`, `State.silence_watch`: counts the seconds of `update`, not the clock; a device that takes over a
  second to call starts late in what plays; `context.live` does not show it.
- `audio/index.nl`, `start`: fails without a device, and one plugged in later is not found.
- `audio/realtime.nl`: takes `std`'s `#realtime` once the tag is there.
- `audio`: a sound played faster than it was made folds high frequencies back.
- `behaviour/tree.nl`, `Crowd.tree_set`, `reload` and `restore`: leave their names and report in the crowd's memory.
- `event/hooks.nl`, `hooks_stop`: a hook due at the end is dropped where `RUNNING_MAX` commands are still running.
- `gameplay/save_slot.nl`, `Slots.meta_in`: an unknown `Kind` in a save becomes `.manual` without a word.
- `gpu/pipeline.nl`: the warning past `VARIANTS_MAX` comes at each eviction, a shape refused after a patch is not
  logged, and `stage_of` relies on an order of `ShaderInfo.bindings` that `std/gpu` does not promise.
- `gpu/traps.nl`, `reports_read`: the log lacks the trap's message, and nothing gives its `index` and `length`.
- `gpu/device.nl`: some lines are still logged after a lost device; `transfer_bytes` is near, not exact.
- `gpu/screen.nl`: `Screen.close` does not see the traps of an open frame.
- `input.nl`: a second binding pressed while the first is held can give one step a press without the action held.
- `nav/place.nl`, `holds_for`: a route from a plain message with `is_planned` and no corners traps; none is sent today.
- `physics/world.nl`: `World.remove` walks all joints and `windows_close` all bodies; no fuzz target over
  sizes and units.
- `render2d/canvas.nl`: a canvas that fills up within a frame draws a later lower layer over an earlier higher one.
- `render3d/effect.nl`, the two `meta.enum_value(DebugView....)`: a `u8` in shader code, which SPIR-V has only with
  `Int8`, unless the compiler folds the constant; a `u32` constant of the file would settle it, R-091.
- `render3d`: a NaN in a bone's turn or a plant's `frequency` or `phase` makes those vertices vanish uncounted.
- `shown.nl`, `NAMES_MAX`: holds bones too, so many models fill it, and later ids are shown as numbers.
- `skeleton/player.nl`, `root_travel`: wrong for a root bone whose parent is turned at rest.
- `skeleton/player.nl`, `FADES_MAX`: a fifth change within one fade jumps; `play(B, 0)` then `play(C, 0.2)` before an
  update cuts to C.
- `story/timeline.nl`: an edit that takes a wait away and puts a new cue before a changed one plays that one again;
  `stage_id` has no golden test, though saves hold its hash.
- `tween.nl`: with two tweens waiting for one value and the later cancelled, a repeated `to` writes at once.
- `tween/transition.nl`: a corrected step that asks for something new and then for something old ends on the new one;
  after `game_reset` a wish can be lost where the old game had over 64.
- `ui/cells.nl`: the QR code of a disabled widget is dimmed; the colour picker walks cells outside its clip.
- `ui/core.nl`, `State.list_begin`: composed letters, delete, a held eraser and backspace with a modifier write into a
  row that is out of view; only the innermost list is known, so a number typed in a list inside a list can be dropped.
- `ui/core.nl`, `typing_row` and `typing_waiting`: `typing_end` or `focus_reset` in the pass after can drop a typed
  number or leave a waiting field to take the keyboard; letters between two fields' passes are lost.
- `ui/desktop`: `node.nl`, `chart.nl` and `code_editor.nl` lack roles, the first two keyboard use; `file_picker.nl` asks
  the disk on the interface's thread; `code_editor.nl` wraps the whole text twice a frame.
- `ui/edit.nl`: an edit over `UNDO_BYTES_MAX` clears the history without a word.
- `ui/entry.nl`: a number or secret that waited loses what is typed in the pass it starts in.
- `ui/index.nl`, `typing_tell` and a password field: a composition the input method commits late could put part of the
  password into the next field, where it can be read; suspected, first to be tried.
- `ui/index.nl`: `text_area` takes up to 4 GiB and wraps it in every pass; carets go by code point.
- `ui/page.nl`: past 4096 pixels a window keeps the browser's size and refuses a wheel; escape keeps a typed number.
- `ui/shapes.nl`: `panel_draw` without room draws its title over the buttons, `qr_draw` nothing; the caret's blink
  ignores reduced motion; a line joins across a value that is not finite.
- `ui/style.nl`, `Style.problem`: checks neither variants, skins nor upper bounds.
- `ui/tiles.nl`: traps where a program sets the public `view_count` past 256 itself.
- `world`, a live `.lasting` entity: a hanging chain of n costs about n * n / 2 steps a digest.
- `world`, `event.nl`, projectiles and checkpoints: their copies do not note whose they are, as `rewind/kept.nl` asks.
- `world/value.nl`, `handles_replace`: converts into a distinct type of another module, which R-044 mostly refuses.

## Spec gaps decided by the agent

PROJECT_SPEC, Decisions, holds every gap the agent decided. Here stand only those with something open, beside the
refactor's "Open points":

- 2026-12-23, a macro's tree lives in the memory of its evaluation: COMPILER_SPEC, Compile time memory, still calls
  `meta.Code` a handle into the type pool, which the change that builds R-255 amends.
- 2026-12-23, `c_fn(fn(...) -> R)`, R-201, R-303: whether nya may call a `c_fn` it got from C is not stated, though
  COMPILER_SPEC's `call_c` suggests it can. P8.

## Files of `std/` with mistakes

Written ahead of the compiler and not covered by a clean whole check yet, held by
`every_file_of_std_checks_clean_whole_or_is_named_in_the_to_do_list`, which fails on a file with a mistake that is not
named here and on one named here that checks clean:
`accounts/account.nl`, `accounts/base.nl`, `accounts/factor.nl`, `accounts/identity.nl`, `accounts/internal/cbor.nl`,
`accounts/internal/logins.nl`, `accounts/internal/moment.nl`, `accounts/internal/sessions.nl`, `accounts/keys.nl`,
`accounts/model.nl`, `accounts/one_time.nl`, `accounts/passkey.nl`, `accounts/password.nl`, `accounts/risk.nl`,
`accounts/second_factor.nl`, `accounts/throttle.nl`, `accounts/token.nl`, `allocation.nl`, `arena.nl`, `bench.nl`,
`bits.nl`, `build/index.nl`, `check.nl`, `cli.nl`, `color.nl`, `console/builtin.nl`, `console/call.nl`,
`console/command.nl`, `console/complete.nl`, `console/follow.nl`, `console/line.nl`, `console/prompt.nl`,
`console/shell.nl`, `console/variable.nl`, `container.nl`, `context.nl`, `control/index.nl`, `convert.nl`, `cpu.nl`,
`crash.nl`, `crypto/aead.nl`, `crypto/big_numbers.nl`, `crypto/counter.nl`, `crypto/ecdsa.nl`, `crypto/encoding.nl`,
`crypto/exchange.nl`, `crypto/hash.nl`, `crypto/minisign.nl`, `crypto/secret.nl`, `crypto/totp.nl`, `db/backup.nl`,
`db/blob.nl`, `db/connection.nl`, `db/database.nl`, `db/failure.nl`, `db/migrate.nl`, `db/notice.nl`, `db/record.nl`,
`db/storage.nl`, `db/writer.nl`, `environment.nl`, `error.nl`, `file.nl`, `flags.nl`, `geometry/height.nl`,
`geometry/spatial/search.nl`, `geometry/tile.nl`, `gpu.nl`, `handle.nl`, `hash.nl`, `heap.nl`, `hot.nl`, `html.nl`,
`http/auth/answers.nl`, `http/auth/attestation.nl`, `http/auth/files.nl`, `http/auth/mail.nl`,
`http/auth/mail_routes.nl`, `http/auth/provider_routes.nl`, `http/auth/routes.nl`, `http/auth/session_sockets.nl`,
`http/auth/signed_in.nl`, `http/client.nl`, `http/cookie.nl`, `http/cross_origin.nl`, `http/exchange.nl`,
`http/guard.nl`, `http/headers.nl`, `http/idempotency.nl`, `http/message.nl`, `http/multipart.nl`, `http/network.nl`,
`http/openapi.nl`, `http/permissions.nl`, `http/plain.nl`, `http/request.nl`, `http/response.nl`, `http/route.nl`,
`http/router.nl`, `http/schema.nl`, `http/server.nl`, `http/share.nl`, `http/sockets.nl`, `http/static.nl`,
`http/table.nl`, `http/transport.nl`, `http/webhook.nl`, `http/websocket.nl`, `http/wire.nl`, `iter.nl`,
`job/current.nl`, `job/index.nl`, `keyed.nl`, `list.nl`, `live.nl`, `log.nl`, `map.nl`, `math/elementary.nl`,
`math/index.nl`, `math/noise.nl`, `math/numerics.nl`, `math/shader.nl`, `math/transform.nl`, `memory.nl`,
`net/conditions.nl`, `net/identity.nl`, `net/index.nl`, `net/loopback.nl`, `net/session.nl`, `net/transport.nl`,
`orm/checker.nl`, `orm/index.nl`, `orm/migration.nl`, `orm/model.nl`, `orm/parser.nl`, `os/linux/crash.nl`,
`os/linux/file.nl`, `os/linux/gpu.nl`, `os/linux/host.nl`, `os/linux/keyring.nl`, `os/linux/local_socket.nl`,
`os/linux/page.nl`, `os/linux/process.nl`, `os/linux/signal.nl`, `os/linux/start.nl`, `os/linux/terminal.nl`,
`os/linux/thread.nl`, `os/linux/time.nl`, `os/page.nl`, `os/raw.nl`, `os/socket.nl`, `os/socket_linux.nl`,
`os/socket_ring.nl`, `os/socket_windows.nl`, `os/windows/code.nl`, `os/windows/crash.nl`, `os/windows/file.nl`,
`os/windows/host.nl`, `os/windows/keyring.nl`, `os/windows/page.nl`, `os/windows/pipe.nl`, `os/windows/process.nl`,
`os/windows/random.nl`, `os/windows/security.nl`, `os/windows/signal.nl`, `os/windows/start.nl`,
`os/windows/terminal.nl`, `os/windows/thread.nl`, `os/windows/time.nl`, `path.nl`, `permission/index.nl`,
`permission/store.nl`, `platform/index.nl`, `platform/interprocess.nl`, `platform/signal.nl`, `process.nl`,
`profile.nl`, `qr.nl`, `random/index.nl`, `rect.nl`, `serde/exact.nl`, `serde/input.nl`, `serde/inspect.nl`,
`serde/json.nl`, `serde/json_schema.nl`, `serde/mend.nl`, `serde/nc_evaluator.nl`, `serde/nc_value.nl`,
`serde/ns_binary.nl`, `serde/ns_schema.nl`, `serde/ns_text.nl`, `serde/plain.nl`, `serde/type.nl`, `serde/walk.nl`,
`set.nl`, `sim/conformance.nl`, `sim/digest.nl`, `sim/disk.nl`, `sim/fault.nl`, `sim/host.nl`, `sim/model.nl`,
`sim/platform.nl`, `sim/record.nl`, `sim/schedule.nl`, `sim/timeline.nl`, `sim/wire.nl`, `sim/world.nl`, `slice.nl`,
`sql/index.nl`, `sql/syntax.nl`, `start.nl`, `terminal.nl`, `test/index.nl`, `test/invariant.nl`, `test/property.nl`,
`test/report.nl`, `test/run.nl`, `test/source.nl`, `test/tags.nl`, `text/bidi.nl`, `text/casing.nl`, `text/hole.nl`,
`text/index.nl`, `text/lexer.nl`, `text/number.nl`, `text/value.nl`, `thread.nl`, `time/index.nl`, `time/rate.nl`,
`time/zone.nl`, `trace.nl`, `types.nl`, `url.nl`, `uuid.nl`, `validate.nl`, `version.nl`, `workflow/inspect.nl`,
`workflow/kind.nl`, `workflow/model.nl`, `workflow/queue.nl`, `workflow/run.nl`, `workflow/schedule.nl`,
`workflow/worker.nl`.

The test reads `std/` as one program without the C bindings, and two kinds of mistake do not count in it. A binding
that is missing is no mistake of the file that imports it: `nya check` over `crypto/ecdsa`, `crypto/rsa`,
`crypto/password`, `crypto/signature` or `db/database` alone ends in N0007 for `tomcrypt`, `monocypher` or `sqlite`.
A body the test meets a later phase's form in gives none of its mistakes, where another program that imports `std/` may:
`orm/schema.nl:186`, `:193` and `:198`, `or` on an `Option` of a pointer and the index of a `String`.

Two mistakes known of these files:

- 60 files write `#resource.Release` before a type, and nothing in `lib/` declares a scope or a value `resource`. Where
  a form of a later phase stops the check of the type first, the N0008 stays hidden, so files that
  are not named above, those of a password and of a signature among them, get one once that form is built.
- `memory.nl`, line 22, writes `assert target.count == source.count;`, with one argument, N0003: no form `(assert _)` is
  declared.

One of them is right and waits for what the compiler or `std` lacks: `u32.maximum` in `geometry/spatial/search.nl`.

Four files break a rule and are to be changed: `math/elementary.nl:285`, R-210, `crypto/minisign.nl:190`, R-106, and
`sim/host.nl:57` and `job/current.nl:14`, R-238.

In the places below the checker answers falsely: the file is right, and the checker reports a mistake where it should
build the form or refuse it as "not supported yet". Each false answer is older than the clauses of `requires`. One place
of each form:

- `accounts/model.nl:32`, the parameter of a distinct type, `distinct(M: type)`: "takes 0 arguments, given 1".
- `http/auth/mail_routes.nl:36`, an argument of the scope read in its declarations: "no value named".
- `process.nl:205`, `context` without an import, R-200: "no scope or value named".
- `crypto/signature.nl:65`, an `@implicit` conversion function, `Slice(*u8)` into `Sensitive`, R-279: "expected
  `Sensitive`".

Open, whether the file, `std` or the compiler is to change:

- `serde/json.nl:481`: a `String` is sliced by a range, and `String` has no `(_[_])`.
- `sim/disk.nl:404`: `!` on a result whose error is `s32`, where `Result.(_!)` requires a union.
- `os/windows/random.nl:11`: the C library `bcrypt`, which is neither the platform's `c` nor one built here.

## Questions

- `component.generator` is 12,221 lines of 12,000: `crates/fuzz/src/overloads.rs`, the brute-force oracle of R-186,
  R-282 and the generator of its cases, is about 1,200 of them and `master` stood at 11,029. The oracle shares nothing
  with the checker, so `overload_resolution`, whose row holds `check/uses.rs`, `check/operator_uses.rs` and
  `check/candidates.rs` at 2,888 of 3,500, has room for it; the row of the designer names the brute-force oracles in
  the generator. Recommendation: the designer moves `crates/fuzz/src/overloads.rs` into the paths of
  `overload_resolution`, or lifts `generator` by 221 with a dated decision. Shortening the oracle by 221 lines would
  cut its derivations and its generator, which the gate tests `r346_overload_*` hold to 100k seeds.
- `calls_of_more_workers_stay_in_their_bound` fails: eight workers add 213 calls to `check` over 200 `functions`, 324
  over `instances` and 307 over `signature_constants`, against 7 x 18 = 126 of `check_calls_per_worker_max`. The
  per-worker cost, about 30 to 46 calls, is the thread local pools of `check/uses.rs`, 14 of them, whose vectors each
  worker creates and grows; a pool starting at 48 elements did not lower it. Recommendation: one arena for a worker's
  scratch, a single allocation that the 14 kinds are cut from, written by the designer's memory system
  (`crates/*/memory`), which is more than a change of this branch; or the designer lifts the bound to 50 with a dated
  decision.
- `stage.check_ahead` stands at 191.2M instructions, as `master`'s, over its budget of 185.9M and under its limit of
  204.5M, and `check_program` at 3.051G, as `master`'s; the budget rows are not the resolver's to lower.

## Last stop

2026-12-26. Of the parked compiler branches all but `wip/resolver` are on `master` and `origin`; its worktree
`.claude/worktrees/resolver` is the one left, and an agent is rebasing it with the designer's `salsa.files` decision.
After it, the rest of `fix-calls`. The next session starts at Order of work.
