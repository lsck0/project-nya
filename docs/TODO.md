phase: P0
week: 1 of First four weeks
started: 2026-12-22
timebox_days: 28
designer_days: 0

## Now

P0, in week 1 with week 2's parser, formatter and generator landed ahead (below). Landed: the skeleton, P0's gate
commit, `sim.rs` and `jobs.rs` (simulated platform, thread and simulated executors, job context hooks), `trace.rs`,
`log.rs` and `crash.rs` (trace rings, logger, crash funnel; every job enters its spawner's trace session), the lexer
with the diagnostic renderer's first cut, and the CLI: `cli::run`, the command table of R-001 with R-178's flags and
`-help`, `version`, `check` and `-compiler_dump`, and `crates/cli/build.rs` recording R-010's metadata; `crates/fuzz`'s
seeded byte mutator and `harness::jobs::watched_run`, which turns a hung call into a finding; the benches
(`benches/inputs.rs`, the divan and gungraun benches), `cargo xtask bench` with `--check` and the ratchet, `cargo xtask
structure`, and every row of `budgets.toml` measured. R-010 and R-337 stay unticked: P0 closes only part of each.

Week 2's parser, formatter and generator landed ahead of its other items (bullets 2, 3, 6 and 7): `syntax::parse` beside
the lexer, the P1a core with chains flat, forms by the leading word and `{_}` block operands, never failing, `N0003` to
`N0006` beside `N0001`; `format::print`, the lossless reprint, and `format::format`, R-004's layout with R-262's number
spellings, which keeps a statement with a syntax error as written and formats the rest, so it refuses only an output
whose diagnostics, tree, tokens or comments would differ, a formatter fault; `crates/fuzz/src/generate.rs`, the
choice-sequence generator the property tests and the reducer use. `nya check` parses on the executor and reports the
tree's diagnostics, and dumps `tokens`, `syntax` and `format`. The `parse` fuzz target calls
`frontend::format::parse_target`, wrapped by `fuzz/fuzz_targets/parse.rs`; `[stage.parse]` and `[stage.format]` have
their benches, budgets of 9 746 731 and 43 064 444 instructions, each its row's first count, measured by `cargo xtask
bench` on the final commit, unit, property and simulation tests (`parse_schedules`, `format_schedules`). Measured
2026-12-22 on this machine, the reference machine, one thread, release, divan's median over hello and the bench's
generated 2 483-line program of 39 bytes a line, a fresh single-thread executor's start included: lex and parse 306 µs,
8.1 million lines/s, 6.9 million at the budget's 46 bytes a line, inside COMPILER_SPEC's `lex and parse` target of 5
million; format, its parse and the reparse that checks it included, 1.34 ms, 1.85 million lines/s, a stage with no row
in that table. An earlier figure of 645 µs, 3.9 million, was taken while other builds loaded the machine and is
withdrawn.

Week 1's command, `cargo test --test determinism --test checklist -- --skip hello`, fails only on later phases' open
gate tests: with week 4's checker and executable, `r378_checklist_passes_over_every_crate` and
`r106_literal_has_a_zero_byte_after_its_count` pass. The devenv brings every tool and LLVM, clang and lld 23.1.7 with
static archives; `cargo xtask ci` runs inside `devenv shell`.

Landed on 2026-12-22 from reviewed branches: `cargo xtask lines` with the 24 component rows; `cargo xtask ci fast` and
`cargo xtask ci full` with `cargo xtask parent` and `cargo xtask trace`, `cargo xtask ci` re-entering `fence devenv
shell` from any shell and reading LLVM's version from `$LLVM_SYS_231_PREFIX/bin/llvm-config`; the `fuzz/` package with
the `lex` wrapper and `cargo xtask fuzz-smoke` on the devenv's fuzzing nightly (every wrapper each run;
`names_pick` dropped with the sample mode); the reducer, `crates/fuzz/src/reduce.rs`; week 4's `lib/std/core.nl`,
`lib/std/io.nl` and `lib/std/meta.nl`; week 4's backend, `crates/backend` and `crates/nya_native`, its
`nya_native/build.rs` reading LLVM only from the devenv's prefix. `cargo xtask ci fast` and `cargo xtask ci full`
printed `ci: PASS` there. Of P0's listed gate tests none stays open: with the goldens `r145_runner_reads_every_golden`
and `golden_document_cases_of_the_phase_pass` pass, the last two.

Week 2, landed ahead of week 1's last items: `crates/harness/src/intern.rs`, the sharded name interner, `NameId(u32)`
dense first come, names in never-moving chunks read without a lock, each slot owning its name's bytes so a dropped
interner frees them, its memory for R-003's table in `NameInterner::statistics`, thread caches included; tested at 1, 2
and 8 threads, against a first-seen model, and over 100 `SimulatedExecutor` schedules with and without faults. Its row
`[stage.intern]` gates `compile_frontend::intern` at 17 119 981 instructions, its input built outside the count.
Measured 2026-12-22 on the reference machine under `fence`, load average 27, 2^23 names over 4096, best of 7: 66.7 M
names/s on one thread against 36.4 M for a `Mutex<HashMap>`, 333.8 M against 14.6 M on 8 threads; PROJECT_SPEC,
Decisions.

Week 2's grammar item, PROJECT_SPEC, Week 2: `editors/tree-sitter-nya/grammar.js` follows R-007, R-122 and R-262, the
first line `scope name;` with the scope's `@single` and `@override_syntax` after it, `;` everywhere, flat chains and
`word {block}` forms; its corpus under `test/corpus/` and its highlight assertions under `test/highlight/` pass,
the one highlight query is `editors/nvim/queries/nya/highlights.scm`, and `crates/nya_native/build.rs` generates and
compiles `parser.c` behind `tree_sitter`. `tests/properties.rs::grammar_passes_its_corpus_and_highlight_assertions`,
week 2's test over a copy of the grammar, passes; R-007's gate tests landed with P1a's gate commit, and this corpus test
stays unlisted beside them. The loader and the parser differential landed on 2026-12-23: `crates/nya_native`'s
`tree_sitter` feature, `crates/fuzz/src/grammar.rs`, the `parse_differential` target with its wrapper, and
`tests/properties.rs::hand_parser_and_grammar_agree_on_generated_and_mutated_programs` over 10k seeds, PROJECT_SPEC,
Decisions. Open: the lexing question.

Week 2's program generator and the Neovim plugin landed on 2026-12-22 too: `crates/fuzz/src/generate.rs`, the seeded
choice-sequence generator of valid P1a core programs, which the parse and format properties and the reducer test use;
`editors/nvim/`, R-402's plugin built from P0 by the designer's decision, its headless test a `cargo xtask ci fast`
step, `nvim` from the devenv's `neovim-unwrapped` 0.13.0, `PASS 88 checks, 0 failed`. `cargo xtask ci fast` passes on
master `8b420c5`; `cargo xtask ci full` there fails only on two P4 gate tests,
`r016_watcher_folds_each_save_into_one_change_and_watches_on` and
`r016_watcher_polls_every_second_once_the_inotify_watch_limit_is_reached`: its shuttle step runs the `harness` target
under `--cfg shuttle` skipping only the shuttle-listed test, so the open gate tests beside it report `ci: FAIL` there
instead of `ci: open`. Open: that step's skips, the f-string hole's injection.

Week 4's loader landed on 2026-12-23 from `wip/chain-loader`: `database.rs` (salsa 0.29.0, `SourceFile` and the
singleton `Program`, `file_parse`, `file_summary`, `file_diagnostics`, `declaration_syntax`, `signature_syntax`,
`Database::apply_edit`) and `loader.rs` (the import fixpoint over `jobs::map`, `NYA_LIB`, `N0007`, unresolved import,
`N0006` having gone to R-238's `///` rule), `nya check` over it with `-compiler_dump load`, the `[stage.load]` row, the
`incremental_edit` fuzz target with its `cargo fuzz` wrapper, and the loader's own tests beside the gate tests in
`tests/frontend/database.rs`, `tests/frontend/loader.rs`, `tests/incremental.rs` and `tests/simulation/eio.rs`. A
declaration's name is a `NameId` of the database's interner.

Week 4's checker and first executable landed on 2026-12-23 from `wip/chain-check`: `check.rs` and `lang.rs`, the
`[stage.check]` row, with `prelude`, `language_items`, `scope_declarations`, `names_lost`, `declaration_signature`,
`file_operators`, `body_check` and `function_code` in `database.rs`; the loader adding the prelude, `lib/std/core.nl`;
`lower.rs` from checked bodies to nya IR, an aggregate result through codegen's hidden result address; `nya check`
lowering every function of a program that checks and dumping `check` and `codegen`; `nya build` and `nya run` with
`examples/hello`; the `language_item` and `check` fuzz targets with their wrappers; `FileSystem::rename` for the link;
`tests/examples.rs` over the new CLI. The checker's codes follow master's `N0007`: `N0008` to `N0020`, `N0021` for a
root without `main`, `N0022` for a second operator of a `.none` group. The week's command, `cargo run --package nya
--bin nya -- run examples/hello/main.nl`, prints `hello, world`.

P1a's shared ground for the checker track landed ahead on 2026-12-23: types as ids of a lock-free pool with pointers and
function types, `layout.rs`, the rows of a checked body for every P1a core form with places, blocks, targets and trap
sites, the lowering's input over them, nya IR's blocks, slots, `check`, `trap`, `switch` and `call_value` with their
verifier and code generation, and `check.rs` and `lower.rs` split into a file per item under `check/` and `lower/`.
Beyond hello it checks and lowers `let mut` with a type or a typed value, nested blocks, calls of `noreturn`, `*mut T`
passed as `*T`, and an aggregate read from a local or a field, bound, passed and returned. What an item brings reports
`not supported yet: P1a` in its own file, each node and row a method there: functions and calls in `calls.rs` and
`signatures.rs`; control flow in `control.rs`; integers, conversions and traps in `integers.rs` and `scalars.rs`;
constants, scopes and names in `names.rs`. Function values check, lower and evaluate
since 2026-12-24, R-263.

P1a's structs and places landed on 2026-12-23: literals of structs and unions with a type of their own or their place's,
R-102, R-118; fields read and written through any place, R-028, R-113; `&`, `&mut`, `*pointer`, `**T` and the pointer
read of R-283; `mut` held at each write, R-047; `meta.element`, R-247; and their lowering, natively up to the largest
type. An operator without its operand is `N0015`, each joined `*` or `&` counts against the nesting limit, and a
visibility word before a field is `N0003` with the fix that deletes it. The `check` fuzz target holds that a body the
checker gave up on has a diagnostic, and `[bench.check_literal]` counts a literal's of 4,000 fields, a row that gates
nothing before the first `cargo xtask ci full` writes its count. Indexed elements, P1b, defaults of fields, P3, and
`limits.of`, P1b, report their phase. Open from its reviews: an operator in a type but a prefix `*` or `&`, as `-u8` or
`u8 & u8`, still ends the check as not supported, with no place.
Week 3's corpus, landed ahead of week 1's last items: `nya develop corpus -lines N -seed S` writes generated programs
under `out/corpus/`, exactly N lines, the root `main.nl` importing and calling every unit, from
`fuzz::generate::Corpus`. `benches/compile_frontend.rs`'s `parse_corpus` parses the 100 000-line one through `jobs::map`
at 1 and 8 threads, and `cargo xtask bench --check` gates the ratio as `[stage.parse]`'s `speedup_8`, still 0: the first
`cargo xtask ci full` on the idle reference machine writes it, and that change is committed. The memory breakdown on the
corpus waits for the question on where its table is printed, Questions. Open, before P4's speed gates: the root calls
each unit's `main`, and a unit's `main` does not call every function of its unit, which a build then leaves out, R-197.

P1a's parser half landed on 2026-12-23 from `wip/p1a-syntax-core`: malformed numbers with their fixes, R-262, and
reserved words refused as names, R-122. It passes `r262_malformed_number_is_an_error_at_its_first_wrong_byte` and
`r122_reserved_words_are_no_names_and_limit_words_are`; R-007's four grammar tests in `tests/properties.rs`, the
`std/core` operator fixture among them, passed before it. Open for the checker: `5.0` into `u32`, the exact values of
`exact.rs`, which `r262_leading_zero_bare_dots_and_suffixes_are_errors_with_a_fix` and `check::r262_*` need, and `loop`,
which `r122_limit_is_no_name_anywhere` needs. The parser differential reads a file whose only diagnostics are `N0010` on
a number token as accepted by both, except at a `.` that misses its digit, `5.`, `.5` or `5. and y`, whose nodes are
error nodes and where the grammar still reads `5. and` as a member.

The integers item: a trap prints `trap: <kind> at path:line:column` and exits 101 through the one handler of its
output, the temporary `emitted_trap_handler` until P7, and number literals of every form are exact through `exact.rs`,
into the integers and, checked alone until P3 lowers them, into `f32` and `f64`.

The first `nya lsp`, P2's item begun early, landed on 2026-12-23 from `wip/p2-lsp`: `crates/lsp` with documents as
overlay files, diagnostics of open files and what they import, cancelled by the next edit, formatting, document symbols
and code actions, the `[stage.language_server]` row, the `language_server` fuzz target and `crates/fuzz/src/session.rs`,
the scripted client its tests share. Hover, definition, references, inlay hints, completion with auto import and
signature help are computed in `editor.rs`, `completion.rs` and `query.rs` of `crates/frontend`; the gate tests of R-437
to R-439 pass but the three named here.

What the four editor features lack, with what each waits for. The checker brings, and the server shows it once it does:

- In a generic body, so in most of `std`: every hint, a local's type on hover, fields after `value.` and the wanted type
  first. P5's generics.
- The hint of the variable of a `for`, whose template in `std/core` calls `walk` and `next`: P5's member calls.
  `r437_patterns_and_loops_show_the_types_of_their_names` waits for it. The name a `switch`'s `.value(name)` binds has
  its hint, and so has what stands in an `if` or a `while`; a pattern inside a pattern is P6's.
- No hint before an argument written with its name, and none lost in the rest of such a call: named arguments, P2.
  `r437_an_argument_written_with_its_name_has_no_hint` waits for them.
- A hover on an expansion, R-272: P5's macros.

The server alone could do, after this landed and in this order:

- Attached functions after `value.`, R-146: those a type's own scope declares are read from their declarations; one of
  another scope's type waits for P1b's attachment, a call of one for P5's member calls.
- Variants after a bare `.` and, in the same change, the fields a literal has not written yet, R-439: `member_context`
  of `completion.rs` answers nothing there. The checker knows the wanted type of both already.
  `r439_variants_arguments_and_fields_stand_where_they_go` waits for it.
- Locals and the wanted type inside a function declared in another function's body: `declaration_edited` checks a copy
  of the outer one alone.
- The first completions before the toolchain is read: the 309 files of `std/`, the bindings and the 239 files of
  `engine/`, some 11 MB, are more than the 256 KiB a request reads, so the first requests miss names until the
  background reading is done.
- An alias in a binding or another file the program does not hold, `SDL_InitFlags := Uint32`, is offered as a value and
  not where a type goes until the file imports its scope: the index reads one file at a time and does not know what an
  alias means.
- The error for a project's own `engine.nl` or `sdl.nl` beside an import of the toolchain's, `N0030`, stays in an open
  server after that file is gone until an import changes: `unfiled_naming` looks at the toolchain's places alone.
- A file changed on disk by another program, for a client that registers no watcher, Neovim on Linux among them: a save
  looks again at the files some program holds, `files_on_disk`, but the index of public names, R-438, lists a directory
  once, so a file no program holds keeps its old names, and a new one has none, until the server starts again. Reading
  every file at each save is too slow for a large project; `FileSystem` has no modification time to ask instead.
- Rename and semantic tokens, neither advertised, R-005, and the `nya/*` requests of `crates/cli/src/queries.rs`, R-351.

A panic while a load runs on the server's thread ends that program alone; a load itself is not cancelled by the next
edit, and it may run an open file's queued check or a request while it waits for its own jobs. The dump shows a file's
symbols and not the server's own state, its documents, programs and missing imports, which the log names alone,
`lsp.program` and `lsp.program_files`. Of two open files that import each other, the one opened first is the root of
their program, so what the server shows of a program can depend on the order of opening.
`r402_headless_every_example_and_std_file_parses_and_diagnostics_equal_check`, P4, stays open until `std/` checks without
`not supported yet`. That is no fault of the server: it shows the error at its declaration, where `nya check` writes it
to standard error, R-336. The diagnostics with a code are equal, which
`every_file_of_a_program_is_published_as_nya_check_reports_it` in `tests/lsp/language_server.rs` holds.
The time from an edit of an import to its diagnostics on the 1M-line corpus, R-312, was not measured since
`Loaded::refresh` asks for each held file whether it still stands on disk; it needs the machine without other load.

What a rename has to know: `query::references` also finds the places where an alias stands for its target, whose text is
the alias's name and has to stay; a rename whose uses the checker cannot all reach, or whose new name is taken there, has
to be refused with the reason. A semantic token is wanted for a use of an operator whose declaration has a body, and for
nothing the grammar already colours.

Nested patterns of P5: through payloads and pointers in `switch`, `if let` and `let ... else`, in `patterns.rs` and
`lower/matching.rs`, and the coverage check of R-046 in `coverage.rs`, held to the enumerator of
`crates/fuzz/src/oracle.rs`. Open and reported as P6: struct, range and string patterns, and nested patterns in
the compile time interpreter, which its own agent writes. The enumerator has no pointer types, so no generated `switch`
holds the coverage check to one: add them, an empty payload behind a pointer among them.

Enums, ahead of P6 by the designer's decision of 2026-12-24, in `enums.rs`, R-037: closed and open ones, their values,
`==`, the order an attached `compare` gives, `meta.enum_value`, `meta.values`, `from_value`, a `switch` over them, their
zero, their bytes and constants of them as patterns. Open and reported as P6 or P3: a value whose integer is a call or
another expression the interpreter has to evaluate, as the count of an array is; the constant of an open enum as a
pattern when it holds an integer the enum does not name; `E.from_value` as a function value; `Hashable`, `Equatable` and
`Ordered` over enums; and `meta.Variant`. Open and not reported: the language server finds no declaration for an enum's
value or a union's variant. R-086's enums in a `.ni` file wait for the resolution of such files.

Tuples, ahead of P6, in `tuples.rs`: the type and the literal of R-213, `let` patterns, patterns in `switch` and `for`,
and conversions part by part of R-279. Open and reported as P6: a `let` pattern of a union's one variant; `b1` parts,
R-239; tuples as constants; part conversions in the compile time interpreter. The `==` of a tuple is induced, R-237, and
waits for that.

## Next

### Branches that wait for the next run

Work that is written and not on `master`, as of 2026-12-24. Each is kept as a branch; none is to be deleted before it
landed or the designer dropped it. The gate branches of P5 to P13 are not listed here.

- `wip/raylib-targets`, 7a2df0537, over an older `wip/raylib`: raylib's archives for Windows on `x86_64` and `aarch64`,
  built from mingw-w64's headers, with their hashes. Its Decisions entry is to be written.
- `wip/raylib-targets-waiting`, a0ddf6973: the recipes of SDL and raylib for `aarch64` and `riscv64` Linux, which wait
  for the first question, and of SDL for Windows, which wait for the second. No hash is recorded, so `cargo xtask
  archives --pins` fails there. Against stand-ins for the headers each compiled, and all but SDL's two for Windows
  linked a program.
- `wip/p2-resolver`, 503bcdda5: overloads and operators resolved in two passes, held to a brute-force oracle, and the
  forms that work named for an operator no form reaches. Six commits on c5fe14aee, 7,685 lines in 44 files; 29 files
  conflict, `check/calls.rs`, `check/operators.rs`, `check/signatures.rs`, `database.rs` and the oracle in substance.
  A port and a new review.
- `wip/std-prelude-2`, e5fc675b0: the library's own `core.nl`, `io.nl` and `meta.nl` in place of the trunk's. One
  commit on 05891d2a0; `lib/std/core.nl` and `lib/std/meta.nl` conflict in substance.
- `wip/p5-char-t33`, 54ec186d4: `char`, its literals and comparisons, `..=`, and the walk of a text, over an older form
  of those shifts, on 2cb4ae242. No review yet. It waits for the question on the budgets of `check` and `editor` below.
- `wip/p5-format-land`, 338120245, and `wip/p5-format-scalars`, bb2b31bcc: `io.Writer` and the default forms of the
  scalars, R-209, the entry below.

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

- [ ] Land the open branches.
- [ ] Each lane finds its findings again, since lines have moved.
- [x] The decisions entry and the specs.
- [ ] Two suspected crashes, each with its failing test first: `shape_requirement` can meet itself through a signature
  and has no `cycle_result`, which salsa answers with a panic, read and not reproduced; and the case at
  `check/scopes.rs:310`.
- [ ] The gates with today's numbers, the counting allocator, `cargo xtask same` with its three planted changes, and the
  bench rows that are missing.
- [ ] Measure: before the refactor.

Wave 1, local fixes, side by side:

- [ ] All nine lanes: a borrow in place of a clone and one lookup in place of two, with no change of format. The code
  generation lane takes the vectors of the C ABI shim here.
- [ ] `memory.rs` with its Miri and model tests, by one agent. It lands without a caller, before wave 2.
- [ ] The spike of LLVM's arena: whether the output stays equal and no pointer survives a reset over the whole corpus.
  More than three kept states without a known way out end it, and LLVM stops at `mimalloc`.
- [ ] The cycle tests with two real threads, and a `cycle_result` for `variant_order`.
- [ ] Measure: after wave 1.

Wave 2, threads, which needs `memory.rs`, in this order:

- [ ] `batch_run`, with the bound for the calls that do not grow.
- [ ] Borrowed answers, and cache hits counted for each handle. Measure.
- [ ] The run ahead over declarations, instances, constants and names, with the serial walk before the first report.
- [ ] The reports of the files in parallel, with the serial fold of a file's declarations.
- [ ] Lowering in ranges, and beside it one lowering job for each file.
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
- [ ] LLVM's arena, if its spike passed.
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
- The two gate tests of R-015 on body checks are listed for P2 in `tests/requirements.toml`, though the work moved to P0
  on 2026-12-25. The change that lands the checks on all threads moves them to P0 and R-015's part into the requirements
  column of P0's row with them, since `cargo xtask trace` asks a P0 test of each requirement named there.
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
- The 1 GB of memory for one evaluation stands only in COMPILER_SPEC's memory table, while R-080 states the step budget
  alone. R-080 is to state both.

Left for the rebase after `wip/resolver` and `wip/build-words` have landed:

- Overload resolution, COMPILER_SPEC: the `Arc<[DeclarationId]>` of `overload_set` and the per-body `FxHashMap` over
  argument keys contradict R-378. `wip/resolver` rewrites both sentences and keeps the map.
- R-337: memory the machine refuses is exit 4, while exit 3, "when the environment fails", can be read to cover it. One
  clause settles it.

The ceilings of R-014 are judged for each program by wall time on the reference machine; instruction counts only help to
find the cause.

### Open work

- The first new work once the open branches are on `master`, before any feature, is the refactor of R-378 above. After
  it comes the trial of TPDE for `debug` on Linux, R-294.
- Move the language's own part out of `lib/std` into `lib/language`, ordered by the designer on 2026-12-24, so that
  `lib/` holds `language`, `std`, `engine` and `bindings`. It takes what extends the language itself: the prelude and the
  core templates and shapes (`std/core`), and what else the compiler knows by name. Open: which files exactly,
  `std/meta` among them, and whether their scope names change with the folder. Waits until the open branches are on
  `master`, since all of them touch `lib/std`.
- A `build.nl` at the repository's root, with P5: until the build program runs, one there would turn `nya run
  examples/hello/main.nl` into `not supported yet: P5`. With it the examples run from the checkout, embedding from
  `../../assets/`, since a file's project is the nearest directory above it that holds a `build.nl`, `wip/project-root`.
- `examples/hello_sdl/` takes the place of `examples/triangle/` once `wip/triangle-frontend`, `wip/sdl-scope` and
  `wip/enums` land, and `io.eprintln`, P8, and a `main` that returns a `process.Exit`, P10, work.
  `tests/shipped/main.rs` and `tests/backend/triangle.rs` then read `examples/hello_sdl/main.nl`, and the colours the
  second asserts change: the top, right and left corners are pink, blue and yellow in `examples/triangle/`, and red,
  blue and green here.
- No test draws a frame of `examples/hello_raylib/`: its gate test holds the font in the executable and the clean end
  without a display. raylib's desktop build needs a display, so reading a frame back wants a headless one in the devenv,
  Xvfb for one, and Mesa's software OpenGL.
- nyangine's `Aldrich.ttf` and `iconoir.svg` stay out of `assets/` until a licence is found for each.
- A gap of the simulation, for the audit, COMPILER_SPEC, Deterministic simulation with seeds and faults: the
  `SimulatedExecutor` runs each job to its end on one OS thread, so no seed shows one query waiting for another thread's
  run of it, nor what the waiting thread is told when that run panics. A fault of this kind lost errors of `std/` in
  `nya lsp` and passed every simulated session. Two tests cover it on real threads: in `crates/frontend/src/database.rs`
  one whose order salsa's events force, and in `crates/lsp/src/language_server.rs` one that repeats a server of 8 threads.
- A parameter's default, R-063, for the plan of the next run. The parser reads it and nothing after it does: `nya check`
  answers P2 at a function's parameter with one, and P5 at a macro's. It is the first stop of 10 of the 309 files of
  `std/`, counted on 2026-12-23 on the P5 branches, below. Its seven gate tests, P2's, are listed under R-063 in
  `tests/requirements.toml`. Missing, 1 to 4 being the core:
  1. a default read with the signature, and the error for one that is not trailing, R-143, or that stands in a function
     type or a forward declaration, R-256;
  2. a call that leaves out trailing arguments, the error for such a call that fits two overloads, R-186, and for a call
     of a function value that leaves one out, R-143;
  3. a default checked once, in the scope that declares it, with the parameters before it in reach, and an edit of it
     checking again the callers that leave it out and no others, R-016;
  4. its lowering at each call, each argument run once and a trap of the default naming the call, R-121;
  5. the same for generic functions, attached functions, an operator's parameters after its operands, a default after a
     variadic parameter, R-209, and the calls of macros listed below;
  6. `meta.caller()` as a whole default, its site for an operator, `|>`, an implicit conversion, `!` and a macro, and
     the error for it anywhere else;
  7. the error for a named argument, `greeting = "hi"`, with its help to take an options struct, R-117.
- A membership test under an `or` or a `not`, R-084, whose type meets the shape by an attachment that is not `pub` and
  that the clause's file does not see, R-222, reports P5: one instance answers for every file that names it, and only
  some of them see the attachment. `Membership::is_met` in `crates/frontend/src/check/shapes.rs` says so. `T: Shape` as
  an entry of its own is asked for each call and has the answer.
- Functions of one name that only their `requires` clauses tell apart, R-186: `text_give` and `data_give` of
  `lib/std/console/call.nl`, one `requires T: Shape` and the other `requires not T: Shape`, are N0030 at the second, as
  `requires T: A` beside `requires T: B` is. `function_duplicated` in `crates/frontend/src/check/names.rs` compares the
  parameter and result types alone, and the choice at a use has to leave out a candidate whose clause fails.
- A mistake in a file of `std/` that a program reads has the check read the program a second time: the `names` bench
  counted 66,468,554 instructions with such a mistake in its input, against the budget then of 48,659,612. Its input
  holds none any more, so no bench row measures the case: it wants a row of its own, or a check that does not read
  twice. Beside it, the defaults of the structs of `std/` are checked again in each pass and after each edit; a query of
  their own would end that.
- Constants of struct, array, vector and slice type, R-070: `constant_value` evaluates the body of such a constant,
  reports one without a value once, `N0048`, and one that needs itself through values, `N0041`, once a cycle. Open: a
  count that calls a function, a constant of its own without a name as a list for a slice is; a constant that holds a
  function value passed to a `$step: fn(...)` parameter, which takes it as a value of the run; a `$step` parameter named
  in a list for a slice, P5's; `char`, R-108, whose struct with `@niche(0x110000)` std/core does not declare and whose
  literal has no value yet; `..value` in a struct literal, whose text stands in R-280, and a count over compile time
  parameters, `u8[M + N]`; independent constants evaluated in parallel, R-015; one NaN for a compile time argument as
  for a constant, once a parameter takes one. The generated programs of `crates/fuzz` hold no constants yet, so
  constants have unit tests alone; the interning walk's memory, a few entries for each element of an array of structs
  with floats, is outside the byte budget of R-080. A `b8` constant named by a `b1` one, or the reverse, waits for P2's
  conversion between the two, R-115. Equal data is a second copy where a pointer reaches it: `const FAR: Point = ..;
  const NEAR: *Point = &FAR;`, two `u32`, gives `&FAR` and `NEAR` different addresses, and so does `const TABLE:
  u8[4096] = .{}; const TABLE_AT: *u8[4096] = &TABLE;`. A constant's own block has its type's alignment, one a pointer
  reaches the largest power of two that divides its size, up to a page, since `interpret::Object` does not say it:
  `value_intern` would set it from the types it walks, and the arena's `value_write` and `value_read` keep it.
- On `wasm64` a module that holds the address of another module's function, in a constant's data or elsewhere, and calls
  it nowhere is refused, since WebAssembly types a function and nothing in that module says its type: `symbol_address`
  in `crates/backend/src/codegen_llvm.rs`. A function value of another file, R-263, is such an address, in a constant or
  in a body.
- A cycle through a type or a body, R-198, is reported by the shortest way of names back: where two functions on one
  cycle also call each other, its steps may name those calls and not the constant between them. An edge for what the
  check of a body asked, in place of every name that its text holds, would tell the two apart.
- The language server shows an error whose place is in another file, as a cycle's or a failed constant's may be, at that
  file's lines under the address of the open document: `Report::diagnostic` in `crates/lsp/src/language_server.rs` takes
  the range of the primary label alone. It wants a place in the open document, the rest as related information.
- A file with a generic function, or with a literal that captures, which is one for each type it captures, reads the
  failed constants of the whole program, since any file may reach one of its instances, so an edit anywhere verifies its
  constants again and R-016 is not reached for it: `constant_diagnostics` in `crates/frontend/src/database.rs`. The
  instances of the file's own functions alone would do. A file's own constant visits every body it reaches, also where
  the constants of other files visit the same ones in the same check.
- The `language_server` fuzz target, R-081: its two sessions load what a document reaches three times, about 15 s under
  the sanitizer for a file of `std/`, past the 10 s an input has, so it starts from the files of `examples/` alone. It
  can read `std/` as documents once a session need not load `std/` anew.
- The corpora of the fuzz targets, R-081: `cargo xtask fuzz-smoke` keeps what each run found, and libFuzzer runs it all
  before it looks at its time, so in an old worktree a target can reach the kill at 100 s with no fault in the compiler.
  On 2026-12-24 `language_server` took 74 s for 302 kept inputs, and `bind`, `incremental_edit`, `parse` and
  `parse_differential` tried none of their own either. It wants a bound on what a run keeps or replays.
- The end of a crash's echo in the language server: `Shared::read` gives up after `READS_MAX` echoes, and no test holds
  that since a form of a later phase gives none. A fault at the probe of a query crashes each input of it on its own,
  so a test needs one input that two steps of a check at different places ask.
- The trap report, R-121, on the targets this machine does not run: `aarch64` and `riscv64` Linux, Android and Windows.
  Not run: no program of theirs has trapped. A test reads the records in the objects of `aarch64` Linux and of both
  Windows rows; `ld.lld` put Windows' `.nyatr$a`, `.nyatr$m` and `.nyatr$z` in order in a link made by hand, with a stub
  in the handler's place, and no handler of an exception and no thread that keeps a time limit has run there. Each is
  run with the phase that brings its runner. What the handler leaves open until P7 and R-316: a thread has no alternate
  stack, so a trap met with the stack spent ends the process by a signal without its line; and a library that is
  unloaded leaves its handler installed, as nothing takes it back. On glibc the handler calls `gettid`, there since
  2.30, and `timer_create` and `timer_settime`, in `libc` since 2.34 and in `librt` before, so R-011's stubs for an
  older floor have to give it those names.
- `Range.next` and `Option._?` inlined at `-O2` although they check, P3's exit criterion: a checked `add` is held by
  `assembly_leaves_a_function_inlinable_and_the_address_of_its_block_does_not` in `crates/nya_native`, and
  `trap_records_have_one_format_at_every_level` finds the copy of a trap. The same test for each of the two joins as
  soon as `std` declares it.
- `nya watch` calls `Database::precedence_hold` between each load and the check after it once it lands, as
  `Program::follow` of `crates/lsp/src/language_server.rs` does.
- A form of a later phase in a file of `std/` open in an editor: the server reads such a file by its outline where another
  program holds it, and shows no note for a form that only a generic instance of `std/` reaches, or that only the body of
  another file meets. `nya check` names the phase. The remedy is a note at the declaration whose part was passed over,
  which `Database::names_diagnostics` knows at that point.
- A field's default of a later phase in a struct of `std/`: a file read whole is refused with the phase, and one read by
  its outline passes until a literal takes the default, whose body then names the phase, so nothing wrong lowers.
  `Database::names_diagnostics` has the phase in `CheckedBody::waits_for` and drops it.
- From the twenty and the ten decisions of 2026-12-23, for whoever writes the code: the golden cases their entries name
  wait in `tests/golden/language.md` for their phases. In `editors/tree-sitter-nya/`, `escape_sequence` takes a `\`
  before a line end, with a corpus case. In the frontend, `N0003` for `..value` in a struct literal goes, and with it
  the test `parse_refuses_another_value_s_fields_in_a_struct_literal`.
- The phases of the gate tests and golden cases of R-408 and R-177, and of the golden cases of R-035, R-036 and R-060,
  in `tests/requirements.toml` and in `benches/budgets.toml`'s `[gate.P5.tests]` and `[gate.P6.tests]`, follow the
  Phases table in the change that lands them: the last three P5, the text writer and the refusal of a secret P6.
- P5's row closes parts of R-046, R-120, R-211, R-212, R-236 and R-253, which list no P5 test yet. They are written with
  P5's gate tests, before its first item, or `cargo xtask trace` fails once P5 is the current phase.
- C signatures with structs by value, R-303, P3: the back end lowers them, both ways and variadic, and the frontend's
  half waits for `wip/p3-values` on `master`. `c_import_types_check` in `check/signatures.rs` still refuses them.
  Missing: `FunctionInput` carrying a union's mark and a field's own alignment, as `AggregateLayout::element` carries an
  array's element, for `FunctionBuilder::layout_add_c`; the errors of R-303 at the call, a record
  aligned over 16 bytes by value and an `f16` where C has none, which code generation alone states; `variadic` on
  `Implementation::CImport`, with the arguments' promotion before `call_c_variadic`, whose verifier refuses an argument
  not promoted, and with it the error of R-057 in `check/signatures.rs`; and `@c_export` and `@c_layout` in the
  checker, for which the gate test `tests/c_abi/aggregate.rs` waits.
- P4: clang classifies the C signatures of all modules to generate at once, R-015, R-303. An incremental build looks at
  that wait again: an edit in one module must not ask for every module's signatures.
- The `tag` trap of R-329 for a closed enum that comes from C and holds none of its values, P6, once the entry above is
  on `master`. An enum is its backing scalar in the layout and in the IR. The checker's
  `EnumSignature` in `check/enums.rs` has each value's bits and says whether the enum is `open`, which needs no check. A
  C function's result and a field in memory C wrote are read by a `validated` load, `FunctionBuilder::load_validated`,
  over the ranges of the values' bits; a scalar result, which `call_c` gives as a value and no place, needs a compare
  and a `check` of the kind `tag`.
- Golden cases that the eleven decisions of 2026-12-23 name and that join `tests/golden/language.md` in the change that
  lands what they show. With the binder, R-304, P8: `s22_r304_bound_struct_fields_default_to_zero` and
  `s22_r304_bound_union_field_has_no_default_error`. With the shader backend, R-092, P10: `s31_texture_load_on_the_cpu`,
  `s31_texture_sample_on_the_cpu`, `s31_texture_load_past_the_edge_traps`, `s31_texture_sample_in_vertex_entry_error`,
  `s31_texture_sample_without_sampler_error`, `s31_texture_sample_integer_texel_error`,
  `s31_writable_texture_load_of_another_format_error`, `s31_vertex_index_draws_without_a_buffer`,
  `s31_vertex_index_in_fragment_entry_error` and `s31_instance_index_of_another_type_error`.
- R-309's mutation suite, P2, decided by the designer on 2026-12-23: a deleted `;` whose statement goes on on the same
  line passes with one overlapping diagnostic and a `suggested` `;`. The generators behind `fix_certain` in
  `tests/diagnostics.rs` and for `tests/frontend/diagnostic.rs` still count every `;` as certain.
- P5's MCP gate test in `tests/cli/queries.rs` leaves `fix` out of `MCP_WORDS`, since its phase was open when the test
  was written. It is settled, `nya fix` at P2, and R-340 has `nya mcp` serve fix: at P5 `"fix"` joins the list, with the
  comment above it and the test's hash.
- P8, SDL's archive for `windows` is built without the Direct3D 12 GPU backend, `src/gpu/d3d12` and `SDL_GPU_D3D12`,
  R-404, R-406; `SDL_build_config_windows.h` on wip/p8-archives still sets that define.
- P10, atomics, barriers, `@gpu.local_invocation` and `@gpu.shared`, R-092: decided and declared in
  `lib/std/gpu.nl`, and not in the shader backend yet.
- P10, what no device has run yet: the gate tests of `gpu.trap_read` and of a shader's arithmetic against Vulkan's
  bounds, and `math.log1p`, a series in `lib/std/math/shader.nl` within 5 ULP by a computation in `f32` on the CPU
  alone. They need a `@shader` entry with `@gpu.storage`. A bound holds for one operation, since a device may fuse and
  rearrange, so none of these compares a sum of several; a mark that forbids it, as GLSL's `precise`, is not planned.
- `crates/backend/src/codegen_spirv.rs` and its directory were written before AGENTS.md's rules on readable Rust and
  have not been swept for names, order and destructuring.
- P10, the checker's side of shaders. There: the `@shader` and `@gpu` marks of vertex and fragment entries, what R-091
  forbids over all an entry reaches, `N0049`, and the lowering of an entry with its table of regions. The image
  program's vertex shader, written in nya, draws the exact picture on lavapipe with the fragment shader built by hand.
  Open, each reported or `not_supported` until then, in the order they need each other:
  - `requires is_texel(Texel)`, a clause that calls a function over types, and with it `T: type` parameters and
    `T == f32` as a `b8`, R-082, R-084. A `T: type` is a compile time parameter that takes no place among the run time
    ones; the call reads its type before the other arguments, and the clause's answer is the compile time run of an
    instance without run time parameters. That run asks for the constants it reads and no others: checking any constant
    may ask for a clause, so a run that waits for all constants is a cycle. A clause that asks for itself is an error,
    not a panic. A type's own requirement, `Texture2D(T)`'s, is checked at the call that settles `T`.
  - A generic `@intrinsic`, `fn(texture: Texture2D($Texel), at: f32x2) -> Texel`, R-095. The names are the `gpu.` and
    `shader.` ones of `std/gpu` and `lib/std/math/shader.nl`; each is one `Builtin` of `codegen_spirv.rs`, and
    `Shader::builtins` takes the callee's symbol, which the lowering leaves empty so far. The interpreter answers
    `Code::Foreign`. `lib/std/gpu.nl` writes `T.Texel` for the result; one declaration per texture type needs no such
    form. `sample`, the derivatives and `discard` are an error in an entry that is not a fragment one.
  - `meta.in_shader()`, private to `std/`, R-095. A body that asks it is checked twice, for the host with `false` and
    for a shader with `true`, and the arm not taken is not checked, for it may hold what that run has not. Every walk
    over what an entry reaches, and the lowering, take the shader's body; compile time is a host.
  - With those three the image program's fragment entry, `picture.sample(input.uv)`, and its drawing on lavapipe with
    both entries in nya.
  - The index of an array in a shader, a `u32` by R-091. `lib/std/core.nl` indexes through a pointer to the elements and
    a `u64`, so an entry that reaches an index says P10 once; the lowering needs an access by a `u32` in its place. So
    does one that holds an array of `b1`, whose bits R-277 packs into words of 64.
  - A matrix's column by a variable index, `matrix[column]`, in a shader: the lowering lays a matrix out as a struct of
    its columns, of which SPIR-V takes a constant index alone, so an entry that reaches one says P10. A constant works.
  - A shader's `switch` of many arms with several patterns each, `case 0, 1 { .. }`: each such arm nests one region
    deeper, so past about 200 of them the shader ends in "regions nest deeper than 200", `REGION_DEPTH_MAX`.
  - A constant of a vector, struct or array read in a shader, R-070: its value is a data symbol of the host's program,
    `Place::Named`, so an entry that reaches one says P10; the lowering has to write its bytes as a constant instead.
  - A bench that checks and lowers a `@shader` entry, R-378. No bench input reaches the probes `shader_diagnostics` and
    `lower.shader`, and `tests/checklist.rs` refuses a probe in a stage row that its bench input does not reach, so
    `benches/budgets.toml` can name them only with that bench and its measured budget.
  - Compute entries with `@gpu.storage`, `@gpu.texture`, `@gpu.invocation`, `@gpu.workgroup` and `@gpu.layout`, which
    need slices, R-277.
  - `gpu.spirv(entry)`, which needs constants of slice type, and `gpu.shader_info(entry)`, constants of struct type.
  - R-091's registry callback, whose call the checker does not take yet.
- P1a's exit, clauses of its row no gate test holds yet, their tests to be written after its features: `first_light`'s
  output equal to its C twin's `main.c`; `hello` to an object for every target row; the CI check finding `inkwell` and
  `llvm_sys` only in `crates/nya_native`; the scan of emitted IR for `nsw`, `nuw`, `exact`, `inbounds` and `noundef`;
  `benches/compile_cold` with its fallback counts, the two `cargo build` times and the ORC, lld and IR per line
  measurements; the generator reaching each node kind, opcode and code 100 times; the core `loop`'s `limit` trap.
  At P2, with R-261: an integer literal past 65,536 bits in an untyped constant, R-262.
- P10's gate for R-406, `tests/shaders.rs`: SDL creates every shader of `examples/` from `gpu.spirv` and
  `gpu.shader_info`, and a pipeline of the test is drawn and held against its CPU run. Drawing or dispatching each
  example itself needs its inputs, so that clause joins when `examples/` holds shaders, `overview.nl` first.
- A function that reads a name bound by a pattern over a value at file scope, P6, is `Code::Broken` to the interpreter,
  not `Code::Awaits`: `names_lost` does not tell such a name from one a syntax error lost, so the body's error is silent
  and has no `waits_for`. The driver refuses the program with the form `file_check` gives, so only a caller that
  evaluates before the check sees it. Whoever evaluates constants in the checker, R-070, lets `names_lost` tell the two
  apart, with a test that expects `Cause::Awaits("P6")`.
- `minimum` and `maximum` of R-185: the checker finds a constant attached to a scalar type,
  `a_scalar_type_has_the_constants_of_the_prelude`, but `lib/std/core.nl` declares none, so `u32.maximum` is an unknown
  name. Open are the two for each integer and each float type, a float's `minimum` being `-T.maximum`; the library's own
  core declares them on the shape `Integer`, which gives them to every integer type at P5.
- The evaluation of constants, `constant_order.rs`, R-070 and R-080. Suspended evaluations hold an entry for each callee
  of each function they entered, outside the byte budget: 5000 constants through one function that names them all took
  187 MB at their peak, 10000 took 532 MB. A constant with a value whose names lead around in a circle is evaluated
  twice, suspended and by its query. A count starts with no value known, so in a chain of constants that are each a
  count too, the evaluations grow with the square of its length: `constant_evaluate` has yet to look at what
  `constant_count_value` gave. A count in a function's local, whose constant calls a function with the next such count,
  still nests one evaluation in another by a depth the program chooses, and a deep one ends the compiler; its repair is
  that of the count cycles, on `declaration_needs`. The bytes of a slice's storage past its `count` stay in the constant
  and are not walked, so a NaN or a pointer to nothing there stays as it is; no program reaches them before
  `meta.arena`.
- `references` may miss the import of a C function whose symbol holds a dot, `@c_import(symbol = "foo.bar")`, which
  R-057 allows: `symbol_find` in `crates/frontend/src/query.rs` takes a symbol with a dot for one of nya's own.
- `[stage.constants]` spent, on 2026-12-23, 13.2 million of its 52 million instructions for 320 constants in
  `instance_symbol`, which writes the symbol of a function and of each callee into every `FunctionInput`, one time for
  the lowering and one for the bytecode, which reads none.
- R-197, a side that never runs, `check/dead_arms.rs`: such an arm is checked, and it is in no generated code. The
  condition's value is found over scalar constants, their fields, comparisons, `and`, `or` and a nested `switch`; any
  other condition keeps both sides. Open, with their P5 gate tests: a function declared in such an arm, a literal
  included, is still checked and the generic instances its body calls are still made, so an error in one of them is
  reported, though none is lowered, since `program_instances_build` starts from every declaration; a declared constant
  that only such an arm names is still evaluated and its error reported; `requires` over values, macros and
  `build.target` and `build.mode`, whose constants no phase before P5 gives; an `asm` block for another architecture;
  the arm of an `unroll for` copy, R-075; and a shader, whose code keeps both sides.
- R-105, `file.embed`, `check/embed.rs` and `loader.rs`: a path that is a string literal, called by the name `embed`.
  Open, each P5: a path from another constant expression and `embed` bound to another name, which report P5 since the
  loader does not see them; the warning when a file changed during the build, R-017; a save of an embedded file reaching
  the running program, R-018, which calls `Database::embeds_apply`, or the language server's, which reads it again once
  an import or an embed of an open file changes; and the gate tests with a vendored package, which wait for
  `harness::sim::git_repository_write` and git imports, R-286. The language server finds an open document only under the
  path its client opened, `Overlay::read`, and `embeds_read` reads the path its links lead to: an embedded file with
  unsaved changes that is reached through a symbolic link is read from the disk, and one that was never saved there does
  not read. A package is known by a `.git` below `vendor/` alone: the cache per user of R-286 and a source archive
  without one need another way to know its directory. A program reaches `embed` through `std/file`, and that file's
  imports are ahead of the checker: `lib/std/allocation.nl` and more than 100 of the 309 files of `std/` have no
  outline, for a tag before a declaration, `#context.Field.{ ... }`, among other things, so each is read whole and its
  errors are the program's. Until those files check, a program that imports `std/file` is refused, and the tests of
  `embed` have a `std/file` of their own.
- P4's FastISel counters count apart, beside a `musttail`'s fallbacks, those of a call through a function value on
  `aarch64`, whose environment is a `nest` argument, R-053, R-294.
- A literal without captures or a named function given where a `c_fn` is wanted, R-201, is not built: neither the
  checker nor the lowering makes a `c_fn` value.
- A constant or a function literal in a body that names a compile time parameter of the function around it, R-210, is
  reported as not supported yet, P5: it needs an instance of the body's declarations for each instance of that function.
- Instances that nest past 64, R-311, end in "not supported yet", P5, in `program_instances_build` and `type_layout`:
  the error is to name the depth, the argument that grows and what `limit depth` sets, as
  `check::r311_instantiation_nests_at_most_64_unless_limit_depth_raises_it` reads it.
- A generic function passed to a `$` parameter, R-373, whose `requires` the types there do not meet is reported as a
  type mismatch, `N0009`: `named_candidate_bind` gives no reason, so the call cannot name the entry that is missed,
  R-052.
- R-066's code action, which moves a capture block without control flow out into a function, waits for the language
  server's features on `wip/lsp-answers`; its gate test is
  `check::r066_the_language_server_moves_a_capture_block_without_control_flow_out_into_a_function`.
- P5, the shifts, R-116 and R-045, after the change that brought them. `1 << n` takes no type yet from the parameter of
  a call, `f(1 << n)`, from a conversion, `u64.(1 << n)`, or from the other end of a range: the error asks for
  `u64.(1)`, until R-282's resolver hands these places their type. `math.shl_exact` and `math.shift_right_arithmetic`
  are not declared, and `r116_shifts_discard_and_trap_past_the_width` calls both, so it stays open. A count of an array
  that shifts bits out of its type, `T[SIZE << 63]`, reports P3. `Intrinsic::signature` gives a count the shifted type,
  so a shift's intrinsic as the root of an evaluation takes no count of another width; nothing begins one there today.
- Week 1's remaining items in order: `tests/checklist.rs`, `tests/determinism.rs`, the dotfiles request.
- The copies of small functions that a link does not take, R-069, stay in a `debug` executable. Measured on hello and on
  the 19 programs of `benches/runtime_release` that build: in `debug` 48 of hello's 416 bytes of text, at most 18 bytes
  and 0.48% in the others; in `release` none, since LLVM drops a copy it inlined everywhere. Tried and working by hand:
  at `-O0` each copied function in a section of its own, `.text.<symbol>`, and its trap records in a global tied to it by
  `!associated`, so that the linker drops both. It needs `--gc-sections` in every link, which only a link with a shipped
  library passes today, and for GNU ld `-z start-stop-gc`, lld's default, since it otherwise keeps every `nya_traps`
  section; mold has no such flag and keeps them. Take it up with the link through lld at P8.
- P3, R-032: `benches/runtime_release` prints no `runtime_release::sum_checked` and `::sum_wrap`, and
  `benches/budgets.toml` has no `[runtime_release] checked_over_sum_wrap_max`; both land with what the open gate test
  `r032_runtime_release_fails_a_checked_sum_slower_than_1_5x_its_sum_wrap_twin` asks.
- Week 4's backend, landed ahead of the checker: `crates/backend` (`ir.rs`, `ir/opcode.rs`, `codegen_llvm.rs`,
  `link.rs`), `crates/nya_native` and `crates/fuzz/src/generate_ir.rs`, its `[stage.codegen]` row measured through
  `compile_frontend::codegen` and fuzzed by the `codegen` target over generated IR, COMPILER_SPEC, Fuzzing's 20th row.
  Open around it: the trap kind reaching the crash handler, R-158; `-mode dev`, R-002's `-O1`, which reports `not
  supported yet: P1a`.
- The backend's aggregate arguments, `crates/backend`. `IrFunction::frame_bytes` counts one slot for each aggregate a
  `tail_call` passes, where codegen gives one only to a parameter passed at another position, so the frame it reports
  can be too large, never too small.
- What code generation costs in `debug`, measured 2026-12-23 on 5575ff6f with the targets, not worked on. Programs of
  `nya develop corpus` have no FastISel fallback: 17 modules of three seeds pass `llc -O0 -fast-isel-abort=3`. In the
  bench `compile_frontend::codegen` SelectionDAG takes 48.8 of 194.3 million instructions; its IR is generated and two
  of its ten integer classes are 128 bits wide, which always fall back, Questions, R-294, with what splitting its blocks
  costs. For 107,000 lines of the corpus a debug build took 1.2 s where `clang -O0` took 0.63 s for as much C, so the
  cause lies elsewhere. In the LLVM IR of that corpus program, not in the bench's, and not weighed by a build yet: 8,938
  of 21,716 jumps go to a block nothing else enters, 4,882 of them to the next one; 1,643 of 3,044 `phi`s have one
  value; a comparison is widened to its byte and compared with zero again before the branch that reads it; an index of
  zero still writes a `getelementptr`; and each checked operation adds a block for its trap, which C does not have.
- Before a mode runs LLVM's passes, after the dump of `-compiler_dump llvm_passes`: tests of `nya`'s own output for a
  function whose IR differs after them and for one missing on a side (`; none`, null), which `-O0` reaches neither of;
  and inkwell 0.11.0's `run_passes`, which wraps the string of `LLVMGetErrorMessage` in an `LLVMString`, freed by
  `LLVMDisposeMessage` and not `LLVMDisposeErrorMessage`, where the pipeline fails.
- Week 2's other items: `crates/harness/src/intern.rs`; `editors/tree-sitter-nya/` brought to the first line;
  `generate.rs` feeding the `parse` and `format` bench inputs, a budget change by dated decision, since the inputs
  change.
- `tests/diagnostics/` goldens still to write, by P2, R-145: `N0002`, `N0014`, `N0018`, `N0021` to `N0026`. `N0014` and
  `N0022` need the prelude and wait for `golden_render`'s question below, as does `N0002`, whose `.read_fails` names the
  absolute path the loader reads, `/project/tests/diagnostics/N0002.nl`. `N0018` waits for P2's overload choice, R-186:
  today the checker gives it only at a use of two equal conversions or operators, which R-186 makes an error at the
  second declaration instead. `N0021` waits for its own question below.
- R-004 ticks once `fuzz::model::first_light_case` lands, the one thing its 10k-seed gate test waits for; R-262 once the
  checker's literal rules do.
- `-completions` for bash, zsh and nushell from the command table, COMPILER_SPEC, Dependencies.
- The `mutate` bench calls `Mutator::batch` and the lex target directly, 16 batches of 4096 inputs, without
  `watched_run`, whose watchdog wakes as the scheduler lets it; `mutation_run` itself has no instruction gate.
- `RealEnvironment::variable` reads a variable that is not UTF-8 as absent; decide whether it should be an error, as
  `Environment::arguments` is.
- The program generator, `crates/fuzz/src/generate.rs`, is judged today by the lexer, its own soundness walk,
  `tests/fuzz/generate.rs`, and the parser: `tests/properties.rs` requires every program of `format_idempotent`'s 10 000
  seeds to parse with no diagnostic and to format idempotently, through `nya format` too, and draws generated programs
  into `parse_lossless` (10 000 seeds), `parse_print_parse_equal` (2 000) and the mutated inputs of
  `format_never_refuses_and_is_idempotent_on_any_input` (10 000). Still to add: `parse_print_parse_equal` over 10k seeds
  of `program_generate` alone. With the checker: `check` passes with no diagnostic, R-210's rule that a `let mut` from
  untyped literals states its type among them, and every expression's checked type is the tree's `type_index`, which
  retires the walk's `InferredLet`, `OperandTyped`, `PointerRead`, `Shift` and `LoopLimit` rules into the checker's
  verdict. With the interpreter and the two builds: the three run it alike, COMPILER_SPEC, Fuzzing. Before that
  differential is useful the generator needs P1a's typed value model, `crates/fuzz/src/model.rs`, R-346: today divisors,
  shift amounts and loop guards are drawn with no range control, so programs trap early and often (seed 5 prints `0 /
  u8.(0o0)` and `728165856303480591 % ((0 - u64.(0)) ^ 0b0)`, seed 17 `u8.(1) >> 169`), where R-346 asks for operands
  steered into range and traps planted at a set rate.

- `crates/fuzz/src/generate.rs` drawing `not` before `(`, `.name` and prefix symbols, once `std/core` declares
  `(not _)` at P1a: until then a program holding one would not check.
- `crates/frontend/src/database.rs`, `fault_tokens`, and `check/signatures.rs`: a statement that may not stand at file
  scope, `let k := 1;`, is two `N0003` at one byte, the parser's and the checker's, and the parser's, which has no
  `Error` node, puts the declaration before it in doubt, so an unknown name in that one is not reported.
- A variant written through its type, R-118: in a body `Shape.point`, `Shape.circle(...)` and a path that goes on after
  one, `Shape.point.area()`, report P3, which builds them. Still errors of a valid program: the value of a constant,
  `const DOT := Shape.point;`, and a variant through a type with arguments, `Option(u32).none`.
  `r118_union_values_are_variants_and_payload_variants_are_functions` waits for all of it.
- `crates/frontend/src/check/patterns.rs`, `coverage_check`: a generic body has no judgement at its definition, R-046,
  R-084, since only its instances are checked, and those report no unreachable arm. So an arm that is dead in every
  instance, a second `case .none {}`, is not reported.
- `crates/frontend/src/check/patterns.rs`, `names_number`: a constant whose integer is in error, `const L := 0755;` or
  `const L: u8 = 300;`, reads as no number, so `case L {` is also `N0030`, "`L` shadows a constant of this file".
- `crates/frontend/src/database.rs`, `names_lost_build`: a reserved word as a declaration's name, `const if := 1;`,
  silences every unknown name of the file, though the lost name is known and nothing can refer to it.
- A private declaration added to a file checks every body that names one of its public ones again: what a name finds
  holds the file's whole `DeclarationTable`, compared by value. Measured 2026-12-23, debug build: one private constant
  added to a file whose one function 1000 functions of another file call executes 1002 `body_check`s and 2
  `declaration_signature`s, 6.6 ms, with 10 callers 12 and 2; a line moved in it none, a private constant's value
  changed 1 and 1. To land: a public table of its own that other files read.
- `tests/frontend/check.rs`, `r014_frontend_over_a_million_generated_lines_under_one_second_on_one_core`: writes a
  corpus of a million lines in each `cargo xtask ci fast`; its share of `ci: took` is unmeasured.
- `benches/budgets.toml`, `[stage.parse]`, `speedup_8`: still 0; the first `cargo xtask ci full` on the idle reference
  machine sets it, and that change is to be committed.
- `xtask/src/parent.rs`, `vacuous_tests_report`: an added test whose name cargo's own configuration hides on the parent
  reads as red there, so a vacuous one passes unseen.
- `xtask/src/ci.rs`, `not_run_line`: counts the shuttle test but points to `cargo xtask parent --tier full`, which
  leaves it out; only `cargo xtask ci full` runs it.
- `xtask/src/change.rs`, `change_parts_list`: a loosening that landed without a Decisions entry fails a later branch
  that merges the trunk; it fails closed.
- `tests/properties.rs`, `expand_diagnostics_lie_in_the_file_they_name`: a property to write that applies each edit a
  diagnostic of an expansion offers and parses the result again.
- `crates/fuzz/src/evaluate.rs`, `USER_FORMS`: a form to add whose quote holds a `let ... else`.
- `crates/frontend/src/query.rs`, `names_build`: a template's quote answers no `definition`, `type` or `references`, so
  a declaration only a quote uses shows no use. The names of a quote belong to the template's scope, R-271.
- Readability, Luca's order of 2026-12-23 for all of the compiler: a file opens with its steps and the function of each,
  names say what they do, little is destructured. `crates/frontend/src/expand.rs`
  still owes that pass.

Known wrong or unproven in the library of `std/`, found by reading:

- `std/`: 306 of its 309 files have only been parsed. `nya check` stops at P5, in `lib/std/math/shader.nl` at P1a,
  before their types, so only the trunk's `core.nl`, `io.nl` and `meta.nl` are checked, and most of the library has
  never run.
- `std/`, what stops each of the 309 files first, counted on 2026-12-23 with `nya check` over the P5 branches of
  constants and tags, before enums, optional pointers and function values. The first stop may lie in a file it reaches.
  Those branches stood on a loader that did not resolve a directory: 679 `N0007` over the runs of 305 files, an import
  reached from several files counted at each, which hides what is behind them, so this is an order of work and no
  progress measure. An `enum` 88 files; a `requires` clause of a form the checker does not read 63; a type that starts
  with an operator, taken for `?*T` and not confirmed file by file, 47; an `@intrinsic` of a later phase 20; other type
  syntax 17; a constant's path through what is no scope 12, `lib/std/container.nl`, `heap.nl`, `map.nl` and `handle.nl`
  among them; a parameter's default 10; `distinct` 9; an operator chain in a constant 8; 33 in places that stop five
  files or fewer each. Among these 33, `core.nl` and `lib/std/math/shader.nl` ended in errors instead, 128 of them for
  intrinsics those branches did not know, so `core.nl` was not clean there though the trunk checks its own. `io.nl` and
  `meta.nl` checked clean. The clauses the library writes most, by uses: `T: Float` 46, `T: Integer` 36,
  `V: Vector and V.Lane: Float` 12, `V: Vector and V.Lane: Numeric` and `I: Integer` 11 each, `F: Applicative` 10,
  `T: Formattable` 9, `T: Unsigned` and `T: Ordered` 7 each, `T: Serializable`, `T: Bindable` and
  `meta.kind(F) is .enum` 6 each, `T: Numeric`, `M: Monad`, `T == void`, `meta.kind(P) is .pointer` and
  `bytes.count > 0` 5 each.
- `lib/std/core.nl`, `io.nl` and `meta.nl` of the library wait on `wip/std-prelude-2`, the trunk's own in their place,
  so `Slice`, `Result` and many more names of `std/` and `engine/` do not resolve. Each comes over in parts, a part as
  soon as its phase lands. The phases below follow from Plan and what the files use; none was tried.
- `lib/std/meta.nl`, whole at P7, the first of the three: at P5 the intrinsics and types of reflection that name no
  `?T`, and `meta.Code.prefixed` with its `?meta.Literal`, R-281, at P6 the others that name one, R-034, and at P7 the
  rest, once `std/arena`, `std/error`, `std/list`, `std/slice` and `std/text`, which it imports, check.
- `lib/std/core.nl`, whole at P9, block by block, each with those of its 19 imports it uses: at P1b `Option`, `Slice`,
  ranges, `and`, `or` and the control forms the parser reads; at P5 `Result`, `!` and `?`, R-035, R-036, the generic
  operators and the templates that splice a label or a bound, `loop:$label` and `limit $bound`, 14 syntax errors today,
  R-268; at P6 the shapes, R-223, R-237; at P7 `Parseable`, printing and the test tags; at P9 `Sendable`, R-250.
- `{x:?}`, R-209, is `not supported yet: P5` until reflection lands, and its gate test
  `r209_debug_form_quotes_and_reflects` in `tests/frontend/expand.rs` stays open until then.
- Calls of macros, R-255, that wait inside P5: one that runs code, one with a default or a named argument, one attached
  to a type, and one declared in a body or in the prelude. Two parts wait with them: the note that shows a macro's
  expansion in an error, R-272, which `r255_error_in_an_expansion_names_the_call_with_a_note` holds, and the arguments
  in the notes of an expansion past the depth of 64, R-274, which name the macros alone until one runs code.
- Macros that run code, R-255, over the compile time interpreter, in this order, a program using them from the third on:
  1. The checker reads the body of a function returning `meta.Code` as any other. `meta.Code` is a type of compile time
     alone, `quote { ... }` a value of it whose `$name`s are checked as expressions, and a call of another macro in
     such a body, outside its quotes, an ordinary call. So `UseFinder` expands no call there, and
     `declaration_signature` gives a function's signature where it now says `not supported yet: P5`.
  2. The interpreter holds a tree as an allocation of its own kind, as it holds a function's address: a pointer in a
     register, its content a quote of a declaration by node beside the values of its splices, an operand of the call by
     its place and kind, or a list of trees, so no token is copied while it runs. What leaves the evaluation, its result
     or a `$` argument of another, is copied out once and keyed by its content, its tokens with their file of origin,
     never by an address or by a quote's node alone, so the memo and the encoding of R-289 hold. Trees count toward the
     byte budget of R-080 and in the trace counter `interpret.tree_bytes`. No program sees a tree's identity: comparing
     two compares what they hold, or is an error where no requirement defines it. Four instructions: a tree from a
     quote, `meta.Code.empty`, `append` and `kind`.
  3. A call asks `evaluation` with its operands' kinds and its `$` arguments, a literal or a constant at first, so equal
     calls share one run whatever their operands say. The returned tree's quotes then expand as nested uses, each a
     `template_copy` whose key gains the quote beside the declaration and the shape of the operands, through the passes
     that write templates today. A macro that needs its own expansion to be checked is R-198's error, by salsa's cycle.
  4. A splice is checked against the kind its place takes. A trap, a budget or an effect in a macro is one error at the
     call written in the source, with the interpreter's call stack, R-077, R-080, and the notes of R-272 and R-274 show
     each call with its arguments.
  Gate tests by then: `r255_macro_expands_where_it_stands_and_helpers_return_trees` and
  `r267_quote_and_user_macro_run_compile_time_code`, the second once `println` prints an `f"..."`, and the splice kinds,
  effect and depth tests of R-255 and R-274. It needs the chain on the interpreter, with slices, constants and function
  values. The coordinator confirmed that a tree lives in the memory of the evaluation that made it, where COMPILER_SPEC,
  Compile time memory, has `meta.Code` a handle into the type pool, which would keep every step of an accumulator for
  the session. The change that builds it amends that text, with a dated Decisions entry by the agent.
- `io.Writer` and the default forms of the scalars, R-209, are written on the branch `wip/p5-format-land` and do not
  land yet: `lib/std/core.nl` and `lib/std/io.nl` would import `std/error` and `std/text`, whose imports reach 124 files
  of `std` with mistakes, and every program then reports 1210 errors. They wait for an import of `std` read only where a
  used declaration needs it, or for those files to be whole.
- The members of the scalars that `std/convert` and `std/text/number` read, `u8.maximum` and `s8.to_bits` among them,
  are on the branch `wip/p5-format-scalars`, over the constants, and their tests pass there. Each program pays for the
  162 lines they add to `lib/std/core.nl`, which puts five counts more than the allowed 10% above their budgets: `query`
  42946226 for 37120438, where it was 31198714 without them, `editor` 16979914 for 13956173, `check_grown_std` 19021793
  for 15369515, `language_server` 44388764 for 37958554 and `language_server_place` 17355929 for 14935364. Without them
  all five are within the 10%. Both branches wait for the next run, and the scalars for a prelude whose unused
  declarations cost less. Also missing are P3's float conversions, the bitcast of a float, for `to_bits`, `from_bits`,
  `infinity` and `nan` of `f32` and `f64`, and a type as an attached constant, `u8.Bits := u8`, which
  `lib/std/convert.nl` reads as `T.Bits`.
- `lib/std/core.nl`, before it is whole: its names `bench`, `Integer`, `OneOf`, `Plain` and `traps` are also constants
  of `lib/std/build.nl`, `lib/std/meta.nl`, `lib/std/cli.nl`, `lib/std/text/index.nl`, `lib/std/test/index.nl` and
  `lib/std/test/tags.nl`, which R-021 then refuses as shadowing.
- `lib/std/core.nl`, `io.nl` and `meta.nl` import `std/text`, `io.nl` also `std/math`, and both are directories, which
  the loader resolves. The loader reads the prelude for every program, so a part that brings one of these imports makes
  every program load that directory's files, and what `nya check` does not support in them yet stops every program:
  a part comes over with such an import once those files check.
- `lib/std/io.nl`, whole at P9: at P5 `print` and `println` as macros and `Writer`'s `write`, with the `error.Error` it
  returns and the `format` of the integers, `f32`, `f64`, `b8`, `b1`, `char` and `String`, R-209; at P7 the streams and
  `Reader`, which need the rest of `std/error` and `std/text`; at P8 `eprint`, `eprintln` and the rest of R-317; at P9
  `Stream`, whose lock comes from `std/thread` and `std/atomic`, R-202, R-250.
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
`std/` of `wip/std-library`, whose `core.nl`, `io.nl` and `meta.nl` have to reach the trunk first, with
`wip/std-prelude`. Nothing below holds a phase; each is a point a review left, by file and place.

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

- `CheckedBody::callees` keeps the reading `(_[_])` of a receiver that was then reached to be written, so a function
  nothing calls is lowered beside the one that is, `call_push` in `crates/frontend/src/check/calls.rs`.
- A template's operand that is an element is reached to be read, so a quote that writes it, `$a = 1` over `values[0]`,
  is an error where the code written by hand is none, R-268. Expansion knows whether a quote writes an operand, and the
  checker then reaches it to be written.
- An argument that never gives a value fits no overload: `values[{ stop(1); 0 }]`, `stop` returning `noreturn`, is "no
  overload takes `noreturn`". A `noreturn` value agrees with any type, R-060, so such a call ends its path unjudged.
- A generator of sources for indexes, judged by a reference evaluator over output, exit code and trap site: struct
  literal and union indexes, blocks, `let`, loops and labels in them, over types whose reading and writing `(_[_])` take
  different index types. Neither `generate_body.rs` nor `generate.rs` of `crates/fuzz` writes such sources.
- A trap that a call of `std` reaches names the user's line, R-121, beyond the index operators, which do: an index
  inside an ordinary `std` function names std's own line where R-121 wants the first byte of the user's call, and a
  walk's check, today the `overflow` of `RangeFrom.next` alone, wants the `for` word. A body in the place of each such
  call would grow the code without limit, so both wait for P7's stack, R-242, which finds the caller by its return
  address. PROJECT_SPEC, Decisions, 2026-12-24, an index's trap.
- A small function that indexes passes the 32 nya IR instructions up to which the units of a `release` build copy each
  other's functions, once the check stands in it. Measured by its author: 2,000 functions that each write one index
  alone take 4,292,480 bytes of `release` objects, against 2,048,712 with the call of `std`; the mixed program of the
  Decisions entry grows by 14.6%. The count, `is_small` in `codegen_llvm/sharing.rs`, leaves traps out already: such a
  function has 31 instructions with the call and 38 with the check, 37 without the `check` row, the rest being the
  count's load, the compare and the element's address. A better measure than a count of rows would help, a higher limit
  would copy more of every program.
- The index operators whose body stands in the place of each call, `is_inlined_within` in `check/input.rs`, have no
  bound on size. `Map.(_[_] = _)` of `lib/std/map.nl` calls `get_or_put`, which grows the table, so each `map[k] = v`
  outside `std` would hold all of it. The file does not check yet. Whoever lands it measures a program with many such
  writes against the 10% and 15% of that Decisions entry, taken on arrays and slices alone, and bounds the rule if it is
  over.
- `b8.(OFF)` over `const OFF := false;` and `b8.(true and false)` are refused with N0011, though R-044 and R-261 type an
  untyped boolean by the conversion as they do `b8.(true)`, `convert_check` in `crates/frontend/src/check/integers.rs`.
  The conversions between `b1` and `b8` of a value known when the program runs, R-115, wait for P2.
- `values[index] += 1` over a type that attaches `(_[_] = _)` is "not supported yet: P2", R-116, `check/places.rs`. By
  R-326 the receiver and the index are evaluated once, the element is read through `(_[_])`, then the right side, then
  one write goes through `(_[_] = _)`. The way agreed: the receiver's address, reached to be written, and the index each
  go into a local, both calls read these locals, and a conversion stands after the read, since the two overloads may
  take different types. The rows this adds count in `rows_extra`, or `rows_complete_assert` stops a debug build.

`Result`, `!` and `?`, P5, R-035 and R-036:
`Result` and `Branch` in `std/core`, `!` returning the error and `?` dropping it, unions written in place and widened by
their variants, and the wraps of R-120. What stays open:

- The `site` of R-063 and `propagated` of R-242: `Result.(_!)` takes no `meta.caller()` default and calls no
  `propagated`, both added in `std` alone once `meta.caller` and `std/error` exist.
- `or`, `or_error` and the help that writes them for a `?` in a `Result` function, R-034.
- An error union inferred as `Result(T, _)`, and `error.Error`, R-253; the trace handle in the layout of a union
  written in place, R-213.
- A call of an overloaded free function whose argument would wrap or widen, reported as P2; and the conversions part by
  part through arrays and the fields of a struct, R-279, `u8[2]` into `u32[2]`, still a mismatch.
- Patterns inside patterns, `case .error(.empty)`, P6; until then a second `switch` reads the error.
- A bare `.none` arm that takes `?T` from the other arms' `T`, and `$M($A)`, R-120.
- A `main` that returns a `Result`; the stopping path out of line in the backend, and the language server's mark at
  each early return, R-036.
- An `induced` without a `requires`, over the parts of a type, R-237.

A phase that `language_items` keeps, `crates/frontend/src/database.rs`: no test holds it since tags are built, R-073,
because no form is left that stops that query. `an_edit_of_a_form_of_a_later_phase_is_noticed_by_all_that_read_it` and
`a_form_of_a_later_phase_runs_no_query_twice_for_one_input` stop the signature of `void` in its place. The first form
that can stop the query again gets a row in both.

## Spec gaps decided by the agent

- 2026-12-23, P3's values in the checker: floats, list literals and untyped literals; vectors and matrices as their lane
  type's operators lane by lane, and the order of a matrix product's sums; which jumps a deferred statement may hold and
  when a failure is asked; what a refused zero, default or view as bytes names; floats, vectors and `defer` in the
  interpreter; the evaluation of a constant; PROJECT_SPEC, Decisions. A struct whose field passes the largest size and
  takes a default is reported twice, at the struct and at a function that asks for the struct's default, R-142. Open,
  R-045: a vector among an array's values,
  `let packed: f32[4] = .{ position.xyz, 1 };`, waits for P3, whose row that lays its lanes out in the array is not
  written. R-045 is not ticked and P3 does not end before that. Open, R-439: completion offers the scalar types and not
  the vector and matrix ones, and no lane after a vector's `.`.
- 2026-12-23, which types a shape's `induced` with a `requires` makes members, and a shape named by a path;
  PROJECT_SPEC, Decisions.
- 2026-12-23, `Result`, `!` and `?`: what `!` asks of an error until `Propagating` exists, which unions convert into
  which, and that a wrap, a widening and an early return are rows the checker had; PROJECT_SPEC, Decisions.
- 2026-12-23, nya IR's remaining rows: vectors as type words, where `f16` stands, the module's own fused multiply-add,
  the checked conversions, a `validated` load's ranges, atomics past the lock-free width, `__nya_yield`, cleanup scopes;
  PROJECT_SPEC, Decisions.
- 2026-12-22, P2's query-counter gate: a body edit executes `file_parse`, `file_summary` and `file_diagnostics` once
  each and no other query of the table outside its body's; the language server's jobs run on the seed's
  `SimulatedExecutor` on a simulated platform; PROJECT_SPEC, Decisions.
- 2026-12-22, week 4's nya IR, code generation and link: the module's symbol table, the flat function arrays and
  constant records, aggregates as addresses, an aggregate argument by address and only an aggregate result waiting for
  P1a, the bitwise rows over integers and `b1`, the module-name and symbol rules, the context added by codegen, traps
  as `llvm.trap`, C imports called by the call site's type, text once per byte string, a module split over 100 functions
  and verified once, FastISel's two `llvm_sys` calls, `cc` given objects sorted by name, hello's IR and the IR generator
  in `crates/fuzz/src/generate_ir.rs`; PROJECT_SPEC, Decisions.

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
  tests reported (failing since the designer's answer when the change touches sources) and twice the timebox failing the
  run until `timebox_decision:` dates the decision, the traceability checks with full-tier ticks left to `cargo xtask ci
  full`, and the poison-flag rule left to P1a's backend test; PROJECT_SPEC, Decisions.
- 2026-12-22, the cargo-fuzz package and `cargo xtask fuzz-smoke`: the manifest's own `[workspace]`, the toolchain
  check through the devenv, every wrapper each run, the 10 s hang limit and the outputs under `target/fuzz/`;
  PROJECT_SPEC, Decisions.
- 2026-12-22, week 4's `std`: the operator set before P1a and the shifts waiting on R-116's `$U`, `@precedence` on
  every overload, `.none` on `range`, `compare` and `equal`, R-269's literal, `compare_` intrinsics returning `b8`,
  the checker skipping `PRECEDENCE`'s value, `lib/std/meta.nl` opening with its scope line alone, `std/io`'s `write`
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

- 2026-12-23, week 3's corpus and `speedup_8`: the corpus's units, root and line count, and the ratio's measure, floor
  and ratchet; PROJECT_SPEC, Decisions.
- 2026-12-22, the long run at a gate: `gate: <phase>` in this header naming the current phase makes `cargo xtask ci
  full` the gate's run, `NYA_GATE=1`, a hundred times the seed budgets, ten times the input budgets, fuzz-smoke an hour
  each; PROJECT_SPEC, Decisions.
- 2026-12-22, `nya-sim` in `cargo xtask ci full`: run through the simulation tier's tests that spawn it, no flag;
  PROJECT_SPEC, Decisions.

- 2026-12-22, P4's gate: ORC under `nya run` and per-file modules, R-002, R-069; cold, warm and stage budgets read from
  `benches/budgets.toml`, R-014; the watch session's revisions and events, R-018, R-352, with R-018's and R-352's
  later parts moved to P5, P7, P8 and P10; the call table, safe points and the owner-only agent socket with the
  `socket_refused` log, R-019, R-353; the last rewrite of a watch session and the `[speed]` rows, R-016; the harness
  column's names, `[bench]` rows and `lib/std/hot.nl`'s functions; the Neovim plugin's names, R-402. One schema of the
  `watch` event across the four groups that wrote one: `kind`, `revision`, `symbols`, `time_ms` in milliseconds with
  microsecond precision, `rebuild_ms` on `pending`, `caller`, and `threads` on `held` by index in start order, a held
  event written once the patch waited 1000 ms; R-336, COMPILER_SPEC, Hot reload (compiler side), PROJECT_SPEC,
  Decisions.
  - ORC, at P4, and lld, at P8, bring their shims into `crates/nya_native`, whose budget of 3,720 lines has no room for
    them, nor for the `SimpleRemoteEPC` session and the `MemoryAccess` calls: the crate measures 3,710 with the trap
    report. Before either lands, the designer decides on its measured number, 2026-12-24.
- 2026-12-22, the parser's edges (recovery to the line's end; a nesting level per operand that holds others and per
  suffix; `N0003` to `N0005`; touching form operands, empty list items and a `requires` after a `limit` as `N0003`;
  R-238's `///` rule as `N0006`, the stem rule left to `std/check` at P5; R-257's list as written with the file's ends
  as space; R-270's leading word read narrowly while the question below waits; a misplaced scope line and N0001's fix
  moving it; the `last_token` column written into COMPILER_SPEC's layout; `check`'s `syntax` and `format` dumps;
  capacities) and the formatter's (statements with errors kept as written, the file's blank lines at both ends kept,
  lists, pipelines, clause lines, R-262's number spellings, the reparse check): PROJECT_SPEC, Decisions.
- 2026-12-22, the tree-sitter grammar's edges: an optional scope line, R-122's words as the `reserved` set with any
  word after `.`, symbol runs with `$` between two, R-270's nesting list, an after-block word's blanks trimmed by the
  differential's summary, touching type parameters; PROJECT_SPEC, Decisions.
- 2026-12-22, the program generator's P1a subset and its choice-sequence semantics: PROJECT_SPEC, Decisions.

- 2026-12-22, the `std/meta` names P5's reflection gate reads: `meta.marks`, `meta.parameters`, `meta.result`, a
  field's `padding`, `meta.body`'s `statements` and `expressions` with `type`, `span`, `callee` and `converted_to`, a
  clause entry's `names`, `operator`, `left` and `right`, `meta.type_info`'s fields, a `meta.scope_make` entry keeping
  its declaration's tags, a `meta.Expression` argument passing its tree on, R-251, `meta.Operator`'s variants, and the
  stale tagged-set error at its `build.add_scope`, R-260; PROJECT_SPEC, Decisions.

- 2026-12-22, the Neovim plugin's edges: its own rpc client reading the frames and keeping the tail of `nya lsp`'s
  standard error, the quickfix item and summary line, `:Nya watch`'s list per `watch` event, the parser's version check;
  PROJECT_SPEC, Decisions. The plugin and its headless test in `cargo xtask ci fast` start at P0 by the designer's
  decisions of the same day, R-402 staying a P4 requirement.
- 2026-12-22, the loader's and the database's edges: explicit imports only, `N0007`, a failed read as an empty file,
  per-file `FileId(0)`, the declaration key, the LRU of one tree per thread enforced per batch of jobs, the root's path
  from the project root, the name a `NameId` of one interner per database, the fuzz target `incremental_edit`;
  PROJECT_SPEC, Decisions.
- 2026-12-22, week 4's checker, lowering and first executable: the prelude loaded beside the root when it exists, codes
  `N0008` to `N0020`, later phases' forms reported as not supported, `FunctionInput` and the installed hasher of
  `function_code`, `nya check` lowering every function of a program that checks, an aggregate result through codegen's
  hidden result address, the `out/` paths of `nya build` and `nya run`, the link to a path of its own renamed onto the
  executable through the new `FileSystem::rename`, the lock over the link alone, `N0021` for a root without `main`, an
  untyped integer constant taking its place's type as a literal does, a chain folded as its `precedence` group
  associates and `N0022` for a second operator of a `.none` group; PROJECT_SPEC, Decisions.
- 2026-12-23, `nya format` as a command: which files its paths reach, the replacing write, a difference under `+check`
  as a `difference` event with no code, the exit codes and the counts; R-336, PROJECT_SPEC, Decisions.
- 2026-12-23, how a template's eager operand is held: what of it runs, when, and what each `$name` means; R-268,
  PROJECT_SPEC, Decisions.
- 2026-12-23, a function's largest stack, 2^31 - 1 bytes and `N0026`; R-330, PROJECT_SPEC, Decisions.
- 2026-12-23, a type's largest size, 2^61 - 1 bytes and `N0025`, where `noreturn` stands, `f32` and `f64` known to the
  checker, and the phase a later type names; R-330, PROJECT_SPEC, Decisions.
- 2026-12-23, the shared ground of P1a's checker track: `type_layout` memoized per declared type and without a target,
  a trap site an offset until the driver places it, `call_value` in the opcode table, a `switch` as compares, the
  `unreachable` trap after a call returning `noreturn`; PROJECT_SPEC, Decisions, COMPILER_SPEC, Pipeline and data
  structures.
- 2026-12-23, the `[stage.codegen]` row names only the counters its bench input emits; the FastISel fallback counters
  join it at P1a and the two ORC counters at P4, each in the change that emits it; PROJECT_SPEC, Decisions.
- 2026-12-23, `nya fix`: which edits wait for the next round, the file an edit made worse, which files are the
  program's to edit, all files or none; PROJECT_SPEC, Decisions.
- 2026-12-23, `nya query`'s first four kinds: their answers' shapes, the program of a query that names no file, what a
  symbol and a pattern match, exit codes; PROJECT_SPEC, Decisions.
- 2026-12-23, what of a durable workflow runs again: it records its steps, not every crossing, `context.random` repeats
  outside them and in each step's body, and every other effect belongs inside a step; PROJECT_SPEC, Decisions.
- 2026-12-23, the backend's review fixes: counts hashed before each list and the blocks, a callee's one signature by
  name, a load held to its layout, `b1` an `i8` outside branches, nya prototypes at `i32` for narrow classes,
  `aarch64`'s narrow arithmetic at `i32`, C functions declared by their first call and widened as clang does per target,
  a failed link removing the executable whatever failed; PROJECT_SPEC, Decisions.
- 2026-12-23, every command's output and exit code: the `help` event, `N0028` for a failed environment, exit 3, `N0029`
  for a program the linker refused and `N0027` for one a signal ended, exit 1, compiler faults of a build through the
  crash funnel, exit 3 for an output that did not write, R-012's pairs as `-target`'s only values; PROJECT_SPEC,
  Decisions.
- 2026-12-23, a program's streams under `nya run` passed on as they come, its standard input `nya`'s own; PROJECT_SPEC,
  Decisions. Where an `output` event ends is one read of a pipe, so the open gate tests that compare one event per
  write, `r063_caller_default_is_the_call_the_operator_or_the_wrap_site`,
  `r186_return_type_overloads_carry_their_return_type_in_the_stable_symbol`,
  `r031_std_convert_names_its_check_or_its_rounding` and `r043_std_convert_from_a_float_checks_rounds_and_saturates`,
  must join `run_output`'s texts before their phase lands, a dated entry naming each.
- 2026-12-23, malformed numbers and reserved names in the parser: `number_fault` the one reading of R-262's forms,
  `N0010` with its fixes and their applicabilities, a float's whole part without a leading `0`, a reserved word as a
  name one `N0003`, a missing `;` at the byte after its statement with a `certain` fix; PROJECT_SPEC, Decisions.
- 2026-12-23, P1a's diagnostic model: the colours of the terminal form, control characters shown as pictures, notes of
  several lines, a help past the edits, secondary spans of cached results named by declaration or file, and the `render`
  fuzz target; underlines measured in terminal cells by the new dependency `unicode-width`, and a span over several
  lines marked on its first and its last; COMPILER_SPEC, Observability and accessibility, PROJECT_SPEC, Decisions.
- 2026-12-23, syntax errors, durability and operators in the checker: a syntax error skips the body or declaration it
  stands in and silences only the names its statement could have declared, overloads among them, a later phase's form
  refused only once no file has an error, paths and the file set at `HIGH` durability, operators looked up per file,
  an import's path decoded and its error at the literal; PROJECT_SPEC, Decisions.
- 2026-12-23, entries of `requires` as constants the declaration holds, and attached constants without a value as
  requirements whatever their type; PROJECT_SPEC, Decisions. Open on this ground until the later forms land: a generic
  body is checked in its instances alone, not once at its definition against what its `requires` grants, R-084, gate
  tests `r084_generic_body_checked_at_its_definition_without_instances`,
  `r084_shaped_body_checked_once_at_its_definition_against_what_its_shapes_grant` and
  `r084_resolution_in_a_shaped_body_is_final`, though a clause itself is checked where it is written; a body that a type
  meets through an attachment of its own scope, not `pub`, is checked in the body's file, which does not see that
  attachment, so the error stands in the instance, R-222, for `T.bits` and `T.Item` as for a function; a field or
  variant of a type constructor typed `T.Item`, or by another constructor over `T` whose clause is evaluated, `struct(T:
  type) { image: Image(T); }`, is "not supported yet: P5" until each instance of the constructor is asked, after the
  signatures, whether its argument has the `Item` and meets the clause, with an error naming the field and the place
  that wrote the instance; a clause there that is `T != b1`, `meta.kind(T) is .pointer` or `is .union` is still not
  asked of the instance, so a wrong argument passes; tags of an outlined file of `std/` are checked only where the file
  is read whole; a function of types in error that both a clause and a body call has its error twice, in it and at the
  call whose clause asks, since `program_instances` does not walk clauses, R-380; an entry over run time values, R-240,
  a shape on a type's own parameters or on a type attached to `Self`, a type attached to a constructor by its parameter,
  `const Mapped.Item := B;`, the clause of a function without a body, a requirement's as `Traversable.traverse` has one,
  R-256, and an argument typed `T.Item` before the one that binds `T` are "not supported yet: P5"; an attached type
  written out, `u32[4]` or `?u8`, is read as a value and so is an error; a wrong argument for a `T.Item` is refused as
  "expected `$T.Item`", which does not name the type it is there; a clause that compares a type with an unknown name, `T
  == Missing`, `T == *Missing` or `(T: Nothing or T == Nope)`, gives a second, false error that `T` is a type used as a
  value, R-142, R-380, and `T == u32[]` is "not supported yet: P5".
- 2026-12-23, tags. Open until reflection reads them: `meta.tag_find` on fields and parameters, `meta.tagged`,
  `tag_span`, and a tag type's `check` and `label`; a tag on a `let` in a body, on an enum value and on a generic's or
  lambda's parameter is "not supported yet: P5", and `#test(...)` over parameters with defaults waits for those.
- 2026-12-24, a project's own `std`. R-021 refuses a scope at the project's root under the name of a folder of `lib/`;
  `import_resolve` leaves `std` out, as before `lib/`, so a project's own `std/` or `std.nl` gets no error and is never
  reached. The check belongs into `import_resolve` once the bench row `load` has room for its system calls.

## Files of `std/` with mistakes

Written ahead of the compiler and not covered by a clean whole check yet, held by
`every_file_of_std_checks_clean_whole_or_is_named_in_the_to_do_list`, which fails on a file with a mistake that is not
named here and on one named here that checks clean:
`accounts/account.nl`, `accounts/base.nl`, `accounts/factor.nl`, `accounts/identity.nl`, `accounts/internal/cbor.nl`,
`accounts/internal/logins.nl`, `accounts/internal/sessions.nl`, `accounts/keys.nl`, `accounts/model.nl`,
`accounts/passkey.nl`, `accounts/password.nl`, `accounts/risk.nl`, `accounts/second_factor.nl`, `accounts/throttle.nl`,
`accounts/token.nl`, `allocation.nl`, `arena.nl`, `bench.nl`, `bits.nl`, `build.nl`, `check.nl`, `cli.nl`, `color.nl`,
`console/builtin.nl`, `console/call.nl`, `console/command.nl`, `console/complete.nl`, `console/follow.nl`,
`console/line.nl`, `console/prompt.nl`, `console/shell.nl`, `console/variable.nl`, `container.nl`, `context.nl`,
`control/index.nl`, `convert.nl`, `cpu.nl`, `crash.nl`, `crypto/aead.nl`, `crypto/big_numbers.nl`, `crypto/counter.nl`,
`crypto/encoding.nl`, `crypto/exchange.nl`, `crypto/hash.nl`, `crypto/library.nl`, `crypto/minisign.nl`,
`crypto/secret.nl`, `db/backup.nl`, `db/blob.nl`, `db/connection.nl`, `db/database.nl`, `db/failure.nl`,
`db/migrate.nl`, `db/notice.nl`, `db/record.nl`, `db/storage.nl`, `db/writer.nl`, `environment.nl`, `error.nl`,
`file.nl`, `flags.nl`, `geometry/height.nl`, `geometry/spatial/search.nl`, `geometry/tile.nl`, `gpu.nl`, `handle.nl`,
`hash.nl`, `heap.nl`, `hot.nl`, `html.nl`, `http/auth/answers.nl`, `http/auth/files.nl`, `http/auth/mail.nl`,
`http/auth/mail_routes.nl`, `http/auth/provider_routes.nl`, `http/auth/routes.nl`, `http/auth/session_sockets.nl`,
`http/auth/signed_in.nl`, `http/client.nl`, `http/cookie.nl`, `http/cross_origin.nl`, `http/exchange.nl`,
`http/guard.nl`, `http/headers.nl`, `http/idempotency.nl`, `http/message.nl`, `http/multipart.nl`, `http/network.nl`,
`http/openapi.nl`, `http/permissions.nl`, `http/plain.nl`, `http/request.nl`, `http/response.nl`, `http/route.nl`,
`http/router.nl`, `http/schema.nl`, `http/server.nl`, `http/share.nl`, `http/sockets.nl`, `http/static.nl`,
`http/table.nl`, `http/transport.nl`, `http/webhook.nl`, `http/wire.nl`, `iter.nl`, `job/current.nl`, `job/index.nl`,
`keyed.nl`, `list.nl`, `live.nl`, `log.nl`, `map.nl`, `math/elementary.nl`, `math/index.nl`, `math/noise.nl`,
`math/numerics.nl`, `math/shader.nl`, `math/transform.nl`, `net/conditions.nl`, `net/identity.nl`, `net/index.nl`,
`net/loopback.nl`, `net/session.nl`, `net/transport.nl`, `orm/checker.nl`, `orm/index.nl`, `orm/migration.nl`,
`orm/model.nl`, `orm/parser.nl`, `os/linux/crash.nl`, `os/linux/file.nl`, `os/linux/gpu.nl`, `os/linux/host.nl`,
`os/linux/keyring.nl`, `os/linux/local_socket.nl`, `os/linux/page.nl`, `os/linux/process.nl`, `os/linux/start.nl`,
`os/linux/thread.nl`, `os/page.nl`, `os/raw.nl`, `os/socket.nl`, `os/socket_linux.nl`, `os/socket_ring.nl`,
`os/socket_windows.nl`, `os/windows/code.nl`, `os/windows/crash.nl`, `os/windows/file.nl`, `os/windows/host.nl`,
`os/windows/keyring.nl`, `os/windows/page.nl`, `os/windows/pipe.nl`, `os/windows/process.nl`, `os/windows/random.nl`,
`os/windows/security.nl`, `os/windows/signal.nl`, `os/windows/start.nl`, `os/windows/terminal.nl`,
`os/windows/thread.nl`, `os/windows/time.nl`, `path.nl`, `permission/index.nl`, `permission/store.nl`,
`platform/index.nl`, `platform/interprocess.nl`, `platform/signal.nl`, `process.nl`, `profile.nl`, `qr.nl`,
`random/index.nl`, `rect.nl`, `serde/exact.nl`, `serde/input.nl`, `serde/inspect.nl`, `serde/json_schema.nl`,
`serde/mend.nl`, `serde/nc_evaluator.nl`, `serde/nc_value.nl`, `serde/ns_binary.nl`, `serde/ns_schema.nl`,
`serde/ns_text.nl`, `serde/plain.nl`, `serde/type.nl`, `serde/walk.nl`, `set.nl`, `sim/conformance.nl`, `sim/digest.nl`,
`sim/disk.nl`, `sim/host.nl`, `sim/model.nl`, `sim/platform.nl`, `sim/record.nl`, `sim/schedule.nl`, `sim/timeline.nl`,
`sim/wire.nl`, `sim/world.nl`, `slice.nl`, `sql/index.nl`, `sql/syntax.nl`, `start.nl`, `terminal.nl`, `test/index.nl`,
`test/invariant.nl`, `test/property.nl`, `test/report.nl`, `test/run.nl`, `test/source.nl`, `test/tags.nl`,
`text/bidi.nl`, `text/casing.nl`, `text/hole.nl`, `text/index.nl`, `text/lexer.nl`, `text/number.nl`, `text/value.nl`,
`thread.nl`, `time/index.nl`, `time/rate.nl`, `time/zone.nl`, `trace.nl`, `types.nl`, `url.nl`, `uuid.nl`,
`validate.nl`, `version.nl`, `workflow/inspect.nl`, `workflow/kind.nl`, `workflow/model.nl`, `workflow/queue.nl`,
`workflow/run.nl`, `workflow/schedule.nl`, `workflow/worker.nl`.

The test reads `std/` as one program without the C bindings, and two kinds of mistake do not count in it. A binding
that is missing is no mistake of the file that imports it: `nya check` over `crypto/ecdsa`, `crypto/rsa`,
`crypto/password`, `crypto/signature` or `db/database` alone ends in N0007 for `tomcrypt`, `monocypher` or `sqlite`.
A body the test meets a later phase's form in gives none of its mistakes, where another program that imports `std/` may:
`orm/schema.nl:186`, `:193` and `:198`, `or` on an `Option` of a pointer and the index of a `String`.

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

- 2026-12-24, how the C headers of `aarch64` and `riscv64` Linux come into the devenv, R-404. The designer allowed the
  headers of glibc and of the kernel, 4.6 MB for both architectures. nixpkgs' `glibc.dev` names glibc's libraries, its
  programs and libgcc, so a `devenv shell` that names it fetches those too, 10.5 MiB for `aarch64` and 10.9 MiB for
  `riscv64`, 103 MiB unpacked. Options: (a) take them whole, which also gives `qemu-user` what it needs to run the
  programs; (b) fetch the header packages' files alone, by hash, in a derivation of our own; (c) wait for P8's
  `vendor/glibc/`, R-011. Recommended: (a). The recipes stand on `wip/raylib-targets-waiting`.
- 2026-12-24, symbols that COFF objects share, R-404. `cargo xtask archives` refuses SDL's archives for Windows, since
  two objects define `RuntimeClass_Windows_Devices_Geolocation_CivicAddress`, and before it `.refptr.SDL_event_lock`:
  mingw-w64's headers mark such data so that the linker keeps any one copy, as a weak symbol of ELF, and `llvm-nm
  --no-weak` does not leave them out. Options: (a) the check reads the mark, `Selection: Any`, from `llvm-readobj` and
  passes over those symbols alone; (b) SDL is built without the Windows Runtime's gamepads, whose headers bring them.
  Recommended: (a), which loosens a check and so waits for the designer's word.
- 2026-12-24, the budgets of `check` and `editor` once `lib/std/core.nl` grows by the characters of `wip/p5-char-t33`,
  about 4,600 bytes. Every program outlines the whole file, so each byte added to it costs every program. The two rows
  counted 7,108,884 and 16,085,979 instructions over limits of 6,991,644 and 15,351,790, on 2cb4ae242 and before later
  savings. Options: (a) count them again on the trunk, and give them a budget per byte, as `check_grown_std` has by the
  designer's decision of 2026-12-24, if they are still over; (b) outline only the declarations a program reaches, which
  takes the cost away and is work of its own; (c) leave the characters out. Recommended: (a) with the characters, (b)
  when the checker is next worked on.
- 2026-12-23, the names of `std/gpu` the designer has not seen, R-091, R-092: `gpu.Texture3D`,
  `gpu.ubyte4_norm_unpack`, `gpu.ubyte4_norm_pack`, `gpu.trap_sites` with `gpu.TrapSite`, and
  `gpu.DISCARDED`. Each stands once in `lib/std/gpu.nl`. Recommended: these.
- 2026-12-23, counting the pixels and vertices a debug build drops for a failed check, R-091. SDL's GPU API lets no
  graphics shader write a buffer. Options: (a) a second module of the entry, compiled in `debug` alone, whose trapped
  pixels write their site's number to an `R32_UINT` target, others discarded, drawn a second time, then counted by a
  compute pass; a vertex entry the same as one point per vertex; it costs a second draw, so a program asks for it, and
  the frame's statistics show each site and its count; (b) SDL's Vulkan options and Vulkan calls beside SDL, which break
  R-406; (c) the CPU run alone, as R-091 has it. Recommended: (a), `gpu.spirv_traps(entry)`, once the engine's device
  module draws with it.
- 2026-12-23, a pointer to a local in shader code, R-091. The renderer's shaders pass `&point` to helpers, and R-091
  allows a pointer only to a bound resource. Options: (a) allow `*T` to a local that is passed on and read, compiled as
  a value, since nothing can change what it points at meanwhile; (b) the shaders pass values. Recommended: (a) for `*T`,
  `*mut T` staying an error.
- 2026-12-23, which loaded textures need SDL's `COMPUTE_STORAGE_SIMULTANEOUS_READ_WRITE`, R-096. A read-write
  `.r32_float` one that is only stored takes `COMPUTE_STORAGE_WRITE`, one that is also loaded the other usage, and
  `gpu.shader_info` does not say which it is. Options: (a) `is_loaded: b8` in a binding; (b) the program knows, as it
  wrote the shader. Recommended: (a), one field.
- 2026-12-23, the tag of `?fn(...)`, R-254. A function value is two words, R-053, and the address of its code is never
  null, so that word could carry `.none` as the null address does in `?c_fn(...)`. Options: (a) `?fn(...)` keeps its
  tag, 24 bytes, as R-254 says of every optional but `?*T` and `?c_fn(...)`; (b) R-254 names `?fn(...)` too, 16 bytes.
  Until this is answered it is (a), and nothing is built for (b).
- 2026-12-23, the edit that splits an unspaced run, R-257. Its text makes the help machine-applicable for every run that
  names no operator, `x=-1`; the fold gives a certain edit only where the split is what the writer most likely meant,
  and a suggested one for `a&&b`, `a**b`, the statement `x<-1;` and an assignment where none may stand, `f(x=-1)`.
  Options: (a) R-257 says so, its machine-applicable help being for a run whose split has one likely reading; (b) every
  split that folds is certain, and `nya fix` writes `a & &b`. Recommended: (a), what the fold does until this is
  answered, since a certain edit is applied unseen.
- 2026-12-23, how a built program writes a recording, R-178 and R-165. `cli.Diagnostics` holds `replay` and no `record`,
  and only `nya run -record` writes a recording, while a replay refuses one of another build. Options: (a) a fifth
  field, `record: ?String`, `-record <file>`, so an executable replays what it recorded itself, on a user's machine too;
  (b) `replay` alone, for a recording `nya run` made of the same build, which also needs R-165 to say that `nya run` and
  `nya build` share a build id for the same sources and mode. Recommended: (a), since a crash worth replaying happens in
  the built program.
- 2026-12-23, how `build.nl` names a library file of the developer's, R-233 and R-405. `build.link_optional(builder, .{
  name })` has no field for the file Steam's SDK brings, so nothing says what lies beside the executable or in the
  `.apk`. Options: (a) `build.link_optional(builder, .{ name, path })`, `path` the library file for the build's target,
  copied beside the executable or into the `.apk`, R-288, and without `path` the library is the system's and nothing is
  copied; (b) a separate `build.copy_file` beside it, two lines that can disagree; (c) a list of one path per target in
  one call. Recommended: (a), `build.nl` choosing the path by `build.target` as it chooses everything else.
- 2026-12-23, how `nya bind` reads Steam's flat header, R-227 and R-405. `steam_api_flat.h` is C++: it takes references,
  names classes without a tag and includes `steam_api.h`. Read at the SDK nyangine holds: `steam_api.json` beside it
  lists all 1021 functions of the flat header, the enums, structs and callbacks, but no struct's packing, which is 4 on
  Linux and 8 on Windows, and none of the C functions `steam_api.h` alone declares, `SteamAPI_InitFlat`,
  `SteamAPI_Shutdown` and `SteamAPI_ManualDispatch_*` among them, without which no program starts Steam. clang reads the
  header as C++ with no C++ library present, since it includes `<stdint.h>`, `<stdio.h>` and `<string.h>` alone.
  Options: (a) `nya bind +cpp <header>`: its `extern "C"` functions, enums and plain structs bind, a class as an opaque
  type, a reference as a pointer, anything else reported as skipped; (b) `nya bind` reads `steam_api.json`, a format of
  Valve's in the toolchain, with the packing as a rule of its own and the missing functions declared by hand, R-057.
  Recommended: (a), since the clang `nya` links gives the packing and the missing functions, and it serves any C++
  header with a C surface.
- 2026-12-23, the project root of `nya query`. A single file's project root is its directory already, PROJECT_SPEC, Week
  4 and the loader's Decisions entry, so `nya check <file>` and `-at <file>` take the file's own directory, while
  `references` and `symbols` name no file and take the current directory. For a file in a subdirectory the two give one
  function two symbols, `helper.one()` and `src.helper.one()`, so the symbol `definition` answers is not one
  `references` finds, against R-025, and an import written from the file's directory names no file from the current one,
  or another file. Until this is decided the program-wide queries report such an import and exit 1, without an answer
  where it names another file, but for the files that imports reach from a source file directly in the current
  directory; the two symbols stay. Options: (a) every command that names a file takes the nearest directory at or above
  it that holds a `build.nl`, else the file's own directory, as now; `references` and `symbols` take the nearest such
  directory at or above the current one, else the current one, and gain an optional root file, whose root they then
  take, so that a single-file program in a subdirectory is asked about under the root `definition` uses; the root file
  is new public syntax, so its form is the designer's; (b) (a) without the root file, such a program then being asked
  about from its own directory; (c) the current directory for every command when the file lies under it, which reverses
  the single file's root and makes a program's symbols and `out/` depend on where the command runs, against R-025.
  Recommended: (a), its `build.nl` half with P5's project commands.
- 2026-12-23, `nya format` of a file with syntax errors. COMPILER_SPEC, Failure modes 4, leaves the file unchanged and
  names it, exit 1; PROJECT_SPEC's P1a text and the formatter's Decisions entry of 2026-12-22 say `nya format` never
  refuses a file, a statement with an error kept as written and the rest formatted. Options: (a) the command leaves the
  file, and the library formats around the error for the language server and the dump; (b) the command formats around
  the error, writes the file, reports its diagnostics and exits 1. Recommended: (a), what the command does until this is
  answered, the stricter text, since an edit beside an error can move what the error's recovery read.
- The goldens of codes `nya check` never gives, R-145. P2's gate runners, `r145_every_code_has_golden` and
  `r145_every_golden_renders_its_expected_with_std`, want one golden per code and render each through `nya check`, but
  `N0021`, a root without `main`, `N0028`, a failed environment, `N0029`, a refused link, and `N0027`, a program a
  signal ended, come only from `nya build` and `nya run`, the last three only from a process that fails; `N0046` and
  `N0047` come only from `nya bind`, whose goldens are `N0046.h` and `N0047.h`, read by `tests/cli/bind_command.rs` until
  the runners take them. Options: (a) a
  golden may carry a `<code>.command` beside it naming its command and its processes' outcomes, as `<code>.read_fails`
  names its failing reads, and the runners, both frozen, are rehashed to honour it; (b) `N0021` moves into `nya check`
  of a root and the three others render through a table of their own in the test. Recommended: (a).
- Two files of one scope path, R-025. The scope path turns `/` into `.`, so `a/b.nl` and `a.b.nl`, which `scope "q/a.b"`
  may import, both give symbols `a.b.<name>`; two equal signatures then stop the link with `multiple definition`, which
  reads as `N0029`, exit 1, for a valid program. Options: (a) a file name or directory holding a `.` is a compile error
  at the import, outside a package's host segment; (b) a stable symbol escapes a `.` inside a segment. Recommended: (a),
  since symbols stay as R-025 writes them.
- Where the `command_line` fuzz target calls the CLI, COMPILER_SPEC, Fuzzing. Its body belongs in
  `crates/fuzz/src/targets.rs`, but `nya develop corpus` makes `crates/cli` depend on `crates/fuzz`, so `crates/fuzz`
  cannot call `cli::run`; a seeded property in `tests/cli/commands.rs` covers the row meanwhile. Options: (a) the target
  takes the runner as an argument, `command_line(input, run)`, which the `fuzz/` package's wrapper and the test pass
  `cli::run`; (b) the parser of `commands.rs` moves to a crate both read. Recommended: (a).
- The f-string hole's injection, R-402 and R-195. The grammar keeps a hole's content as raw text, and the only
  language to inject is `nya`, whose root takes a scope line and `const` declarations, so `f"hi {name + 1}"` would
  parse as `(source_file (ERROR ...))`; `editors/nvim/queries/nya/injections.scm` has no hole injection for now.
  Options: (a) the grammar parses a hole's content as `_value`, so the hole is nya nodes in the one tree and needs no
  injection, R-402's "injections reaching f-string holes" read as the hole's nodes being highlighted; (b) the grammar
  gains a second entry, an expression root, injected as its own language name; (c) holes stay raw text. Recommended:
  (a), one tree, no second parse per hole, the change falling to the tree-sitter item's grammar.
- The leading word that opens a form, R-270. R-270 gives it only by example, `retry` in `retry 3 { send() }`, and
  COMPILER_SPEC, Pipeline, the same way; R-121's `assert condition;` is a form with no block. Options: (a) a name where
  a statement or an operand starts that a spaced operand or a `{` follows, so `retry 3 {`, `go {` and `assert x > 0;`
  open forms, while `retry(3)`, `x - 1` and `f(a)` do not, and `f (a);`, `x -1` and `print x` do; (b) only a name whose
  form reaches a `{` block at depth zero before its statement's `;`, so `f (a);` stays a call, but `assert condition;`
  no longer parses as a form and needs its own rule; (c) a name declared as a leading word, which needs imports and
  breaks R-270's "parsing needs no types or imports". Recommendation: (a), the narrowest reading under which the specs'
  own forms parse, R-270 then reading "a form opens at a leading word, a name where a statement or an operand starts
  that a spaced operand or a `{` follows". It is public syntax, so it waits for the designer; the parser does (a)
  meanwhile and LANGUAGE_SPEC keeps R-270's text as it was.

- Fixity at `{`, `;` and `}`, R-257. R-257 lists `[ ( ,` as space on an operator's left and `] ) , ;` on its right, so
  `{-x}` reads `-` as infix, an error with no left operand, `x;-y` has `-` infix between `;` and `y`, and `{ x!}` has
  `!` infix. Options: (a) keep R-257's list; (b) add what no operand ends with on the left, `{` and `;`, and what no
  operand starts with on the right, `}`, while `}` on the left and `{` on the right stay unspaced, a block being an
  operand there, so `a+{b}` stays infix. Recommendation: (b), the list's own principle, R-257's sentence then reading
  "What no operand ends with, `[`, `(`, `{`, `,` and `;`, counts as space on an operator's left, and what no operand
  starts with, `]`, `)`, `}`, `,` and `;`, on its right". It changes how source parses, so it waits, and the parser
  follows (a), R-257 as written, meanwhile; the file's two ends count as space, no character standing there to touch.

- Ranges in formatted code. R-004 spaces every infix operator on both sides and R-257 says so of `nya format`, so the
  formatter writes `0 .. 4` and `s[1 .. 3]`; LANGUAGE_SPEC's own examples write `0..4` and R-257 itself `[1..3]`.
  Options: (a) keep R-004's text, every infix spaced, ranges included, and the examples change on formatting; (b) exempt
  `..` and `..=` from the infix spacing, written touching when both operands are, so the examples stay as they are.
  Recommendation: (b), a range reading as one value, as Rust's and Swift's styles write it; it changes R-004's text, so
  it waits for the designer, and the formatter does (a) meanwhile.
- A list whose last item holds a block. R-004 breaks a list one item per line once it does not fit, and names rustfmt as
  its model, which keeps a trailing closure on the call's line instead. Options: (a) R-004 as written, `run(a, fn() {`
  ... `});` breaking into `run(`, `a,`, `fn() {` ... `},` and `);`, every callback one level further in; (b) a list
  whose only line break lies in its last item, a trailing block or function or a lone `.{ }` literal, keeps its first
  line and overflows into that item, `run(a, fn() {` ... `});`, R-004 amended to say so. Recommendation: (b), as rustfmt
  and most formatters lay out a trailing closure, since (a) indents every callback body twice; it changes R-004's text,
  so it waits for the designer, and the formatter does (a) meanwhile: `lib/std/core.nl` is laid out so, its
  `meta.precedence_groups(` with `.{` on the next line, one level deeper, while the examples of LANGUAGE_SPEC, among
  them that literal and `thread.group(fn[low, high](workers) -> ... {`, keep the opener on the call's line and change
  under (a).
- P3's exit criteria name three spikes, `first_light` on `wasm64-web` under headless Chromium and Firefox, a compute
  shader through `spirv-val`, naga, SPIRV-Cross and lavapipe, R-090, and SDL3's `.ni` offsets against clang's, but the
  devenv pins none of the browsers, though `spirv-val`, SPIRV-Cross, lavapipe and SDL3 since the shader backend, and the
  shader, `wasm64-web` and `nya bind` requirements are P8's and P10's, so no P3 gate test holds them yet. Options: (a) a
  gate test per spike, with those tools and SDL3's headers pinned in `devenv.nix` and COMPILER_SPEC, Dependencies; (b)
  the spikes as dated measurements in Decisions beside the phase, not gate tests, since they exist to change the plan
  while it is cheap. Recommended: (a), the exit criteria stating each as pass or fail.
- P3's exit criterion has a module test find `Option._?`, `Result._!` and `Range.next` inlined at `-O2` and emitted
  `linkonce_odr`, R-069, but `?` and `!` are R-036 over R-035's `Result` and `Option` unions, both P6, so a P3 program
  cannot write them. Options: (a) move the `Option._?` and `Result._!` half of the criterion to P6's exit criteria,
  where the operators land, P3's gate keeping `Range.next`; (b) pull R-035 and R-036 into P3, ahead of unions; (c)
  keep the criterion, P3's gate unable to pass until P6. Recommendation: (a), a dated decision moving the two names;
  P3's gate test `r069_release_inlines_range_next_and_emits_it_linkonce_odr` covers `Range.next` meanwhile.

- A field's trailing padding: the designer's adoption of the golden gaps' `std` names spells it `field.padding_after`,
  R-072, while the frozen P5 gate test `tests/frontend/meta.rs` reads `meta.fields(T)[i].padding`, written the same day.
  Options: (a) rehash that gate test with `padding_after`; (b) spell it `padding` in R-072 and the golden cases.
  Recommendation: (a), the name the designer adopted, gate tests being frozen to the agent.
- Golden document gaps, public syntax the specs leave open, 28 gaps: the only golden gaps left; the designer decided the
  other themes on 2026-12-22. Each gap: the construct, the recommended form, then alternatives.
    - Modules, scopes and packages, R-238: a `///` doc comment above the scope line. Recommended: a compile error with a
      `certain` fix, R-141, rewriting it to `//!`, the text kept:
    ```nya
    /// A greeter.        // error: only `//!` and `//` stand above the scope line; fix: `//! A greeter.`
    scope main;
    ```
    Alternatives: `///` there accepted as file documentation, `/// A greeter.` read as `//! A greeter.`; or a plain
    comment, `/// A greeter.` read as `// A greeter.` with no documentation.
    - Declarations and blocks, R-241: an `asm` block with no operands and no clobbers. Recommended: the list left out,
    as a function's empty capture list is: `asm(.x86_64) { "pause" }`. Alternatives: the list always written,
    `asm(.x86_64)[] { "pause" }`; or both spellings accepted, `nya fmt` normalizing to the short one.
    - Inline assembly, R-241: an `inout` operand. Recommended: name, type, register, then the input as any value
    expression, the result joining the block's value:
    ```nya
    let total := asm(.x86_64)[inout total: u64 = rax = start + 1] { "add rax, 1" };
    ```
    Alternatives: the input named by a local of the same name, `[inout total: u64 = rax]` reading and rebinding
    `total`; or the input after `<-`, `[inout total: u64 = rax <- start + 1]`.
    - Inline assembly, R-241, R-221: the empty operand list `[]`. Recommended: left out when empty, and `[]` an error
      whose `certain` fix deletes it: `asm(.x86_64) { "pause" }`. Alternatives: `[]` accepted as a second spelling,
      `asm(.x86_64)[] { "pause" }`, which `nya fmt` normalizes; or `[]` required.
    - Inline assembly, R-241: the operand syntax of x86_64 text. Recommended: Intel syntax, no `%` sigils, destination
    first, LLVM's `inteldialect`: `asm(.x86_64)[inout value: u64 = rax = value] { "shl rax, 1" }`. Alternatives: AT&T
    syntax, `{ "shlq $1, %rax" }`; or a dialect argument, `asm(.x86_64, .att) { "shlq $1, %rax" }`.
    - Inline assembly, R-180: a `@naked` function whose block names another architecture. Recommended: checked and left
      out with its function; a call the exact call graph reaches on that target is an error at the call naming the
      block's architecture:
    ```nya
    @naked
    const vector_entry := fn() { asm(.x86_64) { "iretq" } };
    // building for aarch64: an error at `vector_entry()` only where a call reaches it
    ```
    Alternatives: an error at the `asm(.x86_64)` on every other target, reached or not; or a target-guarded
    declaration, `@target(.x86_64) const vector_entry := ...`, which adds conditional compilation.
    - Inline assembly, R-241: one register both `in` and `out`. Recommended: an error whose `certain` fix rewrites the
      pair as one `inout`:
    ```nya
    asm(.x86_64)[in rax = value, out doubled: u64 = rax] { "add rax, rax" }
    // fix: asm(.x86_64)[inout doubled: u64 = rax = value] { "add rax, rax" }
    ```
    Alternatives: the pair accepted as a tied operand, as LLVM's `0` constraint; or accepted only when no `inout` form
    exists.
    - Names and declarations, R-256: `pub` on the header line of a `pub` definition. Recommended: the header line
      carries `pub` exactly when the definition does, a difference the unmatched-definition error with a `certain` fix:
    ```nya
    pub const Entity.is_alive: fn(entity: *Entity) -> b8;
    pub const Entity.is_alive := fn(entity: *Entity) -> b8 { return entity.health > 0; };
    ```
    Alternatives: `pub` on the header line only, `const Entity.is_alive := ...` taking it from there; or `pub` on the
    definition only, header lines never carrying it.
    - Names and declarations, R-122: a `//!` line anywhere but above the scope line. Recommended: a compile error with a
      `certain` fix moving it above the scope line:
    ```nya
    scope main;
    //! A greeter.        // error; fix: moved above `scope main;`
    ```
    Alternatives: `//!` below the scope line documents the next declaration, as `///`; or it is a plain comment.
    - Functions, R-216, R-050: `todo` as a whole function body. Recommended: read as `{ return todo; }`,
      R-216's text
    changed to say so, no new syntax: `const parse := fn(text: String) -> u32 { return todo; };`. Alternatives: a
    bare expression body, `const parse := fn(text: String) -> u32 todo;`; or `{ todo }` as a block ending in it.
    - Functions, R-219: a braceless function literal as a struct literal's field initializer. Recommended: allowed, the
      body ending at the `}` closing the literal, the misplaced-literal error at the literal's `fn`:
    ```nya
    let options := Options.{ on_line = fn(line: String) io.println(line) };
    ```
    Alternatives: a field initializer takes only a braced body, `on_line = fn(line: String) { io.println(line); }`;
    or the braceless form only as a call's last argument.
    - Arrays, slices and loops, R-278: `..` alone and the open ranges outside an index. Recommended: separate types,
    `RangeFrom(T)`, `RangeTo(T)` and `RangeFull`, whose `(_[_])` overloads read the container's count; outside
      an index they neither walk nor convert, and R-278's "the last a `Range(u64)`" changes:
    ```nya
    let tail := values[1..];      // RangeFrom(u64), its end the slice's count
    for i in .. { }               // error: `RangeFull` does not walk
    ```
    Alternatives: one `Range(u64)` with an end of `u64.max` read as the count, `values[1..]` as
    `values[1..u64.max]`; or open ranges only inside `[...]`, any other `..` alone a syntax error.
    - Expressions and literals, R-120: two `OneOf` payloads whose types share a written name. Recommended: the written
      name is the last path segment, so the shared-name error at the `OneOf`, one diagnostic in the named form too:
    ```nya
    const Shape := OneOf(shapes.Point, graph.Point);   // error at `OneOf`: two payloads named `Point`
    ```
    Alternatives: the written name is the whole path, `shapes.Point` and `graph.Point` distinct; or the named form
    required for such a pair, `OneOf(.{ shape = shapes.Point, node = graph.Point })`.
    - Expressions and literals, R-262: uppercase prefixes and an uppercase decimal exponent. Recommended: only the
      stated spellings; `0X`, `0B`, `0O` and `E` are errors at that byte, the formatter lowercasing `P` alone: `let mask
      := 0xff; let small := 1e-9; let bad := 0XFF; // error at `X``. Alternatives: uppercase accepted and lowercased by
      `nya fmt`, `0XFF` read as `0xff`, `1E-9` as `1e-9`, which needs the token rule to take a sign after `E`; or
      uppercase prefixes accepted and `E` an error.
    - Expressions and literals, R-281: a lone `}` in an f-string. Recommended: text; only `{` opens a hole and `{{`
      writes `{`: `io.println(f"a}b {x}");` prints `a}b 7`. Alternatives: `}}` writes `}` and a lone `}` is an error
      at its byte, `f"{{{x}}}"` printing `{7}` (the porting-support gap below); or both `}` and `}}` write `}`.
    - Operators, R-270, R-269: a declared group on a mixfix operator with a trailing hole. Recommended: `@precedence`
    allowed there; after the fold a hole whose loosest operator is of a group not
      tighter than it is an error whose fix parenthesizes the hole, stated in R-269:
    ```nya
    @precedence(.add) const (lazy _) := fn($value: meta.Code) -> meta.Code { return quote { fn() $value }; };
    let thunk := lazy a + b;        // error; fix: `lazy (a + b)`
    ```
    Alternatives: no group on a trailing hole, which always takes the loosest expression, `lazy a + b` as
    `lazy (a + b)`; or the hole always the tightest, `lazy a + b` as `(lazy a) + b`.
    - Operators, R-269: a new group relating two imported groups that had no path. Recommended: an error at its
    declaration:
    ```nya
    const GROUPS := meta.precedence_groups(.{
        .bridge = .{ lower_than = .{ .bit_and }, higher_than = .{ .add } },   // error: relates `bit_and` and `add`
    });
    ```
    Alternatives: allowed, the induced relation holding in the declaring file only; or allowed everywhere, the
    imported pair then ordered for every importer.
    - Types and their tools, R-201: the spelling of a C function pointer type. Recommended: a type constructor over a
    function type: `const Callback := c_fn(fn(left: *u32) -> c_int);`. Alternatives: `c_fn` in place of `fn`,
    `const Callback := c_fn(left: *u32) -> c_int;`; or a mark on the function type,
    `const Callback := @c_convention fn(left: *u32) -> c_int;`.
    - Compile time, R-375: which groups `compose` needs parentheses with. Recommended: the literal reading stated in
    R-375, `compose` below `annotation`, above `pipe`, unordered only against `apply`, `alternative` and `bind`:
    `let run_all := f >=> g |> run;` parses, `f >=> g >>- h` is the parenthesis error, fixed to `(f >=> g) >>- h`.
    Alternatives: `compose` unordered against every other group, `(f >=> g) |> run` required; or `compose` ordered
    against all, below `bind`, `f >=> g >>- h` as `f >=> (g >>- h)`.
    - Extending the compiler, R-243, R-255: a function entry built for `meta.scope_make` by `setters_derive`.
    Recommended: a quoted tuple is a tree of kind `entries`, accumulated from `meta.Code.empty(.entries)`:
    ```nya
    let entries := meta.Code.empty(.entries);
    entries = quote { $entries, ("with_width", fn(value: Settings, width: u32) -> Settings { ... }) };
    return quote { meta.scope_make(.{ $entries }) };
    ```
    Alternatives: entries as a compile time `Slice` of `(String, meta.Code)` tuples,
    `meta.scope_make(entries)`; or a builder, `entries.push(meta.name("with_width"), quote { fn(...) ... })`.
    - Extending the compiler, R-255: splicing a `meta.name(...)` as a binding in a quote. Recommended: `$n` in binding
    position binds in the caller's scope set for
      declarations the caller binds, never reaching an existing caller
    local:
    ```nya
    let n := meta.name("total");
    return quote { let $n := 0; };
    ```
    Alternatives: a binding splice only through a syntax parameter, `fn($n: meta.Code)`; or a distinct binding form,
    `quote { let ${n} := 0; }`.
  - Memory, R-266: the optional C function pointer type. Recommended: `?` over `c_fn(F)`, as the cases write:
    `let handler := meta.zero(?c_fn(fn(value: c_int) -> c_int)); // .none`. Alternatives: `c_fn(?fn(value: c_int) ->
    c_int)`; or a nullable constructor, `c_fn_nullable(fn(value: c_int) -> c_int)`.
  - Systems, R-180: the parameters of a `@naked @interrupt` function. Recommended: none
      on every architecture, nya
    supplying LLVM's x86_64 frame pointer and the asm handling any
      error code:
    ```nya
    @naked @interrupt
    const timer_entry := fn() { asm(.x86_64) { "iretq" } };
    ```
    Alternatives: the frame pointer declared, `fn(frame: *InterruptFrame)`; or the frame and the error code
    declared, `fn(frame: *InterruptFrame, code: u64)`.
    - Systems, R-180, R-181: `@interrupt` without `@naked`. Recommended: the interrupt handler of R-181, LLVM's
      interrupt convention with a register-saving prologue, the per-level context, only `std/mmio` reachable:
    ```nya
    @interrupt
    const timer_handler := fn() { mmio.write(TIMER_ACK, 1); };
    ```
    Alternatives: an error, `@interrupt` only with `@naked`; or a separate mark for the handler,
    `@interrupt_handler const timer_handler := fn() { ... };`.
  - Systems, R-181 against R-180: the handler's dedicated context against a body of one asm block. Recommended: the
      handler is a nya function marked `@interrupt` without `@naked` (the gap above), calls to anything but `std/mmio`
      and `Atomic` compile errors naming it:
    ```nya
    @interrupt
    const timer_handler := fn() { log.write("tick"); };   // error: `log.write` is not std/mmio or Atomic
    ```
    Alternatives: a `@naked` entry calling a nya handler, `@naked @interrupt const entry := fn() { asm(.x86_64) {
    "call timer_handler" "iretq" } };`; or a context argument, `@interrupt const timer_handler := fn(context:
    *mut InterruptContext) { ... };`.
    - Porting support, R-281, R-195: the closing brace of an f-string. Recommended: `}}` writes `}` and a lone `}`
      outside a hole is an error at its byte, as Rust and Python, shared by every std literal:
    ```nya
    io.println(f"{{{x}}}");    // x = 7 prints {7}
    io.println(f"a}b");        // error at the `}`
    ```
    Alternatives: a lone `}` is text and `}}` writes `}}` (the R-281 gap above); or `}` and `}}` both write `}`.
- What enforces the names' case of R-210: types in `PascalCase`, other constants `snake_case` or `SCREAMING_CASE`.
  No requirement says whether a wrong case is an error, a warning or a lint. Options: (a) a compile error at the
  declaration from P1a, the checker knowing whether each constant is a type, `@c_import` names kept as C spells them;
  (b) a warning from P2 with R-140's diagnostics; (c) a library check, R-246, from P5, with its `nya fix` rewrite.
  Recommended: (a), since R-210 makes the case what a reader tells a type from a value by, which a lint left off
  would not keep; its gate test lands with the answer.

- No P1a diagnostic carries a note, so R-140's notes are tested by the renderer's unit tests only, never through `nya
  check`. Options: (a) leave the clause to the unit tests until P2's diagnostics bring the first note; (b) name a P1a
  diagnostic with a note now, the cycle error of R-198 noting each step. Recommended: (b), the cycle's steps being
  what a reader needs and the first diagnostic able to carry them.
- Whether one C symbol may be imported twice under two nya types. P1a's gate programs import C's `write` once each,
  so no test depends on it. Options: (a) a compile error naming both imports unless their types are equal; (b) allowed,
  each import its own declaration. Recommended: (a), since C itself gives a symbol one type.
- Which part of R-267 P1a closes; its row says only "(part)". P1a's gate builds and runs a core program natively,
  labelled `break` out of blocks and labelled loops included, R-284, Decisions, 2026-12-23. Options: (a) name it "the
  core forms but a labelled `loop`"; (b) close R-267 whole. Recommended: (b), the loop label's spelling being settled.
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
- The frozen P0 gate `tests/diagnostics.rs::r145_runner_reads_every_golden` renders each golden through `golden_render`
  on a bare simulated platform, no `lib/` and no `NYA_LIB`, so a golden that needs the prelude, `N0014` or `N0022`,
  renders a missing-prelude error and fails; the 17 goldens that landed need none. P2's gate leaves it as frozen and
  checks every golden through its own runner, `r145_every_golden_renders_its_expected_with_std`, on a platform holding
  `std/` with the `.read_fails` of N0002 honoured. Options: (a) the designer approves `golden_render` placing `std/` and
  honouring `.read_fails`, the gate's body and hash unchanged; (b) retire the P0 runner by a dated decision once P2's
  passes; (c) keep both, the P0 one failing from the first prelude code. Recommended: (a).
- `N0021`'s golden. The code, a root without `main`, is reported by `nya build` and `nya run` alone, while every runner
  of `tests/diagnostics.rs` runs `nya check`, so the frozen P2 gate `r145_every_code_has_golden` can never see its
  `.expected` rendered. Options: (a) a golden names its command beside it, `<code>.command` holding `build`, read by the
  three runners as `.read_fails` is, `check` without one; (b) `N0021` leaves the table for an error line without a code,
  as a failed link is one; (c) `nya check` reports a root without `main`, which would make a library's file an error.
  Recommended: (a).
- R-381 counts `function_code` where nothing lowers. R-381, its Live invariants line and P2's exit criterion ("10k LSP
  session seeds ... every body edit executes `body_check` and `function_code` once each") count a body edit's
  `function_code` in the language server's sessions, but COMPILER_SPEC, Pipeline and data structures, has the check-only
  path `nya lsp` reads lower nothing, so a conforming server never runs it. Options: (a) count `function_code` once per
  body edit in a session that lowers, a `nya watch` or build session of the simulated session suite, and 0 in `nya lsp`;
  (b) the LSP invariant asserts `function_code` 0 and R-381's "once" moves to P4's `nya watch` criterion; (c) the
  language server lowers each edited body to hash its IR, the Live invariants' IR hashes, which the measured "an LSP
  open lowering every body, 35% more work" argues against. Recommended: (a), keeping both texts' intent. P2's gate
  counts `body_check` and `declaration_signature` meanwhile, and `function_code` only as 0 after an inserted line, true
  under every option. Since 2026-12-25 the three texts read as (a), a build left out, since it asks no hash. Since
  2026-12-23 `nya check` also reports from the lowered code, `N0026` and `not supported yet: P<n>`, and R-081 wants the
  server's diagnostics equal: under (a) and (b) those errors show in `nya check` alone and R-081 has to say so; under
  (c) the server shows them, at that cost. `nya lsp` lowers nothing until this is decided. Until then it shows no error
  where only the lowering refuses, as at a body's `let x := 1e-9;`, which checks as `f64`.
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
- The `shuttle` gate of R-003. P2's harness column names "salsa's `shuttle` feature under `--cfg shuttle` for readers on
  clones", but no spec names how `cargo xtask ci` builds and runs a `--cfg shuttle` target, which tests run under it, or
  what readers on clones run at P2, the executor's threads staying off shuttle until P4. Options: (a) `cargo xtask ci
  full` runs `RUSTFLAGS="--cfg shuttle" cargo test --test simulation shuttle_` into `target/shuttle/`, salsa's `shuttle`
  feature and `shuttle` 0.9.12 behind `[target.'cfg(shuttle)'.dependencies]`, its one test
  `r003_readers_on_clones_under_shuttle` running hovers on database clones against a change for 300 schedules of
  `check_random_with_seed` and comparing them with a fresh database; (b) a gate test spawning that `cargo test` itself,
  as the checklist spawns `cargo xtask`. Recommended: (a), with the cancelling-writer case left to output hashes until
  salsa's poison fix lands, as COMPILER_SPEC, Deterministic simulation with seeds and faults, says. P2's gate has no
  test of it until then.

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
- R-336 names no summary field for `nya query`'s `attached` or `cold` database, R-351, nor for a `stale` answer,
  R-340. Options: (a) the summary's `database` is `"attached"` or `"cold"`, and an answer from a last good tree carries
  `stale: true`; (b) both said in the summary's message text only. Recommendation: (a), machine-readable. P2's gate
  accepts either meanwhile, and `nya query`, cold until the sockets land, writes (a)'s `database`.
- The renderer's bench row. `benches/inputs.rs` gains the `render` input and `benches/compile_frontend_ir.rs` its
  `#[bench::render]`, but `crates/frontend/src/diagnostic.rs` sits in `[stage.lex]` and no row measures it, AGENTS.md
  reserving `infrastructure = true` for the harness, the driver and the generator. Options: (a) a `[stage.render]`
  infrastructure row, measured now that `render_terminal` has landed; (b) a full stage row with fuzz, probes and
  dump; (c) a second bench under `[stage.lex]`. Recommendation: (a). The input stays unmeasured until a row names it.
- P2's gate CPU hours. Development has each later gate's CPU hours "written with its gate tests and reviewed with them",
  and no spec states P2's; `[gate.P2]` has no `cpu_hours` yet. Options: (a) the designer states a figure now; (b) the
  first passing `cargo xtask ci full` at P2's gate measures it and records it there by a dated decision. Recommendation:
  (b), since P2's 100k overload, 10k mutation, 10k session and 1M-line runs have no measurement yet.
- Overlapping P2 gate tests from parallel groups, each listed: R-003's salsa-macro fence
  (`r003_structure_finds_salsa_macros_only_in_database_rs`, `r003_salsa_macros_only_in_the_database_module`), R-014's
  1M lines (`simulation/main.rs::r014_frontend_over_1m_lines_...`,
  `frontend/check.rs::r014_frontend_over_a_million_...`), R-346's 100k agreement
  (`r346_overload_brute_force_and_two_pass_agree_for_100k_seeds`,
  `r346_brute_force_and_two_pass_resolvers_agree_for_100k_seeds`), R-381's sessions (`simulation/main.rs` and
  `simulation/session.rs`) and R-309's suite (`frontend/diagnostic.rs` and `diagnostics.rs`). Options: (a) keep both of
  each pair; (b) a dated decision retires the narrower of each pair, rehashing the gate. Recommendation: (b) once P2's
  implementation shows which body is the stronger, the full run otherwise paying each seed budget twice. The shuttle
  Question above is answered in part by `r003_salsa_readers_on_clones_under_shuttle`, which takes its option (b).
- Seed budgets read in every mode. New P2 tests set `seeds_full` to their whole budget, `r401_native_widen_...` 1M, and
  `seeds_pick` reads `seeds_full` in both modes, so `cargo xtask ci fast` would pay it once the native mirrors exist.
  Options: (a) the designer's "nightly budgets at each gate's full run" applied by fast running a fixed slice; (b) fast
  skips these targets, as it skips the full tier. Recommendation: (a), in the change removing `seeds_nightly`.
- R-257 at P1b: its clause "an operator touching only its left operand, or followed by `.`, is postfix", shown by
  `x!.bytes()`, has no positive case at P1b. The only postfix operator then is `..`, and a `.` after a leading `..`
  joins the run, so `xs[1..].count` needs the `]`; user operators are R-192, P2, and `!` and `?` are R-036. P1b's gate
  covers only the negative half, `start-.ticks` erring at the run `-`. Options: (a) tick R-257 at P1b on that; (b)
  split the clause off as R-257 (part) and gate `x!.bytes()` where `!` lands. Recommended: (b), so the clause gets a
  test that shows a postfix operator working. The add and shift relation of `std/core`'s groups, `a + b << c`, also
  waits on the shifts at P5: P5's gate commit should fold it. Since 2026-12-23 they are declared, so a test can.
- P1b's first port probe, R-191, cannot be met as planned. Its exit criterion ports the generator core of nyangine's
  `math/math_random.c` at 44517b577 as `random.Nyangine`, but that core steps `u64x4` state with
  `__builtin_shufflevector`, `<<`, `>>` and wrapping `*` (`nya_rng_draw` is splitmix64: `x >> 30`, `* 0xBF58...`).
  Vectors, R-045, and the wrapping operators, R-032, are P3, R-116's operators P2, and the shifts P5 since the
  designer's answer on P1a. The gate test `tests/fuzz/port.rs::r191_random_nyangine_probe_equals_c_twin_for_100_seeds`
  is written to the criterion as it stands. Options: (a) pull the shifts, `*%` and `u64x4` with its shuffle into P1b,
  reversing three phase placements; (b) port another pure leaf of nyangine that needs only P1b's operators, if one
  exists, and rewrite the probe; (c) move the first probe, its exit criterion and the gate test to P5, where every
  operator it needs has landed. Recommended: (c), no phase order reversed and the probe kept on the file the Plan names.
- P1b's gate CPU hours. PROJECT_SPEC, Development, writes each later gate's CPU hours with its gate tests, and the spec
  states none for P1b, so `[gate.P1b]` has no `cpu_hours` yet; a budget is the designer's. P1b's gate runs 10k fold and
  10k hygiene seeds, 1k generated programs each built and run twice, and about 60 single program builds. Options: (a) 2,
  as P0; (b) 4, for the 2k builds of the differential; (c) measure at P1b's first `cargo xtask ci full` and write that.
  Recommended: (c), then (b) if the first run is not yet possible.
- R-257 and `nya format` on an infix `..` touching both operands, `values[1..3]`: "spaces every infix operator on both
  sides" respaces it to `values[1 .. 3]`, but R-257's own example writes `[1..3]`. P1b's format test checks only the
  postfix `[1..]`, the prefix `[..3]` and the nullary `[..]`, each unchanged. Options: (a) respace, the example
  rewritten; (b) keep a range's `..` unspaced when it touches both operands, an exception in R-004's fixed style.
  Recommended: (a), one rule with no exception.
- R-401's `literal_struct` item and an untyped struct literal in an annotation argument, `lib/std/io.nl`'s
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
  time `push_uninitialized` on a compile time arena, tested at P5; (2) a P6 gate test over `-compiler_dump llvm`; (3)
  gate the extension on that dump in `release`; (4) state `Range(T)`'s fields, `start` and `end`, and test at P5; (5)
  `RangeFrom(T)` and `RangeTo(T)`, each a `std/core` type; (6) the bound's default, `u64` for `Integer`, as an untyped
  literal takes; confirm `push_uninitialized`.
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
  `-compiler_steps <n>` flag of `nya build`, `nya run` and `nya check`, which the test passes. Recommendation: (a),
  since a constant then fails at the same step cold, warm and in `nya lsp` with no flag to forget, R-080, and (b) or (c)
  can follow when a program needs more.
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
  Recommended: (a), a push and what is built on it failing alike. P3's gate tests
  `r107_text_buffer_copy_lossy_and_c_string_write_into_an_arena`, `r112_join_writes_the_parts_into_an_arena` and
  `r112_strings_have_no_concatenation_operator_and_join_into_an_arena` are written to (a) and listed at P3 as the Plan
  stands; they move with the answer.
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
  pattern. P3's gate test `r107_text_cut_splits_at_the_first_separator` is listed at P3 as the Plan stands; under (b) it
  moves to P6.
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
- The type of a `c_fn` has no written syntax. R-330's `?c_fn` niche and R-303's `c_fn` signatures need the type
  `c_fn(...)` spelled out, the spec giving only `c_fn(...)`; whether nya may call a `c_fn` it got from C is unstated
  too, though COMPILER_SPEC's `call_c` opcode suggests it can. No gate test covers them. Options: (a) the designer
  writes the type form, `c_fn(parameters) -> result`, at P3; (b) these clauses of R-303 and R-330 move to P8 with R-201
  and R-227. Recommended: (b), since a `c_fn` value reaches nya only from C, P8's interop.
- How the oracle builds a C twin with nya's own clang before P5. P3's harness column builds each pinned C commit "with
  nya's own pinned clang", but clang is linked into `nya`, R-013, and no command compiles a C file before `build.nl`,
  P5. `fuzz::oracle::OracleOptions` names the executable and records the clang command line and leaves the mechanism
  open. Options: (a) a `nya develop cc <arguments>` command passing its arguments to the linked clang, `develop` being
  R-001's command for the compiler's own work; (b) the devenv's clang of the same pinned release until P5, then
  `build.nl`. Recommended: (a), the clang that builds the twin then being the one nya ships.
- R-336 states no JSON event for a `nya query` answer, so
  `check::r263_call_through_function_value_excludes_dollar_arguments`, P5, reads the raw output for `main.square` and
  the absence of `main.tripled`. Options: (a) a `query` event, `{event: "query", kind, answer}`, the answer the query's
  own JSON; (b) each query kind its own event. Recommended: (a), one shape for every kind.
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
  one too, which R-209's printing without allocating also needs for its small `context.temporary`; R-310's generic body
  reads `requires T: Integer`, a shape of R-223. Options: (a) bring `Result` as a generic union of `std/core` and the
  shapes R-310 names to P5, unwrapped with `switch` alone, `!`, `?` and `from_residual` staying at P6; (b) move R-310,
  R-401's literal items, R-209's attached `format` and R-277's `push` and allocator clauses to P6, where `Result` and
  shapes land. Recommendation: (b), since unions, patterns and shapes are P6's own work and P5 already holds compile
  time, generics and reflection. The tests are written on the P5 gate branch, `tests/frontend/exact.rs` whole,
  `r401_literal_items_found_by_mark_and_checked_against_their_rows` and
  `r401_missing_literal_item_is_an_error_where_first_needed`, `r209_attached_format_prints_a_bare_hole`,
  `r209_println_formats_into_the_stream_allocating_nothing`, `r277_dynamic_array_shorthand_and_fixed_list_run`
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
  offline and no build fetching or checking out the moved commit;
  `r286_a_tag_moved_upstream_fails_the_next_build_naming_both_commits` asserts option (a)'s fresh clone, one error at
  the import naming both commits and the move, and is rewritten or dropped if the designer picks (b).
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
- `SeededTest::seeds_nightly`: the designer removed nightly mode with "Remove, rehash", but the field still exists, so
  P5's two seeded gate tests set it equal to `seeds_full`. Options: (a) the rehash that removes the field drops it from
  P5's gate tests too, their hashes rewritten with P1a's; (b) keep the field. Recommended: (a).
- R-351 has `nya check` attach to the database socket "when it exists and run cold otherwise", and R-353 has a
  connection without the token closed and logged, but neither says what `nya check` does when the socket exists and
  its connection is refused. P5's gate reads it as cold, said in the summary. Options: (a) cold, saying so; (b) an
  error, exit 3. Recommended: (a), the check's answer not depending on the server.
- P6's Phases row places R-193, R-194, R-217 and R-231 whole, but clauses of each need libraries or tools a later
  phase brings: R-193's `?V` for a `std` map, `map.put(key, value)!`, `(_[_] = _)` growing through the container's
  allocator and its out-of-memory trap, R-121 kind `memory`, need `std/map` and trap kind `memory`, P7; the language
  server marking each use of the `@allocates` operator has no stated observable, and no `std/check` check that forbids
  it per module is named, R-246. R-194's map entries and set members need `std/map` and `std/set`, P7, and a handle
  pool's live values `std/handle`, R-187, P9. R-217's `counts(memory)` and `group(memory, key)` return a `Map`, P7, and
  "the debugger steps into the literal as into a loop body" needs `nya debug`, P10. R-231's `retain` on a map, a set
  and a pool, and the pool deferring the free of the handle a walk destroys, need P7 and P9. Options: (a) mark each
  `(part)` at P6, its gate testing indexing through user families and `std/core`, `for` over ranges, slices, arrays,
  `String`s and user walks, `std/iter` over those with `collect(memory)`, and `retain` on `list.Fixed` and
  `DynamicArray`, and list the rest at P7 (map, set, OOM, `counts`, `group`, the `std/check` check, named there),
  P9 (pool) and P10 (debugger stepping); (b) pull `std/map` and `std/set` into P6, the pool staying at P9; (c) keep
  the four whole at P6 and let P6's gate wait for P9 and P10. Recommendation: (a), the Plan's `(part)`/`(rest)` form
  already splitting requirements across phases this way; the designer names the `std/check` check and the language
  server observable when the rest is placed. P6's gate tests cover only the parts (a) keeps at P6 meanwhile.
- R-194 says arrays are iterators of `std/iter` and an iterator's `walk` returns itself, but an inline `T[N]` holds no
  position for `next` to advance, so whether `Array(T, N)` attaches `next` itself or a `walk` returning a separate
  walk type is unstated. P6's gate calls `values.walk()` for an array and so holds under either reading. The same
  clause leaves open who supplies `walk` for a user type that attaches only `next`: LANGUAGE_SPEC makes a `for` over a
  type with no `walk` an error, and R-194 names no blanket. Options: (a) `std/core` attaches `walk` returning `self`
  to every type that attaches `next`, visible without importing `iter`; (b) the same blanket in `std/iter`, so a
  module must import `iter` to `for` over its own iterator; (c) each iterator type attaches its own `walk`.
  Recommended: (a), "an iterator's walk returns the iterator itself" read as one rule for every iterator. P6's gate
  takes (a): its `Countdown` attaches only `next`, is walked by `for` and by `countdown.walk()`, and imports no `iter`.
- P6's gate, `std/bits`, R-239: no constructor of `bits.BitSlice` or `bits.BitSet` is stated, no insert or set, and
  no view of a `b1[N]` or of a struct-of-arrays `b1` column, so no run test of `bits.ones` or of their index
  operators can be written; they stay type-checked only. Options: (a) state `bits.BitSet.create(.{ capacity })` with
  `insert(index)`, and `bits.BitSlice` as the `[..]` of a `b1[N]` or of an SoA `b1` column; (b) leave `bits.ones`'s
  run behaviour to `std`'s own unit tests at P6. Recommended: (a).
- P6's gate, the written form of a `c_fn` type, R-120, R-201: R-201 has only `c_fn(signature)`, and R-120, R-254 and
  R-266 write `?c_fn(...)`, so the case `meta.zero(?c_fn(...))` is `.none` is not written. Public syntax, so yours.
  Options: (a) `c_fn(fn(value: s32) -> s32)`; (b) `c_fn(value: s32) -> s32`. Recommended: (a), the signature written
  as a function type; then the case joins `r120_none_is_built_only_by_name_and_zero_only_for_a_pointer_optional`.
  R-254 stays open until then: a `?*T` is one pointer, but two of its four gate tests need a `?c_fn(...)`. A third
  names a pointer type by a constant, `const Target := *u32;`, which is "no type" yet, N0017.
- P6's gate, R-046's coverage budget: "a fixed budget" of matrix rows has no number, no message wording and no counter
  name, and fixing one is a budget decision. `r046_a_switch_past_the_coverage_budget_...` sizes a pigeonhole table at
  13 pigeons and 12 holes and checks only that the message holds `budget`. Recommended: fix the row budget in
  COMPILER_SPEC (rustc's pattern-complexity limit is R-046's precedent), the message stating that figure, and a
  visited-rows counter in compiler-stats; the test then asserts the figure and the counter.
- P6's gate, R-060, "a `Slice(*noreturn)` is always empty": coverage skips only payloads holding an empty part by
  value, and `slice.split_first(values)`'s `.some` payload `(*noreturn, Slice(*noreturn))` holds a pointer, so whether
  its arm is unreachable is unstated and no test is written. Options: (a) a pointer to an empty type is itself empty
  for coverage; (b) only a `for` over a `Slice(*noreturn)` is dead code. Recommended: (a).
- P6's gate, R-036 and R-253 against P10: "fails the build with its trace", the trace of R-242, `error.Error`'s trace
  handle and the payload rendered into the trace ring need R-242, which the Plan puts at P10, while P6's row lists
  R-036 and R-253 whole. Moving work between phases is yours. Options: (a) "R-036 (but the trace, P10)" and "R-253
  (but the trace, P10)" in P6's row, the trace tests listed at P10; (b) pull R-242's ring forward to P6. Recommended:
  (a). Meanwhile `r036_bang_or_question_mark_on_a_failure_in_a_constant_initializer_fails_the_build` asserts only the
  failed build.
- P6's gate, R-036 "the language server marks every early return": no spec says how (inlay hint, semantic token
  modifier, code lens or diagnostic), so no test is written. Recommended: an inlay hint at each `!` and `?` span,
  stated in R-005 or R-036, then `r036_language_server_marks_every_early_return` asserting the marks at the operators.
- P6's gate, R-253 "the tag numbers the variants in sorted name order": no stated API observes an anonymous union's
  tag (`meta.bytes` needs Plain, R-331; R-211 leaves open whether `meta.Variant(U)` and `meta.enum_value` follow tag
  order), so the test covers one type of one layout through the pointer conversion only. Recommended: state in R-211
  that `meta.Variant(U)` numbers its values in tag order; the four tag-order assertions then return.
- P6's gate, R-036's cold path: `r036_backend_keeps_the_proceeding_path_hot_...` finds the stop by a call to
  `from_residual` or a cold call; if `-O2` inlines `Checked.from_residual` and no cold call remains, it finds no
  choosing branch though the backend weighted it. Options: (a) a `@noinline` mark; (b) the test finds the stop block by
  the tag it writes. Recommended: (b), no new mark.
- P6's gate, R-237's `induced` for a shape requiring several names or a constant (Monoid's `empty`): the 2026-12-22
  entry covers one-function shapes only, and no test assumes more. Recommended: `induced` is then a struct literal of
  the shape's functions, each generic over the member.
- P6's gate, R-237 over unions and arrays: no `meta` primitive reads a union value's payload generically
  (`meta.variants(T)` lists, `meta.variant(value)` tags), and `meta.fields(u64[3])` yields Array's storage field, not
  the elements, so `r237_program_shape_induced_over_parts` covers structs, tuples and attachments only. Recommended:
  `meta.payload(value, variant)` and `meta.elements(T)` in `std/meta`, named by you.
- P6's gate, R-226 and R-330: the padding test fills padding with 0xaa through `push_uninitialized` in `debug`, R-328,
  and relies on `hash.of(slot[0])` copying byte for byte; if a copy may normalize padding the case is vacuous. Options:
  (a) state that a copy of a value moves its padding bytes as they are; (b) a pointer-taking `hash.of` or a public
  `hash.Hasher`. Recommended: (a), R-330's "nothing reads it but a byte copy" read as that rule.
- P6's gate, the trap site of an `assert` inside `std`, R-121, R-231: R-121 names the `assert` keyword of the form as
  written, so `r231_removing_from_a_container_during_its_walk_traps_through_assert` expects the site in
  `lib/std/list.nl`; the designer's answer on trap sites names the innermost frame outside `std`, which R-121 does not
  yet say. Options: (a) write that rule into R-121, the test then expecting the program's `for`; (b) keep R-121's text.
  Recommended: (a), the site the reader can act on; the test changes with it.
- P6's gate, the backend tests' lowering assumptions: a 64-byte aggregate copy lowers to `llvm.memcpy` before any
  pass, R-305; R-277's `freeze` sits in the function that reads or in the `std` index it calls; a `Slice(*mut T)`
  argument lowers to parameter 5 onward, R-087; `limit depth` counts per thread by P6, R-067. Recommended: state the
  first three in COMPILER_SPEC, Backends, and keep the fourth at P5's R-067 part.

- 2026-12-22, what the grammar's tokens cannot see past their end: a tree-sitter regex token has no lookahead, and
  `src/` is generated and ignored, so no committed `scanner.c` can live there, and two rules need an external scanner
  the specs leave out. R-257 makes a symbol run one token, but a run cannot stop before a `//` comment, so `/` joins a
  run only before another symbol character: `x +/ y` gives the operators `+` and `/`, where the hand lexer gives one
  `+/`, while `x +// c` keeps `+` and a comment. R-270 continues a form after a block only with a name, but the
  after-block token, taking the blanks before it so a newline ends the form, cannot leave out reserved words: `if a {
  b(); } return 1;` on one line reads `return` as the `if` form's word, and `while a { b(); } let c := 1;` gives an
  error node. Options: (a) an external `scanner.c` kept beside `grammar.js`, outside the ignored `src/`, which
  `crates/nya_native`'s `build.rs`, `tests/properties.rs` and `:Nya parser` copy into `src/` before `tree-sitter
  generate` and compile with `parser.c`; it reads a run whole up to a `//`, and the name after a block up to a newline
  and outside the reserved list, so a word's range also starts at its first letter; COMPILER_SPEC, Dependencies, and
  R-402 then name it; (b) two dated exceptions: the grammar splits a run before a `/` that no symbol character follows,
  and reads a reserved word after a block on the `}`'s line as a word, the differential skipping inputs with either,
  which `nya format` never writes. Recommended: (a), one file closing both, the differential then comparing tokens
  exactly. Until then the grammar does (b).

- The `crates/fuzz/src/**` row of COMPILER_SPEC's size table plans 5k for the whole language's generator and typed
  model, on a basis of 1.2k for the prototypes' P1a generator and model. This repository's P1a generator alone measures
  2.06k code lines (`tokei`, 2026-12-22), after merging its scalar forms and place walks into one table and one walk
  each; the typed model is still to come. Options: (a) keep 5k and 8k, and hold the generator to them as the language
  grows, sharing more of the form tables per phase; (b) raise the generator and model's share to about 8k and the row
  to 11k now, by a dated decision; (c) decide at P3, once the typed model of R-346 exists and the growth per phase is
  measured. Recommendation: (c), since one slice without its model is too little to extrapolate from, and the row's 8k
  holds today.

- 2026-12-23, a pointer to a three-lane field with another field in its tail, R-045 and R-092. A store of three lanes
  writes a zero fourth lane, R-045, and `@gpu.layout` may put a scalar there, R-092. A store that names the field keeps
  the scalar, `IrFunction::shares_tail`. A function that takes `&mut settings.position` as a `*mut f32x3` cannot tell
  and writes the zero over the scalar, and neither can a store through such a pointer kept in memory or passed to
  another block of the same function. Options: (a) a `&mut` of such a field is an error, with the advice to copy the
  vector out and assign it back, the implicit one of a `*mut T` receiver among them, as R-185 already refuses a lane or
  a matrix column there, while `&` stays; (b) no store writes the fourth lane, which leaves unset bytes in a struct
  R-045 calls `Plain`. Recommendation: (a). Either way R-045's zero "on every store" needs the exception of R-092's
  layouts in its text, with a dated decision.
- 2026-12-23, R-294 against FastISel's own limits. R-294 has the lowering emit only what fast instruction selection
  handles and calls every fallback in `debug` a performance bug, Windows' argument lowering and `musttail` blocks apart.
  `wasm64` no longer falls back on integers of 64 bits or fewer. What does, with LLVM 23.1.7 at `-O0`: the argument
  lowering of a function whose integer and pointer parameters, the context and a result address among them, pass 6 on
  `x86_64` or 8 on `aarch64`; every row over a 128-bit class; the scalar float instructions COMPILER_SPEC lists per
  architecture, of which every conversion from or to an integer but the 64-bit unsigned ones could run at a wider signed
  integer that FastISel selects; vectors, `f16` and atomics, but for the few of COMPILER_SPEC's list that FastISel
  selects; and the C calls and the wrappers C calls nya through that COMPILER_SPEC lists, whose LLVM types R-303 takes
  from clang, so no other form exists. The parameters, measured with `llc` on `x86_64` over 4000 functions that sum
  their `u64` parameters, in thousands of instructions per function, against the same function taking the ones past the
  registers from a stack slot of its caller, which does not fall back:

  | `u64` parameters | definition, falling back | from a slot | per call, on the stack | to a slot |
  |------------------|--------------------------|-------------|------------------------|-----------|
  | 7                | 338                      | 291         | 90                     | 102       |
  | 8                | 376                      | 298         | 97                     | 109       |
  | 10               | 495                      | 366         | 110                    | 124       |
  | 12               | 635                      | 436         | 124                    | 140       |

  A function of 5, which does not fall back, takes 215. A call never falls back. The times, 5 to 25 us more per
  definition, were taken on a busy machine and wait for a quiet run. Of the 14209 functions of `std/` and `engine/` over
  every branch, 493 take more than 6 such registers today, 258 in `std/` and 235 in `engine/`; 169 have more than 6
  integer parameters of their own with a slice counted as two, 87 and 82. Their fallbacks together are about 29 million
  instructions, under 1% of generating all 14209 even at the 215 thousand of the smallest above. Options: (a) R-294's
  text allows these fallbacks, each shape named, and counts them apart, every other staying a bug at zero; (b) the slot,
  which each call pays for, makes `debug` and `release` call differently and contradicts P1a's frozen
  `r315_nya_calls_keep_every_argument_beside_the_context_and_c_calls_take_none`; (c) a 128-bit value as two `i64` for
  that class alone. Recommendation: (a); it changes R-294's text, so it waits, and until then they count as bugs.

  A 128-bit row costs more than itself: FastISel reads a block from its end, so one it refuses takes every row above it
  in the block along to SelectionDAG. Starting a new LLVM block before such a row avoids that, and was not taken on
  2026-12-23 because it makes the code larger: values that live across the new block are spilled and reloaded. Measured
  with `llc` 23.1.7 at `-O0` on `x86_64` over 1000 functions of eight loads, adds and stores and then a 128-bit load,
  xor and store, per function:

  | values used after the row | thousand instructions | with the split | bytes of `.text` | with the split |
  |---------------------------|-----------------------|----------------|------------------|----------------|
  | 0                         | 1511                  | 841            | 96               | 112            |
  | 2                         | 1662                  | 973            | 144              | 160            |
  | 4                         | 1794                  | 1076           | 176              | 208            |

  For (c), a 128-bit argument of a call as two `i64`, measured the same way in thousands of instructions per function,
  the code the same size each time: a constant 874 to 765 and a value loaded in the call's block 1812 to 1607, but a
  value of another block 1035 to 1877 and a parameter 962 to 1719.

## Last stop

2026-12-24, on `wip/starter-examples`: `assets/`, and `examples/hello_cli/`, `hello_raylib/` and `hello_sdl/` in their
final forms, each waiting. `hello_cli` waits for `std/cli`, P5 and P7; `hello_raylib` for the `c_int` of `wip/sdl-scope`
and `std/process`, P7; `hello_sdl` for `wip/triangle-frontend`, `wip/sdl-scope`, the enums of `wip/enums`,
`io.eprintln`, P8, and a `main` that returns a `process.Exit`, P10. It takes the place of `examples/triangle` when all
of these are there: its tests in `tests/shipped/main.rs` and `tests/backend/triangle.rs` then read
`examples/hello_sdl/main.nl`, and the one over SDL declared by hand goes. All three wait for `build.nl`, P5: their gate
tests build each in a project of its own, and the root's `build.nl`, Open work, lets them run from the checkout.
`file.embed` through the checkout's own `std/file` works on `wip/triangle-frontend`, which reads `std/` by need;
`r105_a_program_embeds_an_asset_through_the_checkouts_std_file` passes once that lands.

2026-12-24: stopped at the designer's word, the week's quota being used up. Everything written is committed and pushed;
what is not on `master` lies on the branches below, and no agent or build runs. The work goes on in this order:

1. Landed on 2026-12-24: `wip/lib-folder`, which moves `std/`, `engine/` and `bindings/` into `lib/`.
2. Landed on 2026-12-24: `wip/missing-semicolon`, which names the missing `;` or `return` at the end of a body.
3. The triangle, a program that draws in an SDL window with its shaders written in nya, ordered by the designer on
   2026-12-24, before the wrap-up. `examples/triangle/main.nl` stands on `wip/triangle-sdl` with its SDL parts declared
   by hand; with SPIR-V put in through `file.embed` it ran offscreen on lavapipe without a validation message, and its
   shaders' pixels were read back. No one has seen it in a window. It waits for two branches, none of the three
   reviewed:
   - `wip/triangle-spirv` (f0379a305): `gpu.spirv(entry)` as constant bytes. Its author was stopped before a report.
   - `wip/triangle-std-by-need` (33c29ee8d): `scope "std/gpu"` and `scope "std/math"` read by need. The last commit is
     unfinished work, not built since.
4. `scope "sdl"`: `wip/triangle-sdl` (791fc9a71) checks of the binding what a program names; `@c_layout`, `@c_union`,
   `@opaque` and the C number types are its last commit, unfinished and not built since. It needs the enums.
5. The enums, ported now by the designer's decision: `wip/p6-enums-t38` (8af2d1a1f, over `wip/lib-folder` without its
   last commit) is the port in the middle of its conflicts, not built. The old branch is `wip/p6-enums` (17c0162b5).
6. The wrap-up: `cargo xtask ci full` on a quiet machine, the mechanical commits, `noreturn` to `never`, typed literals
   and `docs/`, `tests/`, `fuzz/`, `benches/` split by part, the Plan's entry for C linking on x86_64 Linux ahead of
   P8, the finished branches and worktrees removed. Then a full audit, read only, and its report to the designer with
   the plan of the next run.

Parked until the next run: `wip/p2-resolver`, `wip/std-prelude-2`, `wip/p5-char-t33`, `wip/p5-format-land`
and `wip/p5-format-scalars`, each with its entry above.

2026-12-23: `nya bind` on `wip/p8-bind`, ahead of P8: `crates/nya_native/src/clang.{rs,cpp}`,
`crates/backend/src/bind.rs`, `crates/cli/src/bind_command.rs`, `lib/bindings/sdl.ni` with `sdl.inline.c`, and
`tests/backend/bind.rs`, clang agreeing with every layout of SDL3, ufbx and Box3D on `x86_64-linux`. Open: the other
targets' C library headers, which come at P8, and a function body of some 50,000 chained `else if`, on which clang ends
the worker's stack where the `clang` command does not. The reviewer proposes a test that writes each bound struct back
as C from the `.ni` and compares clang's call signatures with the header's, since the tests compare layouts and not
calls. No gate was run.

2026-12-23: wrote the designer's twenty and ten decisions of the day into the specs, PROJECT_SPEC, Decisions,
2026-12-23, with golden cases that wait for their phases; R-433 to R-436 are new. No code.

2026-12-23: a new name in a pattern is written `field as name`, the designer's decision, PROJECT_SPEC, Decisions: `as`
is reserved, `=` matches what is inside a field, and `PatternNameInvalid` with its fix moves the old form over. `parse`
reads both, and `pattern_names_check` in `syntax.rs` judges a whole file. Left to the checker: an `as` in a user's form
or in a call that is no variant, and `.width = w` or `width = (w)` in a pattern.

2026-12-23: renamed `io.print_line` to `io.println` and the specs' `io.error_line` to `io.eprintln`, and added
`io.print` to `lib/std/io.nl`, the designer's answer, PROJECT_SPEC, Decisions, 2026-12-23; `io.eprint` and `io.eprintln`
come at P8 with the rest of R-317.

2026-12-23: gave nya IR's opcodes and their intrinsics one naming system with the precedence groups, the designer's
answer, PROJECT_SPEC, Decisions, 2026-12-23: `subtract`, `bit_and`, `shift_left`, `equal`, `compare_less` and their
kin, in the specs, `lib/std/core.nl`, `crates/` and `tests/`; two gate tests that spelled an old name are rehashed.

2026-12-23: wrote six answers of the designer into the specs, logs on standard error, `cli.Diagnostics`, `scope
"engine/window"` with the oracle at `tests/oracle/`, a writable texture's texel format, `gpu.trap_read`, and
`thread.group` for `thread.scope`, and fixed the twelve findings of the review of the shipped libraries' change, a
single file reaching every shipped library first; PROJECT_SPEC, Decisions, 2026-12-23. Four questions are new: two for
Steam's SDK, one for `-record` in a built program and one for a storage texture's load and store, since answered.

2026-12-24: raylib 6.2 ahead of P8 on `wip/raylib`: `vendor/raylib/`, its archive for `x86_64` Linux, the binding
`lib/bindings/raylib.ni` and `tests/shipped/raylib.nl`, and an executable lowered from its entry, so a library that only
an unreached function calls is no longer linked. `scope "raylib"` was tried over `wip/sdl-scope`: a program drew a
rectangle into an image and read it back, and another drew text in a hidden window under Xvfb. Once that branch is on
`master`, `tests/shipped/raylib.nl` is written over the binding in place of its own `@c_import`s. Open: `nya bind` skips
a macro over a compound literal without a word, raylib's 26 colours among them, so a program writes `raylib.Color.{ r =
245, g = 245, b = 245, a = 255 }`; `SetTraceLogCallback` needs C's `va_list`; and the archives of SDL and raylib name
glibc 2.38's `__isoc23_strtol`, so the default floor of R-011 is no older, or their headers are.

2026-12-23: SQLite, LibTomCrypt and LibTomMath ahead of P8 on `wip/p8-archives`: `vendor/sqlcipher/`, `sqlean/` and
`sqlite_vec/` make one archive, `cargo xtask archives <name>` builds the ones named and those they link, and an archive
that defines a symbol twice or shares one with an archive it links is refused. Every archive keeps its frame pointers.
Open: their bindings. A trigger may write a `vec0` table, but a view may not use `match`, for FTS5 neither, since
SQLite's own `match` function is not marked harmless. A program linked inside the devenv runs with nix's loader, which
does not search `/usr/lib`, so SDL finds no `libvulkan.so.1` there; linked outside, it does. R-011's stubs and the
target's own loader path end that.

2026-12-23: SDL ahead of P8 on `wip/p8-archives`: `vendor/sdl/` at R-403's pin with its patch and generated files,
`cargo xtask archives` with `--save` and `--check`, and the link of a shipped library that `@c_import` names, through
`system_cc_link`, with the licence notices beside the executable. `tests/shipped/sdl.nl` prints 3005000. Open: the glibc
floor of R-011, since a program that opens a window now needs glibc 2.43; the musl archive; the named error for two
libraries that share a symbol; `lib/bindings/sdl.inline.c`, which SDL's archive has to compile, R-304, and does not yet;
and R-021's refusal of a project's own `sdl.nl` beside the binding, which comes only where the project imports `sdl`.
`r403_every_program_of_a_shipped_library_builds_and_prints_what_it_expects` and
`r404_the_notices_of_what_a_program_links_stand_beside_it` wait first for a build to read only what it reaches of
`std/`, R-258, since `lib/std/core.nl` does not parse whole and no program builds before that, and then for `if` and
`while` as templates, R-275. `scope "sdl"` waits for `c_int` and its kin, `@opaque` and `@c_union`, R-304, and for the
types of C function pointers, R-201.

2026-12-23: fixed the review's eleven findings on the lexer, the parser, the formatter and the renderer: `not` before
any operand, the clauses and the block after a returned function type, a `;` after a block, `N0001`'s two fixes, a `:`
before a comment, a member's digits after trivia, `with` inside a form, invalid UTF-8 before an underline and deleted
lines in the human form; the tree-sitter grammar reads `with`, a returned `?fn(...)` and a member's digits
alike; PROJECT_SPEC, Decisions.

2026-12-23: on `wip/p2-fix-query`, `nya fix`, `crates/cli/src/fix_command.rs`, and `nya query` `type`, `definition`,
`references` and `symbols`, `crates/cli/src/queries.rs` over `crates/frontend/src/query.rs`, stage `query`, dump
`names`. R-340, R-351 and R-141 stay unticked: the gate tests of the first three kinds and of R-351 need the checker's
P1b and P2 forms (`mut`, `if`, `.{}`), R-141's a certain edit for a missing `;` and a misspelt name, and `nya query
compiler-stats` the per-query counters.

2026-12-23: landed `wip/p2-lsp`: the first `nya lsp`, checked headless in Neovim through `editors/nvim`: a missing
`;` shown, its code action applied, the diagnostic gone; PROJECT_SPEC, Decisions, "the first language server".

2026-12-23: landed `nya format` from `wip/p1a-format-command`: `crates/cli/src/format_command.rs`, in place, `+check`,
directories and `-`; `FileSystem::replace` and standard input in `sim.rs`; the golden runner feeding `stdin:`;
`format_idempotent` over 10 000 generated programs through the formatter and the command, and `format_command_schedules`
under faulted reads and writes.

2026-12-23, `wip/fix-fuzz-editors`: the findings of the review of the fuzz targets and the editors, PROJECT_SPEC,
Decisions, 2026-12-23. `check` judges each declaration by itself, asks an input of every function that checked and
generates code for them, over every source of `examples/` and `std/` and eight small programs, mutated, as `lex` and
`parse` are, and over the generator's programs; each cause found is a regression input of `tests/fuzz/targets.rs`. The
parser and grammar findings are cases of `tests/fuzz/grammar.rs`. A forward declaration, R-256, is still `N0019`, and a
body of one expression, R-219, is not supported yet, P6. `N0030` is a second equal function, operator or conversion of
one scope and `N0031` a `const _` without a tag; a name that two declarations bind which are not both functions is
not supported yet, P1a. Both have their golden in `tests/diagnostics/`.

2026-12-23: landed `wip/tree-sitter-loader`: the grammar's loader in `crates/nya_native`, `tree_sitter_parse` and the
parser differential, week 2's "hand parser and tree-sitter agree on generated and mutated input". The disagreements it
found are fixed on the side that broke the spec and listed in PROJECT_SPEC, Decisions, 2026-12-23, with a test each in
`tests/fuzz/grammar.rs`. `r007_parse_differential_accepts_alike_on_generated_and_mutated_source` stays `ci: open`: it
draws from `first_light_case`, which P1a brings.

2026-12-23: landed four answers of the designer, PROJECT_SPEC, Decisions, 2026-12-23: the grammar's loader in
`crates/nya_native`, its code on `wip/tree-sitter-loader`; a core loop's label before its `limit`; `limit` reserved
everywhere, the hand parser refusing it as a name; `print_line`'s own exits at P7. P1a's gate gains three tests, two of
R-284 and one of R-122, and eleven gate tests that named something `limit` are rehashed.

2026-12-23: closed what `./ci` could pass unseen, PROJECT_SPEC, Decisions, "what `./ci` could pass unseen": one parent
commit per run, frozen gates and budgets held to it (`cargo xtask budgets`, new), every inherited variable that steers a
build or a test cleared, `NYA_BIN` from cargo's messages, no step skipped because its tool failed, wall-time skips
relayed (`tests/ci.rs`, new). `check` and `codegen` are fuzzed with the backend, which found functions lowered over the
error type and out of files that did not parse, now `None` from `function_input`; `nya explain` takes a code or `+list`,
and a build in the devenv carries its commit's time.

2026-12-23: landed week 3's `nya develop corpus` and the `speedup_8` clause, `speedup_8` itself unmeasured until an idle
`cargo xtask ci full`. `r001_develop_corpus_writes_the_line_count_in_core_programs_that_check` stays open until
`check.rs` takes P1a's core.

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
2026-12-22: landed `wip/parse-format`, the parser beside the lexer and the formatter, after four reviews. The parser's
codes are `N0003` to `N0006` after `N0002`; `check` parses on the executor with its `syntax` and `format` dumps; the
`parse` target and both benches with budgets measured on the final commit; `format_schedules`, and `parse_schedules`
inside a trace session, so its faulted reads fault; nesting counted per level, 256 of each shape parsing and the 257th
one `N0004`; recovery stopping at the line's end; a misplaced scope line reported once; the tree walk one step per node,
safe on a broken tree; R-262's number spellings; no per-node allocation. `nya format` never refuses a file for its
syntax errors, a statement holding one kept as written; the blank lines a file starts and ends with are kept. Fixity
follows R-257's list as written, `{`, `;` and `}` asked under Questions; R-270's leading word read narrowly and asked
under Questions; R-238's stated-name check left to `std/check` at P5, the parser reporting only `N0001` and `///` above
the scope line, `N0006`; touching form operands, empty list items and `requires` after `limit` reported;
`crates/fuzz/src/generate.rs` replaces the property tests' generator; `fuzz/fuzz_targets/parse.rs` runs in `cargo xtask
fuzz-smoke`. `./ci fast` and `./ci full` pass, the listed gate tests still `ci: open`.

2026-12-22: landed week 3's `fuzz/` package: `fuzz/fuzz_targets/lex.rs` over `fuzz::targets::lex` and `cargo xtask
fuzz-smoke`, which `./ci` now runs; `parse.rs` lands with the `parse` target's body.

2026-12-22, week 2's grammar item, after review: `limit` reserved as R-122 says, its corpus case an `:error` one; a
mark's `@` and first name one token, so `@ name` is an error node as in the parser; `crates/fuzz/build.rs` reads the
CLI pin by hand, `toml` no longer its build-dependency, and reruns only on `grammar.js`, the CLI and `PATH`; the grammar
test runs over a copy under `CARGO_TARGET_TMPDIR`, unlisted beside P1a's r007 gate tests; the 0.27.3 runtime's load
of the generated parser re-measured and recorded in Decisions; 74 corpus cases and 9 highlight assertions pass.

2026-12-22, week 2's grammar item: `editors/tree-sitter-nya/grammar.js` rewritten to R-007, R-122's words its
`reserved` set, its query moved to `editors/nvim/queries/nya/highlights.scm`, a 67-case corpus under `test/corpus/`,
`src/` ignored, `crates/fuzz/build.rs` checking the pinned CLI and generating and compiling `parser.c` behind
`tree_sitter`, and `tests/properties.rs` running the corpus and parsing `examples/`. The loader into `crates/fuzz` and
its summary wait on the first question above, and the lexing gaps and `limit` on the next two; the hand lexer reads
`<$>` as three tokens where R-192 names one run, for the parser item to settle.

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
2026-12-22: landed the Neovim plugin, `editors/nvim/`, on `wip/nvim`, by the designer's decision to start it in P0,
R-402 staying in P4: the filetype, `:Nya parser`, the injection, fold and text object queries, `nya lsp` through
`vim.lsp.config` with format on save, and `:Nya build`, `run`, `test`, `check` and `watch` over the quickfix list. Its
headless test builds the parser from a copy of the grammar in a scratch directory, leaving the checkout alone; over
`wip/tree-sitter`'s grammar and highlight query it prints `PASS 55 checks, 0 failed`, while over master's grammar the
queries name nodes that grammar lacks, so the branch lands after `wip/tree-sitter`. Open: the f-string hole's
injection, under Questions, and the test's place in `./ci`, decided by the designer the same day and applied when the
plugin landed. `cargo xtask lines`: neovim 606 of 1000.
2026-12-22: review fixes on `wip/nvim`: `output` events shown in a run's end message and at each `watch` event,
`:Nya watch` killed when Neovim exits, one injected document per prefixed literal, text objects under
`selection=exclusive`, `capture_select`. The headless test over `wip/tree-sitter`'s grammar prints `PASS 65 checks, 0
failed`; `./ci fast` passes. `cargo xtask lines`: neovim 630 of 1000.
2026-12-22: landed `wip/nvim` with the designer's decision applied: `./ci fast` runs the headless test from P0 as
`step_nvim`, a missing `nvim` a failure, with `NYA_BIN` the debug `nya` it built; `neovim` 0.13.0 joins `[tools]` and
the devenv as nixpkgs' `neovim-unwrapped`. `./ci fast` over the five landed branches ran the step and passed, the
headless test printing `PASS 88 checks, 0 failed`.

2026-12-22: landed P3's gate commit from its seven reviewed branches (IR, lowering, control flow and tail calls;
numerics; text; compile time execution and constants; memory model; layout, literals, initialization and the C ABI;
the harness column): 155 gate tests listed in `tests/requirements.toml` and hashed under `[gate.P3.tests]` and the
later phases' tables, the shared test helpers merged (`line_of` over text or bytes, one `mode_run`, one trap status,
one `platform_real_captured`), one `fuzz::executors::LoweringBug` for every planted-bug path, `./ci` reading a listed
test of a nested part, `tests/backend/ir/opcode.rs`, by its module path. P3's later clauses are split into P5 to P10
by a dated decision; P3's CPU hours and the open clauses are under Questions. `./ci fast` prints `ci: PASS` with every
new fast-tier test `ci: open`; the 30 full-tier ones were run and all fail.
2026-12-22: landed week 2's name interner from `wip/intern`, `crates/harness/src/intern.rs`, its `[stage.intern]` row
and its throughput against a `Mutex<HashMap>`; the names are freed with their interner, and its gate counts interning
only.
2026-12-22: applied the designer's answers to the golden document gaps: every theme but public syntax is written into
the three specs, one Decisions entry per theme, and into `tests/golden/language.md`; the format gained `| ...`, `~ `
patterns, `stdin:`, `files:`, `counts:`, setup fields and blocks and `phase: std`, parsed by `tests/golden.rs`. The 29
public syntax gaps stay under Questions, each with its recommended form and alternatives.
2026-12-22: landed `wip/generate`, the program generator of Week 2, `crates/fuzz/src/generate.rs`: seeded choice
sequences of valid P1a core programs replayed from the sequence alone, its soundness walk and corruption property in
`tests/fuzz/generate.rs` and its `[stage.program_generator]` row; it replaces the parser branch's smaller generator in
the parse and format properties.
2026-12-23: landed `wip/intern`, `wip/parse-format`, `wip/tree-sitter`, `wip/generate` and `wip/nvim` on master as
`d30f613`, `01cafb1`, `138e245`, `53b00fa` and `8b420c5`, each reviewed, its review findings fixed (the grammar's
corpus test narrowed beside the r007 gate tests over one CLI runner, the reducer test ported to the new generator, the
Neovim pin in COMPILER_SPEC, Dependencies), and `./ci fast` passing at each. `./ci full` on `8b420c5`: `ci: FAIL 2`, the
two r016 tests under the shuttle step, which skips only `[package.metadata.ci] shuttle`'s tests of the target it runs;
every other step passed or stayed `ci: open`, the wall-time clauses skipped with other `fence` jobs running.
2026-12-23: landed `wip/chain-loader`, week 4's loader and database, as one commit on master: an import resolves from
its text and its read decides, a missing file the import's `N0007` and any other failure the file's `N0002` with its OS
error; `nya check` parses only through the loader and dumps `tokens`, `syntax`, `format` and `load` from the
database's trees; every tracked function takes `&dyn salsa::Database`, cache hits counted from salsa's `WillExecute`
and `WillBlockOn` events per thread, held trees from the singleton `TreeLedger`; a round's batches go largest file
first, one file per thread, evicting past the LRU after each; the project root is absolute and found once. In
review the declaration's name became a `NameId` of the interner, dropping the `declaration_name_string` temporary,
and the fuzz target became `incremental_edit` with its wrapper, since cargo refuses a binary named `incremental`.
2026-12-23: applied the designer's decision that anonymous structs are structural to the specs, P6's gate and the golden
document; no compiler code, since P6 has not started.
2026-12-23: applied four more answers of the designer, PROJECT_SPEC, Decisions, 2026-12-23: what a field carries is part
of an anonymous struct's identity; a struct a function body builds keeps R-071's key; anonymous structs convert field by
field and never to or from a nominal one; a type with a member named by a reserved word is a language item the compiler
supplies. Two P6 gate tests and four golden cases joined; no compiler code.
2026-12-23: landed `wip/chain-check`, week 4's checker, lowering, `nya build`, `nya run` and hello, as one commit on
master after the `test(p1a)` commit listing the examples' format check case for R-004. Ported onto master's loader:
a declaration's name read through the interner, the checker's codes renumbered to `N0008` to `N0022` after master's
`N0007`, the `language_item` target as `language_item_against` with the hand-written oracle, `FileSystem::rename`
replacing the P4 default. Three review rounds' findings fixed: a value or argument that widens into its place and a
`*mut T` where `*T` is wanted report P2 and P1a; an aggregate `@c_import` reports P8; a codegen failure is a reported
error, exit 3 or 4, counted with the link's; a `main` with a result is `N0021`; signatures hold `NameId`s; a literal
past 128 bits names its place's range; pointer types are named outermost first; the `check` wrapper lets a later
phase's not supported unwind past libFuzzer's hook. `./ci full` passed, the reference, nya-sim and mutants steps
skipped, and ratcheted `[stage.check]` to 14832266; 18 of P0's 21 listed tests pass, open being `r145_runner`, the
golden phase cases and `r378_checklist_passes_over_every_crate`.
2026-12-23: fixed the harness review's findings on `wip/fix-harness`: a job's panic carries its message, location and
stacks to the crash report, so `nya build -compiler_fault codegen` exits 4 with its report at any thread count and a
worker prints nothing of its own; jobs that panic together each keep their stacks, the hook waiting for the locks it
once only tried; the report lists each file read with its xxh3, a short read not among them; `jobs::map` reports the
first phase not supported in item order; `intern_schedules` and `generate_schedules` run inside a trace session, and the
lex, intern, parse, format, load, check and generate schedule tests assert that a standard fault failed a read; a read
outside a session draws no fault; a job spawned outside every session records into none; the virtual clock moves on 1 us
a job; counter totals rise in time order; a stalled watchdog reports no hang, nor one past the last call;
`-compiler_threads` takes at most 255; PROJECT_SPEC, Decisions.
2026-12-23: `SimulatedFileSystem` resolves a relative path against `SIMULATED_CURRENT_DIRECTORY` in every call, `..`
folded lexically, which `golden_document_cases_of_the_phase_pass` waited for, and `tests/diagnostics/` holds its first
17 goldens, `N0001`, `N0003` to `N0013`, `N0015` to `N0017`, `N0019` and `N0020`, each rendering the same with and
without `std/`, which `goldens_report_their_own_code_alone_with_and_without_std` holds. P0's
`r145_runner_reads_every_golden` passes. Three spans moved to where the specs put them: a missing `;` to the empty span
its fix fills, R-141, certain where the line, the block or the file ends there and suggested where the statement goes on
on the same line, an import that does not load to its path literal and a missing return to the closing `}`, both R-143.
A malformed integer stands at its first wrong byte and names it, R-262, a misplaced `limit` is an error at that word,
R-122, and no message, help text among them, names a requirement id, R-140.
2026-12-23: fixed the backend's seven review findings on `wip/fix-backend`, each from a failing test, and what two
reviews of it found: the count of blocks hashed, a test for the relocation count and for a `b1` read from a byte C
wrote, every opcode named in the FastISel rows. The `codegen` bench, over the same input with the new lowering, counts
187348230 instructions against its budget of 183924500, inside the 10% margin. What FastISel still refuses is under
Questions, R-294.

2026-12-23: built P1a's output and exit codes of every command on `wip/p1a-cli-output`, R-336 but the trust section and
R-337: PROJECT_SPEC, Decisions, of the day. `r337_failed_linker_spawn_exits_3` passes with the six P1a tests of the two
requirements that already did; `r336_every_command_...` waits for `nya develop corpus`, on a branch of its own, as
`r001_develop_corpus_...` does; `r336_short_writes_secondary_spans_as_note_lines` waits for directory scopes, R-021, and
R-140's spans in another file. R-001, R-336 and R-337 stay unticked. After review: a failed `cc` is the program's fault
only when the same link fails again alike and a control link of the same files as data succeeds, LLVM failing on a
module is an internal error, the program's standard error stays on standard error under `short` and `human`, the summary
names the code of a lost output, a seeded write fault of `SimulatedConsole` drives the property over every line, and
module names tell `a/b.nl` from `a-b.nl`. After the second review: a signal in the compiler is reported by
`crates/nya_native`'s handler, exit 4, an argument that is not UTF-8 ends in a summary, `-/format` requests no form, and
nya's line after a program's unfinished one starts anew. After the third: a `@c_import` symbol no C library can define
is `N0013` at its mark, R-057, and a link refused over a symbol that is no function, `errno`, exits 1. After the fourth:
a failed link is told by exit codes alone, never by the words the program puts into the linker's, a symbol starting with
`.` is `N0013` too, an error LLVM reports while it emits an object fails the module, and the summary keeps what a
stopped command counted.

2026-12-23: P1a's diagnostic model from `wip/p1a-diagnostic-model`: `render_terminal`, `nya` colouring `human` on a
terminal, R-336's `note:` lines, secondary spans in any file through a table of views for each file, control characters
shown as pictures, underlines by terminal cells, lines past 120 cells cut around their mark, and the `render` fuzz
target; `r140_a_checker_diagnostic_carries_its_model_in_every_form` passes. Of R-140's P1a gate,
`r140_a_secondary_span_in_another_file_is_labelled_in_every_form` waits for R-021's directory scopes, whose error names
the other file by `database::file_id`, and `r140_a_fix_comes_with_its_help_in_every_form` for R-262's fix of `5.`.
