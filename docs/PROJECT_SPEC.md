# nya: the project

How `project-nya` is worked on: the spec conventions, the file layout, the plan, and the dated log of every
decision.

# How to use these documents

The three files are the whole truth of the project until code exists, and after that the truth the code is checked
against. An agent changing a spec reads that file whole, changes it in place and keeps all three consistent. Nothing
about the language, the toolchain, the compiler or the plan lives anywhere else. The design repository, glyphs, where
the specs were written, holds the dated research notes under `notes/`, the measurements under `experiments/` and
`examples/overview.nl`, which shows the language; none of them is a requirement or a file of `project-nya`. A "design
repo: ..." citation marks provenance only, and every number and rule a decision rests on is stated in the specs.

The language and its command are `nya`. Source files end in `.nl`, interface files in `.ni`, configuration
files in `.nc` and serialized data in `.ns`.

- `LANGUAGE_SPEC.md`, how the language and its `nya` command work:
  1. Purpose and principles: what the language is for, what it holds to, what it refuses, and how success is measured.
  2. The language, by area: each area opens with a short lead and examples, then states its requirements.
  3. Toolchain and build: the `nya` command, targets, linking, diagnostics, speed, hot reload and the port table.
  4. Programs and their quality: effects, simulation, tests, fuzzing, benchmarks, shaders and every kind of program.
  5. File kinds, and the language's open questions.
- `COMPILER_SPEC.md`, how the compiler is built: pipeline, data, incremental queries, code generation, hot reload,
  budgets, security, dependencies, how the compiler itself is simulated, fuzzed, traced and benchmarked, the
  requirements of compiler construction, and its open questions.
- `PROJECT_SPEC.md`, how the project is worked on:
  1. These conventions.
  2. File system structure: the layouts of the toolchain repository, a project, `std`, `engine` and `out/`.
  3. Plan: the phases from a minimal language to the ported engine, each with its requirements and exit criteria, and
     Development: trunk-based, conventional commits, no versions before the compiler is finished.
  4. Decisions: the dated log of every decision of all three files, newest last.

Requirement ids are one space across the three files. A section named in one file may live in another; its name is
unique across the three.

Requirements carry ids, `**R-NNN**`. An id is stable forever and never reused. A dropped requirement keeps its id, its
title struck through, `~~...~~`, the reason and what replaced it. `- [x]` marks a requirement this project's compiler
meets, by its own code and tests; `- [ ]` marks it open. A requirement is ticked at the latest phase any of its clauses
needs; Phases lists it where its mechanism lands, and `tests/requirements.toml` tags each test with the phase that
makes it pass. Every requirement starts unticked; a "glyphs prototype" note
names where the old prototype, kept in the design repository's `experiments/glyphs-prototype/`, met it: history only.
New requirements take the next free id. The ids R-068, R-089, R-098, R-099, R-125 to R-129, R-147 to R-149, R-159,
R-169, R-183, R-184, R-295, R-296, R-298, R-299, R-342 to R-344, R-354 to R-369, R-382 to R-389 and R-393 to R-399 were
skipped and are never used.

A change lands in three edits, made together:

1. Edit the requirement text, or add or drop a requirement.
2. Add a dated entry to Decisions: what was decided, who decided it, what it reverses, and what was considered and
   rejected.
3. Update Plan where the change moves work between phases or changes an exit criterion.

Text the designer has not decided is marked: a line starting `Proposed:` under the requirement it would change, saying
what it would change and why. A proposal is never merged into a requirement silently. Deciding it removes the marker,
edits the requirement and adds the decision entry; rejecting it removes the marker and records the rejection in
Decisions.

# File system structure

The layouts below, for the toolchain repository, a nya project, `std` and the output directory, are decided. They follow
what the requirements already fix: `build.nl` at a project's root (R-008), `vendor/` packages named by a dotted first
segment and cloned to `vendor/<host>/<path>` (R-021, R-286), a file a scope (R-026), `out/` for everything generated
(R-017, R-134), and the source files of the architecture and the plan.

The layout is fixed from the first commit, decided 2026-12-19: a new file needs its row in the tree below first, and
`AGENTS.md` points to this map. Every file has one place and one job, no file is named `util`, `misc` or `common`, and
tests mirror the source tree, each `crates/<crate>/src/<part>.rs` but a crate root, `lib.rs`, `main.rs` or a file under
`bin/`, tested by `tests/<crate>/<part>.rs` beside the cross-cutting suites listed; a crate root's items are tested
through the parts that call them, `cli::run` in `tests/cli/commands.rs`, and `crates/nya_native` through its callers:
the LLVM facade through `tests/backend/`, the signal handler through `tests/cli/executable.rs` and the grammar's parser
through `tests/fuzz/grammar.rs`. Unit tests of private items stay in a `#[cfg(test)] mod tests` beside the code; each
`tests/<crate>/` is one integration target, `tests/<crate>/main.rs` holding `mod <part>;`, and the root package sets
`autotests = false` and declares every target, each named for its path: `tests/<name>.rs` is the target `<name>`, and
`tests/<dir>/main.rs` the target `<dir>`, whose test `<function>` in `tests/<dir>/<part>.rs` is `<part>::<function>`; a
listed test's id `tests/<dir>/<part>.rs::<function>` runs as `cargo test --test <dir> -- --exact <part>::<function>`.
Cargo manifests, `lib.rs` and `main.rs` crate roots, lock files, `.gitignore`, `.rustfmt.toml`, `build.rs` and
`fuzz/fuzz_targets/<target>.rs`, one per row of Fuzzing once its body lands, need no row.

## The toolchain repository

The repository is `project-nya`, developed as Plan: Development says.

```
docs/
  TODO.md                   where work stands: the header the gate reads, phase, start date, timebox; its open tasks
  LANGUAGE_SPEC.md          how the language and its nya command work
  COMPILER_SPEC.md          how the compiler is built
  PROJECT_SPEC.md           conventions, layout, plan and every decision; the three are the whole truth
  overview_page.py          writes the overview page from examples/overview.nl and the template beside it, both
  overview_page.template.html  brought with overview.nl before P6
notes/                      dated research notes written here, one directory per <date>-<topic>
skills/nya/SKILL.md         the shipped skill for agents writing nya, its command table generated from the CLI's
                            command table
skills/<name>/SKILL.md      a skill for agents working on this repository, its row in AGENTS.md
AGENTS.md                   commands, each week's passing command, the seed replay rule, the pointer to this layout,
                            gotchas
LICENSE                     the MIT licence of the whole repository
README.md                   the front page, written by the designer only
Cargo.toml                  the workspace of the crates below and xtask, `exclude = ["fuzz"]`, and the root package
                            nya-tests owning tests/ and benches/
devenv.nix                  the development shell: Rust, LLVM, clang, lld and every tool at the pins of Dependencies
devenv.yaml                 the nixpkgs, rust-overlay and devenv revisions devenv.nix builds from
devenv.lock                 the locked inputs of devenv.yaml
.clippy.toml                the disallowed lists of Deterministic simulation with seeds and faults
.gitleaksignore             findings of gitleaks in `vendor/` that are no secrets, each with its reason
.cargo/config.toml          clang driving mold as linker for the compiler's own builds, the xtask alias
xtask/                      every project command, cargo xtask <command>, outside the line budget: ci, the gate, what it
                            calls, bench, budgets, fuzz-smoke, lines, hash, trace, parent, structure and
                            archives; fuzz, commands and coverage; bench builds gungraun-runner into target/
  src/ci.rs                 the gate, Development: `cargo xtask ci fast` before every commit, `cargo xtask ci full` at a
                            finished feature and each gate
  src/change.rs             the change the gate judges: its parent commit, its dated decisions, the budgets it loosens
  src/counts.rs             the instruction counts of cargo xtask bench: counted side by side, kept under target/ by hash
  src/archives.rs           the shipped C archives from vendor/<name>/SOURCE, built, hashed and compared, R-404
  src/lines.rs              the line counter against the budgets of Line budgets, R-378's sources globs
  src/parent.rs             red on the parent: the parent's worktree under target/, vacuous tests and regressions
  src/queue.rs              the slots of cargo xtask ci: how many runs of a user work at once on a machine
  src/trace.rs              traceability through tests/requirements.toml, the test targets and their tiers
  src/fuzz_smoke.rs         cargo xtask fuzz, one wrapper by hand, and fuzz-smoke, every fuzz/fuzz_targets/ wrapper at
                            once, on the pinned nightly, each target with a body wrapped with the features it reaches
  archives.toml             the hash of every prebuilt archive per target, R-404; the archives are built, not checked in
  clippy.toml               the disallowed lists left out, Deterministic simulation with seeds and faults
fuzz/                       the cargo-fuzz package nya-fuzz, outside the workspace: each fuzz_targets/<target>.rs
                            calls fuzz::targets::<target> through a path dependency on crates/fuzz, and a target
                            reaching no backend builds without LLVM
crates/
  harness/src/              what every crate shares
    sim.rs                  Seed, Platform, the FileSystem, Clock, GitRemote, Processes, Environment, LocalSocket,
                            Console and Entropy traits, real and simulated, RealFileSystem the one way to touch files
    trace.rs                per-thread event rings, probes, Chrome trace output
    crash.rs                the crash funnel: one hook, out/crash/compiler/<hash>.json; harness::not_supported
    intern.rs               the sharded interners: NameId with lock-free reads, the hash-consed TypeId pool lock-free
    log.rs                  the leveled logger and counters in the trace rings, R-378
    jobs.rs                 the Executor trait, ThreadExecutor and SimulatedExecutor from week 1, jobs::map
  frontend/src/             source to the checked program and compile time execution
    loader.rs               reading files, the import graph, fetching git imports, R-021, R-024, R-286, R-291
    checkout.rs             writing a fetched tree, `.gitmodules` and the gitlink, refusing unsafe paths, R-292
    syntax.rs               tokens and the flat lossless tree, R-004, R-007
    outline.rs              the declarations of a file of `std/` by name, kind and place, without a tree
    precedence.rs           the group table read from literals, the fold of flat chains, shape families, R-269, R-270
    expand.rs               templates and macro expansion, hygiene, origins, interned expansions, R-268, R-271 to R-274
    summary.rs              a file's declarations and signatures, and a declaration's own copy of its syntax
    interface.rs            .ni interfaces of C and binary libraries, R-086, R-227
    check.rs                types, shapes, exhaustiveness and initialization: the program, the rows of a checked body
    check/types.rs          a type as its id in the pool, its canonical key, its names
    check/signatures.rs     what a declaration's signature reads as, types written in source
    check/operators.rs      the index of operators and conversions and their precedence groups
    check/names.rs          names in a body and in scopes, `let`
    check/places.rs         places, fields and pointers
    check/scopes.rs         imports, directories, names bound twice, cycles
    check/calls.rs          calls and the choice of an overload
    check/control.rs        blocks, statements, labels, `loop` and what each gives its place
    check/dead_arms.rs      the arms of a `switch` over a constant that never run, cut from generated code, R-197
    check/patterns.rs       `switch`: patterns and guards, and its errors
    check/coverage.rs       which value no arm of a `switch` takes and which arms no value reaches, R-046
    check/union_conversions.rs  a value wrapped into the union its place wants, a union widened into another
    check/early_return.rs   the early return of `!` and `?`, and the success a function's end returns
    check/integers.rs       literals, integer types, conversions and operator chains
    check/folding.rs        operators over untyped operands alone, folded on exact numbers, R-261
    check/literals.rs       struct, union and storage literals, field defaults and the `meta` primitives a body calls
    check/slices.rs         a list where a slice is wanted, the constant without a name it is, R-280
    check/tuples.rs         tuples, R-213: the literal, `let` patterns and conversions part by part, R-279
    check/embed.rs          `file.embed`: the bytes the loader read as a slice, and what is refused, R-105
    check/values.rs         a type's zero and default, and a value's bytes, R-117, R-331
    check/vectors.rs        vectors and matrices: their literals, lanes, swizzles and operators, R-045
    check/shaders.rs        `@shader` entries, the `@gpu` marks and what the code an entry reaches may hold, R-091
    check/generics.rs       compile time parameters and the instances of generics
    check/clauses.rs        `requires` clauses: what the entries ask, and those evaluated for each instance, R-082
    check/shapes.rs         shapes: whether a type has the fields, functions and constants one asks for, R-223
    check/input.rs          the lowering's input: shapes, layouts and conversions
    check/dump.rs           `-compiler_dump check`: a signature, a type's layout, a body's rows
    check/show.rs           a constant's value as the literal that gives it, for the dump
    check/tags.rs           tags: the value behind a `#`, and `meta.tag_find`, which reads one, R-073, R-175
    exact.rs                exact literal arithmetic: big integers, rationals, correctly rounded floats, R-262, R-310
    resolve.rs              two-pass overload and return-type resolution, R-186, R-282
    lang.rs                 language items: the `@lang` table, its checks and native implementations, R-401
    layout.rs               type layouts and niches, R-232, R-239, R-254
    constant.rs             constant values and their serialization into read-only data, R-070
    constant_order.rs       the order the program's constants are evaluated in and their cycles, R-070, R-198
    interpret.rs            the compile time interpreter, a register bytecode from CheckedBody over a heap frame
                            stack, tiering up to ORC -O0, and its reference mode, every illegal behaviour checked,
                            R-070, R-345, R-349
    interpret/bytecode.rs   the register bytecode and its compiler
    interpret/scalar.rs     the arithmetic and conversions of one scalar, a fused multiply-add among them, R-042
    interpret/memory.rs     the arena: allocations, registers and frames, and values in canonical form, R-289
    interpret/interning.rs  the walk that interns a constant's value, R-290
    interpret/report.rs     the diagnostics of a failed evaluation and of constants that need themselves
    meta.rs                 reflection, constructed types and the meta primitives, R-160, R-243
    build_loop.rs           build.nl and its message loop, R-260
    diagnostic.rs           diagnostics and the own renderer over a per-file line index, R-140
    database.rs             salsa inputs and queries
    query.rs                the answers of nya query and the server alike: what a name means, its type, uses, R-340
    completion.rs           what may stand at a place, the call around it, an unknown name's scopes, R-438, R-439
    editor.rs               what an editor shows over them: a declaration described, inlay hints, a type and a name as
                            a file writes them with the import they need, R-437 to R-439
    schedule.rs             the project-owned scheduler: the edited files' queries, a changed summary's dependants
    cache.rs                out/cache/: raw-array files, mapped, xxh3-checked, written by rename, R-017
    format.rs               nya format, R-004
  backend/src/              nya IR to machine code
    ir.rs                   nya IR and the IR verifier run in debug and fuzz builds, R-347
    ir/opcode.rs            the opcode table: each opcode's meaning, operands and traps, R-347, R-350
    lower.rs                checked bodies to nya IR: the walk over a body's rows
    lower/places.rs         locals, places and aggregates
    lower/calls.rs          calls; function values from P3
    lower/control.rs        blocks, statements and `loop`
    lower/matching.rs       `switch`, its patterns and guards, R-046, R-212
    lower/scalars.rs        constants, scalar intrinsics and conversions
    lower/vectors.rs        vectors and matrices: lanes through slots, operators column by column, R-045
    lower/program.rs        a checked program's modules, the entry and the trap sites' positions
    lower/shader.rs         a `@shader` entry and what it reaches, for the SPIR-V backend, R-090
    codegen_llvm.rs         every mode: a module per file, `-O2` per file for release, ORC under nya run, ThinLTO
                            units, R-069
    codegen_llvm/c_call.rs  values crossing to and from C, and the function C calls around an exported one, R-058
    codegen_llvm/number.rs  the conversions of R-042 and the fused multiply-add of a target without one
    codegen_llvm/sharing.rs what a build's modules share: the small functions each copies and each function's linkage,
                            R-069
    codegen_llvm/wasm.rs    copies and checked arithmetic without the intrinsics `wasm64`'s FastISel lacks, R-294
    trap_report.rs          the trap report until P7: each trap's record, the default handler's own object, R-121
    debug_info.rs           DWARF and CodeView through DIBuilder, R-162
    codegen_spirv.rs        @shader entries to SPIR-V through rspirv, their bindings and pipelines, R-090 to R-096
    codegen_spirv/regions.rs  the tree of a function's regions and what each branch leaves
    codegen_spirv/words.rs  the module's types, constants, names and decorations
    codegen_spirv/body.rs   resources, stage variables, functions, control flow, memory, calls and builtins
    codegen_spirv/number.rs  arithmetic, compares and conversions
    c_import.rs             @c_import, C signatures classified through clang, R-057, R-303
    bind.rs                 nya bind, C headers to .ni, R-227, R-304
    link.rs                 lld for ELF, COFF and wasm, the none layout's linker script, R-011, R-181, R-285
    package.rs              each target's out/bin/ form: the web page and its loader, the signed apk, R-288
    asm.rs                  asm blocks, @naked functions and @section placement, R-180, R-181, R-241
    hot.rs                  hot reload, compiler side: revisions, the owner-only socket and its token, R-018
    debug_adapter.rs        nya debug: the Debug Adapter Protocol over the agent, record and replay, R-163, R-165
    macro_native.rs         user macro bodies to native code through ORC, the MacroCompiler the driver injects, R-274
  lsp/src/language_server.rs  the LSP, R-005, R-312
  lsp/src/answers.rs          hover, definition and references over `frontend::query`, R-005, R-351
  lsp/src/completion.rs       completion, signature help and the imports of an unknown name, R-438, R-439
  lsp/src/public_names.rs     the index of public names by file, read as requests need it, R-438
  lsp/src/hints.rs            inlay hints and the client's setting for them, R-437
  lsp/src/document.rs         an open document: its text and line index, positions in the negotiated encoding, file
                              URIs, and the overlay a load reads open documents through, R-005
  documentation/src/documentation.rs   nya doc, R-006
  cli/src/
    lib.rs                  `cli::run`, the library `nya`, `nya-sim` and the tests call, Source layout, and
                            `cli::language_server`, `nya lsp`'s entry over an `lsp_server::Connection`, R-005
    commands.rs             every command and Jai-style flag once: parsing, help and completions, R-001, R-178
    bind_command.rs         nya bind's files under vendor/ and its diagnostics, R-227, R-304
    fix_command.rs          nya fix: rounds of certain edits over files held in memory, all written or none, R-141
    format_command.rs       nya format's files: the walk, in place, +check and standard input, R-004
    queries.rs              the query table behind nya query, nya eval, nya doc and nya mcp, R-340, R-351
    runner.rs               the runner per target: qemu-user, qemu-system, Wine, adb, a headless browser, R-287
    bin/nya-sim.rs          the simulation driver, behind the `simulation` feature
  nya/src/main.rs           the nya CLI, R-001, a package of its own that nothing depends on: its build.rs records the
                            commit and the state of the tree, R-010, so a commit or an edit links this alone again
  fuzz/
    src/checkout.rs         the checkout's std/ for tests, benches and fuzz targets: a platform's copy, and the files a
                            program reaches
    src/generate.rs         the seeded choice-sequence generator of valid P1a core programs, replayed from its choices
    src/generate_body.rs    checked bodies written row by row, and seeded programs of them beside their model, R-080
    src/generate_ir.rs      hello's nya IR and a seeded generator of valid IR, behind the `backend` feature
    src/generate_shader.rs  the image example's shaders as nya IR and seeded compute entries, behind it too
    src/generate_header.rs  a seeded generator of C headers for `nya bind`, behind the `backend` feature
    src/model.rs            the generator's own typed model and the C twin clang builds, an oracle outside the checker
    src/differential.rs     the build the differentials compare: an object for tests/c_abi/, a planted lowering bug
    src/evaluate.rs         the reference evaluator of the control forms, as written and in core forms, R-275
    src/executors.rs        the interpreter, its reference mode and LLVM -O0 over one program's calls, a planted
                            lowering bug, R-042, R-347, R-349
    src/oracle.rs           the oracle of tests/oracle/: each probe against its pinned C twin per seed, R-191
    src/fuzz.rs             in-tree mutator over examples/ and std/
    src/kept.rs             the program a fuzz target keeps between inputs, and what fails only after others, R-081
    src/port.rs             the port probes' C twins, built from nyangine at their commit until P3's oracle, R-191
    src/reduce.rs           shrinks a failing case into tests/regressions/
    src/oracle.rs           brute-force oracles outside the checker: P6's exhaustiveness enumerator over generated
                            switches, P2's overload resolver and its generated sets, by return type from P6, and
                            P6's model of std's equal pairs
    src/grammar.rs          behind `tree_sitter`, the grammar's tree as a flat summary and its comparison with the hand
                            parser's, R-007
    src/session.rs          the scripted language server client the fuzz target, the tests and the bench share, R-005
    src/targets.rs          every fuzz target's body, one per row of the table under Fuzzing
  nya_native/               the one crate allowing unsafe code: the safe LLVM facade, C++ shims, clang, signal handler,
                            the tree-sitter grammar's loader behind `tree_sitter`, R-007, OrcTargetProcess mapping and
                            relocating for std/hot until P10, marked temporary
    src/signal.c            behind `signal`, the crash funnel's signal handler, COMPILER_SPEC, Failure modes 9, which
                            hands a fatal signal to the thread that reports it
    src/c_abi.rs c_abi.cpp  C signatures classified by clang into flat tables, behind the `clang` feature, R-303
    src/clang.rs clang.cpp  a C header read by clang into flat tables, behind the `clang` feature, R-304
std/                        the standard library, in nya (see below); no engine module is in it
bindings/                   raw bindings of the shipped C libraries, one each, sdl.ni and a sdl.<arch>-<os>.ni for each
                            target that differs, R-304, written by nya bind and imported by name alone,
                            `scope "sdl"`, R-403, and beside it the C of the header's inline functions,
                            sdl.inline.c, R-304
engine/                     the engine, in nya, shipped along with the language beside std/ and not in it
  <module>/                 one file or directory per module, as in std/, imported as `scope "engine/window"`, R-021;
                            the section `engine` below lists them
games/
  gnyame/                   the game written anew in nya, a directory with build.nl, its tests ported beside it
editors/                    editor support
  tree-sitter-nya/          the grammar, R-007
    test/corpus/            the `tree-sitter test` corpus, one file per family of constructs
    test/highlight/         `tree-sitter test`'s highlight assertions over the one query of R-402
  nvim/                     the Neovim plugin with all language support, loaded from the checkout, R-402
    queries/nya/            the grammar's highlight, injection, fold and text object queries, the one copy, R-402
    plugin/nya.lua          loads the plugin once from the runtime path
    lua/nya/                the filetype, `:Nya parser` and the `:Nya` commands with the quickfix list, init.lua;
                            `nya lsp` and format on save, lsp.lua; the text objects, textobjects.lua
    parser/                 nya.so, written by `:Nya parser`, ignored
    test/                   the headless test, run.lua, with its stand-in language server and fixtures
vendor/                     the headers, stubs and libraries nya ships to every host, R-011, R-013
  <name>/SOURCE             each set's upstream version and licence, checked by the tests, R-302
  musl/ mingw-w64/          C headers for static linux and for windows
  glibc/                    glibc's headers and the symbol database stubs are written from, for dynamic linux, R-011
  bionic/                   bionic's headers and the NDK's library stubs of the pinned API level, for android, R-300
  compiler-rt/              the builtins' source, compiled per target by the embedded clang, R-305
  box2d/ box3d/ curl/ mbedtls/ sdl/ sdl_image/ sdl_mixer/ sdl_ttf/ sqlcipher/ sqlean/ sqlite_vec/ ufbx/ lua/ luajit/
  raylib/ monocypher/ libtomcrypt/ libtommath/ lz4/   the shipped C libraries' pinned sources, with what their own
                            build would generate, R-403, R-404
tests/
  harness/ frontend/ backend/ lsp/ documentation/ cli/ fuzz/   one <part>.rs per source file of that crate, and main.rs
  backend/ir/rows.rs        every row that computes a value, run natively and compared with the exact result
  backend/ir/stream.rs      the bytes the IR hash reads, decoded back into their one function, and the dump's text
  backend/codegen_spirv/run.c  runs a shader through SDL's GPU API without a window, on lavapipe, R-406
  device.rs                 builds run.c and runs it on lavapipe, included by backend/ and shaders.rs, no target
  frontend/std_sources.rs   std's sources lexed, their items, operators, conversions and groups held to the specs
  cli/executable.rs         the part of crates/nya/src/main.rs: the nya executable through NYA_BIN, the full tier
  determinism.rs            one seed, one event sequence
  determinism/cycle.expected  R-198's cycle diagnostic, rendered human, blessed by NYA_BLESS=1 as diagnostics/ are
  editors.rs                the Neovim plugin through `nvim --headless` over the checkout, R-402
  incremental.rs            the query-counter invariant of R-381
  session.rs                the editor sessions of R-003's, R-381's, R-071's, R-175's and R-370's tests, included by
                            incremental.rs, simulation/ and frontend/, no target
  properties.rs             parse, print, format and grammar agreement; the canonical encoding, R-289
  diagnostics/              one .nl, or .h for a code of `nya bind`, and one .expected per code, N0001 on, a
                            .read_fails for a failing read, R-145
  diagnostics.rs
  golden/language.md        the golden document: every feature and use case of nya as cases, each its files and its
                            expected outcome, in LANGUAGE_SPEC's order, Decisions, 2026-12-22, the golden document
  golden.rs                 its runner: the cases of TODO.md's phase and earlier run and compare, later ones counted
  checklist.rs              R-378: every stage has its layout asserts, bench, tests, fuzz target, spans, log, view
  lines.rs                  line_of, a needle's line in a test program, included by frontend/ and backend/, no target
  requirements.toml         each R-id to the tests that hold it; a tick is valid only when they all pass
  semantics/                one fixture per illegal behaviour, run under the interpreter's reference mode
  examples.rs               every program in examples/ builds and gives its expected output
  regressions/              reduced failures, <seed>.nl with its expected output <seed>.expected
  shipped/                  programs over the shipped C libraries, <name>.nl and what it prints, <name>.expected, built
                            and run through NYA_BIN, R-403, R-404, the full tier
  simulation/               seeded whole-compiler scenarios: edits racing builds, cancelled requests, faults
    main.rs eio.rs          the target with each stage's schedule test, and failing reads, R-380
    session.rs              simulated editor sessions against a fresh database and `nya check`, R-081, R-381
    hot.rs                  the simulated `nya watch` session suite, a fixture per rule of R-018 and R-352
  oracle/build.nl           runs the C nyangine's tests and headless gnyame in their own repository, compares seeds
  oracle/pins.nc            the C nyangine commit each ported file was ported from, built in a worktree, R-191; written
                            by whoever ports the file, one plain literal an entry, since the Rust harness reads it too
  oracle/seeds.ns           gnyame's simulation seeds plus the generated ones the oracle compares
  targets.rs                every example per target through its runner, the cross-target differential, R-012, R-287
  shaders.rs                every example shader through spirv-val, naga, SPIRV-Cross and SDL's GPU API, R-406, CPU
                            against GPU, and a trapping compute shader whose error buffer, read back through SDL,
                            holds the kind, site and lane, R-091, R-121, R-094, R-095
  c_abi/                    seeded signatures called from nya into clang-built C and back, per target, R-057, R-303,
                            classifier.rs, clang's classification of generated signatures against the declarations it
                            writes itself, and c_call.rs, generated IR calling C and called by it
  bind/                     nya bind over the headers of every shipped library, every offset checked by clang and the
                            output equal to bindings/, R-304, R-403; from the binder's landing the
                            headers of SDL3, ufbx and Box3D in bind/<library>/, which backend/bind.rs proves
  shipped/                  one program per shipped library and target, linked and run, two builds of each archive
                            compared, R-403, R-404
benches/                    harness = false benchmarks, one per pipeline stage and per budget row of R-014
  budgets.toml              the budgets per stage and component, the path map, the baseline, the reference machine,
                            each gate's CPU hours, the frozen gate tests' hashes, the mutation survivor budgets and
                            the tool versions, schema in Development; a regression fails cargo xtask ci
  compile_frontend.rs       every stage row's bench until the stage gets its own file, and the harness, driver and
                            generator rows' benches, with divan, from week 1
  compile_frontend_ir.rs    the same functions under gungraun, the instruction-count gate, from week 1
  inputs.rs                 every bench's input as one function, which both bench files and tests/checklist.rs call
  hot_reload.rs             benches/hot_reload of R-016: a real nya watch session's rebuild, save to pending and pending
                            to swap, with divan and `-wall`, from P4, the row `[bench.hot_reload]`
  hot_reload_ir.rs          the simulated session under gungraun, the row's instruction-count gate, from P4
  watch_session.rs          the real nya watch session with an editor beside it, which hot_reload.rs and
                            tests/backend/hot.rs call
  runtime_release.rs        benches/runtime_release of R-069: nya programs beside their C twins under callgrind, at
                            `-O0` and `-O2`, printing one table each, whose ratios have no budget
  runtime_release/          one directory per pair, main.nl and main.c alike line by line, files/ with a second file
examples/                   programs that exercise the language: one file, or a directory with build.nl from P5
  hello/main.nl             the first golden program, and main.expected its output
  first_light/              the P1a gate in core forms, rewritten with `if` and `for` for P1b: about 300 lines
    main.nl main.c          the program, its expected output main.expected beside it, and its C twin
  algebraic/                the P6 gate: the part of overview.nl that P6's features cover
  overview.nl               the whole language in one program, type checked from P10, shaders included; brought from
                            the design repository with the overview page's generator before P6
```

## A nya project

```
build.nl                    the build metaprogram: executables, grants, options, the message loop, R-008, R-260; a
                            project without one is built by std/build/default.nl, R-440
src/
  main.nl                   scope main; the executable's root
  simulation/               a directory is a scope of its files, R-021; index.nl names it where present
    index.nl
    world.nl
  render.nl
assets/
  square.nc                 configuration a person edits, embedded or loaded and reloaded, R-105, R-410, R-412
  level.ns                  data a program wrote, R-408
.gitmodules                 one submodule per package under vendor/ inside a git repository, written by nya, R-286
vendor/
  github.com/lsck0/noise/   a package: a git repository, vendor/<host>/<path>, R-021, R-286
  steam_api_flat.ni         a binding `nya bind` wrote from the developer's own C headers, R-227, R-405
out/                        generated; never committed
```

Tests and benchmarks are `#test` and `#bench` functions in any file, R-009, so a project needs no `tests/` directory;
one is a convention for tests that span modules. An executable's root is whatever `build.nl` names.

## `std`

`std` holds the language modules and nyangine's components, one row per module of The standard library, grouped by
kind, one file or directory per module, its prelude in one file. `base` is split into the modules that table names.

```
std/
  core.nl                   the prelude, R-258: groups, control templates, `void`, `noreturn`, Array, Slice, ranges,
                            Option, `OneOf`, `f`, `|>`, `widen`, the shapes, `Plain` among them, R-331; the `@lang`
                            items, R-401
  build.nl                  the Builder and the messages, R-008, R-260; build/index.nl from P5, beside
                            build/default.nl, which builds a directory without a `build.nl`, R-440
  meta.nl                   reflection and compile time, every primitive an `@intrinsic`, R-160, R-243, R-247
  types.nl                  the tower, R-375; `types.subtype` and `types.converts`, the relations `widen` applies, R-279
  os/                       system calls per target, R-012
  file/ net/ clock/ entropy/ thread/ process/      the platform modules, R-130
  web/                                             the DOM and page storage on wasm64-web, R-130, R-285
  jit/ mmio/                                       platform modules for JIT code and device memory, R-181, R-182
  terminal/ cpu/                                   cpu holds the target's features and cache line, R-232
  gpu/                                             shader builtins; the one library whose marks the compiler owns, R-092
  context/ atomic/ error/ convert/ io/ hot/        the language's own modules; hot is the program's reload agent
  resource/                                        the `#resource.Release` tag the leak checker keys on, R-318
  live/                                            what the program holds open, `context.live`, R-432
  start/ environment/                              how a program starts and ends, and what it was started with, R-200
  c/                                               what a call into C needs beside its declarations
  keyed/ wire/                                     a value for each value of an enum, R-177; integers and bytes in a
                                                   slice, R-431
  index/ share/                                    `Index(T)` into data-oriented storage; how the holders of a bounded
                                                   table share it, a full one giving up the oldest entry of whoever
                                                   holds most
  allocation/ heap/                                who holds how much memory; the freeing allocator, R-318
  handle/ schedule/ job/                           handles into arenas, R-187; the thread schedule, R-314; the pool
  list/ map/ set/ slice/ hash/ random/ bits/       DynamicArray and Fixed, Map and Set, slice algorithms and sorting,
                                                   hashing, generators, BitSlice
  persistent/                                      structure-sharing List, Vector, Map and Set, R-392
  arena/ memory/ text/ time/ container/ math/      nyangine's std components, ported
  color/ rect/ xml/                                colours, rectangles, `xml"..."`, R-195
  geometry/                                        shapes, spatial indices, splines, tiles and height fields
  encoding/ path/ qr/ uuid/ version/ validate/     base64 and hexadecimal, paths as text, QR codes, UUIDs, versions, and
                                                   what a field's value has to keep to
  serde/                                           JSON, `.ns` and the `.nc` evaluator, R-177, R-408 to R-411,
                                                   R-430, R-431
  console/                                         commands and variables of a running program, and values followed as
                                                   they change, those of R-432 among them
  platform/ crypto/ permission/ trace/ crash/
  nn/ template/ mcp/ control/
  html/ sql/ shell/ url/                           injection-safe text, R-172
  cli/ flags/ config/                              command lines, R-178; feature flags, R-204; predicated config,
                                                   watched `.nc` files, R-412
  workflow/                                        durable workflows over db, retried by attempts, R-224
  http/ db/                                        of nyangine's core, ported, P11
  orm/ accounts/                                   structs as database models, R-174; accounts and sessions
  debug/                    `debug.print`, R-161, from P10
  check/                    library checks, R-246
  sim/                      `sim.platform`, its faults `sim.Fault`, `sim.record`, `sim.replay_crossings` and
                            `sim.replay`, R-224, R-264, R-339
  fuzz/                     coverage-guided fuzzing over SanitizerCoverage, R-166
  test/                     `#test`, properties, `testing.contract`, `testing.boundary`, `testing.Source`, mutants,
                            R-166, R-320
  iter/ registry/ profile/ log/ bench/
```

`std/core.nl` stays one file and splits into `std/core/` (`index`, `control`, `precedence`, `array`, `format`) only
past about 3k lines. A module listed as a directory starts as one file, as week 4's `std/io.nl` does, and becomes the
directory when it splits. `std/list` holds the arrays, `DynamicArray` and `Fixed`, which `T[]` names without an import;
`std/container` holds the other containers ported from nyangine, queues, rings and pools. `std/job` is the thread pool
and `std/workflow` the durable workflows, two names that never differ by one letter.
A directory has one row for the purpose its files share, never a row per file, and a row may stand before its module
lands.

## `engine`

The engine's modules, one row as in `std` for each or for a few of one kind. A module is one file, or a directory whose
`index.nl` holds what a program imports, or a file beside a directory of its name, `gpu.nl` beside `gpu/`, which then
holds the module's parts.

```
engine/
  app/ event/                                      the phases of a program and its loop, `app.run`; what happened
  window/ input/                                   windows over SDL; actions, keys and gamepads
  gpu/                                             the device, its resources, pipelines and frames over SDL's GPU API,
                                                   and where compute shaders say that they trapped, R-091, R-406
  render2d/                                        shapes, images, sprites, text and light in the plane, and the shipped
                                                   fonts with their licences
  render3d/                                        scenes: meshes, foliage, water, smoke, decals and sky under one sun
  look/ clip/ skeleton/                            what an entity looks like; sprite animation; poses and rigs
  asset/                                           images, meshes, fonts and data named by constants, and packs
  audio/ synth/                                    voices, buses, effects and what walls do; sounds from numbers
  tween/                                           values moved to a target over time, their easing and pace
  world/ terrain/ field/                           entities as rows of the program's own struct; ground made from noise;
                                                   wind, waves and weather
  physics/                                         bodies in the plane over Box2D and in space over Box3D
  nav/ behaviour/                                  ways and how to follow them; how agents decide
  rules/ gameplay/                                 dice, loot, stats and money; health, abilities, items and shots
  dialogue/ speaker/ story/                        conversations as checked graphs, who speaks and how; quests,
                                                   cutscenes, achievements and hints
  ui/                                              the interface, in calls that run every frame, and its themes
    desktop/ game/                                 the parts of tools; the parts of a game's screen
  save/ settings/ undo/                            what a program keeps between runs and how two states differ; what the
                                                   person chose; what an editor takes back
  net/ replicate/ coedit/                          how friends join; one world for many players; editing together
  rewind/                                          a world's past, restored and run again from its inputs
  sealed/ shown/                                   contexts that must not allocate; how the engine's values show in a
                                                   running program, R-432
```

## `out/`

```
out/
  cache/                    machine code by IR hash and constants by input hashes, R-017
    macros/                 macro native code by code key: the IR hash of everything the macro reaches, host,
                            target and compiler version; an expansion by that code key plus its input hash, R-274
    symbols.index           the append-only map from stable symbol to call table slot, R-019, R-025
  bin/                      executables and libraries; an .apk on android, index.html, .js and .wasm on web, R-288; the
                            licences of what each links, R-404
  keys/                     the generated android debug key, R-288
  gen/                      data a build's message loop writes, never an input, R-260
  doc/                      nya doc's HTML, R-006
  profile/                  Perfetto traces and flame graphs, R-134
  trace.json                the compiler's own trace with -compiler_trace
  hot/                      the hot reload and control socket, owner-only, and the token beside it, R-018
  database/                 the warm database socket of `nya query` and `nya mcp`, owner-only, R-351, R-353
  crash/compiler/           the compiler's crash reports by hash
  crash/program/            a program's crash reports by hash
  corpus/                   generated corpora for benchmarks
  sim/                      seeds and replays of failed simulations
```

`project-nya` is the one repository of the language, `std` and the engine. The engine ships along with the language,
beside `std` and not in it, its modules under `engine/<module>`. The port lands here, each module written anew in nya,
those of the std side under `std/`, The standard library, the engine's under `engine/`, gnyame under `games/`, while the
C nyangine keeps shipping from its own repository and build, which `tests/oracle/` runs as the oracle, until its last
module is ported.

# Plan

The plan builds a new compiler in a new repository, `project-nya`, grows the language in phases, and ports nyangine onto
it from the bottom of its module order up. The harness comes first, so every later phase is tested, traced and measured
by the same machinery. Each phase ends at an exit gate written as a test. A phase is done when its gate passes
`cargo xtask ci full`.

## Starting point

### What exists

The glyphs repository holds a prototype compiler, `nya`, in one Rust crate of 2211 lines in eight files under `src/`:
`syntax.rs`, `check.rs`, `codegen.rs`, `database.rs`, `format.rs`, `documentation.rs`, `language_server.rs` and
`main.rs`. Hello world compiles through Cranelift into one object that the system `cc` links. The parser builds a
pointer tree with a `String` per name and a `Box` per node. Salsa has two queries, `file_parse` and one whole-program
`program_check`. Five integration tests pass under `cargo test`; there are no unit tests, seeds, traces, fuzzers or
benchmarks. `std/` holds `io` and `libc`, `examples/` holds `hello` and `overview.nl`, and `tree-sitter-nya/` holds a
grammar with highlight queries. Eleven requirements were ticked against this prototype. The prototype now sits in
the design repository under `experiments/glyphs-prototype/`, beside the measurements of `experiments/`, and the
design repository's `docs/` holds the three spec files and the overview page's generator, `notes/` the dated research
notes. None of it is in `project-nya` but what the starter bundle carries.

nyangine, at `/home/luca/projects/nyangine`, commit `44517b577` of 2026-12-18, is the engine to port. It is C2Y built
with clang and rendered through SDL3's GPU API, with its build tool written in C and driven by `./build`. Every count
below is one method: the lines of the `.c` and `.h` files tracked at that commit.

| part                                        | lines of `.c` and `.h` |
| :------------------------------------------ | ---------------------: |
| engine modules, `std` to `editor`           |                361 700 |
| `nyangine-build`, the build tool            |                 42 335 |
| `nyangine-pp`, the preprocessor passes      |                 16 178 |
| `src/genyarated/`, written by the passes    |                 26 096 |
| `src/main.c`, entry point and reload host   |                    617 |
| gnyame, with 9 804 of its own generated lines and its 9 091 lines of tests | 54 177 |
| engine tests under `tests/`, 991 files      |                255 797 |
| benchmarks under `bench/`                   |                 50 060 |
| examples other than gnyame                  |                 90 136 |

The engine is in phase 2 of its own six-phase roadmap, with 59 open 1.0 blockers in its `TODO.md`. Its module order
is `std < core < renderer < ui < lib < app < plugins < debug < editor`, one row each in `src/nyangine-pp/modules.h`. No
module reaches into one above it, so the port can replace the engine from the bottom without a cycle.

### What is reused

The new repository starts from the starter bundle, the design repository's `handoff/`, which its `make.sh <target>`
copies into an empty directory with the three specs under `docs/` and makes a git repository. Nothing else is copied,
and the agent never reads the design repository. The bundle holds:

- `docs/LANGUAGE_SPEC.md`, `docs/COMPILER_SPEC.md` and `docs/PROJECT_SPEC.md`, the only design documents.
- `AGENTS.md`.
- `editors/tree-sitter-nya/`: the prototype's `grammar.js`, `queries/highlights.scm` and `tree-sitter.json`, sources
  only. Week 2 brings the grammar to the first line and `;` everywhere, and it becomes the parser's differential oracle,
  R-007.
- `examples/hello/main.nl`, opening with `scope main;` and printing through `io.println`, and `main.expected`,
  `hello, world` and a newline: the first golden program.
- `tests/examples.rs`: the prototype's five golden tests as a reference, which week 4 rewrote over the new CLI and
  declared as a target, building each example from a copy under `target/examples`. They showed hello's output, `nya
  format +check` finding no difference over `std/` and `examples/`, `nya doc` writing a page, tree-sitter parsing
  every file, and `check` naming `file:line:column`; the rewrite holds the first two and the last, while `nya doc`,
  R-006, waits for P2, which brings the command, and tree-sitter's parse, R-007, for P1a's parser differential, which
  parses every file against the grammar, each written with its phase.

The prototype's CLI shape, salsa wiring and language server glue are not available; the requirements state what the
new files must do. `examples/overview.nl`, with the overview page's generator and its template, stays in the design
repository until the designer brings it, before P6: the whole language in one program, kept in step with
`LANGUAGE_SPEC.md`, whose part through P6 is `examples/algebraic/`, P6's gate, and which type checks whole at P10,
shaders included. Nothing before P6 reads it.

### What is not reused

- The pointer tree parser: the new tree is flat and lossless, Zig's layout.
- The monolithic `program_check`: the checker is per-declaration queries from the start.
- The directory-as-module rule and `scope "path"` without a first line: every file opens with `scope name;`.
- The lowercase `string` type: the text type is `String`, R-106.
- Linking through the system `cc`: it stays only until P8 and is marked temporary in code.
- nyangine's C: no file of the engine, gnyame, `nyangine-pp` or `vendor/` is copied or linked. The port writes each
  module anew, and the C nyangine runs only from its own repository, as the oracle, R-191.
- The five integration tests: their properties return as seeded property and golden tests.
- The Cranelift backend: LLVM is the only CPU backend, R-069; SPIR-V is the shader backend, R-090.

Every requirement starts unticked in the new repository, since none is met by its compiler yet. The eleven ticks are
kept in the glyphs history.

The compiler is written in Rust, as the prototype is, with salsa, LLVM and lld, as a workspace of crates, Source layout:
`harness`, `frontend`, `backend`, `lsp`, `documentation`, `cli` and `fuzz`, with `crates/nya_native` beside them for the
C++ shims, the signal handlers and the tree-sitter grammar's loader, the only crate allowed `unsafe`.

## Phases

| phase | goal | requirements closed | harness added | exit gate | main risk |
| :---- | :--- | :------------------ | :------------ | :-------- | :-------- |
| P0 | harness over hello | R-010 (`nya version`'s commit and dirty flag), R-145 (runner), R-337 (declared commands), R-378, R-401 (the item table, `void`, `noreturn`, `string` and native literal conversion into the scalars), R-044 (part, integer `T.(x)`), R-057 (part, scalar `@c_import`), R-106 (part, the literal and its layout) | seeds, xoshiro256** generator, `FileSystem` and `Clock` traits with simulated faults, the `Executor` trait with `ThreadExecutor` and the seeded `SimulatedExecutor`, trace rings, the harness logger and counters, R-378, crash funnel, golden diagnostics coded `N`, bench runner with `divan` and `gungraun` instruction counts and budgets and the reference machine in `benches/budgets.toml`, `cargo xtask lines` with the line budgets in `benches/budgets.toml`, in-tree byte fuzzer, reducer, one grep-able line per `cargo xtask ci` failure, the two modes of `cargo xtask ci`, `fast` before every commit and `full` in release, the `cargo xtask ci` checks of Development: frozen gate tests, red on the parent, traceability through `tests/requirements.toml`, a gate naming no harness item of a later phase, and the timebox's days remaining from `TODO.md`, the R-378 checklist test over `crates/` | `nya build examples/hello/main.nl` at `-compiler_threads` 1, 2 and the host's count writes byte-identical executables, and `nya run examples/hello/main.nl` prints `hello, world` at each; `tests/determinism.rs` gives identical trace event sequences for 1000 seeds, and a job graph run under the `SimulatedExecutor` gives one result under 100 schedule seeds; 1M inputs of the in-tree mutator never panic or hang, each under 1 s wall; `benches/compile_frontend_ir` fails a 10% regression on instruction counts through `cargo xtask bench --check`, wall time reported beside them on the reference machine; the R-378 checklist passes over every crate, the harness, the driver and the generator as infrastructure rows; `budgets.toml` names the reference machine, P0's 2 CPU hours and the tool versions | the devenv's LLVM, built from source, is slow on a cold cache |
| P1a | the core alone: structs, functions, calls, `switch`, `loop`, places, C calls, through LLVM | R-015 (parsing and code generation in parallel), R-001 (part), R-002 (ahead of time), R-004, R-007 (but `.nc` and `.ns` files), R-021 (part), R-022, R-025 (but vendor paths), R-026 to R-028, R-030 (but 128-bit, `and`, `or`, `not`, `Equatable`, `Hashable` and vectors), R-044 (integer `T.(_)`, rest), R-047, R-050 (but functions as run time values, P3), R-057 (part), R-113 (but indexed elements), R-121 (part: the run time `overflow` and `division` checks, a trap per check site, and the default handler's trap line and status 101), R-122, R-140 (part, the model and its forms: severity, code, message, labelled primary and secondary spans in any file, notes and help, the human, short and JSON forms with every span's fields, colour on a terminal), R-198 (part), R-210 (part), R-211 (union variants in `switch`), R-221 (`<` and `>`), R-238 (first line), R-262 (`f32` and `f64` known to the checker for float literals alone), R-102 (part: `.{ x = 1, y = 2 }` naming every field where a struct is expected, and `T.{ x = 1, y = 2 }`), R-118 (part: `.idle` and `.counted(25)` where a union is expected), R-267 (part), R-283 (the pointer read), R-284, R-294 (but the `none` rows, P5), R-315, R-326 (but a callee that is a function value, P3), R-336 (but the trust section), R-337 (rest), R-346 (typed model, C twin), R-247 (`meta.element`) | parser differential against tree-sitter, program generator over the core with its own typed model and a C twin that clang builds, an oracle that never reads the checker, a standing planted-bug test of that differential, corpus generator, `tests/c_abi/`'s seeded differential over scalar C signatures, R-057, R-303, a CI check finding `inkwell` and `llvm_sys` only in `crates/nya_native`, a fixture adding a `std/core` operator with no grammar change, R-007, `hello` compiled for every row of the target table but the three `none` ones, P5, from week 5, P1a's first week, `benches/compile_cold` from week 5, P1a's first week, on a generated corpus, reporting lines/s per core for LLVM alone and FastISel fallbacks per thousand functions on `x86_64` and `aarch64`, R-294, and the ORC measurement of 2026-12-22, edit to swap 0.15 to 0.39 ms per function, repeated on nya's own lowering with FastISel fallbacks counted, beside it lld's link of the 1M corpus with DWARF, only extrapolated so far, a golden test of evaluation order writing through `@c_import` `write` until `context.output` exists, then through it, a backend test that no emitted `nsw`, `nuw`, `exact`, `inbounds` or `noundef` lacks a nya check before it in its block | `examples/first_light/`, written in core forms, builds and runs, and its output equals its C twin byte for byte; the generator's model and C twin agree with the nya build on 10k `first_light`-shaped seeds, R-346, and each of two planted lowering bugs, a signed `<` lowered as an unsigned compare and an unsigned subtraction checked with the signed overflow flag, is found within 5 s; every command prints versioned JSON lines ending in one `summary` event under `-format json`, R-336, and exits 0 to 4 by its outcome, R-337; the order golden test records R-326's order, and P3's interpreter is held to it; every generated program of 10k seeds formats idempotently; the scalar C ABI differential agrees with clang-built C both ways; `nya` links LLVM 23.1.7 under the version rule of Dependencies, R-069, and a `cargo build` of `nya` with LLVM unchanged stays under 60 s cold and 2 s for a one-crate edit on the reference machine; `hello` compiles, without running, to an object for every target row but the three `none` ones, P5, in CI, linked for each from P8; the ORC path's per-function latency on nya's lowering is recorded as a dated measurement confirming R-016's 8 ms before P4 depends on it, with lld's DWARF link time of the 1M corpus and IR instructions per source line; a `debug` build of `first_light` counts zero FastISel fallbacks | the subset grows into P2 before the harness covers it; LLVM in the build from week 4 slows `nya`'s own build |
| P1b | templates, a scope's own among them, and the prelude: `if`, `while`, `for`, `and`, `or`, arrays, slices, ranges | R-034 (part), R-051 (part), R-059 (ranges, slices), R-067 (part), R-101, R-030 (`and`, `or`, `not`), R-113 (indexed elements), R-121 (the run time `bounds` check), R-185 (part), R-191 (the first probe), R-192 (the templates a scope sees), R-211 (part), R-221 (indexing and type postfixes), R-230 (but the tuple binding), R-257, R-268 (but the `requires` of prelude operators and `defer` in a block operand, P5, and `?` and `!` in a block operand, P6), R-269 (`std/core`'s groups), R-270 (matching a form, its reserved words), R-271 (but a `break` through a template's `defer` and the `std/check` warning on a lazy operand spliced twice, P5), R-273 (origins), R-275 (but `unroll for`, P5, and the `defer` of `for`, P6), R-267 (a `quote` as a template's body), R-198 (a template that needs itself), R-276 (guards but the coverage check), R-277 (but `T[]`, `T[_]`, the uninitialized trap, the index check under `checks = .off` and `_` as an index), R-278, R-280 (`meta.storage_literal`), R-401 (`option`, `slice`, `literal_struct`; each other item with its feature) | fold fuzz target against precedence climbing, hygiene fuzz target, template expansion differential, the first port probe, R-191 | `first_light` rewritten with `if`, `while` and `for` over `Slice(*Reading)` gives the same output; 10k generated programs fold as precedence climbing does; one real nyangine file's pure leaf, the generator core of `math/math_random.c`, its state step and integer draws, ported by R-190's table as `std/random`'s `random.Nyangine`, gives its C twin's output for 100 seeds; `benches/compile_body` over a corpus with one template use per three lines reports `body_check` time per expanded node, the number P2 gates, R-271, and `for` apart, the number P6 holds the `defer` of R-194 against; `let x := xs[i]` copies the element and `&mut xs[i]` is a pointer into the buffer, R-278 | the template engine, hygiene, generics and `Option` all land before the checker core |
| P2 | checker core: parameter overloads, operators, defaults, attachment, prelude | R-015 (body checks in parallel), R-003, R-005, R-006, R-014 (frontend), R-021 (a path under the toolchain's `engine/`), R-024, R-031 (but floats), R-033 (but shape membership and field defaults), R-044 (rest but floats), R-063, R-115, R-116 (but the shifts and floats), R-124, R-140 (rest but `nya explain`'s texts), R-141 (but floats), R-001 (`fix`), R-142, R-144, R-145 (every code), R-146, R-437, R-438, R-439, R-185 (rest but floats and the struct-of-arrays receiver), R-186 (parameters), R-210 (overloads), R-192 (rest), R-222, R-247 (but the `meta` primitives), R-249, R-258 (but `f"..."`, `\|>`, `!`, `?` and `Result`), R-261 (but floats), R-269 (import rules), R-270 (rest), R-272 (diagnostics), R-276 (let-chains), R-279 (but `requires`, tuples and anonymous structs), R-282 (parameters, but floats), R-283 (rest), R-309, R-313 (but untyped literals), R-340 (`type`, `definition`, `references`, `symbols`), R-346 (resolver), R-351 (part), R-380, R-381, R-401 (native `widen`, `types.converts`, `types.subtype`), R-081 (`nya check` against the replayed session), R-198 (the cycle diagnostic under schedule seeds) | metamorphic declaration shuffle, query execution counters, LSP session simulation, a brute-force overload resolver enumerating every assignment of candidates over generated expressions of up to 8 nodes, widening, literal classes and the conversion tier included, with a golden fixture per resolution niche of R-282, kept from here on as the `overload` fuzz target, the one-mutation diagnostics suite of R-309, the generated test of `nya check` against a replayed LSP session per seed, R-081, a CI check finding salsa's macros only in `crates/frontend/src/database.rs`, salsa's `shuttle` feature under `--cfg shuttle` for readers on clones, R-003, `cargo-mutants` in `cargo xtask ci full` over the checker and resolver | parameter overload fixtures pass; the brute-force resolver and the two-pass one agree on "one solution, its choice" or "error" for 100k seeds; the mutation suite runs on 10k seeds and reports its rate against `benches/budgets.toml`; the checker's and resolver's surviving mutant share is recorded there as their budget; every diagnostic of the golden suite carries byte spans with text, `certain` or `suggested` edits and its `source` under `-format json`, R-141, R-309; `nya query` answers `type`, `definition`, `references` and `symbols` in the simulated session suite, R-340; `nya check` and the replayed server agree on every seed; 10k shuffled seeds resolve alike; 10k LSP session seeds equal a fresh database, and in them every body edit executes `body_check` and `function_code` once each and `declaration_signature` never, R-381; each known cascade gives one diagnostic, R-380, and a duplicate declaration one naming both, R-186; a golden cycle diagnostic is identical under 100 schedule seeds, R-198; the frontend, R-014's stages, runs over 1M generated lines under 1 s on one core, held to instruction counts, its wall time on the reference machine, and the body check, templates expanded at P1b's corpus mix, under 0.7 s | result-type sets over untyped literals and widening grow past the frontend budget on long chains |
| P3 | nya IR complete, interpreter, all data, `release` as `-O2` per file | R-069 (`release`), R-032 (but checked math, P6, and the run time lane, P7), R-042 (but `wasm64-web`, P8), R-043, R-045 (but the shifts, P5, and the run time lane, P7), R-049, R-056, R-059 (rest), R-070, R-077, R-080 (but other targets' sizes, P8, and the budget error in `nya lsp`, P5), R-100, R-102 (rest but `$T` arguments, P5), R-106 (rest), R-107 to R-112, R-117 (but generic fills, P5), R-118 (rest), R-198 (compile time code), R-199, R-030 (128-bit, `b8` vectors), R-232 (`@align`), R-254, R-263 (but `$` arguments, P5), R-050 (functions as run time values), R-326 (a callee that is a function value), R-266, R-280 (`meta.constant` slice literals), R-289, R-290 (but `type` handles, P5), R-303, R-121 (trap kind `memory` under the reference mode), R-325, R-327 to R-329, R-330 (but tuples, P6, and anonymous unions, P10), R-331, R-247 (`meta.same`, `meta.address_order`), R-188 (part: `std/arena`'s `arena.Arena.create`, `destroy`, the pushes, `scope_begin`, `scope_end` and `reset`), R-191 (the oracle runner, the arena and pool probe), R-335 (text, fixtures), R-347, R-349 (fixtures), R-350 (the `yield` opcode), R-390 (but the stack report, P9, and when a `defer` counts as live, P6), R-031 (floats), R-033 (field defaults), R-044 (floats), R-116 (floats), R-141 (floats), R-185 (floats), R-261 (floats), R-282 (floats) | the oracle of `tests/oracle/`, moved here from P11: it builds the pinned C nyangine commit of each ported file in a worktree and compares typed values and bit patterns per seed, each probe through the interpreter before LLVM runs it, R-191, building each pinned C commit with nya's own pinned clang; the register bytecode compiled from `CheckedBody` and the interpreter's reference mode over it with every illegal behaviour checked; the IR verifier after every lowering in debug and fuzz builds; interpreter versus LLVM `-O0` differential, over generated arithmetic with edge values (`min`, `-1`, `0`, the width, NaN, infinities) on every operator and conversion too, vector lanes, subnormal inputs and `math.fma` included, initialization-mask memory model, step and memory budgets, NaN-producing and denormal inputs in the differential compared by canonical encoding, R-042, the `canonical_encoding` property test, R-289, the constant serializer fuzz target over graphs with cycles, interior pointers, padding and every scalar, byte-equal across 1 and 8 threads, R-290, `benches/compile_time_execution` over a nyangine compile time corpus, books read by a reader written for the bench, since `std/serde` comes at P8, SoA tables, tag sets and one shader, `benches/runtime_release`, `tests/c_abi/` over aggregates, `@c_layout` structs up to 64 bytes with nested arrays, float-only and mixed, `u128` and `f32x4`, against the system `cc` until P8; three spikes beside the phase: `first_light` as `wasm64-web`, one compute shader, `nya bind` over SDL3's headers; `benches/runtime_release` | the two executors agree on 10k generated programs and on the edge-value corpus; `benches/compile_time_execution` runs the nyangine corpus within its per-item budgets; `benches/runtime_release` fails when a checked summing loop is slower than 1.5x its `math.sum_wrap` twin, R-032, R-121, and reports what frame pointers cost each C twin, R-242; null-versus-zero fixtures pass; the aggregate C ABI differential agrees both ways; spike: `first_light` on `wasm64-web` with threads and one WebGPU clear, under headless Chromium and Firefox in CI, prints what the native build prints; spike: a compute shader with a labelled `break` and a `defer` passes `spirv-val`, translates through naga to WGSL, is read by SPIRV-Cross, and runs on lavapipe as its CPU run does, R-090; spike: SDL3's `.ni` offsets match clang's; the oracle runner runs every port probe so far in CI, each naming the C commit it compared against, and a deliberately moved C head leaves it green; the probe of an arena and a pool matches its C twin for 100 seeds; an interpreter run checkpointed and resumed at a seeded step equals the uninterrupted run on 10k seeds; the reference mode, R-349, traps on every fixture of `tests/semantics/`, R-325, R-335, out-of-provenance and cross-push steps, a read of a `push_uninitialized` slot, which `debug` reads as `0xaa`, and a C `bool` of `2`, which traps with `tag`; a golden test prints the `type_info` offsets of a fixed set of types on every target, the interpreter equal to native; a planted lowering bug, a dropped cleanup edge, is caught by the IR verifier, R-347, before the differential runs, and so are a mistyped add, a block without a terminator and an instruction using itself, each a standing CI test; one program built in two processes at different thread counts gives equal IR hashes per function, R-017; clang 23.1.7 is in `nya` before this phase starts, and nyangine's `./build` uses `-ffp-contract=off` before its first float-bearing probe; a tail cycle of 10⁸ calls runs on a 64 KiB thread stack in the interpreter, `debug` and `release`, so does a self call of 10⁸ without `tail`, and each refused `tail` gives its golden error, R-390; a module test finds `Option._?`, `Result._!` and `Range.next` inlined into their callers at `-O2`, their instances emitted `linkonce_odr`, R-069 | the interpreter's memory model drifts from the target layout |
| P4 | speed: cached, incremental, hot reload | R-002 (ORC), R-003 (salsa's bookkeeping on the real checker), R-014 (rest), R-015 (whole-program waits), R-016 (but `@inline` edits), R-017 (but the instrumentation, the target and embedded files), R-018 (but `file.embed` and compile time data, `context.state`, `.nc` and `.ns` clauses, the restart on `none` and `wasm64-web`, `nya test +affected`, `#program.Startup`, invariant and check failures, and the rerun), R-019 (but registered callbacks, comparators, the `c_fn` trampoline and real worker threads, which the simulated program models), R-069 (per file and ORC, which R-274 needs), R-345 (the tier-up to ORC), R-352 (but crash reports, trace frames and `nya crash`, P10), R-353 (but `nya mcp`, the named pipe and the Android port), R-402 | the parallel scheduler over P0's seeded executor, asking only the edited files' queries and the dependants of a changed summary, the `notify-debouncer-full` watcher at 1 ms, the tier-up of hot compile time functions to ORC `-O0`, R-345, the query grain measured on the real checker, pair then fused then the analysis-unit table, wall-time scaling on 1 to 8 cores of the idle reference machine, `std/hot`'s nya side, safe points, the slot swap and the token check, R-019, R-353, with LLVM's `OrcTargetProcess` mapping memory and applying relocations through `crates/nya_native` until P10, hot reload simulation, `shuttle` over the executor, its deque swapped for a locked queue, the language server session suite under eviction pressure, `benches/hot_reload` reporting save to pending and pending to swap | a body edit is pending in the agent under 10 ms from the save's first inotify event on the 1M corpus, rebuilt to the ORC hand-off under 8 ms, and the wait for the next safe point is reported beside it, with the executable's rewrite against its 60 ms target and the hot session start against its 100 ms target; a changed signature patches its callers in one revision, and with a caller's old frame live the revision is refused naming the caller until R-029's rerun lands at P10; a project function edited under `nya watch` in `dev` regenerates one function; no handle outlives its interned entry under eviction, R-003; `benches/compile_cold` builds the 1M corpus on 8 cores under R-014's 6 s gate and reports against its 3 s target, a miss moving `debug` to TPDE, R-294, and rerunning, and a second miss failing unless a dated decision raises the gate; a warm build from the mapped `out/cache/` stays under 1 s; salsa bookkeeping stays under 15% of check time or the grain changes as Salsa, with a fence around it, orders; output is byte-identical across 1 and 8 threads and 100 schedule seeds; a fixture per rule of R-018 and R-352 passes in the simulated session suite; a connection to the agent's socket without its token is closed and logged, R-353; a compile time function returning `?T` tiers up and gives the interpreter's result, and an endless loop in tiered-up code ends in the budget error and a cancelled revision unwinds it, R-345 | salsa parallelism and seeded scheduling fight |
| P5 | compile time, generics, reflection, `build.nl` and its message loop | R-001 (`query expand`, `update`), R-102 (`$T` arguments), R-117 (generic fills), R-232 (rest), R-263 (`$` arguments), R-290 (`type` handles), R-018 (`file.embed` and compile time data, `context.state` across a patch), R-016 (`@inline` edits), R-017 (embedded files), R-025 (vendor paths), R-008, R-440, R-048, R-051 (rest), R-052, R-053, R-065, R-066, R-067 (rest but per-process counters), R-071 to R-075, R-078, R-079, R-080 (the budget error in `nya lsp`), R-081 to R-085, R-086 (but constants, enums and `@c_layout` structs), R-374, R-105, R-035, R-036, R-060 (but a tuple that holds it), with what the three need of R-120, R-211, R-236 and R-253, of R-212 the patterns inside a variant's pattern and the matching through a pointer, and of R-046 their coverage, R-258 (`!` and `Result`), R-154 (but its fuzz gate), R-175, R-195, R-197, R-200 (but the per-thread split), R-209 (with `io.Writer`'s `write` and the `format` of the integers, `f32`, `f64`, `b8`, `b1`, `char` and `String`), R-208 (the `#secret` tag and its `<redacted>` in `std/text`), R-116 (the shifts), R-121 (the run time `shift` check), R-294 (the `none` rows), R-045 (vector shifts), R-221 (rest but `asm`), R-225, R-229, R-238 (rest), R-240 (but stores through `*mut`), R-243 to R-246, R-248, R-251, R-255, R-198 (the header block, expansions), R-210 (the ahead form), R-256 (but shape requirements), R-260, R-267 (`quote` in code, macros that run code), R-272 (`nya query expand`, hover), R-274, R-345, R-275 (`unroll for`), R-277 (`T[]`, `T[_]`, `std/list`), R-280 (the hooks), R-281, R-021 (rest), R-286, R-291, R-292, R-306, R-307, R-310, R-311, R-312, R-324, R-336 (the trust section), R-340 (rest but `holes`, `tests` and `data`), R-341, R-351 (attached `nya check`), R-391, R-247 (the `meta` primitives declared in `std/meta` but `meta.same` and `meta.address_order`), R-370, R-268 (rest but `?` in a block operand), R-271 (rest), R-401 (the `integer_literal` and `float_literal` items, and the interpreted differential of every mirror), R-279 (`requires`), R-033 (shape membership), R-019 (registered callbacks), R-353 (`nya mcp` stdio only) | the shifts joining P3's edge-value corpus of the interpreter versus LLVM `-O0` differential, every shift over each left edge value and every count below and at the width, `<<` with set high bits among them, R-042, R-116; message sequence test, compile time fuzzing, which also generates type constructor calls over float, string and slice arguments and checks their identity after the metamorphic declaration shuffle and after an incremental edit elsewhere, constant serializer fuzz, a simulated git remote serving tags, commits and failures by seed, and repositories breaking each file name rule of R-306, moving tags, diamonds and each clone-time code execution shape of R-292; the macro host process of R-081; language server latency in the simulated session suite, R-312; the `memo_identity` fuzz target, R-071; fixtures for each interning error of R-290; a budget fixture failing at the same constant cold, warm and in `nya lsp`, R-080; dead-branch fixtures with a Windows-only `requires`, R-197; `nya check +all_targets` over `examples/`, R-081; fixtures for a cycle through a constructed tagged scope, the stale tagged-set error and a frame size check alike in the server and the build, R-160, R-175, R-260; the simulated build adding a generated import from a late file; `benches/language_server_edit` with a `build.nl` subscribed to every declaration; `macro_native` with random helper edits and over hot ordinary compile time functions, R-274; a native macro that traps and one that loops; completion inside a macro operand in the LSP session simulation, R-255; `skills/nya/SKILL.md` with its command table generated from the CLI's command table and checked in CI, printed by `nya version +skill` | the message sequence is identical across 100 schedule seeds; type identity is unchanged by the shuffle and the edit on 10k seeds, and polymorphic recursion gives the golden depth error, R-311; two distinct types of one layout attaching different `hash` functions give different map layouts per seed, and the interpreter and LLVM agree over generated generic code, R-085; `io.println` given an `f"..."` prints each scalar's form with no options, R-209; `build.nl` fixtures give the same results in `nya build` and `nya lsp`; every R-306 violation a seeded remote serves is refused with an error naming the file; fixtures pass for a diamond agreed, one the root overrides, one in error and a package import without `@`, R-291; a remote moving a tag between two builds makes the second fail, never change; each CVE shape is refused with a diagnostic and runs nothing; an embed escape through `..` and through a symlink fails, an ungranted vendored native macro runs interpreted and gives the same tree, and an ungranted `Builder` run request from a package fails, R-105, R-274, R-307; a crashing native macro in `nya lsp` gives a diagnostic and the server answers on; completion and hover p99 under 50 ms and open-file diagnostics p99 under 50 ms after a body edit and 200 ms after a summary change on the 1M corpus, R-312; memo on, off and randomly evicted give equal identities, constants and diagnostics on 10k seeds; the late generated import leaves its file pending, never hung, under 100 schedule seeds; a body edit in the subscribed `benches/language_server_edit` stays under 50 ms; a trapping and a looping native macro each give a diagnostic and the server stays up; every `examples/` target pair passes `nya check +all_targets`; a warm `nya check` after a body edit finishes under 200 ms on the reference machine, R-351; query counters show that adding a tagged function reruns no signature query, R-175; every command in the skill runs in CI against an example, R-324; the summary's trust section counts holes, `limit none`, clauses off, allowlists, grants and C imports, and flags a rise, R-341; a `#pure` function two calls from a context write fails naming the path, and one filling a local `DynamicArray` passes, R-391; `hello` compiles through a `build.nl` to an object for the three `none` target rows, R-008, R-288, R-294 | the loop breaks "the editor computes what the build computes", R-081 |
| P6 | unions, patterns, absence, return-type overloads | R-034 (rest), R-160 (a declaration's signature, and `meta.pointer` over its unbound variables, which R-217 asks), R-032 (checked math), R-330 (tuples), R-186 (return types), R-258 (rest), R-268 (`?` in a block operand), R-282 (return types), R-408 (the text writer, for `build.write_data`, over the types up to here), R-177 (a writer's refusal of a secret, over the types up to here), R-037, R-046 (rest), R-060 (a tuple that holds it), R-230 (the tuple binding), R-276 (the coverage check), R-061, R-064, R-210 (`const _`), R-087, R-120 (rest), R-143, R-193, R-194, R-211 (rest), R-212 (rest), R-213 to R-215, R-217 to R-219, R-223, R-256 (shape requirements), R-086 (enums), R-373, R-226 (`Hashable`, `Equatable`, `hash.of`), R-231, R-236 (rest), R-237 (but `Sendable`, `Parseable`, `Serializable` for reading, `Semigroup`, `Monoid` and the coinductive clause), R-030 (`Equatable`, `Hashable`), R-239, R-253 (rest), R-121 (the `checks = .off` table), R-277 (the uninitialized trap, the index check under `checks = .off`), R-348, R-279 (tuples and anonymous structs), R-313 (untyped literals), R-275 (the `defer` of `for`, and `unroll for` ending its walk), R-390 (when a `defer` counts as live) | exhaustiveness differential against a brute-force enumerator, generated generic switches included, return-type overload fuzzer, a property test over `std` that `a == b` implies equal hashes for every induced and attached pair | `examples/algebraic/`, overview's part through P6, type checks with 0 diagnostics; Lippert's 3-SAT program in nya is the postponed-argument error and a generated nest of 30 literals checks in linear time by the query counters, R-313; a member writing through `*mut` fails to meet a reading requirement, and operator resolution on concrete types never iterates every shape by the counters, R-223; a switch over 30 boolean columns finishes inside the coverage budget, R-046; the hash property holds; a test of the backend finds no `noalias` or `nocapture` attribute on a nya function in any emitted module, R-087; `let start: Transform = origin();` resolves and `let start := origin();` errors; the port probe of a nyangine file with tagged unions matches its C twin for 100 seeds; a program built with checks on and off gives equal output on inputs that pass every check, and no emitted module holds an `llvm.assume` from a clause, R-121; `benches/compile_body` reports `for` with the `defer` of R-194 beside P1b's number, and P2's body check budget holds with it; the backend attribute test of R-348 passes on every module the examples hand to LLVM, at every level, before any pass; a `build.nl` fixture's `build.write_data` gives the same `.ns` bytes, checksum included, in two builds and at 1 and 8 threads, R-408 | inferred error unions over recursion need fixed points |
| P7 | the language's own test, simulation and check libraries, and the basic-CLI `std` | R-001 (rest, `test +affected`, `watch +test`), R-032 and R-045 (the run time lane a vector trap names), R-018 (`nya test +affected`'s mark, `#program.Startup`, invariant and check failures naming their revision), R-017 (the instrumentation in the cache key), R-009, R-130, R-132 to R-135, R-140 (`nya explain`'s texts), R-138, R-166 to R-168, R-178 (part), R-420 to R-429 (but what R-178's P10 part gives), R-317 (part: the streams `io.output` and `io.input`, output that a trap or an exit never loses, the short-write loop of `io.println` and `io.print` and their own exits 141 and 74), R-204, R-206, R-207, R-216, R-277 (`_` as an index), R-224, R-228, R-233, R-234, R-259, R-264, R-265 (but the level and the logger across threads, P9), R-432 (but the list across threads, P9, and in the crash report, P10), R-319 to R-322, R-334, R-338, R-340 (`holes`, `tests`), R-351 (`+affected`), R-240 (clauses on stores through `*mut`, rejection only on clauses a draw meets directly), R-121 (`assert`, `meta.check`, the trap kinds the earlier rows leave and the handler's API), R-188 (trap kind `memory` from AddressSanitizer), R-375 to R-377, R-226 (rest), R-237 (`Parseable`, `Semigroup`, `Monoid`), R-392, R-400, R-371, R-372, R-019 (comparators) | `nya test` and `nya fuzz` on `std` itself; `std/fuzz` over SanitizerCoverage, with `testing.Source` behind every generator; one conformance suite per effect table, run against the real and the simulated table; `std/cli`, `std/error`, `std/io`, `std/file`, `std/process`, `std/text`, `std/list`, `std/map`, `std/set`, `std/slice`, `std/math`, `std/random`, `std/time` and `std/persistent`, single-threaded, tested through `testing.main` | every `std` module tests itself under `nya test`; a simulated-platform program replays a seed byte for byte; a planted bug behind a 32-bit magic comparison is found by `nya fuzz` within 10⁷ executions on one core; a failing property shrinks to its known minimum; the mailbox model runs coverage guided under `nya fuzz`; a function breaking its result entry on one return path of five traps on that path, the function named, R-319; `testing.contract` finds a planted off-by-one in a `std` function with a result entry within the CI seed budget and shrinks it to a case meeting every entry clause, R-320; R-321 names, for each trusted part, the test or oracle that watches it or none; the conformance suites of `context.files`, `context.clock` and `context.threads` pass on `linux`, real and simulated, each divergence fixed or listed as a model limit, R-322; a write through a stored `*mut` breaking a clause is reported by `sim.run` at the next step, and a property test pushing past capacity reports a finding, not a rejection, R-240; a test file with one failing `assert` among ten reports one failure and nine passes, a trapping property shrinks in one process, and a `fault` restarts the child and the run goes on, R-334; a property or fuzz failure and a failing test's event each carry a `repro` command and an `artifact` path, R-338; `nya test +affected` runs only the tests the edit reaches, and `nya watch +test` reruns them on save, R-351; a CLI tool over `std/cli`, `std/file` and `std/io` run through `testing.main` exits 0 and 64 on a usage error with the closest flag from inside `cli.parse`, R-178 (part); `io.println` over the simulated file system finishes a short write and exits 141 on a broken pipe and 74 on another failed write, R-317; `std/persistent`'s containers pass their model properties with every older version unchanged, and `benches/persistent` reports each against its model, R-392 | the hooks of R-259 leak compiler knowledge into `std` |
| P8 | linking, C libraries, every target, bare metal, JIT, runners | R-021 (a project's own scope under the name of a binding or of `engine`, refused where nothing imports either), R-011 to R-013, R-042 (`wasm64-web`), R-080 (other targets' sizes), R-018 (the restart on `none` and `wasm64-web`, `.nc` and `.ns` clauses), R-017 (the target in the cache key), R-058, R-086 (constants and `@c_layout` structs), R-154 (its fuzz gate), R-177, R-408 (rest), R-409 to R-411, R-430, R-431, R-412 (but its release tracking, crash report and `exit_code`), R-007 (`.nc` and `.ns` files), R-237 (`Serializable` for reading), R-180 to R-182, R-201, R-227, R-241, R-221 (rest), R-285, R-287, R-288, R-300 to R-302, R-304, R-403 to R-405, R-407, R-057 (rest), R-305, R-308, R-317 (rest: the signal disposition, `io.eprint` and `io.eprintln` among it), R-178 (part: the quiet exit 141 on a closed output pipe, over R-317), R-019 (the `c_fn` trampoline), R-340 (`data`), R-353 (the named pipe and the Android port, on their runners) | the capability table generated from `std/platform`, R-308, every example through each runner, R-287, cross-target differential with a float corpus of NaN-producing and denormal inputs under `qemu-user` on all three architectures, R-042, `tests/c_abi/` under every runner, `tests/bind/` checking each `.ni` against `clang -fsyntax-only` with a `_Static_assert` of every `offsetof`, `apksigner verify` from pinned build-tools as a CI-only oracle, containers of the oldest and newest supported distribution, the effect tables' conformance suites under each runner; `benches/serde`, R-409; the `nc_expression` fuzz target, R-411; `ns_parse` and `nc_parse` over mutated files and `plain_read` over mutated messages under `nya fuzz`; the simulated writer of R-412 | examples build for every target and run through each runner available, `qemu-user`, `qemu-system`, Wine, `adb` and a headless browser, with `nya watch` restarting on `none` and web and patching elsewhere, and on `wasm64-web` in both Chromium and Firefox; a `none` kernel, built in `debug` and `release` for all three architectures, boots under `qemu-system`; a link of every example lists no undefined builtin; a program calls SDL3 through `scope "sdl"` with nothing but its grant in `build.nl`, R-130, a project holding its own `sdl.nl` at its root fails with the error naming both places, imported or not, R-021, and one compiles a C library of its own from source, R-013; every shipped library's test program links and runs on each target its row names, and every archive rebuilds to the recorded hash, R-403, R-404; `nya` runs with no system `cc` on the machine; a windowed program linked against the glibc stubs runs on both distribution containers; an `.apk` built on a Linux host with no Android SDK installs and starts on an emulator and passes `apksigner verify`; a Windows build in a 300-character directory succeeds; the same seed gives the same state hash on `x86_64`, `aarch64` and `riscv64` under `qemu-user` and on `wasm64-web`; a linked executable is byte-identical across 1 and 8 threads; a Linux program becomes a dynamic ELF exactly when it first reaches a function of a shipped library without a musl archive or names a library through `build.link_optional`, R-011; a stand-in shared library that `build.nl` names as optional lies beside the executable, loads when present and is reported absent when removed, R-233, R-405; `wasm64-web`'s speed against the native build on `benches/runtime_release` and the browsers that load it are recorded as a dated measurement; an SDL audio callback registered inside a simulated block reads the simulated clock; a thread C created exits 10k times without growing memory; `#traps(.stack)` and `#traps(.fault)` tests pass on Linux, Windows and Android; a trap on a worker thread prints its report on the terminal and exits 101, and a program's own `@crash_handler` runs in the default's place, R-121; `curl` finds the system's certificates and refuses without them, R-407; capability-dependent tests are skipped only where the table says so, the skip printed; the conformance suites of R-322 pass on `windows` and `android` under their runners; R-390's tail cycle runs on every target, `wasm64-web` in both browsers; P7's CLI tool over `std/cli`, `std/file` and `std/io` exits 141 quietly on a closed output pipe, R-178, R-317; every generated value of 10k seeds reads back equal from both forms of `.ns`, `nya fuzz` over a struct of predicated fields filled by `std/config` never traps, R-154, no mutated `.ns` or `.nc` file or plain message traps, a plain message that reads writes back as the same bytes, R-431, `nc_expression` finds no difference on 10k seeds, and a watched `.nc` file holds R-412's two properties under 100 seeds of torn and failing writes | lld and clang make `nya` slower to build and audit |
| P9 | threads, context, allocators | R-433, R-010 (rest), R-041, R-054, R-139, R-187, R-188 (rest), R-189, R-202, R-235, R-250, R-265 (the level and the logger across threads), R-432 (the list across threads), R-237 (`Sendable`, the coinductive clause), R-297, R-314, R-318 (`#resource.Release`), R-412 (its release tracking), R-323, R-332, R-333, R-339, R-316, R-200 (the per-thread split), R-067 (per-process counters), R-350 (rest), R-390 (the stack report), R-019 (workers of `thread.group` and pools) | simulated thread schedule of one baton under PCT with virtual time, the happens-before race detector, per-location atomic store histories and the litmus suite, AddressSanitizer driven by `std/arena`, native `aarch64` CI for threaded tests, a racy-program corpus and a corpus of the five stale-pointer classes, `sim.run` drawing every choice from `testing.Source`, mutation testing over `meta.body` | threaded `std` tests replay exactly from a seed in `test` builds; the port probe of nyangine's job system matches its C twin for 100 seeds; the racy corpus, an escaped mutex pointer, an unsynchronized flag, a publish without release, a double-checked init and a misused `split_at_mut`, is found on every program within 16 seeds and no race-free `std` test reports; the instrumented `test` build stays within 10x of the uninstrumented one on `benches/runtime_release`; the litmus suite and the `aarch64` run pass before `std/thread`'s job system is written; the stale-pointer corpus traps under `nya test` on Linux, Windows and wasm64 in a host engine, each with its allocating and freeing stack; a 24-hour soak of a `debug` frame loop stays inside its address space budget; each leak kind has a failing fixture, a `File` never closed, its `close` tagged `#resource.Release`, among them, and a simulated server growing one arena per request is reported; a spin-wait on a plain flag is reported, not hung; a timeout fires in virtual time; a loop of `context.random` draws and arena pushes stays within 1.1x of the same loop calling the functions directly on `benches/runtime_release`, R-224; the mailbox model with a planted reordering bug shrinks to at most 10 named steps on 100 seeds, written out as a `sim.replay` test, R-339; one seed gives one digest in `debug`, `test` and `fuzz`, and a regression seed re-derives after a compiler change that moves instrumentation, R-332, R-350; the litmus suite's fence variants of message passing and store buffering pass, a weak CAS loop passes with spurious failures injected, and a lock-order inversion reports a deadlock within 16 seeds, R-333; shutdown reports a thread never joined, R-316; two workers' first draws differ and are equal across runs of one seed in any start order, and `limit calls 1` traps on the second worker's call, R-067, R-200; under `nya test +mutants` every mutant of a seeded set of 200 over `std/slice`'s sort and `std/hash` is killed or listed, R-323 | the race detector's instrumentation passes its 10x budget, or the weak memory model misses an outcome real `aarch64` shows |
| P10 | debugging, the debugger and replay, traces, type construction, shaders, ThinLTO release | R-018 (the rerun), R-029, R-330 (anonymous unions), R-090 to R-097, R-163, R-165, R-069 (ThinLTO units through fat LTO objects on ELF and COFF, `wasm64` without), R-160 (rest), R-161, R-162, R-164, R-170, R-185 (the struct-of-arrays receiver), R-198 (types constructed at compile time), R-171, R-208 (rest), R-242, R-412 (its crash report and `exit_code`), R-432 (in the crash report), R-178 (rest: exits by an error's `exit_code`, over R-242, and `cli.Diagnostics`'s `replay`, over R-165), R-252, R-352 (crash reports, trace frames and `nya crash`), R-273 (DWARF policy), R-335 (`nya test +reference` in CI), R-349 (judge), R-406 | interpreter, LLVM `-O0` and `-O2` differential judged by the interpreter's reference mode, which discards a program hitting illegal behaviour, with a generator mode that aliases through stored pointers and the context and one emitting argument expressions with effects and traps; DAP session simulation; a fault-injection harness that kills the process at every step of the crash capture; an LLVM upgrade rehearsal, the next major built in a branch, R-069; `std/hot`'s executor replacing `OrcTargetProcess`, gated by one patch sequence giving one memory image through both | the 3-way differential holds on 10k seeds and on P3's edge-value corpus at `-O2`; on 10k aliasing seeds `-O2` with R-087's scoped alias metadata equals `-O2` without it; the share of locals located at `-O2` over the generated corpus, per frame depth, is recorded in `benches/budgets.toml` and may not regress, R-208; `nya crash` opens whatever a capture killed at any step wrote; a trap on a worker thread has written its report file before the default or the program's own handler runs, R-121, R-208; a run with a deliberate address-dependent sort reports divergence at the right crossing, R-165; a shader fixture whose CPU run equals its GPU run only under the wrap rule passes, R-095; every shim compiles against the rehearsal's LLVM and its 3-way differential holds; every shader of `overview.nl` passes `spirv-val`, naga and SPIRV-Cross, R-094; a crash in a patched function prints the right frames on Linux and Windows; `perf` names hot reloaded functions; a scripted `nya debug` session sets a breakpoint and a probe without a restart; a recorded run replays byte for byte under `nya debug -replay`; `nya test +reference` runs `std`'s suite in CI within 100x of `test` speed, R-335, R-349; a layout change under `nya watch` reruns `main` with `context.state` kept; `examples/overview.nl` type checks with 0 diagnostics, shaders included; a shader's SPIR-V passes `spirv-val` and its GPU run equals its CPU run in every integer and is within R-090's bounds in every float operation; gdb names 20 000 JIT functions registered one object per revision; `OrcTargetProcess` is gone from `crates/nya_native`; P7's CLI tool run through `testing.main` exits 65 on bad data, 66 on a missing file and 64 on the `cli.Usage` that `cli.parse_from` returns from `main`, each by its error's `exit_code`, R-178, R-242; SDL's GPU API creates and runs every example shader and pipeline on a software Vulkan device, R-406 | LLVM's pin and build cost |
| P11 | nyangine `std`, and `net`, `http`, `db` and `workflow` of its `core`, written anew in nya, the v1 gate | R-190, R-191 (std, those of core), R-196 (their passes), R-205, R-293, R-434 to R-436 | P3's oracle of `tests/oracle/` extended to every file of theirs, running the C nyangine's tests from its own repository at each file's pinned commit; per-seed comparison of typed values; a check refusing a C build without `-ffp-contract=off`, R-191 | every module of the std side, The standard library, passes its tests, ported with it, under `nya test`, and their outputs per seed equal the C nyangine's for 100 seeds, drawn from `random.Nyangine` with maps compared as entry sets, floats fixed as R-042, with `nya build` of the ported modules under the cold and warm gates scaled by line count, with equal digests on Linux and Windows hosts; a dated decision fixes the form of the language edition, R-293 | the port finds forms the spec lacks, fewer of them after the probes of P1b to P9 |
| P12 | the engine: `window`, the GPU device, `audio`, `input`, the rest of `core`, renderer, ui, lib, app and gnyame in nya | R-094 (the renderer's shaders), R-191 (rest) | frame hashes from the headless backend, `screen_walk` transcripts, gnyame's state hash per seed | gnyame, written anew in nya, runs a scripted 10-minute input recording with no trap and its state hash equal to C's; its headless simulation, drawing from `random.Nyangine`, gives the C build's state hash per seed over `simulation_seeds.txt` and 100 generated seeds, and its frame hashes equal C's | SDL3 GPU and shader files at the C boundary |
| P13 | plugins, debug, editor, packaging | R-179, R-196 (rest) | the whole engine corpus | `nya build` builds and runs gnyame from a clean clone of the new repository with all its ported tests passing and no `./build`, `bootstrap` or system clang; an Android test kills the process during a frame and finds the save its lifecycle handler already wrote, R-206 | AUR, Flatpak, SteamPipe and Android packaging rewritten as `std/build` functions |

Every exit gate also requires each component the phase touched to stay inside its line budget, Line budgets, and
generator coverage: every node kind, IR opcode and diagnostic code the phase adds is reached at least 100 times in the
gate's seed budget, counted from trace events, and the line coverage of `crates/frontend` by generated programs alone,
reported per phase, may not fall. Wall-time clauses run in `cargo xtask ci full` on the reference machine of
`benches/budgets.toml`, at a finished feature and at the gate; instruction counts gate each `cargo xtask ci full`, and
`cargo xtask ci full` stays under 15 minutes there. Each gate's CPU hours are listed in `budgets.toml`, and every speed
budget is also reported per IR instruction, with IR instructions per source line for the generated corpus and every
ported file, the generator's statement mix fitted to the ported files at each gate from P1b. From P1b on, every exit
gate also ports one real nyangine file by the table of R-190, a port probe, and matches it to its C twin for 100 seeds,
R-191: P1b a pure leaf, P3 an arena and a pool, P6 a file with tagged unions, P9 the job system, and the phases between
them a file of what they add. So the first contact of real C with the language is P1b, not P11.

Every compiler requirement has a phase, and none waits past v1. The libraries of R-172 to R-174, R-176 and R-379 are
`std`, written in nya once the compiler they need exists, and have no phase; `std/cli`, R-178, and the basic-CLI modules
of R-371 and R-372 are P7's, the basic-CLI milestone, also the base
std's, The standard library.

**P0, the harness.** The new repository starts with the machinery that tests every later phase. The language of P0 is
what `examples/hello/main.nl` reaches, week 4: `scope main;`, `String` literals, `@c_import` calls over scalars and
pointers, the integer operators and `T.(x)`, and `io.println`; R-242's `Result` forms of `main` come with `Result`
at P6. Every source of nondeterminism enters through a
trait in `crates/harness/src/sim.rs`; a clippy `disallowed-methods` list forbids the direct call elsewhere. Work runs
through the `Executor` trait of `crates/harness/src/jobs.rs`, both implementations from P0, seeded in tests, so every
gate from P1a on runs under schedule seeds. Every stage is parallel the phase it lands, R-015: files parse in parallel
from P1a, bodies check in parallel from P2, functions generate code in parallel from P1a, and each phase's gate runs at
1, 2 and the host's thread count with byte-identical output. P4 adds caching, incremental reuse and hot reload, not
parallelism. Each test takes a `u64` seed, prints it on failure and replays from it. Traces are 32-byte events in
per-thread rings, written as Chrome trace JSON. A panic anywhere leads to one crash report with the replay command. The
bench runner reads `benches/budgets.toml`, and `cargo xtask lines` checks each component against its budget there, Line
budgets.

**P1a, first light in the core.** The core alone compiles a few hundred lines into a native executable, R-267: `const`
and `let`, `let mut`, functions and calls, structs with field access, the integer scalars and `b8`, `*T` and `*mut T`,
`&` and `&mut`, `meta.element`, the labelled block, `switch` over `b8`, integers and union variants with a payload
binding, `loop` with labels and `limit`, `return`, and `@c_import` calls into the C library. A struct literal names
every field, `.{ x = 1, y = 2 }` where its type is expected and `T.{ x = 1, y = 2 }` elsewhere, and a variant is `.idle`
or `.counted(25)` where its union is expected; every other literal of R-102 and R-118, the bare field name, lists, `$T`
arguments and `Shape.circle(...)` among them, waits for P3 and later. A function is called by its name alone, function
values being R-263's at P3, and the checker knows `f32` and `f64` for checking float literals alone, R-262, their
operations and code generation being P3's, R-042. Every nya function takes the context pointer as its implicit first
parameter from the first executable, R-315, so no later phase changes the calling convention; until `std/context`
exists, P1a's context is an empty struct the compiler builds, the temporary `empty_context` of Development. Integer
operators are `@intrinsic` functions in `std/core`, resolved by exact parameter types, so P2 widens the resolver without
replacing it: `+ - *` and `== != < <= > >=` on each integer scalar, `/ % & | ^` on each unsigned one, the wrapping `+%
-% *%` waiting for P2 with the rest of R-116 and the shifts for P5, `==` and `!=` on `b8`, each declared
`@intrinsic("u32.add") const u32.(_ + _): fn(left: u32, right: u32) -> u32;`, R-116, R-247, R-256, and `std/meta.nl`
declares `meta.element` the same way, the one `meta` primitive before P5. An untyped integer literal takes the expected
type, else `s32`, R-261's default, whose full rules land at P2. P1a's unions are non-generic, with payload variants and
a `switch` binding the payload; generic unions, patterns and exhaustiveness are P6's. The parser keeps chains flat from
the start, and until P1b reads the groups a chain holds one operator, so P1a's programs parenthesize. The tree is flat
and lossless, so `nya format` never refuses a file. Every file opens with `scope name;`. The program generator carries
its own typed model, `crates/fuzz/src/model.rs`: it knows each generated expression's type, computes the expected output
from its own tree and emits a C twin clang builds, so from week 5, P1a's first week, every generated program has two
oracles that never read nya's checker; each phase extends the model to what the generator generates. The model is
written by its own agent task apart from the interpreter, so each checks the other: one model found an `i128` overflow
in an interpreter. A differential is trusted only once it finds planted bugs, so P1a keeps two planted lowering bugs as
a standing CI test, the build with each must disagree with the model and the C twin within 5 s, and P3 does the same for
the IR verifier (design repo: `experiments/mini-b/`, `experiments/mini-c/`). The gate is written in these forms:

```nya
scope first_light;

@c_import const write: fn(descriptor: s32, bytes: *u8, count: u64) -> s64;
const meta := scope "std/meta";

const Reading := struct {
    sensor: u32;
    value: s64;
};

const total := fn(readings: *Reading, count: u64) -> s64 {
    let mut sum: s64 = 0;
    let mut index: u64 = 0;
    loop limit iterations count {
        switch index == count {
            case true { break; }
            case false {}
        }
        sum = sum + meta.element(readings, index).value;
        index = index + 1;
    }
    return sum;
};
```

**P1b, the prelude's control flow.** The template instantiator lands with hygiene as interned mark chains, R-271,
expansions shared by template and operand shape, and `current_loop`, R-268, R-271, the templates written in the core
`quote` form alone, with no `requires`. A user's operator whose body is one `quote` is a template too and expands
through the same instantiator, seen from its file and the scopes that import it, R-192; macros that run code wait for
P5. The precedence pre-pass reads `std/core`'s groups, R-269. The expander's dump, `-compiler_dump expansions`,
writes one `dump` event per token of each expansion whose use stands in a file named on the command line, never one in
`std`, carrying its `text`, its `origin`, `operand` or `template`, and the `path`, `line` and `column` of the span it
keeps, a template's token also `expansion`, the id of its expansion, one per use even where uses of one shape share an
interned copy, R-271, R-273. Its counters are `expand.expansions`, one per use, `expand.copies`, one per interned copy
made, and `expand.copy_hits`, one per use that shares a copy made before, so the first is the sum of the other two,
R-271, R-378. Generic struct and union instantiation over type and value parameters comes forward from P5 and P6, with
`Option` for `walk().next()`, and a type function whose body is one `return`, as `type.(_[_])`, evaluates by
substitution until P3's interpreter, the temporary `type_substitution` of Development. The core storage literal,
`meta.storage_literal`, builds arrays, R-280. Indexing and slicing choose their reading or writing overload by place,
R-278, the one return-type choice P1b needs before P6; an index is a place like a field, so `let x := xs[i]` copies
and `&mut xs[i]` points into the buffer. Then `if`, `while`, `for`, `and`, `or`, `Array`, `Slice` and ranges are
`std/core` code, R-275, R-277, and the gate is rewritten with them:

```nya
const total := fn(readings: Slice(*Reading)) -> s64 {
    let mut sum: s64 = 0;
    for reading in readings {
        sum += reading.value;
    }
    return sum;
};
```

The macro-only features wait for P5: `f"..."`, `unroll for`, the `Slice` literal hook, `T[]` and user macros that run
code.
The first port probe lands here: the generator core of nyangine's `math/math_random.c`, its state step and integer
draws, a pure leaf, ported by the table as
`random.Nyangine`, the generator oracle runs draw from, and run against its C twin by a plain test until P3's oracle
takes it over; until P3 the C twin builds with the devenv's `clang`, its version printed in the test output.

**P2, checker core.** `program_check` never exists; `file_summary`, `declaration_signature`, `constant_value` and
`body_check` are the queries. Any function overloads by parameter types, return types following in P6, and every use
resolves to exactly one declaration by two-pass resolution, R-282, or is an error naming the candidates, with no
ranking. The groups' import rules, shape families and their import conflicts, R-269, R-270, the one declared conversion,
R-279, full guards and let-chains, R-276, and errors naming the form as written, R-272, land here. Operators are
functions named by `_` patterns, attached or free, and go through the same resolver. Defaults are trailing, evaluated at
the call site, and `meta.caller()` as a default is the call site. Formatting, the language server and documentation run
on these queries, and the frontend budget of R-014 becomes a gate before the language grows.

**P3, IR and interpreter.** One typed SSA IR per function instance feeds LLVM; the interpreter runs a register bytecode
compiled from the checked bodies and uses Miri's model: byte allocations with target layout, an initialization mask,
pointers as allocation and offset. Null differs from zero except for pointers: `?*T` uses address zero as `.none`,
R-254, and both executors must agree. Every `const` now evaluates at compile time. The core's semantics are prose
requirements, and the interpreter's reference mode, Miri's design over the same bytecode, checks every illegal behaviour
of their list: provenance on each access, per-byte initialization, validity at each typed load. Each IR opcode has its
meaning, operand types and traps in one table, and the IR verifier runs after every lowering in debug and fuzz builds;
an IR interpreter comes only if the differential's failures cannot be placed between lowering and LLVM. `release` exists
from here as `-O2` per file, so `benches/runtime_release` measures what it means. The heap frames' copy-on-write
checkpoints that P5's message loop resumes from are tested here. The oracle of `tests/oracle/` starts here, moved from
P11: it builds each probe's pinned C commit in a worktree and compares typed values per seed, the probe running through
the interpreter before LLVM runs it, R-191. With layouts in place, C signatures over structs and vectors are lowered by
clang's classifier, R-303, with clang's libraries linked into `nya` before this phase under the version rule of
Dependencies, while C itself still builds with the system `cc`. The oracle builds each pinned C commit with the clang
in `nya`, 23.1.7, and nyangine's `./build` compiles with `-ffp-contract=off` before the first float-bearing
probe, R-191. Three spikes run beside the phase, where the plan is still cheap to change: `first_light` on `wasm64-web`
with threads and WebGPU, a compute shader through every SPIR-V consumer, and `nya bind` over SDL3's headers.

**P4, speed.** Parsing, body checks and code generation already run in parallel from the phase each landed, parsing
and code generation from P1a and body checks from P2, on P0's `Executor`. Machine
code is cached by IR hash, compile time results by input hashes, R-017. Hot reload patches the call table of R-019
through ORC, its revisions numbered and reported as JSON events, over a socket only its owner and a token holder reach,
which is also the program's control socket. The program's side is `std/hot` from here: its safe points, the slot table
swap and the token check are nya. Only ORC's executor work, mapping memory and applying relocations, goes through LLVM's
`OrcTargetProcess`, linked into `debug` programs through `crates/nya_native` and marked temporary like the system `cc`,
until `std/hot` takes it over at P10, with `Result` and system calls, gated by the same patch sequence giving the same
memory image through both. ORC in the compiler, the native path of user macros and of compile time functions past the
tier-up threshold, R-345, lands here and is used by P5 when it does. Every mode takes a module per file, `release` at
`-O2`; ThinLTO release units join in P10.

**P5, compile time and the message loop.** `build.nl` runs in the interpreter and walks its build's messages, R-260, as
Jai's metaprogram does. User macros run in the interpreter, and compile to native code through P4's ORC once it lands,
cached by code key, the IR hash of everything a macro reaches, host, target and compiler version, each expansion by that
key plus its input hash, R-274, and with them come `unroll for`, `f"..."` and the literals' holes, `T[]` over
`std/list`, with `Result`, `!` and `noreturn`, since a list that grows may fail, `nya query expand` and the hover that
shows an expansion, R-272, R-275, R-281. The compiler's trace events from P0 and the messages are one stream. Messages
arrive in the canonical order, never in thread order; `crates/frontend/src/build_loop.rs` keeps the reorder buffer. The
language server runs the same loop and drops every effect request. Tag checks and `@check` functions run as handlers of
the loop from here on, and a handler may add generated scopes, R-260. A warm `nya check` under 200 ms, R-351, closes the
edit loop until P7 adds `nya test +affected` and `nya watch +test`. `build.write_data` waits for P6, since it runs
`serde.ns_write`, the text writer of `.ns`, in the interpreter, and a type is `Serializable` by the induction of shapes,
R-237, which lands there with that part of `std/serde`, R-408. `skills/nya/SKILL.md`, R-324, ships with the rule that an
agent never gets a pass by weakening a clause, deleting a seed or a corpus entry, lowering a seed count or turning
checks off.

**P6, algebraic types.** Unions, patterns with Maranget's usefulness check, `Option` as a `std` union beside P5's
`Result`, `?` as a postfix operator beside P5's `!`, `|>` as `std/core`'s macro, and return-type overloading over
two-pass resolution, R-186, R-282, after P2's parameter overloads. `examples/algebraic/` is the gate: the part of
`overview.nl` that uses only features up to here. The rest of `overview.nl` needs threads, the context, assembly,
simulation and logging of P7 to P10, so the whole file is P10's gate, shaders included.

**P7, the language's own harness.** `std/test`, `std/bench`, `std/sim`, `std/check` and `std/log` come over the hooks of
R-259. The compiler's Rust harness from P0 gets its nya twin, and `std` tests itself. A `requires` entry naming a
function's named return is checked at every `return` and blames the function; `testing.contract` makes a function's
clauses its property test. Each effect table's conformance suite runs against the real and the simulated table, and
What a passing run guarantees states the guarantee, its limits and the trusted parts. `nya test` arrives here, and with
it `nya test +affected`, `nya watch +test` and the `repro` of a failing test, R-338, R-351.

P7's `std` deliverable is the basic-CLI milestone: `std/cli`, `std/error`, `std/io`, `std/file`, `std/process`,
`std/text`, `std/list`, `std/map`, `std/set`, `std/slice`, `std/math`, `std/random` and `std/time`, enough to write a
command line tool that reads files, parses its flags and fails with the right exit code, and with it the base std of
The standard library stands but its later parts. `std/file` and `std/process` unlock here, single-threaded, every file
call going through `context.files`, so P7's `context.files` conformance suite runs over `std/file` itself; their
threaded parts wait for P9. The gate runs one such tool through `testing.main`, R-178.

**P8, linking and targets.** lld and clang move into `nya`, a project's C compiles from source against shipped headers
and is called through `@c_import`, R-057, R-013, the C libraries `nya` ships are built, bound and linked, R-403 to R-405
and R-407, and the system `cc` call is deleted. This links the static LLVM, clang and lld archives of the devenv,
Dependencies, which every `nya` built for someone else also needs; until here development links the devenv's shared LLVM
under the version rule. Cross builds start with the Linux pairs under `qemu-user`, then each other runner of R-287
joins, and `out/bin/` takes each target's form, R-288: the `NativeActivity` `.apk`, R-300, the manifested Windows
executable, R-301, and the `none` image with its builtins, R-305. `nya bind` writes its `.ni` per target, R-304, and
every `vendor/` set gains its `SOURCE`, R-302. The binder itself and `bindings/sdl.ni` land ahead of P8, Decisions,
2026-12-23, for the end goal of one `.nl` file showing one image through SDL's GPU API; P8 brings the other targets'
C headers and the other libraries. The archives of SDL, SQLite, LibTomCrypt and LibTomMath for `x86_64` Linux with
glibc, `cargo xtask archives` and the link of a shipped library through `system_cc_link` are done ahead too. P8's work
may run beside P5 to P7 once P3 is done, on a separate worker, but its gate waits for P5: C sources, a `none`
executable's memory layout and the grant of `std/jit` are stated in `build.nl`, R-013, R-181, R-182. `std/serde` lands
whole here: `.ns` in both forms, the `.nc` evaluator and, over it, `std/config`'s watched files, R-408 to R-412, R-430,
R-431.

**P9, threads.** Threads carry their own `context`, handles and arenas. In `test` builds, atomics and locks lower to
`context.threads`, so a seeded schedule replays, and the race detector, the weak memory model and AddressSanitizer land
before `std/thread`'s job system is written on them, R-297, R-202, R-188. `sim.run` draws every choice from
`testing.Source` and shrinks a failing run to named steps, written out as a `sim.replay` test, and `nya test +mutants`
checks that tests and clauses can fail.

**P10, debugging and release.** DWARF, a jitdump file and the GDB JIT interface in batches, traps printing their
scopes, error traces, and the debug policy for expansions: prelude glue collapsed to its use, user macros as inlined
frames, R-273. The ThinLTO `-O2` build joins the differential test, judged by the interpreter's reference mode, and
`nya test +reference` runs `std`'s suite under that mode in CI.

**P11, the v1 gate.** The rest of nyangine `std`, and `net`, `http`, `db` and `workflow` of its `core`, are written anew
in nya, each with its tests ported, and the oracle, running since P3, compares their outputs per seed with the C
nyangine run from its own repository at each file's pinned commit; the probes of P1b to P9 have already met the forms
they needed. The C nyangine's `./build` compiles with `-ffp-contract=off` since before P3's first float-bearing probe,
R-191, as clang's default contraction would make every float differ in the last bit. The pieces of `std` that the
language phases needed are already in place; see The standard library.

**P12 and P13, past v1.** The engine, everything that wraps SDL or is made for games, closes here, its port started
ahead, How a module moves: its `window`, GPU device, `audio` and `input`, the rest of `core`, then the remaining modules
and gnyame in the engine's order, and gnyame's headless simulation joins the oracle at P12. Compile time code and
`build.nl` take every job of `nyangine-pp` as the module it serves moves, R-196; `./build`, `nyangine-pp` and
`bootstrap` stay with the C nyangine and are never brought here.

### Dependencies between phases

- P0 gates every phase: seeds, the seeded executor, traces and budgets check each exit.
- P1a to P1b: templates expand to the core forms P1a compiles, and the fold reads the flat chains P1a parses.
- P1b to P2: per-declaration queries read the flat summary, and the prelude's templates are what P2 resolves through.
- P2 to P3: the IR lowers resolved overloads.
- P3 to P4: the cache keys on the IR hash, and reload patches IR-built code.
- P3 to P5: `build.nl`, every `const` and every macro run in the interpreter, and message order rests on P0's
  seeded executor. P5 does not wait for P4: macros run interpreted until P4's ORC path lands, and only P5's gate
  clauses on native macros wait for it.
- P1b, P2 and P5 to P6: `for` is a P1b template over `walk`, `?` is an operator as P5's `!` is, and `Option(T)` is a
  generic union as P5's `Result(T, E)` is.
- P5 and P6 to P7: `#test` is collected by `meta.tagged`, and `std/test` returns `Result`.
- P3 to P8: C interop needs the data layouts. P5 to P8: C sources, sections and grants are stated in `build.nl`.
  P8 to P10: R-406's test runs over the shipped `sdl`. The rest of P10 does not wait for P8: DWARF links through the
  system `cc` as well as through lld.
- P7 to P9: threads replay only under `std/sim`. P9 to P10: the whole `overview.nl` needs threads and the context.
- P3 to P4, P9 and P10: `release` exists as `-O2` per file from P3, so P3's and P9's speed gates measure it; ThinLTO
  release units extend that per-file code generation at P10, R-069.
- P4 to `std/hot`'s safe points, slot swap and token check; P6 and P8 to the rest: it has `Result` and system calls
  then, and P10 replaces the `OrcTargetProcess` shim with it, gated by the protocol differential.
- P1b to P3: the first port probe runs as a plain test until P3's oracle, which runs probes through the interpreter.
  P3 to every later gate: each probe from P3 on compares through that oracle. P3 to P11: the port of `std` and `core`
  uses the oracle P3 built, with the C commits the probes pinned.
- P7 to P9 to P10 to P11; P11 to P12 to P13.

## The standard library

`std` grows from two sources. Language modules are new: `std/core` with `Option`, `Result`, the control templates,
`Array` and `Slice`, `std/types`, `std/build`, `std/iter`, `std/slice`, `std/bits`, `std/hash`, `std/random`,
`std/cli`, `std/test`, `std/sim`, `std/check`, `std/log` and `std/hot`, with nyangine's `base/check` and
`base/diagnostic` ported into `std/test`, `std/check` and `std/log`, and `math/math_random.c` into `std/random` as
`random.Nyangine`. ChaCha8Rand is `std/random`'s default; `random.Nyangine` serves the oracle. Everything else is
nyangine's
`src/nyangine-std/`, written anew in nya component by component in its rank order, R-191. A component is written when
the language phase it needs has passed, so the engine's own library drives the language's growth. Its nyangine tests
are ported with it, and it closes from P7 on, when `nya test` runs them, once its outputs per seed equal the C
nyangine's through the oracle. Its unlocking phase is the latest of the phases its own code and the components it
requires need.

In nyangine, `os` has rank 0 and `base` rank 1, `math` and `platform` 2, then `console`, `crypto`, `permission`,
`serde`, `synth` and `trace` at 3, and `control_client`, `mcp`, `nn`, `savediff` and `template` at 4. The port keeps
that order. `base` is split, since parts of it become language features and are not ported.

| order | nya module                                | from `src/nyangine-std/`                                   | lines  | unlocked by | notes |
| :---- | :---------------------------------------- | :--------------------------------------------------------- | -----: | :---------- | :---- |
| 1 | `std/core`                                | none, new                                                  | new    | P1a to P6   | the prelude, R-258: integer operators as `@intrinsic`, the groups, the control templates, `Array`, `Slice`, ranges, `Option`, `Result`, `f` |
| 2 | `std/os`                                  | `os`                                                       | 8 528  | P1a, P8     | over `@c_import` of libc first, over system calls and inline `asm` in P8, R-241 |
| 3 | `std/arena`, `std/memory`                 | `base/memory`                                              | 2 781  | P3, P9      | arenas, ceilings, scratch never aliasing output, R-189 |
| 4 | `String` functions, `std/text`            | `base/text`                                                | 7 701  | P3          | strings, encodings, the lexer, printing, QR, URLs |
| 5 | `std/time`                                | `base/clock`                                               | 4 026  | P3          | instants, zones, rates; time enters through the platform, R-130 |
| 6 | `std/list`, `std/container`               | `base/container`                                           | 3 922  | P5          | parameterised structs replace the container macros, R-051; `list` holds `DynamicArray` and `Fixed`, R-277 |
| 7 | none, language                            | `base/reflection`                                          | 3 475  | P5          | `meta` replaces it, R-170; the reflection pass is not ported |
| 8 | none, language                            | `base` root: types, assert, compare, error, handle, newtype, lambda, pp, simd, template, dll, attributes, basic, asset_names | 4 669 | P1 to P6 | `distinct`, generics, function literals, vectors, `assert`, `Result` |
| 9 | `std/file`, `std/process`                 | `base/system`                                              | 5 866  | P7, P9      | files and commands from P7, single-threaded, the basic-CLI milestone; sockets and threads at P9; over `std/os`, returning `Result` |
| 10 | `std/log`, `std/crash`                   | `base/diagnostic`                                          | 5 476  | P7, P10     | logging with f-strings, R-209, R-265, R-281; backtraces wait for DWARF |
| 11 | `std/test`, `std/bench`, `std/check`     | `base/check`                                               | 1 098  | P7          | tests, benches, invariants, captures, R-259 |
| 12 | `std/math`                                | `math`                                                     | 9 839  | P3, P5      | vectors, matrices, quaternions, noise, numerics, R-045 |
| 13 | `std/platform`                            | `platform`                                                 | 6 156  | P8          | terminal 2729, ipc 1811, host 801, keyring 459, signals 322 |
| 14 | `std/serde`                               | `serde`                                                    | 6 832  | P8          | derived from `meta`, R-177; requires `math` and `platform`; nyangine's `.nya` files a person edits are converted to `.nc`, those a program writes to `.ns`; the text writer comes forward to P5, R-408; nyangine's dynamic value tree and its obfuscation flag are not ported |
| 15 | `std/trace`                               | `trace`                                                    | 1 190  | P8          | the same 32-byte events as the compiler's, Perfetto output; requires `platform` |
| 16 | `std/crypto`                              | `crypto`                                                   | 4 268  | P8          | monocypher and LibTomCrypt, with LibTomMath, stay C, the shipped archives, R-403 |
| 17 | `std/console`, `std/permission`, the engine's `synth` | `console`, `permission`, `synth`                       | 3 875  | P6          | console commands, permission grants, sound synthesis |
| 18 | `std/nn`, `std/template`, the engine's `savediff`, `std/mcp`, `std/control` | `nn`, `template`, `savediff`, `mcp`, `control_client` | 7 224 | P7, `nn` P8 | rank 4; `nn` requires `serde`; the template library itself is R-173's `std/template` |

Beside `std` stands `bindings/`, new, unlocked by P8: the raw bindings of the shipped C libraries, one binding per
library, imported by name alone, `scope "sdl"`, R-403. Nothing in it is written by hand or wraps anything.

Std and bindings first, the engine at P12 and P13 with its port started ahead, How a module moves, decided by the
designer 2026-12-23. What belongs in `std` follows one sentence of the designer's: "we keep it similar to Odin, where we
just have the language with all of the batteries, and you choose what to do with it." So `std` holds what any program
may need, and `bindings/` beside it binds the C libraries raw; whatever wraps SDL or is made for games is the engine's,
P12 and P13, and nothing in `std` presumes it: a crash prints to the terminal, R-121. The engine is a part of its own in
this repository and ships along with the language, its modules under `engine/`, imported as `scope "engine/window"`,
R-021. nyangine's `std` is ported but for what the language itself now does, the rows above marked "none, language"
among it.

| module | side | why |
| :----- | :--- | :-- |
| `std/core`, `meta`, `types`, `build`, `context`, `iter`, `resource`, `atomic`, `error`, `convert`, `io`, `cpu`, `jit`, `mmio`, `hot`, `c`, `start`, `environment`, `index` | std now | the language's own modules |
| `std/os`, `file`, `net`, `clock`, `entropy`, `thread`, `process`, `terminal`, `platform` | std now | the platform layer and the base std |
| `std/list`, `map`, `set`, `keyed`, `wire`, `slice`, `hash`, `random`, `bits`, `container`, `persistent`, `arena`, `heap`, `allocation`, `memory`, `handle`, `share`, `text`, `encoding`, `path`, `time`, `math`, `geometry` | std now | data structures, strings and math |
| `std/test`, `sim`, `fuzz`, `check`, `bench`, `log`, `live`, `crash`, `trace`, `profile`, `registry`, `debug.print` | std now | testing and observing a program |
| `std/job`, `schedule`, `serde`, `crypto`, `cli`, `flags`, `config`, `xml`, `html`, `sql`, `shell`, `url`, `template`, `uuid`, `version`, `validate`, `qr` | std now | what every service and tool needs |
| `sdl`, `curl`, `sqlite` and the other shipped bindings, no `std` modules | bindings now | R-403, P8 |
| `std/gpu`: the marks, `gpu.spirv`, `gpu.wgsl`, `gpu.shader_info`, `gpu.pipeline`, `gpu.trap_read`, `gpu.trap_sites` | std now | the shader compiler, P10; a program hands its results to SDL itself and reads a compute shader's trap back, R-091 |
| `std/web` | std now | the DOM is a platform, not a wrapper of SDL |
| `window`, `audio`, `input`, `synth` | engine, P12 | a window, sound and input wrap SDL; a program uses `sdl` until then |
| the GPU device, all of it that is not in `std/gpu` | engine, P12 | it wraps SDL's GPU API; a program drives that itself until then, R-406 |
| `std/http`, `std/db`, `std/orm`, `std/accounts`, `std/workflow` | std now, P11 | they serve services, `http`, `db` and `workflow` though nyangine keeps them in `core` |
| `std/color`, `std/rect` | std now | small, pure and of general use |
| `std/console`, `std/permission`, `std/mcp`, `std/control`, `std/nn` | std now, last | nyangine's std, without SDL, after everything above |
| `asset`, `world`, `physics`, `render2d`, `render3d`, `ui`, `app`, `rules`, `gameplay`, `dialogue`, `story`, `behaviour`, `nav`, `dice`, `savediff`, the other modules of `engine`, File system structure, `plugin`, `editor`, the rest of `debug` | engine, P12 and P13 | wraps SDL or is made for games |

P11, the v1 gate, so holds the std side alone; `synth` and `savediff` are ported with the engine, P12, whatever phase
unlocks their row above.

Ported code is written in the language's own form, never C spelled in nya, R-190. A C form with no row in the table
under Porting nyangine is a missing language feature, added to the spec before the port moves on. Nothing of the
engine's C calls a ported module, so no ported function keeps a C name for the engine's sake; `@c_export` stays for C
libraries that call back, R-201.

### The base std

The base std is the first set of `std` modules, decided by the designer 2026-12-22: the platform layer, files, memory,
the network, the clock, strings, dynamic data structures, the prelude, math, a simple command line parser and random
numbers. Each lands in the phase its requirements name, the latest of them for the whole module; a module with no
requirement of its own lands where the table above or Phases lists it.

| module | serves | requirements | lands |
| :----- | :----- | :----------- | :---- |
| `std/platform`, `std/process` | the platform layer: system calls, over `std/os`, and the target's capabilities | R-308; R-317, `process.Exit` of R-242 | `std/process` P7, single-threaded, R-317 P8, threads P9; `std/platform` P8 |
| `std/file` | the file system | R-224, R-130 | P7, single-threaded; threads P9 |
| `std/arena`, `std/slice` | memory | R-188, R-189, R-328; R-372 | `std/arena` from P3, its `create`, `destroy`, pushes, `scope_begin`, `scope_end` and `reset`, R-188, R-328, trap kind `memory` under the reference mode P3, under AddressSanitizer P7, the rest P9, R-189; `std/slice` P7 |
| `std/wire` | integers and bytes in a slice, for messages | R-431 | P8, with `std/serde` |
| `std/net` | the network | none of its own; `context.network` of R-224, its grant of R-130 | sockets P9, row 9 above; nyangine's `core` part P11, Modules in order |
| `std/clock`, `std/time` | the clock | R-372, R-130 | `std/time` from P3, row 5 above; both whole at P7 |
| `std/text` | strings | R-106 to R-112, R-209, R-281 | P3; `f"..."` P5 |
| `std/list`, `std/map`, `std/set` | dynamic data structures | R-277; `Hashable` of R-226 for `map` and `set` | `std/list` P5; `std/map` and `std/set` P7 |
| `std/keyed` | a table of one value for each value of an enum | none of its own; its documents R-177, R-408 | P7, with `std/map` |
| `std/core` | the prelude | R-258 and the requirements of row 1 above | P1a to P6 |
| `std/math` | math | R-045, R-372 | from P3; whole at P7 |
| `std/cli` | a simple command line parser | R-178 | P7, its part; the quiet 141 on a closed pipe P8, R-317; exits by an error's `exit_code` and `cli.Diagnostics`'s `replay` P10, R-242, R-165 |
| `std/random`, `std/entropy` | random numbers | R-372; `context.entropy` of R-224, R-130 | `random.Nyangine` P1b; ChaCha8Rand and `std/entropy` P7 |

Rows name the order column of the table above. `nya test` runs the base std's tests from P7, so P7, the basic-CLI
milestone, is the base std's; what lands after P7 is its signal, socket, thread and capability parts.

## Porting the engine

### How a module moves

The port writes each module anew in nya, from the bottom of the engine's order, in the new repository's tree: a module
of the std side becomes a `std` module, every other one a module of the engine, `engine/<module>`, which ships along
with the language beside `std`, R-191, and gnyame a program under `games/gnyame/`. Nothing of the C engine is imported,
linked or built here: no mixed C and nya build, no hook in `./build`, no archive of nya linked into C, no layout
`static_assert`s against C modules. A module's tests are ported with it and run under `nya test`. C libraries the engine
uses, SDL3 among them, are called through the shipped bindings and linked from the shipped archives, R-403, R-057.

The engine's port starts now, ahead of its phases, decided by the designer 2026-12-23. Its modules are written into
`engine/` against these specs, `std` and the shipped bindings while the compiler can neither check nor run all of them,
so the work is speculative: a form that later does not compile is fixed in the module, and a C form without a row in the
table of R-190 is a missing language feature reported when it is met. No phase, order or exit criterion moves. A module
written ahead counts as ported only by the rule below, at P12 or P13, and `tests/oracle/pins.nc` names the C commit it
was written from.

The C nyangine is a reference to read and an oracle to run. It stays in its own repository, built by its own `./build`.
`tests/oracle/build.nl` runs its tests and gnyame's headless simulation there, from `simulation_seeds.txt` and
generated seeds, and compares the outputs per seed with the nya build's: a test's results and the state hash after
every step. A module is done when its ported tests pass and every compared seed agrees, R-191. Floats are fixed as
R-042, with no contraction, as nyangine builds with `-ffp-contract=off`. Values compare typed, floats by their bits,
never as printed text, and the oracle compares file by file, so several ports run at once, each against its C twin.

The oracle runs from P3, where the interpreter already runs code, not from P11: each probe compares through the
interpreter before LLVM runs it. The probes are one real nyangine file per phase gate from P1b on, ported by the
table of R-190: P1b a pure leaf, the generator core of `math/math_random.c`, P3 a data-heavy one, an arena and a pool,
P6 one with tagged unions, P9 the job system. Each matches its C twin for 100 seeds.

The C nyangine draws from its own generator and iterates its maps in its own order, while nya's `std/random` defaults
to ChaCha8Rand and its `Map` keeps insertion order. So every oracle run draws from `random.Nyangine`, the port of
nyangine's generator, through `with context.random`, and compares a map as a set of entries, never in order, R-191;
gnyame's state hash at P12 hashes its maps the same way.

The port lands in the new repository, which starts fresh: no freeze tag of nyangine and no rule applying a C fix to
two trees. Each module is ported from nyangine's head when its turn comes, and once ported its C original is no longer
followed: the oracle pins the C commit it was ported from, recorded in `tests/oracle/pins.nc` and built in a
worktree, so a moved C head never changes a ported module's result, and a re-pin is a dated change, R-191.
`project-nya` is the one repository of the language, `std` and the engine; the C nyangine stays in its own
until the port retires it, File system structure.

### Modules in order

| module | lines | tests | needs first | becomes | exit gate |
| :----- | ----: | ----: | :---------- | :------ | :-------- |
| `nyangine-std` | 86 926 | 58 266 | P3 to P9, component by component | `std`, see The standard library, but `synth` and `savediff`, the engine's | P11: every `std` component passes its ported tests and the oracle's seeds |
| `nyangine-core` | 112 176 | 78 435 | threads, R-187 to R-189; `?*T` at C boundaries; SDL3 through `@c_import` for window, input and events; `@c_import` of sqlcipher, Box2D, box3d; compile time literals, R-195 | `std/net`, `std/http`, `std/db` and `std/workflow`, P11; the engine's `world`, `physics`, `asset` and the rest, P12 | P11 for its std side and P12 for the rest: the ported tests pass and give the C build's outputs for 100 seeds |
| `nyangine-renderer` | 46 953 | 21 129 | vectors and matrices, R-045; `f16`, R-199; SDL3 GPU through `@c_import`; shaders written anew as `@shader` functions, R-090 | the engine's `render2d`, `render3d`, `audio` | P12: the headless backend's frame hashes equal C's over gnyame's scenes |
| `nyangine-ui` | 35 708 | 28 585 | function literals as `$` arguments, R-053; compile time themes from `.nc` files converted from nyangine's `.nya` | the engine's `ui` with its presenters | P12: `screen_walk` transcripts and the HTML presenter's golden pages equal C's |
| `nyangine-lib` | 25 605 | 13 284 | unions and patterns, P6; dice and loot tables as compile time literals | the engine's `rules`, `gameplay`, `dialogue`, `story`, `behaviour`, `nav` | P12: gnyame's gameplay replays equal C's |
| `nyangine-app` | 15 840 | 6 516 | hot reload, R-018, replacing `src/main.c`'s reload host; `@c_export` with `build.c_header` replacing the C ABI; `std/sim` replacing `testing` | the engine's `app` | P12: gnyame's entry point is nya and reloads under `nya run` |
| `nyangine-plugins` | 18 734 | 11 645 | optional linking for Steam and Discord; curl, Lua and SMTP through `@c_import` | one `plugin/<name>` of the engine per wrapper | P13: each wrapper's examples run; Steam loads when present |
| `nyangine-debug` | 13 074 | 4 231 | DWARF, error traces and perf maps, P10 | the engine's `debug`: overlay, console, flame graphs, inspector; `debug.print`, R-161, stays in `std/debug` | P13: the debug window's `screen_walk` transcript equals C's |
| `nyangine-editor` | 6 684 | 10 711 | everything above | the engine's `editor` | P13: the editor opens, edits and saves a gnyame level identical to C's file |
| `nyangine-build`, `nyangine-pp`, `src/genyarated/` | 84 609 | in their modules | P5's `build.nl`, P8's linker and C, compile time code | `build.nl` functions in `std/build`; reflection, ABI, language bindings, cheatsheet and i18n passes as compile time code | P13: `nya build` builds gnyame from a clean clone of the new repository; `./build`, `nyangine-build`, `nyangine-pp` and `bootstrap` stay with the C nyangine |
| gnyame | 54 177 | 9 091, in `examples/gnyame/tests/` | renderer, ui, lib and app ported | `games/gnyame/`, a nya program | P12: its headless simulation gives the C build's state hash per seed over `simulation_seeds.txt` and 100 generated seeds |

The engine's own order puts `plugins` below `debug` and `editor`, and the port follows it. Lines count the tracked `.c`
and `.h` files at the commit; tests count the module's directory under `tests/`, `tests/nyangine-<module>/`, and
gnyame's under `examples/gnyame/tests/`. gnyame's 54 177 lines hold 9 804 of its own generated `src/genyarated/`.

`nyangine-build` and `nyangine-pp` are never ported, R-196. Each job of theirs becomes compile time code, a compile time
literal or a compiler feature as the module it serves moves. The reflection pass goes with `base/reflection`, the ABI
pass with `app`, the language binding pass, generated from reflection over the C ABI for any language, Lua one consumer,
with `plugins`, and packaging (AUR, Flatpak, SteamPipe, Android) becomes
`std/build` functions last. `project.nya`, `.component.nya`, profile, theme and material files, which people edit, are
converted to `.nc`, R-410, read at compile time through `file.embed` and `std/serde`; maps, prefabs, saves, networks and
recordings, which programs write, become `.ns`, R-408, in the binary form where they are large.

## First four weeks

The work happens in the new repository, made from the starter bundle, What is reused. Paths are relative to its root.
Heavy runs go through `fence`. Each week ends with one command, listed in `AGENTS.md`, that passes `cargo xtask ci
full`. The items of a week land in the order listed; no item needs anything of a later week.

### Week 1: skeleton, determinism and tracing

- The skeleton, in its own first commit: `Cargo.toml` with the empty crates and `xtask`, `cargo xtask ci`, `TODO.md`,
  `tests/requirements.toml`, `cargo xtask hash` and `cargo xtask ci`'s open and frozen gate checks of Development, the
  next four items describing them, `tests/requirements.toml` holding the schema of Development's example with no entry
  yet. These are the tooling the gate needs, not P0's implementation. The P0 gate commit follows it, before any other
  week-1 item.
- `Cargo.toml` as a workspace of `crates/harness`, `frontend`, `cli` and `fuzz`, and `xtask`, with `exclude =
  ["fuzz"]`; `backend` and `nya_native` join in week 4, `lsp` and `documentation` at P2, each with its first stage, so
  from `tests/checklist.rs` on no crate holds code without a row. Edition 2024 in `[workspace.package]`,
  `[workspace.lints]` with `rust.unsafe_code = "forbid"`, `nya_native` with its own `[lints]` table, the workspace's
  with `unsafe_code = "allow"`, `clippy::iter_over_hash_type`, `clippy::todo`, `clippy::unimplemented` and
  `clippy::unwrap_used` denied, and the development profile of Source layout; its root the package `nya-tests` owning
  `tests/` and `benches/`, `autotests = false`. `.rustfmt.toml` with `max_width = 120` and `use_small_heuristics =
  "Max"`; `.clippy.toml` with the lists of Deterministic simulation with seeds and faults, unwrap allowed in tests;
  `.gitignore` with `target/`, `out/`, `.devenv/` and `editors/nvim/parser/`, where `:Nya parser` writes `nya.so`. Done
  when a planted call of each listed method, type and macro in `crates/frontend` fails clippy.
- `cargo xtask ci`, the gate of Development, from the first commit: a step the Plan brings later prints `ci: skip
  <step>`.
- `TODO.md` with the header of `AGENTS.md`, P0's timebox 28 days from the first commit.
- `.cargo/config.toml` linking through the devenv's clang driving mold, `linker = "clang"` and
  `-Clink-arg=-fuse-ld=mold`, the profiles of Source layout in `Cargo.toml`, and `[alias] xtask = "run
  --package xtask --"`; no week-1 crate links LLVM. `xtask` with `cargo xtask hash`, the frozen gate hashes of
  Development, and `cargo xtask bench`, which builds `gungraun-runner` into `target/`, and `--check` against
  `benches/budgets.toml`, or against the file `--budgets <path>` names; P0's regression test,
  `r378_bench_check_fails_planted_regression` in `tests/checklist.rs`, copies `benches/budgets.toml` with the lex row's
  `instructions` set to its measured count divided by 1.11 and expects `--check --budgets <copy>` to fail with one `ci:
  FAIL bench` line naming the row.
- P0's gate commit: every P0 gate test, hello at 1, 2 and the host's thread count among them, named `r106_hello_<rest>`
  in `tests/determinism.rs`, written against the public surface of Development: `cli::run`, the public API of
  `crates/harness` and `crates/fuzz`, the mutator among it, `cargo xtask`, the checklist of `tests/checklist.rs` and the
  target functions of `crates/fuzz/src/targets.rs`, with the public API it calls and nothing behind it,
  `harness::not_supported` among it with its final body, which the crash funnel's hook of the `crash.rs` item later maps
  to exit 2, listed in `tests/requirements.toml` with `phase = "P0"`, which `cargo xtask ci` reads from this commit,
  printing `ci: open <test>` for each failing one; the reviewer agent checks them against P0's row before the next item.
- `crates/harness/src/sim.rs`: `Seed`, xoshiro256** seeded through splitmix64 and held to its reference vectors, the
  `FileSystem`, `Clock`, `Environment`, `Console` and `Entropy` traits with a real and a simulated implementation,
  `RealFileSystem` the one way any code touches files; the simulated file system, a `BTreeMap`, injects slow reads,
  `EIO`, short reads and missing files by seed, and resolves a relative path against the simulated current directory,
  `..` folded lexically since no simulated file is a symbolic link. `Processes`, `LocalSocket` and `GitRemote` join
  with their first user. `Platform`, `Platform::real()` and `Platform::simulated(seed, faults)`, Source layout.
- `crates/harness/src/jobs.rs`: the `Executor` trait, `ThreadExecutor` on the persistent pool over `crossbeam-deque`
  and the seeded `SimulatedExecutor`, Parallelism; the lexer's simulation test runs under it.
- `crates/harness/src/trace.rs`: per-thread rings of 32-byte events, size held by a `const` assert, a probe macro that
  opens a span and is the fault injection point, `-compiler_trace out/trace.json` in Chrome trace format.
- `crates/harness/src/log.rs`: the leveled logger and counters in the same rings, `-compiler_log` and
  `NYA_COMPILER_LOG`, R-378.
- `crates/harness/src/crash.rs`: one panic hook writing `out/crash/compiler/<hash>.json` with the command, seed, query
  stack, input hashes and last 4096 events, log events included; `-compiler_fault <probe>` panics there, exits 4 and
  writes the file. The hook maps `harness::not_supported`'s payload, written in P0's gate commit, to
  `not supported yet: P<n>` and exit 2, Development.
- `crates/frontend/src/syntax.rs`, its lexer only: tokens as parallel arrays of kind and start by R-122 and R-262,
  trivia kept, sizes held by `const` asserts; `-compiler_dump tokens`; a unit test, a property test (the tokens' texts
  concatenate to the input), a simulation test (the lexer over files read through the simulated `FileSystem` under
  `SimulatedExecutor`, equal output under 100 schedule seeds), its probe, log event and counters. Week 2 adds the
  parser to the same file; `crates/frontend/src/diagnostic.rs`, the renderer the missing scope line goes through, joins
  the lex row and later each row whose stage reports.
- `crates/cli/src/lib.rs`, `commands.rs` and `crates/nya/src/main.rs`: `cli::run(arguments, &Platform) -> u8`, which
  `main.rs` calls as `process_run`, with its build's metadata and `Platform::real()`, building the executor from
  `-compiler_seed` and `-compiler_threads` after parsing, Source layout; the command table of R-001 with R-178's flag
  forms, `-help`, `-format` and the exit codes of R-337. `version` prints the commit and dirty flag, R-010; `check`
  reads the file through `FileSystem` and reports a missing `scope name;` line from the lexer alone; every other command
  is declared and exits 2 with `not supported yet: P<n>`, the phase the command's requirement is assigned to, R-337.
- `crates/fuzz/`: the skeleton, a byte target over the lexer in `src/targets.rs`, run by `cargo test` over the seeded
  byte mutator's first cut in `src/fuzz.rs`, which week 3 extends over `examples/` and `std/`; its infrastructure row
  names `crates/fuzz/src/**`, the bench `compile_frontend::mutate`, one million mutations, and `tests/fuzz/main.rs`.
- `benches/compile_frontend.rs`, `divan`, reporting time and lines per second, and `benches/compile_frontend_ir.rs`,
  `gungraun`, the instruction-count gate, both `harness = false` over the lexer; a `[stage]` row's `bench` names the
  function of `benches/inputs.rs` that both call, `compile_frontend::lex` naming `inputs::lex`, and the checklist
  calls it once with tracing on. `benches/budgets.toml` with its `[stage.lex]` row and baseline in
  instruction counts, the tool versions and the reference machine; the harness row's week-1 bench is
  `compile_frontend::trace_ring`, one million probe events, and the driver row's `compile_frontend::command_parse`, the
  command table parsing every R-001 line; the bench gate.
- `tests/checklist.rs`: R-378's checklist over the stage and infrastructure rows of `benches/budgets.toml`, every source
  file under `crates/` in at least one row; a crate root holding no item but `//!` and module lines belongs to no row;
  and `cargo xtask structure` fails a source file under `crates/` without its `tests/<crate>/<part>.rs`.
- `tests/determinism.rs`, written in P0's gate commit, passes its one-seed case: two runs of one seed give the same
  event sequence, timestamps excluded; the 1000-seed clause passes once every week-1 probe is in.
- The devenv: `devenv.yaml` pinning nixpkgs, rust-overlay and the devenv modules by revision, `devenv.lock`, and
  `devenv.nix` with every package of Dependencies: Rust stable 1.100.1 with `clippy`, `rustfmt`, `rust-src` and
  `llvm-tools`, the fuzzing nightly `nightly-2026-12-19`, its directory named in `NYA_FUZZ_TOOLCHAIN`, LLVM, clang and
  lld 23.1.7 built from the `llvmorg-23.1.7` release, targets X86, AArch64, RISCV and WebAssembly, with every component
  also as a static archive and `LLVM_SYS_231_PREFIX` exported, the tree-sitter CLI 0.26.9, cargo-fuzz 0.13.2,
  cargo-mutants 27.1.0, valgrind 3.25.1, mold, ripgrep and git. It provides packages and environment alone, no script.
  Done when `devenv shell -- cargo xtask ci fast` passes.
- The week's command: `cargo test --test determinism --test checklist -- --skip hello`, the planted 10% instruction
  regression among them; the hello test stays `ci: open` until week 4. Week 2 adds the parser's
  stage beside the lexer's.

### Week 2: syntax and properties

- `crates/harness/src/intern.rs`: the sharded name interner of Interned ids and arenas, returning `NameId(u32)`. Its
  names live in append-only chunks of doubling size, each an `OnceLock<Box<[OnceLock<Box<str>>]>>` allocated once and
  never moved, its slot owning its name's bytes, so a read is two acquire loads and takes no lock, in safe code; a `Vec`
  behind an `RwLock` or a `Mutex` per shard is the shape to avoid, since 8 threads then parse no faster than one. A
  shard's `hashbrown::HashTable` from name to id sits behind the shard's `Mutex`, taken only on a miss of the per-thread
  cache; reading an id's name takes no lock; measured 3.6 times faster at 8 threads in a prototype (design repo:
  `experiments/mini-a/crates/harness`). Its infrastructure row `[stage.intern]` gates the bench
  `compile_frontend::intern`.
- `crates/frontend/src/syntax.rs`, the parser beside week 1's lexer: nodes as kind, main token and two data words,
  children in `extra`. It parses the P1a core with chains kept flat and `{_}` block operands, and never fails,
  returning the tree and its diagnostics. `check` moves from the lexer to it, and its `[stage.parse]` row brings the
  `parse` fuzz target, the `compile_frontend::parse` bench and the rest of R-378's list.
- `scope name;` parsed as the required first line; a missing one is diagnostic `N0001`, the first golden of week 3's
  `tests/diagnostics/`.
- `editors/tree-sitter-nya/`: the bundle's grammar brought to the first line, `;` everywhere, the lexical structure of
  R-122 and R-262, flat chains and `word {block}` forms, R-007, its highlight query moving to
  `editors/nvim/queries/nya/highlights.scm`, R-402, and `tree-sitter.json`'s `highlights` follows it; `tree-sitter
  generate` with the pinned CLI writes `src/`, never committed and added to `.gitignore` as
  `editors/tree-sitter-nya/src/`, built by `crates/nya_native`'s `build.rs` through `cc` behind its `tree_sitter`
  feature, that crate's LLVM parts arriving in week 4, and loaded there by the `tree-sitter` crate, whose 0.27.3 runtime
  is confirmed to load the generated `src/parser.c`, or the pin moves by a dated decision.
- `editors/nvim/`, built from P0 by the designer's decision: the filetype, `:Nya parser` over this grammar, the
  injection, fold and text object queries beside its highlight query, folds and text objects, and the `:Nya` commands
  over the CLI filling the quickfix list; its parts over the language server, `nya lsp`, semantic tokens and format on
  save, complete when the server lands at P4, where R-402 closes.
- `crates/fuzz/src/generate.rs`: a seeded choice-sequence generator of valid programs over the subset.
- `crates/frontend/src/format.rs`: the lossless reprint, its `[stage.format]` row naming the `parse` fuzz target, whose
  property is the lossless print.
- `tests/properties.rs`: parse, print and parse equal; format idempotent; hand parser and tree-sitter agree on
  generated and mutated input.
- The week's command: `cargo test --test properties`.

### Week 3: fuzzing, diagnostics and benchmarks

- `crates/fuzz/src/fuzz.rs`: an in-tree byte mutator over `examples/` and `std/`; the property is a diagnostic, never a
  panic or a hang. It runs under `cargo test` with a fixed budget, and the `cargo-fuzz` targets on the pinned nightly
  of Fuzzing. `fuzz/`, the `cargo-fuzz` package outside the workspace, depends on `crates/fuzz` by path and
  `fuzz/fuzz_targets/lex.rs` calls `fuzz::targets::lex`, `parse.rs` `fuzz::targets::parse`, Fuzzing, a wrapper
  landing only with its target's body; `cargo xtask fuzz-smoke` runs every wrapper under `fuzz/fuzz_targets/`, and
  `cargo xtask ci full` runs it from this item.
- `crates/fuzz/src/reduce.rs`: shrinks a failing choice sequence, then the tree; writes `tests/regressions/<seed>.nl`
  with its expected output.
- `tests/diagnostics/`: one `.nl` and one `.expected` per diagnostic code, codes prefixed `N`, and
  `tests/diagnostics.rs` running them, R-145. `NYA_BLESS=1 cargo test --test diagnostics` rewrites every `.expected`
  from the current output, and the diff is reviewed in the change; writing them is where cascades show, R-380 (design
  repo: `experiments/mini-b/`).
- `crates/harness/src/jobs.rs`: `jobs::map(items, job)`, the one way a phase runs work: one job per item on the
  persistent pool of week 1's `ThreadExecutor`, results returned in item order, never completion order, so output is
  byte-identical at any thread count, Parallelism. A test injects a panic into 200 of 1000 simulated jobs and gets one
  internal error diagnostic per crash and every other result unchanged (design repo: `experiments/mini-a/`,
  `experiments/mini-b/`).
- `nya develop corpus -lines N -seed S`, hidden, writing a generated corpus to `out/corpus/`: the units `unit_<n>.nl`,
  each a generated program, and the root `main.nl`, which imports every unit and calls its `main`, N lines in all.
- `benches/compile_frontend.rs` reporting lexing, parsing, interning and the fold as separate stages, in lines per
  second beside the instruction counts. A `divan` bench parses one corpus at 1 and 8 threads, and `cargo xtask ci full`
  gates the speedup at 8 threads as `speedup_8` in `benches/budgets.toml`, a wall-time clause written by its first run
  on the reference machine less 10% and ratcheted as instruction budgets are, `speedup_8 = 0` in the `[stage.parse]` row
  until that run writes it, through `jobs::map` over a `nya develop corpus` output.
- `xtask/src/lines.rs`, run as `cargo xtask lines`: the line counter, with the component table of Line budgets and
  each row's paths in `benches/budgets.toml`; a component past its budget fails `cargo xtask ci`.
- The rest of the `cargo xtask ci` checks of Development: red on the parent, the current phase's regression check in its
  worktree, traceability, the days left and the two modes, `cargo xtask ci fast` and `cargo xtask ci full`, through
  `cargo xtask parent` and `cargo xtask trace`.
- The week's command: `cargo test --test properties --test diagnostics --test fuzz`, the last being the target of
  `tests/fuzz/`.

### Week 4: the checker and the first executable

The items land in dependency order, each adding the queries it serves; the hello test passes with the last item.

- `crates/frontend/src/database.rs` and `loader.rs`: salsa with `file_parse`, `file_summary`, `declaration_syntax` and
  `signature_syntax`, over what hello reaches, reading through `FileSystem`; `Program` a singleton input and
  `Database::apply_edit(paths, texts)` the one write path, Salsa, with a fence around it. The loader is the fixpoint of
  Packages and the loader, so each file parses once. The loader's rounds parse their new files through `jobs::map` from
  their first commit; `loader.rs` and `database.rs` are the `[stage.load]` row, fuzzed by `incremental_edit`. The
  toolchain's `std/` is `<directory of the nya executable>/../std` when present, else the `std/` of the checkout it was
  built from, the one holding `crates/cli`; `NYA_STD` overrides both for tests. A single file's project root is its
  directory, and `out/` is written there.
- `tests/incremental.rs`: the query-counter invariant of R-381 over `declaration_syntax` and `signature_syntax`: a
  body edit and an inserted line each execute only the queries R-381 allows, counted from the trace's query events. It
  is the one test that sees a broken firewall, since every answer stays correct (design repo:
  `experiments/mini-b/crates/cli/tests/incremental.rs`).
- `tests/simulation/eio.rs`: the simulated file system failing 30% of reads with `EIO` over 200 seeds; every failure is
  one diagnostic naming the path and its OS error, never a crash or a missing diagnostic, R-380 (design repo:
  `experiments/mini-c/`, where it found a missing diagnostic).
- `std/core.nl` and `std/io.nl`, each opening with its scope line. `std/core.nl` declares `void` and `noreturn`,
  `@lang(.void)` and `@lang(.noreturn)`, and `String` as R-106 and R-107 lay it out, `@lang(.string)`, a struct of
  `start: *u8` and `count: u64`, and a string literal has that type from week 4; R-106's UTF-8 check, escapes and zero
  byte land with it, its other text functions at P3. `io.println(text: String)` writes `text` and a newline through
  `@c_import` `write` to descriptor 1 and `io.print(text: String)` `text` alone, both functions until P5 makes them
  R-209's macros.
- `crates/frontend/src/check.rs`: names, integer types, functions, calls, `let`, `return`, and what hello reaches
  through `std/io.nl`: `String`'s struct and its field reads, `@c_import` declarations and calls over scalars and
  pointers, R-057, string literals in read-only data, R-106, and the `@lang` and `@intrinsic` marks, R-401, R-247;
  untyped integer literals into the integer scalars through `lang.rs`'s native literal mirror, R-310, R-401, held by
  the `language_item` target against its hand-written oracle in `crates/fuzz/src/targets.rs`, run by
  `tests/frontend/lang.rs`; integer operators and `T.(x)` over the integer types that widen into `T`, R-044, as
  `@intrinsic` overloads declared in `std/core.nl`, which also carries `PRECEDENCE`, the groups P1b's pre-pass reads;
  every other integer conversion is a `std/convert` call, R-031. `lang.rs` checks the items hello reaches, `void`,
  `noreturn` and `string`, against their rows; `check.rs` and `lang.rs` are the `[stage.check]` row, fuzzed by `check`
  and `language_item`, each wrapper in `fuzz/fuzz_targets/` landing with its body; it adds the `declaration_signature`
  and `body_check` queries to `database.rs`.
- `crates/backend/src/ir.rs`, `ir/opcode.rs` and `lower.rs`: nya IR over what week 4 checks, `const`, `field`, `load`,
  `call`, `call_c`, `return`, the integer arithmetic, bitwise and comparison rows, `convert` and `convert_wrap`, each a
  row of the opcode table, the one input of `codegen_llvm.rs`; `ir.rs` and `ir/opcode.rs` join the code generation
  row, fuzzed by `codegen` over generated IR, and `lower.rs` the `check` row, whose bench lowers hello, reached by
  `check`, which lowers every success from here. P1a adds its core's opcodes, and P3
  the rest, the verifier and the interpreter; `crates/backend` joins the workspace here, and the `function_code` query
  joins `database.rs`.
- `crates/backend/src/codegen_llvm.rs`: one LLVM module per file at `-O0`, through the LLVM facade of
  `crates/nya_native` with one `inkwell` call path, over nya IR from `crates/backend/src/lower.rs` and `ir.rs`, its
  opcode table holding the rows week 4's checker reaches and growing with each phase, R-347's verifier and full table
  at P3, one module per job of `jobs::map` from its first commit; `crates/nya_native` joining the workspace, the code
  generation row gaining `codegen_llvm.rs`, `link.rs` and `crates/nya_native`; every nya function takes the context
  pointer first, R-315, the `empty_context` temporary; until the `root` item, R-248, lands at P5, `codegen_llvm.rs`
  emits the C `main` symbol itself: it builds the empty context, calls the root file's `main` with it and returns 0,
  marked `// temporary(empty_context): until P5`; `crates/backend/src/link.rs` calling the system `cc`, the temporary
  `system_cc_link` until P8. `inkwell` 0.11.0 and `llvm-sys` 231.0.6 join here, over the devenv's LLVM under the
  version rule of Dependencies.
- `examples/hello/main.nl` and `main.expected` from the bundle, built and run by `tests/examples.rs`, rewritten from
  the bundle's reference over the new CLI, its `nya format +check` case a test listed for R-004 with `phase = "P1a"`,
  open until then, and declared as a target; `build` and `run` work. Until P5 an example directory's root is its
  `main.nl`, its expected output `main.expected`, and a C twin beside it is `main.c`; `tests/examples.rs` runs every
  `examples/*/main.nl`. `tests/determinism.rs`'s hello test, written in P0's gate commit, passes at 1, 2 and the host's
  thread count with byte-identical executables from `nya build` and equal `nya run` output.
- The week's command: `cargo run --package nya --bin nya -- run examples/hello/main.nl`.
- The gate of P0 passes `cargo xtask ci full`; P1a continues with structs, `switch` and `loop` in week 5.

## What v1 holds

v1 is the P11 gate: the language through P10, the bindings of the shipped C libraries, and the std side of The standard
library's cut in nya. The engine, P12 and P13, comes after v1.

The compiler cuts nothing: every target, `none` and `wasm64-web` included, run, watched, tested and debugged through
its runner, shaders with WGSL for the web, bare metal, the JIT, the debugger and record and replay are in v1, decided
2026-12-20, and kept on 2026-12-22 against a proposal to cut the gate to Linux and Windows. The v1 targets are
`linux`, `windows`, `android`, `none` and `wasm64-web`. macOS is out of scope, decided
2026-12-20: nothing in the language prevents a `macos` target later, but it has no phase and no work goes into it,
since a windowed macOS program needs Apple's SDK and signing. What waits is `std` written in nya: templates R-173,
database models R-174 and presenters R-176 come as their modules do; command lines, R-178, come at P7 with the base
std, The standard library.

Vectors up to 512 bits, R-045, stay in v1: LLVM splits a width the target lacks.

Induced shapes, R-237, stay in v1, since `std`'s equality and hashing need them.

Pipelines stay in v1 at no compiler cost: `|>` is `std/core`'s operator, a macro written in nya, R-218. Elided literal
parameters, R-219, stay, and so does the header declaration form, R-256, which `.ni` files and overload sets use,
R-086, R-186.

Injection-safe text, R-172, is `std`, written in nya with the rest. Holes in compile time literals are in v1: each
literal's macro finds its own `{expr}`, R-195, R-281. `b1` packing stays, since the port's components use it.

The message loop of v1 is R-260's: it observes, reports, adds `Builder` requests and may add generated scopes at any
message, a scope added at `.checked` or later opening a new round, R-243, and never adds source text, so Jai's
`add_build_string` stays out. Tag checks and `@check` functions run over it.

Completion inside macro operands, R-255, lands in P5 with the hover of R-272, the language server's last work; hints,
completion of names and imports, R-437 to R-439, are P2's with R-146.

`nya query holes` comes with R-216 in P7, and the long texts of `nya explain`, R-140, come in P7 with the rest of
R-001's commands; `nya fix`, applying R-141's edits, comes in P2 with R-141.

The compiler's compile time destroy, move and alias checks are gone, decided 2026-12-19: the leak checker, R-188, and
simulation find those bugs, and the type checker's line budget is smaller by their share.

The compiler is written in Rust and never hosts itself, decided 2026-12-19.

There is no safe release mode: `release` keeps what R-121 and R-240 keep on and adds no assert, decided 2026-12-20.

## Development

`project-nya` is developed trunk based: every change lands on the trunk in small steps, each passing `cargo xtask ci
fast`, and each finished feature passes `cargo xtask ci full`; a branch lives only as long as the change it carries. The
trunk is `master`, pushed to its remote `origin`, which the designer added, once each change lands. Commits are
conventional commits, `type(scope): summary`, one line, imperative and lowercase.

`cargo xtask ci` is the gate, and "CI" in these specs means it. `cargo xtask` is the one place for project commands: the
devenv provides packages and environment and no script, and a new command is an xtask command. From any other shell it
runs itself again inside the devenv, and under `fence`, whose absence fails it, as `cargo xtask fuzz` does. It has two
modes, the designer's of 2026-12-22: `cargo xtask ci fast` before every commit, on the development build, and `cargo
xtask ci full` at a finished feature, every few hours of work and at each gate, which builds release and runs the
simulation, fuzz and bench tiers against it, since optimizations expose bugs only the shipped build has. `cargo xtask
ci` alone, or with any other argument, prints `usage: cargo xtask ci fast | cargo xtask ci full` and exits 2. A run
takes nothing from the calling shell that steers a test or a build: `cargo xtask ci` first clears every `NYA_*` variable
it inherits but the devenv's `NYA_FUZZ_TOOLCHAIN` and its own re-entry's `NYA_FENCED` and `NYA_CI_DEVENV`, `NYA_SEED`,
which cuts each seed budget to one seed, and `NYA_BLESS` among them; every `CARGO_*` variable but `CARGO_HOME`,
`CARGO_INSTALL_ROOT` and `CARGO_TARGET_DIR`; every flag, wrapper and test setting that rustc, rustdoc, clippy, libtest,
divan, gungraun, valgrind, the sanitizers and `rg` read from a variable; those that point git at another repository or
index; `SOURCE_DATE_EPOCH`; and `LD_LIBRARY_PATH`, which the cargo that runs xtask sets for it. It then resolves the
change's parent commit before a step can write a tracked file, the `xtask` alias passing `--locked` so that building the
command writes none, prints it, `ci: parent <commit>`, and hands it to every check of the change. `cargo xtask ci fast`
runs, in this order: `cargo fmt --check`; the line budgets through `cargo xtask lines`; the budgets the change loosens,
`cargo xtask budgets`: an `instructions`, `instructions_per_byte`, `lines`, `gate_ms`, `budget_ms`, `target_ms` or
`survivors` of `benches/budgets.toml` raised or dropped, a measured count reset to 0 or a `one_mutation_pass_rate` or
`speedup_8` lowered or dropped fails unless a dated Decisions entry the change adds, or a line it adds to one, names its
row, `stage.lex`; the honesty checks below, frozen gate hashes and the `harness::not_supported` calls a search finds
under `crates/` and in the files of the listed gate tests, where a stub stands, a test of the mechanism itself living in
neither; the temporary markers below; the tool versions of `[tools]` on `PATH`; the structure checks of `cargo xtask
structure`: LLVM crates only in `crates/nya_native` from P1a, salsa's macros only in `crates/frontend/src/database.rs`
from P2, every version in `Cargo.toml` an exact `=` pin, the `nya` binary under its size budget, the skill's command
table equal to the CLI's from P5; `cargo xtask archives --pins`: every `vendor/<name>/SOURCE` parses, its trees match
their pins and `xtask/archives.toml` names exactly the archives they build, R-404. These build nothing, so a change they
fail learns it at once. The run then takes its slot, below, and runs: `cargo clippy --workspace --all-targets -- -D
warnings`, and `cargo clippy --package fuzz --lib -- -D warnings`, that crate without a feature; `cargo build --package
nya --bin nya`, the executable cargo names exported as `NYA_BIN`; `cargo test` over every crate's unit tests and every
fast test target with the fixed seed budget, the unlisted tests of every file among them, passing `--exact --skip
<name>` for every test `tests/requirements.toml` lists, and `--no-fail-fast`, so a target that fails hides none behind
it, one that ends without its results a `ci: FAIL` that names it, whatever its exit status; then the listed tests of
each fast target together, `cargo test --test <file> -- --exact <name>...`, each result line classed by the first
honesty rule, a listed test without one, each of a target that `[package.metadata.ci] alone` names, and every one where
the wall-time clauses run or at a gate, run alone and classed by its exit status; `nvim --headless` over `editors/nvim/`
from P0, R-402, a missing `nvim` a `ci: FAIL`, never a skip, the headless test comparing the diagnostics the plugin
receives with `nya check -format json`'s for each file, R-402; traceability and the tier check through `cargo xtask
trace`; red on the parent through `cargo xtask parent`; the frozen gate hashes and the budgets again, since the tree may
have changed while the run waited or worked; and the days left. `cargo xtask ci full` runs the same steps and, before
traceability, `cargo build --release --package nya --bin nya`, `NYA_BIN` then the release executable cargo names; the
reference machine, the host's CPU compared with `[reference_machine]` and no other session's `fence` job running,
exporting `NYA_REFERENCE=1` when both hold and printing `ci: skip reference` otherwise, since the wall-time clauses hold
only on the idle reference machine; `cargo xtask archives --check`, the shipped C archives built twice and compared with
`xtask/archives.toml`, R-404, before the tests that link them; `cargo test --release` over the full tier's targets, then
their listed tests the same way in release; `nya-sim` built in release with the `simulation` feature, which runs through
the simulation tier's tests that spawn it, each a replayable seed, with no flag of its own; `cargo xtask fuzz-smoke`,
every wrapper at once, one core each, 30 s of wall in all, an hour at a gate, once `fuzz/` exists; `cargo xtask bench
--check` against `benches/budgets.toml`; and `cargo-mutants` from P2, so traceability and red on the parent see every
tier's results. Off the reference machine the same steps run and the wall-time clauses skip, so `cargo xtask ci full`
passes on any host. A step the Plan brings later prints `ci: skip <step>`; one that cannot run, its tool failing to
build or its files gone, fails, a search that errors and a `[tools]` row that is missing among them, as does a gate
bench that counts 0 instructions, which measured nothing; and a budget the bench step writes is a line, `ci: bench <row>
budget <n> set to <m>`, a ratio's `ci: bench <row> speedup_8 <n> set to <m>`, since it is to be committed. Every failure
is one line, `ci: FAIL <step> <path or test> <message>`, but that of building xtask itself, which is cargo's own error;
behind the failure of a cargo that named no finding stand the last twelve lines it wrote to standard error, each `ci:
stderr <step>: <line>`, which count as no failure, and for a listed target that does not build they stand before its
tests' lines, `ci: open` ones too; and the last lines print the timebox's days remaining from `TODO.md`, `ci: took <s>`
with each part of the run that took a second or more, the longest first, and `ci: PASS` or `ci: FAIL <count>`; the exit
code is 0 only on `PASS`. A hosted runner may later run the same command; it adds no step of its own. A few runs work at
once on a machine, one for every ten of its cores and at least one, over every checkout of the user, since runs that
share the cores each take as long as all of them; the others wait in the order they came. A run's ticket is a file under
`XDG_RUNTIME_DIR` which it holds locked from its first step that builds to its end, so the kernel frees it however the
run ends, a kill among them. A run that waits prints one line, `ci: waiting until <n> earlier runs end, this machine
works on <slots> at once`; no step's limit, no wall-time clause and no part of `ci: took` counts the wait. The
compiler's builds that a killed run left behind are not counted, and neither is a build outside the gate. A waiting run
is a `fence` job like any other, so a `full` run that starts beside it skips its wall-time clauses.

A gate's run is the `cargo xtask ci full` run made while `TODO.md`'s header holds `gate: <phase>` naming its current
phase, which the agent writes when it runs the phase's exit gate and which a new phase leaves stale, so no mode or
argument is added: `cargo xtask ci full` then prints `ci: gate <phase>` and exports `NYA_GATE=1`, under which every
seeded test runs `harness::sim::GATE_SEED_FACTOR` times its fixed seed budget, a hundred, every fuzz test ten times its
input budget, R-378's million inputs becoming ten million, and `cargo xtask fuzz-smoke` runs each wrapper an hour, the
long run the removed nightly mode held. `cargo xtask ci fast` ignores the line.

A test target's tier is read, never judged: the `[[test]]` targets of the root `Cargo.toml` that `[package.metadata.ci]
full` names are the full tier, which only `cargo xtask ci full` runs, in release: the simulation tier,
`tests/simulation/` and `tests/determinism.rs`, the fuzz tier, `tests/fuzz/`, and every target holding a test that
spawns `NYA_BIN` or `nya-sim`, `tests/golden.rs` among them, whose run cases spawn `NYA_BIN`, and `tests/cli/`, whose
executable tests do. Every other target and every crate's unit tests are the fast tier, unit, property and golden tests,
which both modes run on the development build. The tier check, part of `cargo xtask trace`, fails a name in that list
that is no target, and a file under `tests/` naming `NYA_BIN` or `nya-sim` whose target is fast; a new target is fast
unless its change adds it to the list. `[package.metadata.ci] alone` names the targets whose listed tests run one at a
time, never together. A listed test that exists only under `--cfg shuttle` is named in `[package.metadata.ci] shuttle`:
both tiers leave it out, and `cargo xtask ci full` builds its target in release with `RUSTFLAGS="--cfg shuttle"` into
`target/shuttle/` and runs it there. `cargo xtask ci` passes its mode to every test as `NYA_CI`, `fast` or `full`, a
test run without it, as the weeks' commands run, reading `fast`: a seeded test runs its fixed seed budget and a fuzz
test its fixed input budget in either mode, in a gate's run a hundred times the seeds and ten times the inputs, and a
wall-time clause runs only under `full` with `NYA_REFERENCE=1`, printing `ci: skip <test> wall time` otherwise, which
`cargo xtask ci` relays.

Red on the parent, `cargo xtask parent`, runs in a worktree at `target/parent`, built with the trunk's
`CARGO_TARGET_DIR` so dependencies are not rebuilt. The change is everything `origin/master` does not hold, committed or
not, so its parent is the commit where `HEAD` left `origin/master`. With no commit beyond it, or in a repository without
a remote, which prints `ci: skip landed`, the parent is `HEAD` while a tracked file differs from it and `HEAD^`
otherwise, untracked files alone leaving the last commit in the change. A history that cannot say what landed fails: a
shallow clone, a remote whose `origin/master` was never fetched, and a `HEAD` sharing no commit with it. `cargo xtask
ci` resolves the parent at its start. The frozen gate tests and the budgets are compared between the parent and the
working tree as its files stand, by the Decisions entries added between the two, and beside that at each unlanded commit
against each of its parents and at the edits against `HEAD`, for what a later commit hides, an entry counting there only
while the tree still holds it. What landed is never judged again, since it passed its gate and no later commit can mend
it: with nothing beyond `origin/master` both print `ci: skip change, nothing differs from origin/master` and hold the
hashes against the tree alone. Red on the parent judges one tree against one commit and says less: a test that one
unlanded commit turned green and a later one broke is red on the parent, so it stays `ci: open`; and at `origin/master`
it sees the last commit alone, neither the tests of a commit pushed with it nor that the source its test exercises came
in that commit, so only the run before the push judges a change of several commits. A listed test of any phase, a later
one's too, that failed in the run and passes on the parent, the parent's own test run against the parent's code, fails
it as a regression, unless a dated Decisions entry the change adds, or a line it adds to one, names it, which prints
`ci: decided <test>`; a test that moved is run where the parent has it. A test that runs out of time there or has no
result, or a target of the parent's own that does not build, fails too, since it says nothing. A shuttle test runs there
under `--cfg shuttle`, as on the change. A test for a fixed hang bounds its own time, so that it fails on the parent
instead of running into the limit. A test is added when no test of the parent in its target has the last segment of its
name and none has its body, its tokens hashed as the gate hashes are, so a test renamed or moved is not added. A test
the change adds under `tests/` runs against the parent's code, the change's `tests/` and `[[test]]` targets laid over
the parent's tree, and one that passes there is vacuous: it fails the run, `ci: FAIL parent <test> is vacuous, ...`,
when the change also touches a source outside `tests/`, a file under `crates/`, `std/`, `xtask/`, `fuzz/` or `editors/`,
and a change of tests alone gets the report `ci: vacuous <test>` without failing; a unit test inside a source file
changes with its code and has no parent to run against. `cargo xtask ci fast` checks the fast tier's tests, `cargo xtask
ci full` the full tier's too, in release, with the parent's own release `nya` as `NYA_BIN`. `cargo xtask ci fast` ends
by counting the listed tests it did not run, by target, `ci: not run ...`; whoever lands on it runs `cargo xtask parent
--tier full`, which runs the full tier's listed tests on the change and judges them and the tier's added tests against
the parent, both on the development build with the fast budgets, the shuttle tests left to `cargo xtask ci full`.
Traceability, `cargo xtask trace`: every id `tests/requirements.toml` lists is a requirement the three specs define
once, and each listed test is a `#[test]` function of a declared target, tagged with a phase of the Plan whose row
closes its requirement; a tick holds only while every listed test of its requirement passes in the run, and under `cargo
xtask ci fast`, where the full tier does not run, a tick held by a full-tier test prints `ci: skip trace` and is checked
by `cargo xtask ci full`; every requirement a phase's row closes, up to the current phase, lists a test of that phase,
so a gate naming no test fails; and no exit gate up to the current phase names a harness item, a backticked bench, test,
fuzz target or xtask command, that only a later row's harness column adds.

The reference machine is the development desktop: AMD Ryzen 9 9950X3D, 16 cores and 32 threads, 64 GB, Linux as
installed, idle, no other session's `fence` job running. P0's gate takes 2 CPU hours; each later gate's CPU hours are
written with its gate tests and reviewed with them. The schema of `benches/budgets.toml`, by example:

```toml
[reference_machine]
cpu = "AMD Ryzen 9 9950X3D, 16 cores, 32 threads"
memory_gb = 64
[tools]                         # exact versions on PATH, provided by the machine
tree_sitter = "0.26.9"
cargo_fuzz = "0.13.2"
cargo_mutants = "27.1.0"
valgrind = "3.25.1"
llvm = "23.1.7"
[stage.lex]                     # one row per stage, R-378
sources = ["crates/frontend/src/syntax.rs"]
bench = "compile_frontend::lex"          # divan
gate = "compile_frontend::lex"           # gungraun, run at one thread
instructions = 0                         # 0: unmeasured, the first run writes the count; 10% above fails;
                                         # [stage.query] and [stage.outline] have instructions_per_byte in its place
fuzz = "lex"                             # a target may serve several rows
tests = { unit = "crates/frontend/src/syntax.rs", property = "tests/properties.rs::lex_lossless",
          simulation = "tests/simulation/main.rs::lex_schedules" }
probes = ["lex"]
log = ["lex.file"]
counters = ["lex.tokens", "lex.bytes"]
dump = "tokens"
[stage.harness]                 # an infrastructure row: sources, a bench, tests
infrastructure = true
sources = ["crates/harness/src/**"]
bench = "compile_frontend::trace_ring"
tests = ["tests/determinism.rs"]
[speed.hot_reload_rebuilt]      # a wall-time row, R-014, R-016: a gate holds under gate_ms, a target is reported
gate_ms = 8                     # against target_ms; its bench prints `bench <row> wall_ns <ns>`
[speed.hot_reload_executable_rewrite]
target_ms = 60
[bench.hot_reload]              # a bench beside the stages: benches/hot_reload.rs and benches/hot_reload_ir.rs
bench = "hot_reload::session"            # <file>::<input>, timed by -wall and counted by gungraun at one thread
instructions = 0
[component.type_checker]        # Line budgets: one row per row of the table, its paths that table's column
lines = 24000
paths = ["crates/frontend/src/check.rs", "crates/frontend/src/lang.rs", "crates/frontend/src/layout.rs",
         "crates/frontend/src/exact.rs", "crates/frontend/src/check/**"]
[gate.P0]
cpu_hours = 2
tests = { "tests/diagnostics.rs::r145_runner_reads_every_golden" = "xxh3-128 hex of the test's tokens" }
[mutants.frontend]
survivors = 0.0                 # the surviving share, from P2
files = ["crates/frontend/src/check.rs", "crates/frontend/src/check/*.rs",
         "crates/frontend/src/resolve.rs"]              # the sources cargo-mutants mutates
[diagnostics]                   # R-309's one-mutation suite, from P2
one_mutation_pass_rate = 0.9    # the pass rate's budget, raised by dated decisions
rename_candidate_rate = 0.0     # per rename, the share whose candidates hold the original name, tracked
```

And of `tests/requirements.toml`:

```toml
[R-145]
tests = [
    { test = "tests/diagnostics.rs::r145_runner_reads_every_golden", phase = "P0" },
    { test = "tests/diagnostics.rs::r145_every_code_has_golden", phase = "P2" },
]
```

A test entry may hold `slow_while_open = true`, for an open test that runs for minutes before it fails. While its phase
has not passed, `cargo xtask ci fast` runs it in a process of its own, kills that process and its children after 60 s
and prints `ci: open <test>, stopped after 60 s`: whether it passes is then unknown, so for a tick it counts as failed.
No other test is stopped at this limit, and `cargo xtask ci full` stops none at it, a gate's run among them. The mark
goes with the test's first pass: one within the 60 s fails `cargo xtask ci fast`, and one that takes longer is found by
`cargo xtask ci full`, which prints `ci: slow <test> passes, ...`. Red on the parent takes a marked test that failed or
was stopped under `cargo xtask ci fast` as red there when the parent's own list marks it, `ci: skip parent <test>`, and
else runs it there to its end, so a mark cannot hide a test that passed.

A test entry may hold `slow_passing = true` instead, for a test that passes and runs for minutes. `cargo xtask ci`
starts it in a process of its own before the listed tests of the first debug target, never stops it but at a hanging
test's limit, and waits for its result after the `nvim` step, so no release build, wall-time clause or `cargo xtask
bench` runs beside it. Its result counts as every listed test's does. In release, where the wall-time clauses run, at a
gate and in a target that `[package.metadata.ci] alone` names, it runs as the tests beside it do.

`[tools]` grows with the phase whose harness column first runs a tool, and that tool joins `devenv.nix` in the phase
before: `spirv-val`, lavapipe, Chromium and Firefox before P3, the runners of R-287 before P8; `neovim` 0.13.0 is in
`[tools]` and the devenv from P0, R-402, by the designer's decision. Coverage uses the devenv's `llvm-tools` component
of the pinned stable through `cargo xtask coverage`.

Nothing is versioned, tagged or released until the compiler is finished; a build is named by its commit, R-010. The
one version the language will have is the edition of R-293, at v1.

Agents write most of the code, and an agent team regresses on every change once its suite is loose. So an agent task is
well-formed only when it carries a mechanical verifier: a failing test, a seed, a golden file or an oracle comparison,
stated in `AGENTS.md`. Agents run in any number; every heavy build or test runs through `fence`. The oracle works per
file, R-191, so ports parallelise as a C compiler's agents did under GCC's per-file oracle. CI prints one grep-able line
per failure, runs fast before every commit and in full, in release, at each finished feature, and reports each change's
line budget diff, so a reimplementation of existing code shows as a budget diff.

Everything is built properly from its first commit: no quick hack, no stub that fakes a result, no special case
where a spec names a mechanism, no `todo!()`, `unwrap()` or "fix later" standing in for handling, no disabled or
ignored test, no budget raised to pass. What a phase does not reach yet is unreachable or a reported error naming the
phase that brings it. A reviewer fails a change holding a shortcut.

A temporary the Plan orders is no shortcut: it is a row of the table below, marked at each place in code with `//
temporary(<name>): until P<n>`, and `cargo xtask ci` fails a marker that no row names, a row whose phase has passed, and
any other `TODO`, `FIXME`, `XXX` or `HACK` under `crates/`, `tests/`, `xtask/` or `std/`. `[workspace.lints]` denies
`clippy::todo`, `clippy::unimplemented` and `clippy::unwrap_used`, `.clippy.toml` allowing unwrap in tests, and `cargo
xtask ci` fails an `#[ignore]` test.

| temporary                 | removed at | by                                                                         |
| :------------------------ | :--------- | :------------------------------------------------------------------------- |
| `system_cc_link`          | P8         | lld in `nya`, R-011                                                        |
| `orc_target_process`      | P10        | `std/hot`'s executor, gated by the protocol differential                   |
| `empty_context`           | P5         | `std.Context` laid out from tags, R-175, and the `root` item, R-248        |
| `type_substitution`       | P3         | the interpreter                                                            |
| `literal_hook_lists`      | P5         | the prelude's `(.{ _ })` hooks run by the interpreter, R-280                |
| `println_function`        | P5         | R-209's `io.println` and `io.print` macros                                 |
| `println_write_results`   | P7         | the own exits of `println` and `print` through `context.processes`, R-224, 141 on a broken pipe and 74 on another write failure, and the short-write loop |
| `emitted_trap_handler`    | P7         | the handler's API: `@crash_handler` and its default in `std`, R-121 |
| `devenv_c_headers`        | P8         | the C headers `nya` ships per target, R-011, R-013; until then `nya bind` reads the devenv's glibc's, for `x86_64-linux` alone |

The golden document, `tests/golden/language.md`, holds every feature and use case of the language as cases, each
tagged with the phase that delivers it, and its runner, `tests/golden.rs::golden_document_cases_of_the_phase_pass`,
runs every case of the current phase of `TODO.md` and of each earlier phase, printing one `golden: FAIL <case>
<field> expected <x> got <y>` line per difference and `golden: <n> run, <m> passed, <k> waiting for a later phase`.
A case's `stderr:` section closed by a `| ...` line compares only its leading lines and accepts any further ones, so a
trap or a failing `main` lists the first line R-121 and R-242 fix, the trap line or the chain's head, and leaves the
frames after it open; `| ...` in any other place is a malformed line. A case compares a diagnostic's message only where
a requirement quotes it, backticks included and its placeholders filled by the case's own names, or where the case's own
code reports it, through `build.report` or a check; every other text is the renderer's, a reviewed diff under R-145, and
the case names severity, code and location alone. Each phase's exit gate requires every case of that phase to pass, and
so every case of the phases before it. A case of a `std` library the Phases table gives no row, R-172 to R-174, R-176
and R-379, is `phase: std`: the runner counts it as waiting and never runs it until the designer gives its module a row.
Beyond source files and the five compared sections, the format holds what a reader of the language expects to see:
metadata fields `submodule: <path> <commit>`, `offline` and `host: -<runner>`; blocks `text path=`, `link path=` and
`gitconfig`, and `remote=<host>/<path>@<tag or commit>` on a source or text block for the simulated remote; a case with
files under `vendor/<host>/<owner>/<repo>/` run inside a git repository holding them as a committed submodule; a block's
file as its lines each ending in `\n`; and the expected sections `stdin:` and `files:`, the `summary` event's `counts:`
and `~ <regex>` lines matching one whole output line, each stated in the document's header and parsed by
`tests/golden.rs`'s own tests. A case whose setup the runner's platform cannot give yet fails naming it once its phase
is reached. What the format does not hold is tested in its requirement's own tests, listed in `tests/requirements.toml`
with that phase's gate tests: the message sequence across schedules, P5's harness, R-260; an error union's tags numbered
in sorted name order, a checker unit test of R-253, the golden cases holding only that both orders are one type; `nya
test +affected`, `nya watch +test` and `testing.main`'s `input` across runs, R-009; the restart of the runner on `none`
and `wasm64-web`, R-287's target tests, R-207; a broken pipe's exit 141, a failed write's exit 74 and `terminal.color`
under `NO_COLOR`, `FORCE_COLOR` and a terminal, R-317's tests over the simulated `FileSystem` with faults; and the
language server's mark on every `@allocates` use, the LSP suite, R-193.

Five rules keep agent-written code honest, `AGENTS.md` pointing to them, each checked by `cargo xtask ci`:

- A phase's gate tests are written first, in their own commit before any of its implementation, and a fresh-context
  reviewer agent checks them against the requirement text; their ids and the hashes of their token text are in
  `benches/budgets.toml`, one hash per test function: `cargo xtask hash` hashes the item text of each test
  `tests/requirements.toml` lists, its tokens with comments and whitespace dropped, keyed by the test's id, so a later
  phase adds tests to the file freely. The designer may review them at any time. A change to a hashed gate test fails CI
  unless it carries a dated decision: in the change, and in each of its commits that has not landed, a listed test
  rehashed, tagged with another phase or listed no longer needs a dated Decisions entry the change adds, or a line it
  adds to one, naming it, and a hash standing for a test its phase does not list fails. A gate test is committed open:
  the commit holds the phase's gate tests and the public API they call, each body returning the reported error `not
  supported yet: P<n>`, so they compile and fake nothing; a body that cannot fail calls
  `harness::not_supported("P<n>")`, the one allowed panic: it panics with the payload `NotSupported("P<n>")`, which the
  crash funnel's hook prints as `not supported yet: P<n>` and turns into exit 2 with no crash report, and which fails an
  in-process test as any panic does, never ending the test binary; and `cargo xtask ci` fails such a call once its phase
  has passed. A gate test drives only the public surface: `cli::run`, the fuzz targets, the public API of
  `crates/harness` and `crates/fuzz`, the mutator and the job graph and trace sequences of P0's harness clauses among
  it, `cargo xtask`, the R-378 checklist of `tests/checklist.rs` and the API of a later phase's crate. `cargo xtask ci
  full` runs every test `tests/requirements.toml` lists, `cargo xtask ci fast` those of the fast tier, and `cargo xtask
  ci` reads each listed test's result from its own result line, a pass counting only from a test process that exited 0;
  a failing one tagged with the current phase of `TODO.md` or a later one prints `ci: open <test>` and does not fail the
  run, and one tagged with a passed phase fails it. A listed test of any phase that passes on the parent commit and
  fails on the change fails the run unless a dated Decisions entry the change adds names it, checked in the parent
  worktree the red-on-parent check builds. A phase writes all its gate tests in that commit, P0's hello at 1, 2 and the
  host's thread count of week 4 among them.
- A change adding a test for a fix or feature runs that test against the parent commit; one that passes there is
  vacuous, and fails the run when the change also touches sources outside `tests/`, a fix or feature whose test never
  failed, while a change of tests alone, a test tier or a characterization test over code that already works, has it
  reported.
- `cargo-mutants` runs in `cargo xtask ci full` over the checker, resolver, expansion and lowering from P2; each crate's
  surviving mutant share is a budget in `benches/budgets.toml` and may not rise.
- `tests/requirements.toml` maps each R-id to the tests that hold it; a tick, `- [x]`, is valid only when every listed
  test passes, checked against the three spec files.
- No emitted function carries `nsw`, `nuw`, `exact`, `inbounds` or `noundef` without a nya check before it in its
  block, so `-O2` has no poison to exploit that `-O0` hides.

The interpreter and the lowering are separate agent tasks, each briefed with the requirement text, never the other
implementation, so one misreading does not become two agreeing executors.

Each phase has a timebox in `TODO.md`'s header, `timebox_days`, set by the designer when the phase starts, P0's 28 days
from the first commit, with the designer's own time for gate review, probe stops and decisions counted beside it,
`designer_days`; `cargo xtask ci` prints the days remaining from `started` beside the designer days. At twice the
timebox the phase stops for a dated decision that cuts, splits or extends it, and `cargo xtask ci` fails until
`TODO.md`'s header carries it as `timebox_decision: YYYY-MM-DD`, dated on or after the day twice the timebox was
reached.

## Rollout and rollback

### Rollout

The language has no users, so the compiler rolls out to nobody. The glyphs repository is frozen at its last commit and
kept as reference; nothing in it is maintained. At the freeze, `rg -l 'R-[0-9]{3}'` finds requirement ids only under
`docs/`, `handoff/` and `notes/`.

The engine rolls out module by module. A module, one written ahead too, counts as part of `std` or the engine only once
its ported tests pass and the oracle's seeds agree. The C nyangine keeps building and shipping from its own repository
through `./build`, untouched by the port, so it never waits on the port.

### Rollback

- A compiler phase reverts with `git revert` of its changes; each phase lands as revertible changes with its gate.
- A ported module rolls back with `git revert` of its changes in the new repository. The C nyangine is never changed
  by the port, so nothing there rolls back.
- A language decision rolls back through the decision log: a new dated entry states what was undone and why.
- A budget regression past 10 percent fails `cargo xtask ci full`, so it never passes a finished feature or a gate; a
  commit between two full runs that regressed is fixed or reverted before its feature finishes.

## Gaps

LLVM lowers a 256 or 512 bit vector, R-045, to AVX2, AVX-512 or SVE where the target has it and splits it where it does
not. On the GPU only vectors of up to four lanes exist.

Every build is a module per file, `release` at `-O2` from P3; ThinLTO release units join at P10, R-069. A clean debug
build is slower under LLVM alone than it was planned under Cranelift: 3 to 6 s at a million lines on 8 cores, LLVM and
a serial link with DWARF taking most of it. Measured 2026-12-22 at 4.9 LLVM instructions per line, LLVM's CPU projects
to about 0.85 s on 8 cores and the link to about 60 ms at 1M lines, inside the target; the risk is real code's LLVM
instructions per line, which P1a measures with lld's DWARF link of the 1M corpus, so far only extrapolated. P4
measures the build against the 3 s target and the 6 s gate. A miss of the gate moves `debug` to TPDE,
R-294, and a second miss raises the gate only by a dated decision. TPDE's supported LLVM majors are checked against
the pin when P1a starts; if they trail, R-294's fallback records the major it needs.

The no-overlap check of R-087 is a run time check only. Its cost on hot calls is unmeasured until P6. The scoped alias
metadata it allows is the one aliasing fact nya gives LLVM; whether it buys speed is measured at P10, and the P10
differential holds it to the same output as `-O2` without it.

A browser is possible but not a goal. Its DOM and script heap would be handles into arenas, R-187, with a tracing
collector written as a library, since the language has no garbage collector.

Every unticked requirement belongs to the phase that names it in Phases, except the `std` libraries of R-172 to R-174,
R-176 and R-379, written in nya once the compiler exists.

A pointer kept past an arena reset is caught in `debug`, `test` and `fuzz` by AddressSanitizer poisoning the reset
arena, R-188, and only where the capability table has a sanitizer; release tracks no raw pointer. The simulated thread
schedule orders locks and atomics, the crossings of `context.threads`, and plain stores another thread may see are
checked by the happens-before race detector, R-297, never by the compiler or an assert. Its instrumentation costs a
`test` build up to 10x; P9 holds it inside that on `benches/runtime_release`. C code is not instrumented, so a race
inside a C library or on an `Atomic` field C writes stays outside the guarantee. The weak memory model of R-202 is
C11Tester's sampling, not exhaustive model checking, so a weak outcome rarer than its seed budget can pass.

The prototype's gap notes are gone with the prototype. The note that it ends statements at a newline was already stale:
its parser and `examples/hello/main.nl` use `;`.

Until P8 the executable is linked by the system `cc` against the C library, and `std/io` writes through `@c_import`.
From P4 `std/hot` holds a `debug` program's safe points, slot swap and token check; until P10, when it takes them over
with `Result` and system calls, ORC's memory mapping and relocation in the program are LLVM's `OrcTargetProcess`, C++
linked through `crates/nya_native`.

Every executor's input comes from `CheckedBody`, the IR lowered from it or the interpreter's bytecode compiled from
it, so a checker bug gives each of them the same wrong program. The oracles that never
read it are the generator's typed model and its C twin from P1a, the brute-force overload resolver, a permanent fuzz
target from P2, the hand-written expected output of every example, the tree-sitter grammar and the C nyangine per
seed. There is no second checker.

Salsa's `shuttle` feature puts its readers' locks under seeded scheduling from P2; a writer cancelling readers panics in
salsa's shuttle shim until the one-line poison fix sent upstream is released, and until then output hashes across
thread counts cover that case, Deterministic simulation.

Two-pass resolution, R-282, is polynomial in an expression's size and its candidates, but its constant over untyped
literals and widening, R-261, is unmeasured. P2 measures parameter overloading first; P6 gates return types with the
overload fuzzer and the frontend budget. Indexing and slicing choose by place from P1b, before P6, so P1b resolves the
read and write pairs that differ only in pointer mutability, R-278, and nothing else by return type.

An expansion per `if` and `for` costs memory and body-check time; the template expansion row of Speed and memory
budgets is a target at P2's 1M-line run. Measured 2026-12-22 on a prototype with generics and `std` templates (design
repo: `experiments/mini-d/`): an expansion copies about 13 nodes, and expanding and checking every body ran at 690k to
728k lines/s, 1.45 s at 1M lines on one core, twice P2's 0.7 s gate, while it held a full expanded copy per body.
Should P2 miss, the prelude's templates lower straight in lowering, kept equal to their text by a differential test.

LLVM, clang and lld come from the project's devenv, built from the `llvmorg-23.1.7` release with the static archives
beside the shared library, Dependencies, so the static build P8 needs is there from week 1. Moving the nixpkgs revision
in `devenv.yaml` rebuilds them at the same release; only a dated decision moves the pin.

Three tiny compilers of 7.5k to 10k lines each built the P1a slice from these specs on 2026-12-22 (design repo:
`notes/2026-12-22-tiny-compilers/COMPARE.md`), and four of their numbers stay open. None emitted DWARF, so every debug
build and link figure they gave is a lower bound until P1a's DWARF link of the 1M corpus. Their peak memory, 208 to
324 MB at 110k lines, projects to 1.9 to 3.0 GB at 1M from a slice without generics, expansions or `std`, so the cold
build peak is a 3 GB target that P4 sets from P0's per-row breakdown; a later prototype with generics, expansions and
`std`, without DWARF, peaked at 2.2 GB at 1M lines, three copies of each declaration 70% of its accounted memory. Locals
as stack slots gave 5 LLVM instructions per line and 105k lines/s in one attempt and 174k lines/s in another, so slots
against SSA values stays unsettled; LLVM instructions per source line is the gated number from P1a, and a miss there
decides it. Diagnostics of every file after one edit took 1.3 to 1.95 ms at 110k lines, 12 to 19 ms projected at 1M,
which is why `nya watch`'s whole-program diagnostics run off the edit path through one root per file.

nyangine keeps changing during the port. Its phase 2 restructure and its smaller-code pass both move files; a module is
ported from the head of its day, later C changes to it are not carried over, and the oracle builds the commit it was
ported from, R-191.

# Decisions

Every design decision, dated, newest last. Each entry states the decision, what it reversed and what was rejected, with
the reason. An entry that a later one fully reversed is merged into the later one as "first A, then B since date", its
rejected alternatives kept. A decision taken by the designer is plain; one the agent proposed says so and names what
confirmed it. Requirement ids point to where the rule lives now.

- 2026-12-18: statements and declarations end with `;`, as in Jai. First `;` followed Zig's rule, after every
  declaration but never after a function body; since 2026-12-18 it follows every declaration, functions included,
  since a function is a `const` value, R-027, R-210. Reverses the agent's newline rule. Rejected: Go's newline rule
  (the designer's call), Jai's rule of no `;` after any `}` (whether a line needs one depends on how its value looks),
  and first `;` after function bodies (noise on every function).
- 2026-12-18: `.` both reaches into a namespace, `io.print` and `ShapeKind.circle`, and reads a field. A name in scope
  is a scope, a type or a value, never two of them, so the reader knows which `.` it is. Rejected: `\` (no precedent
  outside PHP), `::` paths with Zig's `const` and `var` (gave up `name :: value`, itself dropped since), `->` (reads as
  C pointer access).
- 2026-12-18: struct fields have no visibility, every field is public, and `pub` on a top level declaration exports it.
  Reverses the agent's `private` fields. Rejected: an export list at the top of the file (a second place to edit for
  every declaration).
- 2026-12-18: a module is a file, since 2026-12-18 a scope, R-238. Reverses the agent's module per directory.
- 2026-12-18: most code runs at compile time as well as at run time, as in Jai.
- 2026-12-18: targets are trivial to add, and executables are statically linked. A program with a window or the GPU
  loads the system's own shared libraries, since GPU drivers ship only as shared libraries; CLI and server programs stay
  fully static, R-011 (proposed by the agent, adopted in R-011). Targets are 64-bit only. Rejected: fully static
  everywhere (no GPU on Linux), bundling SDL as a shared library (a file beside the program).
- 2026-12-18: a program is one file, or a directory with `build.nl`. Rejected: a directory building its `main.nl` (a
  third entry form).
- 2026-12-18: shaders are written in nya; formats beyond SPIR-V come from SDL_shadercross, linked into `nya`, first
  past v1, in v1 since 2026-12-20, R-090, R-094. Rejected: Vulkan only (macOS then needs MoltenVK as a dynamic
  library beside the program, which breaks the static executable), calling the `shadercross` executable (users
  would install it), `naga` (a second translator where SDL_GPU already uses SDL_shadercross), WGSL (no WebAssembly
  target to use it then; with `wasm64-web`, WGSL through `naga` since 2026-12-20, the review's decisions).
- 2026-12-18: a feature stays only if it buys compile time safety, analysability or testability. Sugar that adds a
  second way to write something goes.
- 2026-12-18: the compiler knows strings and characters. A double-quoted literal is a `String`, the one string type,
  whose values differ only in where their bytes live and whether they may be written; `String` is PascalCase since
  2026-12-19, R-210. Writes into a `mut String` keep the encoding by going a `char` at a time through `std/text`, and
  `for` over a `String` walks `char`s, the bytes being a conversion. Rejected: a read-only `String` with `*mut [u8]`
  for editing (contradicts the one string type), byte writes into a `mut String` (breaks UTF-8), a type annotation on
  the loop variable choosing the walk (behaviour from an annotation).
- 2026-12-18: no async. Concurrency is threads running jobs over batches, and I/O is effects as data: the core returns
  requests, the platform layer submits them in batches and hands completions back as input to the next step. Rejected:
  async and await (colours every function, hides control flow and allocation), coroutines and green threads (hidden
  stacks, a scheduler the reader cannot see).
- 2026-12-18: the language as a whole is coherent: one shape for each idea, every rule consistent with the others. It
  supports what the style guides ask, `notes/2026-12-18-style-guides/RESEARCH.md`.
- 2026-12-18: the compiler builds millions of lines per second from the first phases on, and hot reload works out of
  the box. Speed and reload come before the language grows, so every later feature is built inside the budget.
- 2026-12-18: the forms `overview.nl` uses are the language's: `'c'` literals, `and`, `or` and `not`, anonymous struct
  literals, typed constants and `file.embed`. Two have gone since: `old()` in `ensures` with the proofs, and the
  `default` arm for `case _`, 2026-12-19, R-046.
- 2026-12-18: the type system takes from Rust and OCaml: optional and result as library unions, checked generics
  through `requires`, read-only pointers, phantom type parameters, exhaustive struct literals, `noreturn`, `if` and
  `switch` as expressions, and compile time tables in the place of functors; destroy checking was in first and is
  dropped since 2026-12-19, R-062. Destructuring patterns
  were first rejected (hidden bindings) and are in since 2026-12-18, R-212. Rejected: Hindley-Milner inference
  (signatures are the documentation), traits (dispatch bound to a type), polymorphic variants (machinery for little;
  their error-union form is in since 2026-12-19, R-253), lifetimes (ruled out earlier).
- 2026-12-18: immutable by default. `mut` marks every writable thing, locals, pointers, slices and strings, `&` follows
  from the declaration, R-047, and `*T` reads while `*mut T` writes. Rejected: mutable locals by default (a second
  rule beside pointers and slices), `*const T` and `*T` as in Zig (the common read-only case would carry the longer
  spelling).
- 2026-12-18: optional and result are read like every union, the tag check flow-proven, R-038. Propagation was first
  `try` at statement start, then the postfix `!` and `?` since 2026-12-18, R-036. Rejected: `if value := optional`,
  `optional else default`, `catch failure`, `null` and the implicit wrap (four extra forms for what a union read
  already does); the implicit wrap is in since 2026-12-18, R-034, the rest stands.
- 2026-12-18: `.{ }` is the one literal, its type from where it stands, R-102. Rejected: `Type.{ }` everywhere (two
  ways).
- 2026-12-18: compile time code is pure and reads files only through `file.embed`. `build.nl` asks for effects as
  `Builder` requests, R-078, R-081. Rejected: compile time file writes and processes (the editor and the build would
  disagree).
- 2026-12-18: the first coherence pass, each part with what it removed:
  - `T.(x)` first only converted between a distinct type and its base; since 2026-12-22 it calls the operator
    `T.(_)`, declared only in the scope of `T` or of the source type, R-044. Rejected: numeric and vector conversions
    by the same syntax (lossy changes without a named rounding), which `std/convert` keeps.
  - `using` is dropped. Rejected: unnamed embedding (a second path to a field; layout is already a field of struct
    type).
  - attributes are one form, a mark and its value before what they annotate, R-073. Rejected: trailing attributes on
    fields and parameters (two places).
  - function values at run time come only through the registry, R-263. Rejected: raw function pointers (inexact call
    graph, no recursion limits, stale after reload).
  - no top level variables, R-210. Rejected: mutable globals (hidden state against simulation and hot reload).
- 2026-12-18: integer division names its rounding. First integer `/` was a named call, then Euclidean `/` and `%`,
  `0 <= a % n < |n|`, from the decision deck, then since 2026-12-18 unsigned `/` and `%` are operators and signed ones
  name their rounding, R-116. Rejected: truncating `/` (the rounding is unstated).
- 2026-12-18: generics are parameters, as in Jai, R-051, R-052, R-071, R-221: `struct(T: type) { ... }` is generic
  over `T`, `Stack(u32, 16)` an instance, and functions bind `$T` from their arguments; `[]` captures, `()`
  parameters, `<>` only compares. First a generic type was only a function returning `type` (rejected then: both forms,
  two ways to write one thing). Rejected: `<>` for compile time parameters (tried and reversed the same day: a second
  parameter list, and `<` ambiguous with comparison), `type Name(T) := struct { ... }` (parameters away from the type
  they shape).
- 2026-12-18: a branch used as a value ends in an expression without `;`, as in Rust, R-061; a function body returns
  only through `return` since 2026-12-19, R-050. Rejected: Zig's labelled `break :label value` (a label for every
  value), a `yield` keyword (a second return-like keyword), implicit returns from bodies (the designer calls them
  Rust's generational fumble).
- 2026-12-18: hot reload patches machine code into the running process through a call table, with safe points, old
  code kept mapped and state migration, R-019, R-029. Rejected: reloading a shared library (breaks the static
  executable, forces code and state apart by hand), restarting with saved state (loses whatever was not saved, slower
  than the budget).
- 2026-12-18: every name is introduced by `const` or `let`, R-210: `const Counter := struct { ... };`,
  `const main := fn() { ... };`, `const io := scope "std/io";`. Types, functions, scopes and shapes are values like
  any other, at file scope and in a body alike, `:=` inferring the type and `: Type =` stating it. First `name :: value`
  with `fn`, then keyword declarations `const NAME :=`, `let`, `type Name :=` and `[pub] fn name(...)`. Rejected:
  `const name = value` (Zig, two keywords for one idea; given up later), `proc` (longer, no gain), `var` for a mutable
  local (`mut` already marks writing), first `const Name := struct { ... }` (a type should read as a type; adopted
  since), `struct Name { ... }` (a second shape per kind of type), Zig's keeping `fn name` beside `const` (two ways to
  name a function), Jai's `name :: value` (dropped for `const`).
- 2026-12-18: every `const` is evaluated at compile time, R-070. Rejected: Jai's `#run` (a second way to say compile
  time).
- 2026-12-18: converting into a distinct type was first allowed only in its declaring scope, R-044, the one way to keep
  "parsed, not built by hand" with public fields (rejected then: conversion from anywhere, which moves unparsed input
  back to review). Since 2026-12-18, on the agent's proposal, confirmed 2026-12-19, a distinct type with a predicate is
  a checked constructor that converts from any scope and stays on in every build, R-154. Rejected: the declaring scope
  only for predicated types (the predicate already is the guarantee).
- 2026-12-18: compile time code runs on an interpreter over the typed program. Rejected: a Cranelift JIT (host sizes
  leak into cross builds, no step budget, a crash takes the language server down).
- 2026-12-18: `std` talks to Linux through system calls, to Windows through `kernel32`, and first to macOS through
  `libSystem`, dropped with macOS on 2026-12-20; since 2026-12-20 also to Android through bionic, to the browser through
  JavaScript imports on `wasm64-web`, R-285, and to bare hardware on `none` through `std/mmio` and `asm`, R-181, R-241.
  Rejected: linking a C library (no static libc for every target).
- 2026-12-18: `nya` compiles C through a bundled clang against shipped musl and mingw-w64 headers, as `zig cc` does,
  R-013, R-011; first also against libSystem stubs with macOS executables signed ad hoc, gone with macOS since
  2026-12-20. First prebuilt C archives were checked in and never compiled
  by `nya`, from the decision deck. Rejected: prebuilt C archives per target (they rot and need a libc nya does not
  have).
- 2026-12-18: a `union` is a sum type with an implicit tag, R-211 to R-215, built `.variant(x)` and read only by
  pattern; patterns destructure fully, nested, with guards, in `switch`, `if let`, `while let` and `let`, and `is`
  tests without binding; tuples and anonymous structs; recursive types through pointers into an arena; generic unions;
  `noreturn` as the empty type. First a union's tag was a named field of a declared enum, read with `case value { }`
  and plain field reads. Rejected: `.circle(circle) =>` patterns (a binding that looks like a call, a second arrow, a
  hidden tag; patterns adopted since in another spelling), Odin's `switch value in union` (a binding the reader has to
  know about), payloads on `enum` (Rust's spelling, one keyword for two ideas), one-level binding only (trees need
  nesting), an owning pointer kind for recursion (the arena already owns), trait bounds (predicates stay).
- 2026-12-18: recursion is allowed. Reverses the no-recursion rule taken from the nyangine page. Recursion and `while`
  state their bound with `limit`, R-067; `limit none` waives it on purpose and a missing bound is a warning; the bound
  takes `depth`, `calls` and `iterations` since 2026-12-19. Rejected: a required limit (the event loop and tools with
  no natural bound would carry a fake number), no limit at all (stack overflow and hangs become silent), a global
  recursion depth (one number for every cycle).
- 2026-12-18: programs rely on simulation, fuzzing and `assert`; proofs are out, R-150 to R-153, R-155 to
  R-158, R-055, R-104, R-137.
  First contracts were refinement types proven at compile time with no run time fallback, built-in checks proven where
  possible and counted where not, Z3 behind an interval checker with a resource limit, hot reload not waiting for
  proofs. Rejected then: contracts as run time assertions (nothing proven), every built-in check proven before a build
  (SPARK's strictest level, friction on every index), an own solver (a large job before the language exists), hot
  reload waiting for proofs (breaks the reload loop). Rejected now: keeping proofs with escape hatches (proven only for
  small expert cores, up to 5 percent of solver queries flipping on harmless edits), proofs only in marked modules.
- 2026-12-18: everything the language has is a first class value: scopes, functions, structs, unions, enums and
  locals, R-160. Debugging is introspection: any scope's values are visible at any time, so printf debugging is never
  needed, R-161 to R-164. Testing, property testing, fuzzing, benchmarks and doc comments were first language level,
  and are libraries over tagging since 2026-12-18, R-175, R-009, R-166, R-167.
- 2026-12-18: breakpoints and probes are functions patched through the hot reload agent, R-163; record and replay comes
  from the platform modules, R-165, both first past v1 and in v1 since 2026-12-20; a `#test` with parameters is the
  property test and the fuzz target at once, R-166. Rejected: `int3` breakpoints through ptrace alone (per-OS work,
  no probes without a debugger attached), a separate `@fuzz` attribute (two forms for one generated-input test).
- 2026-12-18: the end game is to write the compiler, then port nyangine by canonical translation and run its tests
  until they pass, R-190, R-191; the engine becomes `std`, shipped with the compiler as Jai ships its modules. First the
  standard library was out of scope, every named `std` module a placeholder. nyangine's preprocessor is not ported; its
  jobs move into compile time code or the compiler, R-196.
- 2026-12-18: diagnostics are as good as Rust's, R-140 to R-145: codes, labelled spans, help with fixes, explanations,
  recovery without cascades, golden tests.
- 2026-12-18: capabilities are declared in `build.nl` as grants, R-130, R-132. First substitution was declared there
  too, R-131, replaced since 2026-12-18 by effect tables, R-224. Rejected: a `@pure` attribute in each file (policy
  scattered across the files it governs), substitution in `build.nl` (one choice per build, no per-test or per-thread
  hooks), algebraic effect handlers with continuations (a control flow nya does not have).
- 2026-12-18: capture lists name the locals a literal captures, `fn[threshold, mut total]`, R-053, and a block with
  captures becomes a function with `fn` before it, R-066. A declared function has none and reaches the context
  unnamed, R-200; what a scope may do is its imports and its grant, R-130, R-132. First declared functions listed the
  context they reach, R-220, and effect tables were named in capture lists, R-224. Rejected: closures (hidden captured
  state, an inexact call graph; run time closures bounded by their call are in since 2026-12-19, R-053), the language
  server alone listing what a function reads (invisible in a review), a read-only context changed only by `with` (the
  program's state has to be written somewhere), effect annotations as a separate syntax, lists naming the context
  (they propagate like lifetimes and get laundered through `with` and registries anyway), lists for module-level
  pointers (there is no module state, R-210).
- 2026-12-18: type parameters range over shapes, R-084, R-223, and every constraint stands in `requires`. First a fixed
  predicate set bounded each parameter, then the decision deck allowed user defined predicates, then universes ordered
  by inclusion with meets, membership structural, `requires T: Ordered and Copyable` replacing `meta.is_*(T)`; then a
  comma separated list, so a failure names one entry; since 2026-12-19 universes are shapes, joined with `+`, the
  clauses with `and`, R-240. Rejected: bounds as a `std/check` lint (instantiation errors in other people's code),
  traits and Haskell type classes (a type declares its instances, the orphan problem), first open user predicates (the
  checker cannot know what they allow), C++ concepts as bare predicates (no inclusion order, bodies checked per
  instance), nominal membership, `*[$T]: Ordered` (constraints in two places), one predicate joined with `and` (the
  failure cannot say which part broke; the `and` join adopted since 2026-12-19).
- 2026-12-18: memory is managed by hand: arenas, `create` and `destroy` pairs and `defer`; first with
  `@must_destroy`, dropped since 2026-12-19 for the leak checker, R-062, R-188. Rejected: a garbage collector,
  reference counting and a borrow checker.
- 2026-12-18: nya is the one language for every kind of program: games, desktop applications, server rendered web
  applications with their database and templates, TUI and CLI, the scope nyangine has. Its reach goes from operating
  systems to web browsers, both technically possible and never a goal, R-180 to R-182. The end state is one project:
  the engine and the compiler merge, nyangine rewritten as its standard library.
- 2026-12-18: the language becomes nya: source files end in `.nl`, data files in `.nc` and interface files in `.ni`,
  and the tool is `nya`.
- 2026-12-18: a `.ni` file is an interface, R-086, and `pub` stays the one way to export. Rejected: a hand written
  interface per module (a second place to edit), a generated public interface (the cheatsheet's job, not a source
  file). What an `.ni` holds was settled 2026-12-19, below.
- 2026-12-18: operating systems get `@naked` functions and a browser's JIT the granted platform module `std/jit`, both
  first past v1 and in v1 since 2026-12-20, R-180 to R-182; assembly goes through LLVM since 2026-12-18. Rejected:
  waiting until such a project starts (the call graph and assembly rules shape the language now), raw function
  pointers for the JIT (the exact call graph everywhere else would go).
- 2026-12-18: the language is minimal and extends outward: it holds mechanisms, never domains. Every domain stands on
  type construction, field names as values, distinct types for text that reaches an interpreter, compile time checked
  templates and queries, and tagging, R-170 to R-179, and is a library; a library that cannot be written without
  compiler support shows a missing mechanism, which is added. Proposed by the agent, confirmed 2026-12-18. Templates
  and database models are `std/template` and `std/db`, past v1, R-173, R-174. Rejected: string interpolation and
  template syntax in the language (a second language inside the first, allocation hidden in a literal), an ORM with
  lazy loading (N+1 found in production), a registration list per kind (a second place to edit), domain features in
  the compiler (each fixes a framework's choices into the language), templates, the ORM or the SQL checker in the
  compiler (a framework inside the language).
- 2026-12-18: nya is a very simple procedural language: scopes, functions, types, variables, structs and unions, every
  one first class and all coherent, for plain code verified by simulation, fuzzing and benchmarks.
- 2026-12-18: vectors of every scalar up to 512 bits, R-045, with swizzles: lanes `x y z w`, any sequence of up to four
  as a read, one without repeats as a write, vectors inside a vector literal laid out lane by lane. Rejected: complex
  numbers and quaternions as built-ins, `rgba` and `stpq` aliases (a second name for each lane), swizzle by method
  call; operators on distinct numeric types were rejected first (user overloading) and are in since 2026-12-18.
- 2026-12-18: functions attach to types, R-185, and must work with batches, R-186. First no function was attached to a
  type (data-oriented code transforms batches, and a struct of arrays must be as easy as an array of structs); then
  methods were call syntax for a free function of the type's module, qualifying by its first parameter, with one value
  and one batch method per name as the one exception to no overloading; then extension methods and operators scoped by
  import, R-222. Since 2026-12-19 attaching is explicit, below. Rejected: `self` receivers (a second declaration form),
  first extension methods from other modules (a type's methods would depend on imports; adopted since, scoped by
  import), different names for the batch form (`damage` and `damage_all` drift apart), program-wide extensions (two
  libraries collide in every program that links both), Rust's orphan rule (nya has no traits for it to protect).
- 2026-12-18: the uncontested findings of `notes/2026-12-18-language-design-research/RESEARCH.md` are in: safe points,
  old code kept mapped and state migration in hot reload, R-019, R-029; arenas and destroy, R-062; per-instance checks
  of reflective generics, R-084, first with `is_copyable`, dropped since 2026-12-20; shared instances, R-085; argument
  overlap, R-087; operator families in parentheses, R-123, declared groups since 2026-12-20, R-269; unused imports,
  R-124; per-package grants, R-132; bounded queues and cancellation, R-139; completion after `value.`, R-146; contextual
  escaping, R-173; SQLite's checker and outer joins, R-174; handles, allocators and scratch arenas, R-187 to R-189.
- 2026-12-18: the compiler may split into crates `frontend`, `backend`, `lsp`, `docs` and `cli`. Settled 2026-12-19,
  below: a workspace of crates.
- 2026-12-18, from the decision deck: `return x;` wraps into `value` and falling off a `Result(void, E)` function is
  success, R-120; `x.or(default)`, R-034; an implicit per-thread context, R-200, reversing "no mutable global state" for
  that one struct; `c_fn` values of `@c_export` functions, R-201; `Atomic(T)` naming its ordering, R-202; `@lazy`
  parameters, R-203, cut since 2026-12-19; `u128`, `s128` and storage `f16`, R-199; `#program.Startup` and
  `#program.Shutdown`, R-206; `#traps`, first `#test(.traps)`, R-207; `@watch`, R-208, dropped since 2026-12-20 for
  every frame's locals in every crash report; android among the targets, R-012; options structs replacing C
  overloads, since 2026-12-19 C overloads become overloads, R-205. It left open compile time declarations, answered by
  constructed scopes and macros, R-243, R-255; string interpolation, answered by holes in compile time literals only,
  since 2026-12-20 `f"..."`, R-195, R-281; templates after Go's templ and Rust's maud, answered by `std/template`,
  R-173; and the entity extension, settled 2026-12-19, below.
- 2026-12-18: no conditional compilation and no feature flags: everything is compiled and checked at once, platform
  differences are ordinary `if`s on `build.target`, and the call graph decides what is linked, R-197. Declarations are
  resolved on demand in any order, which compile time code generation needs, R-198. Rejected: `#if` over text,
  `inline if` that skips checking the untaken branch, build options and conditional fields.
- 2026-12-18: a library brings its own notation inside a compile time literal, `name"text"`, R-195, with holes, first
  `\{expr}` since 2026-12-19, then `{expr}` found by the literal's own macro since 2026-12-20, R-281; first only there,
  since 2026-12-20 also through operators whose patterns take words and blocks, R-268, R-270. `(_[_] = _)` may grow a
  container through the allocator it holds and traps when memory runs out, R-193. Rejected: syntax macros over tokens or
  trees (each library a grammar, so tree-sitter, the formatter, the language server and static analysis lose exactness),
  new symbols from a reserved pool, operators that never allocate (a map insert written as a method everywhere).
- 2026-12-18: value clauses and `assert`s are on in every build by default and can be turned off per executable or per
  scope in `build.nl`, R-240. Rejected: off in release by default (a shipped program then runs code its tests never
  ran), no way off (a measured hot path must be able to drop them).
- 2026-12-18: inline assembly is a block in any function, `asm(.arch)[operands] { "text" }`, its value its outputs,
  R-241. First its operands stood in the capture list and `nya`'s own assembler emitted it as a tiny function; since
  2026-12-19 the operands are a list of their own, LLVM assembles the text, release builds emit LLVM inline assembly and
  Cranelift debug builds call an LLVM-assembled stub, until every build emits it inline since 2026-12-19. Rejected:
  GCC's string constraints (`"=r"`), only `@naked` functions (too coarse for one instruction like `rdtsc` or `pause`).
- 2026-12-18: `requires` attaches to everything that holds a value, R-240: type parameters, function inputs, distinct
  values, whole structs and variables, checked where the value changes, at run time, and found wrong by tests,
  simulation and fuzzing rather than proven; `assert` is the same check at one point. Struct clauses are checked at the
  end of each writing statement since 2026-12-19. Field clauses were in first and are dropped since 2026-12-19.
  Rejected: checks at module boundaries only (Eiffel's class invariants, broken between calls), fields readable but
  writable only in their module (contradicts R-028), proofs (dropped, R-150), proving `requires` at compile time
  (correctness comes from simulation and fuzzing, and a rare known bug must not block the build).
- 2026-12-18: a type's or variable's `requires` trails it, `struct { ... } requires start <= end;`; a function's
  `requires` and `limit` stand between its signature and its body, Rust's `where` position, since 2026-12-19, R-240,
  R-067. First every clause trailed, a function's after its body. Rejected: the clause between head and body for types
  (a second position), `requires` trailing a function's body (the head should say what a caller brings).
- 2026-12-18: a scope that takes parameters or yields a value is a function, R-238, R-066: a parameterised file is a
  compile time function to a scope, a generic struct a function to a type, and a block with captures a function literal
  called in place. The language holds scopes of declarations and functions, nothing in between.
- 2026-12-18: the context holds everything C keeps in globals, R-200: argv, the program name, environment variables,
  executable path, working directory, process id and platform in `context.environment`, the allocator and a temporary
  arena, logger, profiler, crash handler, random source and entropy, effect tables, registries, the thread, the
  program's state, and fields libraries add with `#context.Field`, as Jai's `#add_context`. Replaces
  `process.arguments()` and environment lookups as free functions. The language server shows the context each function
  touches.
- 2026-12-18: a one-expression literal drops its braces, `fn(hit) hit.id`, R-219, between Rust's `|hit| hit.id` and
  Zig's lack of one; the braces stay for anything longer.
- 2026-12-18: bit flags are first class, R-204, R-239: `flags(E)` is the set over any enum, with set operators, a subset
  order, iteration and names on disk; `b1` packs booleans into bits in structs, arrays and struct of arrays columns.
  Replaces `enum flags u64 { ... }`, a second enum kind, from the decision deck. Rejected: bit fields with addresses
  (C's), a `@packed` struct attribute (`b1` says it at the field).
- 2026-12-18: an `.nc` file follows nya's own form, R-177: one `const name: Type = literal;` per field, keyword first
  and type stated, so it parses in one pass with no schema. Replaces one top level `.{ field = value }` literal.
  Rejected: an untyped literal (the reader needs the schema to parse it), JSON or TOML (a second syntax). Since
  2026-12-23 `.nc` holds expressions and `.ns` the data, below.
- 2026-12-18: scopes are first class, made by one keyword, R-238: `scope { ... }` in place, `scope "path"` for a file,
  `scope "path"(.{ ... })` with its parameters set, Jai's module parameters as the arguments, R-229. A constant binds
  every one, as Zig binds `@import`, and imports destructure in one line, `const .{ io, math } := scope "std";`, R-021,
  R-212. Replaces `import "x" as y;`. First a file's line `scope name(params);` was optional and its name had to be the
  file's; since 2026-12-19 it is required and any name, below. Rejected: an import statement or `import(...)` call (a
  second word for the same thing), configuring libraries in `build.nl` (the importer is where the choice is read), first
  a stated name differing from the file's (two names for one file; allowed since 2026-12-19), a bare `{ }` for imports
  (a second shape, and `{` opens a block).
- 2026-12-18: structure is induced canonically over products and sums, R-237: a struct whose parts are equatable is
  equatable, and likewise hashable, formattable, parseable, serializable and defaultable, by an `induced` body each
  shape writes once; copyable and `@must_destroy` were induced first, dropped since 2026-12-19 and 2026-12-20. `Ordered`
  is not induced, since a product's inherited order is partial, and floats stay outside induced equality and hashing,
  R-110, R-226. Rejected: Rust's `#[derive]` per type (the structure is canonical, so asking for it adds nothing),
  Haskell's deriving clauses, induction without an opt-out.
- 2026-12-18: optional, result, ranges and iterators are written in nya, as Rust writes them, R-236: `@implicit` on a
  variant gives the wrap, and `?T` and `a..b` are operators `std` declares. Rejected: built-in optional and result (a
  program's own wrapper could never read the same), Rust's `Try` trait as nominal impls (shapes are structural, R-223).
- 2026-12-18: the program is a function from inputs to outputs, R-224: every effect goes through effect tables in the
  context, and a wrapper interposed with `with` records, replays, rewrites input, drops output or corrupts reads and
  writes on a seed.
- 2026-12-18: the gaps of the Jai survey are filled, R-225 to R-233: run time type info and `meta.Any`, hashing by
  reflection, C bindings both ways with `@c_union` and bit fields, `internal` scopes, typed library configuration,
  named `break` and `continue`, `retain` and removal during a pool walk, alignment and CPU intrinsics, serialized enum
  values, `@deprecated`, shared libraries and optional run time libraries, operators with the scalar on either side.
- 2026-12-18: functional where it is convenient, procedural overall, R-194, R-217 to R-219: iterators are a `next`
  returning `?T`, `std/iter` adapters take `$` function literals and compile to the loop written by hand, `|>` pipes
  through functions of any scope, a literal in a typed place infers its types. Rejected: the cursor protocol (no trees
  or streams), closures as run time values (an indirect call and an allocation per stage), lazy chains without fusion,
  point-free composition operators.
- 2026-12-18: typed holes, R-216: `todo` stands for an expression or a body, `nya holes`, since 2026-12-22 `nya query
  holes`, lists each with its type, scope, predicates and reaching tests, and a release build refuses holes. The human
  writes types and tests; an implementer, possibly an AI, fills the bodies. Rejected: `unreachable`-style traps without
  listing (no context for the implementer), holes as compile errors (the program could not run its tests while
  incomplete).
- 2026-12-18, by the agent: a coherence pass after the first decision deck, `notes/2026-12-18-coherence-pass/audit.md`,
  fixed wording and consistency across captures, R-120, R-009, R-197, R-186, `in`, compound assignment, vector
  broadcast, flags, `meta.TrapKind`, `f16`, constructed types, presenters, startup order, `&CONSTANT`, `_` parameters,
  `for` over `*mut`, model rows and phases. No decision changed.
- 2026-12-18: two CPU backends lower the same typed program, R-069, R-014: Cranelift generates `debug` and `dev` builds
  and hot reload, lazily per function under `nya run`, and LLVM every other mode, linked into `nya` with lld, `-O2` over
  parallel code generation units joined by ThinLTO. First Cranelift was the only backend with nya's own inlining; then
  LLVM was the only one, `-O0` through ORC in debug; then the split; since 2026-12-19 LLVM alone again, below. The
  linker was first built in, writing ELF, PE and Mach-O, and is lld since 2026-12-18. Rejected: first a second LLVM
  release backend (a large C++ dependency, two backends to keep in agreement; taken since), an own single-pass debug
  backend (a third backend), a warm-only budget, Cranelift alone (1.5 to 2x slower, 128-bit vectors, no `wasm32`), one
  serial `-O2` module (minutes at a million lines), the system `cc` as linker (missing on most hosts for most targets),
  first bundled lld (a large C++ dependency; taken since with LLVM), `wild` (ELF only).
- 2026-12-18: no pointer rule beyond types: aliasing between the arguments of one call, by the byte ranges they cover,
  was first a compile time check and is a run time trap since 2026-12-19, R-087, and LLVM assumes nothing between an
  argument and the context. R-088's no-escape rule is dropped.
  Every `requires` clause and `assert` is the oracle of deterministic simulation and fuzzing, which find what a proof
  would. Rejected: the no-escape rule (lifetime tracking by another name, broken by iterators, views and handles),
  flow-sensitive alias proofs, reachability-based overlap (no run time check can decide it).
- 2026-12-18, from the second review round: v1 is the language, the C ABI, simulation, fuzzing and traces. First
  layout migration, the shader backend, the debug adapter, record and replay, templates, models, presenters, command
  line derivation, `@naked`, sections, `std/jit` and the `none` target waited past v1; since 2026-12-20 the compiler
  cuts nothing, below, and only templates, models, presenters and command line derivation wait, as `std` written in
  nya, R-173, R-174, R-176, R-178. Rejected then: the whole scope in one compiler (a roadmap no first compiler ships),
  reversed 2026-12-20.
- 2026-12-18: the speed budget covers parsing and checking, R-014, split by stage since 2026-12-19; release builds use
  parallel code generation units and ThinLTO, R-069.
- 2026-12-18: a thread gets the context its creator builds for it, R-200, its own `temporary` arena and none of the
  parent's `with` replacements, keeping the effect tables since 2026-12-19; shared state passes as a `thread.Mutex`,
  R-235. Rejected: a copy of the parent's context (by value it loses writes, by pointer it shares an arena and a stack
  pointer without a lock).
- 2026-12-18: ergonomics from the review rounds: one discard form and must-use only for results and `@must_use`,
  R-064; `defer(.error)`, R-056; must-destroy types, first induced over products and sums, dropped since 2026-12-19,
  R-062.
- 2026-12-18: libraries extend the compiler through ten mechanisms, R-243 to R-252: constructed scopes, typed bodies
  and expressions, diagnostics at any span, library checks and fixes, intrinsics, the import graph and the program
  root, bindable bitwise operators and literals, synchronizing types and `Sendable`, computed layouts. The library
  requirements are their acceptance tests. Reverses R-074's ban on generated declarations, for new scopes only.
  Rejected: syntax macros over tokens or trees (each library a grammar), rewriting code someone wrote.
- 2026-12-18: command lines derived by `std/cli` take Jai's syntax, R-178: `-name value`, `+name` for a boolean, and
  `-/name value` for a flag commented out but still parsed and checked. Rejected: `--long` and `-s` short flags (two
  spellings per flag), dropping a disabled flag unchecked (a typo survives in scripts).
- 2026-12-18: tagging is a language mechanism, R-175: any struct type is a tag, `meta.tagged` and `meta.tagged_in`
  collect its uses at compile time, and a tag type's `check` runs on each. Routes, jobs, systems, commands, migrations,
  tests and benchmarks are libraries over it, in v1. Rejected: tagging as a framework feature past v1 (`#test` and
  every engine system already need it).
- 2026-12-18: errors and traps carry traces in every build, R-242: an error keeps its creation site and every `!` it
  passed in a per-thread ring, the error two words wide; a trap prints every frame with file, line and column, inlined
  and C frames included; a worker's trace continues with its submitter's; one linkable format. Release builds keep line
  tables; since 2026-12-22 a release `main` prints a hint line naming the innermost site and the whole trace with
  `NYA_TRACE=1`, the trace still recorded. Rejected: names only in release (a release crash is the one a developer
  cannot rerun), error traces only in safe builds (Zig drops them in ReleaseFast and ReleaseSmall; the release error is
  the one that needs them), a heap-grown trace (an error must be creatable when memory is gone), a fixed array inside
  each error (it made every result about 800 bytes).
- 2026-12-18: `some` is the implicit variant of `Option`, so a `T` given where a `?T` is expected wraps, R-034, R-120,
  by the mechanism `Result` uses for `value`. `.none` is never implicit, the union's own before any payload variant of
  that name, and there is no `null`. Reverses the implicit-wrap half of the optional and result rejection. Rejected:
  per-variant visibility for unions (a `distinct` wrapper, R-044, or a `requires` clause, R-240, already guards one).
- 2026-12-19: a function lists exactly the errors it can return, R-253: anonymous error unions with payloads, written
  inline as `union { ... }` inside `Result(T, E)`, structural, widening implicitly to a superset, checked at every `!`
  and in every `switch`, inferred with `_` inside a scope and spelled out on `pub` functions. Errors keep their traces,
  and `error.Error` stays as the reporting catch-all. From OCaml's polymorphic variants, as TJ DeVries's ship plans.
  First written `T ! .{ ... }`; the `T ! E` shorthand is dropped since 2026-12-19, R-035. Rejected: Zig's payload-free
  error sets (which file was missing lives only in the trace), `error.Error` everywhere (a caller cannot know what to
  handle), inference on `pub` functions (an edit in a body would change a scope's contract), `T !! E` (a second
  spelling beside the postfix `!`).
- 2026-12-19: the language reshaped around attached functions and shapes, judged on `overview.nl` first. Arrays were
  `[T; N]` and slices `*[T]` and `*mut [T]`, `std`'s `T[N]` and `Slice(*T)` since 2026-12-20, R-277, `mut` always the
  pointer's, R-047; prefix `*p` dereferences and `&mut` takes a writable address, R-113; no pointer is null, `?*T` is
  the absent one, R-254. Functions attach explicitly, `const Entity.damage := fn(...)`, from any scope to any type, the
  declaring scope's winning and a foreign attachment seen where its scope is imported, R-185, R-222, with associated
  functions, R-185; a free function never becomes a method by its first parameter, and a distinct type inherits its
  base's attachments, R-033. Universes become shapes: a struct is a requirement by its fields and attached functions, a
  bodiless attached function a requirement only, R-223. `@` is the compiler's fixed list and `#` attaches data, R-073,
  R-175; `@law` is `#invariant`, R-135. Typed-tree macros with `quote`, R-255; forward declarations, only in a header
  block, R-256; C functions declared where used, R-057; `inline for` was a plain `for`, its own prelude form since
  2026-12-20, R-075, R-275; `errdefer` is `defer(.error)` beside `defer(.success)`, R-056; any `#test` function is a
  test, R-009; no parameter count rule, R-138. Reverses the `@extension` form (attaching is the one form), the
  implicit-return reading of R-061, the field clauses of R-240 and the `universe` keyword. Rejected: implicit returns
  (Rust's generational fumble), attachment by first parameter (a function that merely takes a type would join its shapes
  by accident).
- 2026-12-19: operators are functions named by their symbol, as in Haskell, underscores marking every operand, `(_ + _)`
  alone a function value; a library may use new symbols, their binding first decided by the first character as in Scala,
  R-123, since 2026-12-20 by declared precedence groups, R-269. Symbol runs lex by Swift's spacing rule, a run of symbol
  characters one token and an unknown run an error whose fix inserts the space, R-257. Binding comes from one table:
  postfix `?` and `!` tightest whatever their first character, the fixed comparisons non-associative. Postfix `!` and
  `?` are `std` operators, the language keeping only the early return on a `Branch`, R-036, R-236; `?T` was the one type
  shorthand, joined by `T[N]` and `T[]` 2026-12-20, R-034. A shape's functions name the member `Self`, so membership is
  a signature comparison and never circular, and a shape's function with a body is a default, `Ordered` supplying
  `< <= > >=` from `compare`, R-223. First operators were banned, then a type bound them from a fixed set, R-192 to
  R-194, then the morning's reshape attached a fixed set of symbols. Reverses "no operator overloading", the fixed set,
  `@operator` and the rejection of operators on distinct numeric types. Rejected: first declared symbols with precedence
  and fixity as in Haskell (code no one can parse by eye), first library-defined symbols and precedences (an expression
  must read without a library's grammar), `@infix`, `@prefix` and `@postfix` marks and declared fixities (a reader would
  need the declaration to parse), greedy lexing (`x=-1` reads as `=-`); declared precedence, rejected here, is in since
  2026-12-20, fixity staying with spacing, R-269, R-257. `example.nl` and the nyangine ports in `port/` are removed;
  `overview.nl` is the one showcase.
- 2026-12-19: review fixes after the operators entry. A macro returns an expression and its caller binds the name,
  hygienic per expansion, R-255, R-243. A type meets a shape only through attachments of its own declaring scope or the
  shape's; a foreign attachment serves calls and reaches direct importers only, and a `distinct` carries a foreign
  membership, R-222, R-223. Floats are outside `Ordered` and `Hashable`, R-223. Run time closures bounded by their
  call, R-053; capture blocks act on the enclosing function, R-066; `defer(.error)` through `is_failure`, R-056; no
  implicit destroy, R-062; any granted scope calls its effect table, R-224; `case _` replaces `default`, R-046; the
  `std/core` prelude, R-258; rejection-sampled fuzzing, R-166. Reverses macros that inject declarations at top level and
  membership from attachments in any scope. Rejected: staged macro injection (a scope's names stop being knowable from
  syntax, and reflection over them cycles), membership from any visible attachment (a type's shapes would change with
  its importer's imports).
- 2026-12-19: trailing parameters take defaults, evaluated at the call site on every call and able to read earlier
  parameters, R-063; a default is not part of the function type; `@caller` becomes the default `meta.caller()`, the call
  site, R-073, R-242, R-259, and the `@propagate` function an earlier draft gave `!` becomes the `Propagating` shape
  that `(_!)` hands its defaulted site, R-036. Reverses the "no default arguments" non-goal. Rejected: named arguments
  (an options struct already names what a caller changes), defaults evaluated once at the declaration (one shared value
  across calls, Python's trap), defaults on the function type (registry and `$` function values would differ by call
  site).
- 2026-12-19: an operator attached to a type takes that type as its first operand, by convention and unchecked; one
  whose first operand is another type is free, `const (_ * _) := fn(...)`, may be generic, and requires what its test
  uses, a span's `in` `Ordered` and a slice's `Equatable`, R-192. A free operator is seen like a foreign attachment and
  never gives a shape membership, R-222. `(for _ in _)` stayed apart from `(_ in _)`, its first `_` the loop's binding,
  until `for` became the template `(for _ in _ {_})` over `walk`, 2026-12-20, R-275. R-233's `(f32, Vector2)` operator
  is free, and the prelude holds the free `(_ in _)` over a slice, R-258. Reverses attaching an operator to the type of
  any one operand. Rejected: a compile error for an attached operator whose first operand is another type (a convention
  is enough, and the free form covers the rest).
- 2026-12-19: any function overloads, by parameter types or return type, R-186, operators included, since operators
  are functions. Every use resolves to exactly one declaration or is an error, and the user annotates to pick, so
  `let start := origin();` over two return types is an error and `let start: Transform = origin();` is not. An untyped
  literal takes its parameter's type in the one overload that fits, R-192. C overloads become overloads, R-205, and the
  value and batch receivers two ordinary overloads. Reverses the "no function overloading" non-goal, the one-exception
  rule of the methods entry, and the morning's rule that operators alone overload, by operand types. Rejected: ranking
  candidates by conversions (a call would depend on a rule the reader cannot see). Overloads differing only in
  defaulted parameters are legal and an error only at a call that cannot tell them apart, R-186.
- 2026-12-19: every file opens with its scope, `scope job;`, as a Rust `mod`: the file is that scope's body, any name
  is allowed and the file's is the convention, R-238; a directory's scope finds its files by these names, R-021.
  Reverses the optional first line and the rule that its name must be the file's.
- 2026-12-19: null differs from zero. Zero-initialization yields a value, never absence: a zeroed `u32` is `0`, a
  zeroed slice or `String` empty. The one exception is a pointer, whose zero is the null address, so `?*T` and
  `?c_fn(...)` keep `.none` there, R-117, R-254. Rejected: zero bytes as absence for every type (a zeroed field would
  read as missing), a null pointer value beside `?*T` (`null` stays out, R-034).
- 2026-12-19: the build watches itself through a compiler message loop, as Jai's metaprogram does, R-260:
  `for message in build.messages(builder, game)` delivers files, checked declarations, diagnostics, `.checked`,
  `.linked` and `.complete` in an order that depends on the source alone, never on threads, timing or the cache. A
  handler reads, reports and adds `Builder` requests; it never changes the program being built. Replaces R-076's
  `build.add_check`; policy is an `@check` function, R-246. Rejected: Jai's `add_build_string` (inserted source breaks
  R-074 and the language server's equality with `nya build`, R-081), delivery in completion order (a parallel build's
  output would depend on scheduling).
- 2026-12-19: the compiler is held to the language's principles: very fast against stated budgets, deterministically
  simulation tested with seeds and injected faults, traced, benchmarked, fuzzed and data-oriented, its file reads,
  clock and threads behind one replaceable layer as nya's effects are. Its harness comes first in the plan, before any
  language feature. Rejected: simulation, fuzzing and `std/test` in a late phase after compile time and generics
  (every earlier phase would ship untested by the means the language demands).
- 2026-12-19: nya moves to a new project. One document, `LANGUAGE_SPEC.md`, holds the whole design, every requirement
  and decision, the architecture and the plan, replacing `specs/spec-001-language/SPEC.md`; `overview.nl` moves to
  `examples/overview.nl`. The
  plan builds a very minimal language first, then its base and standard library, then ports nyangine module by
  module. Reverses the 2026-12-18 order of compiler phases.
- 2026-12-19: the name stays nya, with `.nl` source, `.ni` interface and `.nc` data files, since 2026-12-23 `.nc`
  configuration and `.ns` serialization, below. A dawn-themed rename
  (Heliac, Zorya, Yoake and others, never "neo") was researched and not taken.
- 2026-12-19: the CLI is `nya`. The ported engine builds through its metaprogram `build.nl`, run by `nya build`, R-196.
  First nyangine's own build was to move to `build.nl` at P8 with `./build` a fallback, dropped since 2026-12-20: the
  C nyangine keeps its `./build` in its own repository.
- 2026-12-19: LLVM is the only backend, in every mode, R-069. Debug and dev builds generate code per function at `-O0`
  with fast instruction selection, or `-O1`, cached by IR hash; hot reload patches one function through LLVM's ORC JIT,
  its executor in the program, R-016, R-018, R-019; debug info comes from LLVM's `DIBuilder` as DWARF and CodeView,
  R-162, R-164; release keeps parallel units and ThinLTO. Reverses Cranelift for debug builds and hot reload. Rejected:
  keeping Cranelift (two backends double the lowering and the debug info work, about 12 to 18 thousand lines, and two
  backends to hold in agreement). The cost accepted is slower clean debug builds; on the P4 gate for a second debug
  backend see "A second debug backend" below.
- 2026-12-19: the compiler is written in Rust and never hosts itself. Rust has salsa and rust-analyzer's model
  for incremental compilation and the language server, `shuttle` and `loom`, `proptest`, `cargo-fuzz` and `divan` for
  the simulation-first principle, and `inkwell`, `llvm-sys` and `clang-sys` for LLVM and C import. Rejected: C++ (no
  incremental database or deterministic test tooling, memory bugs in the compiler), Zig (a young ecosystem, no
  incremental database), self-hosting, ever (bootstrapping would block the engine port, and nya is built for programs,
  not its own compiler).
- 2026-12-19: code is small and organized from day one. Code shrinks by structure, never by dropping a feature or
  readability; every file has one place in the layout and one job, with no `util`, `misc` or `common` file, and tests
  mirror the source tree. The layout is fixed from the first commit, a new file gets its row in the tree first, and
  `AGENTS.md` carries the map. Each compiler component has a line budget checked in CI beside the speed budgets, and
  exceeding one fails until a dated decision raises it; the numbers are set below, Line budgets. Rejected: line counts
  only reported (a budget nobody enforces grows), budgets per file (moves code between files instead of removing it).

- 2026-12-19: the compiler checks only syntactic and semantic correctness: parsing, names, types, overload resolution,
  shapes and `requires` as type contracts, exhaustiveness. Every other class of bug, leaks, forgotten destroys, use
  after free, aliasing, wrong indices, wrong units, is found by asserts, the leak checker, simulation testing and
  fuzzing, where the project puts its power. Drops `@must_destroy` and its move and path checks, R-062, and the
  compile time half of R-087's alias check; R-087 stays a run time check, and a thread group's captures are not
  checked against each other, R-250. P6 loses its destroy and aliasing work, and the type checker's line budget
  shrinks by 2.5k. Decided by the designer. Rejected: compiler-enforced lifetime, destroy and alias checks (checker
  size, annotations, false positives; simulation and the leak checker find these bugs), operator opt-in for distinct
  types (multiplying `Money` by `Money` is the programmer's choice, and tests catch a wrong one).
- 2026-12-19: open questions settled 2026-12-19, by the designer, each in its requirement:
  - `.ni` files: generated by `nya` for binary libraries and the SDK by default, first also a hand-written one checked
    against its `.nl`, then none beside an `.nl` since 2026-12-22 (C5); `nya bind` writes the generated form, R-086.
    Rejected: hand-written only (a second place to edit), generated only (no one writes the contract first).
  - The prototype: the new repository starts empty, copying only the tree-sitter grammar and the golden tests as
    references. Rejected: copying the grammar, tests and CLI shell (carries old layouts), refactoring the prototype in
    place (keeps the old tree and query shapes).
  - Crates: a workspace of as many crates as have a boundary, `harness`, `frontend`, `backend`, `lsp`, `docs`, `cli`
    and `fuzz`, with `nya_native` holding every `unsafe`. Rejected: one crate plus the native one (fewest boundaries,
    but no parallel builds and every tool depends on everything).
  - Return-type overloading: kept, and staged: parameter overloads in P2, return types in P6. Rejected: return types in
    v1 from the start (the costliest feature, measured last).
  - What fits an overload: only exact types and untyped literals into the parameter's type; widening, the `@implicit`
    wrap, `*mut` to `*`, error union widening, `.{}` and `.name` apply after the choice, R-186; since 2026-12-20 the
    one declared conversion is tried when nothing fits exactly, and since 2026-12-22 every implicit conversion is one
    `@implicit` application, the prelude's `widen` or a scope's own, R-279. Rejected: every
    implicit conversion counting (a `u8` into `u32` and `u64` overloads is ambiguous, and a wrap that picks an overload
    is a rule the reader cannot see).
  - Operator candidates: the operators attached to every operand's type plus the free ones visible, R-192. Rejected:
    every visible operator (every mixed expression ambiguous).
  - Ambiguity: whenever a call cannot choose one function it is an error at that use, a free and an attached operator
    over one operand tuple included, R-186. Rejected: an error at the free declaration (forbids a legal library
    operator), the attached one winning (silent shadowing).
  - Distinct types: explicit phantom type parameters, `const Money := distinct(Currency: type) s64;`, so
    `Money(Euro) + Money(Dollar)` is a type error, R-033, R-048; every base operator is inherited, as the principle
    entry above settles. Rejected: inheriting no operator (every distinct type attaches its own).
  - Macros and compile time literal functions are never overloaded; `from_residual` overloads per residual type, R-255.
    Unrolling is the separate form `inline for` since 2026-12-20, never an overload of `for`, R-275. Rejected:
    forbidding all three (as before overloading), allowing all (a macro set cannot be told apart before expansion).
  - Stable symbols: every function's symbol carries its signature, R-025. Rejected: signatures only on overloads (a
    second overload renames the first), a per-name index (renumbers on reorder).
  - Overload sets: added to only by the declaring scope; a header names every overload; defaults only on the
    definition, R-186, R-256. Rejected: sets merging across imports (Swift's model, a call's meaning changes with
    imports).
  - Defaults: a default may follow a variadic; `meta.caller()` only as a whole default, meaning the call as written,
    R-063. Rejected: no default after a variadic, with an intrinsic for `std/log` (one more mechanism).
  - Zero of unions: no union has a zero but `?*T` and `?c_fn`, so `meta.zero` refuses `?u32` and `Result`, R-117.
    Rejected: the first variant as tag 0 (`Result` zeroing to a silent success), zero as `.some(0)` (a forgotten
    initialization looks like a value).
  - Defaults over zero: a type's declared default is preferred wherever a value is made without an initializer,
    `meta.default(T)`, and zero bytes are the fallback for a type with none, R-117, R-266; `Stack(T, N)` fills with
    `T`'s default. Rejected: a `Zeroable` shape (a new shape for what defaults already say), `Zeroable` with an
    uninitialised-storage intrinsic (an unsafe-shaped primitive), `?T` slots in containers.
  - Untyped literals: where nothing gives a type an integer is `s32`, a float `f64`, a character `char`, R-261, so
    `let offset := -1;` works. Rejected: `u64` (negative literals fail), a compile error (noisy in loops), `s64`.
  - Shadowing: an inner block may shadow a parameter or local of an enclosing block, R-210, since 2026-12-20 never an
    outer `let mut`. Rejected: no shadowing anywhere (every loop variable needs a fresh name).
  - Block values: one rule, a block used as a value ends in a bare value and a body never does, R-050. Rejected: a list
    of exceptions.
  - Delayed arguments: `@lazy` is cut; `std/log` is a macro, R-203, R-265. Rejected: keeping all four forms.
  - `?` in a function returning `Result`: a compile error whose help writes `x.or_error(.missing)!`, R-034. Rejected:
    `?` converting `.none` into a declared variant (one more implicit rule).
  - Ungranted scopes: granted nothing, pure, with a warning naming the closest grant, R-130. Rejected: granted
    everything (the grant list becomes a blocklist), nothing without the warning.
  - The scope line's name: a `std/check` warning when it differs from the file name, and the name binds nothing inside
    its file, R-238. Rejected: no warning (grep and the loader read file names).
  - Mutex destroy: unchecked; the leak checker finds a missing one, R-235. Rejected: a `@must_destroy` `MutexOwner`
    (a compile check the principle entry above drops).
  - Writable views to workers: `*T` and `*mut T` cross only as captures of one `thread.group`'s workers, unchecked
    against each other, R-250. Rejected: only `Sendable` values crossing (workers copy or use handles).
  - C imports and CPU dispatch: every `@c_import` is a granted effect and `cpu.has` reads
    `context.environment.platform`, R-057, R-232. Rejected: leaving them outside (a seed replayed elsewhere diverges).
  - Floats: one semantics in every mode, one `libm` in `std`, contraction first opt-in per function, then never since
    2026-12-22 but through `math.fma` and `math.mul_add_fast` (B16), R-042. Rejected: per-mode semantics (seeds replay
    only in some modes).
  - Map order: insertion order, first shuffled by seed under simulation, the shuffle dropped since 2026-12-22 (S2),
    R-226. Rejected: seeded order always (less readable).
  - Hashing by address: raw pointers are outside `Hashable` and `Ordered`, R-110. Rejected: hashing arena offsets (the
    arena must be known).
  - Message handlers may add generated scopes, R-243's constructed scopes, journaled for replay, R-260. Reverses R-260's
    read-only handler. Rejected: read-only (generation only in source-declared constructed scopes).
  - Checks: tag checks and `@check` run as handlers over the loop's messages, and the loop is core from P5, R-245,
    R-260. Rejected: three separate entries (each simple, three mechanisms).
  - Library marks: `#test`, `#bench`, `#invariant` and `#traps` are tags of `std`; `@` stays for what the compiler acts
    on, R-073. Rejected: reserving them in the `@` list.
  - `b1` packing stays, What v1 holds; compile time literal holes first waited past the port and are in v1 since
    2026-12-20, R-281. Rejected: deferring both (the port's flags pack).
  - The entity extension: a library over constructed types and tags, decided when the port reaches the entity system.
    Rejected: a language form (a domain in the compiler).
  - Bindings for other languages: the engine generates C ABI bindings from reflection for any language; Lua is one
    consumer, R-179. Rejected: a Lua-specific `std/lua`, dropping Lua (both miss the general need).
  - Salsa: kept at declaration grain behind an own scheduler, with its exit criterion. Rejected: an own analysis-unit
    table now (months first), salsa unfenced (scheduling invisible to simulation).
  - `unsafe`: one native crate holds all of it. Rejected: a lint narrowed to one module (a convention), an
    out-of-process reload agent (slower patches).
  - The compile time interpreter is a tree walk over the checked bodies. Rejected: a register bytecode from nya IR
    (a lowering before compile time code runs), the IR interpreted directly.
  - Targets: first x86_64 and aarch64 Linux first, the others before the port leaves the base library, then every
    target from the start since 2026-12-20, below. Rejected then: every target from the start (every linker path
    tested early), adopted since.
  - Vectors up to 512 bits in v1, R-045. Rejected: 128 bits (no cause with LLVM alone).
  - Deferred sugar: induced shapes stay in v1; injection-safe text waits as `std`, R-172. Wider completion, `nya fix`,
    `nya holes` and `nya explain`'s texts waited first, and are in v1 since 2026-12-20, in P5 and P7, wider completion
    in P2 since 2026-12-23, below. `|>`, elided literal parameters and header declarations waited first, and are in v1
    since 2026-12-20, `|>` as a `std` macro; a
    header block in a function body waited past v1, was in v1 since 2026-12-20 and is gone since 2026-12-22 (C5),
    R-256. Rejected: deferring
    induced shapes (`std`'s equality and hashing need them).
  - Literals: as R-262. Rejected: type suffixes (a second way to type a literal).
  - Booleans: untyped, taking `b1` or `b8` from their place, R-115. Rejected: an implicit narrowing into `b1`.
  - The run time scope value is `meta.locals()`, R-161. Rejected: one call with two meanings.
  - R-263 to R-265 adopted as written, confirmed when their phases start. Rejected: leaving the library forms open.
  - Shader pipelines: `gpu.pipeline` checks at compile time that stages match, R-093. Rejected: SDL_GPU's run time
    error.
  - The syntax tree is a flat struct-of-arrays. Rejected: rowan (a heap node per syntax node).
  - Threads: the own `Executor` over `crossbeam-deque` with a seeded twin. Rejected: rayon (a global pool no seed
    controls).
  - More loop messages, `.import`, `.embedded`, `.generated`, are added when a port handler needs one. Rejected: adding
    them now.
  - Loop resumption: copy-on-write interpreter checkpoints every 1024 messages and at `.checked`, the walker's frames
    in its heap arena since 2026-12-20. Rejected: re-running from the start (cost grows with the program).
  - Tracing: the own per-thread ring of 32-byte events. Rejected: the `tracing` crate (per-span cost above the queries).
  - Budgets: stage and memory budgets are targets from P0 and gates from P4; a cold million-line debug build first
    under 3 s, since 2026-12-20 a 3 s target with a 6 s gate, R-014. Rejected: no budget until P4.
  - Dependencies: each pinned when its phase starts. Rejected: writing the small ones in the compiler.
  - Layouts: as File system structure states, a workspace of crates. Rejected: deciding when the first files land.
  - Where the engine lives: `project-nya` is the one repository of the language, `std` and the engine, and the C
    nyangine stays in its own until the port retires it; the port lands there, each module written anew since
    2026-12-20. Rejected: porting inside the nyangine repository.
  - Ticks: every requirement starts unticked. Rejected: keeping the prototype's eleven ticks (misleading for new code).
  - The port's start: the fresh repository, each module ported from nyangine's head, with no freeze tag and no rule
    applying C fixes to both trees. Rejected: a freeze tag with dual fixes, following head with double fixes.
  - A second debug backend: first no gate, LLVM alone through v1, a missed debug budget raised by a dated decision;
    since 2026-12-20 a missed P4 gate moves `debug` to TPDE first, R-294. Drops the
    `Backend` trait gate. Rejected: a P4 gate for Cranelift or a hand-written backend.
  - Line budgets: the table scaled to 100k for v1, the type checker largest, then less 2.5k for the dropped flow checks,
    97.5k, then 100.5k, 102.5k and 110.5k since 2026-12-20. Rejected: budgets set only after each phase gate (never
    a target).
  - LLVM: `inkwell` on one LLVM major, the newest at P1a, C++ shims for its gaps, `llvm-sys` only where it blocks,
    R-069. Rejected: `llvm-sys` alone (more `unsafe` to own).
- 2026-12-20, the final review: a sanity and coherence pass over the whole document. The designer decided the items
  marked as such; the rest were proposed by the agent's final review under the designer's standing principle that the
  compiler checks only syntax and meaning, and each names what it reverses and what was rejected.
  - Operators widen an operand losslessly to the other operand's type before the overload is chosen, `u8` to `u64`,
    `s16` to `s32`; calls by name stay exact fit, R-031, R-186, R-192. Decided by the designer. Reverses exact fit for
    operators. Since 2026-12-20 widening joins two known operand types and never chooses between overloads, R-282.
    Rejected: exact fit everywhere (`total * 10 + digit` and `(high << 32) | low` fail), widening for calls too (a `u8`
    into `u32` and `u64` overloads picks by a rule the reader cannot see).
  - `|>` is `std/core`'s operator, a macro written in nya, so it is in v1 at no compiler cost; elided literal
    parameters, R-219, and the header declaration form `.ni` files and overload sets use stay in v1; a header block
    in a function body first waited past v1, was in v1 since the cut-nothing entry below and is gone since 2026-12-22
    (C5), R-218, R-256. Decided by
    the designer. Reverses the deferral of all three. Rejected: deferring them (P6's gate, the examples and `.ni`
    depend on them), `|>` as a language form (compiler work for what a macro does).
  - A cold million-line debug build on 8 cores targets 3 s with a hard gate of 6 s from P4, a miss raised only by a
    dated decision, R-014. Decided by the designer. Reverses the fixed 3 s. Rejected: a fixed 3 s (LLVM and a serial
    link with DWARF give 3 to 6 s), no gate until measured.
  - The tree-walking interpreter keeps its frames and values in a heap arena, and a loop checkpoint copies the arena.
    Decided by the designer. Rejected: a recursive walker (its state on the Rust stack cannot be checkpointed), dropping
    resumption for a replay from the start.
  - Overlapping `*mut` writes by a `thread.group`'s workers are found by simulation instrumentation in `std/sim`, a
    per-scope record of writers to each range, R-250, Gaps. Decided by the designer. Reverses the claim that the
    simulated schedule or ThreadSanitizer finds them there. Rejected: a compile time check, a `thread.group` overlap
    assert, ThreadSanitizer under the simulated scheduler (it needs real threads).
  - The engine is ported from scratch: each module written anew in nya in the new repository, its tests ported with
    it, and the C nyangine, built in its own repository, is the oracle whose outputs per seed are compared, R-179,
    R-191, R-196, P11 to P13. Decided by the designer. Reverses the strangler port: nya archives linked into the C
    engine, a mixed build through a `./build` hook and later `build.nl`, `nyangine-pp` run for C modules, C sources
    leaving the nyangine tree, `nyangine.ni`. Rejected: importing the C engine, gnyame, `nyangine-pp` and `vendor/`
    into the new repository, layout `static_assert`s against C modules. C libraries such as SDL3 stay `@c_import`s.
  - A `let mut` initialized only from untyped literals states its type, and an inner block may not shadow an outer
    `let mut`, R-210, R-261. Decided by the designer. Rejected: either rule alone, Zig's no shadowing anywhere.
  - No safe release mode, What v1 holds. Decided by the designer. Rejected: a Zig ReleaseSafe-style mode keeping
    bounds, alias and handle checks for servers.
  - By the principle: removing from a container during its walk traps through the container's `assert`, R-231; a
    returned run time slice literal was a bug simulation finds, R-114, until a slice literal became constant data,
    2026-12-20, R-280; a literal with captures stands only as a call
    argument, a rule of syntax, R-053; `&mut` of a clause-read field only as a call argument, R-240. Reverses four
    compile time flow and escape checks. Rejected: keeping them (flow analysis against the principle).
  - Float literals round to the nearest value of their type, exactness holding for integers; a non-folding operator
    over untyped operands takes their defaults first, R-261. Rejected: exactness for floats (`0.1` could not be
    written).
  - An inferred `.{ ... }` or `.name` excludes the candidates it cannot build, and a candidate whose compile time
    `requires` fails drops out, so overloads specialize by shape, R-186. Rejected: inferred literals counting for
    nothing (`spawn(.{})` ambiguous), ranking candidates.
  - An untyped literal takes a distinct type wherever it would take the base, so `Money(Euro).(250) * 2` works,
    R-261. Rejected: never (every literal beside a distinct type spelled `Money(Euro).(2)`).
  - `meta.default(T)` is a type's declared default, its `Defaultable` membership: field defaults, an array's element
    default repeated, `.none` for `?T`, R-117, R-237. Rejected: arrays falling back to zero (ignores element
    defaults), no default for `?T` (`Stack(?u32, N)` could not exist).
  - A non-`pub` attachment is seen only where its declaring scope's non-`pub` names are, R-222; free operators and
    foreign attachments come with the import of their scope, which counts as used, R-124, R-258. Rejected: every
    declaring-scope attachment travelling (exports what `pub` did not), binding each operator by name.
  - A file-scope binding of a prelude name is an error, so `std/bench` binds under another name, R-258. Rejected: a
    binding replacing the prelude name for the file (the `#bench` tag would vanish with it).
  - `//` comments may stand above the scope line, and `@single` stands on the line after it, R-238, R-229. Rejected:
    marks above the scope line (a mark would precede what it does not annotate).
  - An import of a generated scope is an edge resolved after its handler runs, R-021, R-260; a cycle through one was
    R-024's error until imports could cycle, 2026-12-20. Rejected: forbidding generation after `.checked`.
  - `Copyable` is dropped: every sized type copies, R-084. Reverses the copy and move distinction left from
    `@must_destroy`. Rejected: naming the non-copyable types (no check uses the distinction).
  - Vector `==` and `!=` give one `b8`, lane-wise comparisons are named calls, R-045, R-110. Rejected: lane-wise `==`
    (no struct with a vector field could be induced `Equatable`).
  - One term each: a module is a scope that is a file, R-026; `meta.Scope` alone, with `meta.module()` the file's
    scope and `meta.scope()` the innermost, R-160; the prelude's shapes live in `std/core`, R-223, R-226; `#` tags.
  - A user's `@c_import` is granted as `"c/<library>"`, R-057, R-130. Rejected: C imports outside grants (a
    simulation could not list them).
  - Hot reload: in `dev` an edit to an inlined callee regenerates its inliners, a function value stored in data is a
    table slot, and every worker thread reaches a safe point, R-016, R-019. Rejected: disabling inlining under
    `nya run` (`dev` loses its `-O1`).
  - LLVM goes through a safe facade in `crates/nya_native`: `inkwell`, `llvm_sys::orc2` and C++ shims; ORC's executor
    side is `std/hot` in nya; ahead of time builds group a file's functions into one module, per-function modules only
    for ORC; compile time results persist keyed by input hashes; the interpreter targets about 1/100 of debug speed,
    measured at P3, R-017, R-069. Reverses per-function modules in every debug build and the 1/10 floor. Rejected:
    `unsafe` LLVM calls in `crates/backend` (breaks the one-native-crate rule), and first linking LLVM's C++ executor
    into programs (breaks R-011), which since 2026-12-22 (E4) maps and relocates for `std/hot` in `debug` programs as a
    temporary shim until after P8.
  - The line budget gains `nya_native`, 2k, and `nya bind`, 1k, raising the total to 100.5k. Reverses the 97.5k total.
    Rejected: leaving them unbudgeted (they would grow unseen).
  - Layout: eight crates everywhere, the root package `nya-tests` owning `tests/` and `benches/`, `benches/` the one
    benchmark directory, tests mirroring each crate, `engine/` and `games/` rows. P6's gate is `examples/algebraic/`
    and `examples/overview.nl` type checks at P10, first its shaders excepted, shaders included since
    the cut-nothing entry below. `std` unlock phases follow nyangine's own
    `requires`, and the engine counts are recounted by one method. A static LLVM build is a machine dependency asked of
    the dotfiles session in week 1, the project's devenv since the devenv entry of 2026-12-22.

- 2026-12-20, the syntax batch: a small core with the rest written in `std`, judged on `overview.nl` first. The agent's
  syntax research and two review rounds proposed each item; the designer decided each.
  - A small core, the rest `std`: declarations and scopes, types, calls, `let`, assignment, `return`, places, blocks
    with a value, the labelled block, capture blocks, `defer`, `switch` with guards, `loop` with `limit`, `asm`, `meta`,
    `quote`, `@macro` and operators with lazy or eager operands, R-267; `if`, `while`, `for`, `and`, `or`, `is`,
    `let ... else`, `assert`, `with`, arrays, slices and f-strings are `std/core`, R-236, R-258. Rejected: a
    compiler-built-in `if` (two paths for one idea; Zig's objection that a library `if` misleads is answered by
    reserving the keywords to the prelude and `@override_syntax`, R-270), Lean's privileged `match`.
  - Control flow as templates: operators whose patterns take block operands `{_}`, a `meta.Code` operand lazy and
    spliced as a tree, a plainly typed one eager, a block spliced so `return` stays lexical, R-268, R-275. Rejected:
    blocks as closures (`return` would leave the closure), Nim's typed and untyped split, `@lazy`, R-203.
  - Precedence as a graph of named groups, as Swift's SE-0077: `@precedence(group)`, chains parsed flat and folded by a
    syntax-only query over group literals, adjacent operators with no path an error offering parentheses, R-269.
    Reverses the 2026-12-19 binding by first character, R-123 struck, and its rejection of declared precedence: the
    pre-pass reads only literals, so parsing stays free of types. `a + b << c` and `a < b == c` parse without
    parentheses, reversing R-123's mixing rule for these; `|>` sits between annotation and the comparisons, as in
    Elixir. Rejected: ordered precedence rows (they rank unrelated operators against each other), numeric levels (the
    breakage Rocq and Haskell see when a library needs a level between two), Scala's first character, `|>` loosest
    (`xs |> iter.count() == 0` breaks, and a pipe would end an `if let` value).
  - Shapes: names may be composite and mixfix; the longest name of one declaring family wins, never across families;
    two imported scopes declaring one pattern shape are an error at the import; `if`, `for`, `while`, `switch` and
    `loop` are reserved to the prelude, R-270. Rejected: a global longest-shape rule (Agda), errors at each use, silent
    shadowing of `if`.
  - Hygiene by scope sets, intended capture only through the syntax parameters `current_loop`, `break`, `continue`
    and `it`, R-271. Rejected: renaming, mixed-site hygiene, a `var!` escape.
  - Each expansion token records its origin; prelude glue collapses to its use, a user macro is an inlined frame,
    `@debug_info` picks; the formatter and language server read the unexpanded tree, and errors name the form as
    written, R-272, R-273. Rejected: one location per quote, stepping into the prelude, printing expansions in errors.
  - A template runs no code; only an `@macro` does, compiled once to native code and cached by its definition's hash,
    each expansion an interned salsa entry, R-274. Rejected: interpreting every macro, prebuilt macro binaries shipped
    with libraries (serde's), a macro server process.
  - Let-chains belong to the core `switch`; the value after `:=` ends at a top-level `and`, R-276. Rejected: a later
    core `let` expression (Rust's path, issue 80357), the value swallowing `and`.
  - Unrolling is its own prelude form, `inline for`, each copy a core labelled block `block:name { ... }` so `break` and
    `continue` keep working, R-075, R-275, R-284. It replaces an `@macro` overload of `for` taken when the walked value
    is known at compile time, decided earlier the same day. `@macro`s stay never overloaded. Rejected: the overload
    (compile time knowledge is no overload axis, a constant array would unroll and lose its loop so `break` escapes, and
    the macro's own `for` would pick itself), templates running code, a one-pass `loop` per copy (a loop where a block
    is meant).
  - The warning on a `while` with no bound is a `std/check` check that finds the `while` by its desugaring identity,
    R-067, R-246, R-272. Rejected: an `@warn` mark (a compiler mark for a library's warning).
  - Arrays, slices and dynamic arrays are `std` types, `Array(T, count)`, `Slice(P)` and `list.DynamicArray(T)`, with
    the shorthands `?T`, `T[N]` and `T[]`; composite names nest in index order up to four, `u8[3][4]` three rows of
    four; indexing returns a place, and the place picks the reading or writing overload, R-034, R-277, R-278. R-114's
    `[T; N]` and R-039's `*[T]` are struck. Rejected: `[T; N]` (a compiler type, nested inside out), `*[T]` (a
    compiler slice with a `mut` rule of its own), `&mut x[..]` (the address of the returned pointer, now a type
    error); `T[N]` was first rejected as syntax alone (no named type for generics and reflection) and is accepted as
    `std`'s shorthand for `Array`.
  - First one declared conversion, `std/core`'s `Slice.reading`, tried only when nothing fits exactly, then since
    2026-12-22 any scope's `@implicit`, seen where imported, the prelude's one `widen` over `std/types`; and two core
    pointer rules: a `*T` read where a `T` is wanted reads the value, and a `*mut T` passes where a `*T` is wanted,
    R-279, R-283. Rejected first: user conversions, since 2026-12-22 allowed; rejected still: no conversion (every
    reading call on a writing slice spelling `.reading()`), reading through a pointer only with `*`.
  - A `.{ }` literal builds through the expected type's `(.{ _ })` hook over the one primitive `meta.storage_literal`,
    R-249, R-280; a slice literal is constant data, so a run time slice literal of locals is gone. Rejected: the
    compiler knowing array and slice literals.
  - Formatting is `f"..."` alone, and each compile time literal's macro finds its own holes, `{expr}` with `{{` for a
    brace, in v1; `io.print_line` takes a `String`, R-195, R-209, R-281. First formatting was a format string with
    option-only placeholders followed by the values, as Rust's `println!("{:.2}", x)`, through a variadic parameter of
    typed values, 2026-12-18; holes were `\{expr}` since 2026-12-19 and waited past v1. Rejected: `\{` holes (escape
    noise, a second hole spelling), holes parsed by the compiler, format strings beside f-strings (two ways to
    format); rejected first: Jai's `%` with run time `any`, a `std/format` scope (clashes with the function name),
    `fmt` (not a full name). Holes holding expressions, first rejected as an expression hidden in a string, are in.
  - `b1[N]` stays a packed array; a bit has no address, so a view of bits is `std/bits`'s `BitSlice`, beside `BitSet`,
    R-239. Rejected: `Slice(*b1)` (`&` of a `b1` is an error), a compiler bit slice.
  - Ranges are generic: `(_ .. _)` and its open forms over any integer `T`, start, end and `Range(T)` sharing one `T`,
    bare literals `s32` only when nothing else decides, R-236, R-261. Rejected: `..` on `u64` alone (`0..4` and
    `0..turns` would find no operator), ends of two types.
  - Overload resolution runs two passes, as Ada's: result-type sets bottom-up, the choice top-down from the expected
    type; widening coerces only after the choice; a read and write pair resolves to reading unless the place writes,
    R-186, R-282. First bottom-up over the whole expression with a step budget like R-080's, 2026-12-19. Reverses that
    search; widening stays the final review's join of two known operand types and never chooses between overloads, so
    `let t: u64 = a * b` over two `u32` multiplies as `u32`, then widens. Rejected: the step budget (exponential over
    slice pairs, literals and widening, rejecting valid code); rejected first: one level (more annotations), unbounded
    constraint solving (Swift's "expression too complex", against R-014).
  - Imports may cycle with no warning: two files may import and call each other, and only a value, type or expansion
    that needs itself is an error, found while typing, R-024, R-198, R-260. Reverses the acyclic import graph.
    Rejected: an acyclic graph (it splits files that call each other), a warning on a cycle.
  - `std/core` is the one prelude, included in every file, and the rest of `std` is imported, `DynamicArray` from
    `std/list`, R-258. Rejected: a larger prelude, no prelude.
  - `todo` is a `std/core` macro over the core primitive `meta.hole(T)`, a value of any expected type that traps if
    reached, R-216, R-267. Reverses `todo` as a keyword. Rejected: a keyword (core for what `std` writes over one
    primitive).
  - A labelled block left by `break name value;` has that value, and one left by a bare `break name;` is `void`, R-284.
    Rejected: `break name` only out of `void` blocks (a search over a block could not yield its find).
  - The crash handler keeps `fn(trap: *meta.Trap) -> noreturn`, R-121; `f` builds its `String` in
    `context.temporary`, so a string kept longer is copied, R-209, R-281. Rejected: a handler of two parameters, `f`
    taking an allocator (every call names one).
  - The plan splits P1: P1a compiles the core alone, its gate written in core forms; P1b adds the template engine,
    hygiene, the precedence pre-pass, generic instantiation and the prelude's `if`, `while` and `for`, and rewrites
    the gate with them, Plan. Rejected: one P1 needing all of it before a first program runs.
  - The line budget gains the expansion engine, 4.5k, and shifts the checker, interpreter and backends, raising the
    total to 102.5k, Line budgets. Reverses the 100.5k total. Rejected: leaving expansion unbudgeted (it would grow
    unseen).
- 2026-12-20, watch mode and crashes, judged on `overview.nl` first; the designer decided each.
  - `nya watch` patches every saved change of a debug or dev build, code, books and compile time code, found by hash,
    and prints what it patched; `nya run` no longer patches, R-018. Rejected: an opt-in `#watch` tag that keeps only
    tagged code patchable (debug builds are fast enough to watch everything), reloading in `nya run`.
  - The budget drops to under 8 ms patched and under 10 ms from save, salsa revalidation to under 3 ms, R-016, R-014.
    Reverses 50 ms and 100 ms.
  - The context is what survives: a change no patch carries reruns `main` in the same process with the context kept,
    and `context.state` carries over field by field by name, R-029, now v1 in P10. Reverses restarting the process and
    registered migration functions past v1. Rejected: keeping locals across a reload (state lives in the context).
  - Every crash report holds every frame's locals in every build, a release build's locations in a separate debug file,
    R-208, R-164. Drops `@watch`. Rejected: marking functions whose locals a release report keeps.
  - The crash handler may draw: the report is written before it runs, `crash.is_sound` tells a trap a check caught from
    one after which memory may be broken, and `crash.viewer_spawn` shows the report from a separate process, R-121.
    Rejected: forbidding UI in the handler, always drawing in-process (fails after `out_of_memory` or a broken window).
- 2026-12-20: the toolchain repository is `project-nya`, developed trunk based with conventional commits, Plan:
  Development. Nothing is versioned until the compiler is finished. The designer decided it. Rejected: `0.MINOR.PATCH`
  versions before then (the designer's call).
- 2026-12-20: `wasm64-web` is a target, first past v1, then in v1 with every target since the cut-nothing entry
  below, so a web application can run
  in the browser, R-285, R-012. Every kind
  of program, front-end web code included, stays technically possible even where none is a goal. The designer decided
  it. Rejected: `wasm32` (breaks the `u64` of R-012), no web target (front-end code would be out of reach).
- 2026-12-20: an import path naming a git repository is cloned by `nya build` into `vendor/` as a submodule, without
  asking, and may name a tag or commit after `@`, R-286. Any host git clones from works. Reverses filling `vendor/`
  by hand with `git submodule add`; since the review's decisions below every command that loads the import graph
  clones; outside a git repository first a plain clone under `vendor/`, then a per-user cache keyed by commit since
  the project and ecosystem research below, where the language server also stops fetching. Rejected: a separate
  `nya fetch` step (the designer's
  call), a lock file (the submodule commit pins it).
- 2026-12-20: the compiler cuts nothing from v1. Every target, `linux`, `windows`, `android`, `none` and
  `wasm64-web`, first with `macos`, out of scope since the review's decisions below, shaders, `@naked`, sections and
  `std/jit`, the debugger and record and replay are designed in from the start and land in phases P8 and P10, R-012,
  R-090 to R-097, R-163, R-165, R-180 to R-182, R-285; once the compiler exists, everything else is `std`. Reverses
  every "Later, past v1." marker and shipping Linux first. The designer decided it: there is time, and taking everything
  into account from the start keeps the design whole. Rejected: growing the compiler past v1 (a late feature bends what
  was built without it).
- 2026-12-20: the compiler's line total aims at 100k, and a little past it is fine; each component's budget still
  fails CI when passed, Line budgets. First the 102.5k table stood, decided by the designer; then the total rises to
  110.5k since 2026-12-20 for what moved into v1: the SPIR-V backend 4k, the debug adapter with record and replay 3k,
  and 1k more for linking and targets. The designer accepted the agent's proposal.
- 2026-12-20, the review's decisions. The designer decided each of these on the second full review:
  - Running on other targets: `nya run`, `nya watch`, `nya test` and `nya debug` start a non-host target through a
    runner per target, `qemu-user`, `qemu-system` for `none`, Wine, `adb` and a headless browser; hot reload patches
    where the system allows writable-then-executable memory, and on `none` and `wasm64-web` `nya watch` restarts and
    carries `context.state` over; `nya debug` uses the agent, QEMU's gdb stub or the browser's debugging protocol;
    `out/bin/` takes each target's form, and a single file cannot target `none`, R-287, R-288, R-002, R-014, R-018,
    R-029, R-163, R-181, R-207. Reverses running on the host only. Rejected: building other targets without running
    them (examples on Android, bare metal and the web would go untested), patching on `none` and web (neither maps
    code it wrote).
  - `wasm64-web` gets threads through shared memory, with the cross-origin isolation headers its page needs, and
    WebGPU, `@shader` entries translated to WGSL through `naga`; `nya` writes the page and its JavaScript glue; its
    platform modules are fixed, `std/process` and `std/jit` absent, and the new platform module `std/web` reaches the
    DOM and page storage, R-285, R-094, R-130. Resolves the open question on shaders for the web. Reverses
    `std/os/web` reaching the DOM directly. Rejected: single-threaded web builds (`std/thread` would differ by
    target), no GPU on the web, Tint (a C++ translator beside a Rust crate that reads SPIR-V already).
  - Git imports are cloned by an embedded pure-Rust client, `gix` with `rustls`, from every command that loads the
    import graph, first `nya lsp` included, then every command but `nya lsp` since the project and ecosystem research
    below; outside a git repository first a plain clone, then a per-user cache keyed by commit since that research;
    the fetch crosses the compiler's effect table, so a seed replays it; first an import without `@` took another
    import's pin, then the root's import decides since that research; `vendor/` paths never hold the `@`, R-286.
    Reverses `nya build` alone cloning, through any git the host has. Rejected: calling the system
    `git` (a machine dependency), cloning only in `nya build` (the editor would show missing imports).
  - Floats keep `==`, `!=`, `<`, `<=`, `>` and `>=` as operators but are no member of `Equatable`, `Hashable` or
    `Ordered`, so a type with a float part gets no induced `==` and is never a hash key, R-110, R-116, R-223, R-226,
    R-237. Reverses nothing; it settles the contradiction between "every scalar gets `==`" and the shapes. Rejected:
    floats in `Equatable` (induced struct equality would break on NaN), no `<` on floats (every numeric loop would
    need a named call).
  - An untyped literal converts into a distinct type in any module, and the type's `requires` clause is checked on it
    while compiling, so `Celsius.(200)` and `let t: Celsius = 200;` are compile errors; run time values keep R-044
    and R-154, R-261, R-033. Reverses nothing; it settles R-261 against the distinct-types lead. Rejected: literals
    converting only in the declaring scope (every test and constant table would need a parse call).
  - The magic-number clause of R-138 is struck: no check bans a literal other than `0` and `1`. Reverses that
    clause of 2026-12-18. Rejected: keeping it (nearly every example in this document broke it).
  - `build.add_scope` is allowed at any message: before `.checked` the scope's declarations follow the adding message
    and `.checked` waits for them; at `.checked` or later it starts a new round, its declarations and a new `.checked`,
    until a round adds no scope, bounded by the executable's `round_limit`, R-260, R-243. Reverses `add_scope` only
    before `.checked`. Rejected: forbidding it at `.checked` (a generator reading the whole typed program could not
    add its output).
  - A Linux build with a window or GPU links glibc dynamically against stub libraries and headers of one fixed old
    glibc version that `nya` ships, as zig does; the static build keeps musl, R-011, R-013. Reverses loading "the
    system's C library" with only musl headers shipped. Rejected: musl for the dynamic build (most distributions'
    drivers are built against glibc), the host's glibc headers (a machine dependency).
  - macOS: first a v1 target, out of scope since 2026-12-20. Nothing in the language prevents a `macos` target
    later, but it has no phase, its libSystem stubs leave `vendor/`, and its runner and debug info go, R-011 to
    R-013, R-287, What v1 holds. Rejected: shipping Apple SDK pieces (the designer will never hold an Apple SDK, and
    windowed macOS needs it and Apple's signing), a user-supplied SDK path (work for a target nobody here can test).
  - Agent fixes the designer has not ruled on: a bare `loop` without `limit` means `limit none` and is listed like
    `while`, R-067; the crash handler is only the `@crash_handler` function, `context.crash_handler` dropped, R-200;
    `assert` lowers to a `switch` and a trap intrinsic with R-259's operand hook, R-267; a `$` parameter takes a
    literal capturing run time locals, instantiated in place and never a closure, R-053, R-217; an operator joins its
    operand types by widening before `$T` binds, R-031, R-120, R-282; `@trace` may stand before a block, R-073;
    every target is little-endian, R-012; a native macro's cache key holds the target, R-274; `build.target` is a
    `build.Target` of `arch`, `os` and `features`, R-232; `project-nya` is the one repository, the C nyangine
    staying in its own until the port retires it; citations of the struck R-103 and R-119 point to R-210; the skipped
    ids are listed under How to use these documents; C for `none` and `wasm64-web` compiles freestanding, R-013.
- 2026-12-20, backend and target research: the agent proposed these in
  `notes/2026-12-20-backend-target-risks/RESEARCH.md`, its list "Decisions to take now" and its niche cases, and the
  designer adopted them, without the note's macOS parts, since macOS left the scope that day:
  - The C ABI is clang's: every `@c_import`, `@c_export` and `c_fn` signature is classified through the embedded
    clang's `CodeGenABITypes`, moving to LLVM's ABI library once it covers every target; variadic calls only to `.ni`
    functions declared variadic; `f16`, `f32x4`, struct returns, over-aligned structs and `u128` as clang passes them,
    R-303, R-057. Reverses nothing; R-057 named no lowering. Rejected: an own per-target classifier (Zig still files
    bugs against its own in 2026), waiting for LLVM's ABI library (it covers two targets).
  - A seeded differential test against clang-built C, `tests/c_abi/`, gates the scalar half at P1a and aggregates at
    P3, then runs under every runner at P8. Reverses aggregates first meeting C at P8. Rejected: testing C calls only
    through SDL3 at P8 (a wrong classification looks like float drift there).
  - `nya bind` writes one `.ni` per differing target, takes layouts and bit-fields from clang's record layout, binds
    `int`, `long`, `unsigned long` and `char` as the per-target `c_int`, `c_long`, `c_ulong` and `c_char`, binds
    object-like macros as constants and lists the function-like ones it skipped; `@c_layout` refuses `b1` fields and
    empty or zero-sized fields, R-304, R-058. Reverses one `.ni` per header for every target. Rejected: arocc as Zig
    does (nya embeds clang anyway), `long` as `s64` (it is 32-bit on Windows).
  - LLVM is pinned to an exact point release, upgraded at most yearly on a dated decision, built once per host in a
    cached job with only R-012's targets, all LLVM and clang calls behind `crates/nya_native`, and a size budget for
    the `nya` binary, first 200 MB, R-069; P1a gates the cached link and P10 rehearses an upgrade. Reverses pinning a
    major only. Rejected: following LLVM's six-month cadence, a distribution's shared LLVM.
  - glibc stubs come from one Zig-style symbol database with a floor version in `build.nl`, its default stated when
    P8 starts; every `vendor/` set records its upstream version and licence in `SOURCE`, checked by the tests,
    R-011, R-302. Reverses the stub libraries of one fixed old version. Rejected: one stub set per glibc version
    (larger, and still one floor).
  - Android is one `NativeActivity` form with no Java: `std/build` writes the binary manifest, aligns `.so` entries
    to 16 KB, signs v2 and v3 in Rust, links with 16 KB pages, for one pinned minimum API level; other ELF targets
    link for their architecture's largest page, R-300, R-011. Reverses nothing; R-288 named only the signed `.apk`.
    Rejected: Gradle and aapt2 (the Android SDK as a machine dependency), 4 KB pages (Google Play refuses them).
  - Every Windows executable, `nya` included, carries a manifest with `longPathAware`, the UTF-8 code page and
    per-monitor DPI awareness, and `nya` opens paths through `\\?\`, R-301. Rejected: `rc.exe` (a Windows SDK tool),
    relying on the registry's long path setting.
  - `wasm64-web` stays with its price stated: Chromium and Firefox only until Safari ships memory64, memory64's cost
    measured by `benches/runtime_web` without a gate, `build.web.threads = false` for hosts that cannot send the
    isolation headers, JSPI for asynchronous calls, traps as `unreachable` with no exception handling, no relaxed
    SIMD, buffers over 2 GB refused unless the adapter allows them, no `@naked` and no `asm(.wasm64)`, R-285, R-042,
    R-180, R-241. Reverses threads being the only web form; they stay the default. Rejected: `wasm32` (breaks the
    `u64` of R-012), Asyncify (code size and speed), dropping the web target.
  - Shader code counts in `u32`: `.count`, indices and range bounds are `u32`, and `u64`, `s64` and `f64` are errors
    unless the entry states `requires gpu.int64` and no `wasm64-web` target is built, R-091, R-012. The designer
    confirmed this one explicitly. Reverses R-012's "`u64` everywhere" for shader code only. Rejected: `u64` in
    shaders (WGSL has none and many phones lack `shaderInt64`), emulating 64-bit integers as pairs (slow and silent).
  - The GPU backend lowers from the checked tree's regions, one SPIR-V construct with its merge block per region,
    multi-level `break`, `?` and early `return` through flag variables; it emits a fixed SPIR-V subset tested in
    `spirv-val`, naga and SPIRV-Cross, R-090, R-094. Reverses lowering from nya IR's SSA CFG. Rejected: a general
    structurizer as rust-gpu's SPIR-T (a project of its own), LLVM's SPIR-V backend (Vulkan shaders are future work
    there).
  - `gpu.wgsl` goes through naga linked as a crate, as decided earlier today; DXC is not shipped, `gpu.dxil` needs it
    installed, and `std/gpu` on Windows defaults to Vulkan, R-094, R-011. Reverses Windows importing Direct3D by
    default. Rejected: shipping DXC (a large binary under its own licence).
  - `std/core` defines `memcpy`, `memmove`, `memset` and `memcmp` for `none` and `wasm64-web`; compiler-rt's builtins
    are compiled from vendored source per target and always linked; an undefined builtin on `none` is a link error
    naming LLVM's call site; stack probes are on everywhere but `none`, R-305. Rejected: libgcc (GPL and per-host),
    pulling a libc into `none`.
  - The context is a hidden parameter, read from a per-thread slot only at `@c_export` entries, a register the
    program's entry sets on `none`, R-200, R-227. Rejected: thread-local storage (absent on `none` until the program
    sets it up).
  - `@interrupt` exists for `x86_64` and `riscv64` only; `aarch64` vectors are `@naked` functions in a `@section`;
    a `riscv64` `asm` block states its extensions, R-180, R-241. Rejected: a hand-written AArch64 interrupt
    convention (LLVM has none).
  - Every function ORC links on Windows registers its unwind table, so traces walk patched frames; on Windows
    `nya debug` is the debugger for patched code, Debugging and debug info. The note's `.dSYM` writer is dropped with
    macOS. Rejected: relying on the GDB JIT interface on Windows (its debuggers do not read it).
  - The embedded clang compiles all C with `-ffp-contract=off` and no fast math; the oracle's C nyangine is built the
    same way, asked of the nyangine session first as a P11 prerequisite, since 2026-12-22 before P3's first
    float-bearing probe (E3), and the oracle refuses a build without the flag,
    R-013, R-191. Rejected: allowing contraction on both sides (FMA availability differs per target).
  - NaN is canonical wherever its bits are observed, hash, serialization and state hash, and arithmetic keeps its
    bits; `std/math` is correctly rounded or states its bound; shader GPU and CPU runs compare as R-090 states, R-042,
    R-095. The cross-architecture state hash gate sits at P8, where cross builds start, not the note's P7. Rejected:
    canonicalising every NaN in arithmetic (Wasmtime measures its cost).
  - nya file names are lowercase ASCII under 200 bytes of path, and no file of a project or clone has a Windows
    reserved name or a case-only twin, enforced at load and by `nya check`, R-306. C sources keep their own case,
    since SDL's do not follow the rule. Rejected: case folding at load (hides the conflict until a Windows clone).
  - Two P3 spikes beside the language phases, `first_light` on `wasm64-web` with threads and WebGPU in headless
    Chromium and Firefox, and a compute shader through `spirv-val`, naga and SPIRV-Cross, plus a `nya bind` spike on
    SDL3's headers, Plan. The note's macOS spike is dropped with macOS.
  - Not taken: the note's `.ni` for Apple frameworks, the user-supplied macOS SDK, Developer ID signing and the
    `.dSYM` writer, all macOS. The note's web hot reload by module reinstantiation and its "no stepping in browser
    devtools" stay as R-287 has them, decided earlier today.
- 2026-12-20, project and ecosystem research: the agent proposed each item in
  `notes/2026-12-20-project-ecosystem-risks/RESEARCH.md`, its decisions and its niche cases, and the designer adopted
  them all; decisions 16 and 17 by choosing the research's version over R-286's earlier text.
  1. Port probes: from P1b every phase gate ports one real nyangine file by R-190's table and matches its C twin for
     100 seeds, P1b a pure leaf, P3 an arena and a pool, P6 tagged unions, P9 the job system, R-191, Plan. Reverses
     the first contact of real C at P11. Rejected: waiting for P11 (the port would find missing forms after ten phases
     built without them).
  2. The oracle of `engine/oracle/` moves from P11 to P3 and runs probes through the interpreter before LLVM, Plan.
     Reverses the oracle as a P11 harness item. Rejected: an oracle only once LLVM runs everything.
  3. The oracle pins the C nyangine commit each file was ported from, in `engine/oracle/pins.nc`, built in a
     worktree; a re-pin is a dated change, R-191. Reverses an oracle built from the moving C head. Rejected: following
     the C head (every later C change would turn a ported module red).
  4. Oracle comparisons use typed values and bit patterns, never formatted text, R-191. Rejected: comparing printed
     output (`%g` and f-string digits differ though the values agree).
  5. An agent task is well-formed only with a mechanical verifier, stated in `AGENTS.md`; the oracle is per file; CI
     prints one line per failure, samples 10% deterministically for agent runs and reports line budget diffs per
     change, Development, P0. Rejected: per-module oracles (agents would all hit one bug at once).
  6. Only `crates/nya_native` names LLVM types, `inkwell` and `llvm_sys` included, a CI check from P1a, Source layout.
  7. The LLVM major moves at most once a year by a dated decision, gated by P8's cross-target examples and P10's
     three-way differential, the LLVM build a CI artifact cached by the pin, Dependencies. Rejected: following every
     major (weeks a year), skipping majors indefinitely (a target fix lands only in a major nya cannot take).
  8. salsa is confined to the database and query modules, a CI check from P2, and upgraded only at phase boundaries,
     with a hand-written memo table as the written fallback, Salsa, with a fence around it.
  9. Every repository of a program is checked out once, at the root's `vendor/`; a package's own `vendor/` and
     `.gitmodules` are ignored, R-291. Rejected: nested `vendor/` per package (a recursive clone, git's worst bugs),
     content-hash duplicates as Zig keeps them (two copies of one engine in one program).
  10. The root's `@` for a repository wins for the whole program, with a warning per disagreeing package; two packages
      disagreeing without a root import is an error whose fix adds it, R-291. Reverses R-286's error for every
      disagreement. Rejected: minimal version selection (needs versions nya does not have), a manifest of overrides.
  11. A package may not import a git path without `@`; only the root may, R-291.
  12. The submodule's recorded commit is the truth: an `@` disagreeing with it fails the build naming both commits,
      and only the new `nya update <path>` moves it; a tag resolves to a commit once, R-286, R-001. Reverses checking
      out "another commit than the `@` names" without asking, which turned a moved tag into a silent upgrade.
  13. `nya` honours git's `url.<base>.insteadOf`, so a project mirrors every dependency on its own forge, R-286.
      Rejected: a mirror setting of nya's own (git's already exists).
  14. `gix` fetches one commit, shallow; `nya` writes the tree, `.gitmodules` and the gitlink itself in
      `crates/frontend/src/checkout.rs`, R-292, about 1k more lines under scopes, modules and packages, a raise of
      that budget still to be made in Line budgets. Rejected: waiting for gix's checkout and submodule editing.
  15. A checkout runs no hook, follows no nested submodule and refuses escaping symlinks, `..`, carriage returns,
      `.git` components and case-fold collisions, the shapes of CVE-2024-32002 and CVE-2025-48384; SHA-256
      repositories are a diagnostic in v1, R-292.
  16. Outside a git repository a git import is fetched into a per-user cache keyed by repository and commit, read-only,
      warning when unpinned, R-286, R-021. Reverses the plain clone under `vendor/` of the review's decisions above.
      Rejected: the plain clone (a single-file program has no repository to hold the pin).
  17. HTTPS only, through git credential helpers, nothing stored by `nya`, no SSH; the language server never clones
      or fetches and reports a missing repository, R-286, R-081. Reverses `nya lsp` cloning, decided in the review
      above. Rejected: cloning from the editor (opening a file would pull code and prompt for credentials), SSH (a key
      agent per platform).
  18. `file.embed` is confined to the calling file's repository after symlinks resolve; an embed of another
      package's file is an error, R-105. Reverses an unconfined relative path, through which a dependency could bake
      a secret into its build.
  19. A vendored package's `@macro`s run in the interpreter unless the root `build.nl` grants native compilation, the
      project's own macros native by default, R-274, R-307. Rejected: native for all (an out-of-bounds write owns the
      compiler), interpreted for all (the project's own macros lose their speed).
  20. Only the root `build.nl` runs; `Builder` requests carry their package, and a package's process runs and writes
      outside `out/` need a root grant, R-307.
  21. Security states that purity guards determinism and the build, not trust: a dependency's run time code is
      trusted as one's own, Security.
  22. In `nya lsp` native macros run in a restartable child process, so a crash is a diagnostic, R-081, LSP and the
      tool surface. Rejected: in-process with `catch_unwind` (it does not catch a signal).
  23. Language server latency budgets: completion and hover p99 under 50 ms, open-file diagnostics under 200 ms
      after an edit, at 1M lines, gates from P5, R-312.
  24. A generated build-equals-editor test, `nya check` against a replayed LSP session per seed, from P2, R-081.
  25. The tree-sitter grammar parses only the flat pre-fold form and word patterns as generic `word {block}`; user
      operators get semantic tokens from the server, R-007.
  26. "As good as Rust's" means a seeded one-mutation suite: one diagnostic, its span on the edit, its certain fix
      restoring a checking program, the rate tracked from 90%, R-309, R-140. Rejected: golden tests alone (they show
      a rendering held, not that the first error points at the mistake).
  27. Not taken: windowed macOS builds needing a user-supplied SDK, since macOS is out of scope, decided earlier
      today.
  28. `hello` compiles for every row of the target table in CI from P1a, linked from P8, where each target runs on
      its runner of R-287; the macOS row and its Mac runner are not taken, macOS being out of scope.
  29. Not taken: choosing a macOS CI runner, for the same reason.
  30. P8 records `wasm64-web`'s speed against native on `benches/runtime_release` and the browsers that load it, as a
      dated measurement. Rejected: a wasm32 target (breaks R-012's `u64`).
  31. External git packages carry no compatibility promise before v1; an incompatible major is a new path by
      convention; v1 adds one optional language edition number, its form decided at P11, R-293, R-286.
  - The niche cases land with them: a branch `@` is an error and a tag beats a branch of its name, a commit hash
    is the full 40 hex digits, a submodule listed but not checked out is fetched at its commit, offline a missing
    repository is a diagnostic and never a partial build, a repository's key is its lowercased host and reported
    path with other spellings warning, a redirect is followed once and warns, a package importing the root back is
    a cycle through the root's checkout, a refused login names the helper setup, R-286, R-291, R-292; Failure modes
    19 to 21 and 24 to 30.
- 2026-12-20, type system research: the agent proposed these in
  `notes/2026-12-20-type-system-risks/RESEARCH.md`, its "Decisions to take now" and "Niche cases to specify", and the
  designer adopted all of them; shaders counting in `u32` was decided apart, R-091.
  1. A function literal without parameter types and a name written as a value are postponed arguments that never
     choose an overload, R-313, R-186, R-219, R-282. Reverses nothing; it closes the input that makes C#'s
     resolution NP-hard, Lippert's 3-SAT encoding. Rejected: checking a literal once per candidate (exponential when
     nested, as Swift's solver is), Kotlin's refinement by a literal's return type (it can oscillate).
  2. A node's set is a sorted list of type patterns, with the holes a free `$T` leaves, plus at most one literal
     class held as a predicate, R-282. Rejected: retrofitting patterns when `?T` lands in P6, enumerating a literal
     class (it holds every `distinct` over its base).
  3. The widening join applies only between two single known operand types; a set operand fits only exactly, so
     `math.sqrt(2.0) * x` with `x: f32` takes the `f32` overload, R-031, R-282. Rejected: joining sets (the cross
     product widens `x` and makes the expression silently `f64`, widening then choosing).
  4. Ambiguity counts derivations, not candidates, R-282. Rejected: counting candidates (one candidate reached two
     ways would pass unnoticed).
  5. The wrap of R-120 and a declared conversion, R-279, are a second tier tried per node, R-186, R-282, so `f(3)`
     over `f(?u32)` and `f(u64)` takes `u64`. Reverses the wrap counting for nothing during the choice. Rejected: a
     tier per expression (a conversion deep in one argument would change the choice at the root), an error for the
     `?u32` and `u64` pair.
  6. One literal defaulting rule for calls and operators: where only untyped arguments tell fitting candidates
     apart, they take their defaults once and the filter runs again, so `math.sqrt(2.0)` alone is `f64`, R-261,
     R-186, R-282. Reverses a call by name with several literal fits being an error. Rejected: keeping the two rules
     (`math.sqrt(2.0)` an error while `2.0 ~= x` resolves).
  7. Resolution in a definition-checked generic body is final; only `inline for` copies and compile time branches
     resolve per instance, R-084. Rejected: re-resolving per instance (a body checked once would mean two things),
     C++'s per-instance checking (late, deep errors).
  8. `std/core` adds `IntegerLiteral` and `FloatLiteral`, and a literal takes a generic `T` only through them, its
     range checked per instance, R-310, R-223, R-261. Rejected: literals converting into any `T` (nothing at the
     definition would say the body needs it).
  9. R-085 shares an instance only when the layout and every function, operator, default and reflection read
     resolved through `T` agree, R-085. Reverses sharing by layout alone. Rejected: layout alone (a shared body would
     call one distinct's `hash` for both), sharing late as rustc's removed polymorphization tried.
  10. A type constructor's compile time parameters take keyable values only, floats by bits after NaN
      canonicalization, strings and slices by content, never a raw pointer, `meta.Any` or a closure, R-311, R-071.
      Rejected: equality by `==` (`0.0` and `-0.0` one type, NaN never equal to itself), pointers by address
      (allocation order changes with edits elsewhere).
  11. Instantiation nests at most 64 deep, raised by `limit depth N` on the constructor, R-311, R-067. Rejected: the
      step budget alone (it counts steps, not instantiations, so polymorphic recursion runs until memory ends).
  12. A trap or budget overrun in a `requires` entry during resolution is a hard error at the use, and a cycle
      through resolution is an error naming the chain, R-186. Rejected: dropping the candidate (C++'s substitution
      failure, errors vanishing into "no candidate fits").
  13. Interned types key on the stable symbol plus R-289's canonical encoding, never interning order, R-311.
      Rejected: interning order (cached artifacts and hot reload would see a type change identity).
  14. Shape requirements match contravariantly in parameters, R-223, R-186. Reverses "a `*mut Self` satisfies
      `*Self`". Rejected: the old sentence (a generic body holding a `*T` would write through it, breaking R-047).
  15. Defaults are found through an index from name to defaulting shapes, membership is a memoized query, and two
      applicable defaults are an error at each use, R-223. Reverses the error naming both at no stated place.
      Rejected: scanning every shape per operator use (defeats laziness), an error at the declarations (a `std`
      release would break code that never uses the operator).
  16. Attaching `(_ == _)` also leaves induced `Hashable`, and induced `Equatable` excludes raw pointers, which keep
      `==` by address as operators, R-237, R-110. Reverses induced equality over pointers. Rejected: shallow pointer
      equality nobody asked for, keeping induced `Hashable` beside a custom `==` (equal keys hashing apart in `Map`).
  17. Induction over a cycle is coinductive, for induced shapes only, R-237. Rejected: inductive proof (no recursive
      type would be `Sendable`), coinduction for written shapes (the unsoundness rustc documents).
  18. An inherited function returning `Result` or `?` of a predicated distinct reports `.predicate` or `.none`
      instead of trapping, so `Score.parse("11")` is `.error(.predicate)`, R-154. Reverses checking every inherited
      return by a trap. Rejected: the trap (a bad config value would crash the program, against R-240).
  19. A predicated distinct has no range and no `Integer` membership, its `meta.default` and `meta.zero` are checked
      at compile time, and a distinct's substitution never enters another type constructor, R-154, R-033. Rejected:
      ranges over it (the end lies outside the type, as Ada forbids), substituting inside `Slice(*u8)` (raw bytes
      would become unchecked values).
  20. Exhaustiveness has a row budget, reachability is judged at the definition, no float pattern exists, and
      or-pattern bindings agree in type and mutability, R-046, R-212. Rejected: no budget (rustc shows the check is
      NP-complete), per-instance reachability (a generic body would fail for `E = noreturn`), float patterns with a
      rule for `-0.0` and NaN.
  21. On `none`, address zero stays `.none` for `?*T` and is reached only through `std/mmio` with
      `null_pointer_is_valid`, R-254, R-181. Rejected: a tagged `?*T` on `none` (a second layout for one type).
  22. Overflow and division checks lower to a per-site `nomerge` trap with kind and site in a side table, R-121,
      and `math.sum_wrap` gives a vectorizable sum, R-032. Rejected: passing kind and site as call arguments (Dan
      Luu measured 28% against 1% for a bare trap), LLVM's default trap merging (it loses the site).
  23. `div_truncate(min, -1)` traps, every `rem_*(min, -1)` is `0`, untyped constant `/` follows Go, a shift never
      joins its operands, and an unsigned type widens into a strictly wider signed one, R-116, R-261, R-031, R-192.
      Reverses shifts joining and leaves `u32 < s64` defined. Rejected: rational untyped division then failing as an
      integer, floored untyped division, crossing signedness in any other way.
  24. `convert.truncate` and `convert.round_nearest` trap on NaN and out of range, and `convert.saturate` maps NaN to
      zero, R-031. Rejected: LLVM's poison (Rust 1.44's undefined behaviour in safe code).
  25. Shader integer arithmetic wraps and divides as WGSL, the stated exception to R-032, with floats outside R-042,
      R-095, R-032, R-042. Rejected: traps in shaders (a GPU has none).
  26. Hygiene keeps scope-set semantics held as rustc's per-expansion mark chains, prelude expansions are interned by
      shape, and built-in checking of the prelude's templates comes only by a dated decision if the P1b budget fails,
      R-271. Rejected: a scope set per identifier with subset tests (the most expensive form, for templates that bind
      nothing their caller sees), built-in checking now (it breaks R-236 before numbers show the need).
  27. Structural error unions number their tags by sorted variant name, R-253, and untyped anonymous struct literals are
      structural types, R-102, R-213, since 2026-12-22 only as the argument of a `$T` parameter (T10, K1). Rejected:
      tags in written order (two orders of one type, two layouts), one nominal type per literal site (every `log.info(.{
      ... })` would instantiate its callee anew).
  28. The expected type comes only from the expression's own statement, R-282. Rejected: types flowing back from
      later uses (no rule should ever let one, and someone would come to rely on it).
  29. The gates: P2's brute-force resolver differential over 100k seeds, P5's identity metamorphic test, P6's
      Lippert program and hash-equality property, P3's edge-value arithmetic differential and checked-versus-wrapped
      loop budget, P1b's template density benchmark, Plan.
  - Adopted with them from the note's sections: a family's choice changes the call, never the tree, R-270; induced
    `hash` walks parts, never padding or unused `b1` bits, R-237; reading `meta.storage` before writing it traps with
    the new trap kind `uninitialized` where checks are on, is a compile time error in the interpreter and is frozen
    where checks are off, R-277, R-121; `std/core` gains the shape `Unsigned` for the shifts' right operand, R-116,
    R-223. The kind's name and `Unsigned` are the agent's.
- 2026-12-20, runtime and simulation research: the agent proposed these in
  `notes/2026-12-20-runtime-simulation-risks/RESEARCH.md`, its "Decisions to take now" and "Niche cases to specify",
  and the designer adopted all of them, macOS dropped from every gate since it is out of scope.
  1. A happens-before race detector in `test` and `fuzz` builds: the compiler instruments loads and stores that may
     reach shared memory, every crossing is an edge, R-297, R-259, R-250, R-235. Reverses R-250's per-scope record of
     writers through captured views and the claim that the simulated schedule finds a pointer kept past
     `mutex.locked`. Rejected: the per-scope record (blind to a pointer passed through a channel, a payload, a queue or
     the context), lockset detection as Eraser does (false positives on fork-join and handoff), TSan on real threads
     alone (outside the seeded schedule).
  2. C11 weak memory for `Atomic` under `std/sim`: a history of 8 stores per location and a seeded read-from choice,
     a litmus suite and native `aarch64` CI, R-202. Reverses nothing; an interleaving scheduler showed only
     sequentially consistent runs. Rejected: exhaustive model checking as GenMC does (cost), x86 CI alone (TSO hides
     most reorderings).
  3. The backend never emits LLVM's `noalias`, `nocapture` or another unaliased-pointer parameter attribute on a nya
     pointer; R-087 becomes scoped `!alias.scope` and `!noalias` metadata among the checked `*mut` and `Slice(*mut T)`
     arguments of a function, calls inside carrying none, held by a P10 differential against `-O2` without it and a
     P6 test that no module carries the attribute, R-087, Backends, Gaps. Reverses "the release backend tells LLVM
     the arguments do not alias each other": `noalias` speaks of every other pointer, so `hit(&context.state.player)`
     with `hit` writing `context.state`, or a callee reaching its argument through a pointer stored earlier, was
     undefined behaviour in LLVM's terms whatever the spec assumed. Rejected: `noalias` where the check is compiled
     in (the check sees byte ranges of arguments only, not stored pointers, with R-088 dropped), no alias fact at all
     (loses the one fact the check proves).
  4. AddressSanitizer in `debug`, `test` and `fuzz` as one compiler hook, HWASan on `aarch64` Android, with
     `std/arena` and `std/handle` calling its poison interface, R-188, R-259. Reverses unmapping or protecting freed
     memory. Rejected: `mprotect` per free or reset (system calls per frame, and `vm.max_map_count` runs out before
     memory), MTE as detection (probabilistic, Arm v9 only).
  5. Freed memory is reused after a quarantine of 1 GiB by default, a `build.nl` setting, R-188. Reverses "never
     reuse an address" (128 TiB of address space in ten hours at 64 MiB a frame) and drops release quarantine "until
     no handle reaches it" (a heap scan, a garbage collector by another name).
  6. Handle generations are 32 bits, and a slot is retired at wrap, R-187. Reverses nothing; the width was unstated.
     Rejected: wrapping (a stale handle would read a new value).
  7. R-208 splits into a capture in the crashed process, preallocated, lock-free and signal-safe, of registers,
     stacks up to 1 MiB, module list, rings and trap record, and rendering out of process from the debug file, in the
     viewer, `nya crash <report>` or the handler's sound path; the share of locals located at `-O2` is a P10 budget,
     R-208, R-164, R-259, R-001. Reverses "every frame's locals" walked and formatted in the trapping process. The
     command is `nya crash <report>`, the agent's name for the note's `nya crash show`, one verb as the other
     commands. Rejected: rendering in process (it allocates, locks and walks DWARF over possibly corrupt memory).
  8. A `@secret` type mark: such values are captured but never rendered or sent, R-208, R-073. Rejected: a `#` tag (the
     compiler writes the mark into the debug info, so it is a mark). Since 2026-12-23 it is that tag, `#secret`, below.
  9. A `wasm64-web` report carries no locals in release, and `debug` records them through a shadow record of each
     frame's locals, the one target exception, R-208, R-308. Rejected: claiming locals everywhere (a wasm program
     cannot read its own stack).
  10. A recording carries the build id and a digest per crossing; replay refuses another build and stops at the
      first divergence; a C library neither simulated nor recorded at its boundary refuses `-record`; no `std` hash
      or order uses addresses; replay checkpoints `context.state`; durable workflow steps carry versions, R-165,
      R-224. Reverses nothing; the spec promised bit-for-bit replay without saying how a divergence shows. Rejected:
      rr's single-core serialization (slow on parallel work), recording every instruction as Windows Time Travel
      Debugging does (cost).
  11. The context pointer is an implicit first parameter of nya's calling convention in a register, as in Odin, with
      a thread-local slot only for entry from C and the crash capture, R-315. Reverses nothing; the spec never said
      how the pointer arrives. Rejected: thread-local storage (a call per access on Android's emulated TLS).
  12. In `release`, `bench` and `profile` a context field the reachable program only holds at its default becomes
      direct calls, R-224. Reverses "the one indirect call per effect costs nothing beside the system call behind
      it". Rejected: always indirect (blocks inlining and vectorization of random draws and arena pushes).
  13. A C callback binds its context at registration through a `c.callback` trampoline; an unbound foreign thread
      gets a template context the program sets and a simulation replaces, freed at thread exit, R-227. Reverses "a
      thread C started gets a fresh default context" (it held the real tables, so a simulated audio callback
      escaped the simulation). Rejected: building a default context by hand in each callback, as Odin's users do.
  14. Signals never run nya code except crash capture; `std/process` makes them queue entries, ignores `SIGPIPE` and
      offers no `fork`; `std/io` picks io_uring, epoll or IOCP at run time with a fallback, R-317. Reverses nothing.
      Rejected: nya signal handlers (no context is safe at an arbitrary instruction), io_uring only (disabled on
      Android and on hardened hosts).
  15. Trap kinds `stack` and `fault`; a guard page and an alternate signal stack for every nya thread; chaining to
      Android's runtime handler; drawing in process only for a sound trap on the window's thread through
      `crash.can_draw`, R-121, R-316. Reverses drawing in process after any sound trap; `crash.can_draw` is the
      agent's name. Rejected: a signal from C without a kind (a test could not `#traps` it).
  16. `#program.Shutdown` runs only on orderly exit and is never the place for durability; `std/app` delivers the
      platform's lifecycle as events; shutdown reports unjoined threads; `std` registers no `atexit`, R-206.
      Reverses Shutdown running whenever "the program exits". Rejected: running it from `atexit` or a signal (it
      never runs when Android or a browser ends the program).
  17. Three leak kinds, resource pairs, freeing allocations and arena growth past a per-reset budget, checked after
      each test, `sim.run`, `thread.group` and the last shutdown function, R-318. Reverses nothing; when the check ran
      was unstated. Rejected: allocation leaks alone (an arena frees by reset, so a growing arena never showed).
  18. One choice source, `test.Source`, behind generators, property tests and the fuzzer; shrinking of the choice
      sequence; a test failing past a 50 percent rejection share; corpus entries keeping bytes, printed value and a
      type hash, R-166. Reverses rejection with only a reported share. Rejected: three separate engines (they drift),
      per-type shrink functions.
  19. `sim.run` draws `context.random` from the fuzz input under `nya fuzz`, and the engine is `std/fuzz` in nya over
      SanitizerCoverage, without libFuzzer, R-166. Rejected: libFuzzer (its authors stopped active work on it).
  20. Simulated threads are OS threads under one baton with PCT scheduling, virtual time advancing when all block,
      a per-thread progress budget, and simulation on host targets only, R-314. Reverses nothing. Rejected: fibers
      (stack switching per target, none on wasm), unbounded runs (a spin hangs instead of failing).
  21. `std/math` stays nya on every target, R-042; `test` and `fuzz` builds assert the floating point control
      register is unchanged after each C call; digests hash by reflection; a simulation fixes `context.platform`;
      parallel reductions split by element count, R-259, R-264, R-139; P11's oracle compares digests on Linux and
      Windows hosts. Rejected: trusting C libraries to restore flush-to-zero.
  22. One table of run time capabilities per target, generated from `std/platform`, whose columns the dependent
      requirements name, R-308, R-188, R-208, R-297, R-314, R-316. Rejected: stating every mechanism as universal (a
      gate "on every target" would fail at P8 with no design answer).
  - Adopted with them from the note's niche cases: a trap while holding a mutex leaves it held and the capture takes
    no lock; a trap in a scope worker stops its siblings; a trap inside `#invariant` during `sim.run` is a failure
    with seed and step; a `#traps` test skips the leak check and deletes its report on pass; a test reaching an
    unsimulated `c/<library>` runs in its own process; `Atomic(T)` only up to the widest lock-free compare and
    exchange, misaligned fields an error; an `Atomic` field C writes is outside the detector; `std/mmio` is never a
    crossing and has no effect table, and interrupt handlers get a context per level reaching only `std/mmio`, which
    settles that part of the open question on context tables; a shader trap goes through a GPU error buffer and a
    shader never sees `context`; `out_of_memory` only for arena budgets and refused reservations; the report
    directory per target; a pointer into another thread's `temporary` arena is the poisoning's, not the detector's;
    a recording ends at the first `nya watch` patch; `context.entropy` is recorded; the wall clock jumps back only as
    a fault; processor count 1 is a seeded option; relaxed atomics on `wasm64-web` are sequentially consistent,
    R-121, R-181, R-202, R-206, R-207, R-208, R-091, R-165, R-227, R-297, R-314. The compiler grows by about 3.5k
    lines, not yet in Line budgets: the LLVM backend 1.5k (alias scopes, the sanitizer and race passes, the context
    parameter and callback trampolines, the control register assert), IR and lowering 0.5k (folding default context
    fields), debug info 0.5k (tags, the wasm shadow record) and the debug adapter 1k (`nya crash`).

- 2026-12-20, compile time and incremental research: the agent proposed these in
  `notes/2026-12-20-comptime-incremental-risks/RESEARCH.md`, its "Decisions to take now" and "Niche cases to
  specify", and the designer adopted all of them, macOS dropped from decision 27 since it is out of scope.
  1. A constructed type's identity is its constructing expression's stable key plus the canonical encoding of its
     captures, a function literal's its location plus its captures; memoization is never observable, R-071.
     Reverses "equal arguments give the same type" as a consequence of the memo. Rejected: identity by memo hit
     (every cache becomes semantic; Zig dropped it in 0.12).
  2. One canonical encoding of compile time values, NaN canonical, pointers followed and renumbered depth first,
     padding left out, handles by stable key, hashed in a symbol above 64 bytes, for memo keys, type identity, the disk
     cache and instance symbols, R-289, R-017, R-025. Reverses the raw argument hash. Rejected: hashing raw bytes
     (allocation ids and padding split equal arguments).
  3. Interning a constant forbids a reachable `*mut`, a run time reachable compile time handle and a dangling
     pointer, and zeroes padding, R-290, R-070. Reverses nothing. Rejected: copying mutable memory into read-only data
     as it stands (a write traps in release only).
  4. Pointers into different compile time allocations are unordered and never become integers; equal constant data
     may share storage at run time, R-290. Reverses nothing. Rejected: comparing by arena address (results follow
     allocation order, which follows memo hits).
  5. A function value in a constant is stored by stable symbol, lowered to a slot index under ORC and an address
     elsewhere; a `c_fn` under ORC is a fixed per-slot trampoline, R-290, R-019, R-201. Reverses nothing. Rejected: one
     layout for both modes (a callback table would change shape between `nya watch` and `nya build`).
  6. A memo, cache or journal hit charges the steps and bytes its first evaluation recorded, R-080, R-260. Reverses
     hits being free. Rejected: free hits (a constant passes its budget warm and fails it cold).
  7. NaN bits are unspecified and canonicalized wherever bits are observed; the interpreter produces the canonical
     NaN, R-042. Reverses nothing. Rejected: bitwise NaN payload replay (impossible across `x86_64`, `aarch64` and
     `riscv64` without work at every observation).
  8. LLVM library function recognition is off in every module and no transcendental intrinsic is emitted, R-294,
     R-042. Reverses nothing. Rejected: trusting LLVM's folder (it calls the build host's `libm`).
  9. The P10 shader gate is bitwise for `+ - * /`, `sqrt` and `std/math` on denormal-preserving devices and within
     stated ULP bounds elsewhere, reported per device; shaders request `DenormPreserve`, R-090. Reverses "its CPU run
     equals its GPU run". Rejected: a bitwise gate everywhere (Vulkan lets devices flush denormals).
  10. P3 measures the interpreter on a nyangine compile time corpus with per-item budgets, and the native path of
      R-274 may run any hot compile time function, the interpreter staying the reference, R-080, R-274. Reverses "a
      bytecode tier is a later dated decision". Rejected: a bytecode tier at P11 (it rewrites the component every
      differential is anchored to; Clang's took years).
  11. On the false side of a compile time condition only names, types and signatures are checked; nothing is
      evaluated, instantiated or expanded, R-197. Reverses checking both sides with compile time evaluation. Rejected:
      full checking (a Windows-only `requires` fails on Linux), lazy checking as Zig's (dead code rots).
  12. The language server checks one active target, and `nya check +all_targets` checks every pair, R-081, R-197.
      Reverses nothing. Rejected: the server checking all 14 pairs (every evaluation runs 14 times).
  13. `meta.tagged` collects only tags written in source, `.ni` files and loop-added scopes; constructed scopes are
      read with `meta.tagged_in`, R-175. Reverses `meta.tagged` seeing constructed declarations. Rejected: tags on
      constructed declarations in the global set (the set would depend on all compile time code, and cycle).
  14. No type, layout or signature depends on a `meta.tagged` value, and the set is a slice, R-175, R-244. Reverses
      nothing. Rejected: an array of the set's count (adding a tagged function anywhere would recheck every user).
  15. `frame_size` is the frontend's nya IR estimate, the same in the build and the server, R-160. Reverses the
      backend frame size. Rejected: the backend's (the server never generates code, so R-081 would fail).
  16. A file importing a generated scope is pending and joins the round after the one that added the scope, R-260.
      Reverses "a file importing a generated scope is checked after the message that adds it". Rejected: waiting for
      the message (a handler answering a later file's message deadlocks the reorder buffer).
  17. A round may not add declarations tagged with a type whose tagged set an earlier round read, R-260, R-175.
      Reverses nothing. Rejected: recomputing the set (a value handlers already read would change).
  18. `build.messages` takes a subscription, the loop depends only on what it subscribed to, defaulting to `.file`,
      `.checked`, `.linked` and `.complete`, and the language server runs the loop on save, R-260, R-081. Reverses
      every loop consuming every `.declaration` and the server running it per edit. Rejected: the full stream (a
      signature edit reruns the handler for every later declaration, hundreds of milliseconds per keystroke).
  19. A native macro's key is the IR hash of everything it reaches plus host, target and compiler version, R-274.
      Reverses keying on the definition's hash. Rejected: the definition's hash (an edited helper leaves stale code).
  20. Native compile time code counts steps as the interpreter does and runs on a guarded thread that turns traps and
      overruns into compile errors, falling back to the interpreter on an unclassified fault, R-274, R-080; under
      `nya lsp` it runs inside the macro host process the project research added, R-081. Reverses nothing. Rejected:
      unguarded native code (a trap or a loop takes the compiler down and counts no steps).
  21. The language server completes inside macro operands by one speculative expansion per request, R-255.
      Reverses nothing. Rejected: no completion there, expansion on every keystroke.
  22. Interned kinds compile time memory can hold are immortal per session; LRU only for handle-free derived data,
      R-003. Reverses nothing. Rejected: salsa's LRU over interned values (a stored handle reads a recycled type).
  23. Cycle diagnostics start at the smallest stable key and print once; compile time code polls cancellation every
      4096 steps and never memoizes a cancelled result, R-198, R-081. Reverses nothing. Rejected: salsa's detection
      point (golden diagnostics fail one run in a hundred).
  24. R-016's 8 ms runs to the rebuilt function and its 10 ms from save to the patch pending in the agent; the swap
      waits for the next safe point, reported beside it, R-016, R-019. Reverses "under 10 ms from save" to running
      code. Rejected: save to running code (a 60 Hz loop makes it impossible by up to a frame).
  25. Under `nya watch`, `dev` inlines only `std` and functions marked `@inline`, a new mark, and a constant edit has
      its own per-function budget, R-016, R-073. Reverses regenerating every inliner under `nya watch`. Rejected:
      inlining as `-O1` does there (one helper edit becomes thousands of compiles).
  26. ORC uses one `TargetMachine` per thread, the small PIC code model and a reserved code range; JIT objects
      register with GDB and LLDB in one batch per revision, `perf` through jitdump, R-069, R-163, R-259. Reverses the
      perf map. Rejected: per-object registration (GDB rewalks its list, minutes at tens of thousands).
  27. Hot reload per target, matching R-287: ORC patching on every os but `none` and `web`; there `nya watch`
      rebuilds and restarts carrying the context, and on web the restart may reinstantiate the module, R-018,
      R-287. Reverses nothing. Rejected: patching wasm in place (no browser allows it).
  28. The LLVM lowering emits only FastISel-friendly IR, counts fallbacks as bugs, and turns GlobalISel off in
      `debug` on every architecture, SelectionDAG on `riscv64`, which has no FastISel, R-294. Reverses GlobalISel on
      `aarch64` and `riscv64`. Rejected: GlobalISel (2.7 times slower than FastISel in cheap mode).
  29. If the P4 cold gate fails, TPDE's LLVM-IR backend replaces LLVM `-O0` for `debug` on `x86_64` and `aarch64`
      behind `function_code`, decided now, R-294, R-014, R-069. Reverses "a dated decision raises the gate" as the
      only answer. Rejected: Cranelift or a hand-written backend (a second lowering), deciding at P4.
  30. A P1a spike measures per-function ORC latency and FastISel fallbacks on 10 000 generated functions, and
      `benches/compile_cold` runs from the first executable, Phases. Reverses measuring first at P4. Rejected:
      waiting for P4 (the IR shape is fixed by then).
  31. The note's niche cases are specified where they belong: `-0.0` and NaN as `$` arguments and closure literals
      as arguments, R-289; a `type` in a constant, R-290; `?*T` self-reference, cycle text, R-198; `build.target` in
      `build.nl` keyed twice, R-197; `file.embed` hashed once per build, R-017; macro depth 64 and a double splice on
      hover, R-274, R-255; a second `add_scope` of one path and transitive pending imports, R-260; a thread holding a
      patch pending named after a second, R-019; a shader pipeline failing validation keeping the old, R-097; a native
      and interpreted disagreement evicting the entry, R-274. The compiler grows by about 6k lines, not yet in Line
      budgets: the interpreter and memory 1.5k (canonical encoding, interning walk, budget charging, cancellation),
      checker 0.6k (dead-branch rule, tagged-set rules, frame estimate), message loop 0.8k (pending rule,
      subscriptions, stale-set check), native compile time execution 0.9k (step counter, guarded thread, keys),
      language server 0.5k (speculative completion, active target, `+all_targets`), LLVM backend and ORC 1.2k
      (FastISel-shaped lowering, fallback counter, trampolines, batch registration, jitdump) and hot reload 0.4k;
      TPDE, if the gate forces it, adds its shim on top.
- 2026-12-20, line budgets after the research: the compiler's total rises from 110.5k to 130k, Line budgets, for the
  five research entries above. Their agents estimated about 19.5k extra lines. Per component: compile time interpreter,
  memory, message loop and native compile time execution +3.5k; LLVM backend +3.5k (ORC, alias scopes, sanitizer and
  race detector passes, the context parameter, trap side tables); linking and targets +3.5k (Android packaging and
  signing, glibc stubs, web glue, compiler-rt, the Windows manifest, file names, `SOURCE`); scopes, modules and packages
  +1.5k (the checkout writer, repository keys, `nya update`); type checker +1k; SPIR-V backend +1k; `nya_native` +1k
  (the clang ABI shim); debug adapter +1k (`nya crash`); overload resolution, expansion, IR and lowering, `nya bind`,
  debug info, hot reload and the language server +0.5k each. Test code is not counted. The designer accepted 130k.
  Rejected: cutting adopted decisions to stay near 110k (each one fixes a risk found by the research).
- 2026-12-20: the design splits into three files under `docs/`, one requirement id space across them: `LANGUAGE_SPEC.md`
  for how the language and its `nya` command work (Purpose and principles, The language, Toolchain and build, Programs
  and their quality, File kinds), `COMPILER_SPEC.md` for how the compiler is built (Compiler architecture), and
  `PROJECT_SPEC.md` for how the project is worked on (How to use these documents, File system structure, Plan with
  Development, and this log of every decision). Open questions sit in the file of the requirement they would change.
  First one document, `LANGUAGE_SPEC.md`, held the whole design, decided 2026-12-19; since 2026-12-20 three, decided by
  the designer. Text moved unchanged. Rejected: a decision log per file (most entries change more than one file).
- 2026-12-22, the review's decisions: six reviews, `notes/2026-12-22-rattle-comparison/`, `review-semantics`,
  `review-language-design`, `review-toolchain-dx`, `review-feasibility` and `review-consistency`, gave one sheet,
  `notes/2026-12-22-review-decisions/DECISIONS.md`. The agent proposed each item there; the designer adopted every
  recommendation in the review of 2026-12-22, choosing A1, B4, C1, C9 and F1 when asked one by one, except E6, rejected,
  and D9, decided against the agent's recommendation. Each item names where its rule now lives:
  - A1. A `requires` entry may name the return value, first as `result`, then by a named return since the
    named-returns entry below: a result entry, checked at every `return`, its failure blamed on the
    callee, with no `old` and no `ensures` keyword; result entries drive property tests and fuzzing, R-319, R-240,
    Non-goals. Reverses the 2026-12-18 rule that `requires` speaks only of inputs. Rejected: a separate `ensures`
    keyword (a second form for one idea), `old` (a hidden copy).
  - A2. `test.contract(function)` in `std/test` makes a function's own clauses its whole property test, R-320. No
    compiler change.
  - A3. What a passing run guarantees, a section of Programs and their quality, states what a green run shows, what it
    does not and which trusted parts each oracle watches, R-321.
  - A4. One conformance suite per effect table, run against the real and the simulated table, a divergence fixed or
    listed as a model limit, R-322; `linux` at P7, `windows` and `android` at P8.
  - A5. The checker gets oracles that never read `CheckedBody`: the generator's own typed model,
    `crates/fuzz/src/model.rs`, and from P1a a C twin built by nya's pinned clang; the brute-force overload resolver
    stays a permanent fuzz target; the interpreter and the lowering are briefed as separate agent tasks, R-346. The
    generator's Line budgets row rises from 4k to 5.5k and the total from 130k to 131.5k. Rejected: a second independent
    checker (a second front end for one oracle).
  - A6. nya IR gets one opcode table, meaning, operands and traps per opcode, and an IR verifier after every lowering in
    debug and fuzz builds, R-347; an IR interpreter only if P3's failures cannot be placed, so the 2026-12-18 tree
    walking interpreter stands. Rejected: translation validation as Alive2 does it (LLVM's business, and an SMT tool).
  - A7. Mutation testing, `nya test +mutants`, a `std/test` library over `meta.body`, R-323, gated at P9 on
    `std/slice`'s sort and `std/hash`.
  - A8. A shipped agent skill, `skills/nya/SKILL.md`, its command table generated, printed by `nya version +skill`, with
    the honesty rule: never pass by weakening a clause, deleting a seed or turning checks off, R-324, R-001, P5.
  - A9. Proofs, SMT, ghost code, loop invariant syntax and effect attributes such as `#total` and `#unconfined` stay
    refused, Non-goals, Proofs, dropped. Rejected: adopting Rattle's proofs, recorded below as prior art.
  - B1. A closed list of illegal behaviour, each entry with the mode that detects it, R-325; the backend adds none of
    its own, R-348.
  - B2. Evaluation strictly left to right: places before values, defaults after arguments, clauses after defaults,
    `defer` in reverse, R-326, section Evaluation order.
  - B3. Pointer provenance: one push, a local, a constant, a slot or foreign memory; one past the end allowed; ordering
    across provenances unspecified at run time, R-327.
  - B4. Every arena push is default-filled; `push_uninitialized` follows `meta.storage`, R-277, and reads `0xaa` in test
    modes, R-328. Reverses uninitialized pushes as the default.
  - B5. A `b8`, closed enum or tag from C, `meta.cast` or disk is validated on first read, trap kind `tag`, R-329,
    R-121.
  - B6. Plain struct layout fixed: declaration order, C padding, `b1` from bit 0, tag before payload; `@layout(.packed)`
    the one reordering, R-330, R-073.
  - B7. `meta.bytes` only over the induced shape `Plain`, R-331, R-237, R-258.
  - B8. A table of the trap kinds `checks = .off` removes, ignored in `debug`, `test` and `fuzz`; a removed check never
    becomes `llvm.assume` or `unreachable`, R-121, R-240, R-348.
  - B9. A struct clause is also checked when a `*mut` to it is stored; `sim.run` walks every value reachable from the
    model state and `context.state`, R-240.
  - B10. Property tests and fuzzing reject only on clauses the drawn values meet directly; deeper failures are findings,
    R-166, R-240.
  - B11. `test.boundary` abandons a sound trap to the runner in `test` and `fuzz`; a parent process restarts after
    unsound ones, R-334, R-259.
  - B12. `limit calls` counters per process, `context.random` split per thread from the parent, `state` `Sendable` at
    `for_thread`, a simulated thread's environment from the simulation, R-067, R-200.
  - B13. A run's inputs listed; yield points counted at source sites, emitted as an opaque `yield` opcode before
    optimization; pointers digested by depth-first index; a test seeded by its symbol hash, R-332, R-350. Rejected:
    yielding at emitted loads (ties a seed to optimization).
  - B14. C++20's memory model without `consume`, races illegal; `atomic.fence`, CAS failure orderings,
    `compare_exchange_weak` and a deadlock finding, R-333, R-202, R-235.
  - B15. Vector integer arithmetic checked per lane; `<<` discards bits and `math.shl_exact` traps; subnormals and round
    to nearest even fixed, R-032, R-116, R-042.
  - B16. `math.fma`, always fused, and `math.mul_add_fast`, outside the seed guarantee, R-042, R-073. Reverses
    `@float(.contract)`.
  - B17. A sound trap kind `memory` for sanitizer findings, in place of `fault`; the leak check also runs after a
    trapped test, R-121, R-188, R-318, R-334.
  - B18. The core's semantics as prose requirements, R-335, judged by the interpreter's Miri-like reference mode, R-349:
    its fixtures at P3, the judge of P10's differential and `nya test +reference` in CI within 100x of `test`. Rejected:
    a formal semantics in a DSL, and any proof.
  - C1. An index is a place like a field: `let x := xs[i]` copies, `&mut xs[i]` is a pointer into the buffer, R-113,
    R-278. Reverses `let x := xs[i]` binding a pointer and `&mut xs[i]` being an error.
  - C2. Operator operands take `&` as receivers do; call arguments never do, R-192.
  - C3. `defer` runs last in, first out, after the return value is built, with no `!`, `?`, `return` or `break` inside;
    a trap runs none, R-056.
  - C4. Error types form a lattice topped by `error.Error`, `_` infers the join, and `meta.widen` leaves
    `from_residual`, R-253.
  - C5. A bodiless attachment is a requirement exactly when it mentions `Self`; no hand-written `.ni` beside its `.nl`;
    no header blocks in bodies, R-223, R-086, R-256, R-238.
  - C6. A bare name in `.{ }` is field shorthand, the one form `nya format` writes, R-102.
  - C7. `.{}` on an array means element defaults, R-280, R-117; it replaces `meta.default(T)` in the examples.
  - C8. Index operators take any integer type; a negative index traps as out of bounds, R-278.
  - C9. A resource's release function is tagged `#resource.Release` and its constructors are associated functions,
    `Type.create`; the leak checker keys on the tag, R-318, Principles. Rejected: keying on the names `create` and
    `destroy` (`File`'s `open` and `close` escaped it).
  - C10. A braceless `fn(x) expr` stands only as an argument, after `=` or `:=`, or after `return`, R-219.
  - C11. `meta.Code` carries a kind, checked at each splice, R-255.
  - C12. A `noreturn` argument to `.or` is an error, R-034.
  - C13. One canonical form for each of the showcase's duplicate spellings, written by `nya format` or a `std/check`
    fix, R-138, `examples/overview.nl`.
  - C14. The showcase's drift fixed: `crash.can_draw`, `(_!)` with its `site`, `with context.clock = &mut simulated`,
    `effect.function`, the Cranelift sentence gone, `nya lsp` never fetching, the seven `@gpu` marks;
    `examples/overview.nl`.
  - D1. One global `-format human|short|json`, versioned JSON lines ending in one `summary` event, R-336.
  - D2. Exit codes 0 success, 1 program wrong, 2 usage, 3 environment, 4 internal, R-337.
  - D3. Diagnostics JSON with byte spans and their text, `certain` and `suggested` edits, `candidates` and `source`; a
    vendored package's messages labelled and capped at 1 KiB, R-140, R-141, R-309, COMPILER_SPEC.md's Observability and
    accessibility and Security.
  - D4. `repro` and `artifact` on every failure event, R-338.
  - D5. `sim.run` draws every choice from `test.Source` and shrinks a failing run to named steps written as a
    `sim.replay` test, R-339, R-264, R-166.
  - D6. `nya query`, `nya eval`, text `nya doc` and `nya mcp`, generated from one query table on a warm database, R-340,
    R-351. Replaces `nya holes` and `nya expand`, now `nya query holes` and `nya query expand`. Rejected: requiring
    agents to speak LSP.
  - D7. Selection by `-only <symbol>` and `-match <text>` everywhere; the positional test name and `fuzz -entry` go,
    R-001, R-009, R-166.
  - D8. `nya update <package>`; `nya run -mode profile` for `run --profile`; `-compiler_trace` for `--trace`, R-001,
    R-286, R-259.
  - D9. One flag convention for the `nya` command and `std/cli`, Jai's: `-name value`, `+name` sets a boolean, `-/name
    value` comments one out, `-- args` passes the rest to the program, R-001, R-178, the command table; every command
    line in the three files and the showcase is rewritten so. The designer decided, rejecting the agent's recommendation
    of GNU flags (`--name`, `--/name`) for both. Its consequence for `clap` is an agent choice, below.
  - D10. `nya test +affected` by R-017's hashes, `nya watch +test`, a warm `nya check` under 200 ms, R-009, R-312,
    R-351.
  - D11. A trust section in every summary: holes, `limit none`, clauses off, allowlists, grants, C imports, flagged when
    a count rises, R-341.
  - D12. Hot reload revisions numbered, with JSON events, `running N, source M` while one is rejected, `hole` stubs for
    deleted functions, old constants mapped, coalesced patches and the revision in crash reports: the user side in
    R-018, the compiler side in R-352.
  - D13. The hot reload agent's socket owner-only with a token and also the program's control socket, which closes that
    open question; the warm database socket the same; `nya mcp` stdio only, R-353, R-287, R-265. Rejected: a separate
    control socket (a second channel to secure).
  - D14. Diagnostic codes start with `N`, from P0's golden suite, R-140. Reverses the `G` prefix.
  - E1. The seeded executor, `crates/harness/src/jobs.rs` with `ThreadExecutor` and `SimulatedExecutor`, moves from P4
    to P0, week 3, so every gate from P1a may run under schedule seeds; P4 keeps the parallel scheduler over it. Phases,
    Dependencies between phases.
  - E2. `release` exists from P3 as `-O2` per file module, ThinLTO units joining at P10, R-069; P3's 1.5x checked-loop
    gate and P9's budgets measure `-O2`. Reverses "until P10 every mode takes the debug path".
  - E3. Static LLVM before P1a's gate, static clang before P3, lld by P8, until then a pinned LLVM in a project-local
    devenv; nyangine's `-ffp-contract=off` asked before P3's first float-bearing probe, the oracle built with nya's
    pinned clang. Reverses "before P8 at the latest" and "before P11 starts". Phases, First four weeks, Gaps.
  - E4. Until P8 the program's side of ORC is LLVM's `OrcTargetProcess`, a temporary shim through `crates/nya_native`;
    `std/hot` replaces it, gated by a protocol differential. Reverses `std/hot` as the executor from P4. Rejected:
    writing `std/hot` in a P3-level language. Phases, Hot reload (compiler side), the layout.
  - E5. The P8 to P10 and P4 to P5 dependencies dropped; P3's gate adds checkpoint and resume of an interpreter run at a
    seeded step on 10k seeds. Dependencies between phases.
  - E6. Rejected: cutting the v1 gate to the port on Linux and Windows and moving git packages, Android, `none`, web
    runs, shaders, the debugger, replay and native macros to a P12 track. The designer decided v1 keeps its full scope,
    What v1 holds; E5's dependency changes stand without it.
  - E7. Wall-time gates on one reference machine named in `benches/budgets.toml`, instruction counts per change,
    per-change CI under 15 minutes, each gate's CPU hours listed; fuzz gates in executions, P7's 10⁷ on one core;
    generator coverage of 100 hits per node kind, IR opcode and diagnostic code a phase adds; speed also per IR
    instruction; lld's DWARF link of the 1M corpus measured at P1a; P12's "plays" a scripted 10-minute recording.
    Phases.
  - E8. Gate tests frozen before a phase starts, their hashes in `budgets.toml`; a new test must fail on the parent
    commit; the mutation survivor share a budget; `tests/requirements.toml` maps every tick; poison flags banned without
    a preceding nya check, R-348. Development, Phases.
  - E9. A timebox per phase in `TODO.md`, the designer's time beside it, a forced decision at twice it; each of weeks 1
    to 4 ends with one passing command, week 4 off the system LLVM; P0's risk is the dotfiles dependencies arriving
    late, the devenv's cold LLVM build since the devenv entry of 2026-12-22. Development, First four weeks.
  - F1. The requirements of compiler construction, R-003, R-015, R-017, R-069, R-294 and R-274's construction half, now
    R-345, move into COMPILER_SPEC.md, each in the section it governs, LANGUAGE_SPEC.md keeping a pointer; text
    unchanged but R-069's untestable "expects parity", now "reports the ratio". Reverses keeping every requirement in
    LANGUAGE_SPEC.md. Rejected: a COMPILER_SPEC.md without requirements (its reader finds no rule it is held to).
  - F2. `specs/spec-001-language/SPEC.md`, `specs/INDEX.md` and the root `example.nl` deleted; `overview.nl` moves to
    `examples/overview.nl` and its page generator, `overview_page.py` with its template, to `docs/`; the research notes
    to `notes/`; README points at `docs/`. The layout, What exists, Rollout's freeze check.
  - F3. `gpu.msl` and every Metal mention dropped, no v1 os runs Metal; SDL_shadercross makes HLSL and DXIL for windows,
    SPIRV-Cross only a validator, R-094, The SPIR-V backend. Rejected: keeping `gpu.msl` as a tool output with no
    target.
  - F4. `std/gpu` is the one library whose marks the compiler owns, its seven marks listed in R-092 and R-073; the open
    question on `@gpu` marks narrows to shader builtins.
  - F5. The agent-chosen names confirmed: trap kind `uninitialized`, shape `Unsigned`, `crash.can_draw`, `nya crash`,
    `@inline`, `c.callback`, `test.Source`.
  - F6. A macro expansion is keyed by the macro's code key plus the input's hash, a template's by its definition hash,
    R-274, R-345. Rejected: the definition hash with a clean cache after a helper edit (breaks R-081's "editor equals
    build").
  - F7. The mechanical fixes: wrong R-ids, the section `The requires clause`, budget rows split and summed, R-020's
    strike dated, R-054 made testable, `sim.platform` defined in R-264, the duplicate build loop example in
    COMPILER_SPEC.md replaced by a pointer to LANGUAGE_SPEC.md's; COMPILER_SPEC.md's sections renamed `Compile time
    memory`, `Hot reload (compiler side)`, `The SPIR-V backend` and `Open questions of the compiler`; the `std` tree
    completed, durable workflows in `std/workflow` (an agent choice, below); the unused ids R-342 to R-344 and R-354 to
    R-369 skipped.
- 2026-12-22, prior art: Rattle, github.com/anthropics/rattle, released 2026-12-17, makes nya's bet that code written by
  agents needs evidence a machine checks, and answers it with proofs: Rust's surface, `requires` and `ensures` clauses
  as propositions of its own type theory that never run, every operator a proof obligation, effect attributes `#[total]`
  and `#[unconfined]`. Compared in `notes/2026-12-22-rattle-comparison/RESEARCH.md`. Proofs stay dropped, as decided
  2026-12-18. nya took from it what runs: postconditions as result entries of `requires`, R-319, a function's clauses as
  its property test, R-320, a stated account of what a green run guarantees and trusts, R-321, conformance of real and
  simulated effect tables, R-322, mutation testing in place of proof review, R-323, a shipped agent skill with an
  honesty rule, R-324, and a closed list of illegal behaviour, R-325. Rejected: its proofs, ghost code and effect
  attributes (A9), and a separate `ensures` keyword (A1).
- 2026-12-22, agent choices of the review: made by the agents applying it, first marked `Proposed:` under the text they
  changed, accepted by the designer in the coherence round below (K20), the markers removed: durable workflows named
  `std/workflow`, `workflow.Queue`, `#workflow.Workflow`, `workflow.Run`, so `std/job` and the old `jobs` no longer
  differ by one letter, under R-224; `clap` dropped for a generated `crates/cli/src/commands.rs`, since `clap` cannot
  read Jai-style flags, under COMPILER_SPEC.md's Dependencies; `testing` as the name `examples/overview.nl` binds
  `std/test` to, as `benchmark` for `std/bench`, under R-320.
- 2026-12-22, named returns: the designer decided that a function names its return for its clause, `-> root: u64`, or
  the fields of a returned tuple, `-> (quotient: u64, remainder: u64)`, R-319, R-050. The name is a label the clause
  reads and never a variable: no assignment, no bare `return`, and `return expression;` stays the one exit. An entry
  naming it is checked at every `return` and blames the function; on a `Result(T, E)` or `?T` it binds the success
  payload, and an error or `.none` return checks no entry naming it. A name that is also a parameter's is a compile
  error. Reverses the `result` word of R-319 decided earlier the same day (A1): `result` is no longer special, and a
  clause on the return value needs a named return. R-240, R-320 and Run time predicates in place of proofs follow;
  `examples/overview.nl` shows `square_root`, `divide` and `port_parse`. Rejected: Go's named results, assignable in
  the body with a bare `return` (a second way to exit, and a value hiding in a body, against R-050); the name binding
  the whole `Result` (every entry would unwrap it first).
- 2026-12-22, macros known by their type: the designer decided that a function returning `meta.Code` is a macro, its
  type the only mark, R-255. A call to one expands where it stands, except inside the body of another function
  returning `meta.Code`, where it returns the tree as a value, so a macro splits into helpers; a template is a macro
  whose body is one `quote`; no function returning `meta.Code` is overloaded, since its result type is known only
  after expansion; `meta.Code` exists only at compile time. Reverses the `@macro` mark of R-255, which leaves the `@`
  list of R-073 and every example; R-218, R-268, R-270, R-274, R-275, R-280, R-281 and R-345 follow. Rejected: marking
  macros at the call site, as Jai's `#insert` or Rust's `!` (noise at every use of `if`, `for` and `|>`, which are
  macros); a type-directed rule without the helper exception (a helper's tree would expand inside the macro instead of
  coming back as a value, so no macro could be split).
- 2026-12-22, typed literals: the designer decided that `T.{ ... }` is `.{ ... }` with `T` as its expected type, as C's
  `(T){ ... }`, built by the same hook under the same clause checks, R-102, R-280. `.{ ... }` stays canonical where a
  type is expected and `T.{ ... }` is written only where none is, a receiver, an operand or a generic argument; a `let`
  states its type, `let v: Velocity = .{ 3, 4, 0 };`, and `nya format` rewrites `let v := T.{ ... };` and a redundant
  `T.{ ... }`. `T.(x)` stayed conversion only, R-044, until the coherence round below made it the operator `T.(_)`. It
  settles the review's open item on distinct types: a `.{ ... }` where a distinct type is expected builds through its
  base's hook and converts as an untyped literal does, R-033. Reverses `T.(.{ ... })` for a struct literal where no type
  is expected, and narrows the 2026-12-18 rejection of `Type.{ }` to "everywhere", which the formatter's rewrite keeps
  out. Rejected: `T.(.{ ... })` (a conversion spelling for a construction); a typed `let` as the only way (a receiver or
  operand would need a local).
- 2026-12-22, the coherence round: three batches of the day, the type decisions
  (`notes/2026-12-22-type-decisions/DECISIONS.md`, from the type-theory, type-systems-survey and logic-programming
  research), the std decisions of the first `std` milestone (`notes/2026-12-22-std-decisions/DECISIONS.md`, from the
  std-cli-errors-io, std-text-containers and std-math-random-time research) and the prototypes in
  `examples/overview.nl`, then a coherence review of all three spec files against them
  (`notes/2026-12-22-coherence-review/`), its questions K1 to K22. The agent proposed every item; the designer chose
  T2, T5, T10, S1, S2, E1 with I3, M3, M6 and the starred K items one by one, each as recommended, and adopted the
  rest as recommended. Each item names where its rule now lives:
  - T1. Every type mismatch of conversions offers its fix as code: the missing attachment's signature, the unimported
    `@implicit` with its import, the copying call for a container, `T.{ ... }` for an untyped literal, R-141, R-279.
  - T2. Two relations in `std/types`, computed from `meta.fields`, never annotated: `types.subtype`, the same bits
    (`*mut T` to `*T`, `noreturn`, lifted through pointers and slices), and `types.converts`, a copy (widening, the
    wrap, by-value arrays, tuples, `?T`, fields part by part); `widen` applies `converts`, R-279, R-283, R-031. In
    `std/types`, not `std/core` as the type-theory note had it. Rejected: one relation (a pointer could not tell a
    free reinterpretation from a copy).
  - T3. Values convert covariantly by copy at R-120's sites, `String[2]` to `Cell[2]`; pointers and slices to another
    layout never do, the error offering `slice.map` or `iter.map`, R-120, R-277.
  - T4. Any number of `@implicit` variants per union; a use reaching two payloads is an error naming both, R-120.
    Reverses "at most one per union".
  - T5. `std/types`' `OneOf(A, B, ...)`: an anonymous union, flattened, deduplicated, order independent, every variant
    implicit, structural under R-253; a payload without a plain name needs `OneOf(.{ name = T, ... })`, K5, R-120,
    R-258.
  - T6. One `@implicit` application per site, never a chain; R-120's wrap chain stays the one chain, R-279.
  - T7, K8. `$T` binds by equality, then through `types.subtype` and a union's implicit payload, outer first, never
    through `converts`, checked after binding (K2); conversion never ranks overloads; "no joins" holds for `$T`
    binding only, so `Result(T, _)` still infers its error union, R-120, R-282, R-253.
  - T8. No width subtyping, shape-typed values, variance annotations or solver; distinct and predicated types stay out
    of both relations, `T.(_)` their conversion, R-044, R-154. Rejected: variance annotations (derived, not declared).
  - T9. A `std/check` lint flags an `@implicit` whose body allocates or loops, `widen` exempt, and a fuzzed law checks
    `widen(widen(x)) == widen(x)` and that `subtype` agrees with `converts`, R-279, R-246.
  - T10, K1. A `.{ }` with no expected type is an error offering `T.{ ... }`, except as the argument of a `$T`
    parameter, where it stays R-102's structural struct, so `io.print_fields(label, .{ a = 1 })` and `log.info(.{ })`
    work, R-102, R-213, R-280. Reverses the anonymous struct everywhere (2026-12-20, item 27). Rejected: an anonymous
    struct for every bare `.{ }` (Zig's surprise of a structural value meeting a nominal type later); making
    `print_fields` and `log` macros over `meta.Literal` (a second mechanism for 30 call sites).
  - T11. A function pointer type and a function on a call cycle write their error union; the error offers the
    inferred one, R-253, R-054. Settles P6's risk of fixed points over recursion.
  - T12. `types.subtype` and `types.converts` are memoized compile time queries per type pair, coinductive on recursive
    named types, under the step budget, R-279, Overload and return-type resolution.
  - L1, L2. `meta.clause(declaration)` gives a clause's entries as typed trees, and `std/test` narrows each draw by
    comparison entries, routing them through the comparison hooks under `nya fuzz`, R-370, R-371.
  - L3. No Datalog resolver, SMT, concolic generation, logic variables or modes; `std/graph` only when a second `@check`
    needs a closure, R-371, Non-goals. Rejected: each (a solver in the checker for what clauses and fuzzing find).
  - C1 to C5. `std/cli`: `cli.parse(T)` returns `T`, printing `-help` and `-completions` and exiting 0, or exiting 64
    with the closest flag on a usage error; `cli.parse_from` returns the error (K14); subcommands are a union of
    structs; `+name` and `-name false`; a repeated flag fills a `Slice`; precedence line, environment, default, with
    `cli.given`; `#cli.Positional` fields (K16); no abbreviations, R-178, R-337. Rejected: auto-correction (a typo runs
    another command), `cli.parse` returning a `Result` (every `main` would repeat the usage printer).
  - E1, I3. `main` returning an error prints its chain with notes and exits by the error's `exit_code`: 64 usage, 65
    data, 66 no input, 70 internal, 74 I/O, 78 config, else 1; release prints a hint line naming the innermost site, the
    trace with `NYA_TRACE=1`; `io.print_line` returns nothing, a broken pipe exits 141 quietly, other write failures 74
    at exit, R-242, R-317. Rejected: a plain exit 1 (scripts cannot tell bad input from a missing file), a full trace in
    release (noise for a user), checked prints everywhere (`!` on every line).
  - E2 to E5, K14. `result.context(f"...")` writes a note and keeps the type; `error.Error` holds a static `name`, a
    `message`, the trace handle and the `exit_code`; `error.Located` renders spans as diagnostics do; one
    `convert.ParseError`, `parse_with` and `parse_prefix`; `io.error_line` prints to stderr, R-242, R-253, R-234.
    Rejected: wrapper enums per layer (Rust's boilerplate).
  - I1 to I7. Every `std/file` call goes through `context.files`, `sim.platform(.{ files })` seeds a disk, a file error
    carries `file.Failure`; `file.write` atomic; `io.Reader` and `io.Writer` hold their buffers; `testing.main(main, .{
    arguments, files, input })`; `io.print_fields` prints logfmt; `terminal.color`; `process.run` takes an argument
    vector, R-317, R-264, R-009. Rejected: a shell string (injection).
  - S1, K9. A container holds the allocator it was made with, `.{}` capturing `context.allocator`, never `temporary`,
    at its first growth, and `context.for_thread` gives workers the parent's allocator, R-277, R-200. Rejected: Zig
    0.15's allocator on every growing call (noise on every push, and a mismatched free is a call away).
  - S2, K10. `Map` and `Set` keep insertion order with O(1) removal and seed wyhash from the creation site and
    `context.entropy`, never `context.random`; `hash.of` is unseeded and stable, R-226. Reverses the simulation
    shuffle. Rejected: an unseeded `Map` (hash flooding), a seed drawn from `context.random` (adding a map shifts every
    later draw, and compile time maps have none).
  - S3 to S8. Free `std/text` functions, `text.cut`, `text.from_utf8` replacing `text.parse`; `String` slices by byte
    range and traps off a boundary; `get_or_put`, `iter.counts`, `iter.group`; stable `slice.sort` and `sort_unstable`,
    `slice.search`; `or`, `or_error`, `map`, `map_error`, `value`, `Order.then`, `bits`; no small string, R-107, R-217,
    R-226, R-372. Rejected: an integer index into `String` (it hides a scan).
  - M1, K6. Every draw reads `context.random`, and bounds are ranges: `std/core` declares `(_ ..= _)` producing
    `RangeInclusive(T)` over `Numeric`, so `random.within(4..=12)`, `math.clamp(x, 0..=1)` and `0..=255` over `u8`
    work; `..=` stays a pattern form, R-236, R-212. Rejected: an inclusive flag on `Range` (`clamp` could not refuse
    an exclusive range).
  - M2. `~=` and `math.close` are relative plus absolute, as Python's `isclose`; the absolute `0.0001` goes, R-042.
  - M3, K18. ChaCha8Rand replaces nyangine's generator, every draw function has a golden stream, `random.draw(seed,
    index)` stays, `Generator.child(key)`; oracle runs draw from `random.Nyangine`, a port of nyangine's generator, and
    compare maps as entry sets, R-372, R-191, Porting the engine. Rejected: keeping nyangine's generator as the default
    (no stream guarantee), comparing the oracle in map order (insertion order differs from C's).
  - M4, M5. `std/time` holds values and `std/clock` the source, `context.clock.now()` and `elapsed()`, a signed
    nanosecond `Duration`; `normalize` traps on zero beside `normalize_or`; float `min` and `max` propagate NaN; one
    matrix convention, column-major, right-handed, depth 0 to 1, R-372, R-134.
  - M6, K12. `f32x3` has size and alignment 16 and `f32[3]` is the packed 12; the fourth lane is zero on store, so
    `f32x3` is `Plain`; GPU struct layout is `#gpu.Layout`, R-045, R-092, R-331. Rejected: a 12-byte `f32x3` (unaligned
    SIMD loads, and arrays of it would not match the GPU's).
  - M7. `html"..."` with holes only, escaping by a `Render` shape, the distinct `html.Safe`, R-172. Renames R-172's
    `html.Html`.
  - K4. Scoped `@implicit` and the operator `T.(_)` kept; `T.(_)` is declarable only in the scope declaring `T` or the
    source type, so no third party adds conversions to types it does not own, R-279, R-044. Reverses R-279's
    "`std/core` declares the only one" and R-044's "the only conversion written with a type". Rejected: reverting
    `T.(_)` to conversion only; `T.(_)` from any scope (a third form with lossy casts no owner wrote).
  - K7. An index operator returning a value is a value; it is a place only when it returns a pointer, R-278.
  - K11. Hot reload carries a `context.state` field only when the layout fingerprint of its type and of everything it
    reaches is equal, else its `migrate` hook rebuilds it or the reload fails, R-029, Hot reload (compiler side).
  - K13. An f-string passed straight to a printing call formats into the writer, never `context.temporary`, R-209.
    Rejected: resetting `temporary` per `main`-level loop iteration (a mark nobody writes).
  - K15. `nya` keeps its exit codes 0 to 4, a contract agents parse, and `nya run` and `nya watch` pass the
    program's own code through, R-337. Rejected: `nya` moving to sysexits (breaks D2's scheme).
  - K17. `const _`'s identity is the key fields its tag declares with `#tag.Key`, so editing help text renames nothing,
    R-064, R-175.
  - K19. The basic-CLI `std` milestone, `cli`, `error`, `io`, `file`, `process`, `text`, `list`, `map`, `slice`,
    `math`, `random` and `time`, is P7's deliverable, `std/file` and `std/process` move from P9 to P7, and P5's
    clauses needing `nya test` (`+affected`, `watch +test`, `repro`, `nya fuzz` over `std/config`) move to P7, Phases,
    The standard library. Rejected: pulling `#test` and the runner forward to P5 (`std/test` needs `Result`).
  - K20. The review's three agent choices accepted: `std/workflow`, `testing` and `benchmark` as binding names, and
    `crates/cli/src/commands.rs` in place of `clap`, R-224, R-320, Dependencies; `test.contract`, `test.Source` and
    `test.boundary` read `testing.` since. Rejected: `clap` with a custom value parser (as large as the table, and
    `+name` still unreadable).
  - K21. `std/hot`'s safe points, slot swap and token check are nya from P4; only ORC's memory mapping and relocation
    go through `OrcTargetProcess` until after P8, Phases, Hot reload (compiler side).
  - K22. `$` splices are allowed in f-string holes, and `run.below(n)` becomes `run.within(0..n)`, R-281, R-264.
  - The prototypes, each first written in `examples/overview.nl`: any module declares `@implicit` conversions, seen
    where its scope is imported, R-279; `widen` is the prelude's one implicit over `std/types`, phantom arguments
    invariant in `parts_agree`, R-031, R-283; `T.(x)` calls the operator `T.(_)`, R-044; `else _` takes a block or an
    `if`, by a `requires` clause over the `meta.Code` operand, so `else 2` fails the build, R-061, R-275; `const _`
    declares a tagged declaration with no name, R-064, R-175; `.{ }` over a scope binds a directory's modules or a
    file's symbols, names any subset and renames with `.{ a = b }`, R-021, R-212, R-238.
  - The review's findings, fixed in place: the phase plan no longer closes a requirement before a phase it needs (R-002,
    R-014, R-021, R-057, R-101, R-113, R-185, R-211, R-350 split; R-200, R-067 and R-316's per-thread parts and P8's
    thread clauses to P9; P3's books bench off `serde`; P3's shader spike without `?`); the `std` tree gains
    `std/types`, `std/map`, the overview's modules and P12's and P13's; `out/database/`; the C5 and C1 leftovers; README
    names Cranelift as the prototype's only; GNU flags left in this log rewritten; the entries above that a later
    decision reversed merged.
- 2026-12-22, git imports after the tooling spike: an `@` names a tag or a full 40 hex digit commit hash, since gix
  and the git protocol fetch nothing by a prefix, R-286; `gix` 0.91 over `rustls` with `aws-lc-rs`, chosen for speed
  and maintenance over `ring`, whose only gain is about 15 s of a cold build; the system's certificate store through
  `rustls-platform-verifier`. Rejected: 12 digit prefixes (no shallow fetch), shelling out to the system `git` (a
  machine dependency, its errors and credentials outside `nya`'s diagnostics).
- 2026-12-22, parallel from day one: every stage runs on the `Executor` from the phase it lands, parsing and code
  generation from P1a, body checks from P2, and every phase gate compares output at 1, 2 and the host's thread count;
  R-015 splits, its whole-program waits staying at P4. Reverses "P4, speed: parallel". Rejected: a serial compiler made
  parallel later (the data structures and job boundaries would be redone).
- 2026-12-22, hexadecimal floats: float literals also take C's hexadecimal form with a binary exponent, `0x1.8p3`, so
  ports keep exact constants; one its type cannot hold exactly is an error, R-262. Integer literals keep `0x`, `0o`,
  `0b` and `_`. Found by writing nyangine's `math_scalar` in nya (`experiments/programs/`).
- 2026-12-22, `unreachable` and `unimplemented`: beside `todo`, `std/core` macros returning `noreturn` with an optional
  f-string message, trap kinds of their own, kept in release and by `checks = .off`; `unimplemented` is a supported
  gap, so release accepts it and `nya query holes` skips it, R-216, R-121. Rejected: `unreachable` as an optimizer
  assumption (a wrong one is silent corruption; R-121 never assumes a check away).
- 2026-12-22, constructors and structures: a type constructor is a first-class compile time function from types to a
  type, `Lift(Option, u32)` is `?u32`; a parameter `$M($A)` binds a constructor off an instance by direct match,
  `Result(_, E)` with its trailing arguments fixed; `std/types` holds `Functor`, `Applicative`, `Monad`, `Foldable`
  and `Traversable` as tables attached to constructors, `types.pure`, `types.sequence`, `types.traverse`, R-083,
  R-282. Rejected: leaving monads out, a typeclass search (a solver). The full categorical design follows the
  research in `notes/2026-12-22-category-types/`.
- 2026-12-22, the categorical type system, after `notes/2026-12-22-category-types/`: shapes whose `Self` is a type
  constructor, met by plain attachments on it, `Option.map`, `Option.bind`, `Option.pure`, so `requires M: Monad`
  checks a generic body at its definition, membership memoized per constructor with its fixed arguments, a `$` member
  parameter meeting a shape in compile time code only, R-373; `_` sections, `Result(_, E)`, as constructor values, and
  `$A` binding the first parameter of kind `type`, R-374, R-120; compile time tables for OCaml-functor style
  construction only, R-083; `std/types` ships the full vocabulary, `Semigroup`, `Monoid`, `CommutativeMonoid`,
  `Functor`, `Contravariant`, `Bifunctor`, `Profunctor`, `Applicative` (`pure` and `zip`, `apply` derived),
  `Alternative`, `Monad`, `Comonad`, `Foldable` from `walk`, `Traversable` with an arena, `Category`, `Arrow` and
  natural transformations as generic functions, one default home per name, functions as `$` parameters, monads for
  data and never effects, second instances through `distinct` (`Sum` to `Any`), `Slice` no `Functor`, R-375; laws as
  generated `std/check` properties with drawn functions and an `observe` attachment, `check.natural`, R-376;
  `types.Either`, `Identity`, `Function`, `Kleisli`, `Store`, a transparent `compose`, `absurd`, `Iso` with four
  isos, `cardinality` with exhaustive enumeration up to 2^16 values, and opt-in `fold_derive`, `map_derive` and
  `traverse_derive`, R-377; `void` a zero-sized value in every position, R-115; `noreturn` emptying any type holding
  it by value, R-060; `$` allowed inside a symbol, R-192, R-269. Two overrides of the note: the full vocabulary,
  rejecting its recommendation to ship only the programming tower (Contravariant, Profunctor, Category, Arrow,
  Comonad and Alternative as named functions); and `std` operators in their own precedence groups, `<$>`, `<*>`,
  `>>=`, `>=>`, `<>`, `<|>`, `>>>`, `<<<`, rejecting its recommendation of methods and `|>` only. The `chain { }`
  do-block stays deferred, `!` and `?` covering the short-circuiting monads. Reverses "tables attached to
  constructors" of the entry above: `Option.monad`, `Slice.functor` and `types.pure` are gone. Rejected: a typeclass
  search, higher-order unification, monad transformers, an opaque `Compose` before a program needs one. Touched:
  R-060, R-083, R-115, R-120, R-185, R-192, R-269, R-373 to R-377.
- 2026-12-22, number literals, after `notes/2026-12-22-number-literals/`: the lexer reads one wide number token and
  fixed spellings give its meaning, decimal, `0x`, `0o`, `0b`, `_` between digits, hex floats with a required `p`;
  `0755`, `.5`, `5.` and suffixes are errors with a fix; every value is exact, integers capped at 65,536 bits and
  exponents at 100,000 in magnitude, R-262; a decimal float rounds into a binary float, while a hex float, an integer
  literal into a float type (`16777217` into `f32` fails) and a float literal into an integer type (`1e9` into `u64`)
  are exact or an error, settling the note's two readings of integral floats by its `16777217.0` fix, R-261, R-262;
  `IntegerLiteral` and `FloatLiteral` are ordinary shapes whose hooks take `meta.Integer` and `meta.Number` and
  return `Result(Self, literal.Error)`, run at compile time once per type and value, built-in scalars natively, so
  BigInt, Decimal and Q16 take literals, fixed point types being structs, never a distinct of their raw integer,
  R-310; other bases as prefixed literals, `base36"ZZ"`, R-195, and `math.i` for complex numbers; char literals take
  R-106's escapes and `\x00` to `\x7F`, `'ab'` an error, R-100. Rejected: a `std/core` spelling hook (constant
  folding, the formatter, tree-sitter and the language server need values without running `std`), C++ user-defined
  suffixes, type suffixes (`5u8`, `2.0f32`). Touched: R-100, R-261, R-262, R-310.
- 2026-12-22, typed indices, by the designer: `std/index` gives data-oriented references, `Index(T)` and
  `Index(T, W)` indexing only their own element's storage, `push` returning one, `?Index(T)` at no extra byte,
  `Range(Index(T))` runs, and `Relative(T, W)` self-relative pointers; R-330 gains one declared niche per type,
  `@niche(value)`; `Handle(T)` stays for freed slots, its niche generation zero. R-379, R-330, R-187. Rejected:
  reading `index.field` through a container named by the context or a scope (a hidden global), and typed indices or
  relative pointers as language pointer kinds.
- 2026-12-22, a generous `std`, by the designer: what nya can express without a compiler change goes into `std` from
  the start, the full categorical tower, typed indices, literal hooks and the monoids included; a part that proves a
  bad idea leaves `std` later, which changes no compiler. The acceptance test of a `std` addition is that it needs no
  new compiler mechanism, R-267; one that needs a mechanism is a language decision.
- 2026-12-22, implementation spikes and benchmarks. Four spikes and three benchmark sets measured the compiler's
  design before its first line (design repo: `notes/2026-12-22-spikes/`, `experiments/bench-{data,pipeline,io}/`);
  where two disagreed the later measurement won. Agent-proposed, each recommendation taken as the designer has taken
  every one so far:
  - The query grain is pair: `body_check` and `function_code(instance)`, which lowers and hashes inline; `function_ir`
    is no query, no hot-path result is LRU-bounded, and a `declaration_syntax` firewall keeps a body edit local,
    Pipeline and data structures, R-003. If bookkeeping misses 15% at P4, `body_check` fuses into `function_code`
    before the memo layer is replaced. Rejected: three queries with an LRU `function_ir` (re-ran the IR on every edit,
    twice the heap); one fused query (every LSP open lowers every body, +35%); the salsa spike's three-query fusion
    (superseded by the pipeline measurement).
  - The compile time interpreter runs a register bytecode compiled from `CheckedBody`, frames in the heap arena, and a
    function tiers up to ORC `-O0` after about 1 ms of interpreted work, R-345, R-349. Reverses the tree walk of
    2026-12-19. Rejected: the heap-frame tree walk (3 to 6 times slower); interpreting nya IR (slower, and shares the
    lowering it should check); `-O1` for compile time code (6 times the setup).
  - Our own interners: the sharded `NameId` interner with hashes beside names, a per-thread cache and lock-free reads,
    and a hash-consed `TypeId` pool on it; salsa interns only keys, immortal through `revisions = usize::MAX` over a
    u32 adapter. Rejected: `#[salsa::interned]` for names and types (2.7 times the interning work, 37% more in the
    relations); a deterministic merge of file-local ids (224 instructions per line, serial).
  - `types.subtype` and `types.converts` are plain functions with an equality fast path, memoized per thread only for
    pairs reaching a recursive named type, R-279. Refines T12 of the type decisions. Rejected: a memoized query per
    pair (a memo costs 1.7 times recomputing).
  - Inferred error unions: one `component_error_set` query per strongly connected component. Rejected: salsa's
    `cycle_fn` fixed point (quadratic, 4.2 s for 10 000 functions).
  - The edit path asks only the edited files' queries and the dependants of changed summaries; whole-program queries
    run off it. Worker stacks 64 MB.
  - `out/cache/` is raw arrays, mapped, cast in place, xxh3-checked, R-017. Rejected: postcard, bincode, rkyv, salsa's
    `persistence` (2.8 s at 1M lines).
  - Sources are read with `read()`, never mapped; change detection by (mtime, size, inode) then xxh3-128; directories
    listed with `std::fs::read_dir`. Rejected: mmap (SIGBUS on truncation, 40% more CPU), `ignore`, blake3.
  - Watching: directories non-recursively, `notify-debouncer-full` at 1 ms, polling the loaded files every second as
    fallback. Rejected: the tooling spike's 10 ms window and a 20 ms default (twice R-016's budget alone).
  - LLVM: `inkwell` 0.11.0 `llvm23-1` over `llvm-sys` 231.0.6, static, targets initialized lazily, no dlopen split;
    C++ shims only for out-of-process executor control and `lldMain`; under `nya run` a first call compiles the
    file's uncompiled functions in one module and a revision's patches are one object; a file splits into modules of
    at most 100 functions; no bitcode hand-off; ThinLTO through fat LTO objects, `wasm64` release without ThinLTO;
    FastISel on and GlobalISel off per `-O0` TargetMachine, Windows argument fallbacks counted apart; no
    `build_struct_gep`; riscv64 is RV64GC `lp64d`, R-069, R-294, R-348. Rejected: one module per function ahead of
    time (4.2 times cold codegen, 15 times the relink); a bitcode-with-summary shim; lowering Win64 arguments by hand.
  - `mimalloc` in the `nya` binary. Rejected: glibc (2 to 3.5 times the CPU on cross-thread churn), jemalloc (no MSVC),
    snmalloc (RSS doubles at 4 threads).
  - FxHash stays. Rejected: foldhash (within 9%), ahash, wyhash (clusters pairs), gxhash (non-baseline features).
  - IR instructions stay 16 bytes; per-node lists flat; no `smallvec` or `arrayvec`.
  - The own diagnostics renderer, R-140. Rejected: codespan-reporting (7 times slower, the fallback), ariadne, miette
    (quadratic in file size).
  - The syntax tree: node 0 means absent, nesting past 256 an error node, no error node at `Eof`, post-order arrays
    only inside a pass. Rejected: a post-order stored tree (no random access or in-place replacement).
  - Syntax, LANGUAGE_SPEC: R-257's symbol characters and member-access spacing, R-270's form continuation on the `}`
    line and nested forms only at reserved words, `=` in a form operand, R-269, R-281's prefixed literals for any
    identifier. Rejected: unrestricted continuation (swallows the next statement's name); nesting by imported patterns
    (the syntax pass must not read imports).
  - Simulation: salsa's `shuttle` feature from P2, the poison fix sent upstream; the deque swapped for a locked queue
    under shuttle; seeds and schedules persisted for replay.
  - Benchmarks gate on instruction counts, `gungraun` with `cargo xtask bench` building its runner; wall time reported
    only. Rejected: wall-time gates (cycles spread up to 145% on a shared box).
  - Development: lld through `.cargo/config.toml`, line tables only, dependencies at `opt-level = 1`, no `-Zthreads`
    (58% slower cold).
  - From the first commit every stage ships its layout asserts, bench and gate, tests, fuzz target, spans, log
    events, counters and data view, a checklist test failing CI otherwise, R-378; the logger, counters, bench harness,
    fuzz skeleton and the checklist land in week 1. Decided by the designer.
  - Gate tests are written first, in their own commit, reviewed by a fresh-context reviewer agent against the
    requirement text and hashed in `benches/budgets.toml`; the designer may review them at any time, and a change to a
    hashed gate test still fails CI unless it carries a dated decision, Development. Reverses the designer writing and
    reviewing them before each phase. Rejected: the designer as the only gate reviewer (blocks every phase on one
    person).
  - Measured, not decided: the token and node arrays hold 190 to 250 MB at 1M lines against a 150 MB budget, and lex
    and parse run at 3.5 to 4.5M lines/s against a 5M target; both are decided at P4, Speed and memory budgets.
- 2026-12-22, functional programming, by the designer: nya can be written purely functionally, with three additions.
  `return tail f(x);` is a guaranteed tail call, a `std/core` template over the core primitive `meta.tail_call`, LLVM
  `musttail` with `tailcc` where prototypes differ, a compile error where the frame cannot be handed over or the target
  cannot make the call, and a cycle of tail edges needs no `limit depth` and counts as one frame, R-390. `#pure` is a
  `std/core` tag checked by `std/check` with the clause rule, transitively over the call graph, allocation and writes
  to the function's own locals allowed, trusted declarations counted in the trust section, R-391, R-240, R-341.
  `std/persistent` gives structure-sharing `List`, `Vector` and `Map` in arenas, meeting the `std/types` tower, with
  transient builders, R-392. Rejected: implicit tail call optimisation without a marker (a loop's stack use would hang
  on the optimiser), an effect system (effects stay context fields, R-200, R-375).
- 2026-12-22, three tiny compilers: three agents each built the P1a slice from the specs, 7.5k to 10k lines of Rust
  apiece, without seeing each other, `notes/2026-12-22-tiny-compilers/COMPARE.md`; its recommendations were applied by
  the agent, the designer taking recommendations. nya IR's hash reads no id value: an instruction's type is a machine
  class or an index into the function's layout table, a `call` hashes its stable symbol, a compare's predicate is in
  the opcode, and two processes give equal hashes, R-017. A changed signature patches its callers in one revision,
  and a live old caller frame reruns `main`, R-018, R-029. Every result below the file is position-free,
  `declaration_syntax` splits into signature and body, and the query-counter invariant is the test, R-381. The loader
  is a fixpoint over `file_summary`, one parse per file; interner reads take no lock, chunks of doubling size; a
  failed expression, binding or import has the type `Error` and cascades nothing, R-380; a declaration's kind comes
  from the summary, never its signature; an equal-keyed duplicate declaration is an error naming both, R-186. R-016
  ends at the ORC hand-off, counts 10 ms from the first inotify event, keeps per-function code on ORC only and objects
  per file module of at most 100 functions, R-014, with a 60 ms target for rewriting the executable at 1M lines. R-348
  scans what the backend hands LLVM, before any pass, at every level. A default handler's trap writes
  `trap: <kind> at path:line:column` and exits 101, R-121. `CheckedBody` and `meta.body` carry implicit conversion
  targets, R-244. Under shuttle the pool's deques are `Mutex<VecDeque>`, `crossbeam-deque` trusted. `Program` is a
  singleton input and `Database::apply_edit` the one write path. The generator keeps a value model so programs run to
  their end, R-346. Budgets: summary and names 5M lines/s, from 10M; IR lowering 2M, from 4M; LLVM `-O0` gated as
  about 5 LLVM instructions per source line; revalidation's 3 ms names the edit path's query set; open-file
  diagnostics at p99 50 ms after a body edit and 200 ms after a summary change, R-312, from 200 ms for any edit; a hot
  session start under 100 ms at 1M lines, new; the cold build peak a 3 GB target until P4 sets it from P0's breakdown,
  from 2 GB. Kept in Plan: the lock-free interner, `jobs::map`, the query-counter test, the independent generator
  model, planted-bug differentials, the `EIO` file system run, the fuzz package without LLVM, `NYA_BLESS=1`.
  Already in the specs: `main`'s error status, R-242, the literal default, R-261, bracket spacing, R-257, shift
  counts. Rejected: `TypeId` in instructions (a cache miss in every new process, and two different IRs hashing
  equal); refusing a changed signature and restarting, as two attempts did, and patching callers without the frame
  walk, as the third did (an old caller calls the new slot with the old arguments); absolute token ranges in
  per-declaration syntax (one inserted line re-ran 60 of 60 bodies); a loader parsing on its own (100 of 250 ms);
  `RwLock` or `Mutex` interner reads (8 threads parse no faster than one); per-function objects ahead of time (3 to
  4.2 times cold codegen, 15 times the relink); quiet windows over 1 ms (70 to 90% of save to pending); keeping 2 GB
  (projected 1.9 to 3.0 GB from a slice lacking generics, expansions, DWARF and `std`).
- 2026-12-22, the core and std, by the designer, from `notes/2026-12-22-core-boundary/BOUNDARY.md`, all thirteen of its
  decisions as recommended. A `std` declaration the compiler uses is a language item marked `@lang(.name)`, found by the
  mark and checked against one table in COMPILER_SPEC, Language items, which lists every place the compiler reaches
  into `std`, R-401, R-073, R-236, R-248; an item may have a native implementation held equal to its `std` body by a
  differential test, so P2's resolution applies `types.subtype` and `types.converts` before P3's interpreter, R-401,
  R-310. R-400 is one table of the ten mechanisms and the `std` over each. `void` and `noreturn` are `std/core`'s
  `struct {}` and `union {}`, their rules holding for any empty struct and union, R-060, R-115, R-215, and the prelude
  is `std/core`'s `pub` declarations, R-258. `assert` prints its operands from its operand's typed tree, R-267, and
  `std/atomic` and `std/thread` route through `context.threads` on `build.mode`, R-224, both leaving R-259's hooks. A
  clause is pure by `std/check`'s default check, R-240. `std.Context` is the one layout read from tags, R-175. `meta`
  primitives are `@intrinsic`s declared in `std/meta`, at P5, R-247, and `meta.trap` joins `meta.hole`, R-267.
  COMPILER_SPEC's niche rule follows R-330, `?Index(T)` and `?Handle(T)` costing no byte, and nya IR gains `tail_call`,
  R-347. Reverses: R-248's `Slice` as the one type known by name, the toolchain fixing the prelude list, R-259's assert
  and atomics hooks, R-391's compile time folding of `#pure` calls (`const` is the one way to run at compile time,
  R-070), and "no other niche is filled in v1". Kept: `?` and `!` as the core early return (a template form needs a
  typed result before expansion, R-255), marks and tags as two mechanisms. Rejected: marks folded into tags, the early
  return into expansion, the message loop into the interpreter, a compiler copy of clause purity.
- 2026-12-22, std/types in practice, by the designer, from `experiments/programs-types/REPORT.md` and `FRICTION.md`:
  `std/types`, its laws, a parser type and four programs, 2940 lines and 74 frictions. A union variant with a payload is
  a function value, `Shape.circle: fn(payload: Circle) -> Shape`, and `T.name(payload)` builds where no type is
  expected, a payload-less variant staying a constant, R-118. `pub distinct` makes a distinct type's conversions public,
  private by default as before, so R-375's example reads `iter.map(Sum(u32).(_))`, R-044. Bind's operator is `>>-`,
  `>>=` staying R-116's shift and assign, and `>=>` is a free operator, R-375. `<*>` is `zip`, `*>` and `<*` join it,
  and `types.zip_with` and a variadic `types.zip_all` replace nested tuples, R-375. A shape includes another by
  `requires Self: Semigroup`, R-223; an associated type is an attached type constant a shape requires,
  `const Foldable.Item: type;`, no new feature, R-223, R-185, and every walk attaches `Item`, R-217; a shape requirement
  may carry `requires`, R-256. Iterators leave `Functor`'s row and fold through `Item`; `iter.parallel_fold_into` folds
  in place and merges by `Monoid`; a struct of monoids is induced one, R-237; `meta.trap` raises `out_of_memory` from
  `std`, R-216; compile-time-only members test their laws on fixed probes, R-376; group names are qualified by scope and
  an import used for groups or shape defaults counts, R-269, R-124; workers of `thread.group` get child arenas, R-200;
  `$A` binding the first parameter stays and is documented, R-375. The overview's parser drops its own `*>` for
  `std/types`'. Reverses: `>>=` as bind, `<*>` as apply, `Sum.(_)` naming no instance, iterators as Functors,
  `Option.to_result`. Rejected: dropping bind's operator, `=<<`, an `of` attached to every monoid, a mark naming a
  functor's mapped parameter (binding stays solver-free), a monadic `Parser` (a parser is a compile time value). Left
  for a later round: order-free `Map` equality, fields induced equality skips, `Array.from_index`, a `noreturn` default
  for `.or`.
- 2026-12-22, cold start, from `notes/2026-12-22-cold-start/AUDIT.md`, a simulated first session given only the four
  files. By the designer: the new repository starts from a starter bundle, `handoff/` with `make.sh`, holding
  `AGENTS.md`, `CLAUDE.md` with `@AGENTS.md`, the tree-sitter grammar's sources, hello with its expected output and the
  prototype's golden tests as a reference, every spec line naming a copy from the design repository now naming the
  bundle, and `notes/`, `experiments/`, the prototype and `overview.nl` background only until the designer brings
  `overview.nl` before P6; the gate is a local `./ci`, fenced, with one `ci: FAIL` line per failure, a deterministic
  10% `sample` mode and a `nightly` mode, run before every commit, a hosted runner at most mirroring it, and "CI" in the
  specs means it; development links the machine's LLVM, clang and lld, the devenv's since the devenv entry below, while
  `llvm-config --version` is exactly 23.1.7, checked at build, and the pinned static build is required from P8 and for
  any `nya` built for someone else, so week 1 links with the machine's `ld.lld` and needs no LLVM. After the audit, as
  it recommends: the trunk is local with no remote or push until the designer adds one, no tags; the reference machine
  is the development desktop, P0's gate 2 CPU hours and its timebox 28 days, in a `TODO.md` header `./ci` reads;
  `budgets.toml` and `requirements.toml` have a schema, gate hashes xxh3-128, tools pinned in `[tools]`; a stage is a
  `[stage.<name>]` row, R-378; week 1 is ordered so `check`, the fuzz target and the bench run over the lexer until week
  2's parser; P0's `main` is `fn() {}` exiting 0, R-242's `Result` forms coming at P6; the determinism lists are one
  `clippy.toml` with `disallowed-macros`, `FxHashMap` allowed, exempting only `sim.rs`, `jobs.rs`, `log.rs`, `xtask/`
  and build scripts, the loader listing through `FileSystem::read_dir`; phase ticks split where a requirement outruns
  its phase, R-025 (vendor paths at P5), R-186 and R-282 (return types at P6), R-258 (rest at P6), R-283 (rest at P2),
  R-336 (trust section at P5), R-230 and R-185 short of their open questions, R-276 (guards) at P1b, R-010 (commit and
  dirty flag) at P0, R-337 (declared commands exit 2) at P0; P1a's empty context struct, integer intrinsics in the
  header form, literal default `s32`, non-generic unions, and P1b's templates in the core `quote` form; R-122 states the
  lexical structure and reserved words, R-145 the `N` code scheme, R-336 the JSON fields, R-140 1-based byte columns,
  R-004 keeps what it does not fix, R-025 the symbol grammar, R-014 the body-check gate from P2, R-001 the hidden
  commands and four flags; pins `rspirv` and `spirv` with `+sdk-1.4.341.0`, `tree-sitter` 0.27.3 for tests,
  `rustls-platform-verifier` 0.7.1, edition 2024, `nightly-2026-12-19`; `boxcar`, `proptest` and `loom` are not
  dependencies; the corpus comes from the generator; `out/crash/` splits into `compiler/` and `program/`; tests of
  private items stay beside the code, and `tests/<crate>/` is one target; AGENTS.md reads Plan whole and Decisions on
  demand, allows rustup's pinned toolchains, none since the devenv entry below, briefs reviewers with the diff, the
  R-ids and AGENTS.md for a `PASS` or `FAIL`, and takes the next unblocked item when only questions remain. Rejected: a
  hosted CI before code exists, a project-local devenv for LLVM, adopted by the devenv entry below, writing the grammar
  anew, and the prototype's files as reading the agent must do.
- 2026-12-22, the type checker prototype, from `experiments/types-impl/REPORT.md`, a Rust checker core run over the
  `std/types` tower, 25 issue programs, generated laws and benchmarks. By the designer, as recommended: `types.subtype`
  lifts through an instance of one generic only in arguments the layout uses covariantly, inferred per parameter and
  shown by `nya query layout`, any other argument equal, R-279, R-340, closing the hole where `Cell(*mut u32)` passed
  as `Cell(*u32)`; the relations memoize (from, to) pairs per thread, cleared after each call site's resolution,
  after the same-type fast path and never as a salsa query, since an implicit union diamond of depth 16 cost 128M
  instructions without and 93k with; `Sum(T)` and `Product(T)` wrap, `+%` and `*%`, and `CheckedSum(T)` and
  `CheckedProduct(T)` trap, lawful only without overflow, R-375; a conversion reachable two ways with different values,
  `?u8` into `??u32`, is an ambiguity error, and an ambiguity inside a wrap is reported as ambiguous, R-120; the six
  inference gaps take the report's wording: a postponed literal checks with the bound variables substituted, R-313, a
  bare `.none` arm takes `?T` from the other arms, R-120, R-031, an untyped literal binds a `$` variable last, R-261, a
  generic call operand checks once the earlier arguments bound its variables, R-282, a generic's `requires` holds in
  bodies over its instances, R-084, defaults reaching each other are an error at the shape, and a program's default
  comes after the subject's declaring scope's, R-223; the `TypeId` pool interns lock-free, one mutex having cost 4
  times the CPU at 8 threads. Also from the report: two implicit payloads binding one `$T` are an error naming both, a
  binding mismatch names the earlier binding, R-120; a `$` parameter instantiates once per literal and the backend
  inlines, R-053, R-375; a requirement's `$` parameter is met by a `$` or plain one, R-373; `std/check` keeps a
  known-lawless member, R-376. Reverses R-279's lifting through any instance argument and its memo for recursive pairs
  only, R-375's trapping `Sum`, and R-053's copy per call site. Rejected: exact-only type arguments (sound but refusing
  `?*mut T` as `?*T`), a depth limit on the wrap search (a cliff instead of a cost), a trapping `Sum` with
  `Sum(Checked(T))` for the checked total, and laws counting a run where every side traps as a pass.
- 2026-12-22, no quick hacks, by the designer: the compiler is built properly from its first commit; a stub faking a
  result, a special case beside a named mechanism, a placeholder for error handling, a disabled test or a raised
  budget fails review; what a phase does not reach is unreachable or a reported error. Development, `AGENTS.md`.
- 2026-12-22, Neovim, by the designer: the toolchain repository ships `editors/nvim/`, one self-contained plugin with
  all language support (filetype, the grammar and its queries, `nya lsp`, format on save, `:Nya` commands), loaded
  from the checkout while it is developed, tested headless; it lands at P4, once the language server and incremental
  checking stand, not earlier (reversed below). Installing it on a machine goes through that machine's configuration.
  R-402.
- 2026-12-22, editor layout, by the designer: editor support lives under one `editors/`, the grammar in
  `editors/tree-sitter-nya/` and the Neovim plugin in `editors/nvim/`; `CLAUDE.md` is dropped, `AGENTS.md` being read
  directly; the root holds `LICENSE`, MIT, and `README.md`, which only the designer writes; the trunk gets its remote
  `origin` and each landed change is pushed. File system structure, Development, R-007, R-402.
- 2026-12-22, mini-d, the core and std built: a second prototype, about 10 400 lines of Rust and 280 of `std`, built
  the core with `if`, `while`, `for`, `and`, `or`, `tail`, `?`, `!`, `..` and the integer operators all in
  `std/core.nl` (design repo: `experiments/mini-d/`); its 25 findings applied by the agent as recommended, the designer
  taking recommendations. Adopted wording: a `{` after a `switch` scrutinee, a `case` pattern and a function type's
  result ends the expression; `tail` opens a nested form; a block matches a declared `_`, the longest skeleton
  winning; a trailing hole parses as the loosest expression, a tighter declared group an error after the fold; `in` is
  a word inside a form and `(_ in _)` elsewhere, R-270. `(while _ {_})`'s condition is a lazy `meta.Code`, R-275. A
  `$T` may stand only in the result, bound by the expected type; a `T: type` parameter is always compile time and
  memoizes per instance; the binding order is non-literal arguments, postponed literals, the expected type, then
  literals and defaults; a body without shapes checks per instance, R-084, R-261. A generic call under an `@implicit`
  expectation binds from the expected type, then the payload, R-120; an argument at a bound `T` is a wrap site, R-279.
  An aggregate `tail` argument is copied into the callee's argument area or the `tail` is an error, R-390.
  `signature_syntax` is its own query, R-381. A declaration is held once, `file_parse` the one LRU-bounded query, R-003.
  Tiered-up code shares host memory and the one step counter, calls back into the interpreter and polls
  cancellation, R-345. The union tag goes first in the layout table, R-330; `from_residual` is no language item, and
  the `precedence` item is the `const`, R-401. Generic instances go to the first instantiating file's module, small
  `std` instances `linkonce_odr` everywhere, measured 4.4 ns per `?` and 4.7 per `!` without it, R-069. salsa's
  database is `Send` and not `Sync`, one clone per job, Parallelism. Infrastructure rows in `budgets.toml`, R-378;
  fuzz targets as functions `cargo test` runs on stable, Fuzzing. Integer `T.(x)` moves to week 4 and P1a, R-044. The
  measured numbers stand in COMPILER_SPEC: 2.2 GB peak and 1 303 bytes per line at 1M lines, monomorphisation counts,
  497 M interpreter steps/s and a 9.3 times tier-up, and `gungraun` counts as first budgets. Plan: P3's gate checks
  `?`, `!` and `for` inline at `-O2`; P4's checks a `?T` function tiers up and tiered loops stop. Options taken:
  two queries, not a tracked struct with per-field tracking (finding 6); `function_ir` named as the plain lowering
  function inside `function_code`, not a memoized query, keeping the measured pair grain (finding 21); stored pointers
  as host addresses with relocations for provenance, so the Miri model stays (finding 15). Rejected: one query with
  two parts (salsa backdates whole results); a per-declaration-file placement of instances (no `-O2` inlining before
  ThinLTO); scalar-only tier-up; checking generic bodies only at the definition before shapes exist. Also, text
  views, asked by the designer: `text.split`, `text.fields`, `text.lines`, `text.trim` and `text.cut` allocate
  nothing, a view lives as long as its source's storage, unchecked at compile time and trapped where R-188
  instruments, and keeping parts takes `copy(memory)`, R-107.
- 2026-12-22, the final review: language, the designer taking the reviewers' recommendations: the six lenses of
  `notes/2026-12-22-final-review/` applied to LANGUAGE_SPEC. `char` is `std/core`'s struct of one `u32` field with a
  niche, comparisons only, its ranges walking, R-108; the open question closed. A postponed literal waits for untyped
  literals, so a fold names its accumulator's type, `u32.(0)`, R-084, R-261. `tail` needs the caller's parameter and
  return types and compiles on every target or none, R-390. Wrapping is the operators `+%`, `-%`, `*%`, and the
  checked calls return `Result(T, union { overflow; })`, R-032, R-116. Persistent updates trap `out_of_memory`, R-392.
  `void`, `noreturn`, `error.Error`, `testing.Test` and `tag.Key` are language items and `tail`, `todo` and
  `bench.keep` are not, R-401; `meta` and `build` value types are intrinsics, R-247; `assert` and clause entries lower
  to the core primitive `meta.check`, and `meta.require` carries a `std` operator's help, R-082, R-121, R-267;
  `#gpu.Layout` is the mark `@gpu.layout`, R-092; `Sendable` holds no constant pointers, R-250; `io.print_line` is a
  macro, so a printed `f"..."` allocates nothing, R-209. `block` and `enum` are reserved, R-122; bitwise operators and
  shifts stay unsigned, R-116. Stated where they were missing: the prelude shapes' requirements, R-223, the prelude
  list, R-258, every `std/core` symbol's precedence group, R-269, untyped folding, R-261, conversions, R-031, niches,
  R-330, enum values, R-037, `main`'s forms and `exit_code`, R-242, and the std milestone names the overview and the
  artifact call, `list.Fixed`, `sim.clock`, `time.milliseconds`, `text.find`, `io.input`, `process.Exit`, the arena
  API, format options and `sim.Fault`. The Neovim plugin keeps highlight, injection, fold and text object queries,
  builds its parser with `:Nya parser` and formats on save through the server, R-402. Rejected alternatives in
  `notes/2026-12-22-final-review/DECISIONS-language.md`.
- 2026-12-22, the final review: compiler and project, the designer taking the reviewers' recommendations: the
  engineering, cold start, consistency and core and std lenses of `notes/2026-12-22-final-review/` applied to
  COMPILER_SPEC, PROJECT_SPEC and `AGENTS.md`. The line budget is re-derived from what landed since 131.5k and
  calibrated on the prototypes: 143.5k of Rust and C++ and 1k for the Neovim plugin, one row per path set, the
  formatter and the plugin rows of their own, counted by `cargo xtask lines` as `tokei` counts code, `std`, the
  grammar, `./ci`, `xtask` and tests outside, Line budgets. Exact literal arithmetic is own code, `exact.rs`, with
  `num-bigint` and `num-rational` the property tests' oracle. `cargo xtask fuzz-smoke` runs every target at once, 30 s
  of wall, nightly an hour. The Plan's temporaries are a table in Development, `system_cc_link`, `machine_llvm` until
  the devenv entry below, `orc_target_process`, `empty_context` and `type_substitution`, marked in code and checked by
  `./ci`, which fails any other `TODO`; `OrcTargetProcess` leaves at P10. `meta.element` is an `@intrinsic` of
  `std/meta.nl` from P1a. `nya format` has a budget, 10k lines in 10 ms. Determinism gains the `Processes`,
  `Environment`, `LocalSocket`, `Console` and `Entropy` traits, the clippy ban list path by path since clippy matches no
  glob, three faults and the `lex`, `cache_load` and `command_line` fuzz targets; seeds reach a run as `NYA_SEED` and
  `-compiler_seed`. The gungraun gate reads its JSON summary against `budgets.toml` at one thread, a count 10% below its
  budget lowering it without a decision; parallel speedup gates nightly. Scratch is a stack of bump arenas per query
  depth; the build loop is a long-lived resumable job. Language items: `void`, `noreturn`, `error`, `test` and `tag_key`
  join and `tail`, `hole` and `keep` leave, 25 items with `gpu_*` counted once, replacing the 24 of the core and std
  entry, each checked when its declaring file loads; an Intrinsics table lists every `@intrinsic` name; mirrors are held
  to the interpreted body from P5. `tail` lowers without `tailcc` or thunks, R-390. Plan: the lexer with R-378's whole
  list in week 1, `backend` and `nya_native` joining in week 4, `lsp` and `documentation` at P2, `crates/docs` renamed
  `crates/documentation`; `String`, `void` and `io.print_line` at week 4; P1a's operators follow R-116, the planted bug
  a signed `<` lowered as an unsigned compare; a requirement is ticked at the latest phase its clauses need; R-378 at
  P0, R-370 at P5, R-371 and R-372 at P7; `OneOf` in `std/core`. Rejected: keeping 131.5k and raising rows one by one
  (every honest change a designer stop), the bignum crates as the implementation, fuzzing only touched crates per
  change, review alone for temporaries, a permanent substitution evaluator, signed `>>` (a public syntax change),
  qualifying each requirement in Phases (goes stale), `void` as a structural type (breaks phantom tags), a `@lang` row
  per `meta` type, `parse` as week 1's fuzz target (the lexer is its own stage), lowering a budget only by decision.
  Options in `notes/2026-12-22-final-review/DECISIONS-compiler.md`.
- 2026-12-22, the final review, round 2: language. Ranges require `Addable`, so vector ranges are bounds, and
  `RangeInclusive(char)` walks by scalar value skipping the surrogates, R-059, R-108, R-236, R-278. `meta.check` is
  defined in R-121. Constant patterns are integer, `b8`, `char`, enum and `String` constants by value, and a `char`
  switch ends in `case _`, R-046, R-212. The shapes grant `/`, the bitwise operators and prefix `-` where they hold,
  and every scalar attaches `zero` and `one`, R-185, R-223. `String` is `Hashable` and `Ordered`, R-110. `std/index`
  indexes through free operators, R-379. `std/math` and `std/bits` name what the examples call: `math.abs` keeps its
  type and traps on the minimum, the bit counts are nya in `std/bits`, R-372. `char` meets no `IntegerLiteral`, so
  `let c: char = 65;` is an error, R-100; `char` is a language item, 26 in all, R-401. A stored count is a field, a
  computed one a call, R-277, R-392. `meta.require` and `from_residual` have signatures, R-034, R-035, R-082; arena
  creation, `text.from_utf8`, `text.from_c`, `meta.values`, `duration.seconds`, `context.profiler.spans` and
  `xml.tags` are typed, R-037, R-107, R-134, R-188, R-195, R-372. The highlight query has one home,
  `editors/nvim/queries/nya/`, R-007, R-402. The overview renames its copy of `Option` and `Result` and marks the
  engine modules it sketches.
- 2026-12-22, the final review, round 2: compiler and project, the designer taking the reviewers' recommendations:
  `round2-start.md` and `round2-build.md` of `notes/2026-12-22-final-review/` applied to COMPILER_SPEC, PROJECT_SPEC and
  `AGENTS.md`. A phase's gate tests are committed open with the public API they call, each body `not supported yet:
  P<n>`; `tests/requirements.toml` tags each test with its phase, and `./ci` prints `ci: open <test>` for a failing test
  of the current or a later phase and fails one of a passed phase, Development. `crates/cli` is a library, `cli::run`,
  which tests call in process; a test needing the process spawns the built `nya` found through `NYA_BIN`, Source layout.
  A source file belongs to at least one row, `syntax.rs` to `lex` and `parse`, R-378. Week 4's checker covers what hello
  reaches through `std/io.nl`, `noreturn` joins `void`, every function takes the context pointer first, and code
  generation's fuzz target is `check`, whose property adds LLVM's verifier. Week 1's fuzz row names `src/fuzz.rs` and
  its bench. `xtask/` is exempt from the clippy lists by its own `clippy.toml` and each `build.rs` by `#![allow]`;
  `current_exe`, `current_dir` and `temp_dir` go through `Environment`. `hashbrown` moves to 0.17.2, the copy `salsa`
  and `naga` take, and `toml` to 1.2.3. `editors/nvim/test/` counts no lines, a `build.rs` counts in its crate's row,
  and `editors/nvim/parser/` is ignored. `neovim` joins `[tools]` at P4 (reversed below). Language items: `char` joins,
  native "no", and `literal.Error` and `meta.Edit` are `meta` types and `cpu.cycles` a target feature intrinsic.
  Rejected: gate tests reviewed uncommitted until their implementation (they live outside the history across sessions),
  keeping `toml` 0.8.23 (two majors behind for no reason), a `count_ones` opcode (`std` code until a measurement says
  otherwise). Options in `notes/2026-12-22-final-review/DECISIONS-round2-compiler.md`.
- 2026-12-22, the final review, round 3: language. A `const`-bound union is nominal and, as an error, lies in the
  lattice by its variants, so `std`'s named error unions widen at a `!`; `exit_code` comes from the failing variant's
  payload type, R-213, R-242, R-253. The array rest pattern is dropped for `slice.split_first` and
  `slice.split_last`, R-212, R-372, and `meta.storage(b1, count)` is packed, read through `meta.storage_bit` and
  `meta.storage_bit_set`, R-277. `process.exit` runs no `defer` and, inside the crash handler, no shutdown function,
  R-206. The compiler holds pointer `==` and `!=`; enums are induced `Equatable` and `Hashable` by
  `meta.enum_value`, and `b8` is both, R-030, R-110, R-237, R-400. Vectors follow R-116 lane by lane, and matrices
  have `+`, `-`, `==`, `!=` and `*`, R-045. Character literal arithmetic gives an integer and no float, R-100. `char`
  and niche types have their valid patterns and are not `Plain`, R-329, R-331. A scalar's `T.(x)` types a literal or
  widens, R-044. `tail`'s pointer rule reads the argument expressions alone, R-390. A hole's default scalar forms are
  stated, R-209. `file.File` has `open`, `create`, `read_all`, `write`, `reader` and `close`, R-224. The hidden flag
  `-compiler_threads` sets the compiler's worker count. Polish: R-059, R-154, R-223's `Integer` row, R-379's import;
  the overview's `std/core` listings take `$source`, and the artifact says which `std` items are `@lang`.
- 2026-12-22, the final review, round 3: compiler and project, the designer taking the reviewers' recommendations:
  `round3-start.md` and `round3-build.md` of `notes/2026-12-22-final-review/` applied to COMPILER_SPEC, PROJECT_SPEC and
  `AGENTS.md`. Week 1 opens with a skeleton commit, `Cargo.toml`, `./ci`, `TODO.md`, `tests/requirements.toml`,
  `cargo xtask hash` and the open and frozen gate checks, then P0's gate commit, so the open rule holds from P0's
  first test; week 3 keeps red on the parent, traceability, the days left and the sample mode. A frozen gate hash
  covers one test function's tokens, keyed by its id. An open body that cannot fail calls
  `harness::not_supported("P<n>")`, the one allowed panic, exiting 2. A current-phase test passing on the parent and
  failing on the change fails `./ci`. `Platform` is `sim.rs`'s struct of one `&dyn` per simulated trait; week 1 builds
  `cli/src/lib.rs` and the executors, and `./ci` builds `nya` into `NYA_BIN` before the tests. `-compiler_threads <n>`
  sets the worker count, the host's read through `Environment`. `toml` is a dependency of `xtask`, `cc` a
  build-dependency of `nya-tests`; the `command_line` target exits 2; P1a's "from the first executable" work starts in
  week 5; `speedup_8` is measured by the first nightly and ratcheted. Rejected: P0's gate tests waiting for week 3
  (weeks 1 and 2 ungated), gate tests in files of their own (breaks the mirrored layout), a `Result` on every gated API
  (error paths in infallible signatures for good), a fixed speedup number (every other first budget is measured).
  Options in `notes/2026-12-22-final-review/DECISIONS-round3-compiler.md`.
- 2026-12-22, the final review, round 4: language. Only an anonymous union carries the trace handle, the language
  item `error.Trace`, read and written through `meta.trace` and `meta.trace_set`; a `const`-bound error union's trace
  starts at its first widening wrap site, R-213, R-401. `!` takes only a union, `error.Error` or `noreturn` error,
  R-036; `cli.parse_from` returns `Result(T, union { usage: cli.Usage; })`, R-178, and `std/file` returns `file.Error`,
  `union { not_found: file.NotFound; failed: file.Failure; }`, exiting 66 and 74, `read_all` included, R-224. `/` and
  `%` on typed signed constants are the compile error run time ones are, R-116. An untyped `-0.0` is negative zero, and
  float prefix `-` is `fneg`, R-261, R-116. A core `loop` a `break` leaves is `void`, and `break name value;` leaves
  only a labelled block, R-284. A matrix literal lists columns and `m[i]` is column `i`, R-045. `-compiler_seed` runs
  the command on the `SimulatedExecutor`. Polish: R-237's induced enum condition, R-045's vector-scalar operators,
  R-242's `build.nl` `main`.
- 2026-12-22, the final review, round 4: compiler and project, the designer taking the reviewers' recommendations:
  `round4-start.md` and `round4-build.md` of `notes/2026-12-22-final-review/` applied to COMPILER_SPEC, PROJECT_SPEC and
  `AGENTS.md`. `Platform` is a `Clone` struct of one `Arc<dyn Trait + Send + Sync>` per simulated trait and holds no
  executor: `cli::run` builds it after parsing, simulated from `-compiler_seed` or a simulated platform, else a
  `ThreadExecutor` of `-compiler_threads` workers. A gate test may call `cli::run`, the fuzz targets, the public API of
  `crates/harness` and `crates/fuzz`, `cargo xtask`, the R-378 checklist and a later phase's API.
  `harness::not_supported` panics with `NotSupported("P<n>")`, exit 2 through the hook, no crash report, and lands in
  the gate commit. `./ci` skips listed tests in `cargo test --workspace` and runs each alone, and passes its mode as
  `NYA_CI`. P0 is the harness over hello: its exit gate builds and runs `examples/hello` at 1, 2 and the host's thread
  count, it closes parts of R-044, R-057 and R-106, and `codegen_llvm.rs` emits the C `main` until R-248's `root` item.
  `syn` serves `xtask`; `fuzz/` lands in week 3; the generated grammar is ignored; crate roots have no mirrored test
  file. Rejected: `Platform::real()` reading the hidden flags before `cli::run` (one command line parsed twice), an
  executor factory in `Platform` (option a with one more trait), `&'a dyn` fields (scoped threads against the
  persistent pool), `&'static dyn` through `Box::leak` (a platform leaked per seed). Options in
  `notes/2026-12-22-final-review/DECISIONS-round4-compiler.md`.
- 2026-12-22, the final review, round 5: language. An anonymous union lays its `error.Trace` after its payload, holds
  the empty trace until a `!` or a widening wrap records a site, and the handle is no part of its identity;
  `meta.is_structural` tells it from a `const`-bound one, R-330, R-213. `widen` takes the wrap site as a defaulted
  `site` and records it where a `const`-bound error first widens, R-279, R-063. A pointer read is first tier in
  resolution, and a bare `$T` given a `*U` binds `U`, R-283, R-120. Lane indices, single-lane swizzles and matrix
  columns are places with no address, R-045. A zero fold takes IEEE 754's sign, and `-0` over an integer is `0`,
  R-261. `.context` on a `const`-bound error converts it to `error.Error`, R-242. Until P4, `nya run` builds ahead of
  time, R-002. Without `-compiler_seed` a simulated platform runs from its own seed. A profiler span is a
  `profile.Span` of `u64` counts, R-134. Polish: R-253's trace sentence, R-045's matrix `==`.
- 2026-12-22, the final review, round 5: compiler and project, the designer taking the reviewers' recommendations:
  `round5-start.md` and `round5-build.md` of `notes/2026-12-22-final-review/` applied to COMPILER_SPEC, PROJECT_SPEC and
  `AGENTS.md`. Week 4 lands nya IR, `ir.rs`, `ir/opcode.rs` and `lower.rs`, over what hello reaches, with
  `declaration_signature`, `body_check` and `function_code` as queries; LLVM is generated from nya IR alone, and the
  opcode table grows each phase, P3 completing it. A `language_item` fuzz target holds each `mirror` to its oracle, so
  P0's R-401 part is gated through the fuzz targets. P0's hello gate compares executables through `nya build`; the hello
  test, `r106_hello_<rest>`, is skipped by week 1's command. Test targets are named for their paths; every bench input
  is a function of `benches/inputs.rs`; `cargo xtask bench --check --budgets <path>` plants the regression; the weeks
  name the row of every file they add; the 8-thread parse bench moves to week 3; `tree-sitter` and the backend sit
  behind `crates/fuzz` features; queries are declared in `database.rs` alone; `./ci` passes `NYA_COMMIT`;
  `-compiler_seed`'s absence runs a simulated platform from its own seed. The opcode table gains the `convert_`
  and `_overflow` rows. Rejected: `codegen_llvm.rs` reading `CheckedBody` until P3 (the emitter written twice, P1a's
  planted lowering bugs in code P3 deletes), R-401's P0 part held through `nya check` fixtures alone (the mirror
  differential never enters traceability). Options in `notes/2026-12-22-final-review/DECISIONS-round5-compiler.md`.
- 2026-12-22, the final review, round 6: language. Pointers lose `==` and `!=`: two pointer operands read, and
  address identity is `meta.same`, an operand of a pointer type bringing its pointee's attachments, R-110, R-192;
  `meta.address_order` orders pointers within one provenance, and `meta.element` steps unchecked, R-327. Only square
  matrices are built in, columns of vectors, `f32x3x3` 48 bytes aligned 16, and a vector is aligned to its size,
  R-045, R-400. A union's payloads share one area, R-330; `types.converts` reaches through a generic union variant by
  variant, so a `Result` widens its error, R-279. `convert.checked` is `.none` on any inexact value, R-031.
  `limit iterations` counts back edges, R-067. An addressless place passes to a `*T` as a copy, R-185. Untyped
  comparisons fold as IEEE 754, R-261. `meta.trace` requires an anonymous union, R-213. nya IR gains 128-bit and `f16`
  classes, per-lane vector rows and `reduce_and` and `reduce_or`, and conversion intrinsics name both classes.
- 2026-12-22, the final review, round 6: compiler and project, the designer taking the reviewers' recommendations:
  `round6-start.md` and `round6-build.md` of `notes/2026-12-22-final-review/` applied to COMPILER_SPEC, PROJECT_SPEC and
  `AGENTS.md`, and the COMPILER_SPEC parts of `round6-language.md` as `handoff-to-Y6.md` gives them. Week 4 lands in
  dependency order, the database and loader, the two tests, `std`, the checker, the IR, code generation and hello, each
  item adding the queries it serves, and the hello test passes with the last. Week 4's IR lowers everything `check.rs`
  accepts: the integer arithmetic, bitwise and `compare_` rows, `convert` and `convert_wrap` join hello's six opcodes.
  The checker item writes `lang.rs`'s native literal conversion, the `language_item` target's body and
  `tests/frontend/lang.rs`. A fuzz wrapper lands with its target's body, never over an open gate stub, and `cargo xtask
  fuzz-smoke` runs every wrapper; `fuzz/` is the package `nya-fuzz`, depending on `crates/fuzz` by path. P0's planted
  regression is `r378_bench_check_fails_planted_regression` in `tests/checklist.rs`; a stage row added in weeks 1 to 4
  names `compile_frontend::<row>`; a test run without `NYA_CI` reads `full`; the missing scope line is `N0001`, week 3's
  first golden; week 4's `nya format +check` case is listed for P1a; the weeks' commands and the replay line run through
  `cargo run` and `$NYA_BIN`. Calls go through R-019's slot from P4. nya IR gains 128-bit and `f16` classes, per-lane
  vector rows and `reduce_and` and `reduce_or`; `meta.same` is the one address comparison and `meta.address_order`
  orders pointers. Rejected: week 4's items landing together (one large change, no commit before it shows LLVM working),
  `fuzz-smoke` printing open targets as `ci: open` (the honesty rule widened to a second runner), gate tests never
  calling a fuzz target (reverses round 5's start ★), week 4's checker refusing integer operators (moves a closed R-id
  between phases), the `check` target skipping successes the IR cannot lower (a lowering gap the target cannot see).
  Options in `notes/2026-12-22-final-review/DECISIONS-round6-compiler.md`.
- 2026-12-22, automatic self tail calls, by the designer: a function's call to itself as a `return` operand is a tail
  call without `tail` whenever R-390's rules allow it, in every mode and executor; `tail` stays the promise, and a
  call through other functions still needs it. Every other call is `notail` and `-O2` runs no `tailcallelim`, so no
  frame leaves a crash report unannounced and the stack report stays exact; a self call that loses its tail call
  falls under R-054's depth warning, which names the rule it broke. This narrows the functional programming entry's
  rejection of implicit tail calls: the rule is the language's, not the optimiser's. Rejected: tail calls for every
  `#pure` recursive function (purity decides nothing about the frame), automatic mutual recursion (cycle membership
  is the whole program's, so one new call edge would recompile functions elsewhere), leaving LLVM free to tail call
  (frames vanish from crash reports and stack use differs between `debug` and `release`).
- 2026-12-22, `unroll for`, by the designer: the unrolling form `inline for` is renamed `unroll for`, and `unroll`
  replaces `inline` among `std/core`'s reserved words, R-122, R-275. `inline` meant function inlining everywhere else,
  nya's own `@inline` included, and the form inlines nothing: it copies its body once per element while compiling, and
  the copies run at run time. Rejected: `comptime for` (only the walk runs at compile time, and `const` is the one way
  to run there), dropping the form for hand-written macros (heavier for the commonest reflection walk, and the form
  costs the compiler nothing, being a `std/core` macro).
- 2026-12-22, bare pipeline steps, by the designer: a `|>` step may be a bare name or path, `content |> text.fields
  |> iter.count`, expanding to a call with the piped value alone, R-218. A step whose head is a call keeps inserting
  the value as the first argument and is never called again. Rejected: requiring `()` on every step (noise on the
  commonest step), currying so that `f(x)` alone is a function (nya does not curry, R-218 inserts the argument).
- 2026-12-22, constant functions, by the designer: `types.constant(value)` in `std/types` is `Function`'s `pure`, a
  function that ignores its argument and returns `value`. A constant stays a value in the language. Rejected: every
  constant callable as a function of no arguments (`NAME` and `NAME()` two spellings of one thing, and a constant
  holding a function ambiguous between calling it and returning it, which R-218's bare steps and passing `Shape.circle`
  as a function rely on).

- 2026-12-22, editor directory, by the designer: the editor support directory is `editors/`, renamed from `editor/`,
  so `editors/tree-sitter-nya/` and `editors/nvim/`; every path in the three specs follows it. `std/editor`, the
  ported nyangine editor, keeps its name.
- 2026-12-22, agent count, by the designer: agents run in any number, workflows of thousands included; every heavy
  build or test still runs through `fence`. Reverses the cap of 3 agents or heavy processes at once.
- 2026-12-22, `T.(x)` at P0, by the designer: week 4's `T.(x)` between integers covers only the types that widen into
  `T`, as R-044 states; a narrowing or sign change such as `u64` to `s64` waits for `std/convert`, R-031. Reverses week
  4's "between the integer types" and its claim that a `u64` must reach an `s64` print, which hello does not need.
  Rejected: every integer pair as a checked exact `T.(x)` (a second conversion form beside `std/convert`).
- 2026-12-22, trace levels and ring sizes, decided by the agent under the principles of COMPILER_SPEC, Tracing: a
  session records spans at every `-compiler_log` level, since R-381's execution counts and `-compiler_trace` come from
  them; log events record at or below the session's level, and counters at every level, as spans are, since
  COMPILER_SPEC exports them in the trace and in `nya query compiler-stats` and R-378's checklist finds them in the
  trace. Each thread's ring holds 2^20 events and 2^20 text bytes, overwriting its oldest, and a session records at most
  256 threads, the range of an event's `u8` thread; the crash funnel writes the last 4096 events across the session's
  threads, merged by time. Rejected: counters filtered by the log level (a `-compiler_log error` trace and its
- 2026-12-22, the lexer's edges, decided by the agent under the principles of R-122, R-262, R-257, R-195 and R-336, the
  lexer keeping every byte in a token and leaving every judgement to a later stage: a `.` joins a `0x` number before a
  decimal digit, as in any number, or before hexadecimal digits ending in `p` or `P`, as R-262's own `0x1.FFFFFEp127`
  needs, so `0xFF.abs()` lexes as `0xFF`, `.` and `abs` like `5.abs()`, R-262's text saying so; a member `.` is one
  whose previous token is not whitespace or a comment; a name touching `"` is one prefixed-literal token, a reserved
  word never a prefix, so `scope"std/io"` stays `scope` and a string; a string without its closing `"` runs to the
  file's end and a character literal to its line's end, each an unterminated error token; a non-ASCII character outside
  a literal or comment is one error token, and a byte that starts no UTF-8 sequence one more; a source past `u32::MAX`
  bytes is one `too_large` token. Week 1's `check` reports `N0001` from the tokens when the first token that is not a
  comment is not `scope` and a name followed by `;` or `(`, its primary span being that token, the fix inserting
  `scope <stem>;` below the comments, `certain` only when the stem is an identifier, and inserting `;` when only that is
  missing. A `diagnostic` event's `notes` are `{kind, text}` objects, `kind` being `note` or `help`, a help heading the
  edits in `human`. Rejected: a per-byte error token for each non-ASCII byte (splits one character into several errors),
  a string ending at its line's end (R-106 does not say a string is one line), a `.` joining a `0x` number before any
  hexadecimal digit (`0xFF.abs()` one malformed literal). The `lex` fuzz target gets its body with the lexer; its
  `cargo fuzz` wrapper, `fuzz/fuzz_targets/lex.rs`, lands with week 3's `fuzz/` package and `cargo xtask fuzz-smoke`,
  the item that brings both, since `./ci` runs `fuzz-smoke` once `fuzz/` exists.
- 2026-12-22, the week-1 CLI, decided by the agent under the principles of R-001, R-178, R-336, R-337, R-380 and
  COMPILER_SPEC, Deterministic simulation with seeds and faults: each declared command exits 2 with `not supported
  yet: P<n>` naming the phase of Phases that closes its requirement, `build`, `run` and the hidden `develop` P0,
  `format` P1a, `doc`, `lsp` and `fix` P2, `watch` P4, `query` P2 for `type`, `definition`, `references` and `symbols`,
  each other kind exiting 2 with its own phase, P5, or P7 for `holes` and `tests`, and `eval`, `mcp` and `update` P5,
  `test`, `fuzz`, `bench` and `explain` P7, `bind` P8, `debug` and `crash` P10; a flag landing after its command does
  the same with its own phase, `check +strict` P2, `check +all_targets`, `check +context` and `version +skill` P5, and
  so does a `check` without a path or of a directory, a project driven by `build.nl`, R-008, P5. A line is parsed whole
  against the table before its phase is reached, so a declared command's usage errors are exit 2 already. A `check` path
  that does not exist is a usage error, exit 2; one that exists and does not read is `N0002`, one diagnostic naming the
  path and the OS error, exit 1, R-380. A simulated read is a fault point only inside a trace session, while a command
  runs, since faults are injected at probe points: a test reading what the run wrote, its trace among them, draws no
  fault; `Platform` carries `simulated`, which picks the `SimulatedExecutor` without `-compiler_seed`. `version` writes
  a `version` event, `commit`, `dirty`, `built` in RFC 3339 UTC from `SOURCE_DATE_EPOCH` or else the commit's time, and
  `mode`, Cargo's profile, its `human` and `short` line `nya commit <hex> dirty <bool> built <time> mode <mode>`. The
  summary's `human` and `short` line lists the counts that are not zero, `check: errors 1`, and is left out when none
  is; its `trust` is `{}` until P5 brings the kinds R-341 counts. `-compiler_dump` naming a stage the command does not
  run is a usage error. Usage errors, `not supported yet` and an internal error's message, report path and replay line,
  `nya <line> -compiler_seed <seed>`, go to standard error; events and diagnostics to standard output. `-help` prints
  the generated help to standard output and exits 0, and a line without a command is a usage error printing it to
  standard error. `-/name` on a boolean takes `true` or `false`, as `-name` does. Rejected: checking a declared
  command's line only once it lands (a wrong flag would pass until then), a read failure as an environment failure, exit
  3 (Failure modes 8 and R-380 make it a diagnostic), faults on every simulated read (the 1000-seed trace test could
  never read its own trace), a summary line on every run (`nya version` would print two lines).

- 2026-12-22, the tree-sitter grammar's edges, decided by the agent under the principles of R-007, R-122, R-195, R-257,
  R-262 and R-270, the grammar accepting what the hand parser reads before the fold and judging nothing a later stage
  judges: the scope line is optional and stands only first, since a `.nc` data file has none and a missing one is the
  parser's `N0001`. The marks right after the scope line named `single` or `override_syntax`, the two R-073 places after
  it, are the scope's, children of the file beside the scope line, so `scope job;` and `@single` alone parse; any other
  mark there, `@c_import(...)`, and every mark after a declaration is the next declaration's, whose misplaced `@single`
  is the checker's to judge. R-122's reserved words, `limit` among them, are the grammar's global `reserved` set, so
  none is ever a name, and the empty `member` set lets any word be a field name after `.`, R-257, in a member and an
  implicit member. A mark's `@` and its first name are one token, and each later name touches its `.`, so `@ inline`,
  `@ single` and `@gpu. layout` are error nodes as in the parser, and any word may follow the `@`, `@not`, R-073; the
  scope's two marks are the strings `@single` and `@override_syntax`, which a longer name, as `@singleton`, outlexes
  into a declaration's mark. The flat summary `tree_sitter_parse` gives the parser differential starts a mark's name
  after its `@`, so it compares with the parser's `@` and name tokens. `else`, `in` and, since 2026-12-23, `with` are
  the reserved words a form takes as words. A symbol run is one `operator` node over the symbol characters, `$` joining
  between two as in `<$>`, R-192, `:` leading before a symbol character and `..` taking dots; a lone `=` is never one. A
  form opens at a leading name only where a statement or a whole value starts, and at a reserved one, `if`, `for`,
  `while`, `unroll`, `tail` and `with`, `std/core`'s form of R-267 as in `with context.clock = &mut simulated {`; inside
  a form only R-270's list nests, `if`, `for`, `while`, `unroll` and `tail` as a form taking the rest of the outer one,
  so `else if` nests, and `switch` and `loop` as themselves, so `} else switch x {` holds a `switch_expression`. A name
  after a block continues the form when it stands on the closing `}`'s line, its token taking the blanks before it, so
  `let x := if a { 1 } else { 2 };` reads `else` as the form's and never a `let ... else`; such a `word` node's range
  therefore starts at the first blank after the `}`, and the flat summary starts it at its first non-blank byte, so it
  compares with the hand parser's word. The highlight query captures a form's reserved words, and `else`, `in` and
  `with` after a block by their text, and leaves every other word of a form to semantic tokens, R-007. Type parameters
  touch their keyword, `struct(T: type)`, as a mark's arguments touch the mark, `@align(8)`, and `defer`'s condition
  `defer`, `defer(.error)`, so `distinct (A, B)` keeps a tuple as its base. The grammar declares no `links` and no
  loader yet: `crates/fuzz`'s `build.rs` generates and compiles `parser.c` behind the `tree_sitter` feature,
  regenerating when `src/` is missing, older than `grammar.js` or stamped by another CLI version than the pin, which it
  reads from the `tree_sitter = "..."` line under `[tools]` of `benches/budgets.toml` by hand, since `toml` is no
  dependency of `crates/fuzz`; it reruns only when `grammar.js`, the CLI's binary or `PATH` changes, never on the `src/`
  it writes itself, so a generate does not recompile `parser.c` on the next build. The `tree-sitter` crate joins
  `crates/fuzz` with the loader the question in `TODO.md` settles.
  `tests/properties.rs::grammar_passes_its_corpus_and_highlight_assertions` runs the pinned CLI's `generate` and `test`
  over a copy of the grammar, its corpus and its highlight query under the test's `CARGO_TARGET_TMPDIR`, so it never
  writes the checkout; it is week 2's test of the grammar's own corpus and listed under no requirement, R-007's clauses
  being P1a's r007 gate tests, which parse every source file. Measured 2026-12-22: CLI 0.26.9 generates `src/parser.c`
  at ABI 15, its `LANGUAGE_VERSION`, and the `tree-sitter` 0.27.3 runtime, `LANGUAGE_VERSION` 15 and
  `MIN_COMPATIBLE_LANGUAGE_VERSION` 13, loads it: a scratch crate outside the repository, depending on `tree-sitter`
  0.27.3 and `cc` 1.15.0, compiled that `parser.c`, took `Parser::set_language` without an error, read the language's
  ABI as 15, and parsed `examples/hello/main.nl` without an error node, so the pin holds, COMPILER_SPEC, Dependencies.
  Rejected: a required scope line (every `.nc` file an error node), keywords kept contextual (`let if := 3;` would
  parse), `$` as its own token in a run (R-192 names `<$>`), a mark's name as its own token after the `@` (a token after
  `@` can either touch it or be told apart from the scope's marks by its name through the keyword table, never both, so
  `@ name` would parse where the parser rejects it). What the grammar's tokens cannot read without looking past their
  end, `/` before `//` in a run and a reserved word after a block, and whether R-270's `while count < limit {}` keeps
  `limit` a name, are questions in `TODO.md`.

- 2026-12-22, the bench gate's edges, decided by the agent under the principles of COMPILER_SPEC, Benchmarks and
  budgets, and of Development: `benches/compile_frontend_ir.rs` lifts `disallowed-methods` and `disallowed-macros` by
  one file-level `#![allow]`, since gungraun's `main!` expands `std::env::args` and `eprintln!` into the bench's own
  crate, and `cargo xtask structure` exempts it beside `sim.rs`, `jobs.rs`, `log.rs` and each `build.rs`; the file's
  own code calls neither. Each infrastructure row carries an `instructions` budget, gated as a stage row's is, since
  R-378 holds every crate to its bench. `cargo xtask bench` first runs each row's input natively through `-wall` of
  `benches/compile_frontend.rs`, the fastest of 3 runs after one to warm up being the `wall_ns` it reports; a row whose
  input reaches `harness::not_supported("P<n>")` is not measured, so no budget comes from a cut-short run, and prints
  `ci: open bench <row> not supported yet: P<n>` while `P<n>` is the current phase or a later one, failing after it, as
  a listed gate test does. A 0 budget takes the first count as it is; `--budgets <path>` compares and writes nothing.
  `gungraun-runner` is a dependency of `xtask`, so `Cargo.lock` pins it with its dependencies, and `bench` builds it
  with `cargo build --locked` into `target/debug/`. Rejected: gungraun's `main` written by hand over its hidden
  `__internal` API (ties the gate to an unstable surface), `cargo install --root target/` (builds from the runner's own
  lock file, not ours), a first budget at the count plus 10% (Development's schema has the first run write the count).

- 2026-12-22, the codegen stage's counters and LLVM dump, and one code for an unmarked write, decided by the agent,
  under the principles of R-378, R-336, R-294 and R-140, for P1a's gate tests: the codegen stage counts
  `codegen.functions`, `codegen.fastisel_fallbacks` and `codegen.fastisel_fallbacks_apart` once per build, zero
  included, the last holding Windows' argument lowering and `musttail` blocks, and prints `-compiler_dump llvm`, one
  `dump` event per LLVM module with `file`, `target`, `fast_isel`, `global_isel` and `text`, the module's IR before any
  pass, COMPILER_SPEC, Backends, linking and targets; `llvm` is a second view beside the row's `dump`, which stays the
  checklist's, and is named apart from `codegen`, the stage's nya IR view. A write to a place no `mut` marks is one
  diagnostic code wherever the place stands, R-047, since `mut` is the one rule of what may be written, and a test
  tells that refusal from a parse or type error by its code without fixing the number, which R-145 allocates in order
  of first use. Rejected: reading the IR through `crates/backend`'s Rust API (a test of the source to LLVM path then
  bypasses the driver, the target table and the TargetMachine), the fallback count read from LLVM's statistics
  (release LLVM has none, R-294), a code per kind of place (one cause, R-142, reported under five codes).

- 2026-12-22, the devenv, by the designer: every package project-nya needs comes from the project's devenv on a pinned
  nixpkgs, `devenv.yaml` pinning nixpkgs, rust-overlay and the devenv modules by revision and `devenv.lock` locking
  them: Rust stable 1.100.1 with clippy, rustfmt, rust-src and llvm-tools; the fuzzing nightly `nightly-2026-12-19`,
  reached only through the devenv script `cargo-fuzz-nightly`; LLVM, clang and lld 23.1.7 built from the
  `llvmorg-23.1.7` release with every component also as a static archive, `LLVM_SYS_231_PREFIX` exported by the
  devenv; the tree-sitter CLI 0.26.9, cargo-fuzz 0.13.2, cargo-mutants 27.1.0, valgrind 3.25.1, mold, nushell, ripgrep
  and git. `devenv shell` enters it and `./ci` runs inside it; nothing comes from the machine or the dotfiles. The build
  reads `llvm-config` from `LLVM_SYS_231_PREFIX`, never from `PATH`, and still stops with a clear error on any version
  but 23.1.7. The `machine_llvm` temporary held only the machine's shared LLVM until the static build arrived, which the
  devenv brings from week 1, so its row goes; lld and clang moving into `nya` stay P8's work under `system_cc_link`.
  AGENTS.md, Machine; COMPILER_SPEC, Dependencies; First four weeks, Week 1; Development; Gaps. Reverses the machine's
  LLVM, clang and lld under the version rule, the tools from the dotfiles, rustup's pinned toolchains and
  `rust-toolchain.toml`, and the week 1 request to the dotfiles session, withdrawn, its `llvm23-static` package
  reverted there; reverses the cold start entry's rejection of a project-local devenv for LLVM.

- 2026-12-22, the build profiles, by the designer: development builds are built for compile time and link speed, mold
  through clang 23.1.7, incremental, 256 codegen units, unpacked split debug info, line tables, dependencies at
  `opt-level = 1`, build scripts and proc macros at 3, and tests at 1 with debug assertions and overflow checks,
  measured 11.0 s against 17.1 s to build and run at 0; release builds are built for the compiler's own speed,
  `opt-level = 3`, fat LTO, one codegen unit, `panic = "unwind"` for the crash funnel, line tables for crash reports and
  no `target-cpu=native`. Measured: `release` clean in 6.87 s, after an edit 3.22 s with fat LTO against 1.90 s with
  thin; fat kept. The programs `nya` builds still link through lld 23.1.7. COMPILER_SPEC, Source layout. Reverses
  `ld.lld` as the linker of the compiler's own builds.

- 2026-12-22, the line counter, decided by the agent under the principles of COMPILER_SPEC, Line budgets: a line is code
  when it holds a character outside comments and whitespace, string contents included, so a line inside a multi-line
  string counts and a line of only a comment does not; comments are `//`, `/* */` nested, and doc comments in Rust, `//`
  and `/* */` in C and C++, `--` and `--[==[ ]==]` in Lua, `;` in query files, and strings, raw strings and character
  literals hide them. A Rust item, associated item or foreign item is a `#[cfg(test)]` item when an outer `cfg` of it
  holds only under `test`: `test`, an `all` with such an argument, an `any` whose arguments all are; a file whose inner
  `cfg` is such does not count at all and needs no row, as a module declared under such a `cfg` does not. A crate root,
  `src/lib.rs`, that no row names goes, as `build.rs` does, to the first row of `benches/budgets.toml` naming a path of
  its crate, a crate root holding module lines and re-exports being code of the crate; any other counted file in no row,
  or in two, fails `cargo xtask lines`, as does a file that does not parse. The rows' paths are globs, `**` any number
  of directories and `*` any part of one name, each under a counted tree, and the rows are named `cli`, `harness`,
  `syntax`, `formatter`, `scopes`, `type_checker`, `overload_resolution`, `expansion`, `interpreter`, `queries`,
  `diagnostics`, `ir`, `llvm_backend`, `spirv_backend`, `linking`, `bind`, `nya_native`, `debug_info`, `debug_adapter`,
  `hot_reload`, `language_server`, `documentation`, `generator` and `neovim`, in the table's order, each under its own
  `[component.<name>]` header line, since that order decides where a crate root goes, a row written as a dotted or
  quoted key failing and a header inside a comment or a value not counting. Only regular files are counted, in the tree
  and in `HEAD` alike: a symbolic link with a counted extension or to a directory, and a nested git repository, under a
  counted tree fail. The change's line budget diff of Development is `cargo xtask lines` printing
  `ci: lines <component> <before> to <after> of <budget>` for each component whose count differs from `HEAD`'s, beside
  one `lines <component> <count> of <budget>` line per component. Rejected: counting with `tokei` itself (it is no
  pinned dependency, and over this workspace's sources it disagrees with a line-by-line reading by up to 10 lines a
  file), leaving a crate root in no component (its lines would escape every budget).

- 2026-12-22, ./ci modes, by the designer: ./ci fast before every commit runs everything but the simulation and fuzz
  tiers on the dev build; ./ci full at a finished feature, every few hours and at each gate builds release and runs the
  simulation, fuzz and bench tiers against it, because optimizations expose bugs only the shipped build has. Reverses
  ./ci, ./ci sample and ./ci nightly.
- 2026-12-22, the two modes' mechanics, decided by the agent under the principles of the ./ci modes decision and the
  five honesty rules: a test target's tier is the list `[package.metadata.ci] full` of the root `Cargo.toml`, the
  simulation tier, `tests/simulation/` and `tests/determinism.rs`, the fuzz tier, `tests/fuzz/`, and every target
  spawning `NYA_BIN` or `nya-sim`, `cargo xtask trace` failing a fast target's file that names either; `NYA_CI` is
  `fast` or `full`, unset reading `fast`, both running the fixed seed and input budgets, so `NYA_COMMIT`, which only the
  sample mode read, is no longer passed; a wall-time clause runs only under `full` on the idle reference machine, which
  `./ci full` alone decides from the host's CPU and from no other session's `fence` job running, the scopes `fence`
  starts, and exports as `NYA_REFERENCE=1`, skipping the clauses on any other host and wherever the user's service
  manager cannot list those jobs, so a hosted runner adds no step, load that bypasses `fence` being the operator's to
  keep off; nightly's other work moves to `./ci full`, `cargo-mutants` from P2 and `cargo xtask fuzz-smoke`, while its
  hour of fuzzing and its larger seed budgets have no mode, `TODO.md`, Questions; `cargo xtask bench --check` runs in
  `./ci full` alone, as the designer listed it, so instruction counts no longer gate each commit: a regression may land
  between two full runs and fails the next one, which a finished feature or a gate needs. Red on the parent measures
  against `HEAD` while the tree holds the change and `HEAD^` once committed, and runs an added test against the parent's
  code with the change's `tests/` laid over it, a unit test inside a source file having no parent to run against; a
  vacuous test prints `ci: vacuous <test>` and does not fail the run, as the second honesty rule says it is reported,
  whether it should fail being `TODO.md`, Questions; a test counts as added only when no parent test of its target has
  the last segment of its name and none has its body's token hash, so renaming or moving a test is no new test.
  Traceability fails an id no spec defines or one defined twice, a test tagged with a phase whose row does not close its
  requirement, a requirement closed up to the current phase with no test of that phase, and a gate up to the current
  phase naming a bench, test, fuzz target or xtask command that a later row's harness adds; under `./ci fast` a tick
  held by a full-tier test, which did not run, prints `ci: skip trace` and is checked by `./ci full`, and a tick is
  judged by its tests' results in the run alone, whatever phase they are tagged with. The honesty step searches
  `crates/` and the files of the listed gate tests, where the first rule's stubs stand, for `harness::not_supported`
  calls naming a passed phase, so a test of the mechanism itself, under `tests/harness/`, never trips it; the fifth rule
  is left to P1a's backend test over emitted IR, the mechanism its harness column names. At twice the timebox `./ci`
  fails until `TODO.md`'s header carries the dated decision as `timebox_decision: YYYY-MM-DD`, dated on or after the day
  twice the timebox was reached, so the stop the timebox orders is mechanical and a decision that cuts or splits the
  phase, changing neither `started` nor `timebox_days`, still turns it green. Rejected: a `tier` key per test in
  `tests/requirements.toml` (it lists gate tests only, while a tier holds every test of a target), classing a target by
  its name (a new target spawning `NYA_BIN` would land fast unnoticed), a vacuous check that runs the parent's own tests
  (a test the change adds does not exist there, so it would never be vacuous), failing `./ci full` off the reference
  machine (a hosted runner could never pass it), and a word search for poison flags before the backend test lands (a
  stand-in for the named mechanism, blind to inkwell's `build_int_nsw_add`).

- 2026-12-22, ./ci entering the devenv, decided by the agent under the principles of the devenv entry and
  Development: `./ci fast` and `./ci full` from a shell where `DEVENV_ROOT` or `LLVM_SYS_231_PREFIX` is unset re-run
  themselves through `devenv shell`, inside `fence` as before, once, failing with one line when the devenv still sets
  neither; the `[tools]` check reads LLVM's version from `$LLVM_SYS_231_PREFIX/bin/llvm-config`, as the build does,
  and fails `ci: FAIL tools llvm LLVM_SYS_231_PREFIX unset` without it, never from `PATH`. Rejected: failing outside the
  devenv (the gate would depend on the caller's shell), probing `llvm-config` on `PATH` (it may name another LLVM than
  the one the build links).

- 2026-12-22, the cargo-fuzz package and `cargo xtask fuzz-smoke`, decided by the agent under the principles of
  COMPILER_SPEC, Fuzzing, and Development: `fuzz/Cargo.toml` holds an empty `[workspace]` table, so no enclosing
  manifest claims it, a worktree inside the checkout among them, and pins `libfuzzer-sys` exactly, outside the root's
  `[workspace.dependencies]`, which it cannot read; each wrapper is a `[[bin]]` of its own name, and `fuzz-smoke` fails
  a wrapper without one and one without its wrapper. `fuzz-smoke` runs cargo-fuzz through the devenv's
  `cargo-fuzz-nightly`, checks that the nightly's `rustc`, which the devenv names in `NYA_FUZZ_RUSTC`, prints
  `1.103.0-nightly`, passes the host triple as `--target` and `--sanitizer address`, keeps cargo-fuzz's release build
  with debug assertions, builds every wrapper, then starts them together, each one libFuzzer process for 30 s, every
  wrapper in every run since `./ci` has no sample mode. An input running past 10 s is a hang, the limit
  `tests/fuzz/fuzz.rs` gives the in-tree mutator, and a run 60 s past its budget and that limit is killed. Build output,
  the growing corpus, the inputs libFuzzer writes and each run's log go under the target directory, `target/fuzz/`,
  build output's place, with `examples/` and `std/` read as seed corpora (since 2026-12-23
  not by the targets that read a seed, since 2026-12-24 `examples/` alone by `language_server`); no corpus is committed. A finding's line names
  libFuzzer's or the sanitizer's summary, the panic's place and message, the input and its replay, `cargo-fuzz-nightly
  run --target-dir target/fuzz/build [--features <list>] <target> <input>`. cargo-fuzz passes its own
  `-artifact_prefix=fuzz/artifacts/<target>/` before ours and creates that directory; ours wins, so `fuzz-smoke` removes
  it, and `fuzz/artifacts/`, after each run while empty, and `.gitignore` covers what a by-hand run writes there.
  Rejected: `rustc +nightly-2026-12-19` and `cargo +nightly-2026-12-19` (the devenv has no rustup), a
  `rust-toolchain.toml` in `fuzz/` (cargo-fuzz runs from the root, whose toolchain file wins), corpora under `fuzz/`
  (generated files in the source tree), libFuzzer's 1200 s default hang limit (a hang would outlast the smoke run).

- 2026-12-22, the reducer, decided by the agent under the principles of COMPILER_SPEC, Fuzzing, R-166 and R-339: a
  reduced case keeps a candidate only while the caller's predicate still sees the failure and only when it comes earlier
  in shortlex order, shorter first, then lower element by element, so every pass ends and one input gives one result.
  The sequence pass deletes chunks of the largest power of two the sequence holds, halving down to single choices, then
  lowers each choice to 0, else to a lower failing value a binary search between 0 and it finds, the lowest when failing
  is monotone in that choice, to a fixpoint; the tree pass tries the edits a proposer over the parser's tree gives, each
  a byte span and its replacement, and starts a new proposal after each kept edit. Both passes share one budget of
  replays, 10k by default as R-339's, and the smallest failing case found is the result when it runs out. A case is
  written as `tests/regressions/<seed>.nl` and its expected output `<seed>.expected` beside it, as an example's
  `main.expected`, the seed in decimal as `-compiler_seed` prints it, the expected output first and the program last, so
  a failed write leaves no program without its golden. Rejected: chunks of half the length, halved rounding down (a
  sequence of paired choices, six long, gets sizes 3 and 1 and never deletes a whole pair), R-339's 10 s clause beside
  its 10k reruns (a wall bound makes one input's result depend on the machine and its load, against the one result per
  input above; a caller short of time passes a smaller `replays_max`).

- 2026-12-22, week 4's `std`, decided by the agent under the principles of R-031, R-044, R-116, R-247, R-258, R-269 and
  R-401 and the Plan's P1a operator list: `std/core.nl` declares as intrinsics `+ - *` and `== != < <= > >=` on every
  integer scalar, `u8` to `u128` and `s8` to `s128`, `/ % & ^ |` on the unsigned ones, `==` and `!=` on `b8`, and
  `T.(_)` from each integer type that widens into `T`, `<source>.convert.<target>`. Week 4's `std/core.nl` declares no
  shift; when and how the shifts land is a question in `TODO.md`. The wrapping operators and prefix `-` and `~` land at
  P2 with the rest of R-116. Each `compare_` intrinsic returns `b8`, R-030's boolean and the type of a comparison, and
  lowers as its opcode, whose result is `b1`, then the `b1` to `b8` widening of R-031, as COMPILER_SPEC's Intrinsics row
  now says. Every operator declaration states its group with `@precedence`, since declarations have no order, R-198, and
  the one-group check then compares equal marks. `PRECEDENCE` is LANGUAGE_SPEC's literal of R-269 whole: `range`,
  `compare` and `equal` are `.none`, so neither `a..b..c` nor a comparison chains, and every other group takes the
  default `.left`. `std/core` imports `std/meta` for the `meta.precedence_groups` its `PRECEDENCE` item names; the
  syntax pass reads that literal, which counts the import as used, R-124, and nothing evaluates it, so the checker
  neither resolves nor types this one item's value, as COMPILER_SPEC's `precedence` row now says, and `std/meta.nl`
  opens with its scope line alone until `meta.element` joins at P1a. `std/io.nl` imports `write` as
  `@c_import(.{ library = "c" })`, R-057's own form for the C library, and `print_line`, the temporary
  `print_line_function` until P5 as the Plan orders, writes `text.start` and `text.count`, then `"\n"`. Week 4 has no
  branch, so it drops each `s64` result: E1's exits, 141 on a broken pipe and 74 on another write failure, and a retry
  after a short write are not reached yet, and when they land is a question in `TODO.md`. Rejected: one `@precedence`
  per symbol (which overload is first has no meaning), a declaration of `meta.precedence_groups` (the item is never
  evaluated, and P1a's `meta.element` is the one `meta` primitive before P5), compare intrinsics returning `b1` (a
  comparison would then not be R-030's boolean). `std/` joins the marker scan of Development, since its files are
  sources the compiler ships and reads, held to the rule of the compiler's own.

- 2026-12-22, week 4's nya IR, code generation and link, decided by the agent under the principles of COMPILER_SPEC, nya
  IR, Code generation and Data-oriented layout, R-106, R-315, R-347 and R-348: a module holds one `Symbols` table, each
  symbol a kind, `function`, `c_function` or `text`, and its bytes, so a function's `call`, a relocation and a string's
  text name a `u32` symbol and the `function_code` hash reads the symbol's bytes, never its index. A function,
  `IrFunction`, is flat arrays: blocks, 16-byte instructions `{opcode u16, type word u32, two operand words}`, an
  `extra` word array holding operand lists, block-argument types, constants and layouts, and its layouts, each `{size,
  align, fields}`; a type word is a scalar class or a layout index, a value an instruction index or, its top bit set, a
  block argument. A constant is `[byte count, relocation count, little-endian words, (offset, symbol) pairs]`; a
  relocation names a string's text or a C function, a nya function's address waiting for function values. An aggregate
  value is the address of its bytes: a constant of a layout is a private read-only global, a `*_overflow` result a stack
  slot, and `field` takes the place's layout and gives its field's address, which `load` reads. The context pointer is
  not in the IR: codegen adds it as every nya function's first parameter and passes it at every `call`, R-315, so the
  interpreter and the lowering share one IR. Until P1a a function is one block, which the verifier reports as `a
  function is one block until P1a brings jump and branch`. An aggregate argument passes as the address of its bytes, its
  parameter an LLVM `ptr`, as hello's `io.print_line(String)` needs, and a call's aggregate argument agrees with its
  parameter by layout contents, size, alignment and fields, so a `ptr` or another layout is refused where the definition
  takes an aggregate; an aggregate result is the address of its bytes too, codegen giving the callee a second hidden
  `ptr` after the context, the caller's stack slot, which `return` fills field by field, and the slot the call's value,
  a result agreeing with its definition by layout contents as an argument does. A `call_c` takes scalars, an
  aggregate C argument reported as needing R-303's classification, P8. `b1` is no parameter, result or argument of any
  call, since LLVM holds it only in branches, R-294. `and`, `or`, `xor` and `not` take integers and `b1`, as the table's
  row says, `b8` reaching them through `convert`. A module's name is letters, digits, `_` and `-`; a C function's symbol
  is no nya function's, since codegen keys both by their bytes; no function's or C function's symbol starts with
  `llvm.`, which LLVM keeps for the intrinsics codegen declares itself; and in a module with an entry no function's
  symbol is `main`, which the emitted C `main` takes. Every trap is `llvm.trap` then `unreachable` in its own block, the
  trap's kind recorded in the opcode table for the crash handler that lands with R-158; exact `add`, `sub` and `mul`
  check through the overflow intrinsics, `div` and `rem` zero and the minimum by minus one, shifts a count at or past
  the width, `convert` a value the target does not hold, to `b8` any value but 0 and 1, R-329. `load`'s row lists the
  table's `tag` and `uninitialized` traps, which week 4's codegen never raises, its loads never `validated` and no
  `local` existing before P1a. A C import is called with the call site's type, its declaration and its arguments'
  widening since 2026-12-23 in the backend's review fixes below. Text is emitted once per distinct byte string with one
  zero byte after its count, R-106. A file module over 100 functions splits into parts `<name>.<k>` in symbol order,
  each a job, so the object set does not depend on the thread count, and the `.` keeps a part's name off every module's;
  `k` is zero-padded to the digits of the last part's index, so the names sort in part order, the order the link takes
  them. Each module is verified and sorted by symbol bytes once, one job of `jobs::map` per module, and its parts share
  that order, which splits the module and finds a callee's definition by binary search; a module the verifier rejects is
  one error in place of its parts. Codegen verifies the module it is handed in every build, release included, beside
  R-347's verifier after each lowering in debug and fuzz builds: codegen's paths are total only over verified IR, and
  LLVM aborts the process on a module it rejects instead of returning an error, so an unverified module in a release
  build would crash `nya` where it must give a diagnostic; the check is one linear pass, small beside LLVM's `-O0` work.
  Codegen runs at `-O0`, PIC, for the `generic` CPU of a triple's architecture, which the facade takes from the triple
  alone, so an object is the same on every machine of the triple: FastISel on `x86_64`, `aarch64` and `wasm64`,
  SelectionDAG on `riscv64`, GlobalISel off on all, and `riscv64` RV64GC, `+m,+a,+f,+d,+c` with the `lp64d` ABI on the
  TargetMachine and as the module flag `target-abi`; a triple of another architecture is refused naming R-012. inkwell
  has neither instruction selection switch, so the facade's one step outside it is `llvm_sys`'s
  `LLVMSetTargetMachineFastISel` and `LLVMSetTargetMachineGlobalISel` on the TargetMachine inkwell made, the one call
  path otherwise kept. `link.rs` writes each object to the object directory by its module name, passes them to `cc`
  sorted by name and removes the output when the link fails; two objects of one name are refused before any write, a
  path that is not UTF-8 is a write error rather than a lossy argument, and a spawn refused or failed is a `LinkError`
  naming `cc`, its diagnostic code coming with the `nya build` that reports it. Until the harness's `Faults` gains write
  and process faults, the link's simulation test injects them itself: a seeded write fault over the simulated files and
  a scripted linker that is refused, exits 1, is ended by a signal or succeeds, each met under every seed. Hello's IR is
  built by hand in `crates/fuzz/src/generate_ir.rs` beside a seeded generator of valid IR over week 4's rows, its
  parameters, arguments, places and results scalars, `String` and the `_overflow` tuples, behind the fuzz crate's
  `backend` feature: the backend's input without the frontend, which the backend's tests, the bench input
  `inputs::codegen`, hello's IR and 8 generated modules of 16 functions linked on the simulated platform, and the
  `codegen` fuzz target share. The code generation row is fuzzed by `codegen`, a row COMPILER_SPEC, Fuzzing, gains: the
  input's first 8 bytes seed the generator and the ninth gives the function count, and the IR verifier, LLVM's verifier
  and code generation must accept the module, the table's 20th target; `check` reaches the same code once it lowers,
  under its own row, and `-compiler_dump codegen` joins `check`'s dump stages then, printing `Module::items`. The
  `codegen` row's first budget, 183924500 instructions, is its count under the devenv's toolchain and LLVM, the first
  count a new row takes, as Development has it; before the devenv the same bench counted 160575339 against the machine's
  LLVM. Rejected: a per-node value tree (no flat arrays), the context as an explicit IR parameter (every lowering and
  interpreter would repeat it), interning text by index (a hash reading indices changes when an unrelated literal is
  added).

- 2026-12-22, the base std, by the designer: the first set of `std` modules is the platform layer, `std/platform`,
  R-308, and `std/process`; files, `std/file`; memory, `std/arena` and `std/slice`; the network, `std/net`; the clock,
  `std/clock` and `std/time`; strings, `std/text`; dynamic data structures, `std/list`, `std/map` and `std/set`; the
  prelude, `std/core`; math, `std/math`; a simple command line parser, `std/cli`, R-178; and random numbers,
  `std/random` and `std/entropy`. The base std of The standard library names each module's requirements and phase.
  `std/set`, which had no phase, lands at P7 with `std/map`, both over `Hashable`, R-226, at P6. Command lines, R-178,
  stay at P7, the earliest phase where all they need stands, so the decision reverses nothing: tags, R-175,
  `meta.fields`, R-247, `meta.scope_make`, R-243, `context.environment`, R-200, and `f"..."`, R-209, at P5; `Result` for
  `cli.parse_from` and a union of structs for subcommands, R-035, R-211, R-258, at P6; a field filled from text by its
  type's `parse`, R-234, the exit of `cli.parse` through `context.processes`, R-224, and the gate's `testing.main`,
  R-259, at P7, the runner K19 kept from P5. Observations, nothing moved: R-178 could land at P6 only with the scalars'
  `parse` of R-234 and the process exit of R-224 moved there; R-178 at P7 already uses the `exit_code` of R-242, at P10,
  the quiet 141 on a broken pipe of R-317, at P8, and names a field in `cli.given(&options, .field)` as `meta.Field` of
  R-171 does, over R-170 at P10, so those parts land ahead of their requirements' phases, as P0's paragraph lands
  `main`'s `Result` forms at P6; `std/net` has no requirement of its own and its sockets wait for P9, though
  `context.network` is R-224's at P7, so its single-threaded part could land at P7 beside `std/file`; `std/platform`,
  R-308, needs P8's runners, R-287, and stays at P8. Rejected: command lines at P6 (R-234 and R-224 would move with
  them, which the decision did not ask).
- 2026-12-22, the golden document, by the designer: one document, `tests/golden/language.md`, holds every feature and
  use case of nya as a golden case, 2736 cases over LANGUAGE_SPEC's 32 sections in its order, and golden-tests the
  compiler. Its format: a `##` heading per section and a `###` heading per case, at most one plain sentence under it;
  a metadata line `<!-- case: <id> | requires: R-001, R-002 | phase: P1a | kind: run -->`, the id unique and snake
  case, the phase the latest Phases-table row among the requirements, the kind `run`, `check`, `error`, `build` or
  `command`; source blocks fenced `nya`, `nc` or `c` with `path=` under the project; one `expected` block with
  `command: nya <args>`, `exit:`, and sections `stdout:`, `stderr:` and `artifacts:` of `| ` lines and `diagnostics:`
  of `- <severity> [<code>] [<file>:<line>:<column>] [<message>]` lines. An empty section means no output, a section
  left out is not compared, and a diagnostic compares only the parts it names, its code only where the specs fix it.
  Its runner, `tests/golden.rs`, a target of the full tier since a run case spawns `NYA_BIN`, parses the document,
  failing on a malformed line by its number, and runs each case whose phase is at or before `TODO.md`'s: `run` as
  `$NYA_BIN run main.nl -format json` in `target/tmp/golden/<case>`, `check` and `error` as `nya check main.nl -format
  json`, `build` as its command line or `nya build main.nl` with `-format json`, and `command` as written, `-format
  json` added when it lists diagnostics, each through `cli::run` on the simulated platform with std from `NYA_STD`;
  under `-format json` stdout and stderr are the `output` events with nya's own standard error, and the diagnostics
  the `diagnostic` events. Cases of later phases are counted, never run. Each phase's gate requires every case of that
  phase to pass, Development; the test is listed under R-145, the golden runner, at P0. The clauses the cases found
  open are TODO.md's Questions. Rejected: one golden file per case (the document reads as the language's whole
  behaviour in one place, and one file keeps ids and order checked together), comparing nya's short rendering of
  diagnostics (its text is R-140's, not fixed per case), and running later phases' cases expected to fail (a gate
  would then need a failure list beside the document).

- 2026-12-22, P1a's gate for declarations, control and integer conversions, decided by the agent under the principles
  of the P1a row, the designer's `T.(x)` decision of the same day, R-044, R-198, R-210, R-221 and R-267. P1a's "R-044
  (integer `T.(_)`, rest)" is the run time half week 4 leaves: every pair of integer scalars that widens into `T`,
  R-031, converted by `T.(x)` in a native build, a signed source sign-extended and an unsigned one zero-extended, so
  each source's extreme value survives, with the result's type decided by `T.(_)` alone, and a pair crossing sign, wider
  bits or not, an error at the conversion; the distinct and declared conversions stay P2's rest. R-198 splits by the
  phase that lands what it orders: functions, constants and types in any order and across an import cycle at P1a;
  compile time code using what is declared below it at P3 with the interpreter, R-077; the header block and an
  expansion's cycle at P5 with R-256 and R-255; types another compile time function constructs at P10 with R-170. R-210
  splits the same way: `const` and `let` in the `:=` and `:` and `=` forms, the member form, file scopes, what a
  function sees and shadowing at P1a; the exception for overloads at P2 with R-186's parameters; the `:` form alone at
  P5 with R-256; the exception for `const _` at P6 with R-064; what enforces the names' case is a question in
  `TODO.md`. R-221 splits by the phase that lands each bracket: `<` and `>` never bracketing at P1a, whose parser
  reaches no capture list, index or type postfix; indexing and the type postfixes `T[N]`, `T[_]` and `T[]` at P1b,
  R-277, R-278; the rest but `asm`, captures `fn[captures](parameters)`, the space before a capture list's `[`, R-270,
  and `()` on `struct`, `union`, `distinct` and `defer`, at P5, R-051, R-053, R-066, R-056; `asm`'s operand list at
  P8, R-241. P1a's R-267 program leaves nested loops through a labelled block, R-284; how a core `loop` itself takes a
  label, which `continue name;` needs, is a question in `TODO.md`. Phases. Rejected: R-044's rest as nothing for
  integers (no gate before P1a runs a widened value), and R-198, R-210 and R-221 whole at P1a (their other clauses
  need the forms of later phases).

- 2026-12-22, P1a's shares of R-030, R-113 and R-121 and a trap's column, decided by the agent under the principles
  of Development, a gate checking exactly the clauses its phase closes, and of R-121 and R-140: P1a closes R-030 but
  the 128-bit scalars, `and`, `or`, `not`, `Equatable`, `Hashable` and the `b8` vectors, since each needs a feature of
  a later phase; `and`, `or` and `not` close with R-101 at P1b, the 128-bit scalars and the `b8` vectors with R-199 and
  R-045 at P3, `Equatable` and `Hashable` by value with the shapes, R-223 and R-237, at P6. P1a closes R-113 but
  indexed elements, which close with arrays and R-278 at P1b. P1a's part of R-121 is the run time `overflow`,
  `division` and `shift` checks, each check site with its own trap, and the default handler's line and status 101;
  `assert`, `meta.check`, the other kinds and the handler's API stay with the rows that name R-121 later. The column
  of `trap: <kind> at path:line:column` is the byte column from 1, as R-140 counts it, of the operator token whose
  check failed, `+` in `left + right`, since two checks of one expression can share their expression's start but
  never their operator; the path is the one the file's diagnostics name, the command line's for the main file.
  Phases, P1a, P1b, P3 and P6.
  Rejected: closing R-030 whole at P1a (its gate could never pass before P6), the expression's start as the column
  (`(a + b) + c` would give two sites one column), leaving the parts unnamed (no reviewer could check a gate against
  them).

- 2026-12-22, P1a's part of R-140 and the fixes of `5.` and `.5`, decided by the agent under the principles of R-140,
  R-141 and R-262: P1a's part of R-140 is the diagnostic model and its forms, a severity, a code, a message, a labelled
  primary span and labelled secondary spans in any file, notes and help, rendered in the human, short and JSON forms
  with every span's byte range, lines, columns and text, in colour on a terminal and plain otherwise, for every
  diagnostic P1a gives; candidate lists, `source` beyond `compiler`, the vendored prefix and its 1 KiB cap and the
  10k-in-10-ms budget stay P2's rest, and `nya explain`'s texts P7's. The fix of `5.` writes `5.0` and that of `.5`
  writes `0.5`, adding the one missing digit `0` R-262's float form asks for, so the fix keeps the literal's value as
  `0755`'s `0o755` does. Rejected: leaving P1a's part unstated (its gate could not be checked against its row), fixing
  `5.` to `5` (an integer literal, where the author wrote a float).

- 2026-12-22, P1a's gate over scope names and the short form, decided by the agent under the principles of R-140, R-336
  and Development's gate tests: two files of one directory stating one name are one error spanned at both stated names,
  one span primary and the other secondary, R-021, so the reader sees both files; a secondary span renders under
  `-format short` as one line after its diagnostic's, `    file:line:column: note: label`, R-336; and R-238's stated
  name is any name, by convention the file's, as the 2026-12-19 entry on the scope line decided, where R-238 still read
  as if it had to be the file's. P0's gate test `r337_declared_commands_exit_2_until_their_phase` drops `format` from
  the commands that have not landed, since P1a lands it, R-004, and reads P1a's list of the commands landing after it,
  each with a line that parses, so one list serves both gates. Rejected: one error per file (R-021 calls the pair one
  error), a note line without its location (a reader could not reach the other file), and retiring that P0 test (its
  other commands still hold R-337's `not supported yet` clause).

- 2026-12-22, the P1a harness column's gate tests, decided by the agent, under the principles of R-346, R-013 and
  Development's gate-test rules: the generator's typed model and C twin are `fuzz::model::first_light_case(seed)`, a
  `ModelCase` of the nya source, a C17 twin that clang builds alone, and the model's `ExpectedRun`, its standard output
  and trap kind; a trap is R-121's status 101, the build's first line of standard error `trap: <kind> at ` and the
  twin's `trap: <kind>`. The value model's set rate is `fuzz::model::trap_per_mille()`, the programs per thousand the
  model plants a trap in, 1 to 499, and the gate holds the trapping share of its seeds within four standard deviations
  of it, at least one trapping over the full 10k. The oracle reads no checker: `crates/fuzz/src/generate.rs`, `model.rs`
  and their submodules name no `frontend`, `backend` or `cli` item nor the sibling `differential` and `targets` modules,
  and their `crate::` and `super::` paths reach only each other, which `tests/fuzz/model.rs` checks, so what builds a
  program lives apart, in `crates/fuzz/src/differential.rs`: `object_build` compiles a nya file to a host object whose C
  `main` is the entry, with a `PlantedBug` lowered in on request, and the harness links it with clang through the same
  file's `clang_link`, the clang held to the pinned release by `clang_version_check`. A planted bug counts as found only
  on a seed where the unplanted object agrees with the model. A single-file program links no C source, R-013, so
  `tests/c_abi/` links nya's object with clang-built callees itself, beside a clang-built C caller making the same
  calls; "both ways" is each argument into C and each result back from it, passed on into C, since `@c_export`, R-058,
  is P8's. The parser differential is the `parse_differential` target over generated and mutated source, listed for
  R-007; the corpus generator's gate is `nya develop corpus` writing exactly `-lines` lines of P1a's core that check,
  listed for R-001, whose table names `develop`. Rejected: a hidden `nya build` flag linking a C object or planting a
  bug (a change to the command table for a test's sake), the planted bugs as cargo features of the compiler (a second
  build of `nya` per bug).

- 2026-12-22, P1a's gate tests of the `nya` executable and the `cli` target's tier, decided by the agent under the
  principles of Development, a target's tier read from `[package.metadata.ci] full` and every target holding a test
  that spawns `NYA_BIN` being of the full tier, and of Layout, one part per source file: P1a's gate runs built programs
  and `nya` itself through `NYA_BIN` from `tests/cli/`, so `cli` joins the full tier, its in-process tests of
  `cli::run`, P0's among them, running in `./ci full` only from this change; the tests of `crates/cli/src/main.rs`, the
  executable, are the part `tests/cli/executable.rs`, since `main.rs` is the target's root and a listed test names a
  part. Rejected: a second target for the tests that spawn `NYA_BIN` (a target the layout does not name, splitting one
  crate's tests over two), the tests in `tests/cli/main.rs` (`./ci` reads a listed test as `<part>::<function>`).
- 2026-12-22, the shifts, by the designer: R-116's `<< >>`, `<<=` and `>>=` land at P5, which brings generics, since
  their right operand is any `$U: Unsigned` and never joins the left; P2 takes the rest of R-116, and its shift tests
  are listed at P5. Rejected: P1a declaring one-type shifts until P5 (a typing R-116 does not have).

- 2026-12-22, P2's diagnostics gate, decided by the agent under the principles of R-140, R-145, R-380 and
  COMPILER_SPEC's fault table: a golden whose code needs a failing read, N0002, has `<code>.read_fails` beside its
  `.nl`, one path a line, and P2's golden runners of `tests/diagnostics.rs`, which check each golden on a platform
  holding the toolchain's `std/`, read those paths through the harness's `FailingReads`, so each read gives `EIO` and
  every other reads from the fault-free simulated file system, P0's runner left as frozen; `FailingReads` holds a
  path's failure, `EIO` or a short read of half its bytes, for any test that needs one path to fail. A candidate of
  R-140 is one line, the name as the reader would write it at the use, its scope's binding in front, then `: ` and its
  type in source syntax, `report.shout: fn(text: String) -> u32`, which pastes as a declaration's head. R-309's pass
  rate budget is `[diagnostics.mutation] pass_rate_min` in `benches/budgets.toml`, and the suite logs both rates, in
  basis points, as `diagnostics.mutation_rates` on every run. Two names equally close to a misspelt one give a
  `suggested` edit each and no `certain` one, since the fix is not certain. `./ci` runs `$NYA_BIN check +strict` over
  `examples/` and `std/`, the repository's nya sources, as a step whose failure counts, R-144. The language server
  answers `textDocument/codeAction` from its own diagnostics of the range, whatever the client's `context.diagnostics`
  holds, one action an edit, every `certain` one before the `suggested` ones, R-141. The renderer's clause of 10k
  diagnostics under 10 ms holds for the coloured form, `render_terminal`, the costlier of the two, and is the `render`
  input of `benches/inputs.rs` beside its wall-time test. Rejected: a fault marker inside the golden's source (it
  would change the rendered source the golden holds), a hard-coded rate in the test (R-309 tracks it in
  `benches/budgets.toml`).
- 2026-12-22, `nya fix` at P2, decided by the agent under the principles of R-141 and Plan's Phases table: P2's row
  closes R-141 whole, whose last clause is "`nya fix` applies them", and the week-1 CLI entry above gives `fix` P2, so
  the Plan line that put `nya fix` in P7 beside `nya explain`'s long texts is read as the slip and now says P2;
  `nya explain`'s texts stay in P7. Rejected: `nya fix` at P7, which would narrow P2's R-141 to "but `nya fix`", a
  change of the Phases table.

- 2026-12-22, P2's query-counter gate, decided by the agent under the principles of R-381, R-003 and COMPILER_SPEC,
  Deterministic simulation with seeds and faults: a body edit executes its file's per-file queries, `file_parse`,
  `file_summary` and `file_diagnostics`, once each, since the file's bytes changed and `file_diagnostics(file)` reads
  the edited body's `body_check`, whose result changes, to add each declaration's start; it executes every
  `declaration_syntax` of the file, its body's `signature_syntax`, `expression_fold` and `body_check` once each, and
  every other query of COMPILER_SPEC's query table, `call_graph`, `tagged`, `build_loop`, `macro_code` and
  `shader_code` among them, never. R-381's text names the queries a body edit bounds, `body_check` once and
  `declaration_signature` never, and the edit path asks no whole-program query; the per-file counts follow from the
  query table and change neither. `cli::language_server` on a simulated platform schedules its jobs on the
  `SimulatedExecutor` of the platform's seed, as `cli::run` does, so a session seed varies its schedule and replays;
  the server and the scripted client stay two threads of the transport, the client sending each message only once the
  answer before it arrived. Rejected: leaving `file_diagnostics` out of the count (a server that publishes an edit's
  diagnostics must re-execute it), counting only the queries R-381 names (a whole-program query on the edit path would
  pass).

- 2026-12-22, P2's gate surfaces, decided by the agent under the principles of COMPILER_SPEC, LSP and the tool surface
  (one table generating every query surface), Tracing (query execution counts are counters), and R-014, R-081, R-381:
  the server's custom requests generated from `crates/cli/src/queries.rs` are named `nya/<query>`, their params an
  object whose fields are the query's flags by name with the values the command line takes, `nya/type`'s
  `{ "at": "<file:line:column>" }`, and their result the answer `nya query <query> -format json` prints before its
  summary, without its `event` field; `nya/compiler-stats` and `nya query compiler-stats` carry each tracked query's
  counters as `queries.<name>.executions` and `queries.<name>.hits`, an execution being a span the query's probe
  opened, so a memo hit adds only to `hits`; after `didOpen` and after every `didChange` the server publishes the
  diagnostics of every open document once the revision's checks, `function_code` among them as in `nya check`, have
  finished, each publish carrying its document's version, so a client knows when a revision is settled. R-014's
  frontend is held by the stage rows `lex`, `parse`, `load` and `summary`, the last `summary.rs`'s declarations and
  signatures, and the body check by the `check` row, each row's bench input the 1M-line `nya develop corpus` at P1b's
  mix, its count gated by `cargo xtask bench --check`; the trace's span sums under `nya check` are the
  reference-machine wall clauses alone. `[mutants.frontend]` names the sources it mutates in `files`, and
  `[diagnostics]` holds R-309's `one_mutation_pass_rate` budget and its tracked `rename_candidate_rate`. Rejected:
  hover markup as the type a server reports (its format is no query's answer), differencing the counters of whole
  replayed scripts (an edit queued behind a running check cancels it, and the re-execution counts twice).

- 2026-12-22, P2's gate commit, decided by the agent under the principles of the Plan (a clause lands with the
  requirement it needs, as P0's paragraph lands `main`'s `Result` forms at P6), COMPILER_SPEC, Fuzzing (every target a
  row) and LSP and the tool surface (one entry per command): R-031's float clauses, R-261's float folds and R-282's
  float operand sets land at P3 with R-043, which brings `f32` and `f64` "with the rules of R-030 and R-031"; R-279's
  "a conversion applies only where its `requires` holds" lands at P5 with R-082's `requires` over compile time
  parameters, and its part-by-part tuple conversion at P6 with R-213's tuples; R-313's function literal without
  parameter types lands at P6 with R-219, which P6's exit already names; R-033's "a distinct is how a scope gives a type
  it did not declare a shape membership, R-222" lands at P5 with R-154's `requires`, the first place membership is
  seen; R-081's `nya check` against the replayed session and R-198's cycle diagnostic under schedule seeds, which P2's
  harness and exit columns name, join P2's requirements. The fuzz target `implicit_relations` holds R-279's and R-401's
  laws over generated type pairs and returns its verdict, `ImplicitLaws`, which the gate asserts per seed; `overload`
  returns an `OverloadVerdict`, both resolvers' `Resolution` and the shapes the case generated, panicking when they
  disagree, and `overload_compare` passes the two-pass result through a hook so a test plants a disagreement, one API
  for both of P2's `overload` tests. `nya lsp`'s entry stays `cli::language_server`, under the driver's row, until
  `crates/lsp` lands with its stage row, TODO.md, Questions. R-270's fold dump is the `fold` stage's
  `-compiler_dump fold`, one `dump` event per item with spans in R-336's form, R-378. A test reading `./ci` names the
  step by its `check +strict` command, so the fast tier names no spawned binary. Rejected: listing those clauses at P2
  (they cannot pass there), two `Resolution` types for one target, a second lsp entry point beside the command's.

- 2026-12-22, the vector shifts, decided by the agent under the principles of the designer's answer of the same day that
  the shifts land at P5, R-116: R-045's vector shifts land with them, their count a `$U: Unsigned` too, so P3 closes
  R-045 but the shifts; Phases.

- 2026-12-22, where the errors the requirements place stand, decided by the agent under the principles of R-143, errors
  point at the code the reader wrote, R-140's rendered example, whose location is the first byte of the underlined span,
  and R-309, the primary span overlapping the mutated bytes: a build option changed after the first `build.messages` at
  that call, an `add_scope` over a written path and a request writing a source at their calls, R-260; an import's errors
  at the importing file's code, a later binding of one name over the earlier, R-143; a missing `;` at the byte after its
  statement, the scope line excepted, R-141, and `N0001` at the file's first token that is not a comment, R-145, as week
  1's check judges it; a predicate on a literal at the literal, on an untyped constant at its use, on a written field
  default at the default and on `meta.zero` or `meta.default` at that call, R-154; a decided `requires` entry at the
  construct that checks it and a clause syntax error at what is wrong, R-240; a `$` member met by a plain requirement at
  the call, R-373, and a body checked per instance at the failing code, R-084; an assembler error at the bytes LLVM
  reports, R-241; a default in a function type at its `=`, R-256; an unresolved attachment at the member name and an
  unfit receiver at the receiver, R-185; a splice in a function returning no `meta.Code` at its `$`, R-251; an
  overloaded literal function at the literal's name, R-195; a broken doc link inside its brackets, R-168; a compile time
  `assert` at its statement, a run time one at its keyword and a call's own checks at its callee, R-121; a signature
  reading a tagged set at the expression that reads it, R-175; a body constant reading a run-time local at the name
  read, R-210; a `mut` capture of a `let` at the captured name, R-066. Where an error no requirement places starts, and
  the site of every other trap, stay questions in `TODO.md`. Rejected: the start of the statement for each of these (it
  moves the location away from the token a one-mutation case changes).

- 2026-12-22, one cause, one diagnostic, decided by the agent under the principles of R-142 and R-309: a duplicate
  stated name that is also `std/check`'s mismatch is one error, R-021; a definition no header line matches is not
  reported again as a missing definition, R-256; an import that is the closest candidate of a misspelt name counts as
  used, so the misspelt only use gives one error, R-124; a shader step breaking several rules is one error naming the
  first, R-091; a written field default the predicate rejects adds nothing at `meta.default`, R-154. Rejected: the
  second diagnostic in each (a one-mutation case then fails R-309's exactly one).

- 2026-12-22, files, imports and names, decided by the agent under the principles of R-306's purpose, that a repository
  building on Linux builds from a Windows clone, of R-246 and of R-238: a reserved name compares the part before a
  name's first `.`, directories included, and the loader refuses it whether or not an import reaches it, R-306; an
  import used only for its scope's `@check` functions counts as used, R-124; a file names an imported precedence group
  through the binding of its declaring scope, R-269; a `scope { ... }` in place is named after the constant that binds
  it, R-160; marks of `std/gpu` resolve as names, through any import, R-092.

- 2026-12-22, statements, bindings and blocks, decided by the agent under the principles of one canonical way to write
  each thing, R-210's visibility rule and R-213's empty product: a `;` after a statement ending in a block is a parse
  error the certain fix deletes, R-027; a `mut` capture of a local not declared `let mut` is an error, R-066, as `&mut`
  of it is, R-113; a parameter is bound in its body's block, a function declared in a body may reuse the body's local
  names but not its constants', and a body constant reads only constants and compile time parameters, R-210; a hole ends
  at the `}` that balances its `{`, R-281; an `asm` block without `out` operands is `void`, R-241. Rejected: an empty
  statement (a second way to write nothing).

- 2026-12-22, constants and compile time, decided by the agent under the principles of R-121, which decides a check that
  reads only constants and compile time parameters while compiling, and of R-261, which folds as Go's constants do: a
  call is constant by that same rule, so `or`'s warning knows a constant default, R-034; an untyped `>>` floors over
  infinite two's complement, R-261; the call written in source is expansion depth 1, so 64 expansions pass, R-274; a
  constant a predicated type inherits is checked at its use, and the type still declares, R-154.

- 2026-12-22, types, shapes and reflection, decided by the agent under the principles of R-044 and R-375's second
  instances, R-192's operators existing only where declared, R-330's niche, the stable symbols of R-025 and the
  declaration order of R-260, R-037 and R-330: `Ordered.total(f32)` is `pub distinct`, R-223; a requirement names a
  shape of another scope through its binding, R-084; `meta.type_info(T).name` is the stable symbol, R-225; the empty
  `flags` set prints `.{}` and `~` complements within the enum's values, R-204; `std/index` declares no other operator,
  R-379; a type whose `@niche` is its zero bytes, `Handle(T)` among them, has no zero, R-117, R-266; `meta.fields` lists
  fields and `meta.tagged` entries in declaration order, R-072, R-175.

- 2026-12-22, formatting, decided by the agent under the principles of one form per value and R-262's literal spellings
  and rounding: every value R-209's debug form does not name prints as a plain hole does, a struct's `b8` field as
  `true`; `x` writes uppercase digits with no prefix; `.precision` rounds the exact binary value, a tie to even, R-209.

- 2026-12-22, a variable's clause, decided by the agent under the principles of R-240, a clause states what must hold
  and is checked where the value changes: a variable's clause is checked on its initializer too, as a struct's is when
  it is built. Rejected: checking only assignments (a variable then holds a value breaking its clause until its first
  write).

- 2026-12-22, `std`'s functions the requirements imply, decided by the agent under the principles of R-063 and R-117's
  options with defaults and least authority, R-121's checks, C++20's memory model, R-188's one push family, R-197's one
  program for every mode and R-107's one text type: `sim.platform` defaults to an empty disk and no fault, R-264;
  `slice.split_at_mut` returns two writing slices and traps `bounds` past the count, R-235; a relaxed fence is legal and
  orders nothing, R-333; `push_uninitialized` returns what `push_slice` returns, R-328; the arena consumers take
  `memory: *mut arena.Arena` and fail with `arena.OutOfMemory`, R-217; `meta.uses` takes a `meta.Declaration` and yields
  records with a `.span`, R-245; `hot.safe_point()` exists in every mode, R-135; SPIR-V words are little-endian,
  `gpu.hlsl` and `gpu.wgsl` return a `String`, `gpu.dxil` a `Slice(*u8)`, and each translation runs for every target,
  R-093, R-094; a value its field's `parse` rejects and a first word naming no subcommand are usage errors, the
  subcommand chosen by its first word, R-178; startup functions of one module run in source order, R-206; the main
  thread gets its guard page and alternate stack before `main`, R-316, and a frame larger than the guard traps `stack`,
  R-305; the not-a-place message quotes the source and the declared type, R-193; a `let` array passed where the writing
  overload is picked gives R-278's one error.

- 2026-12-22, grants and the standard streams, decided by the agent under the principles of R-130, a module's grants are
  its effects with least authority by default, and R-057, every `@c_import` an effect a grant names: `std/terminal`
  carries standard input, output and error, so `std/io`'s callers reach it; a module reaching an ungranted C library or
  calling an effect table of a platform module its grant does not name is an error, each table paired with the module
  R-130's list gives it.

- 2026-12-22, tests, benchmarks and the command, decided by the agent under the principles of R-337's five exit codes,
  R-321's failing checks, R-175's tag checks and R-001's stable symbols: a warning under `nya check +strict` exits 1,
  R-337; a `sim.run` recording a failure fails its `#test`, R-339; `#test` and `#bench` of the wrong signature are tag
  check errors, R-009, R-167; a bench with no previous run compares nothing and passes, R-167; an entry narrows only a
  comparison of a drawn value with a bound, R-371; the unbounded-loop warning reaches every program, R-067; R-338's
  `-only` example names the full stable symbol; `query` lands at P2 for the kinds P2 closes, as Phases has it, in the
  week-1 CLI entry; `tests/shaders.rs` holds the GPU trap test, R-091, and a backend test of R-241 finds the block
  inlined, the parts a golden case cannot observe.

- 2026-12-22, P1b's gate clauses of R-268 and R-271 and the expansions dump, decided by the agent under the principles
  of Development's gate tests (a gate tests what its phase compiles) and R-378's dump per stage: `?` and `!` in a block
  operand need R-258's `?`, `!` and `Result`, which P2 leaves out and P6's `R-258 (rest)` brings, so that clause moves
  from P1b's row to P6's as `R-268 (`?` and `!` in a block operand)`; a `defer` in a block operand and a `break` through
  a template's `defer` need R-056, P3, and the warning on a lazy operand spliced twice needs `std/check`, R-246, P5, so
  those clauses move to P5's, the first phase where every form they need exists, as `R-268 (rest but ...)` and `R-271
  (rest)`; no clause is dropped.
  The expander's dump is `-compiler_dump expansions`, one `dump` event per expanded token with `text`, `origin`, `path`,
  `line`, `column` and, for a template's token, `expansion`, the fields R-273 names, as the lexer's is `-compiler_dump
  tokens`, over the uses in the files the command names, as the lexer's dump covers those files' tokens, so `std`'s own
  expansions stay out of a program's dump; its counters `expand.expansions`, `expand.copies` and `expand.copy_hits` are
  R-378's items and cache hits for R-271's interning. An expansion is a use: two uses that share one interned copy,
  R-271, still get two ids, since R-273's id names the use an error, a trace or a debugger step goes back to, and
  sharing is the checker's saving, not the language's. Rejected: testing those clauses at P1b through forms P1b does not
  compile (the tests could only fail on the missing form, never on the clause), moving the `defer` clauses to P3 alone
  (P5 also holds the `std/check` warning, so one later row covers R-271's rest), and moving `?` and `!` to P5 (P5 still
  lacks P6's `Result`, so a P5 test could only fail on the missing operator).

- 2026-12-22, P1b's gate for R-230 and R-276 and the `expand` dump, decided by the agent under the principles of
  Development's gate rules, a gate test checking only what its phase can reach, and R-378: R-230's clause that a tuple
  binding labels nothing needs tuples and tuple patterns, R-213, and R-276's clause that a guard is ignored by the
  coverage check needs R-046's coverage check, and both are P6's, so both clauses move to P6 and their tests are
  registered with phase P6; P1b's row reads R-230 (but `while let`'s label and the tuple binding) and R-276 (guards but
  the coverage check). The expansion stage dumps through `-compiler_dump expand`, one `dump` event per function body
  under `-format json`, its fields `function`, the function's stable symbol, R-025, and `text`, the body after every
  expansion as `nya format` prints it, R-004, so a gate test reads which core forms a template left. Rejected: holding
  the two clauses at P1b (no P1b compiler can pass them), checking "a `for` over a constant stays a run time loop" by
  output and time alone (an unrolled or folded loop prints the same), one event per expansion step (nested expansions
  would show each operand before its own expansion, and the question a test asks is what reaches the core).

- 2026-12-22, the part of R-185 that P1b closes, decided by the agent under the principles of the Plan's P1b
  paragraph, R-059, R-194, R-277 and R-278: P1b's `for` calls the `walk` and `next` that `std/core` attaches to
  `Range`, `RangeInclusive` and `Slice`, so P1b closes what that call needs and the rest of R-185 stays with P2's row.
  P1b's part: a function attaches to a type by its name, `const T.name := fn(...)`, and is called as `value.name(...)`
  and as `T.name(receiver, ...)`; the receiver is the first parameter, of type `T`, `*T` or `*mut T`; a call on a `*T`
  receiver takes `&` of the receiver itself, and one on `*mut T` takes `&mut` only from a `mut` local or a `*mut`; a
  receiver that is no place is materialized in a temporary to the end of the statement, as `(0..count).walk()` needs,
  and `&` written by hand takes only places; a type built by a type constructor takes the constructor's attachments,
  as `Slice(*Reading)` takes `Slice.walk`; the batch form attaches to `Slice`, and a call on a `Slice(*Entity)` finds
  only `Slice`'s attachments, never `Entity`'s; nothing attaches by accident, so a receiver call never finds a free
  function. An attachment written in a scope is seen in that scope; R-222's reach beyond it, by `pub` and by direct
  import, is P2's. The rest at P2: associated functions, `u16.parse(text)`; attached constants, `u32.maximum`;
  operands passing as receivers do, with R-192; the places with no address, R-239 at P6 and R-045 at P3, met where
  those land; the clash of a field and an attachment of one name; the struct-of-arrays receiver stays outside both, as
  P2's row says. No work moves: P2's `R-185 (rest but the struct-of-arrays receiver)` is the complement of this part.
  R-059's P1b part, `(ranges, slices)`, is the integer `Range` and `RangeInclusive` and `Slice`; the `for` over a
  `RangeInclusive(char)`, which needs R-108's `char` at P3, and over a user type attaching its own `walk` are R-059's
  rest at P3, its tests tagged so.

- 2026-12-22, assembling P1b's gate, decided by the agent under the principles of Development's gate tests (a gate tests
  what its phase compiles), R-067 and R-378: the clauses of R-277 that P1b cannot reach move to the first phase holding
  every form they need, so P1b's row reads `R-277 (but `T[]`, `T[_]`, the uninitialized trap, the index check under
  `checks = .off` and `_` as an index)`. `T[_]` takes its count from a list literal, which needs `Array`'s literal hook,
  R-280's hooks at P5, so it joins P5's `R-277`; an unwritten slot is reached through R-328's
  `memory.push_uninitialized`, whose arena's `create` gives a `Result` read with `!`, R-035 and R-036 at P6, and `checks
  = .off` is P6's R-121 table, so the uninitialized trap and the index check that survives `checks = .off` join P6's
  row; `values[_]` in a body is a hole, R-216 at P7, so `_` as an index joins P7's. No clause is dropped. The expansion
  stage has two dumps, named by the two entries above: `-compiler_dump expand`, each function body after every
  expansion, and `-compiler_dump expansions`, each expanded token with its origin, R-273; the stage's row in
  `benches/budgets.toml` names `expand`, and `expansions` is the second view of the same data. The template expansion
  differential of P1b's harness column is the fuzz target `expansion` of COMPILER_SPEC, Fuzzing, its body
  `fuzz::targets::expansion_compare`. A trap on a `limit` names the entry it passes, R-067, so R-268's test of the limit
  operand reads its trap at `iterations 3`, as R-067's tests read theirs. P1b's tests that build and run a program share
  `tests/frontend/check.rs`'s `program_run`, whose exit code is `nya run`'s, and the lowering's share
  `tests/backend/main.rs`'s `source_run`, in process as P1a's are, so neither tier spawns `$NYA_BIN`. P1b's harness
  column and exit criterion already hold the first port probe, so its requirements column names it too, `R-191 (the
  first probe)`, the rest staying at P11 and P12, and the probe's gate test is P1b's. Rejected: holding the four R-277
  clauses at P1b (their tests could only fail on the missing form, never on the clause).

- 2026-12-22, P3's illegal behaviour fixtures and the trap kind the reference mode reports, decided by the agent, under
  the principles of R-121, R-188, R-325, R-335 and R-349: an access outside its provenance, one past the end and a step
  across pushes included, or through a pointer whose target's lifetime ended, a block's local or an arena push after
  `reset`, traps under the reference mode with kind `memory`, the kind R-121 gives the AddressSanitizer finding of the
  same entry, so the two detectors R-325 names for it report one kind; a value outside its patterns, a `b8` of 2, a
  closed enum, a union tag and a `char` C wrote, traps with `tag` there as at its first read in every build, R-329;
  and an unwritten `push_uninitialized` slot traps with `uninitialized` in the interpreter and its reference mode,
  R-328. `tests/semantics/` holds one fixture per case in the form of the P3 harness column's entry, `probe` returning
  a `u32`, beside the four that entry names; a data race on a non-atomic location, R-333, gets its fixture at P9, which
  brings `std/thread` and R-314's scheduler. The emitted-module scan of R-325 reads, at `debug`, `dev` and `release`,
  each module the backend hands to LLVM's pass manager, before any pass runs, through `nya build -compiler_dump
  llvm`, the codegen stage's view P1a adds to COMPILER_SPEC, Code generation, one `dump` event per module with its
  LLVM IR as `text`; as R-348's scan, it skips intrinsic declarations, the `declare` lines naming `@llvm.`, and the
  flags LLVM's passes infer are out of its scope. R-121's `memory` entry names the reference mode beside
  AddressSanitizer. Rejected: a new trap kind for provenance (R-121's list is the one list), a fixture for a data race
  before threads exist, a scan after the passes (it would charge the backend with what `default<O2>` soundly infers).
  Plan: P3's row and the base `std` row name R-121's `memory` kind under the reference mode at P3, and P7's row keeps it
  for AddressSanitizer.

- 2026-12-22, the P3 harness column's gate tests, decided by the agent, under the principles of R-042, R-191, R-303,
  R-347, R-349 and Development's gate-test rules: the executors the differential compares are
  `fuzz::executors::calls_run`, which checks one program and runs calls of its root file's functions through
  `Executor::Interpreter`, `Executor::Reference` or `Executor::LlvmO0`, each call's `Outcome` the result's bytes as
  the target lays them out, the trap's kind by its R-121 name, or the interpreter's `Budget` it exceeded, the
  comparison writing every NaN lane as the canonical quiet NaN with a clear sign; the edge-value corpus is written in
  the test, apart from the generator, over the operators R-116 and R-032 attach and the `std/convert` conversions of
  R-031; a planted `LoweringBug` lowers into every function before the IR verifier, whose `VerifyError` names the
  function by its R-025 symbol, so it is caught before any executor runs. `tests/semantics/<name>.nl` declares
  `const probe := fn() ...` and `<name>.expected` holds its trap kind and a newline, P3's four named fixtures being
  `out_of_provenance_step`, `cross_push_step`, `push_uninitialized_read` and `c_bool_two`. The oracle is
  `fuzz::oracle::oracle_run` over `engine/oracle/pins.nc` and the C repository, one `ProbeReport` per probe naming
  its file, pinned commit, the executable whose linked clang built the twin, `OracleOptions::nya`, which the gate
  sets to `$NYA_BIN`, with the clang command line and version, the seeds and each executor's disagreeing seeds, the
  interpreter first. The corpus's memory programs read only bytes they wrote, padding and unwritten
  `push_uninitialized` slots never, since `debug` reads those as `0xaa` where the interpreter traps, R-328, and
  `convert.checked` is read through a presence and a value function, so no compared result holds an optional's
  padding. The aggregate C ABI differential is the layout branch's, `tests/c_abi/aggregate.rs`, one gate test for
  the clause. `benches/compile_time_execution` reports `bench compile_time_execution::<item> instructions <count>` for
  `books`, `soa_tables`, `tag_sets` and `shader` through `cargo xtask bench`, each item's budget
  `[compile_time_execution.<item>] instructions` of `benches/budgets.toml` under the same 10% margin as a stage's, and
  `benches/runtime_release` reports
  `bench runtime_release::sum_checked wall_ns <ns>` and `::sum_wrap`, failing above `[runtime_release]
  checked_over_sum_wrap_max = 1.5` of `benches/budgets.toml`, a wall-time clause. Rejected: running the oracle through
  `engine/oracle/build.nl`, which runs only from P5; hidden `nya` flags selecting an executor or planting a bug (a
  change to the command table for a test's sake).

- 2026-12-22, '`<<` with set high bits' at P5, decided by the agent, under the principles of the designer's decision
  moving the shifts to P5 and R-116: the shifts take a generic `$U: Unsigned` right operand, so no P3 program shifts
  and the clause moves from P3's harness column to P5's, the shifts joining P3's edge-value corpus there over each left
  edge value and every count below and at the width. Rejected: shifts declared per left and right type pair until P5,
  a temporary for a test's sake.

- 2026-12-22, the generated programs of P3's gate, decided by the agent, under the principles of R-042 and
  Development's gate-test rules: the 10k generated programs of the differential come from
  `fuzz::executors::program_generated(seed)`, a source, its calls and what it covers, each operator, conversion,
  vector type and edge value by name, and the gate test runs and compares them itself and asserts that the 10k seeds
  together cover every one the edge-value corpus names, so a generator of trivial programs fails it. R-289's property
  test and R-290's fuzz target read the compiler's own constants, through `nya check -compiler_dump constant`, on the
  compile time execution branch, one gate test per clause. The edge-value corpus's memory programs run over locals;
  the `push_uninitialized` slots join them once `std/arena`'s P3 shape is decided, TODO.md, Questions.

- 2026-12-22, `benches/runtime_release` at P3, by the designer: the gates of P3, P8 and P9 name it, so it moves from
  P10's harness column into P3's, where the interpreter and release speed first meet, R-032, R-121. Rejected: dropping
  it from those gates.

- 2026-12-22, P3's trace names, decided by the agent under the principles of R-378, R-347, R-390 and COMPILER_SPEC,
  Tracing and The interpreter: the interpreter counts the deepest its frame stack grew as `interpret.frames_peak`, and
  since its frames live in its arena, never on the Rust stack, P3's exit clause "a tail cycle of 10⁸ calls runs on a
  64 KiB thread stack in the interpreter" is that counter being the same for 10 calls as for 10⁸; lowering's span is
  `lower` and the verifier's `ir.verify`, one each per function with its symbol index, so a trace shows the verifier
  after every lowering. Rejected: running the interpreter on a 64 KiB executor thread (its stack holds the checker's
  frames as well as the dispatch loop, so the clause would measure the checker, not the frames a tail call replaces).

- 2026-12-22, `u128` in P3's aggregate C ABI differential, decided by the agent under the principles of R-303: P3's
  harness column builds the C side against the system `cc` until P8 and lists `u128`, while R-303 makes a `u128`
  parameter ABI-safe only with clang-built C, since gcc passes `__int128` on the stack differently. Each seed of
  `tests/c_abi/` draws its C compiler, the system `cc` or clang, and only a clang seed draws `u128`, alone or inside a
  record, so both compilers run and no seed fails for a reason R-303 allows. Reverses nothing; the column's `u128`
  stays, built with clang. Rejected: `u128` against the system `cc` (gcc on the reference machine), clang for every
  seed (drops the column's system `cc`).

- 2026-12-22, the rest of P3's gate, decided by the agent under the principles of R-042, R-111, R-263, R-303, R-330,
  R-347 and Development's gate-test rules. A string `switch`'s lookup "built at compile time", R-111, is observed as
  one IR `switch` over the strings' keys, for 2 cases as for 8, so a chain of comparisons fails it and a table or a
  perfect hash passes. R-303's `f16` error stands where the pinned clang has no `_Float16`: measured with clang 23.1.7,
  `wasm64` refuses it and the `x86_64`, `aarch64` and `riscv64` targets of `linux`, `android`, `windows` and `none`
  accept it, so the gate's error case is `nya build -target wasm64-web`. `-compiler_dump constant` writes one `dump`
  event per constant, `{event: "dump", stage: "constant", name, encoding}`, `encoding` the canonical encoding of
  R-289 as text, which the gate tests of R-289 and R-290 compare only for equality. A struct whose first field holds its
  niche traps, R-330, at the literal's `.{`. `std/math`'s `sin`, `cos` and `tan` are held to reference values within
  `~=`'s default tolerances, relative 1e-12 for `f64` and 1e-6 for `f32`, with the compile time bits equal to the run
  time bits, and `sqrt` to exact bits, since no spec states their error bound. A function value made other than by
  naming a function, `meta.zero` of a non-`c_fn` function type or an integer converted to one, is one error at the
  expression, R-263. P8's `wasm64-web` test reads lld's `target_features` section, which must list `memory64`, R-285,
  and never `relaxed-simd`. One planted lowering bug type, `fuzz::executors::LoweringBug`, serves `calls_run`, the
  `interpret` target's `targets::interpret_source` and the `codegen` target's `targets::codegen_planted`, R-347.
  Rejected: a chain of byte comparisons for a string `switch` (R-111 asks for one lookup), an `f16` error decided by the
  target's architecture alone (clang's own support is what R-303 names), a second planted-bug enum per target.

- 2026-12-22, P3's requirements split by the phase landing what their clauses need, decided by the agent under the
  principles of Development, a gate checking exactly the clauses its phase closes, and of the P1a entry splitting
  R-198, R-210 and R-221 the same way: R-032's checked math, `math.add_checked` and its kin returning `Result` and
  propagating with `!`, closes at P6 with R-035, R-036 and R-253; the lane a vector trap names at run time, R-032 and
  R-045, at P7, where a `@crash_handler` can print `meta.Trap`'s message and exit, R-224, R-121's default line keeping
  its one format, the compile time diagnostic naming the lane at P3; R-042's `wasm64-web` code without relaxed SIMD at
  P8 with R-285; R-080's sizes of a target other than the host at P8 with R-012's `-target`, the compile time
  `type_info` golden of every target staying P3's through `fuzz::differential::constant_interpret`; R-102's `$T`
  arguments, R-117's generic fills, R-232's `build.target` and `cpu.has`, R-263's `$` arguments and R-290's `type`
  handles in a constant at P5 with R-053, R-197, R-200 and R-071; R-330's tuples at P6 with R-213 and its anonymous
  unions with `error.Trace` at P10 with R-242; the oracle of `engine/oracle/`, which the designer moved from P11 into
  P3's harness column, names R-191's runner and the arena and pool probe in P3's row. Each later part's gate test is
  listed at its phase, the vector shifts of R-045's P3 tests among them, which moved into two P5 tests with the
  vector shifts entry, a lane's division by zero now the P3 trap. Phases. Rejected: the R-ids whole at P3 (the gate
  could not pass before P10), the features they need pulled into P3 (a reorder of five phases), tests of later clauses
  left unlisted (an untraced test).

- 2026-12-22, `io.print_line`'s write failures, by the designer: all of them land at P7 with R-178's exit codes, E1,
  I3's quiet exit 141 on a broken pipe and 74 on another write failure, and the loop that retries a short write, so
  until P7 `print_line` drops each result of `write`, the temporary `print_line_write_results` of Development's table,
  marked in `std/io.nl`; the `print_line_function` temporary stays as it was, removed at P5 by R-209's macro, which
  drops the results until P7 as the function does. Reverses nothing a requirement states: it decides the open question
  of week 4's `std` entry, where week 4's `print_line` dropped the results with no temporary naming it. Rejected: the
  short-write loop and a trap on a failure from P1a, E1's codes at P7 (a P1a failure would trap where E1 exits 74, a
  behaviour P7 replaces), all of it at P5 with R-209's macro (R-178's exit codes and `std/process` are P7's).

- 2026-12-22, the frozen gate `r401_lang_items_found_by_mark_and_only_in_std`, by the designer, who approves editing it
  once: its decoy `const String := struct { length: u8; };` becomes `const Text := struct { length: u8; };`, a
  file-local name outside the prelude, and `tests/frontend/lang.rs` is rehashed. The test still means what it meant, a
  literal typed by the marked item and never by a lookalike, while R-258 puts `String` in the prelude and R-210 makes a
  file-scope binding of a prelude name a shadowing error, so the old decoy was 1 error by the language. Reverses the
  frozen text of that one gate test. Rejected: exempting `String` or every `@lang` item from R-258's shadowing rule
  (reverses R-258 for a name every file sees), dropping `String` from the prelude (contradicts R-258 and R-107).

- 2026-12-22, vacuous tests, by the designer: `./ci` fails a change that adds a vacuous test, one passing on the parent,
  only when the change also touches sources outside `tests/`, a file under `crates/`, `std/`, `xtask/`, `fuzz/` or
  `editors/`, the code a test exercises; a change of tests alone keeps the report `ci: vacuous <test>`. `cargo xtask
  parent` reads the paths the change touches against the parent, tracked and untracked, and honesty rule 2 of
  Development says so. Reverses honesty rule 2's report-only reading of week 1, under which a fix or feature whose test
  never failed passed. Rejected: keeping the report alone (a fix with a test that never failed passes), failing every
  vacuous test (a test tier, a property test over the lexer or a characterization test before a refactor would turn red
  over code that already works).

- 2026-12-22, the long run at a gate, by the designer: the hour of fuzzing and the larger seed budgets the removed
  nightly mode held run in the `./ci full` run of each phase gate, with no mode or argument beyond `fast` and `full`.
  Decided by the agent under the principles of Development, its two modes and a gate read mechanically: a gate's run is
  the `./ci full` made while `TODO.md`'s header holds `gate: <phase>` naming the current phase, the agent writing the
  line when it runs the phase's exit gate, a later phase leaving it stale; `./ci` then exports `NYA_GATE=1`,
  `harness::sim::ci_gate` reads it beside `NYA_CI=full`, `seeds_pick` gives a hundred times a test's fixed seed budget,
  `GATE_SEED_FACTOR`, and `ci_budget` ten times a fuzz test's input budget, `GATE_INPUT_FACTOR`, each at least the
  removed nightly budget, and `cargo xtask fuzz-smoke` runs each wrapper 3600 s in place of 30 s. Reverses the per-test
  `seeds_nightly` budgets, which a gate now meets or exceeds by one factor; the long run had no mode since the
  designer's modes of the same day. Rejected: a `gate` flag in `benches/budgets.toml` (a committed budget file would
  make every later run a gate run until edited back, where the header's phase makes a stale line inert), a per-test gate
  budget beside `seeds_full` (a second number in every seeded test where one factor in the harness gives each at least
  its nightly budget), dropping the long run (a gate would never see it).

- 2026-12-22, the removed modes in the harness, by the designer: `CiMode` with its `Sample` and `Nightly` variants,
  `ci_mode` and `SeededTest::seeds_nightly` leave `crates/harness/src/sim.rs` and every use, and the frozen gate tests
  naming them are edited and rehashed: `r378_mutator_million_inputs_never_panic` runs R-378's million inputs as full's
  budget through `ci_budget(1_000_000, ...)`, ten million in a gate's run, and `r378_trace_sequence_equal_for_one_seed`,
  `r378_trace_sequence_equal_for_1000_seeds`, `r378_job_graph_one_result_under_100_schedules` and
  `r401_language_item_mirror_equals_oracle` drop `seeds_nightly`, each keeping its `seeds_full`. Reverses the frozen
  text of those five gate tests, which named modes no value of `NYA_CI` selects since the designer's two modes of the
  same day. Rejected: keeping them unreachable (dead variants a gate test matches on), running `seeds_nightly` and the
  10M-input arm in every `./ci full` (the long run belongs to a gate's run).

- 2026-12-22, `benches/runtime_release` at P3, by the designer: the bench moves into P3's harness column from P10's, so
  the exit gates of P3, P8 and P9 that name it can pass, and `cargo xtask trace`'s check that no gate names a harness
  item a later row adds holds at P3. Reverses P10's row adding it. P3 is where the interpreter and release speed first
  meet, its gate's checked summing loop against `math.sum_wrap`, R-032, R-121. Rejected: dropping the bench from those
  gates (P3, P8 and P9 would lose their release speed clauses).

- 2026-12-22, command lines, by the designer: R-178 stays at P7 as "R-178 (part)", and its clauses that need a later
  phase tick there: the quiet exit 141 on a closed output pipe with R-317 at P8, the exits by an error's `exit_code`, 65
  on bad data, 66 on a missing file and `cli.Usage`'s 64 from `cli.parse_from` returned by `main`, with R-242 at P10.
  P7's exit gate keeps the exit 0 and the 64 that `cli.parse` makes itself through `context.processes`, R-224; P8's and
  P10's rows close the rest, their gates holding the moved clauses, and the base std's `std/cli` row says so. Reverses
  P7's row closing R-178 whole and its gate's 65, 66 and 141 clauses, which the base std entry of the same day observed
  landing ahead of their requirements. Rejected: pulling R-178, R-234's `parse` and R-224's process exit to P6 (moves
  two requirements the decision did not ask to move).

- 2026-12-22, `nya-sim` in `./ci full`, decided by the agent under the principles of Development's tiers and
  COMPILER_SPEC, Deterministic simulation with seeds and faults: `./ci full` runs `nya-sim` through the simulation
  tier's tests that spawn it, each a seeded test whose failure prints its replay line, `-replay <seed>` the one flag the
  command table names, so no flag is added; the release build of the step stays so that line replays the shipped build.
  A file under `tests/` that spawns `nya-sim` belongs to the full tier, as the tier check already holds. Rejected: a
  `nya-sim -seeds <n>` run (a public flag the specs do not name, a second budget beside the tests' own).

- 2026-12-22, the removed modes in P1a's gate tests, by the designer, as the removed modes entry above: the P1a gate
  tests that landed beside it naming `seeds_nightly` or `CiMode` are edited the same way and rehashed,
  `r007_parse_differential_accepts_alike_on_generated_and_mutated_source` running its million mutated inputs through
  `ci_budget(1_000_000, ...)` and dropping `seeds_nightly`, and
  `r004_generated_programs_format_idempotently_over_10k_seeds`,
  `r346_model_c_twin_and_build_agree_on_10k_first_light_seeds`,
  `r015_parallel_build_byte_identical_across_threads_and_schedules` and
  `r057_scalar_c_signatures_agree_with_clang_built_c_both_ways` dropping `seeds_nightly`, each keeping its `seeds_full`.
  Reverses the frozen text of those five gate tests.

- 2026-12-22, the removed modes in P1b's gate tests, by the designer, as the removed modes entry above: P1b's gate tests
  that landed beside it setting `seeds_nightly` drop it and are rehashed,
  `r271_hygiene_alpha_equivalent_under_caller_renames` and
  `r271_generated_template_programs_run_as_their_core_expansion_for_1k_seeds`, each keeping its `seeds_full`, and
  `tests/fuzz/targets.rs`'s `compared_run`, the helper of `r269_fold_target_equals_precedence_climbing_for_10k_seeds`
  and `r271_hygiene_target_alpha_equivalent_under_caller_renames_for_10k_seeds`, drops it the same way, their own text
  unchanged. Reverses the frozen text of the two rehashed gate tests.

- 2026-12-22, the removed modes in P3's gate tests, by the designer, as the removed modes entry above: P3's gate tests
  that landed beside it setting `seeds_nightly` drop it and are rehashed, each keeping its `seeds_full`:
  `r289_relabelled_value_graphs_encode_equally`, `r290_constant_serializer_round_trips_byte_equal_across_thread_counts`,
  `r289_canonical_encoding_target_holds_on_seeded_inputs`, `r042_interpret_target_holds_on_seeded_inputs`,
  `r042_executors_agree_on_10k_generated_programs` and `r303_aggregate_c_signatures_agree_with_c_both_ways`. Reverses
  the frozen text of those six gate tests. A gate test written from now on names `seeds_full` alone or calls
  `SeededTest::new`.

- 2026-12-22, the last rewrite of a watch session and the speed rows, decided by the agent under the principles of
  Determinism and of R-016, for P4's gate tests: `nya watch` ends, when its program does, only once the executable
  rewrite of its last applied revision is written, so the executable on disk holds every applied edit when the command
  exits and a test can run it; the rewrite stays off the path to the running program, R-016, since the program has
  already ended. Wall-time budgets are `[speed.<row>]` rows of `benches/budgets.toml` in milliseconds, `gate_ms` for a
  gate held under it and `target_ms` for a target reported against it, so a dated decision raising one edits that file
  and no test; R-016's rows are `hot_reload_pending` (gate 10), `hot_reload_rebuilt` (gate 8),
  `hot_reload_executable_rewrite` (target 60) and `hot_reload_session_start` (target 100), and
  `hot_reload_safe_point_wait` and `hot_reload_constant_edit_per_function` are reported beside them. `cargo xtask
  bench` prints `bench <row> wall_ns <ns>` for each row its bench measures, and `--check` fails a gate at or over its
  `gate_ms` with one `ci: FAIL bench <row>` line. Rejected: `nya watch` exiting with the rewrite still running (the
  file a command leaves would depend on thread timing), budgets written in the tests (a raise would edit a frozen test).

- 2026-12-22, the fields of the `watch` event, decided by the agent under the principles of R-336, R-018 and R-352:
  R-336 names the `watch` event and R-018 its kinds, and R-352 says each carries its revision, the patched symbols with
  file and line and the milliseconds taken or waited, but no text named its fields. The event carries `kind`, one of
  `pending`, `applied`, `rejected`, `rerun` and `held`, `revision`, `symbols`, each `{symbol, file, line}`, the symbol
  stable, R-025, `time_ms`, named as the `summary`'s time is, in milliseconds with microsecond precision, `rebuild_ms`
  on `pending`, `caller`, the caller a live frame still runs, R-018, and `threads`, on `held` the index of each thread
  holding the patch pending, R-019, in start order from the main thread at 0, each `null` where the kind names none,
  the one schema P4's hot reload, harness and session tests read; `short` and `human`
  write each symbol beside its `file:line`, the location form of R-336's diagnostic line. `symbols` lists, in source
  order, the functions and constants the revision's source declares that it patches, on `pending`, `held`, `rejected`
  and `rerun` those it would patch, and none for a save that fails to check; a symbol the revision removes, a deleted
  function or a changed signature's old symbol, R-025, is not listed, its slot the `hole` stub naming it. `time_ms` is,
  on `pending`, the milliseconds from the save to the patch pending, and on every later event of the revision the
  milliseconds waited since. Nothing is reversed.
  Rejected: one event per kind, `pending` and the rest as event names, which R-336's list of event names does not hold.
- 2026-12-22, R-352's crash reports, trace frames and `nya crash` at P10, decided by the agent under the principles of
  the Plan's phase order: R-352 says crash reports and trace frames under `nya watch` carry the revision and `nya crash`
  reads that revision's debug info, which ORC registers per revision, but the report is R-208's and the frames R-242's,
  both at P10, and `nya crash` is R-208's command, so no P4 build can write or read them. P4 keeps R-352's revisions,
  events, `hole` stubs, mapped constant data and coalescing; P10 takes the rest with R-208 and R-242, its fixture
  tagged P10 in the simulated session suite. Nothing is dropped or reversed. Rejected: R-208 and R-242 at P4, which
  would move two P10 requirements and their debugger work ahead of the scheduler.
- 2026-12-22, R-018's parts that need later phases, decided by the agent under the principles of the Plan's phase
  order, as R-352's crash reports went to P10: P4 holds R-018's patches, events, revisions, marks, refusals, `hole`
  stubs, mapped constants and coalescing, but these rules rest on requirements of later phases, so no P4 build can
  run them, and each moves to the phase of what it needs, its fixture in the simulated session suite written with that
  phase's gate tests: a save of a file `file.embed` read, or of data compile time code reads, and the context with
  `context.state` kept across a patch, P5, with compile time code, R-071, and `context`, R-200, tagged by
  `#context.State`, R-175; the `running 14, source 15` mark of `nya test +affected`, R-351, a changed
  `#program.Startup` function, R-206, and an invariant or check failure naming the revision it first failed in, which
  `std/test` runs at safe points, R-135, P7; the restart on `none` and `wasm64-web`, R-287, and a `.nc` file failing its
  clauses, R-177, P8; and the rerun of a change no patch carries, R-029, P10, which P4's exit already names. Nothing is
  dropped or reversed. Rejected: those requirements at P4, which would move five phases' work ahead of the scheduler.
-  2026-12-22, P4's hot reload gate, decided by the agent under the principles of R-019, R-336, R-352, R-353 and
  COMPILER_SPEC, Deterministic simulation with seeds and faults: a `watch` event has the fields of the entry on the
  fields of the `watch` event above; a `held` event is written once the patch has waited 1000 ms, its `time_ms` the wait
  when it is written, R-352. A connection R-353 refuses is logged as a `warn` event `socket_refused` of the compiler
  session's log, so it reaches `-compiler_trace`, its arguments the socket, 0 the agent's and 1 the warm database's, and
  the bytes presented; the agent runs in the program, so it reports its refusals over the authenticated link, the
  program's control socket. The harness names its traits as COMPILER_SPEC's table does: `LocalSocket`, its connections
  `LocalStream`, and `AgentLink`, whose simulated form `SimulatedProgram` runs seeded steps of threads, safe points,
  calls, saves and intruders in virtual time. R-019's clauses move with what they need: registered callbacks to P5 with
  `std/registry`'s generic `Entry`, comparators to P7 with `std/slice`, the `c_fn` trampoline to P8 with R-201, and real
  workers of `thread.group` and pools to P9, P4 checking the every-thread rule over the simulated program's threads;
  R-353's `nya mcp` moves to P5 with the command, and the named pipe and the Android port to P8 with their runners,
  R-287. Rejected: one gate test for R-019 whole at P4 (a comparator, a registry entry and a `c_fn` have no program to
  run in before their phases), a held event without a thread (R-019 says `nya watch` names it).

- 2026-12-22, the Neovim plugin's names, decided by the agent under the principles of R-402 and R-007: the text object
  query is `editors/nvim/queries/nya/textobjects.scm`, the name Neovim's tree-sitter text object plugins read, and the
  plugin's own text objects are `af`, a function with its declaration, and `if`, its body between its braces, in visual
  and operator-pending mode, the keys those plugins and Neovim users already know; the offer of a missing or stale
  parser library is a message naming `:Nya parser`, so the user learns the one command that builds it; an `asm` block
  injects the parser named `asm`, the name Neovim's assembly parser registers under, its one entry beside `sql`, `html`
  and `re` in the static list; and `:Nya build`, `run`, `test`, `check` and `watch` take no argument and run on the
  current buffer's file, its path the CLI's argument, as a quickfix command does in Neovim. R-402 named the query, the
  text objects, the offer, the `asm` injection and the commands' target without their names, which a gate test and a
  user both need. Rejected: more text objects before a requirement asks for them, an offer that builds without being
  taken (R-402 offers, it does not build), a path argument to each command (the buffer already names the file).

-  2026-12-22, P4's harness column gate tests, decided by the agent under the principles of COMPILER_SPEC, Tracing and
  Deterministic simulation with seeds and faults, R-016, R-336, R-352 and R-353: the names the gate tests read are
  stated where their mechanism is. The scheduler counts the declarations it asks in the trace counter `schedule.asked`;
  salsa's time outside query bodies is the counter `salsa.bookkeeping_ns`, its share taken over the `check` span; the
  interpreter's tier-up opens the span `interpret.tier_up`; the agent's link logs R-353's `socket_refused`,
  `hot.link_closed` with the pending revision, `hot.reconnected` and `hot.applied` with the swapped revision; and
  `benches/hot_reload` reads R-016's three times from `nya watch`'s events, `rebuild_ms` and `time_ms` on `pending` and
  `time_ms` on `applied`, the milliseconds R-352 has each event carry, beside the event's `kind`, `revision` and
  `symbols` of `{symbol, file, line}`, and a `held` event's `threads`, by index in start order; the agent's socket and
  token are `out/hot/agent.socket` and `out/hot/agent.token`, R-353 placing them under `out/` and side by side. The
  simulated program gives each thread its own safe point interval, or none for a thread that holds every patch, R-019.
  The file system trait gains `rename`, for an editor's rename save, `mode`, for R-353's 0600, and a cap on inotify
  watches, so a test reaches the poll fallback. The simulated agent link closes at the moment the agent holds a numbered
  patch pending, so the agent-loss fault is mid-patch by construction, not by timing. The console gains standard input,
  which `nya lsp` reads, and its simulation a fixed input. Tests that exist only under `--cfg shuttle`, the `sync`
  facade's shuttle mapping, are listed in `[package.metadata.ci] shuttle` of `Cargo.toml`; the fast and full runs leave
  them out and `./ci full` runs them in a `--cfg shuttle` build of their own. Wall-time scaling over 1 to 8 threads is
  recorded as a dated measurement, never asserted per doubling. `std/hot`'s nya side is the functions `safe_point`,
  `slots_swap` and `token_check` of `std/hot.nl`; the tier-up span's argument is the ORC level, 0 for `-O0`, and the
  counter `interpret.native_calls` counts calls entered in tiered-up code; a `held` event's `time_ms` is its revision's
  time pending; a watch reports its debounce window, `Watch::window_ns`. A bench beside the stages is a `[bench]` row of
  `benches/budgets.toml`, its `bench` `<file>::<input>` naming `benches/<file>.rs` and `benches/<file>_ir.rs`, and
  `cargo xtask bench` walks every `[stage]` and `[bench]` row's files, not one constant bench. Rejected: names chosen by
  the implementation (a gate test would read what no spec states), a link closed at a virtual time (a seeded safe point
  may apply the patch first), a shuttle test in every build (the pool cannot be rebuilt over shuttle's primitives
  without the cfg), and a strict speedup at each doubling (no requirement states it, and a fixed link cost bounds it).
- 2026-12-22, P4's gate assembled, decided by the agent under the principles of Development, a gate checking exactly
  the clauses its phase closes, and of R-336, one schema per event: the Phases table names what P4's gate tests close
  that it did not list, R-003's bookkeeping share on the real checker and R-345's tier-up to ORC; R-016's `@inline`
  edits move to P5 with R-073, and R-017's key holds the instrumentation at P7 with `-mode coverage`, R-134, the target
  at P8, where a non-host target first links, and embedded files at P5 with `file.embed`, R-105. The four groups that
  read a `watch` event read one schema, the entry on its fields: `time_ms` replaces the `milliseconds`,
  `save_to_pending_ms`, `pending_to_swap_ms` and `pending_ms` the groups had each named, and `threads`, by index in
  start order, the `thread` named by index or by name; a held event's `time_ms` is the wait when it is written, at
  least 1000 ms. The refused connection's log is R-353's `socket_refused`, not `hot.connection_refused`. The harness's
  model of a program by safe point intervals is `ProgramModel`, beside the step-driven `SimulatedProgram` of the
  agent link. Rejected: one schema per group (R-336 has one module render every event from one schema), and R-016's
  and R-017's later clauses at P4 (their mechanisms land later).
- 2026-12-22, the name interner's edges, decided by the agent under the principles of COMPILER_SPEC, Interned ids and
  arenas, and R-003: a slot of the never-moving chunks is a `OnceLock<Box<str>>` owning its name's bytes, copied once on
  the shard miss that inserts the name, so the `&str` a read returns borrows the interner and every name is freed when
  its interner drops, for one allocation per distinct name, on the shard miss, never per occurrence; names are immortal
  for their session, and a process runs many sessions: fuzz targets parsing each input, seeded runs, `nya-sim` replays
  and `nya watch`. The hash is xxh3-64; 64 shards, each on its own 128-byte line, picked by hash bits 32 to 37, which
  neither `hashbrown`'s bucket nor its control byte reads. Ids are dense from 0 in first-come order, drawn from one
  atomic count inside the shard's lock; chunk 0 holds 1024 slots and chunk `k` the `1024 << (k - 1)` from `1024 << (k -
  1)`, 23 chunks spanning every `u32`, and the name past 2^32 panics. A shard's table and a thread's cache hold a name's
  hash and id, 16 bytes, and compare the name read from its slot. A thread's cache serves one interner at a time and is
  emptied when the thread interns into another. Counters `intern.cache_hits`, `intern.cache_misses`, `intern.names` and
  `intern.bytes`, whose sum is the names' peak since they never shrink while the interner lives, accumulate per thread
  and reach the trace as the thread leaves its session, which the trace's every switch of a thread's session does first:
  a session's end, a nested session's begin, a job's end on a thread it moved into another session; counts made outside
  every session reach none, so a session's counters never depend on what its thread ran before, and the hot path records
  no event; the interner has no probe, being no stage and too hot for a span per name. `NameInterner::statistics`, its
  row of R-003's memory table, counts names, name bytes, the shards' tables, the chunks and the tables of the thread
  caches serving it, which move their bytes to the interner they serve next and give them back as their thread ends, an
  atomic total written only when a cache's table grows. Its gate is the infrastructure row `[stage.intern]`,
  `crates/harness/src/intern.rs` also being in the harness row, since a row names one bench: `compile_frontend::intern`
  interns 65 536 seeded draws from a vocabulary of 4096 names, half from its first tenth, reading each back, on one
  thread; the vocabulary and the draws are built once by the input's `prepare`, which gungraun's setup and divan call
  outside the measured region, so of its 17 119 981 instructions the executor, the fresh interner and the loop take
  660 886, 3.9%. Measured 2026-12-22 on the reference machine under `fence`, load average 27 on 32 threads, 2^23 draws
  of that shape split over the threads into a fresh interner, best of 7 in each of three runs: 66.7 M names/s on one
  thread against 36.4 M for a `Mutex<HashMap>`, 1.8 times, and 333.8 M against 14.6 M on 8 threads, 23 times, the
  interner scaling 5.0 times; the leaked per-thread arenas this replaced measured 50.1 M and 366.5 M under the same
  load. Rejected: names in per-thread `bumpalo::Bump`s leaked for a `&'static str` (a `Bump` is not `Sync`, so safe code
  can hand out its bytes only by leaking it, and every dropped interner's names would stay for the process), one arena
  per shard (its references cannot outlive the shard's guard in safe code), ids encoding the shard (sparse side tables),
  a counter event per call (a trace write per identifier), counts recorded at each job's end by a job context hook the
  first interner registered (a job creating the first interner lost its counts, and counts made before a session reached
  the next one on that thread), per-thread memory reported only through counters (R-003's table would miss up to a cache
  per thread), the interner's bench as the harness row's (one bench per row, and the trace ring's count would hide an
  interning regression), the input generated inside the counted function (it took 44% of the count, so a 10% interning
  regression moved the gate by 5.6%).

- 2026-12-22, the `std/meta` names P5's reflection gate reads, decided by the agent, under the principles of R-072,
  R-225, R-243, R-244, R-247, R-251, R-260 and R-370 and full names: `meta.marks(declaration)` beside `meta.tags`;
  `meta.parameters(function)` and `meta.result(function)` read like fields, with tags and marks, so R-073's parameter
  and return tags read back; a field's `padding`, the bytes after it; `meta.body(function)`'s `statements` and
  `expressions`, each expression's `type`, `span`, `callee` and `converted_to`; a clause entry's `names`, `operator`, a
  `meta.Operator` that is `.none` off a comparison, and a comparison's `left` and `right`; `meta.type_info`'s `name`,
  `size`, `alignment`, `fields` with `offset`, `marks` and `tags`, `variants` with `name`, and `element`, R-225's words;
  and a `meta.scope_make` entry naming a tagged declaration carrying its tags, reached by `meta.tagged_in` on the made
  scope and never by `meta.tagged`, R-175. An argument already of type `meta.Expression` passes its tree on unchanged,
  R-251, as LANGUAGE_SPEC's `expect` reads `meta.source(condition)`, so a helper over `meta.body`'s or `meta.clause`'s
  entries reads the entry's tree and never the identifier at its call. `meta.Operator` is a type the compiler builds, so
  an intrinsic handle of the Intrinsics table's `meta` types row, R-247, its variants `.none` and the six comparisons by
  full name, `.equal`, `.not_equal`, `.less`, `.less_equal`, `.greater` and `.greater_equal`, and reading `left` or
  `right` off an entry that is no comparison is an error. The stale tagged-set error of R-260 stands at the
  `build.add_scope` call whose scope holds the late member, as the build's journal records a scope with the message that
  added it, the reader's `meta.tagged` read its second span. Rejected: an optional comparison record per entry (every
  fact would unwrap it), `meta.signature` for parameter tags (R-160's signature lands at P10), entries as
  `Slice(*meta.Expression)` (a pointer to a tree the compiler holds adds a read and no meaning), `meta.Operator` as a
  plain `std/meta` enum (the compiler builds its values, R-247's rule for handles), the stale-set error at the reader
  (the read was valid when it ran; the late scope is what breaks the rule).

- 2026-12-22, P5's gate tests of scopes, `.ni` files, header blocks and the message loop, decided by the agent under the
  principles of R-260, R-245, R-025, R-223 and Development's gate-test rules. R-086 splits: a `.ni`'s enums arrive with
  R-037 at P6 and its `@c_layout` structs with R-058 at P8, so P5's row reads R-086 (but enums and `@c_layout` structs);
  R-256's shape requirement clauses, which ask when a value-less attachment is a requirement and how its `requires`
  clause relates to a member's, need R-223's shapes and move to P6, so P5's row reads R-256 (but shape requirements).
  The values the loop's messages carry are named in R-245 and R-260: `meta.Diagnostic.warning` beside `.error`, a
  `.declaration`'s `name` and `symbol`, an instance's name being its generic's and its symbol R-025's stable symbol,
  `.linked`'s `size` in bytes and `hash`, the xxh3-128 of the executable's bytes, the content hash of COMPILER_SPEC,
  Dependencies, and `.complete`'s `success`, `errors` and `warnings`. The language server's replay is observed through
  the `build_loop` query's executions in the trace, Tracing, since a replay and a fresh run deliver one stream by
  design. The server's entry, `cli::language_server(connection, platform) -> u8`, stands in `cli/src/lib.rs` beside
  `cli::run`, so every command the tests drive enters through one crate and returns its exit code, R-337; the server
  itself is `lsp/src/language_server.rs` from P2, which that entry calls, and `cli` takes `lsp-server` for the
  `Connection` it passes on. Rejected: leaving the split parts in a code comment (R-086 and R-256 could never tick at
  P5), a test-only accessor for the journal (the trace already counts executions), and the entry in the `lsp` crate
  before P2 (a crate holds code only with its first row, which joins with its first stage at P2).

- 2026-12-22, the publish after a save's loop in `nya lsp`, decided by the agent under the principles of R-081, the
  editor computing what the build computes, and R-312, the open file's diagnostics timed to their arrival: once the
  loop a save runs ends, the server publishes each open file's diagnostics at its current version, changed or not, so
  a save is answered by one publish after the change's own, COMPILER_SPEC, The message loop (compiler side). The P5
  gate times a subscribed body edit from the save to that publish. Rejected: publishing only changed diagnostics (a
  client cannot tell a loop that found nothing new from one still running, and R-312's clause would have no end to time
  to), a custom notification for the loop's end (a request of our own for what the protocol's publish already
  carries).

- 2026-12-22, a redirect that only respells a repository's key, decided by the agent, under the principles of R-291,
  one repository per key and one warning per fact: a remote's redirect from an import's URL to the same host and path
  under ASCII lowercasing, with a `.git` suffix dropped, is a spelling of the key and not a renamed upstream, so each
  such import text gets the spelling warning alone and the submodule records the key's URL; a redirect to any other
  path is a rename, followed once with its own warning naming the old import text. Rejected: a spelling and a rename
  warning for one case-only redirect (one fact reported twice).

- 2026-12-22, the `Builder` requests a package's grant covers, decided by the agent, under the principles of R-307,
  every request carrying its package and a grant stated as the native macro's is, and of R-317, a process taking an
  argument vector: `build.request_run(builder, .{ "program", "argument" })`, COMPILER_SPEC's message loop action,
  asks to run a process by its argument vector, the program first, and a grant names the kinds it allows, `.run` for
  a run request and `.write` for a `build.copy_file` or `build.write_data` writing outside `out/`, so
  `build.grant_requests(builder, "github.com/someone/engine", .{ .run, .write })` grants both. Rejected: one grant
  for every request (a package allowed to write could then also run), a shell string (injection, as I1 to I7).
- 2026-12-22, R-080's budget error in `nya lsp` at P5, decided by the agent under the principles of Development, a
  gate checking exactly the clauses its phase closes: P5's exit criteria already name "a budget fixture failing at the
  same constant cold, warm and in `nya lsp`, R-080", and the server evaluates compile time code only from P5, R-081,
  so that clause moves from P3's row to P5's beside R-081. Plan. Rejected: the test at P3 (the server cannot evaluate
  a constant before P5), the test unlisted (an untraced exit criterion).

- 2026-12-22, the names, signatures and modules of `std` the specs did not spell, by the designer: each of the 112 gaps
  takes its own recommendation, written into the requirement it extends. `math.sum_wrap(values: Slice(*$T)) -> T
  requires T: Integer`, R-032; a range index of `Array(b1, N)` gives `bits.BitSlice`, R-239;
  `meta.type_info(T).alignment`, R-045, and `type_info`'s members `name`, `size`, `alignment`, `fields` (`name`,
  `type_info`, `offset`, `marks`, `tags`), `variants` and `element`, R-225; `meta.clone_deep(value: *$T, memory: *mut
  arena.Arena) -> Result(T, arena.OutOfMemory)`, R-214; `induced` one plain generic function per required function and
  `Settings.default()`, R-237; `std/core` attaching `Option.map` and `Result.map`, R-373; `parse_prefix` returning
  `(Self, String)`, `radix = .auto` reading R-262's prefixes, strict `parse` refusing `+`, and `nya test` running the
  round trip for every type with `parse` and `format`, R-234; `compare_exchange` and `compare_exchange_weak` returning
  `Result(T, T)` with a spurious share of 1 in 8 by default, and `mmio.Register(T)` from `mmio.at(T, address)` as the
  `Atomic` error's site, R-333; the read-modify-write operations returning the previous `T`, R-202;
  `thread.Channel(T)`'s handle API, R-235; `thread.start(.{ name, context }, fn[captures]() { ... }) ->
  Result(thread.Thread, error.Error)` with `join` and the `Sendable` error at the capture, R-250, and the options struct
  first in `thread.start` and `workers.spawn`, R-200; `riscv64` extensions as a `Slice(*cpu.Feature)` of LLVM's feature
  names, R-241; `Tag.label: fn(value: *Tag) -> String`, R-064; `std/slice`'s `of_one` and the typed `meta.storage_bit`
  and `meta.storage_bit_set`, R-277; the adapters' and consumers' Rust shapes, `iter.fold`'s signature, `counts` and
  `group` into `map.Map`, R-217; `handle.Pool(T)`'s API with the free deferred to the walk's next `next`, R-187, R-231;
  every arena-growing text call returning `Result(T, arena.OutOfMemory)`, `text.fields` against `text.split`, R-107,
  R-112, and R-209's `.copy(allocator)!`; `io.Writer.write` for `String`, `char` and `Slice(*u8)`, R-209; `std/map`'s
  `Map` and `Set`, `put`, `get`, `contains`, `remove`, `walk` and `for (key, value) in table`, R-226, R-115; a float's
  `minimum` as `-maximum`, R-185; `f32.total_order` returning `Order`, R-110; `c_sources` in `add_executable`'s options,
  R-303; `build.add_library` and `build.link_optional` taking `add_executable`'s form, R-233; `sim.platform(.{ seed,
  features })` and `cpu.x86.popcnt(value: u64) -> u64`, R-232; `file.embed` as `std/file`'s one compile time function,
  R-105, R-077, and a device address reached only through `mmio.at`, `mmio.load` and `mmio.store`, which lower to
  `volatile.load` and `volatile.store`, R-077, R-181; `build.metadata.timestamp` and `.seed` and `context.entropy.fill`
  refused at compile time, R-079; `Count`, `Iso` and the derived fold's signature, R-377; `meta.function()`'s name, its
  error outside a function, `meta.Function`'s fields and `meta.declaration`, R-160; a field's `type`, `marks`, `tags`,
  `offset`, `size` and `padding_after`, R-072; `debug.print`'s one line to standard error, its 16-element bound and
  `name: Type = value` locals, R-161, with `std/debug` holding `print` from P10, File system structure;
  `meta.scope_make`'s mixed entries, R-243; `meta.struct_make(fields, layout: ?meta.Layout = .none)`, R-252;
  `meta.Node`, a row of COMPILER_SPEC's Intrinsics table, R-244; `meta.Scope`'s `.path` on import edges and
  `meta.Edit.of`, R-246; and `.native_macros` in `build.grant_requests`, R-274. The two R-252 gaps differ, a whole
  `meta.Layout` against an offset per field entry; the first, a trailing defaulted parameter, holds, its `.{ size,
  alignment }` named in the second's form, and the R-200 gap's `.{ run = function, context }` gives way to R-250's form,
  which LANGUAGE_SPEC's example and the cases already write. A GPU builtin reached at compile time waits on the rule its
  gap names. Further: the `(.{ _ })` hook a macro over `meta.Literal` with `is_list`, `elements` and `fields`, R-249;
  `arena.scratch(output)`, R-189; `handle.Pool(T)` with `create(.{ memory })`, `insert`, `free`, `pool[h]` through
  `(_[_])` and the creation option `first_generation`, R-187; `relative.set(target)` trapping with `overflow`, R-379;
  `std/persistent` naming every other operation as `list.DynamicArray` and `map.Map` do, R-392; `quarantine_bytes` an
  executable option, R-188; `budget_bytes_per_reset` a creation option and `std/heap`'s `heap.Heap`, R-318; a `none`
  executable's `layout` option of `build.Layout` and `build.Section`, its entry a stable symbol and a missing one an
  error at `add_executable`, R-181, R-305, R-012, R-180; `mmio.at`, `mmio.Register(T)`, `mmio.load` and `mmio.store`,
  R-181; `jit.map`, `jit.write`, `jit.seal` and `jit.function`, R-182; `build.Request` of `.run` and `.write` and
  `build.request_run`, R-307; `web = .{ threads = false }` an executable option, R-285; `c_sources` and `c_archives`
  executable options, R-013; no `std` reader of the build metadata, a Rust test reading it, R-010;
  `math.shift_right_arithmetic(x: $S, n: $U)` with the shifts' count and trap, R-116; `file.write(path, bytes)`, its
  temporary's name unobservable, `file.Directory.open` with `entries()` of `Result(String, file.NotUtf8)`, the effect
  tables' fields named after their module's operations beside `inner`, `sim.record` and `sim.replay_crossings`, and a
  workflow a `fn(run: *mut workflow.Run)` tagged `#workflow.Workflow.{ version }`, R-224; `step_count` required,
  `heal_steps` a tenth by default and `files` a `Slice(*sim.File)`, R-264; `sim.Options.thread_step_budget`, R-314;
  `testing.main`'s `arguments`, `files` and `variables`, its exact `output`, `\n` line ends on every target and a
  compile error outside `test` and `fuzz` builds, R-009, R-317; `source.draw_bits` and `Arbitrary`'s attached
  `arbitrary`, R-166; level `info`, text to `context.output`, `log.captured()` and the metrics' value types, R-265; an
  `@opaque` struct held by value, R-133; `Reader.line()`, `line_copy` and a 4 KiB `io.input()` buffer,
  `io.output().write` and `io.Error`, `process.run`'s signature and result, and signals as `.signal` completions, R-317;
  the generator's draw functions mapped to Go's ChaCha8, `slice.search`, `split_first` and `split_last`, R-372;
  `exchange`, `compare_exchange` and `Atomic(T).{}`, R-202; `fields[i].offset`, R-092, R-225; `gpu.shader_info`'s
  fields, R-096; `html.Render` on `String` and the scalars, `$render`, and `std/sql` checking only syntax, R-172;
  `meta.declaration` of a name as written, `meta.tags` of a `meta.Declaration`, tags carried by `meta.scope_make`
  entries and `meta.uses` giving `meta.Use`, R-175, COMPILER_SPEC's `meta` types; `enum_make` and `union_make` over
  names and fields, R-170; `serde.nc_write` into a `text.Buffer`, `serde.Error`'s variants, a compile time failure at
  the file's offset, and `serde.json_parse` and `json_write`, R-177; `cli.Flag.environment`, `parse_from` over
  `Slice(*String)` and exit 64 on an argument that is not UTF-8, R-178. Left without a case by their own recommendation:
  the struct-of-arrays column, decided with the receiver's open question, R-379; `std/platform`'s names, proposed at
  P8's start, R-308; `std/thread` and `std/io`'s queue, cancellation and reduction names, proposed in a Decisions entry
  before P9's gate tests, R-139; the workflow signatures beyond `Run` and `Queue.push`, which the designer states before
  P7's cases name them, R-224; R-173, R-174 and R-176 until each module is written. Rejected: the designer spelling each
  name (the recommendations reuse forms the specs already have) and dropping the cases that call them.

- 2026-12-22, where an error's primary span starts, by the designer: R-143 states after its first sentence that an
  error's primary span starts at the first byte of the token its message is about: the unresolved or misused name, for a
  member the name after its `.`, the operator's token, a call's callee, the declared name of an error about a
  declaration, the later of two bindings of one name with the earlier a secondary span, an import's `scope` word, and
  the first token of the statement for an error at a statement's site. Each gap takes its own recommendation where the
  rule leaves a choice. R-143 adds: a compile time error at the failing operation of the innermost frame the reader
  wrote, each outer frame a secondary span labelled as a call, innermost first; a missed `switch` case at its `switch`
  word and a read before assignment at the read, the skipping branch a secondary span; a mark's or tag's name with its
  `@` or `#`, a mark's argument at the argument; an argument, a mismatching expression, a refused conversion's value and
  an unimported `@implicit`'s operand at that expression; a type at the type as written; an index at its `[`, an
  address-of at its `&`; a refused assignment and a missing `mut` at the place, the binding secondary; a missing field
  and an untyped `.{ }` at its `.{` or `T.{`; an unreachable arm at its pattern; a group chain at the second operator;
  conflicting imports at the second `scope` word; the first byte that does not lex; a missing return at the closing `}`;
  a bare value at the value; a bad default at its parameter's name; a refused `tail`, `?` or `!` at it; a refused
  capture at the captured name; an operand a form rejects at that operand; a failed instance `requires` at the
  instance's type name and an instance body's error at the failing code; a field path error at the constant's name; a
  second crash handler at its name, the first secondary; a function value called without a defaulted argument at its
  callee; a failing `meta.zero`, `meta.default` or instantiation at its callee, `meta`; and a location as the first byte
  of its primary span. R-175: `meta.Declaration.span` runs from `pub` or `const` to the `;`, tags and doc lines left
  out, so a tag check reporting at `target.span` stands at column 1, each tag keeping its own span. R-064: the
  compiler's `_` errors at the `_`, of two equal keys the later. R-063: a named argument is one error at the name, with
  an options-struct help. R-028: a visibility word before a field is an error at that word with a certain fix. R-260:
  `file.span` is the whole file from byte 0, at `file:1:1`. R-130: grant errors at the offending expression's first
  byte, `scope` word, effect call or grant string, an ungranted `@c_import` call at the call with the grant secondary
  and a certain fix adding the library, R-057. R-229: of two `@single` instances the later import of a depth-first walk
  in import-line order. R-255: `meta.Code` in a run time `let` at its annotation, else its initializer. R-271:
  `std/check` warns at a lazy operand's second splice outside a loop, a note at the use. R-224: `context.environment` is
  `*Environment`, a store R-047's error at its place, and `with context.environment = &other` for `testing.main` and the
  runner. R-154: `..` over a predicated type at the `..`, a `*mut` base at its `*mut` view with `requires` secondary,
  and a cross-module conversion into a plain distinct at its trap site's byte, R-121. R-240: a bare `or` at the `or`.
  R-091: an entry's error at its declared name, the path as secondary spans and a note. R-093: `gpu.pipeline`'s mismatch
  at the call, both fields secondary. R-061: a value `if` without its `else` at the last `if`. R-282: a mutability pair
  at the argument, an ambiguous derivation at the root call. R-262: the span starts at the first wrong byte, a hex float
  without `p` at its first byte with a certain `p0` fix. R-221: a space before an index's `[` at the `[`, a certain fix
  deleting it. R-256: misplaced or unmatched forward declarations at the declared name. R-041: at the type argument or
  the `[`. R-212: a refused `..` at it. R-202's two target errors stay Rust tests. The golden cases of the tag checks
  move to column 1 and those of `_` declarations to column 7. Rejected: a location matching anywhere inside the primary
  span (R-309 and the language server need one exact start), and cases naming only file and line.

- 2026-12-22, whether a case compares message texts, by the designer: a case compares a diagnostic's message only where
  a requirement quotes it, backticks included and its placeholders filled by the case's names, or where the case's own
  code reports it, through `build.report` or a check; every other text is the renderer's, a reviewed diff under R-145,
  written into Development and the golden document's header. Severities and texts as each gap recommends: R-233's
  `@deprecated` use stays a warning that fails `nya check +strict`, R-144, one mechanism for every warning; R-279's
  `std/check` warns at an `@implicit` that allocates or loops; R-138's findings are warnings at the spelling they name,
  with a certain `nya fix` edit where a canonical form is named and an allowlist entry silencing them; R-095's
  `std/check` warns at a signed `+`, `-` or `*` in code an entry reaches, with a suggested wrapping operator; R-135's
  failing invariant writes R-121's trap line, then `invariant <stable symbol> failed, seed 0x<16 hex digits>`, then the
  frames; R-242's chain is the head line `error: <variant name> at path:line:column` of the stderr decision below, its
  gap's payload form giving way to it, then one `note: <text>` line per context note innermost last, then the frames;
  R-206's leak is `leak: thread <name> not joined` with its stack, the status unchanged, and a changed startup function
  under `nya watch` is `watch: startup function <symbol> changed, not rerun; restart to apply` with a `watch` event;
  R-352 fixes the `watch` event's JSON, each symbol an object of `name`, `file` and `line`, the human line rendered from
  it. R-279's missing-import message, R-311's instantiation chain and R-178's `-help`, usage and chain texts stay the
  renderer's or the library's; R-297's race finding compares exit 1, an empty `stdout:` and an empty `diagnostics:`
  until R-297 lands at P9. Rejected: the designer wording each text (the golden decision already rejects comparing nya's
  wording per case) and cases never comparing a message (a quoted text and a program's own report are behaviour).

- 2026-12-22, the language and library rules the specs left open, by the designer: each gap's recommendation is
  requirement text. A check over branches never reports the branch a template writes over its eager condition operand,
  R-272; an `.nl` or `.ni` file and a directory holding one are named `[a-z_][a-z0-9_]*`, `.` and `-` staying for `.nc`
  files and C sources, R-306; `meta.declarations(s)` gives what the calling site may name, R-238; an `@opaque` struct
  has no reachable fields outside its declaring scope, R-133, R-028; each unused name of a scope pattern is R-124's
  error at that name with a `certain` fix; an empty capture list sees only constants, R-066, R-221; a labelled block
  used as a value may end in a `noreturn` statement, R-284, and a body ends at any `noreturn` expression, an endless
  `loop` included, R-050; the coverage budget is 10,000,000 rows with its message, R-046; `case _` over an error union
  is an error at the `case`, R-253; `Ordered.total(T)` attaches its comparisons from `total_order`, R-223; an own `(_ ==
  _)` on a type whose parts would induce `Hashable`, with neither a `hash` nor `@not(Hashable)`, is an error at the
  attachment, R-237; `f16` takes untyped literals and constants by R-262's rules and leaves `Float`, R-199, R-310; a
  struct clause is checked at the end of each writing statement in any frame, the callee's included, R-240; an ordering
  an atomic operation cannot take is an error at the argument with its message, R-333, and `Atomic` add and subtract
  wrap, R-202; a second release is the finding "double release" with both stacks, exit 1 in `test` and `fuzz`, kind
  `memory` in `debug`, R-318, R-235; a name breaking its case is a `std/check` error with a `certain` fix, and any
  untyped initializer of a `let mut` states its type, R-210; an import names the stem, reading `physics.nl` or
  `physics.ni`, R-086; a tail call fails only on slicing an array the frame holds, R-390; `take`, `take_while`, `find`,
  `any`, `position` and `all` pull what the loop does, R-217; a float literal's bound counts the binary exponent, R-262;
  a `b8` converts implicitly into a `b1`, R-115, R-031, R-239; a literal use of a name with several declarations is an
  error at the use, R-186; `math.div_exact` on an inexact quotient traps with kind `division`, R-116; arrays and
  `DynamicArray` walk a `mut` place by `*mut`, R-194; `@layout(.packed)` sorts stably by alignment, largest first,
  R-330; the step budget is 10^9 steps, R-080; `build.add_scope` takes a `scope { ... }` written in `build.nl`, R-260;
  an arena's own bytes stay quarantined, R-188; `std/terminal` runs on web through the console, R-285; `nya check` never
  requires `main`, so an empty file is `N0001` alone at `1:1`, R-008; a grant path naming a git import path covers its
  package, R-132; a platform fault draws once per crossing against a faultless entry of weight 1000, and `run.step`
  counts from 0, R-264; calling an `#invariant` directly is an error, R-135; a property test runs 100 cases by default,
  R-166; `#traps` without `#test` is an error, R-207; `build.bench(.{ threshold = 0.05 })` and 5 percent by default,
  R-167; a trap flushes standard output before its line, R-317; `sin`, `cos` and `tan` are within 1 ULP and exact at 0,
  R-372; the GPU bounds are the Vulkan precision table, listed in COMPILER_SPEC, The SPIR-V backend, a compute entry
  takes `@gpu.workgroup(n)` and an `@gpu.invocation` `u32x3`, R-090, a host `Slice` narrows with a `bounds` trap, R-091,
  a nested struct field of a `@gpu.layout` struct carries the same mark, R-092, and a function both sides call compiles
  twice, R-095; `meta.Field` of a fieldless struct is an empty enum, R-171; an `.nc` file with a scope line or a
  non-literal fails to read through `file.embed`, R-177; `-completions <shell>` takes `bash`, `zsh` or `nushell`,
  duplicates are two fields naming one environment variable and the reserved names `help` and `completions`, R-178. Two
  gaps met other text: the per-mille fault weight of `s01_fault_injection` and the weight-1000 faultless entry of R-224
  cannot both hold, and the latter, stated where the faults are, stands; `meta.tagged` sorted by each target's stable
  symbol replaces R-175's order of files in the import walk and each in source order, the designer's adoption reversing
  that text, and `s32_tagged_lists_in_source_order` becomes `s32_tagged_lists_by_stable_symbol`. Rejected: leaving each
  rule open (cases could not pin the behaviour).

- 2026-12-22, what a `nya` command prints, writes and exits with, by the designer: each gap's recommendation of
  TODO.md's golden document gaps is requirement text. R-001: the flags the table joins with `|` are one choice, two of
  one a usage error, exit 2, and `nya explain` explains diagnostics only, `<code> | +list`. R-336: the events `hole`,
  `stack`, `instances` and `query`, the last carrying `kind` and `answer`; every finding, race, leak, deadlock or no
  progress, a `finding` object `{kind, message, stacks, seed}` on the failing `test` event, one `short` line
  `file:line:column: error[<kind>]: <message>` with frames as `note:` lines, and in `human` `<test symbol>: <kind>` with
  R-242's frames. R-337: exit 2 for two flags of one choice, a single-file program asking for what only `build.nl`
  states and a `-only` naming no test, exit 3 for a missing tool, DXC among them, exit 1 for a surviving mutant. R-340:
  `instances [symbol]` and `symbols <Type>.` listing a type's attachments, which R-222 now names in place of `nya
  check`. R-134: a function's span named by its stable symbol and a `@trace` block's by its string,
  `out/profile/<executable>.perfetto-trace` and `.svg`, and the default mode `debug` for `build`, `run`, `watch` and
  `debug` and each test-like command's own. R-288: a single-file executable named by its root file's stem, Windows'
  `.exe`, one web directory per executable, and a single file for `none` a usage error, exit 2, its message on standard
  error with no diagnostic event. R-066: the function a block moves to computes what the block did. R-034 and R-064: the
  `x.or(d)` and `_ = call;` rewrites are certain edits their diagnostics carry. R-223: `nya check` notes each type
  meeting two shapes that default one name, message `<type> meets <ShapeA> and <ShapeB>, which both default <name>`, the
  exit code unchanged. R-240: `sim.run` records the first failed entry as `run.fail` does, with seed and step. R-333:
  the deadlock is a finding of R-336. R-216: the `hole` event's fields, `id`, `type`, `scope`, `predicates`, `tests` and
  `span`, and one human block per hole. R-054: the `stack` event, `{entry, bytes, frames}` or `{entry, unbounded}`, and
  the human line `stack: <entry> <bytes> bytes`. R-227: `nya bind` writes `vendor/<header stem>.ni`; R-304: the majority
  binding in `<stem>.ni`, one `<stem>.<arch>-<os>.ni` per differing target chosen by `build.target`, and skipped macros
  as `warning` diagnostics. R-085: `nya query instances`, one `instances` event per generic function, `{symbol,
  instances, bodies}`. R-376: each law a `test` event named `<Shape>.<law>(<member>)`, an untested membership a warning
  carrying the `observe` edit. R-162: `out/bin/<name>.debug` linked by `.gnu_debuglink`, `out/bin/<name>.pdb` on
  Windows. R-188: a double free traps with kind `memory`, a leak's report goes to standard error and leaves the exit
  status the program's. R-180: `nya query callees` of a naked function is empty. R-081: `+all_targets` over a single
  file skips the pairs it cannot build, printing each and why. R-339: the replay steps `.{ name, draws }` in
  `out/sim/<test stable symbol>-<seed hex>.nl`. R-341: `trust`'s snake case keys and `risen`, and the human line `trust:
  2 grants, 1 c_import (unchanged)`. R-009: a `-only` naming no test exits 2 with the closest symbols. R-323: the module
  is the `[path]` or `-only <scope symbol>`, a survivor exits 1. R-202: the litmus suite is `std/atomic`'s own test in
  `tests/requirements.toml`. R-094: `gpu.dxil` without DXC errs at the call and exits 3, the simulated platform having
  no DXC. R-338's seed, hash and event layout and R-166's shrunk text and corpus layout stay open, no case comparing
  them. Rejected: command cases comparing exit codes and artifacts only (the designer took each output).

- 2026-12-22, how values print, by the designer: each gap's recommendation is requirement text of R-209 unless named.
  `{x:?}` writes a struct's type as its declared name with its arguments in source syntax and no scope, `Bag(u32).{ only
  = 5 }`; a float prints positionally, never with an exponent; `{x}` of an enum with no `format` writes `.name`; a
  distinct value prints as its base under `{x}` and as its conversion, `Money.(7)`, under `{x:?}`; type `x` writes
  lowercase digits, reversing the agent's uppercase of the same day, the fill is a space, a number with no align
  right-aligned and every other value left-aligned, and `^` puts the smaller half on the left, as Rust's `std::fmt`
  does; `io.print_fields` writes the label then ` key=value` per field, a `String` quoted with R-106's escapes only when
  it holds a space, `=` or `"`. R-204: a flags set prints `.{ .read, .write }` in declaration order under both forms,
  `.{}` when empty. R-277: `xs[_]` in a body is a compile error whose help offers `todo`, the one hole, no longer a hole
  itself. Rejected: cases avoiding these values (the document holds every form).

- 2026-12-22, what the golden format cannot express, by the designer: option (c), the format and its runner extended
  where a gap asks it and a requirement's own tests elsewhere. The format adds the metadata fields `| submodule: <path>
  <commit>` (the project a git repository recording that `vendor/` path as a submodule at that commit, the blocks under
  it its checkout), `| offline` (no network) and `| host: -<runner> ...` (the host lacks those runners of R-287, of
  `qemu-user`, `qemu-system`, `wine`, `adb` and `browser`); a fence `text path=<file>` for a plain file such as
  `.gitmodules`, `remote=<host>/<path>@<tag or commit>` on a source or text block for a file the simulated remote
  serves, a fence `link path=<file>` whose one line is a symlink's target, and a fence `gitconfig` for the user's git
  configuration; the rule that a case with files under `vendor/<host>/<owner>/<repo>/` runs in a git repository holding
  them as a committed submodule, its URL `https://<host>/<owner>/<repo>`, fetching nothing; a block's file as its lines
  each ending in `\n`, so the embed cases compare bytes without `text.trim`; the expected sections `stdin:` and `files:`
  (`path: <file>` then `| ` lines, compared after the command), `counts: passed=<n> failed=<n>` over the `summary`
  event's `counts`, which runs a command case with `-format json`, and `~ <regex>` lines in `stdout:` and `stderr:`
  matching one whole line, for `nya version`'s commit and dirty flag, R-010. A case whose setup the runner's platform
  cannot give yet fails with `golden: FAIL <case> setup ...` once its phase is reached. Requirement text: R-337, a
  missing runner is one error diagnostic and exit 3 while `nya build` still writes `out/bin/`; R-336, under `nya test`,
  `nya fuzz` and `nya bench` the summary's `counts` holds `passed` and `failed`; R-168, a doc comment's block fenced
  `nya` is the body of a test without parameters seeing the declaration's scope and the file's imports, its symbol
  `<declaration>.example_<n>`; R-193, `build.add_executable`'s `allocations_forbidden` list turns on the `std/check`
  check whose error at each `@allocates` use there is "`<use>` allocates in `<module>`, which forbids allocation".
  `regex` 1.13.2, already in the tree, becomes a dev-dependency of `nya-tests` for the pattern lines, COMPILER_SPEC,
  Dependencies. Tested in a requirement's own tests, listed in `tests/requirements.toml` with that phase's gate tests,
  never as a golden case: the build's message order across schedules, P5's message sequence test, R-260; an error
  union's tags in sorted name order, a checker unit test of R-253; `nya test +affected`, `nya watch +test` and state
  across runs, R-009, the single-command `+reference` case staying golden; the restart on `none` and `wasm64-web`,
  R-287's target tests, R-207, with only `-target wasm64-web` lacking its browser as a golden case of exit 3; R-317's
  exits 141 and 74 over the simulated `FileSystem` with faults and `terminal.color` in its Rust tests; the language
  server's `@allocates` marks in the LSP suite, R-193. Development and the document's header state each addition.
  Rejected: a golden case per behaviour of state across runs (the format stays one setup and one command per case) and a
  second command line per case.

- 2026-12-22, the site a trap line names, by the designer: R-121's rule, a trap's site is the operation as written in
  the innermost frame outside `std`, as `meta.caller()` gives it, R-063, R-143: an operator's first byte, a compound
  assignment's `+=` and an index's `[` included; a call's first byte, its callee path's, for the call's own checks and
  for a check inside a `std` function it reached; a template's form as written, the `assert` or `while`, for a check the
  template makes. Of the two choices inside it, a conversion `T.(x)` is the operator `T.(_)` and its site the `.` that
  opens its `.(`, so nested conversions stand apart, and a `limit` trap's site is the operation that passed the bound,
  the recursive call for `depth`, the call for `calls` and the `while` or `loop` word for `iterations`, R-067. The gaps'
  readings: a failed `requires` entry at the call for an input entry, the `return` for a named return, the writing
  statement or outermost bare block for a struct or variable clause, the literal for a build, the conversion for a
  distinct type and the store for a `*mut` store, R-240, R-319; `std`'s checked math at its call, so `math.div_truncate`
  names its `math`; `meta.Trap.site` holds the same site and R-242's stack still shows the `std` frames; every
  `std/list` container attaches `walk`, yielding `*T` or `*mut T`, and a container changed during its own walk traps
  with `assert` at the `for`, R-277. Rejected: the check's own line inside `std` (golden cases cannot pin it), trap
  cases leaving stderr out, `T` as a conversion's site (it is the operator's own punctuation that tells
  `u8.(Score.(raw))`'s checks apart) and the entry's `limit` word (the reader sees the call or loop that went past the
  bound, and the line already names the entry's kind).

- 2026-12-22, what stderr holds when a program traps or `main` returns an error, by the designer: on a sound trap,
  `crash.is_sound`, `std`'s default handler flushes standard output first, and on an unsound one, `stack`, `fault` or
  `out_of_memory`, drops the buffer; then it writes the trap line as standard error's first line, R-121. A `main`
  returning an error flushes standard output and writes the chain's head, `error: <variant name> at path:line:column`,
  at the site where the error was created, the innermost frame outside `std`, then one line per note and the frames, one
  per `!` the error passed, R-242. Only those first lines are fixed: a golden case compares the leading lines of its
  `stderr:` section, and a closing `| ...` line, added to the golden format, PROJECT_SPEC, Development, and to
  `tests/golden.rs`, accepts any further lines; `| ...` anywhere else is a malformed line. Rejected: trap and
  failing-main cases leaving stderr out (the line is the machine-readable result tests and differentials compare), the
  designer fixing the whole text (the frames stay open), and stderr holding only the trap line (R-164's and R-242's
  lines then have nowhere on a pipe).

- 2026-12-22, spec texts that contradict each other, by the designer: each gap keeps its recommended reading and the
  other text is rewritten. `<` over two float vectors is a compile error: `std/core` attaches the six comparisons to
  each float type and only `==` and `!=` to each float vector, R-110, as R-045 has it; on a map of maps `m[a][b] = v` is
  R-193's error "`m[a]` is `?V`, not a place", and R-278's example writing `b` into `m[a]` is dropped; R-255's kinds
  gain `block`, the kind of a `{ ... }` operand apart from a bare expression, so `else 2` still fails R-061's `requires
  otherwise.kind == .block`, accumulators keeping `.statements`; each operand of an `and` in one `assert` is a fact for
  R-138's check, so `assert a and b;` warns, R-264's example and every such case being split into one `assert` per fact,
  and the open question in LANGUAGE_SPEC, Gaps, is struck; R-133's `@opaque` is an exception to R-028, whose fields are
  readable wherever the struct's layout is visible, all of it but an `@opaque` struct outside its declaring scope, the
  field read an error at the field's name, Purpose and principles amended alike; `meta.soa(T)` is a struct of one `F[]`
  column per field of `T`, named as the field and starting empty, in its constructor's scope as any constructed type,
  and a struct-of-arrays receiver attaches to it, `const Bullets.damage`, R-170, R-185, the open question in Gaps
  struck; a cycle's primary span is the use through which the step with the smallest stable key needs the next, the
  field's type or the reference to the constant, for a member the name after its `.`, each other step's use a secondary
  span, R-198. Cases: `s04_r045_float_vector_order_error` and `s14_soa_receiver_attaches_to_constructed_type` added;
  `s02_constant_cycle_error` at `5:20` and `s25_cycle_constants_across_files` at `left.nl:5:26`; the `and` asserts of
  `s01_seeded_replay`, `s04_r030_b8_logic`, `s04_r239_b1_array_by_value`, `s08_disjoint_halves_no_race`,
  `s27_sim_run_replays_digest`, `s27_sim_mailbox_model_under_stalls`, `s27_test_seed_option_replays`,
  `s28_test_seed_and_seeds_flags`, `s28_property_scalars_pass`, `s28_fuzz_runs_limit_no_finding` and
  `s28_narrowing_chained_comparisons` split. Rejected: the other side of each pair (each loses a rule a requirement
  states, or leaves `@opaque` with no observable meaning).

- 2026-12-22, where a requirement's parts land in the Phases table, by the designer: each part moves to the row its gap
  recommends. P1a's cell names its part of R-121, "the run time `overflow`, `division`, `shift` and `bounds` checks, a
  trap per check site, and the default handler's trap line and status 101", and P7's names the rest, `assert`,
  `meta.check`, the trap kinds the earlier rows leave and the handler's API; P3 gains R-247 (`meta.same`,
  `meta.address_order`) beside R-327, as P1a pulls `meta.element`, P5 keeping the other `meta` primitives; P10 gains
  R-185 (the struct-of-arrays receiver) beside R-170, with `meta.soa(T)`'s layout stated in R-170; P3 gains R-188 (part:
  `std/arena`'s `arena.Arena.create`, `destroy`, the pushes, `scope_begin`, `scope_end` and `reset`), the base std table
  alike, so `std/persistent`'s cases are P7; `nya fix` stays at P2 with R-141, written R-001 (`fix`) in P2's cell, the
  Plan prose already naming only `nya explain`'s long texts at P7; a case of a `std` library the Phases table gives no
  row, R-172 to R-174, R-176 and R-379, is `phase: std`, counted as waiting and never run until the designer gives its
  module a row, in Development, the document's header and `tests/golden.rs` with a parser test. Cases: the ten
  `s20_persistent_*` cases move from P9 to P7 and fourteen `s20_arena_*` cases from P9 to P6, each naming R-035 and
  R-036 for the `Result` and `!` it uses; `s17_pointer_order_across_allocations` and
  `s17_pointer_order_within_allocation` move to P3 naming R-247; `s22_r001_fix_misspelt_name` moves to P2;
  `s32_html_literal_builds_safe_text` and `s32_string_as_sql_query_is_error` are added as `phase: std`. Rejected:
  leaving a part in no row or two (a case's phase is then not fixed).
- 2026-12-22, the parser's edges, decided by the agent under the principles of R-007, R-027, R-067, R-238, R-257, R-269,
  R-270, R-309 and COMPILER_SPEC's data layout, the parser never failing and one mistake giving one diagnostic: nodes
  are stored children first, the root reserved at index 0, each with its first and last significant token in the columns
  `main_token` and `last_token`, COMPILER_SPEC's layout paragraph naming the column, 17 bytes per node, and the
  scratch's two vectors, its two data words being either its children or a `[start, end)` range of `extra`, 0 an absent
  child at a fixed slot. Fixity follows R-257's list as written, `[ ( ,` on an operator's left and `] ) , ;` on its
  right, and the file's two ends, where no character stands to touch; so `{-x}` is an infix `-` without a left operand,
  `N0003`, while whether `{`, `;` and `}` join the list waits for the designer under TODO.md, Questions. R-270 shows the
  leading word only by example, which waits for the designer under TODO.md, Questions; meanwhile the parser reads one as
  a name where a statement or an operand starts that a spaced operand or a `{` follows, the narrowest reading under
  which the specs' own forms parse, `retry 3 { send() }` and R-121's `assert condition;`, a form without a block, so
  `retry(3)` and `x - 1` open none. Inside a form, a name standing where an operator would, followed by an operand, is
  the next word, so `while count < limit {` reads `limit` as a variable and `while x > 0 limit iterations 8 {` as a
  word, as R-270 says; a form's operand touching the operand before it, `f a'c'`, is `N0003`, since spacing it would
  make the first a word. A parenthesised group holding only holes `_`, `{_}`, operator symbols and reserved words is an
  operator name. Recovery: a missing `;` is `N0003`, unexpected token, with a `;` inserted after the previous token, and
  when the next token is on the same line the rest of the statement is skipped as one error node, up to its `;` or the
  first token of a later line outside brackets, so the next line's statement survives; a list skips to its next `,` or
  its closer, an empty item between commas or before the first is `N0003`, a `switch` skips to its next `case`, a stray
  `}` or `;` is one error node; a function's `requires` after its `limit` ends its clauses, R-067 putting `limit` after
  `requires`, and is `N0003` there; a lexer error token is `N0005`, invalid token, and no `N0003` is reported at a
  position already reported or next to an error token. Nesting: a level is an operand that holds others, `(`, `[a] {`,
  `{`, `.{`, `fn`, `mut`, `$`, a form and the like, and each suffix, a call, an index, a member or a literal after its
  type, so 256 levels of each shape parse and the 257th is one `N0004` per file, the innermost operand with the rest of
  its group up to the group's closer or a `;` one error node; the tree's walk takes one step per node, never needing a
  depth bound. A missing scope line is one `N0001` even when only its `;` is missing, and a scope line below the file's
  start, which that `N0001` reports, parses as a scope line with no further diagnostic; the fix moves it up, with the
  `@single` and `@override_syntax` marks after it and its line when nothing else stands there, so the fixed file has no
  `N0001`, R-141, and inserting `scope <stem>;` is only suggested while a `scope name` the move cannot take stands
  below. Of R-238's first-line rules the parser reports, beside a missing scope line, `///` comments above it, `N0006`,
  one per file, whose fixes turn each into `//!`; a file without its scope line gets `N0001` alone. A stated name other
  than the file's stem stays R-246's `std/check` check, R-238, at P5. `nya check` parses the file on the executor and
  reports the tree's diagnostics; `-compiler_dump syntax` writes one event per node but the root, `-compiler_dump
  format` lays the file out as `nya format` would, writing nothing, one event per line, and none for a file the
  formatter refuses. The arrays start at 3/5 of a node and of an `extra` word per token, measured 2026-12-22 at 0.51 and
  0.49 over LANGUAGE_SPEC's examples and 0.60 and 0.59 over the property tests' generated programs. The `parse` fuzz
  target calls `frontend::format::parse_target`, which checks the lossless print, and that every input formats and
  formats again to itself. Rejected: a precedence-resolved tree (R-269 resolves chains in the checker), a parse that
  stops at the first error, a missing `;` that skips to the next `;` (one forgotten `;` would swallow the next
  statement), a depth counted per recursion frame (a block level cost two, so 128 blocks failed), and a node's end
  derived from its last child, as Zig's AST does (an error node and a node's own `)`, `}` and `;` lie past it).
- 2026-12-22, the formatter's edges, decided by the agent under the principles of R-004, R-257, R-262 and R-272,
  formatting changing only whitespace, trailing commas and number spellings, and PROJECT_SPEC's P1a row, the tree being
  lossless so `nya format` never refuses a file: a statement, a child of the file, a block or a struct's members, that
  holds an error node, or stands on either side of a diagnostic's position, is kept as written, its tokens, commas and
  the space inside it, and the space at its two edges when the source has no line break there, while the rest of the
  file is formatted around it; the scope line's own `N0001` and `N0006` mark nothing, the structure being whole; after a
  statement kept as written, the file's end stays as written, so an unterminated string running to the end gains no line
  break. After formatting, the output is parsed again with the file's stem, and its diagnostics' codes, node kinds, data
  words and `extra`, which hold no token position and so are equal exactly when the structure is, its significant tokens
  but commas, numbers compared by their canonical spelling, and its comments are compared with the input's; a difference
  refuses to write, a formatter fault R-004's comment rule covers, which the `parse` fuzz target and the property tests
  treat as a failure. A number of R-262's forms is written with hex digits uppercase and its base prefix and exponent
  lowercase, any other number token as written. A list, `( )`, `[ ]` or `.{ }`, stays on one line when it and the rest
  of its line fit in 120 columns, the trailing comma dropped; otherwise, a line break inside it included, it breaks one
  item per line with a trailing comma, R-004; a one-element tuple keeps its comma and an index, one value, R-270, takes
  none. A chain with `|>` stays on one line when it fits, else breaks before each `|>` one level in. A comment, or a
  blank line where a broken list or chain keeps one, after the opener or a `,`, before the closer or a `|>`, breaks it;
  after a `|>` and before a `,` the rules fix the line, so a blank line there is dropped. A function's `requires` and
  `limit` stand at its line's level, each on its own line, its body's `{` on the line after them; every other clause
  follows what it constrains after one space. Prefix and postfix symbols, `.`, and the inside of `( )` and `[ ]` touch,
  the word `not` standing one space before any operand, `not (a)` and `not !b`, but a number literal without a `.` keeps
  the space after a member `.` before a digit, `888. 731`, which touching would lex as one number; a non-empty `{ }` has
  a space inside each brace. A comment on a code line follows its token after its spacing as written, one space where
  there was none. Indentation is four spaces per bracket whose content starts on a new line, and a line that continues
  an expression, not starting a statement, a clause or a comment, sits one level further in. Blank lines, the blank
  lines a file starts and ends with included, and every other line break are kept as written; whitespace at a line's end
  is dropped, and a file with content ends in a line break. Width counts characters. Rejected: refusing a file with
  syntax errors (PROJECT_SPEC's P1a row has `nya format` never refuse one), formatting inside a statement with an error
  (a recovery that depends on spacing could change the tree), a formatter that rebuilds the text from the tree (it would
  lose what R-004 keeps as written), joining every line that fits (R-004 keeps line breaks the rules do not fix), and a
  list overflowing into a block of its last item, `run(a, fn() {` ... `});` (R-004 breaks a list that does not fit;
  TODO.md, Questions, asks the designer).

- 2026-12-22, the program generator's subset and choice sequence, decided by the agent, under the principles of
  COMPILER_SPEC, Fuzzing (choice sequences, valid by construction, shrinking toward simple programs, programs that run
  alike on every executor), P1a's subset and R-283, R-325 and R-327: a choice of one outcome draws and records nothing;
  on replay a recorded value is read modulo its choice's count, and past the sequence's end every choice is 0, the
  simplest form, so any `Vec<u32>` replays to a valid program and `choices_from_bytes` reads fuzzer bytes as
  little-endian words. Programs hold no struct or union literal (R-102 lands at P3) and no 128-bit integer (R-199 at
  P3), so a struct or union reaches a body only through a pointer parameter; a labelled loop is spelled `loop:name limit
  iterations N { ... }`, `N` an untyped literal or a `u64` constant of at most 16, the forms R-067 shows, so every loop
  ends soon; a run time bound, as in P1a's own `loop limit iterations count` over a `u64` `count`, is the generator's
  own choice to leave out for termination until the typed model of R-346, `crates/fuzz/src/model.rs`, can bound a run
  time count, from P1a, week 5. The expected type never flows through an operator, so one operand of each has a type of
  its own, `T.(literal)` typing an integer or boolean literal, `b8.(true)`, and `T.(x)` widening as R-031 allows; `true`
  and `false` are untyped, R-115, so a `let` of one, or of an operator folding untyped operands, states its type, as
  R-210 asks of a `let mut`. No program shifts, by the entry of 2026-12-23 on the review of the fuzz targets. A pointer
  read stands only where its pointee is wanted, R-283: never as a `switch` scrutinee, a `:=` value, the operand of
  `T.(x)`, or an operator's operand beside an untyped literal or another read, so a `let` of one states its type. Until
  arrays exist every pointer's provenance is one local, one parameter's target or one string constant, so
  `meta.element`'s index is the literal 0, R-327, and a pointer stored into a place points only at a binding declared in
  the place's root binding's block or one around it, a stack local living for its block. A statement never follows a
  terminator, a `switch` never has every arm leave, a loop's body starts with a guard `switch` that breaks, nothing
  leaves a value `switch`'s arm or a value block but that block's own `break label value;`, functions call only
  functions declared after them in the generator's order (no recursion, R-054), and names are unique (R-210). The
  printed declaration order is drawn, choice 0 keeping the generator's order, with the `@c_import` never first. The
  tree's tables stay open for week 3's reducer, and `program_print` reports an id past its table, a node where its kind
  cannot stand or a cycle as `Malformed`, never reading past a table; a draw that finds no candidate its caller checked
  for is a generator bug and panics at its source. The row `[stage.program_generator]` gates generating and replaying
  seeds 0 to 255. Rejected: generating any token stream and filtering it (most inputs die in the parser), a recursive
  descent over a grammar with no types (programs stop at the checker), choices read as bytes (a shrinker cannot lower
  one choice), `meta.element` at any index (illegal behaviour outside one element breaks the three-way differential).
  Measured the same day with `tokei`: `generate.rs` holds 2.06k code lines outside its tests, the P1a generator without
  its typed model, past COMPILER_SPEC's basis of 1.2k for the prototypes' generator and model; the `crates/fuzz/src/**`
  row's 8k holds, and whether its 5k for the whole language's generator and model does is a question in `TODO.md`.

- 2026-12-22, Neovim plugin early, by the designer: `editors/nvim/` is built from P0, its parts over the language server
  (`nya lsp`, semantic tokens, format on save) completing when the server lands at P4; R-402 stays a P4 requirement.
  Reverses 'it lands at P4, once the language server and incremental checking stand, not earlier'.

- 2026-12-22, the Neovim plugin's edges, decided by the agent under the principles of R-402 and R-336, the plugin
  holding no logic the CLI or the server owns: `nya lsp` runs through a `cmd` function of `vim.lsp.config` holding its
  own rpc client, which reads the Content-Length frames itself and keeps the last 4 KiB of the server's standard error,
  which `vim.lsp.rpc.start` only logs; a server that exits with a nonzero code or a signal, Neovim not having stopped
  it, turns the `nya` configuration off before Neovim learns of the exit and shows that text once, the server's own
  message, so a phase that has not landed is never special-cased in Lua and never restarted. The clause that `:Nya
  <command>` passes arguments to the CLI as typed is withdrawn on 2026-12-23, below; the binary is `NYA_BIN`, else `nya`
  on `PATH`, else the checkout's `target/debug/nya`. A quickfix item sits at a diagnostic's primary span, else its
  first, its text `[code] message`, `E` or `W` by severity; the list opens without taking the cursor, and a run ends in
  one message, the standard error's lines and any line that is no event, then `nya <command>:` with the summary's
  nonzero counts and its exit code. `:Nya watch` replaces a running watch, the replaced one ending silently, and at each
  `watch` event its list becomes the diagnostics since the event before; the watch ends when Neovim does. The program's
  `output` events, R-336, are read by their `text` field, which R-336 implies without naming, both streams in order:
  they head a run's end message and under `:Nya watch` show at each `watch` event. Each prefixed literal is one injected
  document of its text pieces, its holes left out, never combined with another literal of the file. `:Nya parser` first
  checks `tree-sitter --version` against `benches/budgets.toml [tools]`, as `crates/fuzz`'s `build.rs` does, and writes
  `src/` in place, ignored there; a parser already loaded in the session cannot be swapped, so a rebuild then asks for a
  restart. Folds follow `foldexpr` only, the fold level staying the user's. Text objects map through an Ex command, so
  an operator applies to the selection they make, and the inside of a block whose braces stand on their own lines
  selects linewise, as `i{` does. `./ci fast` runs the headless test from the root, `nvim --headless --clean --cmd "set
  rtp^=editors/nvim" -l editors/nvim/test/run.lua`, by the designer's decision below; the f-string hole's injection is a
  question in `TODO.md`, waiting for the grammar to parse a hole's content. Rejected: `vim.lsp.rpc.start` with Neovim's
  exit warning (it names only the log, once per buffer), `vim.lsp.rpc.create_read_loop` and `vim.lsp.rpc.client_errors`
  (private and undocumented in Neovim 0.13, free to change), reading the server's message from the LSP log (a file
  format of Neovim's own), a `nya` line run before the server to probe it (a second process for what the first one
  says).

- 2026-12-22, the Neovim plugin's headless test in `./ci` from P0, by the designer: `./ci fast`, and so `./ci full`,
  runs `nvim --headless --clean --cmd "set rtp^=editors/nvim" -l editors/nvim/test/run.lua` from the root with
  `NYA_BIN` set to the `nya` it built, each `FAIL <check>` line the test prints a `ci: FAIL nvim` line; a missing `nvim`
  is `ci: FAIL nvim editors/nvim nvim missing`, never a skip. `neovim` 0.13.0 joins `[tools]` and the devenv now, from
  nixpkgs, whose `neovim-unwrapped` at the pinned revision is exactly 0.13.0. Reverses Development's `nvim --headless`
  step from P4 and `neovim` joining `[tools]` at P4.

- 2026-12-22, the loader's and the database's edges, decided by the agent under the principles of R-021, R-380 and
  R-381, one diagnostic per mistake and every result below the file position-free: the loader follows the imports a file
  states, so a file without imports loads alone and `core`'s implicit load lands with the checker that reads it. An
  import's path resolves from its text alone, under the toolchain's `std/` for a first segment `std`, else from the
  project root, its last segment naming `<segment>.nl`; a first segment holding a dot, R-286, and a directory's scope,
  R-021, `scope "std"` among them, are P5's; an empty, `.` or `..` segment is `N0007`, unresolved import, once per text
  at its first import. Whether the file exists is its read's to say, since a stat drops the OS error: a read finding
  nothing is `N0007` at the first import naming the path, once, unless a directory stands there, P5's; any other failed
  read is that file as an empty text and its one `N0002` carrying the OS error, and the file imports nothing. Each
  file's diagnostics render over that file alone, so its diagnostics name it `FileId(0)`. `SourceFile` keeps salsa's
  8-byte id, its generation always 0, since salsa 0.29's input takes no `id =` and inputs are never deleted, so
  `LoadedFile` is 12 bytes; the u32 adapter of Interned ids and arenas serves the interned kinds. A declaration is
  interned by file, name, the xxh3-128 of its significant tokens without its body when it is a function, 0 otherwise,
  and its ordinal among the file's equal keys; a pattern declaration has the empty name until R-212 binds its names at
  P6. The name is a `NameId` of the database's one `NameInterner`, a singleton input set once at `HIGH` durability,
  so the key stays 4 bytes and is ordered by spelling, never by id. The code `N0006` went to R-238's `///` rule, which
  landed first, so unresolved import is `N0007`. Fuzzing's `incremental` target is named `incremental_edit`, since
  cargo refuses a binary named `incremental`, which conflicts with its build directory names, and `cargo xtask
  fuzz-smoke` holds each wrapper to a `[[bin]]` of its own name. Every tracked function takes
  `&dyn salsa::Database`: executions are counted from the
  trace's query events, a cache hit is a method's answer with no query executing or blocking on its thread as salsa's
  `WillExecute` and `WillBlockOn` events report them, and `file_parse` counts the trees it holds in a singleton input,
  `TreeLedger`, set once at `HIGH` durability. `file_parse` keeps one tree per thread under salsa's LRU, read only by
  `file_summary` and `declaration_syntax`, the summary carrying the parse diagnostics; a round's job asks every query of
  its file while that tree is cached, so no tree parses twice, a test counting `file_parse`'s executions on the
  simulated executor and on 3 threads. Salsa evicts past the LRU only at a write, which waits for every handle, so a
  round runs its jobs in batches of one file per thread, largest file first, and evicts after each: a load holds at most
  the LRU's trees and one batch's, twice the threads, and after the load the LRU's alone, the trace counting the peak
  trees and bytes and the cache hits. Measured 2026-12-22 on this machine, 32 cores under a load average of 38, inside
  `fence`, release, fastest of 15, over 64 files of which every eighth holds 4000 functions and the rest 80 each:
  batches in path order took 184 ms at 8 threads against 121 ms for one map per round, which holds all 65 trees, since
  each batch waited for its largest file; largest first took 89 ms at 8 threads, 99 at 4 and 162 at 1, under one map's
  129, 150 and 200, holding 16 trees at most. A single file's project root is its directory joined onto the current one,
  so it is absolute, and its root file the path from there, the form an import naming it resolves to, so a cycle back to
  it loads it once. A job's panic resumes on the loader's thread once its round ends, the crash funnel keeping the job's
  record. Rejected: a loader that loads `std/core.nl` for every file (`scope main;` would stop checking without a
  `std/`), absolute spans in the copies (R-381's measurement), a db trait carrying an execution count beside the probe
  (a second count of what the trace counts), and one map per round (every tree of a round held at once).

- 2026-12-22, the codegen dump's items, decided by the agent, under the principles of R-378 (each stage's data seen
  through `-compiler_dump <stage>`, one `dump` event per item) and R-025 (every lowered function has a stable symbol):
  `-compiler_dump codegen` prints one `dump` event per item of `Module::items`, each carrying `stage = "codegen"` and
  `symbol`, the item's stable symbol of R-025, so a test reads a `const _`'s identity, R-064, from the symbols a
  program lowers. Rejected: reading the symbol from the object file (it ties the frontend's tests to the backend and
  the linker), a field named for the item's kind (a global and a function would need two readers).

- 2026-12-22, P6's shares of R-226 and R-237 and the error sites of R-223, R-237 and R-373 and the form of R-237's
  `induced`, decided by the agent under the principles of Development, a gate checking exactly the clauses its phase
  closes, of R-084, a generic body checked once at its definition, and of R-222, a foreign attachment serving calls and
  never membership: P6 closes R-226's `Hashable`, `Equatable` and `hash.of`, unseeded and stable; its `Map` and `Set`
  clauses, insertion order, O(1) removal, `map.get_or_put`, the hasher seeded from the creation site mixed with
  `context.entropy` and a fixed key at compile time, close at P7 with `std/map` and `std/set`. P6 closes R-237 but
  `Sendable` and the coinductive clause shown over it, which close with R-250 at P9, `Parseable`, `Semigroup` and
  `Monoid`, with R-234 and R-375 at P7, and `Serializable`, with R-177 at P8. A member missing a `$R` requirement for
  one residual errs at the call that binds it, naming the residual's missing overload, never at the generic body's `!`
  or `?`, which was checked once against the requirement; likewise a member meeting a constructor shape only through a
  `$` parameter where the requirement's is plain, R-373, errs at the run time call that binds `M` to it, naming the
  parameter, since that call is the run time use through the shape and the generic body was checked once against the
  plain requirement. A shape's `induced`, R-237, for a shape requiring one function, is that function written generic
  over the member, the requirement's signature with `Self` put to `$T`, `const Weighed.induced := fn(value: *$T) -> u64
  { ... }`, found by name on the shape and instantiated for each member it is induced for. A body another scope attaches
  to a shape is a foreign attachment, legal and no default, so a member's use of that name errs at the use; a bodiless
  one errs at the attachment. A scope attaching its own `(_ == _)` with neither a `hash` nor `@not(Hashable)` errs at
  that attachment, naming both, and the type is not `Hashable`. Phases, P6 to P9. Rejected: R-226 and R-237 whole at P6
  (their gates could not pass before P9), the error at the generic body's `?` or at `value.apply(step)` (the body is
  checked once and the residual or the `$` parameter is the member's), `induced` as a function from the type to the
  shape's functions (no requirement names that type for a shape requiring one), an own `==` without a `hash` leaving
  `Hashable` silently (`@not(Hashable)` would then mark nothing).

- 2026-12-22, P6's harness column, decided by the agent, under the principles of R-140 (every candidate named in
  source syntax with its scope path, ready to paste), R-046 (an error at the `switch` for the budget) and R-346 (one
  brute-force resolver as the `overload` target's oracle): a value no arm covers is one error whose primary span is
  the `switch` keyword, naming the first such value as a pattern, and each unreachable arm one error whose primary
  span is its `case`, R-046; values are ordered as the check walks them, `false` before `true`, an enum's values, a
  union's variants and a struct's fields in declaration order, an integer's values ascending, a tuple's or a struct's
  parts lexicographically with the first part slowest, and of a `char`, a `String` or an open enum only the values a
  pattern names, ascending by code point or by bytes or in declaration order, then one value none names, written `_`
  as a type parameter's value is, `.text(_)`, R-046; an ambiguity of derivations names the candidates of every node
  where the derivations differ, R-282; an overload candidate is listed as `<scope path>.<name>: fn(<parameter>:
  <type>, ...) -> <result>`, a core scalar bare, in the message, a note or a label, never only in a span's covered
  text, R-140; the brute-force resolver of P2 is `overload_resolve` in `crates/fuzz/src/oracle.rs`, its sets drawn by
  `overload_generate`, which P6 extends to return types, and the one exhaustiveness enumerator is `switch_enumerate`
  beside it, every target and test taking its brute-force answer from these, R-346. The gate's programs that must run
  go through `$NYA_BIN run` on the real platform, since `nya run` executes out of process and the simulated platform
  spawns none; `nya check` stays on the simulated one. Rejected: a second resolver for return types or a second
  enumerator (two oracles for one rule, against R-346), the candidate as its stable symbol of R-025 (not source
  syntax, so not ready to paste), the unreachable arm's error at the `switch` (it hides which arm), and an unnamed
  `char` or `String` written as a made-up literal (a value the program never wrote, so the message and the enumerator
  could disagree on it).

- 2026-12-22, the LLVM dump's optimization level and ORC modules, decided by the agent, under the principles of R-348
  and R-378, for P6's gate tests: each `-compiler_dump llvm` event also carries `level`, the optimization level the
  build's mode runs the module's passes at, 0, 1 or 2, and `nya run` prints one for each module it hands ORC as
  `nya build` does for the pass manager, so the scan R-348 orders of every module handed to LLVM, at every level,
  reads them through `cli::run`, COMPILER_SPEC, Backends, linking and targets. Rejected: a second public route out of
  `cli` returning the modules (two routes to one fact, R-378's dump being the stage's view).

- 2026-12-22, assembling P6's gate, decided by the agent under the principles of R-188 (every arena push can fail
  with `arena.OutOfMemory`), R-143 (an error's primary span is the first byte of the token the message is about) and
  R-346 (one brute-force oracle per rule): `meta.clone_deep(value: *$T, memory: *mut arena.Arena)` returns `Result(T,
  arena.OutOfMemory)`, as the designer's `std` names of 2026-12-22 spell it, R-214; a braced function literal body that
  ends in an expression instead of `return` is one error at the body's `{`, R-219; P2's `overload` target and P6's
  return-type half are one target, `fuzz::targets::overload`, whose verdict gains the return-type shapes, and its brute
  force is `oracle::overload_resolve`; the frontend's coverage verdict test draws its switches from
  `oracle::switch_generate` and judges them with `oracle::switch_enumerate`, the one enumerator; the backend test of
  R-036 reads the modules handed to LLVM through the `llvm` dump, as R-348's scan does, so `cli` keeps no second route
  to them. `cli::run_keeping_optimized_modules` stays: it returns the modules after their passes, which no dump shows.
  Rejected: `meta.clone_deep` returning `T` (a full arena would then have no answer but a trap), a second return-type
  target or enumerator (two oracles for one rule).
- 2026-12-23, the tree-sitter grammar's loader, by the designer: `crates/nya_native` gets a `tree_sitter` feature
  holding the one `extern "C"` declaration of the generated `parser.c` and the one `from_raw` over it, and returns a
  safe `tree_sitter::Language`; its LLVM parts sit behind a feature of their own, so a fuzz build without the backend
  stays without LLVM; and the parser's build, the pinned `tree-sitter generate` and `cc`'s compile, moves from
  `crates/fuzz/build.rs` to `crates/nya_native`'s. COMPILER_SPEC, Source layout, Security and Dependencies say so.
  Reverses the tree-sitter grammar's edges entry of 2026-12-22 where it builds `parser.c` in `crates/fuzz` and leaves
  the loader open. Rejected: `unsafe_code` allowed in one module of `crates/fuzz` (a convention, against the one native
  crate), and the pinned CLI's `tree-sitter parse --cst` read through `Processes` (slower, and no longer the crate).
- 2026-12-23, a core loop's label, by the designer: `loop:outer limit iterations N { ... }`, the label before the
  `limit` clause, as `block:name` writes it, and `break outer;` and `continue outer;` name it, R-284, R-267, R-230. It
  answers the P1a gate's question, the P1b differential's and the golden gap of R-284's loop label, which asked the
  same. The hand parser, the formatter, the tree-sitter grammar and the program generator write it so already; the P1a
  gate gains `r284_loop_label_stands_before_the_limit_and_break_and_continue_name_it` and
  `r284_break_and_continue_of_a_labelled_loop_act_on_the_loop_they_name`. Rejected: the label after the clause, and a
  label only `std/core`'s templates can write.
- 2026-12-23, `limit` is reserved everywhere, by the designer: R-122's list stands, and R-270's example becomes
  `while count < bound {}`. The hand parser refuses `limit` as a name, one `N0003` at it, where it read a variable, and
  so reads `running` in R-067's `while running limit iterations N` as the condition, not as a word; after a `.` it stays
  a member, R-257. The program generator never writes it as a name, and the tree-sitter grammar already refused it. The
  P1a gate gains `r122_limit_is_no_name_anywhere`. Gate tests whose programs used `limit` as a name use `bound`, or
  `ceiling` where `bound` was taken, and mean what they meant. Eleven are rehashed:
  `r113_address_of_gives_pointer_and_mut_only_through_mut`, `r022_unexported_declaration_stays_in_its_module`,
  `r066_a_capture_block_sees_only_its_list_and_constants_and_writes_only_mut_captures`,
  `r053_a_constants_literal_captures_nothing_and_sees_constants_only`,
  `r120_nya_fix_drops_a_written_wrap_where_the_wrap_applies` and `r120_implicit_variant_wraps_at_every_site` in
  `tests/frontend/check.rs`,
  `r113_writes_through_pointers_reach_locals_and_fields` in `tests/backend/lower.rs`,
  `r186_duplicate_declaration_is_one_error_naming_both` in `tests/frontend/resolve.rs`,
  `r024_imports_cycle_freely_and_only_a_declaration_needing_itself_errs` in `tests/frontend/loader.rs`,
  `r243_scope_make_constructs_a_scope_its_caller_binds` in `tests/frontend/meta.rs`, and
  `r074_a_compile_time_function_derives_a_generic_instance_and_a_constructed_scope_its_caller_binds_with_const` in
  `tests/frontend/interpret.rs`. Six keep their hash, the name standing in a program constant beside them:
  `r270_override_syntax_redefines_a_prelude_form_and_forms_parse_without_types`,
  `r186_use_fitting_none_or_several_is_an_error_naming_the_candidates`,
  `r266_default_is_the_declared_default_before_zero_bytes`, `r328_arena_push_is_filled_with_the_default`,
  `r034_a_payload_wraps_into_some_wherever_an_option_is_expected` and
  `r294_debug_ir_holds_only_what_fastisel_selects`. The golden document's cases follow. Reverses the parser entry of
  2026-12-22 where `while count < limit {` reads `limit` as a variable, and the frozen text of those seventeen gate
  tests. Rejected: `limit` reserved only as a leading word (two rules for one word, and a scanner for the grammar).
- 2026-12-23, `io.print_line`'s exits, by the designer: from P7 `print_line` itself exits 141 on a broken pipe and 74 on
  another write failure, through `context.processes`, R-224, and the loop that finishes a short write lands then, so the
  `print_line_write_results` temporary stays at P7; R-317's signal disposition, `SIGPIPE` ignored at startup, joins at
  P8, where a real closed output pipe reaches that exit, R-178. P7's row closes that part of R-317 and P8's the rest.
  `print_line` returns nothing, so it needs no `exit_code` of R-242, which is P10's. Rejected: the 141 alone at P8, and
  the temporary kept until P10.
- 2026-12-23, anonymous structs are structural, by the designer: binding by `const` is what makes a type nominal, and
  anything anonymous is structural, as anonymous unions, R-253, and tuples, R-213, already are. Two `struct { ... }`
  written in place are one type when their field names, their order and their types are equal, the rule R-102 gives the
  struct a `.{ ... }` literal makes for a `$T` parameter, so both are one kind of type; order counts because it fixes
  the layout, and an anonymous struct never converts implicitly into a nominal one. A `const`-bound struct stays
  nominal, R-026 and R-222 unchanged. R-213, R-102, R-025, R-289, R-311 and COMPILER_SPEC, Interned ids and arenas, say
  so, and R-071 says that its key is for a type a function body builds as a value, not for one written in place;
  `meta.is_structural` holds for every anonymous type, and `meta.trace` and `meta.trace_set` say they take a union. One
  rule for every nameless type: two functions returning the same in-place struct returned incompatible types, and
  another declaration writing the same type could not meet a shape's requirement whose return type is an in-place
  struct. Reverses R-213's nominal type of its place, for which no reason was recorded. The frozen P6 gate test
  `r213_no_one_element_tuple_no_unit_type_and_anonymous_structs_are_nominal` held it, so it is rewritten, rehashed and
  renamed `r213_no_one_element_tuple_no_unit_type_and_anonymous_structs_are_structural`. Rejected: nominal per place
  (two equal types that never meet).
- 2026-12-23, what else an anonymous struct's field carries, by the designer: a field's default, marks, tags and `///`
  lines, all that `meta.type_info` or a layout reads of it, are part of the type's identity, and structs without any of
  it compare by names, order and types, R-213, R-102, R-311. Reflection over one type then gives one answer, and R-178's
  in-place subcommand payloads keep their tags and comments. Refines the entry above. How they are compared, decided by
  the agent, under the principle of R-289 (one canonical encoding of compile time values): a default, a mark's argument
  and a tag's value by that encoding, a `///` line by its text, marks and tags in the order reflection lists them. P6's
  gate gains `r213_what_else_a_field_carries_is_part_of_an_anonymous_structs_identity`. Rejected: none of it allowed in
  an anonymous struct (it reverses R-178's payloads), and an identity that ignores it (one type with two descriptions).
- 2026-12-23, a struct a function body builds, by the designer: a `struct { ... }` built as a value of type `type` keeps
  R-071's key, its expression and what it captures, so each generator makes its own type, R-213. That it converts into
  no anonymous struct, nor the reverse, is decided by the agent, under the same rule, R-279. Rejected: structural there
  as well (two generators would share a type by accident).
- 2026-12-23, conversions of anonymous structs, by the designer: two anonymous structs convert field by field where each
  field converts, `u32` into `u64`, with the same field names in the same order, as two tuples of one length convert
  part by part, R-279; a `const`-bound struct never converts into an anonymous one, nor the reverse, R-213. The copy
  takes values, so what else the fields carry never refuses it. One rule for both products, and a nominal type is never
  lost silently. P6's gate gains `r279_anonymous_structs_convert_field_by_field_and_never_to_or_from_a_nominal_one`.
  Rejected: no conversion between anonymous structs, and one from a `const`-bound struct.
- 2026-12-23, types with a member named by a reserved word, by the designer: the compiler supplies them as language
  items, R-401, and no source declares them, so R-122 keeps no exception: `meta.TrapKind` with its `limit`, R-121, the
  type of `meta.kind(T)` with its `.union` and `.distinct`, R-279, and the names of the precedence groups with `.and`,
  `.or` and `.not`, R-269. The same rule takes in the kinds of `meta.Code`, with `.block`, R-255, and of `meta.Node`,
  R-244. Five rows, `trap_kind`, `type_kind`, `code_kind`, `node_kind` and `precedence_group`, join R-401's table,
  marked `supplied`; `std/core`'s groups stay the `precedence` item's literal, read as data. Each lands with its
  feature, as P1b's row says of every other item, so no phase moves. The name `meta.Kind` is decided by the agent, after
  `meta.kind`, as `meta.TrapKind` is named for what it is. `meta.Declaration` stays an intrinsic, R-247, whose
  declaration writes no member. Rejected: reserved words as members of a declaration (an exception to R-122), and other
  names for them, as `bound` for the trap kind.
- 2026-12-23, three features' phases, by the designer: the basic literals of structs and unions land at P1a, R-102 and
  R-118, `.{ x = 1, y = 2 }` with named fields where a type is expected, `T.{ x = 1, y = 2 }`, and the variants `.idle`
  and `.counted(25)`, since P1a's gate builds structs and unions and cannot without them; the bare field name, arrays,
  slices, vectors, `$T` arguments and the hooks stay where they were. Functions as run time values, R-263, stay at P3,
  so P1a closes R-050 and R-326 but for them. P1a's checker knows `f32` and `f64` for checking float literals alone,
  R-262, their operations and code generation staying at P3, R-042, which keeps
  `r262_decimal_floats_round_into_float_types_and_the_rest_are_exact_or_name_the_nearest` at P1a as frozen. The gate
  tests `r050_function_constants_return_only_through_return` and `r326_evaluation_order_golden`, which hold, pass and
  return function values, move to P3 with their text and hashes unchanged, and P1a gains
  `r050_named_functions_at_file_scope_and_in_a_body_return_only_through_return` and
  `r326_core_evaluation_order_golden`, their clauses without a function value, the second P1a's order golden test, and
  `r102_named_field_and_variant_literals_take_the_type_expected_where_they_stand`. Phases, P1a and P3. Reverses the
  program generator's subset entry of 2026-12-22 where it lands R-102 whole at P3. Rejected: rewriting
  P1a's gate tests without a union value (nya has no other way to build one).

- 2026-12-22, week 4's checker, lowering and first executable: decided by the agent, under the principles of R-378
  (every stage measured and dumped), R-337 (what a phase cannot do is a reported error naming the phase) and the
  loader's entry above. `std/core.nl` is the prelude: the loader adds it to the first round only when it exists, so
  `scope main;` without a `std/` still checks, and a prelude that did not read or parse makes every miss of what it
  would declare silent, its read being the one diagnostic. The checker skips a file that did not read or parse, so a
  failed read stays one diagnostic. Types are values of `check.rs`'s `Type`, a base and pointer levels, until P1a's type
  pool, the entry of 2026-12-23. The checker's codes are `N0008` to `N0020`, from an unknown name to an unknown field.
  An integer constant without a declared type is untyped wherever it is named, `N` or `scope.N`: it takes its
  place's type, chooses an overload and joins an operator as a literal does, R-261, its range checked at the use,
  R-310; one with a declared type holds a value of it, its range checked at the declaration.
  A chain mixing operators is P1b's precedence pass and reports `not supported yet: P1b`; assignment reports P1a and
  floats P3; a function returning `String`, as R-106's literal test does, lowers through codegen's result address, since
  the lowering takes what week 4 checks. The lowering reads one `FunctionInput` per checked function, its callees and
  struct layouts beside it, and `function_code` hashes it through an installed hasher, so the frontend never depends on
  the backend. Names resolve through `scope_declarations(file)`, a file's scope being its `DeclarationTable` of R-026,
  the summary without positions, so an inserted line executes no signature or body check, R-381; operators and
  conversions through one index of `operators`, keyed by symbol and operand types. A conversion `T.(_)` is declared by
  the scope of `T` or of its source, the scalars counting as `std/core`'s, R-044, and an intrinsic `T.(_)` widens,
  R-031, while a binary operator declared outside `std/core` reports P2, which brings user operators and their
  visibility, R-192, R-222. `@intrinsic` outside `std`, a `@c_import` library other than `c` in a single file, R-057,
  and either mark beside a body are errors at the mark; a constant's value other than an integer, a type or a function
  is P3's compile time evaluation, R-070. `T.(x)` over a value already of type `T` calls a declared `T.(_)` like any
  other, and `std/core` declares none. `nya build` writes objects to `out/cache` and the executable to `out/bin` beside
  the root file; `nya run` builds, then runs it, each stream's bytes an `output` event, the program's exit code its own.
  The linker writes `out/cache/<16 hex digits>.link`, its digits from the platform's `Entropy`, and a link
  that succeeds renames it onto `out/bin/<stem>` through `FileSystem::rename`, one step on the real and the simulated
  file system, so a reader or a start of the executable meets the old one or the new one whole while another build
  links; a failed link removes its own file and the executable. A process's builds hold one lock only while they link,
  since the objects in `out/cache` are shared by name; the run holds none, and two processes building one project are
  not ordered. A root file without `main := fn()` is one error, `N0021`, at the root file's start, counted in the
  summary. Rejected: a checker that reports into a broken file (a second diagnostic for one failed read), and one lock
  over each link and run (a reader outside the call, a test reading the executable after `cli::run` returns, still
  met a half-written file while another thread linked). `nya check` lowers every function of a program that checked
  through `function_code`, as the Plan orders, counted as `check.functions_lowered`, and generates no code;
  `-compiler_dump codegen` prints the lowered modules' instructions.
- 2026-12-23, week 4's chains, choices and lowering input, decided by the agent under the principles of R-269, R-031,
  R-186, R-337 and R-378: a chain of one operator repeated folds as the symbol's precedence group associates, read
  from the `precedence` item's literal by `operators`, the group's `associativity` alone, the graph staying P1b's fold;
  a second operator of a `.none` group, `a == b == c` or `a < b < c`, is one error at it, `N0022`, and a symbol whose
  declarations name no group the item holds reports P1b. Where several overloads take a call's arguments, which only a
  literal's class or the result type can tell apart, and where two integer operands have no operator but one widens
  into the other, the call reports P2, which brings R-186's parameter choice and R-031's operand join; two integer
  types neither widening into the other stay `N0015`. The checker answers the lowering's layout: `FunctionInput`
  carries the shape of each parameter, the result and each expression, its callees' symbols in one text and its
  structs' fields in one array, so the lowering reads no type; operators keep their symbols and parameters in one text
  and one type array, the prelude is the query `prelude`, and the lowering's opcode is a match over the operation. The
  `check` bench lowers hello through `function_code` and `module_lower`, so `crates/backend/src/lower.rs` joins the
  `check` row, whose trace names the lowering's probes, log and counter and the check's counts. Rejected: folding
  every chain from the left (`a == b == c` checked over `b8`), and an `OverloadAmbiguous` error for a call the spec
  accepts.
- 2026-12-23, the listed tests of a target run together, decided by the agent under the principles of Development, a
  gate short enough to run before every commit: `./ci` started cargo once per listed test, more than 1 100 starts a run.
  It now builds each target, runs its listed tests in one process and reads each result line. A pass counts only from a
  process that exited 0, so the tests that passed beside a failure run together once more without it, and each alone
  when that run fails too. A test without exactly one result line, missing, ignored, or lost to a test that aborted,
  exited or hung its process, runs alone as before. The tests of the targets `[package.metadata.ci] alone` names run
  alone, held by `cargo xtask trace` to be targets: the checklist's run `cargo xtask bench`, and two at once remove and
  read the same gungraun summaries, and determinism's each build a 1M-line corpus, more than `fence`'s memory holds at
  once. Every test runs alone where the wall-time clauses run, since a clause measured beside other tests is wrong, and
  in a phase gate's run, since a test may pass on state another left in the process: the one weakening, which a run
  outside a gate accepts. The batch is killed after 20 minutes and a lone test after 2 hours, which fails it, so a hang
  hides no other test. A target that does not build fails its own listed tests only. The first honesty rule read each
  result from the test's own run and now reads its result line. Rejected: one run over every target (a compile error
  would name none), and running a failed test again alone (it would hide a test that fails beside others).
- 2026-12-23, a bench run compiles once and counts once, decided by the agent under the principles of COMPILER_SPEC,
  Benchmarks and budgets, and of Development. `r378_bench_check_fails_planted_regression` took 700 to 800 s, nearly all
  of it compiling: each cargo call of `cargo xtask bench` compiled `cli` and the bench again in release, 30 to 60 s, up
  to 35 times a test. `crates/cli/build.rs` watched the whole `refs` directory of the repository, which every fetch and
  every commit in any worktree writes, and `GUNGRAUN_RUNNER`, which gungraun reads while it compiles, was set for some
  calls and not for others. The build script now watches `HEAD`, the index, the reflogs of `HEAD` and of the checked out
  branch, and that branch's own ref; for a packed branch without a reflog the directory its ref will appear in, and in a
  reftable repository the tables; and `bench` builds each bench once and runs its executable, the runner found on
  `PATH`. The counts of a run are taken side by side and kept by the hash of what they depend on, COMPILER_SPEC,
  Benchmarks and budgets, `std/` among it since a bench may read it as it runs, and xtask's own executable since it says
  how to count; a commit that leaves all of it unchanged keeps its counts. The bench gets no `LD_LIBRARY_PATH`: cargo's
  moved the stack and with it `codegen`'s count by 0.1%, LLVM hashing addresses. Measured: the uncached counts of all
  ten rows equal the kept ones, counted side by side and one at a time. `--check` still times each input once, about a
  second, since that run is what finds a row `not supported yet`. Rejected: a kept count for `cargo xtask bench` alone
  (nothing would measure afresh), and a lighter profile for the gate (it would gate a binary nobody ships).
- 2026-12-23, the parser differential and the edges it settled, decided by the agent under the principles of R-007 (one
  language, two parsers), R-027, R-066, R-067, R-192, R-219, R-240, R-241, R-255, R-257, R-262, R-269 and R-270.
  `crates/fuzz/src/grammar.rs` holds it: `tree_sitter_parse` gives the grammar's tree as flat arrays of named kinds,
  depths and byte ranges, a form's word after a block starting at its first non-blank byte, and `parse_compare` holds it
  to the hand parser's tree. Both accept or both refuse, and where both accept, their outlines are equal: one class and
  one byte range per node in pre-order, each symbol operator's fixity, and where each `mut` stands but a `let`'s, which
  like `pub` and an enum's `open` is a node of neither tree. What a grammar without spacing cannot decide the comparison
  decides from its tree and the source, never from the hand parser's: a chain's fixity, R-257, the word a chain holds,
  `f x! times { }`, a reserved label, an assignment as an operator. The class table names every kind of the grammar, so
  a new kind fails until it is placed. It skips an input only where the two disagree and an open question of `TODO.md`
  alone parts them: a run ending in `/`, a reserved word or an assignment after a block on its line, each written so
  that the question does not arise, after which the two must agree. It also skips nesting past R-378's bound, which the
  hand parser alone has. `tests/properties.rs` fails past one skip in a thousand mutated inputs, 15 in 100,000 measured,
  and below one accepted in four.
  Both parsers now read alike, the hand parser changed unless said: what stands whole, a `switch`, a form, a block, is
  no operand of a chain and takes no suffix, and a function literal is a type or a chain's last operand only with
  braces, its braceless body any one expression, a form among them, R-219; `=` and the compound assignments are never
  operators, whatever their spacing, and an assignment is a statement, a form's operand or, without its `;`, the end of
  a `quote`, R-255, R-269; an operator a `.` touches is postfix, `x!.bytes()`; a `$` between two symbols joins their
  run, `<$>`, R-192; `mut` follows a symbol operator; `distinct` takes prefix operators and no infix one; an `enum`
  takes no parameters; a function type's result may be a function type; a `limit` clause also follows a type's
  `requires`, R-067; a `const` names no bare literal, a declaration names no reserved word, and only a form's leading
  word takes a label; an `asm` operand is `in`, `out` or `inout` with a register, or `clobber`, R-241; an index holds
  one value, a tuple of one keeps its `,`, and `()` is an error; a mark touches its names, and `@single` and
  `@override_syntax` below the scope line take no arguments; a NUL or a byte that is no UTF-8 is `N0005` in a comment or
  a literal too. In a form a name after a word is the operand unless an operand that is no name follows it, `f a b.c`
  and `f a 3 { }`, a name after an operand is a word, a `[` after a space opens the captures of the form's block, `if
  ready [total] { }`, R-066, which the grammar lacked, and a prefixed literal after a block on its line is that name
  touching a string, an error. An operator's name is the expression its use would be, with holes for operands: its holes
  and not its spacing place its operators, `(_ ..)`, and `(_ + -> _)` or `( or _)` is `N0003`. Corrects the parser's
  edges of 2026-12-22 where a group of holes, symbols and reserved words in any order is an operator name, and the
  grammar's edges of that day where the summary starts at the loader's question.
  The two are known to differ still on a few malformed or unlikely inputs, 17 in a million mutations of the test suite's
  own programs and none in a million of generated ones. About half are a postfix or a nullary operator before a name
  inside a form, `f x! t y! u;` or `f let a := .. b { }`, which the grammar, reading no spacing, takes for an infix one;
  the rest are shapes met once each, as `const (ping {_} if) := f;`. The fuzz target reports each as a finding; the
  first kind needs a scanner that reads spacing, as `TODO.md`'s question on the grammar's tokens recommends one.
  Rejected: comparing acceptance alone (two trees of one text would pass), an outline read from the hand parser's words
  (the differential could not fail), and a skip wherever the source holds an open question's input (it would excuse
  every other disagreement beside it).
- 2026-12-23, `nya format` as a command, decided by the agent under the principles of R-004, R-336, R-337 and R-015: a
  path names a file or a directory; a directory is walked in path order for its `.nl` files, past `out/` and `vendor/`,
  R-228, hidden entries and symbolic links, each of which a path may still name; no path is the current directory, and a
  file reached twice, through `..` or a link too, is formatted once, under the path that reached it first. A path that
  does not exist, the empty one among them, or is no source file, and `-` beside another path, are usage errors, exit 2,
  every such path named and nothing written; a `.ni` or `.nc` file is one too until its phase, P5 and P8. Each file is
  one job that reads, parses, formats and, when the text differs, writes. The write is `FileSystem::replace`, a hidden
  file beside the target renamed onto it, so a failed write leaves the file as it was; the real one keeps the file's
  mode, follows a link to its file and refuses a read-only file. A failed read is `N0002`, exit 1, a failed write
  `N0028`, exit 3, a formatter fault exit 4. `+check` writes nothing and names each file that differs in one
  `difference` event of R-336 on standard output, `file`, `line` and `column` of the first differing byte, its `short`
  and `human` line `<file>:<line>:<column>: not formatted`, exit 1: a difference is no diagnostic, so it takes no code.
  Not decided here, a file with a syntax error: COMPILER_SPEC, Failure modes 4, has it left unchanged and named, exit 1,
  while the P1a text of Phases, "`nya format` never refuses a file", and the formatter's entry of 2026-12-22, which
  rejects refusing such a file, have the rest of it formatted; the command follows Failure modes 4 until the designer
  answers the question in `TODO.md`. The summary counts `errors`, `warnings` and `changed`, the files written or, under
  `+check`, to be written. `-` writes the formatted text alone to standard output, an `output` event in `json`, and only
  diagnostics for a source with errors; messages name it `<stdin>`, and output that does not write is exit 3, a pipe its
  reader closed excepted. `std/core.nl`'s precedence literal is laid out as R-004 breaks a list, one item per line.
  Rejected: writing in place through `write` (a full disk leaves half a file), a new code for a difference (a code names
  what is wrong with a program), and a difference as a plain line on standard error (a `json` reader would learn how
  many files differ, never which).

- 2026-12-23, seven P1a gate tests that contradicted a text or could pass or fail for a wrong reason, decided by the
  agent, under the principles of Development, a gate checking exactly the clauses its phase closes, each rehashed:
  - `r121_division_and_shift_trap_with_their_kinds` becomes `r121_division_traps_with_its_kind`: its case `left <<
    right` over two `u32` contradicted the designer's "R-116's `<< >>`, `<<=` and `>>=` land at P5" and the rejected
    "P1a declaring one-type shifts until P5". The `shift` check leaves P1a's R-121 for P5's, held there by
    `r116_shifts_discard_and_trap_past_the_width`. Phases, P1a and P5.
  - `r294_each_o0_target_machine_selects_fastisel_and_never_globalisel` built one file for the three `none` targets,
    against R-008, "A single file builds for every target but `none`"; it holds the nine others.
  - `r262_literals_within_and_past_the_value_bounds_are_one_error_at_the_literal` gave its literals past the bounds the
    type `u64`, whose range refuses them without any bound; `1e-40000` into `f64` joins them, which only the bound
    refuses, since `1e-30000` rounds to zero there. The upper bounds show alone only in an untyped constant, R-261's at
    P2 and P3. `1e40000` replaces `1e100001`, the bound counting the binary exponent.
  - `r221_angle_brackets_stand_only_in_operators` asked for one error per comparison covering its operator, both in one
    run, which no requirement of P1a says; it asks that each comparison alone be refused and that every error lie within
    a comparison and not be the syntax error of a missing operand.
  - `r198_type_containing_itself_by_value_is_one_cycle_error` and
    `r198_cycle_reported_once_from_its_smallest_key_under_any_schedule` passed for an error at the declaration's name,
    against R-198, "Its primary span is the use through which that step needs the next ... and each other step's use is
    a secondary span"; they compare the spans' places and text.
  - `r015_files_parse_and_functions_generate_code_in_parallel` failed a correct compiler whose workers a busy host woke
    late; its files parse for longer and it builds afresh, at most 16 times, until each stage has shown two spans at
    once on two threads, which a compiler running them one by one never does.
  Reverses the entries of 2026-12-22 that name `shift` in P1a's part of R-121, and the frozen text of the seven tests.
  Rejected: spans counted under the `SimulatedExecutor` (it runs every job on one thread, so it shows no parallel run).
- 2026-12-23, template expansion of `std/core`'s forms, decided by the agent under the principles of R-268, R-270,
  R-271, R-275 and COMPILER_SPEC, Incremental model and queries. The database keeps per declaration its uses, each a
  piece of the declaration's copy, a template copy and the operands, never a second tree; `expand::expanded_build`
  writes the core tree for each reader, a `DeclarationSyntax` with an origin per token and the target of every `break`
  and `continue`. A template copy is interned by its declaration and 2 bits per operand: a block, an expression, or one
  that needs parentheses under a tighter operator; for a pattern whether it binds none, one or several names. Where the
  specs are silent:
  - a quote of one statement stands as that statement in its use's place, and one of several is a block there, so
    `for`'s `walk` ends with its loop;
  - an operand that is a block takes the place of a quote's block holding its splice alone, so `{ $then }` is the user's
    block, its braces at the user's lines;
  - without a label the loop's fresh one is its expansion's mark; `for`'s second label, R-230, is its binding when that
    is one name;
  - a `meta.Pattern` operand is the pattern in a `case` and in any other place the names it binds: one as itself,
    several as a tuple, none as nothing, so `let $binding := switch $value { case $binding { $binding } case _ {
    $otherwise } };` is `let ... else` and its names are the statement's own;
  - a `meta.Code` operand spliced as a guard gives one condition per top-level `and`, R-276, a later `let pattern :=
    value` of the form among them;
  - a statement whose form became a `switch` or a block keeps its `;` in the core tree, where alone one may stand behind
    a block, R-027: it says that what stood there is discarded, so a block has a value in the core exactly where it has
    one as written, R-061;
  - the `else` of a `let` ends its path, R-212, which only the checker can tell, knowing the calls that do not return:
    the core tree names that block and the place of the `else`, `Expanded::let_elses`, and the checker reports a path
    through its end there;
  - `and`, `or` and `not` bind loosest but for assignment, R-269, so they split the flat chain at its last `and` or
    `or`, and a chain holding both stays as written for the fold's error;
  - an `else` takes a block or another `if`, R-061, by the expansion's own check until P5 brings the `requires` that
    says so; the core tree nests at most 2 048 levels, past which the use is `N0004`;
  - in `.{ name }` a pattern's bare name binds the field; elsewhere it is a constant's where a `const` of an enclosing
    block, of its file, one a pattern of an import declares or a public one of `std/core` has the name, R-212, and is
    bound otherwise; one an enclosing function takes as `$name` waits for P5, which tells a value from a type.
  The stage's fuzz target is `expand`, which holds the core tree to its own text and runs it beside the body as written
  in the reference evaluator, `crates/fuzz/src/evaluate.rs`; `hygiene` and `expansion` need the checker's names and the
  lowering. Its budget is the 25 853 378 instructions measured over 1 200 lines holding 1 000 uses.
  Rejected: keeping the expanded tree (431 MB against 120 MB, Budgets), nesting the statements after a `let ... else` in
  its `case` (one level per statement, past the nesting bound in a long function), and a label the compiler adds by the
  form's name.
- 2026-12-23, a `$` label, by the designer: `loop:$label { ... }` is legal inside a `quote` only and an error outside
  one, R-230, R-284, the label the operand after `:` in the pattern, `(while:_ _ {_})`, typed `meta.Code`. A bound's
  `$name` in a `limit` clause is held to the same.
- 2026-12-23, user templates at P1b, by the designer: an operator a user scope declares whose body is one `quote`
  expands through the instantiator `std/core`'s do, R-268, R-271, R-192, R-270, and a user macro that runs code stays
  at P5. It brings three clauses of P1b's R-268 and R-271 to where a program shows them: an eager operand spliced
  twice runs once, a lazy one twice, and a free name is the template's scope's. Rejected: moving the clauses to P5,
  and a `std/core` form written for a test. Decided by the agent under the principles of the same requirements:
  - a form of a quote expands in the core tree the pass before wrote, until none is left, each expansion keeping the one
    whose template wrote its use, so a name's mark stays one id and the chain of marks is that of the expansions;
  - an eager operand is spliced in place where it is the only one, spliced once, always evaluated and before anything
    else, as in every template of `std/core`: only what is known to run nothing, a name, a literal, a pattern or what is
    around the splice, may stand before it, any other kind of node taking the temporary, and a pattern outside a
    pattern, where it reads the names it binds, which the operand may write; otherwise each eager operand is
    a `let` of the expansion before the quote, in the written order, `Expanded::temporaries`, which the checker binds as
    a place where the operand is one;
  - a quote of one `let`, `return` or other statement stands for the statement its use is, so what it declares is seen
    after it, and is a block where the use is a value; a form ending in `;`, as R-027 wants it, is such a statement,
    since it may declare;
  - every use of a template on a cycle, or of one that is wrong itself, stays as written without an error of its own;
  - a pattern operand is the pattern wherever the quote reads one, a `case`, a `let` entry or a form's own pattern, and
    the names it binds anywhere else, an argument or a statement among them, `{}` where it binds none;
  - conditions handed on, a `let` entry among them, join the entries of the condition or guard they are spliced into,
    R-276, and are the operator `and` anywhere else, where a `let` among them is an error;
  - an `else` takes what an `if` became and never what another form did, whatever its template wrote, R-061;
  - a jump in a loop's own `limit` bound leaves the loop around it, the bound being evaluated before the loop, R-067;
  - doubling is bounded as nesting is: more than 1 048 576 tokens, or 16 times the declaration's own when that is more,
    written by the passes over a declaration together is `N0004`, so a chain of templates that each only hand their
    operand on is bounded too, one pass writing the whole declaration for each. The bound is each declaration's: a
    program of many that each reach it takes that much time for each, and the memory of one tree per thread, since an
    expansion keeps its uses and never its tree;
  - what P2 or P5 brings ends the run as not supported where it is used: two visible declarations of one shape, a user
    form led by a reserved word, a plain function as a form's operator, a parameter known at compile time, `requires`, a
    `quote` in a `quote`, a quote or a temporary's type that names what a `$T` binds; and a chain with a symbol of the
    program's own waits for the fold.
- 2026-12-23, the spans of a cycle of templates, decided by the agent under the principles of R-198: the gate test
  `r275_an_expansion_that_needs_itself_is_one_cycle_error` expected the error at a definition on the cycle, line 5 or 9,
  while R-198 puts the primary span on the use through which the first step needs the next, with one secondary span per
  other step. The requirement wins: the test expects the uses, lines 6 and 10, and its hash is written again. The first
  step is the one with the smallest stable key. A step in another file is named there: a cached diagnostic holds the
  other declaration and a place in its copy, `database::declaration_file_id`, made a file's when it is shown. Rejected:
  the definition's span, which leaves the reader to find the use.
- 2026-12-23, a second budget for the expansion, decided by the agent under the principles of R-378 and Development, a
  budget never rising because its input changed: `[bench.expand_nested]` in `benches/budgets.toml` holds the expansion
  of 1 209 body lines whose 93 functions each also use a template of the program's own whose quote holds a form,
  37 336 709 instructions. The `expand` row keeps its input, `std/core`'s forms alone, and its 25 853 378. The two
  differ by what a second pass costs: a form that a quote brings expands in the tree the pass before wrote, and a pass
  reads and writes the whole declaration, so one nested use has its function written twice, mostly as copied runs. A
  pass over a tree nothing is copied from finds the parents alone, and what a pass placed moves with its run, without
  which the row measured 48 050 511. Rejected: the new input under the old row (no later run could be compared with an
  earlier one), and expanding a template's own forms once in its interned copy, which would save the second pass where
  the inner form needs nothing of the use, but gives one name two ways to its mark, and the marks are what hygiene,
  R-271, and the chain of a diagnostic, R-272, read; it is the first thing to try should real programs spend their time
  there. `-compiler_dump expand` also names, per function, the loop each `break` and `continue` leaves and each `else`
  of a `let` that must leave, as the fields `jumps` and `let_elses`, since the core's text alone shows neither.

- 2026-12-23, test programs that broke R-122 and R-027, decided by the designer: both rules stay as they are and the
  programs change, their text alone, no assertion's meaning. Both parsers accept every changed program.
  - `tail` is reserved, R-122, so no program names anything so.
    `r257_spacing_decides_fixity_of_ranges_and_unspaced_runs_are_infix` names its local `last`, `rest` being taken
    there; `r107_string_slices_by_byte_range_and_has_no_integer_index` its function `rest`; the program of
    `r217_iter_adapters_and_consumers_compose_and_run_only_when_pulled` its local `rest`; the field `last` stands in the
    program of `r080_compile_time_layout_and_floats_agree_with_the_executable` and in the memory program of
    `tests/fuzz/executors.rs`, which `r042_executors_agree_on_the_edge_value_corpus` runs. In the golden document
    `s07_property_rejected_share_over_half_fails` names its parameter `last`, and
    `s04_clone_deep_copies_tree_into_arena`, `s06_induced_coinductive_sendable`, `s20_persistent_list_counts`,
    `s25_optional_self_pointer_list` name their local `rest`.
  - A `;` after an `asm` block that stands as a statement is a parse error, R-027; the golden document drops it in
    `s09_clobber_memory_fence_runs`, `s09_pointer_operand_cache_clean_checks`, `s09_two_bad_blocks_two_errors`,
    `s09_wasm64_block_error`, `s09_wasm64_block_error_on_host`, `s09_wasm64_block_in_switch_arm_error`,
    `s11_tail_interrupt_callee`, `s21_aarch64_vector_section_builds`, `s21_interrupt_aarch64_error`,
    `s21_interrupt_riscv64_builds`, `s21_interrupt_x86_64_linux_runs`, `s21_interrupt_x86_64_source_on_aarch64_error`,
    `s21_interrupt_x86_64_windows_builds`, `s21_naked_body_not_one_asm_error`, `s21_naked_call_aarch64_runs`,
    `s21_naked_call_riscv64_runs`, `s21_naked_call_x86_64_runs`, `s21_naked_has_no_callees`,
    `s21_naked_per_architecture_checks`, `s21_naked_unknown_mnemonic_error`, `s21_naked_wasm64_web_error`,
    `s21_naked_written_convention_error`, `s21_none_single_file_riscv64_error` and `s22_r285_web_asm_wasm64_rejected`.
  - `return`, `continue` and `break` end with `;`, R-027: `s11_noreturn_return_as_branch_value`,
    `s11_noreturn_continue_break_as_branch_value`, `r271_break_in_code_operand_reaches_caller_loop` and
    `r060_return_break_and_continue_are_noreturn_values` gain it.
  - `quote` is reserved, R-122: `s13_char_escape_values` names its local `double_quote`.
  No recorded span moves. The hashes of the first two functions and of the last two tests change; the other programs
  stand in constants and helpers outside their functions' tokens. Reverses the frozen text of those programs. Rejected:
  `tail` reserved only as a form's leading word, `asm` exempt from R-027's list, and a `noreturn` statement ending a
  block without its `;`.

- 2026-12-23, conditions and `let`s in any order, by the designer: the entries of an `if`'s condition, plain ones and
  `let pattern := value`, stand in any order, joined by `and` alone, and run left to right up to the first that fails; a
  name a `let` binds is seen by the entries after it and by the body; beside a `let`, `or` and `not` over it stay an
  error, since the name could be unbound. `while` follows the same rule, R-276, R-275. `std/core` declares
  `(if _ and _ {_})`, its `else`, and `(while _ and _ {_})` with its label and its `limit`, which a condition holding a
  `let` after a plain entry uses: `case true` guarded by the entries after the first, and one `case _`, so the core
  grows by an entry and never by a copy of the `else`. Rejected: an error that sends the condition after the `let` or
  into an outer `if`, and nested `switch`es, which would copy the `else` once per entry.

- 2026-12-23, the harness review's gaps, decided by the agent under the principles of R-378, R-337 and COMPILER_SPEC,
  Deterministic simulation with seeds and faults and The crash funnel: the `SimulatedExecutor` moves the platform's
  virtual clock on by 1 us as each job starts, a fixed step, so a schedule's draws stay as they were and the spans of a
  simulated run are ordered in time; a real clock ignores it. A job's panic travels as its record, message, location and
  stacks, the payload the waiting thread resumes, so `nya build`'s codegen jobs crash through the funnel as `nya
  check`'s do; a bare `Executor::run` raises the panic caught first in time, and `jobs::map` alone promises item order,
  for a panic and for `not_supported` alike. The crash report lists the path and xxh3 of every file read in the run's
  trace session, hashed at the read. `-compiler_threads` above 255 is a usage error and a host with more threads runs
  255 workers, since a trace session records 256 threads and drops the events of any further one. `watched_run` judges a
  hang from its first look that saw the call running, a lower bound, so a loaded machine's stall is no finding.
  Rejected: a seeded clock step (a second draw per job that shows nothing the schedule does not), a stable order for a
  bare run's panics (a spawn path kept per job for what `map` already gives), and hashing the inputs when the report is
  written (the file may have changed since the read).

- 2026-12-23, arrays, slices, ranges and the instances behind them, decided by the agent under the principles of R-277
  (`std` types, never compiler ones), R-278, R-337 and R-381 (a query per declaration): an instance of a generic is its
  declaration and its arguments, interned, and `declaration_layout`, `body_check` and `function_code` take one, so a
  declaration without parameters is its only instance. Until P5's generic checker a generic function's body is checked
  once per instance the program reaches, and one nothing reaches is not checked; `requires` reads `T: Shape` over a
  shape of attached functions, `T != b1` and `meta.kind(T) is .pointer`, joined by `and`, and reports P5 for any other
  entry. An instance is generated in the module of the first file, in load order, that reaches it.
  `(_ ..)` returns `RangeFrom(T)`, which holds a start alone, since a `Range(T)` would need the largest `T`; its walk
  ends in the `overflow` trap past it. `(.. _)` is a `Range(T)` from 0 and so takes an integer type. An index becomes a `u64` by
  its type's `offset`, a negative one landing past any count, so `bound` compares once for an element.
  `convert_wrap` takes an integer of the same width too, `s64` to `u64`, whose low bits are all of its own; it still
  never widens. `b1` is a scalar of the checker from P1b, a byte where it stands alone, for R-277's packed arrays; its
  fields, R-239, stay P6's and its conversions with `b8`, R-115, P2's. A field named like one of its type's parameters
  is `N0030`. Rejected: an `end: ?T` in `Range` (each step of a walk would test it), indexing as rows of the
  checker (R-277), and a bounds check in the lowering.

- 2026-12-23, ranges, in `std/core`. R-278. The type of `(..)` is `RangeFull`, ruled by the coordinator, in place of a
  `Range(u64)` with the largest end, which every reader would have to know as "no end". That a range whose start is past
  its end traps when it indexes and walks as nothing stood already; that it holds for `..=` too, `values[0..=-1]`
  included, is decided by the agent, under the principles of R-121. No golden case changes. Rejected: an inclusive range
  that is empty one step below its start (the only spelling of an empty inclusive run, and reachable for signed indices
  alone). The gate test `r278_range_literals_take_one_type_from_their_operands` held `let all: Range(u64) = ..;` and
  holds `let all: RangeFull = ..;` by the same ruling.

- 2026-12-23, the full range in the gate test `r257_spacing_decides_fixity_of_ranges_and_unspaced_runs_are_infix`,
  decided by the agent under the coordinator's rule that a test program which breaks a decided rule is changed. Its
  `counts` took each `..` as a `Range(u64)` and takes a `RangeFull`, R-278. Its case `values[(..)]` read a value where
  R-192 and R-257 read the name of the operator `(..)`, and is `values[..]`, which the test held already, so the two
  are one. The nullary `..` after an opening parenthesis, which that case alone held, stands in `counts(..,..,values,..)`
  beside the one between commas and the one before a closing parenthesis. No other case changes.

- 2026-12-24, the budget of `[stage.outline]` is 19 instructions per byte of `std/core`, decided by the designer, in
  place of a total of 716,892, with the margin of 10% every row has. The bench reads the outline of `std/core`, one pass
  over its bytes, so its count grows with the file: when `std/core` grew from 38,304 to 42,299 bytes it rose to 785,135,
  9.5% over a total that fails at 10%, and the next addition would have failed. That is 18.6 instructions per byte,
  where the total was 18.7 for each byte before. Accepted with it: long comments in `std/core` buy room, as in
  `[stage.query]`. `query` and `outline` alone are budgeted per byte, every other row keeps its total. COMPILER_SPEC,
  Benchmarks and budgets.
- 2026-12-24, the budget of `[stage.query]` is 653 instructions per byte of `std/`, decided by the designer, in place of
  a total of 18,414,664. The bench asks the names and types of every declaration of `std/`, so it grows with `std/`, and
  no program pays for it. Counted on 2026-12-24: 17,814,955 on master, 18,642,686 for the code that reads `std/`
  declaration by declaration over master's `std/core`, 26,047,801 over the one with slices and ranges. The bench read
  28,212 bytes on master and reads 40,809 with them, so that is 631 instructions per byte and 638. 653 over the 28,212
  bytes is as strict as the total was. Accepted with it: a byte of a comment counts as any other, so long comments in
  `std/` buy some room. Rejected: a higher total (the next addition to `std/core` asks for it again) and a budget per
  declaration (declarations differ in size: with slices the cost of one rose by 4.2%, that of a byte by 1.1%). Every
  other row keeps its total. COMPILER_SPEC, Benchmarks and budgets.
- 2026-12-23, a build checks the declarations of `std/` its program reaches, decided by the designer for functions and
  extended by the designer on 2026-12-24 to every declaration, types and constants among them, and to syntax errors. A
  program's own files are always checked whole; a declaration of `std/` is checked once the program reaches it; `nya
  check` on a file of `std/` and the project's own tests still check that file whole. Accepted with it: a mistake in a
  declaration of `std/` that a program does not use, a syntax error too, no longer shows in its build. LANGUAGE_SPEC's
  "Every build checks the whole program for its own target" says so.
- 2026-12-23, `std/` read declaration by declaration, decided by the agent under the principles of R-381 and R-142 and
  within the entry above: the cost of a check follows what a program uses of `std/` and not what the prelude holds,
  since `std/` grows many times over and no budget is raised to pass. A file of `std/` is outlined, COMPILER_SPEC,
  Packages and the loader, and a declaration is parsed, typed and checked at its first use. What every program reads
  stays every program's to report: an import, the constants of groups or the first operator of a symbol and mark that
  does not parse leaves how a chain folds unknown. A name looked up is noted in a set beside salsa, which keeps it after
  the edit that removed its last use, so an edit that finds a mistaken or unchecked name there has every lookup verified
  and noted again. Rejected for it: salsa's accumulators, which panic below the `cycle_result` of R-198, and, on
  2026-12-24, the second database first built here, which read the program up to five times over for a mistake or a form
  of a later phase in `std/`. A declaration of `std/` has the hash of its whole name as its key's signature and its
  place among the declarations of that name as its ordinal, so an overload added before another moves it. Rejected: an
  outline kept on disk or built into the compiler (a second source of what `std/` says, to be kept in step, for the 2% a
  pass costs), and a pass that trusts the formatter's indentation (an unformatted file would be misread in silence).

- 2026-12-23, edges of the parser, the formatter and the renderer a review found, decided by the agent under the
  principles of R-027, R-122, R-140, R-141, R-142, R-238 and R-270: the `;` after a statement that ends in a block is
  `N0003` at it with a `certain` edit deleting it, the statement keeping the token, so the rest of the block parses.
  After a form with a name or a `with` next on the `}`'s line, `if a { }; go();`, the edit puts a line break in the
  `;`'s place, since that name would otherwise go on with the form. Before an `else` or `in` there the deleted `;` lets
  the form go on, so that word is no second error. Each such `;` is an error of its own, whatever else failed inside the
  statement's blocks or before them, but where the parser cannot know that the block is the form's own, R-142: a form
  took it right where an operand was missing, `if a { } else x = { 1 };` with its parentheses left out, or after a token
  that does not lex, or the block went with the rest of an unclosed bracket, `if a[1 { b(); };`. `N0001`'s `;` after
  `scope <name>` is `certain` where the name's line or the file ends, `suggested` before a declaration, a mark or a tag
  on it, and not offered before anything else, `scope my-file;` being a mistyped name that an insert would cut; the rest
  of such a line up to its `;` is one error node without a second diagnostic. `N0001` puts the scope line above the
  first `///` below the file's `//!`, so that comment still documents its declaration. A function type anywhere in
  another's result, `-> ?fn(x: u32) -> u32 {` as `-> fn(x: u32) {`, takes no body, `requires` or `limit`, R-240, all
  three being the outer function's. In a form `with` is a word like `in` and `else`, R-270's list of nesting words
  leaving it out, so it stands after an operand or a block and never right after a name that would be a word, `f with a
  { }`; in a `switch`'s scrutinee and a pattern it opens a form as every reserved leading word does. A field number may
  stand apart from its `.` as a field name may, `pair. 1`, R-262. The tree-sitter grammar reads all of these alike. The
  formatter gives a broken index no trailing comma, since an index holds one value. The human form prints as `-` lines
  the whole lines an edit deletes and those it leaves blank, and a help several edits share once. Rejected: a scope line
  put between a `///` and its declaration (`N0006`'s own certain fix then turned the documentation into the file's), the
  block after `-> fn(x: u32) -> u32` read as the inner function's (the outer one had no body), and silence about a `;`
  after any failed statement (an error inside a block hid the independent one after it).

- 2026-12-23, the statement after a form's block, R-270, and the clause after a result, R-240, decided by the designer.
  R-270's rule stays: a name after a block on the closing `}`'s line continues the form. Its example, which said that
  `if a { b } c = 1;` ends the form before `c`, now stands on two lines. The hand parser follows the rule and reports
  the one-line text at the name with a certain line break, where the form is a statement; a form that is a value ends
  there, as what holds it reports, and a form that assigns itself, `with x = 1 { b } y = 2 { c }`, gets no such fix. The
  parser differential no longer skips an assignment after a block, both parsers refusing it. A clause after a signature
  belongs to the function: a type in result position, after prefix operators and `distinct` too, takes no `requires` or
  `limit` of its own, and one that needs it stands in a `const` or in parentheses. Everywhere else a type keeps its
  clauses. Rejected: a name on the `}`'s line ending the form when an assignment follows it, which the grammar could
  read only through an external scanner, and the clause belonging to the nearest type, which hides what a caller must
  bring. No hashed test changes.

- 2026-12-23, floats in one phase, decided by the designer. `f32` and `f64` land at P3 with R-043, so every float clause
  of R-116 and R-261 moves there from P2: the operators over floats, IEEE 754 division and negation, the missing `%`,
  and an untyped float literal's default. `r116_float_division_and_negation_follow_ieee_754`,
  `r116_float_operators_check_and_floats_take_no_remainder` and
  `r261_untyped_literal_defaults_to_s32_and_f64_where_nothing_decides` move with their hashes unchanged, and so do the
  golden cases that need a float operator or test one, `s06_distinct_add_same_type`, `s06_distinct_meters_per`,
  `s06_distinct_parameter_error`, `s06_distinct_sibling_attachment_error`, `s13_untyped_float_division_by_zero_error`,
  `s13_untyped_float_remainder_error`, `s15_float_remainder_refused` and
  `s15_untyped_division_by_zero_and_float_remainder`. A P2 case that only holds a float literal, R-262, or whose error
  stands without a float operator, `s06_distinct_siblings_mix_error`, `s06_distinct_base_mix_error` and
  `s15_operand_join_fails`, stays, P1a's checker already knowing both types for literals. The frozen P2 tests that hold
  float lines among others are a question of `TODO.md`. Reverses P2's Plan row for both requirements. Rejected: `f32`
  and `f64` with their operators at P2, R-043 keeping the conversions, which splits floats over two phases.

- 2026-12-23, the shipped C libraries, decided by the designer: `nya` provides, both precompiled and with bindings,
  Box2D, Box3D, curl, SDL with its image, mixer and ttf libraries, SQLite with sqlean, sqlite-vec and SQLCipher, ufbx,
  Lua, raylib and Steam, and if needed Monocypher, LibTomCrypt and lz4, with nyangine read for its build options; and
  std and bindings come now, whatever wraps SDL or is made for games later. R-403 to R-405, R-407, R-011, R-013, R-057,
  R-130, R-227, R-233, R-285, R-302, P8, P11, P12. Reverses R-013's claim that nyangine's C vendors build from source
  for every target: on `none` and `wasm64-web` C compiles without a C library, and SDL, LuaJIT, SQLite, curl and Box2D
  each need one. Reverses SDL as a git package in the project layout. The designer took the agent's draft whole but for
  curl's certificates and the import's name.
  - Pins, nyangine's at its 3c3418d86, and licences: Box2D 956ce4e1e8ac, MIT; Box3D 8fda30e5a2c1, MIT, before its 1.0;
    curl 1845ae1b8c0e, the curl licence; SDL fef0d2440f52, on the way to 3.6, Zlib; SDL_image 1502162cf5f1, SDL_mixer
    df66ae893c91 and SDL_ttf e7cf7ceeb41f, Zlib, with Opus, Ogg and opusfile BSD-3-Clause, FreeType under the FTL and
    HarfBuzz under the Old MIT licence; SQLCipher 355d4db92d34, 4.20.0 over SQLite 3.54.1, BSD-3-Clause; sqlean
    71e76250c7c5, MIT; sqlite-vec 04d28bd21773, an alpha, Apache-2.0 or MIT; ufbx fcc5d6ba444c, MIT or public domain;
    LuaJIT c6ffc141a876, MIT; Monocypher 1830c06d5910, BSD-2-Clause or CC0-1.0; LibTomCrypt 6c6d5104de66, Unlicense;
    lz4 0774d05537f9, BSD-2-Clause for `lib/`. Not in nyangine, from their own pages: raylib 6.2, Zlib; Mbed TLS 4.1
    LTS, Apache-2.0 or GPL-2.0-or-later, supported to March 2029 at least where 3.6 ends in March 2027; Lua 5.5.1, MIT.
    The first pin of each is a release where one holds what the pin needs.
  - Size, nyangine's archives at `-O2` without symbols of their own: 24.3 MB for `linux` on `x86_64` against glibc 2.31
    and 23.9 MB for `windows`, 6.2 MB of the first after `zstd -10`. With raylib, 2.8 and 2.2 MB measured from its
    release, and Mbed TLS, 1.7 MB as Debian builds it, about 29 and 26 MB. nyangine's options are cut down, so the
    shipped ones are larger, and no other target was measured: over the eleven full sets of archives R-403's table asks
    for, the small ones of `none` and web left out, 230 to 300 MB, 60 to 80 MB compressed, is an estimate from these
    two.
  - Options nyangine cuts that a general user wants, so they are on: curl's WebSocket, MIME, netrc, HSTS,
    alt-svc and DoH code and every protocol its shipped libraries carry; SDL's camera, haptic, OpenGL and software
    blitters; SDL_image's saving and its small formats; SQLite's FTS5, R-Tree and sessions; ufbx's subdivision,
    tessellation and scene evaluation; Box2D's and Box3D's 128 worlds, where nyangine sets 8 to save 0.3 and 0.6 MB of
    zeroed memory. nyangine's AVX2 for Box2D and sqlite-vec is off, since the baseline is plain `x86_64`. Kept from it:
    `-O2`, `-O3` having added 0.85 MB on Linux for no gain, sections per function, and the mapped build path. raylib's
    clipboard images are off on Linux, since that code alone calls `libX11` directly.
  - Left out for now, each needing a library more: WebP, TIFF, AVIF and JPEG XL in SDL_image, HTTP/2 in curl, sqlean's
    regular expressions, which bring PCRE2, and colour SVG glyphs in SDL_ttf.
  - The import is the library's name alone, `scope "sdl"`, the designer's words: "bindings should live in scope "NAME"
    instead of scope "std/c/NAME"", and "not just reserved names, but like that name is used, so another usage will just
    not compile". So R-021's error for two scopes of one name in a directory now covers what an import's first segment
    can name, for any two, `std` included, for which no text said what happens. Rejected by the designer: `scope
    "std/c/<name>"`, the draft's, and a list of reserved names. Rejected with them: an error only where something
    imports the name (adding an import would change what the name means), and one of the two winning silently.
  - Taken: archives prebuilt per target and a check that they rebuild to the same bytes; nothing of Steam's shipped,
    `nya bind` running over the developer's own SDK; one SQLite archive from SQLCipher's tree, sqlean and sqlite-vec
    inside; LGPL parts refused; SDL not on `android` yet, since R-300's program has no Java; SDL and raylib in dynamic
    Linux programs alone; two libraries sharing a symbol a named error, which costs nobody much, a program using either
    raylib or SDL.
  - curl's certificates, R-407: the designer refused a program having to name them. The list is Go's `crypto/x509`'s,
    with Android 14's directory before the older one and without the user's own authorities, which Android gives no app
    by default. The search sits in the archive, one file and one patch where curl's Mbed TLS backend loads certificates,
    since a binding holds no code and curl's own build takes a single path. Rejected: a wrapper in `std` that sets the
    option (a raw call would fail without it), `CURL_CA_BUNDLE` fixed at the archive's build (one distribution's path),
    Mozilla's list shipped (it ages with the executable), and adding the system's certificates to the program's own (a
    pinned authority would no longer be the only one).
  - The cut: `std` and bindings now, the engine later, one table in The standard library. `window`, the GPU device,
    `audio`, `input`, `synth`, `dice` and `savediff` are the engine's, P12, with `world`, `physics` and `asset`, which
    shrinks P11; `net`, `http`, `db` and `workflow` stay at P11. The guiding principle, the designer's words: "for now
    we keep it similar to Odin, where we just have the language with all of the batteries, and you choose what to do
    with it." Reverses `std/window`, `std/audio` and `std/gpu` as platform modules, R-130, R-285, whose refusal of a
    buffer over 2 GB goes to the engine's GPU device with it.
  - The engine beside `std`, the designer's words: "This repository here will host both the compiler as well as the
    standard library as well as the engine, by the way, because the engine will be shipped along the language." So an
    engine module is no `std` module, R-176, R-191, R-206, Porting the engine. Keeps the one repository; reverses the
    engine becoming `std`, 2026-12-18 and 2026-12-19. Where its modules lie and how a program imports them is decided
    below, where the engine's modules live. `std` itself is "the standard library of Nyangine, except that many things
    are just not needed anymore because of the new language".
  - Lua: nyangine uses LuaJIT, which has no `riscv64` or WebAssembly backend, so a program for every
    architecture of `linux`, `windows` and `android` needs PUC Lua, and both ship; neither exists on `none` or web.
  - Rejected: building each library from source in the user's build (minutes on the first build, and SDL, LuaJIT and
    SQLCipher generate sources with tools a user would install), checking the archives in (hundreds of megabytes per
    pin change), calling each upstream's `cmake` (a host tool per library, and archives that differ per host), OpenSSL
    for curl (its Perl build and its size), and shipping Steam's library or headers (the SDK agreement, R-405).
- 2026-12-23, shaders and SDL's GPU API, decided by the designer: "our shader system should work with SDL GPU API". Held
  against `SDL_gpu.h` and `src/gpu` of SDL fef0d2440f52. R-406, R-090 to R-094, R-096, R-097, COMPILER_SPEC, The
  SPIR-V backend. Added: SDL's sets, bindings, registers and slot limits, which no text stated, and compute's half of
  `gpu.shader_info`. Reverses three things that cannot work there:
  - the Vulkan 1.1 memory model: SDL creates a Vulkan 1.0 instance and device unless a program passes its own options;
  - `DenormPreserve`, for the same reason: the float controls are an extension SDL does not enable, so bitwise equality
    holds only on a device that keeps denormals unasked;
  - the GPU error buffer in vertex and fragment shaders: SDL has buffer usages for graphics reads, compute reads and
    compute writes and none for graphics writes.
  Taken with them: a trap in those two stages ends the invocation unreported, R-091; `n` is SDL's slot, R-092; the marks
  `@gpu.sampler(n)` and `@gpu.texture(n)`; and the added fields of `gpu.pipeline` and `gpu.shader_info`, R-093, R-096.
  `std/gpu` hands no SPIR-V to a device on a hot reload any more, R-097: the program recreates its pipeline, and from
  P12 the engine does.
  The golden cases `s31_shader_info_compile_time` and `s31_shader_info_counts_by_name` read `@gpu.storage(0)` where they
  read `(1)`; no assertion of theirs changes. `gpu.trap_read` and the texel format of `@gpu.texture` are decided
  below. SDL has no WebGPU backend, only Vulkan, Direct3D 12 and Metal, so on `wasm64-web` something else
  drives WebGPU; that belongs to the engine's GPU device, which is later, and is not designed here. Rejected: raising
  SDL's device to Vulkan 1.1 or more through its options (every program would have to pass them, and older devices drop
  out), a mark that states set and binding by hand (two places for one fact), and an extra colour target carrying a
  fragment's trap (it takes one of the program's eight and changes its pipeline).
- 2026-12-23, crashes on the terminal, decided by the designer: "crashes are terminal only. The engine will later
  override the crash handler". R-121, R-164, R-208, P8, P10. The report on the terminal and in its file stays; the crash
  viewer window, `crash.viewer_spawn` and `crash.can_draw` leave the language for good, and `nya crash` renders a report
  whole. The one point where a program or an engine puts in its own handler is the mark the language already has,
  `@crash_handler`, R-121: it replaces the default, never the capture before it, which keeps its preallocated memory and
  raw system calls, so no new form is needed. The golden case `s13_crash_is_sound_without_window` becomes
  `s13_crash_checked_trap_is_sound` and prints `true` alone. No frozen hash changes, since the golden document's cases
  stand outside every frozen function's tokens. Reverses the crash handler that draws, `crash.viewer_spawn` and
  `crash.can_draw`, 2026-12-20 to 2026-12-22, and the viewer in the gates of P8 and P10. Rejected: a run time hook in
  the context (dropped before, R-200, since a trap may come from a broken context), and a viewer kept for the engine
  alone (the engine writes its own).
- 2026-12-23, the fold's queries, names and errors, decided by the agent under the principles of R-269, R-258, R-257,
  R-336 and R-380: `file_precedence(file)` stands between the declarations' copies and `precedence_table(program)`, so a
  body edit reads no operator head again. A relation or a mark's `.name` means the file's own group, then `std/core`'s,
  as every name resolves, and `scope.name` a `pub` literal's group in the imported scope. Two operators only parentheses
  order, their groups unrelated or a grouped prefix or postfix beside a tighter operator, are `N0023`; a group literal
  or an operator's group the graph refuses is `N0024`, a cycle at the entry whose relation closes it. A symbol's one
  group holds across its fixities, `(+++ _)` in one and `(_ +++ _)` in another an error naming both, and a prefix or a
  postfix may join none, prefix `-`; one `std/core` leaves without a group keeps none in the whole program, so a later
  mark on it is `N0024` at the mark, since a library would otherwise regroup every file's `-a * b`. An operator bound to
  a named function, `const (_ <+> _) := join;`, joins its mark's group as any other: the fold reads the name and the
  mark, and typing judges the value, which R-192 now says. A chain gives one error at most, at the first operator that
  shows it, and has no tree. The parentheses of a prefix or a postfix are a certain edit where one operand alone can
  stand in them and the chain then folds, `a == (not b)`, and a suggested one elsewhere, `a == not b and c`; those
  between unrelated groups are always suggested, since two readings parse. The fold reports an infix run nothing
  declares as `N0015`, with the edit that spaces `x=-1` into `x = -1`, certain where the chain then folds and nothing
  else is as likely meant. So a split is suggested whose prefix is `&` or `*`, `a&&b` and `a**b` being other languages'
  operators, but after an assignment, `x=&y`; one that makes a whole statement a comparison, `x<-1;`; and one into an
  assignment where none stands, as in an argument or `if`'s condition, a statement, a literal's field and `with`'s
  operand being where one does. That is narrower than R-257's text, a question in `TODO.md`. What a failure hides gives
  no second error, R-380: with a file or an import missing, a symbol nothing declares, in any fixity, and one whose
  declarations here name no group have an unknown group; a literal's entry that does not read is one error and the
  others are read, and a literal whose `meta` names no declaration or an import that failed hides its file's groups; a
  name that only a pattern may bind ends the run at P6, which reads patterns, R-212. Two groups that a missing relation
  could have joined, above or below the group that lost it, are unknown beside each other, but not two that its file
  could only have bridged, so an error in one file hides none about others' groups, R-142. A group declared twice has no
  known associativity. A group that relates two imported ones is judged by the file's own relations: where an import
  cycle lets an imported group place itself on the file's, that is its own placement. A chain that compares an unknown
  group has no tree and no error. A second group of one symbol in another file names that file and line in a note.
  `-compiler_dump fold` is one event per chain with its `name`, `span` and `tree`, the chain written with every pair of
  parentheses, null for one that did not fold. The `fold` bench folds with the table built, and `precedence_table` has a
  bench and a budget of its own. Rejected: folding on past an error with a guessed order, which types a tree the source
  does not state, and one diagnostic per pair of a chain.
- 2026-12-23, the shared ground of P1a's checker track, decided by the agent under the principles of R-378 (flat
  arrays), R-017 (one hash in every process), R-121 and R-337: `check.rs` and `lower.rs` keep the walk over a body and
  split into a file per item of the phase, each with its test file. A type is a `TypeId` of the database's pool, whose
  first ids are the error type and the scalars, so their questions read no pool; the pool is a trie over the key's hash
  whose nodes are the ids, so no operation locks and no table is ever moved. `type_layout` is memoized per declared type
  alone, a pointer's and a scalar's following from the key, and takes no target while every target of R-002 lays types
  out alike; a type of a by-value cycle has the layout `Cyclic` wherever the cycle was entered. A checked body names
  storage by places, expressions and statements being rows over them, COMPILER_SPEC, Pipeline and data structures. A
  trap's site is an offset in the declaration's copy until the driver, which alone reads positions, writes the line and
  column into the lowered module, and the IR hash reads the offset and never the line, so an edit above a function keeps
  its hash; the objects of a module are written with the lines of the same revision. The opcode table gets `call_value`,
  since `call` names an `InstanceId` and `call_c` is the C ABI. FastISel selects no `switch`, R-294, so codegen writes
  one as a search in compares. What a call returning `noreturn` leaves behind is a `trap` of `unreachable`, R-060. A
  parameter of a type without bytes reports P1a until its item lands. Rejected: a tree of boxed expressions, a line in
  the hash (every edit would regenerate each function below it), and one memo per type (a pointer's layout costs less
  than its lookup).

- 2026-12-23, aggregates, traps and refusals in P1a's shared ground, decided by the agent under the principles of R-347
  (one meaning per opcode), R-121, R-113, R-050 and R-337: a place in nya IR is a `ptr` and an aggregate a value of its
  layout, so `load` takes a layout too and gives a value no later write reaches, which is what `let`, a call and a
  `return` take from a slot, a field or a pointer; a `return` copies the layout's whole bytes into the caller's slot,
  replacing the field by field copy of 2026-12-22, which had no answer for a `void` part. No aggregate crosses an edge
  between blocks: its address is a slot the same instruction writes again in a loop. A typed integer constant is a
  place, its bytes a read-only global, for `&CONSTANT`. nya IR's trap kinds carry `bounds`, as the designer's entry
  keeps the check in R-121, before the item that raises it. Codegen writes every trap through one function that has its
  kind and site. A function type takes no body, so one written on it is `N0003` at the body, a result's being the outer
  function's by the entry above. In a function type a parameter may be its type alone, `fn(u32) -> u32`, a name being no
  part of the type. What an item of the phase still brings is refused as not supported and never as an error of the
  program or a pass: a pointer operand whose read finds an operator, R-283, a `let mut` of an untyped literal and the
  names R-210 refuses, and a declared type holding itself by value, R-198, asked for every declared type whether used or
  not. Rejected: a second copy opcode for aggregate values (`load` already means the bytes read), and aggregates as
  `ptr` everywhere (a call could not tell a pointer argument from an aggregate one).

- 2026-12-23, a type's largest size, `noreturn` in P1a's shared ground and the floats, decided by the agent under the
  principles of R-330, R-337 (no crash on a program), R-060 and R-380 (one diagnostic for one mistake): a type is at
  most 2^61 - 1 bytes, `N0025` past it, since LLVM counts a type's bits in 64 and a wrapped size would build a wrong
  program; the first declaration that passes it reports it and what holds it is silent, a by-value cycle coming before
  it. A `noreturn` value passes where any type is wanted without a conversion, `return exit(5);` and `f(exit(5))`; as an
  operator's operand or among overloads it leaves the choice to R-282, P2's. A path ends at any expression of
  `noreturn`, an operand included, and at any statement that leaves the block, whatever follows it, for the check of a
  missing `return` as for the lowering, whose rows stop at the first operand that ended the path. `f32` and `f64` are
  scalars of the checker, whose literals are P1a's and whose operators, conversions and lowering are P3's; a type the
  language names in lowercase and the checker does not hold yet, `b1`, `f16`, a vector or `char`, reports its phase and
  never an unknown name. A parameter binds its name through the same refusals as a `let`, R-210. `-compiler_dump
  codegen` shows each trap site's file, line and column. An operator whose operands are both untyped reports P2, whose
  exact folding R-261 needs, or P3 for a float's, instead of taking `s32` on the way. Such a value and a float literal
  are errors without a diagnostic in the body, which names their phase and never lowers, and `nya` refuses the program
  with that phase only once it has no error of its own, `N0021` and `N0026` among them. A name a scope or a struct
  declares twice reports P1a until the error naming both lands, R-210, and two functions of one name, parameters and
  result report P2, R-186. Rejected: a limit per target (a type would lay out on one and not another), and the error at
  every type past the limit (one mistake, many errors).

- 2026-12-23, a function's stack in P1a's shared ground, decided by the agent under the principles of R-330, R-337 (what
  the source does wrong is an error of the program, exit 1, never of the environment) and R-380: the stack slots of one
  function take at most 2^31 - 1 bytes on every target, `N0026` at its name past it, from `nya check` on, since the
  check lowers every function of a program that checks. `function_code` answers the bytes of the slots beside the hash,
  the verifier holds nya IR to the limit, and a type past it is reached through a pointer, its elements stepped over by
  a 64-bit size. LLVM 23.1.7 at `-O0` builds a frame past 4 GiB on `x86_64` with a warning on standard error, and on
  `aarch64` writes a larger one as one instruction per 16 MiB, so a legal type of 2^60 bytes as a local would run it out
  of memory; a displacement of 32 signed bits reaches the whole frame on every target. The type pool holds a function
  type's parameters as lists of its own, and a key owns no memory beside its node. Rejected: a lower limit for every
  type (a mapped file or a device's memory is one, through a pointer), and the size of each value alone (many legal
  values make one frame).
- 2026-12-23, two parts of P1a's row move, decided by the designer:
  - R-121's run time `bounds` check moves to P1b, where arrays, slices and indexing land, R-113, R-221, R-278: at P1a
    `meta.element` on a pointer has no length, so no program could raise the trap. Rejected: keeping it at P1a with
    nothing that reaches it.
  - The three `none` rows of the target table, their object and their `TargetMachine`, move to P5: a single file builds
    for no `none` target, R-008, R-288, and `build.nl` is P5's. P1a holds the nine other rows. Rejected: an object for
    `none` without linking at P1a, R-008 refusing the link alone.
- 2026-12-23, what `./ci` could pass unseen, decided by the agent under the principles of Development's honesty rules
  and R-378, a run is passed only when every check ran: the change's parent is resolved once, first, by `cargo xtask
  parent-commit` under `--locked`, since the bench step's ratchet leaves a clean tree dirty, whose parent would be the
  change itself, and every check of a change takes it as `--parent`. A frozen gate test is compared with the parent's
  `tests/requirements.toml` and hashes, not with `HEAD`'s, which hold a committed change already: a rehash, another
  phase tag and a removal each need a dated entry naming the test, a moved test's id being a removal. The budgets are
  compared with the parent's in both modes by `cargo xtask budgets`; a target, `target_ms`, counts, and a gate's
  `cpu_hours` and the tracked `rename_candidate_rate` do not, neither being a bound a run is held to. `./ci` clears
  every inherited `NYA_*` variable, and every one that steers cargo, rustc, clippy or libtest, by pattern rather than
  from a list, so a new one cannot leak in; it takes `NYA_BIN` from cargo's own messages, so `CARGO_TARGET_DIR` holds;
  and `cargo xtask commands`, whose failure read as every step missing, is gone, each step failing by itself. A wrapper
  of `fuzz/` names its target's features and `fuzz-smoke` holds both to `crates/fuzz/src/targets.rs`, a target counting
  as an open stub when it always reaches `harness::not_supported`; the `check` target runs LLVM's verifier, as Fuzzing
  says, and keeps `NotSupported` from libFuzzer's panic hook, which aborts before the target can catch it. A function is
  lowered only when its file parsed and no type it touches is the error type, since a name from an import that did not
  parse has that type and no diagnostic. The devenv unsets Nix's `SOURCE_DATE_EPOCH`, 1980-01-01, so a build carries its
  commit's time, R-010. `nya explain` takes a code or `+list`, one of them required, R-001; `+instances`, which the
  table never held, is gone, `nya query instances` answering it. Two hashes left under P7 for tests P6 lists,
  `r330_tuples_pack_b1_parts_from_bit_zero` and `r032_checked_math_returns_overflow_and_propagates`, are deleted, the P6
  ones standing. Rejected: running the parent check before the bench step alone (cargo's lock files write too), and
  comparing with the last passed commit (no record of one is kept).
- 2026-12-23, one place for project commands, by the designer: `cargo xtask`. Scripts of `devenv.nix`, the Nushell file
  `ci` and `cargo xtask` all ran things, and a reader could not tell where a command lived. The gate is `cargo xtask ci
  fast` and `cargo xtask ci full`, still exactly two modes with the same lines and exit codes, in `xtask/src/ci.rs` over
  the structures the other commands share; the file `ci` is gone and nothing stands in for it. The devenv provides
  packages and environment alone: `cargo-fuzz-nightly` became `cargo xtask fuzz <target> [input]`, which a `fuzz-smoke`
  finding prints as its replay, `NYA_FUZZ_TOOLCHAIN` names the nightly's directory in place of `NYA_FUZZ_RUSTC`, and
  nushell left the packages, since only the gate used it. From another shell the gate runs itself again inside the
  devenv and under `fence`, as `./ci` did, the devenv's cargo building it anew without the library path of the cargo
  that started it; a shell without a cargo starts it as `devenv shell -- cargo xtask ci fast`. Building the command
  comes before the gate, so an xtask that does not compile or a stale `Cargo.lock` ends the run with cargo's own error,
  not a `ci: FAIL` line. Each step that is an xtask command still runs as a process of its own, so a panic is that
  step's failure. The gate resolves the change's parent itself, so `cargo xtask parent-commit` is gone, and the `xtask`
  alias passes `--locked`, since building the command is now the run's first cargo call. `cargo xtask commands` lists
  the commands again, which a gate test reads, and `cargo xtask hash --write` keeps a line's comment. Two frozen gate
  tests read the gate's source and change only for its new place and language, the mutants step's call without the
  argument that is gone, rehashed: `r346_ci_full_fails_a_surviving_mutant_share_over_its_budget` and
  `r144_ci_runs_nya_check_strict_over_examples_and_std`. Three more name `./ci` only in a comment or a message and stay
  as frozen. Earlier entries keep the old names. Rejected: a shim at `ci` (two names for one command), and running the
  steps inside the gate's process (a panic would end the run, and `unsafe_code` forbids changing its environment between
  steps).
- 2026-12-23, an untracked file and the parent, decided by the agent under the principles of Development's honesty
  rules: `HEAD` is the parent only while a tracked file, a staged new one among them, differs from it. One stray file
  made it the parent before, so every check held the committed change against itself and a rehashed gate test or a
  raised budget passed. With untracked files alone the last commit is the change, the files judged with it. Rejected:
  counting untracked files under the source and test roots (a scratch file there switches the checks off again).
- 2026-12-23, a change of several commits, decided by the agent under the principles of Development's honesty rules:
  the change is everything `origin/master` does not hold, and its parent the commit where `HEAD` left it. Against
  `HEAD` one edit on top of a commit hid that commit, and against `HEAD^` the last of several hid the others, so a
  rehashed gate test landed unseen in either. A landed commit was judged before its push. Commits landing together are
  one change to honesty rule 2 too, so a test over code that already works lands before the sources of the same branch.
  Reverses `HEAD` and `HEAD^` for unlanded commits in the entry of 2026-12-22 on the two modes' mechanics. Rejected:
  judging each commit by itself (a run tests one tree), and the last passed commit (no record of one is kept).
- 2026-12-23, log lines go to standard error, decided by the designer: every one, `info` too, and a program may choose
  another sink; standard output belongs to the program's own output. R-265, R-121, R-242. Reverses the default exporter
  writing to `context.output` as standard output, under which `log.info` in a filter program stood in what the next
  program of the pipe reads. Since log lines may now stand first on standard error, the trap line and a failing `main`'s
  head line are the first of their report, no longer of the stream; with nothing logged they are both, so no golden case
  changes. Taken with it by the agent, under one way to do a thing: the level as state of the logger, `log.level_set`,
  and the logger kept by a new thread's context, R-200, R-224, since `cli.parse` cannot leave a context field changed
  behind it and a worker would otherwise log to the default sink at the default level; what holds across threads lands
  at P9 with them, the rest at P7. The golden case `s28_log_lines_on_standard_error` is new. Rejected: `warn` and
  `error` alone on standard error (one log in two streams, its order lost), and logging nothing at `info` by default.
- 2026-12-23, `cli.Diagnostics`, decided by the designer: one field in the options struct gives a program the
  development flags, `-log`, `-trace_file`, `-seed` and `-replay`, and without it the program has none. R-178, R-165,
  P10. The specs gave `-record`, `-replay` and `-seed` to `nya run`, `nya test` and `nya debug` alone, so nothing set a
  built program's log level or wrote its trace. Taken with it by the agent, under one way to do a thing and errors at
  compile time: `#cli.Flatten`, the tag that puts a struct's fields among the flags around it; `NYA_LOG` as the level's
  variable, while `NYA_TRACE` keeps its one meaning of R-242; `options.diagnostics.apply()` for a program that calls
  `cli.parse_from`; a replay that never returns from `cli.parse` and takes the recording's arguments, since startup and
  the start of `main` have run by then; and `replay` landing at P10 with R-165, the rest at P7 with R-178. New golden
  cases: `s22_r178_diagnostics_field_sets_the_log_level`, `s22_r178_without_diagnostics_seed_is_unknown`. Rejected:
  names reserved in every program (each costs every program a name), environment variables alone (help never lists
  them), and nothing. Open, `TODO.md`, Questions: how a built program writes the recording it replays.
- 2026-12-23, where the engine's modules live, decided by the designer: `engine/<module>` beside `std/`, imported as
  `scope "engine/window"`, and the engine's port starts now, speculatively, ahead of P12. R-021, R-105, R-130, R-191,
  R-260, File system structure, How a module moves, P8, P12. `engine` is so a name the toolchain holds, under the rule
  of `std` and the bindings: a project with its own `engine.nl` or `engine/` at its root does not compile. No phase,
  order or exit criterion moves; P8, which checks the bindings' names, checks this one with them. The oracle leaves
  `engine/`, which is now a scope of modules, for `tests/oracle/`, as the question's recommendation said. Programs in
  the tests that kept their own `engine` at the root take another name: the golden cases
  `s16_scope_single_equal_arguments`, `s16_scope_single_two_arguments_error`, `s16_internal_import_from_inside`,
  `s16_internal_import_from_outside_error` and `s16_internal_import_from_sibling_error`, a constant of
  `tests/backend/macro_native.rs`, and P5's frozen gate test
  `r229_single_scope_refuses_a_second_argument_set_naming_both_imports`, rehashed, its file `render.nl` where it was
  `engine.nl` and no assertion changed; `PINS_PATH` of `tests/fuzz/oracle.rs` names the oracle's new place, while the
  older entries of this log keep the old one. Rejected: a package of R-286 under a dotted path (reads as somebody's
  repository), and `scope "std/engine/window"` (puts the engine back into `std`).
- 2026-12-23, a writable texture's texel format, decided by the designer: in the mark, `@gpu.texture(0, .rgba16_float)`,
  and leaving it out on a writable one is an error naming the formats. R-092, COMPILER_SPEC, The SPIR-V backend. Taken
  with it by the agent, under R-094's fixed subset and R-406: the eleven formats, those `SDL_gpu.h` lists as universally
  supported for storage or for simultaneous reads and writes and SPIR-V's `Shader` capability declares, which leaves out
  `R32G32_FLOAT`; their names, SDL's with the channels joined; an error for reading a writable texture of any format but
  the three `r32` ones, the only ones `SDL_gpu.h` supports everywhere for reads and writes in one shader, its golden
  case waiting for the form of a texture's read, which R-092 does not state yet; and an error for a texel type that is
  not the format's and for a format on a read-only texture, which would say nothing. New golden cases:
  `s31_writable_texture_with_format`, `s31_writable_texture_without_format_error`. Rejected: the format in the type,
  `gpu.StorageTexture2D(.rgba16_float)` (the type is what the shader computes with), and a default format (a wrong guess
  shows as wrong pixels).
- 2026-12-23, a compute shader's trap read by the program, decided by the designer: `gpu.trap_read(entry, bytes)`, a
  part of `std` and not of the engine. R-091, COMPILER_SPEC, The SPIR-V backend and Intrinsics. Its module is `std/gpu`,
  beside `gpu.spirv` and `gpu.shader_info`, which know the same entry. Taken with it by the agent: the fields of
  `gpu.Trap`, and `gpu.TRAP_SIZE`, since a program cannot create the buffer without its size. New golden case:
  `s31_trap_read_by_the_program`. Rejected: the buffer's layout stated as public (every program decodes it, and it can
  never change), and nothing until the engine's device at P12.
- 2026-12-23, the review of the shipped libraries' change, twelve findings, decided by the agent under R-403's "ready to
  use", R-011's "nothing the operating system does not ship" and a gate that can pass in its phase. A single-file
  program is granted every shipped library as it is every platform module, R-132, R-011: without it `scope "sdl"` needed
  a `build.nl`, while the designer's goal of the day is "one file, one PNG, compiled into one static executable, which
  shows that image in a screen". On Linux that executable holds SDL, the shader and the image and is still a dynamic
  ELF, R-011, since it loads libc and the GPU drivers, which exist only as shared libraries. The report file's clauses
  move from P8's exit to P10's, where R-208 lands. `build.link_optional` makes a Linux program a dynamic ELF, R-011, and
  P8's exit holds a clause for it, R-233. `std/crypto` is the one named exception to a grant per C library, R-057,
  R-130, since no check can decide "only computes". A `build.glibc_floor` too low for a shipped archive is an error,
  R-404; a generated scope may not take the name of a binding or of `engine`, R-260; `lua` serves `linux`, `windows` and
  `android`, not every target; `gpu.shader_info`'s binding kinds and `workgroup` are listed, R-096; `gpu.wgsl`
  translates a second module, its samplers apart, R-094; `requestAdapter` is the engine's, R-285. New golden case:
  `s27_single_file_reaches_a_shipped_library`. Open for the designer, `TODO.md`, Questions: how `build.nl` names Steam's
  library file, and how `nya bind` reads its C++ header, R-405.
- 2026-12-23, `thread.group`, decided by the designer: the call that starts a group of threads which all end before it
  returns is `thread.group`, `thread.scope` until now. `scope` is a reserved word, so no library can declare a function
  of that name. R-053, R-200, R-208, R-250, R-297, R-318, R-019 and the older entries of this log. Nothing but the name
  changes, `workers.spawn` included; no frozen hash changes, since the one gate source that calls it, a constant of
  `tests/frontend/syntax.rs`, stands outside every frozen function's tokens, and the golden cases that call it keep
  their outcomes. Rejected: a field name exempt from the reserved words at its declaration (one word would then be
  reserved in some places only).
- 2026-12-23, simulated paths and the first goldens, decided by the agent under the principles of R-145, R-380 and
  COMPILER_SPEC's simulated platform: `SimulatedFileSystem` holds every file by its absolute path and resolves a
  relative one against the simulated current directory, folding `..` lexically: the OS resolves it the same way where no
  symbolic link stands and the folded directory exists; `read_dir` joins its entries onto the path as given and the
  empty path names nothing, both as `RealFileSystem`, one test holding the two alike. A golden of `tests/diagnostics/`
  reports the code it is named after, once and alone, beside `std/` and with its `.read_fails` honoured, held at each
  run, a blessing one too. One that reaches no prelude item and has no `.read_fails` renders the same without `std/`;
  how P0's runner renders the others waits for the designer, `TODO.md`, Questions. A missing `;` has a certain fix only
  where the next token is on a later line, is `}` or is the file's end: where the statement goes on on the same line an
  operator or a comma may be missing instead, so the edit is suggested, R-141. A `limit` there starts no statement, so
  no `;` repairs it: the error is the reserved word, at that word and without an edit, R-122, and so is a `limit` that
  neither a word of a clause nor a bound follows, `return count limit;`. A malformed number stands at its first wrong
  byte and names it, R-262, a prefix without digits, `0x`, at the literal's first byte as a hex float without its `p`
  does. No diagnostic's text names a requirement id, R-140: the reader has the message, not the spec. Rejected:
  `read_dir` returning absolute paths for a relative directory (the real one does not), and reading the blessed files
  for the check (a wrong blessing passes until the next run).
- 2026-12-23, three questions P2's gate left open, decided by the designer.
  - The float lines of six P2 gate tests move into P3 tests of their own, floats being P3's by the entry above; each of
    the six keeps its integer clauses. `r044_conversions_are_explicit_and_only_widening_or_declared` gives its float
    conversions to `r044_float_conversions_are_only_those_that_keep_every_value`;
    `r185_attached_function_is_called_through_its_receiver` of `tests/frontend/resolve.rs` its float constants to
    `r185_float_types_attach_their_constants`;
    `r261_untyped_literal_takes_the_type_its_place_operand_or_parameter_gives` its operator over `f32`, its `f32` place
    and `-0.0` to `r261_untyped_float_takes_the_type_its_place_or_only_overload_gives`;
    `r261_untyped_operators_fold_exactly_and_stay_untyped` its folds over a float operand to
    `r261_untyped_float_operators_fold_exactly_and_take_no_remainder`; and `r141_unimported_implicit_gets_its_import`
    runs its program over `u32`, `r141_unimported_implicit_from_a_float_gets_its_import` the same one over `f64`. The
    niche of `r282_parameter_resolution_niches_match_their_goldens` over two `sqrt` overloads is the program of P3's
    `r282_float_operand_set_fits_exactly_and_a_float_literal_defaults_to_f64` already, so its golden now reads `u16` and
    `u64`. A float literal at an integer place, `1e9` or `0.5`, stays at P2, no float type or operator being in it. The
    hashes of the two R-261 tests and of the R-141 one change; the other three programs stand in constants outside their
    functions' tokens. Plan's P2 row leaves the floats of R-044, R-141 and R-185 to P3's. Rejected: the six at P3 whole,
    their integer clauses untested at P2, and a P2 checker that knows part of `f32` and `f64`.
  - The attachments of a type are listed by `nya query symbols '<Type>.*'`, R-222, R-340: a pattern names a symbol
    without its signature, its scope written or left out, and `*` stands for any run of characters. Tested by
    `r222_query_symbols_lists_every_attachment_of_a_type`. Reverses the spelling `symbols <Type>.` of 2026-12-22.
    Rejected: `nya check -attachments <type>`, a public flag for what a query answers.
  - `const Enemy := distinct Player;` changes the name of a struct and keeps all its fields, R-033, R-146: the same
    struct under a new name, every field, default, `requires` clause and layout kept, and a type of its own, so an
    `Enemy` is no `Player` without a conversion. What R-033 says of attached functions and operators stays. Fields have
    no visibility, R-028, so there is no private one to keep; an `@opaque` base's fields stay hidden where the base
    hides them, R-133. Since a field can be written, a distinct struct's `requires` clause is checked where a struct's
    own is, R-154, R-240, R-121, and `{x:?}` prints it as a struct under its own name, R-209.
    `r146_completion_offers_batch_and_inherited_attachments` now asserts the base's fields before the functions, its
    hash changing. New are `r033_distinct_of_a_struct_keeps_every_field` at P2 and
    `r033_distinct_of_a_struct_keeps_every_default` at P3, where field defaults land, R-049. Rejected: a distinct
    without fields of its own, reached only through a conversion to the base.
- 2026-12-23, four forms the parser and the grammar read apart, and a signature's line break, decided by the agent under
  the principles of R-007, R-257, R-270, R-276 and R-004. Corrects the differential's known differences of 2026-12-22
  and 2026-12-23: the grammar has a token for an operator that touches what stands before it, so a name an operator
  touches is never a form's word, `while w + + _ x!f"s";`, with no scanner; a form's chain may end in an operator
  standing alone before a name, `if a + -> b 1.5 { }`; `=` inside a form takes a `let` as its value, `retry 3 = let v :=
  x;`; and the hand parser reads an operator followed by `.` as postfix right after a word too, `f a b!.c { }`. `f x! t
  y! u;` is read alike since. What still differs is malformed or unlikely, 1 accepted program in a thousand of random
  forms: mostly a word after a prefix or nullary operator within a `let`'s value or before `in`, `f *a in in;`. `nya
  format` breaks a signature that does not fit at its parameters before its result, so `-> f64[N]` stays whole, R-004.
  Three spellings a port expected stay refused, each with its own: a spaced `bytes[from ..]` has an infix `..` without a
  right operand, R-257, and is `bytes[from..]`; a `"` inside a hole ends the literal, whose text is raw with `\"` its
  only escape, R-195, so a quoted text there is `f"{name(\"b\")}"`; and a function type, the last operand of its chain,
  stands in parentheses in a form, `if T == (fn(a: u32) -> u32) { }`, which R-219 now says, its `{` reading as a body
  otherwise. The scanner that `TODO.md`'s question on the grammar's tokens asks for is still open, for its two rules
  alone.
- 2026-12-23, the codegen row names the counters its bench input emits, decided by the agent, under the principles of
  R-378, whose checklist finds every counter a row names in the trace of its bench input: `[stage.codegen]` lists
  `codegen.functions`, `codegen.bytes`, `link.objects` and `link.bytes`, and each later counter joins the row in the
  change that emits it, `codegen.fastisel_fallbacks` and `codegen.fastisel_fallbacks_apart` at P1a, R-294, and
  `codegen.jit_compile_threads` at P4 with ORC, R-069; `codegen.target_machines` and `codegen.target_machines_reused`
  joined with the target machine each thread keeps, ahead of P4. P4's gate commit had added three
  of them to the row, which P0's checklist reads against the trace. The gate tests of P1a and P4 read their counters
  from the trace and never from the row, so they stay open on them unchanged. Rejected: a constant zero from today's
  code generation (a stub faking a result: nothing counts a fallback or starts an LLJIT yet), and a checklist that
  excepts a counter by phase (it changes a frozen gate test and lets a row name what no run emits).
- 2026-12-23, no struct update, decided by the agent under the principles of R-118 and R-278: a prefix `..` beside a
  named field, `.{ health = 3, ..base }`, parsed as a positional range that no struct takes. The parser now refuses it
  with `N0003`, whose help names a copy into a `let mut`. Without a named field `..3` stays an ordinary item, the ranges
  of `.{ ..3, ..count }`, and the checker judges it by the literal's type: `.{ health, ..base }`, whose bare name the
  parser cannot tell from a list's item, R-102, is the checker's to refuse where a struct is expected, with the same
  help. A `..` alone is a pattern's rest, R-212, `case .{ x = 3, .. }`, so the parser takes it, and one in a literal
  that is no pattern, `.{ health = 3, .. }`, is the checker's to refuse too.
- 2026-12-23, four file kinds, decided by the designer: `.nl` for the nya language, `.ni` for nya interface, `.nc` for
  nya configuration and `.ns` for nya serialization. `.nc` is expressive and hot reloadable, with fields that refer to
  other fields, a small Lua without Lua, and may load slower; `.ns` is the fast format, nyangine's `.nya` under a new
  name; and `std` holds JSON beside both, in `std/serde`. R-177, R-238, R-306, R-007, R-402, R-018, R-408 to R-412, File
  kinds, the porting table, P5, P8. Reverses R-177's `.nc` of literals alone, read in one pass with no schema, where
  `400 * 2` was an error, and nyangine's `.nya` files all becoming `.nc`.
  - `.ns`, decided by the agent, under the principles of R-177, R-072, R-042 and R-331, after nyangine's `serde_nya` and
    `serde_nya_binary`. Kept from nyangine: a text and a binary form of one value, a version and a checksum in the text
    header, a leading `0x89`, refusal of unknown flags, trailing bytes and duplicate fields, counts checked before
    allocating, a depth of 128, one encoding per value, and fields that belong to a version. Changed: the reader is
    derived from the type, with no dynamic tree between; the text states no types, unlike nyangine's, since the type
    does; the checksum is one hash over the bytes, not a hash per value, and the binary form has one too, since a save
    is copied by more than an atomic write; the binary form carries its schema once instead of a tag and a key per
    value, so an equal schema reads with no lookup and a differing one still reads by name, where nyangine's layout hash
    could only refuse. Rejected: tags per value (size and a branch each), a layout hash alone (an old save becomes
    unreadable), varints (a loop and an overflow case per number), views into the input instead of copies (the value's
    lifetime would hang on the file's bytes), the obfuscation flag (it hides nothing), and a schema file beside the type
    (a second place to edit).
  - `.nc`, decided by the agent, under the principles of R-078, R-261, R-116, R-081 and R-349: any order of
    declarations, as a scope's constants have; a stated type is checked; no effects, so the environment is laid over the
    file by `std/config`; one evaluator in `std` that the compiler runs too, held to the compiler by the `nc_expression`
    fuzz target and refusing where it cannot be exact; bounds on steps, bytes and depth, since shared strings can double
    per line even without loops; polling at the program's own safe point through `context.files` and `context.clock`.
    `serde.nc_write` is dropped and programs write `.ns`, never `.nc`, since a rewrite would lose what makes the file an
    `.nc`. Rejected: a second evaluator in the compiler (two to keep alike), shipping the frontend in the program
    (R-011's one small executable), a watcher thread or inotify (a value could change in the middle of a frame, and the
    simulation would need a second model), keeping defaults for missing fields (R-177's rule that a file holds every
    value, which also catches a half-written file).
  - Decided by the designer, four points the agent recommended: `.nc` has expressions, `if` as a value and `let`, and no
    functions or loops for now; no `.nc` file imports another in v1; a declaration's type is optional; and `.ns` is the
    one extension of its text and its binary form. Rejected: functions and `for`, closer to Lua (a step budget would
    then end real files), leaving out `let` (a theme could not name its base colour), an import (cycles and a watch over
    many files), a required type (the struct gives it), bare `width = 800;` (not nya's syntax), a second extension for
    binary.
  - Inspection, asked for by the designer, "We focus on extreme inspectability, traceability, and logging, as well as
    simulation testing", its form decided by the agent, R-177, R-340, R-409, R-411, R-412: every setting says where its
    value comes from and what the last reload changed, every load, reload and refusal is logged, a watched file is a
    live object, a binary `.ns` file dumps as text without its type and explains a differing schema, failures name file,
    position, path, expected and found, and a `#secret` value shows in none of them. The dump is a kind of `nya query`,
    no new command. For it R-412 states what lies over a file, the environment and the arguments among it, as nyangine's
    `nya_config_from_layers` does, the arguments through a flag the program declares, R-178.
  - `tests/oracle/seeds.nc` and the build's `out/gen/phases.nc` become `.ns`, a program writing them;
    `tests/oracle/pins.nc` stays, since whoever ports a file writes its pin. The text writer moves from P8 to P5, where
    `build.write_data` first needs it. In the golden document `s32_nc_scope_line_and_expression_fail_to_read` becomes
    `s32_nc_scope_line_fails_and_expression_reads`, its `400 * 2` now 800, and `s32_nc_write_into_text_buffer` becomes
    `s32_ns_write_into_text_buffer`; no hash covers a case of the document, so none changes. Gate tests of P8 change
    with it, on `wip/p8-gate-nc-ns` over `wip/p8-gate-assembly`, in `tests/cli/commands.rs`:
    `r177_nc_and_json_fill_a_struct_by_field_name_and_refuse_any_mismatch` takes `3 + 4` and an untyped `7`, which now
    read, and expects a missing field at the file's end or the closing `}` and a differing type at the stated type or
    the value, as R-177 states, where it held offset 0 and the name;
    `r177_a_data_file_the_compiler_reads_fails_at_the_files_offset` expects the same end of the file and is rehashed;
    and `r177_nc_write_gives_one_declaration_per_field_and_json_the_same_values`, whose `serde.nc_write` is gone,
    becomes `r177_ns_write_gives_one_line_per_field_and_json_the_same_values`, rehashed. Still to change on
    `wip/p12-gate-assembly` in `tests/oracle_harness.rs`: the path `games/gnyame/tests/recording_10_minutes.nc`, a
    recording and so an `.ns` file.
  - The review of the draft, by the agent under the principles named above: `limit` is reserved, R-122, so the variant
    is `limit_exceeded`; the binary schema has its bytes stated; a set of `flags` is bits there, each named by the
    schema, R-204; an argument's origin is its index, since its text could hold a secret, and R-410's rule for `#secret`
    covers `let` and structs; three arenas keep the last value through a failed read; `GNYAME_WINDOW__WIDTH` tells
    `window.width` from `window_width`; and P7's fuzz exit over `std/config` moves to P8, where `std/config` lands.
    `std/live`, the list R-412 registers with, is code on `wip/std-time-log` and in no requirement yet, which the change
    that lands it owes. Still to change at P8, their frozen tests with them: the extensions of
    `editors/tree-sitter-nya/tree-sitter.json` and `tests/editors.rs`, and the fences `tests/golden.rs` takes, each to
    know `ns`.
  - From writing `std/serde`, decided by the agent under the principles of R-177: an enum's entry names its integer
    type, since a number would stand after the values that need its width; no field, element or payload of no bytes in
    the binary form; maps as sorted pairs and sets sorted, since a hash order would differ from run to run; `.some(x)`
    only where a bare value is ambiguous; an untyped `let` struct is read by path alone; and half a surrogate pair is
    refused, as RFC 8259 leaves its meaning open. Rejected: replacing it silently (a value changes with no word), a map
    as an object in `.nc` and `.ns` (keys that are no names).
- 2026-12-23, `#secret`, decided by the designer: hiding a value is a library's tag on types and fields, not a mark of
  the compiler, R-073, R-208, R-177, R-409, R-410, R-412, and it reads `<redacted>` everywhere. Reverses "A `@secret`
  type mark" of 2026-12-20 and its "Rejected: a `#` tag". What prints is library code and reads tags, and the crash
  report and the debugger, the readers outside the program, get them from the debug info, into which the compiler now
  writes every tag without knowing any, so `nya crash` can show the others too; the list of marks holds only what the
  compiler acts on. Decided by the agent under R-073 and R-258: the tag is `std/text`'s and is bound by an import, since
  a prelude name `secret` would refuse every variable of that name; `serde` writes the value, since hiding it would lose
  it, until the next entry; `nya debug` hides as `nya crash` does. Rejected: following a copy of a field or of a part of
  a tagged value (a type would have to carry where its value came from). Still to change on their branches from
  `@secret`, each gate test rehashed there: `tests/backend/debug_adapter.rs` and `tests/frontend/meta.rs` of
  `wip/p10-gate-assembly`, and `std/environment.nl`, `std/cli.nl` and `std/crypto/` of `wip/std-file`,
  `wip/std-lexer-cli` and `wip/std-test-crypto`.
- 2026-12-23, secrets in documents, decided by the agent, under the principles of R-208, a secret reading `<redacted>`
  wherever a value is shown, and of R-177, a file always holding every value, R-177, R-208, R-408, R-409: writing a type
  that holds a secret is a compile error unless the call passes `.redact` or `.write` for `secrets`, by position, R-063,
  and reading a redacted one is the error `redacted`. Reverses "`serde` writes the value" of the entry before. Rejected:
  writing it silently (a leak), redacting it silently (a save that loses a password, found at the next start), and a
  binary form that refuses secrets (a dump for a bug report needs it). Under the same principles: `secrets` is a compile
  time parameter, so the error stands at the call; a redacted value is one byte in the binary form, as a value of none
  would let a count ask for work without bytes; sizes in a dump leave secrets out; a map with a secret in its key, or a
  set with one in its element, is one secret, since its order and keys would tell of it, and so is a value whose written
  form loses the tag; `.write` refuses a secret that is the string `<redacted>`, which would read as one left out;
  `std/http`'s responses and `client.post` take the same choice, `.refused` by default, since a token a client asked for
  has to arrive and a password sent by mistake must not, and only the handler knows which it is; an error inside a
  secret tells the secret's place alone; the header's bit is set only for a type that holds a secret, so any other value
  keeps one encoding; and `#secret` may stand on a variant with a payload, so a variant is a place for tags as a field
  is, R-073, R-225, as `std/cli` and `std/validate` on their branches use it already, and its tags reach the debug info.
  The refusal comes with the text writer, at P5.
- 2026-12-23, what `std/serde` adds, decided by the agent under the principles of R-177, each off unless asked for:
  `serde.mend` (a person's settings file with one bad line would otherwise start the program with none), `serde.Raw` (a
  program that passes JSON on need not know its shape) and `absent = .fill` (another program's JSON leaves out what is
  unset). `serde.mend` ends past 1000 faults, so a hostile file costs a bounded report, and leaves `redacted` an error,
  since a default in a secret's place would lose it at the next save. A strict read stays the default, so no default
  stands in for a missing value unseen. Names in a binary schema have at most 255 bytes, an `@opaque` type is written
  only as its module says, and a struct with a `b1` field that also has a clause or a niche is refused, and so is a
  union with either, as nothing can ask the clause before the value stands, and a `@c_union`, which does not say which
  variant it holds. Gap of the code, not of the text: R-409's and R-411's 128 levels stand, while `std/serde` on
  `wip/std-serde` ends a chain of `.nc` names earlier, near 64 to 127 links by its form, reckoned from an estimated
  stack frame; once its frames can be measured, one number that holds for every form is the bound.
- 2026-12-23, the rest of `std/serde`'s public parts, decided by the agent, written as built, under the principles of
  R-177 and "extreme inspectability": R-430 for looking at documents and values, `check`, `findings`, `differences` and
  `json_schema_write`; R-431 for the plain form, `plain_write` and `plain_read`; and in R-177 `pretty`, `unknown_fields
  = .skip` and `skipped`, the lenient reads off unless asked for. Under the principles of R-133, its module alone making
  a value: an `@opaque` type is read and written only through its own `Serializable` or its own `parse` and `format`,
  and does not compile without them, R-177; the plain form, which goes through neither, takes none but a set of `flags`,
  whose names or bits the library checks itself. Under R-130: `wire`, first written as `std/net/wire`, is `std/wire`,
  since it reaches no network, and a pure module that writes a document would otherwise need the network's grant. Under
  R-409's "Hostile input costs no more than its size": `ns_dump` stops past 256 bytes of text for each byte of the file
  and 65,536 more, since a small file can name a long field once and hold very many values of it, and past 16 places for
  a line to break for each byte and 4,096 more, since one byte can lie in a hundred structs of one field each;
  `ns_parse` still reads such a file as its type. Under R-177's one form for each value: `text.Fixed` is written as the
  `String` it holds, so a field may change between the two, and a text too long for it is refused, since a cut one would
  be written back over the whole. Under the same: a ring, a queue, a heap, a cache and a pool are no `Serializable`,
  since a document would hold their slots and not their values. Rejected: an exemption for `std/wire` in R-130 (a list
  of exceptions to read before a grant can be trusted), one form for messages and files (a schema per message costs more
  than most messages, and a file without one cannot be read after its type changes), and a redacted plain form (a
  message is only ever read back).
- 2026-12-23, a `Keyed` in a document, decided by the agent under the principles of R-177 and R-408, found by the review
  of the engine's port: `std/keyed`'s table is written by the names of its keys, as a struct is, in all but the plain
  form, whose two ends run one build. By position, a value added to the enum in the middle would hand every later value
  to another key with no error. An enum carries no version, so a new key takes its default from any `.ns` file, though
  never an enum's first value, which nobody chose, and one that is gone is an error unless the reader asks for
  `skipped`, which lists it once for each type and name, so a save of many tables does not fill the list with one key.
  R-177, R-408, R-409. Rejected: a list of pairs as a map has (nothing would say which keys are missing), and a `Since`
  on an enum's values (a tag for each, for what a default answers).
- 2026-12-23, `nya fix`, decided by the agent, under the principles of R-141 (an edit is `certain` where the fix is
  certain), R-380 and Failure modes (a run that fails leaves the files as they were):
  - The program is checked in rounds over the files held in memory, each read once, a read that failed kept as its
    error. A diagnostic's certain edits are one fix, taken whole or not at all. In position order, a fix that touches
    one taken before it, sharing a byte or an end, waits for the next round, which checks the text the round made. The
    run ends when no certain edit is left; 64 rounds without an end, the dropped ones counted, are a fault of the
    compiler's, exit 4.
  - An edited file with more syntax errors after a round than before goes back to its text before the round and is
    edited no more, the other files going on; so do all files of a round that gives a program without errors one. So
    no edit breaks a program that checks, and no file's edit costs another file its own.
  - The files are those the program reaches, but for the toolchain's `std/` and any under a `vendor/`, which are not
    the project's to edit, unless the command names such a file itself; a file counts by the path that reaches it and
    by the one its symbolic links end at. `nya fix` without a path and over a directory is P5's, as `nya check`'s is.
    A named file that is no `.nl` is exit 2 and left alone, a `.ni` or `.nc` naming its phase, as `nya format`'s is.
  - Everything is written or nothing: each new text and each old one stands beside its file before the first rename, and
    a failed rename is undone by renames. Each file is compared with the text the run read right before its rename, and
    one that changed on disk since stops the write and stays. Each is one error, `N0028` at the file, exit 3, R-337. A
    file is given its old text back only when it reads and holds what the run wrote. One that does not read then, that
    someone saved after its rename or whose rename back fails is named with the path of its old text, which stays beside
    it, so no failed read, write or rename loses a text. A rename that reports an error may have taken effect, so what
    stands at its path decides whether it is undone. Nothing is synced to the disk, so a power loss may lose what the
    system had not written yet.
  - The diagnostics left are reported over the fixed text, exit 1 with an error among them, else 0, the summary
    counting `changed` files and the `edits` that changed them.
  Rejected: applying the first of two overlapping edits and dropping the other (the second may still be needed),
  applying both in a stated order (each was written for a text the other changes), and writing file by file (a full disk
  leaves a rename done in half its files).
- 2026-12-23, `nya query`'s `type`, `definition`, `references` and `symbols`, decided by the agent, under the principles
  of R-340, R-336, R-351 and COMPILER_SPEC, LSP and the tool surface (one table, one set of queries behind every
  surface):
  - `crates/frontend/src/query.rs` holds the answers and their JSON, since `nya query` and `crates/lsp` both reach it;
    `crates/cli/src/queries.rs` holds the table. `declaration_names` is the one new database query: the checker run over
    a declaration while it records what each name means and each expression's type, so `nya check` keeps none of it.
  - An answer is one `query` event, `kind` and `answer`: `type` gives `{type, span, overload}`, the function that a
    call, an operator or a conversion chose or `null`, a function's own name giving the function and its result;
    a parameter's name inside a function type has its type alone, since nothing can use it;
    `definition` `{symbol, name, span}`, `symbol` `null` for a local;
    `references` `{symbol, declarations, uses}`; `symbols` `{pattern, symbols}`, each `{symbol, kind, span}`. Nothing at
    a place is `null`, exit 0, with a line on standard error. `short` and `human` write one `file:line:column: ...` line
    for each place.
  - `-at` takes R-336's 1-based line and byte column. Its program is what `nya check` loads for its file. `references`
    and `symbols` name no file: their program is every source file under the current directory, found as `nya format`
    finds them, the directory being the project root; one with a `build.nl` is P5's.
  - `references` takes a stable symbol, R-025, whole; a struct's field is `<type>.<field>` and a file's scope its path.
    A symbol nothing has is exit 2. `symbols` finds the declarations whose scope path and name hold the pattern as it is
    written, a function's parameter types being no part of it, so a type's name finds the type.
  - A file that did not read or parse is reported and makes the run exit 1; the other files answer still. So does, in
    `references` and `symbols`, an import that names no file from the current directory, since the uses behind it are
    missing from the answer, and one that names another existing file from its importer's directory, `N0007` too and
    with no answer, which could take one for the other; a file reached by imports from a source file directly in the
    current directory is that program's, which `nya check` resolves from there alone, and is not asked. A checker's
    error is `nya check`'s to report and changes no answer's exit.
  Rejected: a pattern language in `symbols` (R-340 names none), matching whole symbols (every function over a type would
  match the type's name), and answers from a tree with syntax errors (a cold run has no last good tree, R-340's
  `stale`).
- 2026-12-23, what of a durable workflow runs again, decided by the agent under the principles of R-224, "a seed replays
  exactly" and "each step carries a version", and of R-200, a `with` replacing one field: a workflow records its steps,
  the code outside them runs again each time the run goes on, that code draws from one stream and each step's body from
  a stream of its own, all derived from the run's key, and every other effect belongs inside a step. R-224. Found by
  writing `std/workflow`: R-224 said a workflow "records its crossings", which elsewhere are the calls through an effect
  table, R-165, and then spoke of steps, without saying what a draw outside one gives after a restart. It narrows that
  word to the steps, the reading its versions and the replay "up to the first changed step" need, and reverses nothing
  else. Rejected: every effect of a workflow recorded, as R-165 records a run (a row for each clock read, and a history
  that breaks with any change of the code between two steps), one stream for the code and the steps (a step read from
  its record draws nothing, so every later draw shifts), and simulated effect tables around the workflow's code (they
  would hide that a file or a clock was read again).
- 2026-12-23, the backend's review fixes, decided by the agent under the principles of R-017, R-294, R-303 and R-347:
  the IR hash writes the count of a call's arguments, of a constant's relocations, of a function's blocks and of a
  terminator's edges before them, and whether a trap has a message, so no two functions write one byte sequence. The IR
  verifier keys an undefined callee's one signature by its symbol's bytes, as codegen declares it, and refuses a load
  from an aggregate's value, and a store or a copy at one, that the layout's size or alignment does not hold. A `b1` is
  an `i8` outside a branch, a nya prototype takes and returns 8- and 16-bit classes as `i32`, `aarch64` runs narrow
  checked arithmetic and division at `i32`, and a shift's count is masked to the width after its trap check,
  COMPILER_SPEC, Backends, linking and targets, tested by running every scalar row's IR through the devenv's `llc`; what
  still falls back, `wasm64`'s rows, 128-bit values and the parameters past the registers, contradicts R-294 as written
  and is a question in `TODO.md`. The minimum by minus one is one compare, of the two operands' differences from them
  or-ed together. A C function is declared with the signature of its file module's first call of it, whichever part of a
  split module holds the call, `no-builtins` as a definition is, so LLVM infers nothing from a library name; a native
  call through an address states its own type, but WebAssembly types the function, so on `wasm64` one without a call in
  its file module to type it, or with two calls there of two types, is a code generation error. A nya function of
  another file module is declared the same way, by the module's calls, which the verifier holds to one signature, and
  refused on `wasm64` when its address alone is named. A C scalar is widened as the pinned clang 23.1.7 widens it: under
  32 bits by its own sign on `x86_64`, `riscv64` and `wasm64`, a 32-bit one by sign on `riscv64`, only `b8` on Windows,
  and nothing on `aarch64`, whose callee leaves a result's upper bits unspecified. These classes are the temporary
  `c_scalar_classes`, since the Plan has clang classify every C signature from P3, an aggregate's among them, where the
  entry of 2026-12-22 on week 4's nya IR says P8. A test holds them to the pinned clang itself: C calls over every
  scalar class, in the registers and past them, taken and returned, compile to the instructions clang gives the same
  calls in C, on every target row of R-012. A 128-bit C scalar on `x86_64-windows`, which clang passes by a pointer and
  returns in a vector register, is reported as not supported yet, P3, never passed as a pair of registers. The shape
  test of R-294 takes the volatile flag of `llvm.memcpy` and `llvm.memset`, an immediate `i1 false` LLVM's own signature
  asks for, as no value. A link that fails before the linker runs, two objects of one name, a path that is not UTF-8 or
  an object that cannot be written, removes the executable as every failed link does. Reverses the C import declared
  `void()`, which made LLVM's `wasm64` backend drop a call's arguments. Rejected: a verifier rule that every call of a C
  function has one signature (a file may import one symbol under two types, a program error at most, never an internal
  one), the widened arithmetic on `x86_64` too (its FastISel takes the narrow intrinsics, and the instructions per line
  would rise), and refusing `call_c` on `wasm64` and `riscv64` until P8 (a scalar of 64 bits or fewer crosses there as
  clang passes it).

- 2026-12-23, a debugger's checkpoint includes the counter pages of `std/crypto`, R-165. Decided by the agent under the
  principle that a replay reruns the program bit for bit. An `aead.Channel` counts its nonces, and an `exchange.Opening`
  marks that it was spent, in a page of its own beside every arena, so that `Arena.restore`, `engine/rewind` and a
  saved file cannot take the count back and use a nonce twice; a state behind its page traps. A checkpoint of
  `context.state` alone would trap the same way at the first step back. In a replay a number used again harms nothing,
  since every effect is answered from the recording and no message leaves the process. Rejected: the count in the arena
  (a restored world would encrypt two messages under one nonce), and no trap under a debugger (the build under it would
  no longer be the one that was recorded).
- 2026-12-23, a clause that is asked and never traps, decided by the agent under the principles of R-240, "never by
  trapping on what a user typed", and R-121, a trap never unwinds. R-240, R-252, R-290, R-347, COMPILER_SPEC, nya IR and
  Intrinsics. `convert.checked` was to give `.none` for what a clause refuses, and no requirement said what gives that
  answer, what happens where the clause itself overflows on hostile input, or how a struct with a clause is filled field
  by field from input without a trap at its first field. So: `meta.value_broken` answers in every build, a trap inside
  an entry counts as broken, and a local of `meta.unwritten` is checked where it is read whole. A clause is asked
  through a second copy of its code whose trap sites answer instead. It narrows one thing R-240 said: the bare block was
  the one way to defer a check. It lands with R-240 at P5, but a union's clause with unions at P6, and the answer for an
  unwritten byte with R-277's mask and `checks = .off` with R-121's table at P6. The struct of the same layout comes
  with R-252 at P10; until then a struct is filled in a local of `meta.unwritten` and asked there, and a union has a
  twin without the clause written beside it, whose layout is the same by R-330, since R-170 does not say yet how the
  tags of `meta.union_make` number. Found by the reviews of `std/serde`, `std/cli` and `std/net`, where each reader
  trapped on input. Rejected: a callee that fills its caller's storage through a `*mut` with no check (the callee cannot
  know whether the place is storage or a value, and a value would stay broken; it fills the form without a clause), a
  public cast from the base to `T` (a way around the constructor of R-154), catching the trap (it never unwinds, and
  `testing.boundary` is for tests alone), a clause limited to entries that cannot trap (`start + count <= bound` is the
  common one, and every author would have to write it another way), evaluating the clause in wider numbers (it covers
  overflow alone, not an index or a division), a clause that reaches C let through (nobody can say that it does not
  fault), and a mask of written bytes kept in `release` for this alone (a reader that forgets a field is a bug its tests
  find).
- 2026-12-23, zero defaults in bound C structs, decided by the designer: each field of a struct `nya bind` writes has
  its zero as its default. R-304, R-049, R-086, P8. Reverses the binding without defaults, under which R-049 made every
  literal name every field of a C struct, SDL's padding fields among them, and R-086's rule that a `.ni` states no
  value, for a field's default alone. The price: a forgotten field of a C struct is no error, as in C. Taken with it by
  the agent, under R-086's "holds no code": the default is a literal, so a union and an enum that names no zero have
  none and `meta.zero(T)` stays the way for the structs that hold them. No golden case changes, since those of `nya
  bind` compare the files' names, and no frozen hash; new, for the change that lands the binder:
  `s22_r304_bound_struct_fields_default_to_zero` and `s22_r304_bound_union_field_has_no_default_error`. Rejected: no
  defaults, `meta.zero(T)` and one assignment per field being the way (most of the length of a program that calls SDL's
  GPU API).
- 2026-12-23, reading a texture in a shader, decided by the designer: `sample`, `sample_level` and `load`, functions
  attached to `gpu.Texture2D(T)`. R-092, R-094, R-095, COMPILER_SPEC, The SPIR-V backend and Intrinsics; P10 as before.
  Reverses nothing: R-092 bound textures and named no read. Taken with it by the agent, under R-094's fixed subset,
  R-091's traps and R-142's one error per cause: `sample` in fragment entries alone, since its level comes from the
  neighbouring pixels, and the other two in every stage; the two sampling reads over `f32` lanes alone, which is what
  WGSL samples; the `bounds` trap of `load`, for which `ImageQuery` joins the subset, since Vulkan leaves a texel
  outside the image undefined where the CPU run traps; and the texture's form on the CPU. The error of the entry on
  writable textures for reading one of another format than the three `r32` ones now has its form, a `load`. No golden
  case changes; new, for the backend's change: `s31_texture_load_on_the_cpu`, `s31_texture_sample_on_the_cpu`,
  `s31_texture_load_past_the_edge_traps`, `s31_texture_sample_in_vertex_entry_error`,
  `s31_texture_sample_without_sampler_error`, `s31_texture_sample_integer_texel_error` and
  `s31_writable_texture_load_of_another_format_error`. Rejected: other names (the engine's shaders use these three
  already), and by the agent any value for a `load` outside the texture (the GPU run would differ from the CPU run in
  silence).
- 2026-12-23, the vertex's and the instance's number in a shader, decided by the designer: a vertex entry asks for them
  with `@gpu.vertex_index` and `@gpu.instance_index` on `u32` parameters. R-090, R-092, R-093, COMPILER_SPEC, The SPIR-V
  backend; P10 as before. Reverses R-092's list of marks without them, under which one triangle needed a vertex buffer
  and its upload. Taken with it by the agent, under R-073's one job per mark and R-095: the errors at the mark, and the
  draw's first vertex and instance as SDL states them, since hiding the difference on Direct3D 12 would take a uniform
  the program never declared. No golden case changes; new, for the backend's change:
  `s31_vertex_index_draws_without_a_buffer`, `s31_vertex_index_in_fragment_entry_error` and
  `s31_instance_index_of_another_type_error`. Rejected: a vertex buffer that holds its own numbers (an upload per
  program for what the GPU already knows).
- 2026-12-23, frame pointers in every build, decided by the designer: `release` keeps them as `debug` and `dev` do.
  R-242, R-134, R-013, R-404, COMPILER_SPEC, Backends, linking and targets, and Hot reload; P3, where `release` begins.
  Reverses COMPILER_SPEC's frame pointers in debug and dev builds alone, under which a release build's stack trace could
  be short or wrong while R-242 promises one in every build. The cost is not measured yet: the C twins of
  `benches/runtime_release` measure it from P3 on, each built with frame pointers and without. Taken with it by the
  agent, under R-242's "a C frame symbolized": the program's C sources and the shipped archives keep them too, since one
  C function without them cuts the chain, and leaf functions as well, or a trap in one would lose its caller. No golden
  case and no frozen hash changes. Rejected: no frame pointers in `release` (a crash report's stack is what a shipped
  program leaves behind), and by the agent a walk over DWARF unwind tables on the other targets (a walk in the running
  program would have to read and trust large tables).
- 2026-12-23, locals named as the prelude's names, decided by the designer: a `let`, a `let mut`, a pattern binding or a
  parameter may take a name the prelude has, `tag` or `program`. R-210, R-258; P2 for the names R-258 has there, the
  rest with their names, as before. Reverses R-258's clause that any binding named `tag` is the shadowing error, for
  locals alone; a constant of a prelude name stays that error, in a file scope and in a body, since a file whose
  `Option` is another type than its neighbour's reads wrongly. Taken with it by the agent, under R-271's hygiene: the
  prelude's templates keep their own meaning under such a local, so a parameter named `Option` changes no `for`. The
  golden case `s10_shadow_prelude_tag_error`, P6, `let tag: u32 = 1;`, becomes a running case that prints `one`,
  `s10_local_named_tag_run`; the file-scope cases `s10_shadow_prelude_name_error`, `s05_prelude_name_shadow_error`,
  `s01_prelude_*` and `s02_prelude_shadow_*` stay. No frozen hash changes, since the frozen tests of R-210 and R-258
  bind constants. Rejected: the error for every binding (each name the prelude gains would break programs that use the
  word for a local), and by the agent the same freedom for constants (they are seen by a whole file or handed on with
  `pub`).
- 2026-12-23, the fix of a missing `;` inside a line, decided by the designer: it is `suggested` where another statement
  follows on the same line, and R-309's mutation suite accepts that. R-141, R-309; P2 as before. Confirms R-141's text
  of the entry on simulated paths and the first goldens, there decided by the agent, and reverses what R-309 still
  asked: that `nya fix` restores every program whose `;` was deleted. In `let sum := left right;` an operator is as
  likely to be missing. The pass rate's budget stays at 90%. Taken with it by the agent, under the rule that a certain
  edit is one `nya fix` may apply unseen: such a case still has to show the `;` as a `suggested` edit. No golden case
  changes. Outside the hashed test functions the mutant generators behind `fix_certain`, in `tests/diagnostics.rs` and
  for `tests/frontend/diagnostic.rs`, take the line into account; no frozen hash changes,
  `r141_missing_semicolon_gets_a_certain_insert` deleting a `;` at a line's end. Rejected: `certain` everywhere (`nya
  fix` would write a program nobody meant), and by the agent leaving such mutations out of the suite (its rate would
  then say nothing about them).
- 2026-12-23, the hash of `Map` and `Set`, decided by the designer: SipHash-1-3 with a key drawn once per process, in
  place of wyhash. R-226, R-200, R-227; P7 as before. Reverses S2, K10 of the entry that seeded wyhash from the creation
  site and `context.entropy`: a word and its complement collide under wyhash 11, 23 and 51 times as often as chance in
  models of 6, 8 and 10 bits, so a server's maps could be made slow from outside. The cost, measured in C with `clang
  -O2` on a loaded Ryzen 9 9950X3D, an operation under wyhash against SipHash-1-3: at 1,000 entries 6.6 ns against 9.6
  ns with keys of 8 bytes and 8.4 ns against 12.8 ns with 32; at 1,000,000 entries 10.6 ns against 18.7 ns and 15.5 ns
  against 31.2 ns. Taken with it by the agent, under R-079's compile time code without entropy and R-224's replay: the
  key is a field of the context, fixed under simulation, in a test and at compile time; a map built at compile time
  takes the process's key at its first growth; a system without entropy gets a key made from the clock, the process id
  and an address, and a warning; and `hash.of` stays as it is, the hash that may be stored. No golden case and no frozen
  hash changes. Rejected: wyhash with secret constants (the same models still collide), and by the agent a key drawn for
  each map (each creation would draw entropy).
- 2026-12-23, LibTomMath ships beside LibTomCrypt, decided by the designer. R-403, R-404, the layout's
  `vendor/libtommath/`; P8 as before. Reverses the shipped libraries' list without it, under which LibTomCrypt, which
  has no big numbers of its own, could verify no RSA and no ECDSA signature. The pin: LibTomMath v1.3.0 of 2024-03-27,
  commit 95d80fd8229d, Unlicense, from https://github.com/libtom/libtommath, checked on 2026-12-23 to be the newest
  release, a prerelease of 1.3.1 aside. Its `SOURCE` lists every C file of its root, no define and no patch;
  LibTomCrypt's gains the define `LTM_DESC`, the include path to `tommath.h` and LibTomMath as the archive after it.
  Built with clang 23.1.7 at `-O2` for `x86_64` Linux the archive is 307,084 bytes, 66,920 of them code; with it the
  ES256 example of RFC 7515, A.3, verifies, a changed one is refused, and an RS256 signature made by OpenSSL is
  accepted. Taken with it by the agent, under R-403, which ships such a library where another needs it: no binding. No
  golden case and no frozen hash changes; `xtask/archives.toml` gains its hashes. Rejected: TomsFastMath (its largest
  number is fixed when it is built), GMP (LGPL, copyleft), and no big numbers (no RSA or ECDSA signature could be
  checked).
- 2026-12-23, the end of a walk, and a free under one, decided by the designer: a walk may define `end`, which `for`
  calls on every exit, `break` included; and a `free` under a walk of a handle pool takes effect at once, only the
  slot's reuse waiting. R-194, R-187, R-231, R-217, R-275, R-390. Reverses the entry of 2026-12-22 where it defers the
  free itself to the walk's next `next`: until then a stale handle read a value the program had freed, a second `free`
  went unreported, and a walk left by `break` has no next `next`. What it protected, the pointer the body holds, stays.
  Taken with it by the agent, under R-056's defer on every path: `for` writes one `defer`, so no new form of the
  language is needed, and `unroll for` ends its walk too; with `end` a `for` always gives its slot back, so no limit on
  waiting slots and no forced reuse is needed; an iterator given to a `for` is ended by it, and only a walk that its
  type's `walk` returns as a pointer by its owner; `end` is looked up in the scope of the walk's type and has one
  meaning there, so no loop calls a function its walk's author did not write for it; R-390's rule for when a `defer` is
  live, read from the checked instance and never from what an optimizer finds, so that every executor decides it alike,
  for `tail` and for a self call without it, without which every `return tail f();` inside a `for` would stop compiling,
  while over a walk with `end` the error is right, since the end has to run after the call; `free(handle)` as the one
  name for a value, `destroy()` for the pool; the trap of kind `assert` where both copies of a walk of a handle pool
  move on or end, R-187, since two would give one slot back twice; and, as a consequence of an adapter's `end`, that
  `return tail` inside a `for` over an adapter of `std/iter` that holds another walk is an error even over a plain
  slice, while `iter.reverse`, `iter.chunks` and `iter.windows`, which hold none, allow it. The cost at compile time,
  measured on 2026-12-23 on `wip/p1b-expand`: a template cannot tell whether a walk has an `end`, so every `for` expands
  to one statement more, `defer walk_end`, also where it does nothing, which raises the instruction counts of the
  `expand` bench by 0.64 %, of `expand_nested` by 1.49 % and of `check` by 0.19 %. It needs P3's `defer`, so
  `std/core.nl` does not write it before P6. P1b's expansion gate, `benches/compile_body`, measures `for` apart; the
  statement lands with R-194 at P6 and is held against that number, and if it costs too much it is written only once the
  walk's type is known. Phases stay: R-194 and R-231 at P6, R-187 at P9; R-390, P3, gets that rule at P6. The golden
  case `s12_handle_pool_destroy_during_walk`, P9, calls `enemies.free(id)` in place of `enemies.destroy(id)` and keeps
  its output; new: `s12_walk_end_runs_on_every_exit`, `s12_tail_inside_for_run`,
  `s12_tail_inside_for_over_walk_with_end_error` and `s12_handle_pool_free_then_break_reuses_slot`. No frozen hash
  changes. Rejected: at most 16 waiting slots and a forced reuse (a full pool of 4 would refuse the next `insert` for
  good after a `break`), and a closure given to the pool, `pool.each(fn ...)` (a `break` or `return` cannot leave it).
- 2026-12-23, the allocator of a new thread, decided by the designer: a thread gets an arena of its own as
  `context.allocator`, `join` hands it to the thread that joins, and sharing one is asked for by name. R-200, R-250,
  R-188; P9 as before, with the per-thread split. Reverses S1, K9's clause that `context.for_thread` gives a thread its
  parent's `allocator`, and the child arenas `thread.group` alone gave its workers: an arena takes pushes from one
  thread, and a started thread runs beside its parent, so the default was a race no call showed. Of 16 starts read in
  the standard library and the engine none wanted the parent's arena: three pushed into it beside the parent, three
  could, three replaced it by hand and seven pushed nothing. The container a worker grows first, for which K9 kept the
  parent's, stays valid through the hand-over. The cost: address space and one written page per thread, given back with
  the joining thread's arena, so a program that starts and joins threads for ever resets that arena. Taken with it by
  the agent, under R-297's race detector and R-121: `child()` and `adopt()` of R-188, the two calls that make such an
  arena and hand it over; pools and servers follow the same rule and refuse one named `allocator` for several workers.
  No golden case and no frozen hash changes. Rejected: a lock in every arena (each push of every program would pay for
  it), and no allocator until the call names one (every start would write the same line).
- 2026-12-23, every command's output and exit code, decided by the agent under the principles of R-336, R-337, R-001,
  R-140 and COMPILER_SPEC's Failure modes: `-help` is a `help` event carrying its `text` and ends in the summary as
  every line does, and R-336 names the `version` and `dump` events beside it. A build that fails past the program's
  checks is one error diagnostic at the root file's start, counted in the summary, its reason on one line: `N0028`, exit
  3, when the environment failed, a linker that did not start, died or could not write, a file that was not written, an
  executable that did not start; `N0029`, exit 1, when the linker refused the objects, which an imported symbol no
  library defines or one that is no function causes; `N0027`, exit 1, when a signal ended the program under `nya run`,
  so a reader of the JSON lines tells it from a program that exited 1. `cc` exits 1 whether its `ld` refused the
  objects, died or could not write, and what it prints holds the program's own symbols and paths, so the exit codes
  alone tell the cases apart: a link that exited 1 runs once more, since objects are refused every time and a signal
  comes once, and then a control link follows, the same linker writing the same path from the same files, each copied as
  data, with `main` defined on the command line and a name defined twice allowed, since the linker names each file's
  data by its path with every byte but letters and digits as `_`. If the link exits 1 again and the control succeeds,
  the objects were at fault, and every other failure is the environment's. gcc's `cc` gives no code of its own for an
  `ld` that a signal ends every time over these objects and never over the control, so that one reads as a refusal, its
  message quoting what `cc` said, until the lld of P8 is linked in. Rejected: the words `cc` prints for a signal (a
  symbol or a directory of those words made a refused program the environment's fault), a repeated link that succeeds
  taken as the build's (it would hide a linker that dies now and then), a second link under `--warn-unresolved-symbols`,
  which knows one refusal of many, and a control over a small object, which fits a disk the program does not. A
  `@c_import` symbol that is empty, holds a control character or a parenthesis, starts with `.` or with `llvm.`, or is
  `main` is `N0013` at the mark, R-057, from every command that checks: codegen cannot declare it beside the assembler's
  labels and sections, LLVM's intrinsics, the emitted C `main` and the stable symbols of R-025, and no C library defines
  it. A module LLVM fails on, one the IR verifier refuses, a panicked codegen job and two modules of one name go through
  the crash funnel, exit 4 with the report and the replay line: a verified module is written and emitted in memory, so
  no failure of it is the machine's, and an error LLVM only reports to its context while it emits the object fails the
  module too, since the object it returns is wrong. This amends COMPILER_SPEC, Failure modes 9, which called a signal in
  lld an internal error: until P8 the linker is a process of its own, whose death is mode 33, and 9 keeps the lld linked
  into `nya`; modes 33 to 35 are the three codes. A signal in the compiler stops its thread for good and a thread
  waiting since `main` writes the report and the summary and exits 4, so mode 9's other jobs finish after a panic alone.
  An argument that is not UTF-8 is a usage error with its summary, in the form the other arguments ask for. A failure
  with no file to point at, the worker threads, the current directory, `-compiler_trace`'s file or standard output,
  stays a message on standard error, exit 3, since a diagnostic's primary span names a source file, R-140, and none of
  them has one. `nya run`'s summary keeps the check's counts beside the program's exit code, and a command that stops,
  at a phase not supported, a panic or a signal, keeps what it counted until then; `short` and `human` write the
  program's bytes untouched, each on the stream the program wrote, so a redirect of either separates them; nya's next
  line on a stream the program left inside a line starts a new one, since a reader of `short` takes each line for one
  event. A write to standard output that fails is kept by `Console::output_error`, a fault of `Faults` the seed draws,
  and a command that would have exited 0 exits 3, which the summary names when it is still written; a reader that closed
  the pipe asked for no more, so the outcome's code stands. A module's name, its object's file name, is its path with
  every byte but letters, digits and `_` escaped, `a/b.nl` as `a--b` and `a-b.nl` as `a-2db`, so no two files share one.
  `-target` takes R-012's pairs, any other a usage error naming them before `-target` lands at P8; `nya debug` takes
  `-mode` and `-target`. A seeded property of `tests/cli/commands.rs` draws argument vectors, sources, read faults and
  scripted processes and holds every line to the schema, its one summary and the exit code its events tell. Rejected:
  exit 3 for every failed link (a misspelt import is the program's), exit 1 for every link the linker process exited
  from (a full disk is not the program's), telling an undefined symbol from other refusals by the linker's words (each
  linker words it its own way), the error's text only on standard error (a reader of the JSON lines would see an exit
  code and no reason), a `json` form for usage errors (the line that would ask for it did not parse), and jumping out of
  the signal handler back into the job (it would skip the destructors of the Rust frames that build the module, which
  Rust leaves undefined, and the memory a faulting LLVM leaves behind is not to be trusted by the jobs after it).
- 2026-12-23, module names past a file name's length, decided by the agent under the principles of R-011 and R-380 (a
  valid program builds): an object is a file named by its module, and a file system takes 255 bytes, which a deep
  directory or a file name of 43 letters like `é` passes once escaped. A name of at most 244 bytes stays as it is, which
  leaves room for `.<part>.o` with the 8 digits a split module's part may have. A longer one keeps its first 210 bytes,
  less where the cut would fall inside an escape, then `-h`, which no escape spells, and the 128-bit xxh3 hash of the
  whole escaped path, so a cut name is no other path's, two cut names meet only where the hashes do, and it is the same
  on every machine. The linker's temporary file loses the executable's name for the same reason. Rejected: a hash on
  every name (a short path needs none to be told apart, and a dump reads worse), objects in directories like the sources
  (a part of a path may pass 255 bytes too once escaped), and a counter (it depends on the other files).

- 2026-12-23, a program's streams under `nya run`, decided by the agent under the principles of R-336 and R-337: what
  the program writes goes to the same stream of `nya` as it comes, and it reads `nya`'s own standard input, where `nya`
  gave it none and held its output to its end, so no prompt showed and an endless writer under `head` or onto a full
  disk never ended. A stream that `nya` can no longer write closes the program's own. A program that a signal ends once
  such a write failed is the environment's `N0028`, exit 3, never its own `N0027`; a reader that left is no failure. An
  `output` event under `json` holds whole characters, one cut by a read waiting for its rest. The program writes to
  pipes, so it sees no terminal. Rejected: the program on `nya`'s own descriptors, which would show it the terminal,
  since `nya` then cannot tell whether the program left a line open before its own next one, nor write the events.
- 2026-12-23, rows for the modules of `std` and `engine`, decided by the agent, under the principles of R-021 (a module
  is a file or a directory imported by its path) and one place for a fact. File system structure, The standard library.
  The map gains the modules that the trees of `std` and `engine` hold and it did not name, `engine` a block of its own,
  each directory with one row for the purpose its files share. `cargo xtask structure` does not read the map, so a row
  may stand before its module lands. The rows from `shaders.rs` to `budgets.toml`, which an earlier change had run
  together into prose, are rows again. No phase and no golden case changes. Rejected: a row per file (hundreds of lines
  that say what each file's first line says).
- 2026-12-23, the list of what a program holds open, `context.live`, asked for by the coordinator, written from
  `std/live` as built and decided by the agent, under the principles of R-259 (observability is library code) and the
  designer's "We focus on extreme inspectability, traceability, and logging, as well as simulation testing". R-432 is
  new; R-200, R-208, R-227, R-265 and R-412 name it; R-412 said that `std/log` serves the list on the control socket,
  which the console's commands do. P7 with `std/test`, on one thread, its share across threads P9, its place in a crash
  report P10. One registry serves the program, the console, the control socket, the crash report and the leak checker,
  so they never differ. Rejected: a list per module, each with its own printing (a crash report would have to know them
  all), a list only in measuring builds (a shipped program that misbehaves is the one to look into), and a number shown
  as 0 where a build does not measure it (a wrong answer). No golden case and no frozen hash changes.
- 2026-12-23, `-timeout` and `-jobs` of `nya test`, and the word on a test that still runs, asked for by the
  coordinator, decided by the agent, under the principles of R-337 (a wrong flag is a usage error) and R-336 (stdout
  holds results alone). R-009, R-336, the command table; P7 as before. A test that never ends otherwise holds up the
  whole run, and a machine under load needs fewer processes. 60 s is a bound for a hung test, no budget for a slow one.
  Rejected: a timeout for the whole run (it names no test), and the line as an event on stdout (it reports a moment of
  real time, so two runs would differ). No golden case changes.
- 2026-12-23, control characters in a field's value, asked for by the coordinator, decided by the agent, under the
  principles of R-209 (one line per call) and R-106's escapes. R-209, P7 as before: `io.print_fields` quotes a label or
  a value that holds a control character, a line separator or a mark that turns the writing direction. Until then a line
  break in a value ended the line and let the value write one of its own, and an escape sequence reached the terminal.
  Rejected: dropping such characters (the reader would not learn that they were there). No golden case changes.
- 2026-12-23, one naming system for operations, by the designer, who read `@precedence(.bit_and) @intrinsic("u8.and")`
  in `std/core`: an operation has one name, never two. The rule and the words are chosen by the agent under that. A name
  is full words, never an abbreviation; an operation alone in its precedence group carries the group's name; a variant
  puts its qualifier last. It covers the scalar rows, arithmetic, bitwise, comparison and float; the other rows,
  `atomic_rmw` among them, keep their names. The group names of R-269 are public syntax and stay, and nya IR's opcodes,
  R-347, with the intrinsics that take their names, R-247, change to match: `subtract`, `multiply`, `divide` and
  `remainder`, their `_wrap` and `_overflow` variants alike; `shift_left` and `shift_right`; `bit_and`, `bit_or`,
  `bit_xor` and `bit_not`, which leaves `and`, `or` and `not` to the logical operators, R-101; `equal` and `not_equal`;
  `compare_less`, `compare_less_equal`, `compare_greater` and `compare_greater_equal`; and `float_add`,
  `float_subtract`, `float_multiply`, `float_divide`, `float_negate` and `float_multiply_add`, spec text until P3.
  LLVM's own names stay LLVM's. No opcode's encoding, meaning, trap or place in the table's order changes, so the LLVM
  IR and the objects are the same bytes. Two gate tests spelled an old name and are rehashed, each meaning what it
  meant: `r350_yield_is_an_opaque_call_llvm_neither_removes_nor_duplicates` names `multiply_wrap` in its failure
  message, and `r278_the_bound_is_one_unsigned_compare_before_the_bounds_trap`, which found the comparisons by their
  `compare_` prefix, takes `equal` and `not_equal` beside it. Reverses the opcode names of the entries of 2026-12-22 and
  2026-12-23, which keep them as history. Rejected: renaming the precedence groups after the opcodes (public syntax),
  and keeping `compare_equal` (the group is `equal`).

- 2026-12-23, the printing calls are `print`, `println`, `eprint` and `eprintln`, by the designer: `io.print_line`
  becomes `io.println` and `io.error_line` becomes `io.eprintln`, and beside each stands the same call without the
  newline, `io.print` and `io.eprint`, R-209, R-317, R-130. `io.print` follows the flushing R-317 already states, before
  input is read among it, so a prompt with no newline shows. `println` and `print` are functions of `std/io.nl` until
  P5's macros and carry the temporaries `println_function` and `println_write_results`, the renamed rows of
  Development's table; `eprint` and `eprintln` come at P8 with the rest of R-317, the phase `io.error_line` had. The
  misspelt `print_lines` of the scope pattern's tests is `printlns`, one letter from the name as it was. Positions the
  golden document expects after a name on its line move with it. Older entries keep the old names. The gate tests whose
  text holds `io.print_line` are rehashed, the name alone changed in each: `tests/backend/link.rs`:
  `r197_a_dead_branch_and_an_unreached_function_cost_nothing_in_the_executable`; `tests/backend/lower.rs`:
  `r067_limit_calls_traps_on_the_call_past_its_bound`, `r067_limit_depth_traps_naming_the_entry`,
  `r154_inherited_function_returning_a_result_gives_the_predicate_error_never_a_trap`,
  `r154_inherited_function_returning_an_option_gives_none_never_a_trap`,
  `r154_predicate_checked_at_run_time_and_on_inherited_results`,
  `r240_checks_off_removes_clauses_but_not_a_distinct_predicate`,
  `r240_failed_entry_names_the_first_failing_entry_in_written_order`,
  `r240_named_return_defaults_and_mut_borrowed_variables_are_checked`,
  `r240_struct_clause_checked_at_statement_end_and_call_return`,
  `r240_struct_clause_checked_at_the_end_of_a_plain_statement`, `r240_variable_clause_checked_after_every_assignment`;
  `tests/backend/macro_native.rs`: `r274_prelude_macros_ship_compiled`; `tests/cli/commands.rs`:
  `r059_for_walks_arrays_strings_character_ranges_and_iterators`,
  `r100_character_literal_holds_its_scalar_value_at_run_time`,
  `r106_string_bytes_start_passes_to_c_and_escapes_give_their_bytes`, `r107_from_utf8_and_from_c_validate_at_run_time`,
  `r107_string_slice_off_a_character_boundary_traps_with_bounds`,
  `r107_text_buffer_copy_lossy_and_c_string_write_into_an_arena`, `r107_text_cut_splits_at_the_first_separator`,
  `r107_text_views_at_run_time`, `r108_char_walk_skips_surrogates_and_from_checks_the_scalar_range`,
  `r109_string_walk_yields_each_scalar_value`, `r110_strings_compare_by_bytes_pointers_by_pointee_and_nan_unequal`,
  `r111_string_switch_matches_by_bytes`, `r112_join_writes_the_parts_into_an_arena`; `tests/frontend/build_loop.rs`:
  `r197_a_constant_build_nl_and_the_program_share_is_evaluated_for_each_under_its_own_mode`; `tests/frontend/check.rs`:
  `r030_b8_and_b1_are_equatable_and_hashable_by_value`, `r037_enum_is_ordered_only_where_its_scope_attaches_compare`,
  `r037_enum_values_number_from_zero_and_convert_both_ways`,
  `r053_captures_read_and_write_the_callers_locals_through_dollar_and_closure_parameters`,
  `r066_a_capture_block_has_its_last_value_and_return_break_and_continue_act_on_the_enclosing_function_and_loop`,
  `r083_a_type_built_around_a_table_calls_that_tables_functions`, `r120_implicit_variant_wraps_at_every_site`,
  `r120_none_is_built_only_by_name_and_zero_only_for_a_pointer_optional`,
  `r120_one_of_builds_a_union_of_implicit_variants_named_by_type`,
  `r120_type_parameters_bind_pointees_constructors_and_operand_joins`,
  `r120_wrap_chains_outer_first_and_type_parameters_bind_through_the_payload`,
  `r197_a_dead_branch_error_fails_the_build_in_every_mode`, `r197_a_dead_branch_evaluates_no_constant_used_only_there`,
  `r197_a_dead_branch_is_checked_for_names_types_and_signatures`,
  `r197_a_dead_branch_runs_no_requires_creates_no_instance_and_expands_no_macro`,
  `r197_a_dead_switch_arm_is_checked_and_runs_nothing`,
  `r197_an_unroll_for_copy_drops_its_if_let_over_a_compile_time_none_unchecked`,
  `r200_a_tagged_context_field_starts_from_its_defaults_and_with_replaces_it_in_place_for_its_block`,
  `r200_check_context_lists_the_context_fields_each_function_and_its_callees_reach`,
  `r200_the_context_environment_holds_the_program_arguments`,
  `r200_the_context_environment_holds_the_program_name_executable_working_directory_and_process_id`,
  `r200_with_restores_the_field_when_its_block_is_left_by_return`,
  `r211_payload_is_any_type_and_meta_variant_names_the_current_one`,
  `r212_variant_struct_scope_and_tuple_patterns_bind_names`,
  `r213_anonymous_union_is_structural_and_holds_a_trace_handle`,
  `r213_trace_handle_is_empty_until_recorded_and_no_part_of_the_value`,
  `r213_tuple_is_a_structural_product_built_read_and_destructured`,
  `r214_tree_in_an_arena_clones_deep_into_another_arena`, `r214_type_holds_itself_through_a_pointer_or_a_slice`,
  `r215_generic_and_empty_unions`, `r223_own_attachment_wins_over_shape_default`,
  `r223_subject_scope_shapes_tried_before_caller_shapes`, `r223_total_order_of_f32_tells_zeros_apart_and_a_nan_equal`,
  `r226_hash_of_is_stable_and_custom_identity_hashes_consistently`,
  `r237_equatable_and_hashable_induced_over_products_sums_and_enums`,
  `r237_formattable_and_defaultable_induced_print_the_debug_form_and_the_declared_default`,
  `r237_induced_hash_walks_parts_never_padding_or_packed_bits`, `r237_program_shape_induced_over_parts`,
  `r239_b1_is_read_and_written_by_value_and_widens_to_b8`, `r258_prelude_is_seen_without_import_and_only_std_core`,
  `r373_constructor_shape_met_by_attachments_and_called_as_method`, `r380_missing_import_names_are_one_diagnostic`,
  `r380_missing_path_imported_twice_is_reported_once`; `tests/frontend/constant.rs`:
  `r290_type_handle_read_at_run_time_is_error_naming_field`; `tests/frontend/diagnostic.rs`:
  `r140_unresolved_import_lists_the_scopes_closest_first`, `r141_unimported_scope_gets_its_import_as_a_certain_edit`;
  `tests/frontend/expand.rs`: `r195_formatter_leaves_literal_text_as_it_is`,
  `r195_hole_bound_as_value_never_spliced_as_text`, `r195_prefixed_literal_hands_raw_text_to_compile_time_function`,
  `r209_debug_form_quotes_and_reflects`, `r209_default_forms_print_each_scalar`, `r209_hole_options_format_values`,
  `r209_option_not_fitting_its_value_fails_at_its_byte`, `r209_variadic_values_keep_their_types_and_pass_on_whole`,
  `r255_expression_parameter_places_its_tree`, `r255_kinds_checked_at_the_splice_and_code_only_at_compile_time`,
  `r255_macro_expands_where_it_stands_and_helpers_return_trees`,
  `r255_macro_with_several_outputs_returns_a_scope_the_caller_binds`,
  `r255_macros_and_literal_functions_are_never_overloaded`, `r255_name_built_with_meta_name_binds_in_the_caller`,
  `r255_names_in_a_quote_never_capture_caller_names`,
  `r255_quote_of_several_statements_is_a_hygienic_block_valued_by_its_last`, `r255_spliced_name_binds_in_the_caller`,
  `r267_quote_and_user_macro_run_compile_time_code`, `r268_block_operand_return_leaves_enclosing_function`,
  `r268_eager_operand_runs_once`, `r268_lazy_operand_runs_only_where_spliced`,
  `r268_limit_operand_bounds_the_template_loop`, `r268_pattern_operand_binds_in_body`,
  `r268_place_operand_walks_the_array_not_a_copy`, `r268_prelude_operator_requires_fails_at_the_form`,
  `r268_user_operator_running_code_evaluates_its_eager_operand_once`, `r271_attachment_found_at_expansion_site`,
  `r271_bare_break_and_continue_act_on_the_for`, `r271_break_in_code_operand_reaches_caller_loop`,
  `r271_continue_in_loop_body_operand_acts_on_template_loop`, `r271_prelude_expansions_interned_by_template_and_shape`,
  `r271_template_local_never_captures_caller_name`, `r271_user_label_stays_lexical_across_expansions`,
  `r272_error_inside_if_let_names_the_if_let_at_the_use`, `r272_error_inside_if_names_the_if_at_the_use`,
  `r273_operand_tokens_keep_user_spans`, `r273_template_tokens_keep_definition_span_and_expansion`,
  `r274_expansion_reexpands_to_depth_64_then_errors_with_its_chain`, `r274_macro_with_an_effect_is_error_at_the_call`,
  `r275_unroll_for_checks_each_copy_for_its_element`, `r280_hook_builds_literals_and_never_reenters`,
  `r280_prelude_hooks_repeat_defaults_and_build_empty_slices`, `r281_error_in_a_hole_points_into_the_literal`,
  `r281_hole_is_typed_tree_and_quote_splices_into_it`; `tests/frontend/format.rs`:
  `r004_format_runs_on_a_file_whose_imports_do_not_check`; `tests/frontend/interpret.rs`:
  `r074_a_compile_time_function_derives_a_generic_instance_and_a_constructed_scope_its_caller_binds_with_const`,
  `r074_a_compile_time_function_derives_a_type_and_a_value_its_caller_binds_with_const`,
  `r074_a_declaration_inside_a_compile_time_function_never_joins_the_callers_scope`,
  `r077_compile_time_call_reaching_platform_module_is_error_naming_call_path`,
  `r078_compile_time_code_reads_files_only_through_embed`,
  `r078_compile_time_code_writing_output_is_an_error_at_the_constant`,
  `r079_a_build_reading_build_metadata_reproduces_bit_for_bit_under_another_clock_and_entropy`,
  `r079_compile_time_code_drawing_entropy_is_an_error_at_the_constant`,
  `r079_compile_time_code_reading_the_clock_is_an_error_at_the_constant`; `tests/frontend/lang.rs`:
  `r401_lang_items_found_by_mark_and_only_in_std`; `tests/frontend/layout.rs`:
  `r037_enum_backing_is_stated_or_the_smallest_unsigned_that_holds_its_values`,
  `r211_union_tag_is_stated_or_the_smallest_integer_that_fits`, `r239_b1_fields_and_arrays_pack_into_bits`;
  `tests/frontend/loader.rs`: `r021_import_path_is_a_string_literal`,
  `r021_scope_pattern_binds_several_renames_and_nests`, `r021_std_and_project_root_paths_resolve`,
  `r105_a_vendored_package_embedding_a_file_of_the_root_is_an_error_naming_the_path_in_the_package`,
  `r105_embed_returns_the_bytes_of_a_file_relative_to_the_caller_and_follows_its_edits`,
  `r105_embed_through_a_symlink_out_of_the_project_is_an_error_naming_the_path`,
  `r105_embed_through_dotdot_or_of_a_vendored_package_file_is_an_error_naming_the_path`,
  `r105_the_toolchains_std_embeds_only_from_std`.
- 2026-12-23, the review of the fuzz targets and the editors, decided by the agent under the principles of
  COMPILER_SPEC, Fuzzing, R-007, R-210, R-186, R-378 and R-402. The `check` target catches a later phase's not supported
  yet per declaration and judges the rest, and lowers every function of the input's file that checked to one module both
  verifiers and code generation accept, so its wrapper needs `nya-fuzz`'s `backend` feature. A function with a body and
  no diagnostic, in a file whose signatures, imports and type layouts are without an error, must give the lowering an
  input, and `check_reach_from` reports how many functions lowered: the seeded run over mutated sources fails when fewer
  than one input in 200 lowers one, and the one over the generator's programs when fewer than one in 2 does, a replay of
  one seed excepted. The wrapper reads bytes as source, so libFuzzer mutates source and the program structure comes from
  the generator, not from `arbitrary`. A function has a lowering input only when its file parsed, it duplicates nothing,
  every signature it calls or holds is without an error and every type it holds has a layout; an `@c_import` symbol,
  R-057, is printable ASCII without blanks, where the entry on every command's output refused control characters alone,
  and its error stands at the symbol where the mark states one; a C function whose name goes beyond ASCII is reached
  through a C function of another name. Two functions of one name, operator or conversion of one owner in a scope, equal
  in parameter and result types, are one error, `N0030`, at the later name with the earlier as its second label,
  reported with the file's check and not the declaration's, whose query holds no other declaration's place; a
  declaration whose signature is an error or holds a type that is one duplicates nothing, nor does a forward
  declaration, whose definition stands below it, R-256. A use of a duplicated function, operator or conversion takes the
  first, so the duplicate's error is the only one. A name two declarations bind that are not both functions, R-210, is
  the error of P1a's names item. A `const _` without a tag is `N0031` at the `_`, R-064, and tags are P6's. Both parsers
  take only `const` declarations at file scope and in a `scope { }`, R-210, where the entry on the parser differential
  left any statement; the hand parser reports one error at such a statement's first token. The program generator writes
  no shift, `std/core` declaring none before P5's `$U: Unsigned` right operand, R-116, and points at a pointer's target,
  `&mut *p`, or at a pointer, `&mut p`. `:Nya build`, `run`, `test`, `check` and `watch` take no argument and pass the
  current buffer's path, as R-402 and the entry on the plugin's names say; one given an argument, or run in a buffer
  without a file, is a message and runs nothing. Rejected: a duplicate reported in the declaration's own diagnostics (an
  edit above would execute its check again, R-381), a floor on judged declarations alone (a struct is judged and lowers
  nothing), passing over a whole input at its first later phase, and lowering `std/`'s functions again for each input
  (they are the same in every one, and inputs of their own). The harness watchdog counts a first call from before its
  thread starts, since a watchdog that got the processor late counted a hang short. The gate's clippy also runs over
  `crates/fuzz` alone without a feature, as a wrapper that reaches no backend builds it, since the workspace's run turns
  every feature on; the oracle's answers to the front end no longer need `backend`, its probe runs do.
- 2026-12-23, a walk over a container passed by value, decided by the agent, under the principles of R-188 and R-218.
  R-217, R-218. `std/iter` refuses it where the walk or an entry leaves the call, and where `flat_map`'s function
  returns one, since either would point into a parameter that is gone. Not covered: a `fold` whose total is an entry's
  own pointer. No golden case changes. Rejected: `|>` that takes the address of a place on its left (the step would no
  longer be the plain call it reads as, and a value from a call has no place), and adapters that hold the container
  (each adapter would copy it).
- 2026-12-23, ranges, in `std/core`. R-278. The type of `(..)` is `RangeFull`, ruled by the coordinator, in place of a
  `Range(u64)` with the largest end, which every reader would have to know as "no end". That a range whose start is past
  its end traps when it indexes and walks as nothing stood already; that it holds for `..=` too, `values[0..=-1]`
  included, is decided by the agent, under the principles of R-121. No golden case changes. Rejected: an inclusive range
  that is empty one step below its start (the only spelling of an empty inclusive run, and reachable for signed indices
  alone).
- 2026-12-23, the layer of a derived fold, ruled by the coordinator. R-377. `types.Layer(Expr, R)` in place of
  `Expr.Layer(R)`, which no line of a program declared, since `fold_derive` returns a function alone. Taken with it by
  the agent, under the principles of R-377, a derivation that refuses names the field: `fold_derive` refuses a slice
  whose items hold nodes. No golden case changes. Rejected: a `Layer` that the derivation adds to the type unseen (a
  name without a declaration).
- 2026-12-23, a list literal binds the length of an array parameter, decided by the agent, under the principles of R-277
  and R-280. R-051, in P5 with the rest of it and with R-280's hooks. `T[_]` takes its length from its literal already,
  and `text.join_array(.{ first, second }, ", ")` over `parts: String[$count]` needs the same of a parameter, since a
  list of run time values is no slice. An empty literal has 0 elements, so 0 is its count; it says nothing of an element
  type. New golden cases: `s11_list_literal_binds_array_count`, `s11_empty_list_literal_binds_count_zero`. Rejected: an
  empty literal as an error (a call would have to change when its last element goes), and a list of run time values as a
  slice of a hidden local array (R-280 keeps the place of such an array visible).
- 2026-12-23, `meta.pointer` over a type with unbound variables, decided by the agent, under the principles of R-160, by
  which a function carries its signature, a generic one too. The outermost form decides, and `target` keeps the
  variables. `std/iter` asks it whether a container's `walk` takes the container by its address, before any instance
  exists. It lands at P6 with a declaration's signature, since R-217's refusal of a container by value asks it there;
  the rest of R-160 stays at P10. New golden case: `s17_pointer_of_an_unbound_parameter`. Rejected: an error for such a
  type (the check would have to instantiate `walk` first), and an answer for `$T` alone (it may become a pointer or
  not).
- 2026-12-23, command lines with clap's power in Jai's style, R-178, R-420 to R-429, P7. Decided by the designer: "For
  the CLI parser, we look at the Rust's clap, right? That's the level of power we want and the level of convenience.",
  and on the dashes, "No, we're using the JAI style." So flags stay `-name` in whole words, a one-letter flag is a name
  or alias like any other, and what clap has only for GNU's syntax stays out: `--name`, `--name=value`, bundled letters
  and `require_equals`. The designer also agreed to `cli.Diagnostics`, whose entry of the same day stands, and to every
  log line going to standard error. How the power is spelled is decided by the agent, under the principles of R-175, a
  tag only where a type cannot say it, of R-143, an error at compile time where there can be one, and of R-178: the
  types say what clap's attributes say, `?T`, slices, arrays, enums, unions and `///`, R-423; a command also takes the
  flags of every struct above it, R-424, at the price that it cannot reuse a name; a repeated flag keeps its last value,
  so that a wrapper script can append an override; `-h` prints the short help, and the manual page is a function, not a
  reserved flag, R-425; the shape of a usage error, R-426; each value's origin, the line in the log and in the crash
  report and secrets hidden in both, R-427, since a program is there to be inspected; what the four flags do on a bad
  value, R-428; and forms for lines a program reads itself, R-429, which `std/console` needs. `meta.variant_make`,
  `meta.field_default` and `meta.tag_span`, R-420 to R-422, are what this needs of reflection, the first two for
  `std/serde` as well. New golden cases: `s17_variant_made_by_entry`, `s17_field_default_read_through_reflection`,
  `s22_r424_command_takes_the_flags_above_it`, `s22_r423_broken_requires_is_a_usage_error`,
  `s22_r427_source_of_a_value`, `s22_r429_form_reads_a_line_without_exiting`. Rejected: lists of names for groups,
  conflicts and requirements (strings the checker cannot follow, where a union and an optional struct say it in types),
  a tag that makes a parent's flag global (every one is), defaults that depend on other flags (code and `cli.invalid`),
  ranges of values per use and value terminators (the end of a flag's words becomes a guess), abbreviated commands and
  values (R-178), and help templates.
- 2026-12-23, what `std/check` reads of a body, decided by the agent, under the principles of R-244 and R-391.
  COMPILER_SPEC, Intrinsics, R-175, R-244, R-245. `origin`, `stores`, `meta.Use.field` and `meta.names_bound` land at P5
  with R-391, R-244 and R-245, `meta.written` and its `meta.Written` at P7 with the checks of R-138 that read them:
  `meta.Expression.origin` and `meta.Body.stores` tell whose memory a function writes, without which `#pure` could
  neither let it fill a local list nor refuse a write through a pointer it was given; `meta.Use.field`,
  `meta.names_bound` and `meta.Written.reads_expected` keep an edit of `nya fix` from changing what the text means. The
  results that `std/meta` declares as structs get a row of their own, `meta.Use` moving there from the handles. No
  golden case changes; the golden cases of R-391 and R-138 hold it. Rejected: `meta.is_bound(scope, name)` (one walk of
  the file for each name asked).
- 2026-12-23, the engine's platform modules by their paths, decided by the agent, under the principles of R-130 and
  R-021: `engine/window`, `engine/audio` and `engine/gpu`, as the tree names them, in place of "window, sound and GPU
  device modules", since a grant names a path. R-130, P12. No golden case changes.
- 2026-12-23, what a new thread logs to, decided by the designer: a new thread uses the program's shared logger and
  profiler, `context.defaults`, not what its parent had set, and `context.live` too. R-200, R-265, R-432; P9 with the
  per-thread split. Reverses R-200's sentence that `context.for_thread` keeps the parent's `logger`, and the part of the
  entry on `std/live` of the same day by which it keeps the parent's `live`: the pointer of a `with` dies with its
  block, R-188, while the thread may run on, and no call showed it. Taken with it by the agent, under the principles of
  R-224: the calling thread's own `context.logger` stays what it is when the record changes, since a `with` may hold it;
  a test and a simulation put a record of their own in place; and a call may still name a logger. New golden case:
  `s28_log_captures_what_a_thread_logs`.
- 2026-12-23, a new name in a pattern is given with `as`, decided by the designer: `const .{ println = say } := scope
  "std/io";` read as if `println` were the new name, so it is written `const .{ println as say } := scope
  "std/io";`, in every pattern that takes fields by name. `=` in a pattern matches what is inside a field, a plain name
  after it is an error whose `certain` fix writes `as`, and `as` is reserved. R-021, R-102, R-122, R-212. Reverses `.{ a
  = b }` as the rename, 2026-12-22, the coherence round. `const Player := Entity;` stays, being no pattern, and so do a
  literal's fields, which build and bind nothing.
  - What follows, decided by the agent under one way to write a thing: after `=` a constant's name still matches its
    value, as R-212 has it, so the error is for a name that no `const` around the pattern and no parameter of the scope
    line declares, and for every plain name of a `const` pattern, which cannot fail. Its fix is only `suggested` where a
    compile time parameter or an `unroll for` around the pattern has that name, which R-212 does not match by value but
    a reader may mean so. `width as _` is `width = _`, and `width as width` is `width`, each an error with a `certain`
    fix. No mark stands after `as`, since `let mut` is the pattern's, and a field is not renamed and taken apart at
    once, since no pattern binds a value beside its parts. `meta.Integer.as` keeps its name, a word after a `.` being
    one, R-257.
  - `parse` reads both spellings, so `nya format` and the grammar of R-007 do too, and the check over the file's
    constants reports `PatternNameInvalid` among the file's own diagnostics. An operand of a user's form and an argument
    of a call that is no `.variant` are a pattern or a value only once resolved, R-270, so an `as` there is the
    checker's to judge.
  - Gate tests changed because they wrote the old form: `r212_variant_struct_scope_and_tuple_patterns_bind_names`,
    `r213_tuple_is_a_structural_product_built_read_and_destructured` and
    `r238_meta_module_names_the_file_s_own_scope`, rehashed; `r021_scope_pattern_binds_several_renames_and_nests`, whose
    program is a constant outside its function's tokens; and `r122_reserved_words_are_no_names_and_limit_words_are`,
    whose list of words, outside its tokens too, gains `as`. The golden cases
    `s01_scope_destructuring_binds_by_name`, `s02_scope_pattern_rename`, `s02_scope_pattern_project_directory`,
    `s04_r212_scope_pattern` and `s04_r212_struct_patterns` write `as`.
  - Rejected: `=` kept beside `as` with a warning, two ways to write one thing.
- 2026-12-23, the shim over clang's C ABI, decided by the agent under the principles of R-303 and "never a silent wrong
  call". `crates/nya_native`'s `clang` feature builds `c_abi.cpp`, which rebuilds the caller's flat tables of C types as
  clang declarations in an empty unit, without a file or a parse, and copies clang's decision for each result and
  parameter out: nothing, LLVM values with the bytes each carries, or an address with its alignment and `byval`. Clang
  lays every type out itself and a size, an alignment or a field's offset other than the caller's is an error, as are a
  record aligned over 16 bytes by value, a target clang does not know and any decision the tables cannot hold. The shim
  runs none of clang's semantic analysis, so the Rust side first refuses what C cannot declare. `riscv64` is RV64GC with
  `lp64d` on every row, as nya's own code there is; clang's driver takes `lp64` for `none`, so C sources of that row are
  to be compiled with `-march=rv64gc -mabi=lp64d`. A variadic call is described by the types of its arguments, once
  promoted, and how many of them are the function's own.
  `tests/c_abi/classifier.rs` compares generated signatures over scalars, vectors, bit-fields, nested structs and unions
  and aligned records and fields with the declarations the pinned clang writes for the same C on every target row of
  R-012, `wasm64-unknown-unknown` standing for the web, and `tests/backend/c_abi.rs` holds the bytes of the parts to
  values written by hand. What a layout does not show can change a call, so the caller states it. Two such things the
  tables hold: a union of one member, which `riscv64` passes in an integer register where a struct of it takes a
  float's, and a field aligned by itself, for which `aarch64` takes an even register pair where a record aligned as a
  whole takes any two. An array need not be told from as many fields: clang then writes another LLVM type in one case, a
  short array of floats before padding on `x86_64`, whose register and bytes are the same. The others, an array without
  elements, an unnamed bit-field, `packed` and `transparent_union`, make a record of the kind `Undescribed`, which is
  refused, since clang passes each otherwise than a record of the same layout without it on some target. Rejected:
  parsing generated C text (a second writer of C, with names to escape), and LLVM's own ABI library (it does not cover
  every target of R-012 in the pinned release, R-303).
- 2026-12-23, `nya fix` where a later phase stops the program, decided by the agent under the principles of R-141 (an
  edit is `certain` where the fix is certain). Amends the `nya fix` entry of 2026-12-23, whose "a run that fails leaves
  the files as they were" now excepts this stop: most of `std` waits for a phase still, and an old spelling, as a
  pattern's `=` for `as`, has to be movable in it today.
  - A program that does not load or check for want of a later phase has its named file fixed alone, by the certain edits
    of its own diagnostics, those its text decides without an import: syntax and a pattern's new names, R-212. No other
    file is touched, and the rounds, the file that goes back when an edit gives it more syntax errors and the write that
    is whole or not at all stay as they are.
  - The run says on standard error which file it changed, then names the phase, and exits 2 as it did. Its summary
    counts `changed` and `edits`. Nothing is said of the rest of the program, which was not checked.
  - The property `fix_breaks_no_program_and_is_idempotent`, no gate test, asked that such a run write nothing. It now
    asks of it what it asks of every run, an output that parses no worse and a second run that changes nothing and exits
    the same, and that a file whose own text gives no certain edit stay as it was.
  - Every phase that lands leaves fewer programs to stop, so the exception ends by itself. Rejected: an option for it (a
    second way to run one command, needed only until the phases are in), and exit 0 or 1 (either claims a program that
    was checked).
- 2026-12-23, a history that cannot say what landed, decided by the agent under the principles of Development's honesty
  rules, a run is passed only when every check ran: a shallow clone, a configured remote without its `origin/master` ref
  and a `HEAD` sharing no commit with it fail, each naming the fetch that mends it, where the first two passed with no
  parent or a nearer one and the third failed without a word. A repository without a remote has no landed commit to ask
  for: it keeps `HEAD` and `HEAD^` and prints `ci: skip landed`. Rejected: fetching from the gate (it would reach the
  network and move a ref other checkouts share).
- 2026-12-23, the whole change and its commits, decided by the agent after a review, under the principles of
  Development's honesty rules: `cargo xtask hash --check` and `cargo xtask budgets` compare the parent with the working
  tree always, a loosening needing its entry in that difference, where a line added to an entry that stood counts and
  one written again does not. Beside it each unlanded commit is compared with each of its parents, and the edits with
  `HEAD`, the entry in the same commit or an earlier unlanded one and still in the tree, since a gate test frozen in one
  and rewritten by the next is new to the whole. The commits alone passed a merge that kept the side the trunk had
  tightened, an entry deleted once it was used, and a landed entry a merge brought in. Landed history is judged no more:
  judging every commit of it failed the clean trunk over two tests whose decision was a line added to an entry that
  stood, which no later commit could mend, and let any older entry stand for a later raise. An `origin/master` behind
  what landed still lets a landed entry stand for a new loosening of the same row, until it is fetched. Narrows the
  entries on an untracked file and on a change of several commits, which hold for `cargo xtask parent` and `cargo xtask
  lines`. Rejected: a recorded commit to judge history from (one more file to keep true), and an entry added after its
  loosening (a commit that has not landed can still take it in).
- 2026-12-23, slots for the gate, decided by the agent under the principles of Development, a gate short enough to run
  before every commit: `cargo xtask ci` takes one of a few machine-wide slots before its first build, one for every ten
  cores, and the checks that build nothing run before it. Eight runs at once put a load of 140 on 32 cores and two of
  them passed 80 minutes, every one rebuilding for itself. `clippy` and `nvim`, which build or need the build, move
  behind the checks, so the lines of a run come in another order. `hash --check` and `budgets` run again before the
  verdict: a gate test weakened while the run waited was tested weakened, and nothing said so. The slot is a lock on a
  numbered file, first come first served, and a killed run's lock goes with it. The run also prints what each of its
  parts took. Rejected: a pid file (a killed run leaves it, and its number is used again), a lock per slot (whoever
  looks first after a slot frees takes it, not whoever waited longest), and a queue inside `fence` (it is the machine's,
  and holds other work than this project's).
- 2026-12-23, the commit reaches the `nya` executable alone, decided by the agent under the principles of Development, a
  gate short enough to run before every commit: `crates/cli/build.rs` and `crates/cli/src/main.rs` move to the package
  `crates/nya`, which nothing depends on and which hands its metadata, R-010, to `cli::process_run`; `cli::run` names
  git's null object id. The library held the commit, the dirty flag and the commit's time, so a commit or an edit of
  `TODO.md` compiled `cli`, every test over it and four fat-LTO benches again, 91 to 99 s for the benches. Two tests ask
  the executable for what the library no longer knows, through `NYA_BIN`: `r010_version_prints_commit_and_dirty_flag`,
  rehashed, and the unlisted one of the build's time. Rejected: a build script for the binary alone inside `cli` (cargo
  runs one script for the package, and its library builds again with it), and asking git when `nya version` runs (an
  installed `nya` has no repository).
- 2026-12-23, `cargo xtask bench` takes kept counts as `--check` does, decided by the agent under the principles of
  COMPILER_SPEC, Benchmarks and budgets. A count is a function of what its hash covers, now with valgrind's install path
  beside its version, so counting an unchanged executable again finds nothing: an instruction or a compiler flag is in
  the executable's bytes, and a test changes each of the others alone and sees it counted again. Reverses the rejection
  of a kept count for `cargo xtask bench` alone in the entry on a bench run that compiles once; removing
  `target/bench_counts.json` counts everything afresh.
- 2026-12-23, a regression of any phase, decided by the agent, under the principles of Development's honesty rules: a
  listed test that passes on the parent and fails on the change fails `cargo xtask ci` whatever phase it is tagged with,
  where only the current phase's was asked about and one of a later phase was called open. The run that judges the
  current phase's tests on the parent takes the others along, and a test the parent lacks is not built there. The way
  past it is a dated entry naming the test, printed as `ci: decided <test>`; an entry that names the test for another
  reason, a rehash, lets it past too. A test that ends or hangs its process on the parent no longer takes the verdicts
  of those beside it along. A run on the parent that gives no verdict fails, a test past its time limit, one the build
  left out, or a target of the parent's own that does not build: read as red it let a regression pass unseen. Rejected:
  running the regressions with the change's `tests/` laid over the parent (one test that needs the change's code would
  leave its whole target unbuilt, and so red).
- 2026-12-23, strings over several lines, decided by the designer: "Strings may span several lines; `\` at the end of a
  line joins it with the next." R-106, P3 with the rest of it. Taken with it by the agent, under the principles of
  R-106's one literal and R-004: a line break reads as `\n` whatever the file's line ends, so a checkout does not change
  a program; the joined line loses its indentation, as in Rust, since a split line is indented like the code around it;
  blanks behind the `\` are an error, since nobody sees them; and `f"..."` follows, being the form most texts have. New
  golden cases: `s13_string_over_several_lines`, `s13_string_line_join`, `s13_string_blank_after_join_error`. Rejected:
  keeping the indentation of a joined line (each split would put its blanks into the text), and a raw string of its own
  (a second literal for one type).
- 2026-12-23, a copy of a struct with changes, decided by the designer: "`.{ volume = 0.0, ..options }` copies a struct
  with changes." R-118, R-049; P3 with R-118's rest. Reverses the entry of 2026-12-23 "no struct update", decided by the
  agent, whose help named a copy into a `let mut`; its reading of `..3` among positional items stays. Taken with it by
  the agent, under the principles of R-102 (the type comes from the place), R-240 and R-278: once and last, the exact
  type, the order of evaluation, no use of defaults, and which types take none. The parser keeps reading `..value` as an
  item with the prefix `..`, so the tree-sitter grammar needs no new rule, and `N0003` for it goes, with the frontend
  test that holds it. New golden cases: `s13_struct_takes_the_rest_from_a_value`,
  `s13_struct_rest_before_a_field_error`, `s13_struct_rest_of_another_type_error`. Rejected: `..value` first, or several
  (which one wins would have to be learnt), and a value of another type with the same fields (it would convert one
  struct into another unseen).
- 2026-12-23, a precision known at run time, decided by the designer: "`f"{ratio:.{digits}}"` takes the precision at run
  time." R-209, P5 as before. Taken with it by the agent, under the principles of R-209: any unsigned integer type for
  it and for the width, so a negative one never has to be given a meaning. New golden case:
  `s13_format_precision_from_a_hole`.
- 2026-12-23, fields in a log record, decided by the designer: "Log messages carry searchable fields: `log.warn("the
  read failed", .{ path, code })`." R-265, R-102, P7 as before. Taken with it by the agent, under the principles of
  R-265 and R-208: the fields stand between the message and the site; a dropped record evaluates none; 16 at most, so
  that a record has a fixed size; text writes ` name=value` and JSON keeps the types; and a secret stays one. New golden
  cases: `s28_log_fields_follow_the_message`, `s28_log_too_many_fields_error`.
- 2026-12-23, fields on a span, decided by the designer: "`@trace("serde.read", .{ bytes = source.count })` carries
  fields." R-134, R-073, P7 as before. Taken with it by the agent, under the principles of R-134 and R-265: the same
  literal and bound as a log record's; evaluated on entry, since a span may end by a `return` or a trap; and never where
  no span is recorded, for which they must have no effect. What is known only at the end belongs in a log record or a
  counter. New golden case: `s17_trace_block_with_fields`.
- 2026-12-23, the tag `#realtime`, decided by the designer: "The tag `#realtime` forbids allocating, locking and waiting
  in the whole call tree." R-433, new, R-258, R-341, P9, where threads, locks and allocators land. Taken with it by the
  agent, under the principles of R-391, whose form it takes, and R-053: what counts as each of the three; a stored
  function judged by all that its type admits, so no path is missed; a trap and an atomic allowed; `trusted` with its
  reason; and a span that never locks. It takes the place of the engine's own `#realtime.RealTime`. New golden cases:
  `s30_realtime_reaches_an_allocation_error`, `s30_realtime_computes_checks`, `s30_realtime_trusted_function_checks`.
- 2026-12-23, the names of a bound C enum, decided by the designer: "C enum names stay whole in bindings:
  `.SDL_GPU_FILLMODE_FILL`." R-304, P8. Taken with it by the agent, under the principles of R-304 and R-122: a reserved
  word gets a trailing `_`, and a taken name one more. New golden case: `s22_r304_bound_enum_names_stay_whole`.
- 2026-12-23, variadic C functions, decided by the designer: "Variadic C functions: `@c_import(.{ library = "sdl",
  variadic = true })`." R-057, R-303, R-304, P8. Taken with it by the agent, under the principles of R-303: the type
  holds the fixed parameters, C's promotions apply in a `.nl` as in a `.ni`, and what no nya type can say, a `va_list`
  and a pointer to such a function, is skipped and reported. New golden case: `s16_variadic_c_function`.
- 2026-12-23, the members of an anonymous C union, decided by the designer: "`@c_promoted` on anonymous C unions, so
  `value.x` works as in C." R-227, R-073, P8. Taken with it by the agent, under the principles of R-227: anonymous
  structs too, since C treats both alike; the mark stands in a `.ni` alone, so nya's own structs gain no second way to
  compose; a clash is an error, never a rule of precedence; and a literal names the marked field, so the layout stays
  visible. The mark is a name of R-073's list and no new token. New golden cases: `s16_c_promoted_members_read_as_own`,
  `s16_c_promoted_outside_ni_error`.
- 2026-12-23, constants in a `.ni`, decided by the designer: "`.ni` files may hold literal constants (R-086 then says
  "no code")." R-086, R-304, P8 with the binder. Taken with it by the agent, under the principles of R-086: the type is
  always stated and the value is one literal, so whoever reads a `.ni` evaluates nothing. New golden cases:
  `s02_ni_literal_constant`, `s02_ni_constant_expression_error`.
- 2026-12-23, a second name for an enum's value, decided by the designer: "A second C enum name for one value works as a
  value, not as a `switch` case." R-304, R-086, P8. Taken with it by the agent, under the principles of R-046: the first
  name in C's order is the enum's own, so coverage counts each value once, and the constant is one of R-086's. New
  golden cases: `s16_second_enum_name_is_a_value`, `s16_second_enum_name_as_case_error`.
- 2026-12-23, the names in a shader, decided by the designer: "Shader names `size`, `gather`, `store`, `gpu.ddx`,
  `gpu.ddy`, `gpu.fwidth`, `gpu.discard`." R-092, R-094, R-095, P10; COMPILER_SPEC, Intrinsics. It answers the question
  on storage textures with functions, not an index. Taken with it by the agent, under the principles of R-091 and R-092:
  `store` past the edge traps as `load` does; `gather` in the order the GPUs give; `ddx`, `ddy`, `fwidth` and `discard`
  under `sample`'s rule for fragment entries; and what each does on the CPU. New golden cases:
  `s31_texture_store_and_size_on_the_cpu`, `s31_ddx_in_a_compute_entry_error`.
- 2026-12-23, the signatures of a durable workflow and of a job, decided by the designer: "Workflows are `fn(run: *mut
  workflow.Run, argument: T) -> Result(R, error.Error)`, jobs the same with `workflow.Attempt`. Replaces the older
  `fn(run: *mut workflow.Run)`." R-224, P11. Reverses the form `fn(run: *mut workflow.Run)` of the entry of 2026-12-22
  on the names of `std`, which has no result, so `!` could not be used in the body, R-036, and carries no argument; it
  also gives the signatures that entry left to the designer. Taken with it by the agent, under the principles of R-175
  and R-177: the tag `#workflow.Job`, what is left out where there is no argument or result, and the errors at the tag
  and at `push`. New golden cases: `s32_workflow_signature_checks`, `s32_workflow_without_a_result_error`. Rejected:
  that form with `run.argument(T)` and `run.fail(reason)` (a wrong argument type is found only at run time), and no
  jobs, a job being a workflow of one step.
- 2026-12-23, how a durable workflow takes back a finished step, decided by the designer: "`run.undo(name, target,
  argument)` takes back finished steps, last first." R-224, P11. No spec said that a run could. `target` is a tagged
  function, R-175, with an argument stored through `std/serde`, R-177, and the undos run last first, as `defer` does,
  R-056. Taken with it by the agent, under the principles of R-224's replay: one at a time, since each may rest on what
  an earlier step did; undos wait until the run's children have ended, since a child may still use what an undo takes
  back; and an undo that does not get done stops the rest until a person decides. Rejected: a closure in place of the
  tagged function (its environment ends with the call it was passed into, R-053, while a run may be taken back after its
  process ended), and no undos (a program that catches the failure itself does nothing where the workflow's code changed
  or a person cancelled the run).
- 2026-12-23, what a release build keeps of arenas and caches, decided by the designer: "Release builds keep arena sizes
  and cache evictions for crash reports." R-432, P7, in the crash report P10 as before. Taken with it by the agent,
  under the principles of R-432's cost rule: of an arena its capacity and what the system gave it, never each push, so a
  push in `release` pays nothing for the list. The seeded test of R-432 at P7 checks these numbers in a `release` build
  too. No golden case, since the list's text is no fixed output.
- 2026-12-23, an old session token, decided by the designer: "An old session token lasts 10 more seconds on the same
  device." R-434, new, with `std/accounts`, P11. Taken with it by the agent, under the principles of the theft rule
  `std/accounts` has: only the token just replaced, never an older one; the device told by the hash of its id; and
  nothing new opened by the old token. Its test stands in the requirement; no golden case, since it needs a database.
  Rejected: the 10 seconds on any device (a stolen token would have them too).
- 2026-12-23, who closes a room, decided by the designer: "Only the owner can close a room to everyone." R-435, new,
  with `std/permission`, last of `std`, P11. Taken with it by the agent, under the principles of least authority, R-130:
  the program itself may too, and a moderator denies only roles below their own. Its test stands in the requirement; no
  golden case, since `std/permission` checks it at run time. Rejected: a moderator's right to it (one could shut out
  every member at once).
- 2026-12-23, a program's own debug console, decided by the designer: "A program can open its own debug console socket:
  off by default, own user only, with a token. A command without a role is for the owner; a bound key has the rights of
  whoever presses it." R-436, new, R-265, R-353, with `std/console` and `std/control`, last of `std`, P11. It adds to
  R-353's one control socket the case of a program that nobody watches; a watched one still has one. Taken with it by
  the agent, under the principles of R-353 and R-130: the roles and effects, `effect` without a default, a peer that
  only reads unless told otherwise, and four parameters at most. Its test stands in the requirement; new golden case:
  `s32_command_without_an_effect_error`.
- 2026-12-23, run time values in a literal of a distinct struct, decided by the designer: "`.{ ... }` of a `distinct`
  struct may hold runtime values outside its scope." R-102, R-044, P3 with R-102's rest. Reverses R-102's rule that such
  a literal converts only where R-044 lets a run time value in. Taken with it by the agent, under the principles of
  R-044 and R-240: a distinct array, slice, vector or tuple keeps that rule, having no named fields; the clause is
  checked as any struct's; and `@opaque` is what guards a struct. New golden case:
  `s13_distinct_struct_from_run_time_values`. No golden case asserted the old rule for a struct.
- 2026-12-23, a faster hash for a map, decided by the designer: "Maps keep an optional `hashing = .fast`, off by
  default, unsafe for keys a stranger can choose." R-226, P7 as before. It adds to the entry on the hash of `Map` and
  `Set` of the same day, whose default stays. Taken with it by the agent, under the principles of R-226: `hash.of`'s
  hash, so there is no third one; and the choice belongs to the table, not to the type, so a map of either kind passes
  as the same type. New golden case: `s26_map_with_the_fast_hash`.
- 2026-12-23, a callback on a thread that does not own its context, decided by the agent, under the principles of R-200
  and R-250. R-227, R-200, R-315, P8 with callbacks. C may run one callback on several threads at once, and two threads
  in one context would share its `temporary`, its random numbers and its scratch arenas without a lock; so a call
  elsewhere than on the owning thread gets a fresh context. `context.thread` names the thread that owns a context, from
  its first instruction on, which R-200 now says. The random numbers of such a call are split from the registered
  context's by a count of these calls, so they differ; they follow no seed where C chooses the threads, which no
  simulation schedules. The test, at P8: a C fixture calls one callback from its own thread and from two others at once,
  and each call finds an empty `temporary` and leaves the registered context as it was. Rejected: a lock around the
  callback (a sound thread would wait), and one context for each thread kept as the last call left it (a value of one
  call would show in the next).
- 2026-12-23, the order of the engine's systems, decided by the designer: "Engine system order names the function,
  `before = .{ gpu.frames_begin }`, not text." The engine, P12, no requirement. Taken with it by the agent, under the
  principles of R-175: the field is a constant list of functions, which may differ in type, read by the tag's `check`;
  so a rename follows, a function that no longer exists does not compile, and two systems that each stand before the
  other are an error at the later tag. Rejected: names as text (a misspelt one orders nothing).
- 2026-12-23, `meta.in_shader`, decided by the designer: "`meta.in_shader()` is private to std." R-095, COMPILER_SPEC,
  Intrinsics, P10. New golden case: `s31_in_shader_outside_std_error`.
- 2026-12-23, the number of a pool's workers, decided by the designer: "The number of job workers is set when the pool
  is created, not by an import parameter; changes R-229's example." R-229, R-238, R-240, with `std/job`. The examples of
  `std/job` with `workers_max` in the three become a ring whose array takes its size from the parameter, `lib/ring`, and
  the golden cases with a project's own `lib/pool` and `lib/job` stay, since they show the form. Taken with it by the
  agent, under the principles of R-229: the option's name, `workers`. Rejected: the import parameter (a program that
  asks the machine how many cores it has could not use the answer).
- 2026-12-23, the upload buttons of a web page, decided by the designer: "Upload buttons on web pages each get their own
  form." The library of web pages ported from the engine, P12, no requirement. Taken with it by the agent, under the
  principles of the porting rule, which names a difference: the page's HTML then differs from the C engine's, whose
  golden pages the port compares, so those pages change with it. Rejected: one form around the whole page (a press of
  one button sends every file chosen beside another).
- 2026-12-23, a field left out of a save, decided by the designer: "No tag for leaving a field out of a save, for now."
  R-177. No golden case, since nothing exists to show.
- 2026-12-23, counting together in a compute shader, decided by the designer: "Shader names `gpu.atomic_add`,
  `atomic_max`, `atomic_min`, `atomic_exchange`, `atomic_compare_exchange`, `gpu.workgroup_barrier()`,
  `gpu.storage_barrier()`, `@gpu.local_invocation`, `@gpu.shared`." R-092, R-094, R-095, R-073 through R-092, P10;
  COMPILER_SPEC, Intrinsics and The SPIR-V backend. Taken with it by the agent, under the principles of R-091 and R-095:
  `u32` and `s32` alone, which every device has; the old value returned; compute entries alone; on the CPU a trap at a
  barrier, never a silent wrong result; and no compare exchange through `gpu.wgsl`, whose weak form would report a
  failed exchange as done. New golden cases: `s31_atomics_and_a_barrier_in_a_compute_entry`,
  `s31_atomic_add_on_the_cpu`, `s31_wgsl_of_a_compare_exchange_error`. Rejected: the functions of `std/atomic` in a
  shader (a GPU has fewer orderings and types, so some calls would compile only on the CPU).
- 2026-12-23, what moves between P5 and P6, decided by the designer: "`Result`, `!` and `noreturn` move from P6 to P5;
  `build.write_data` and the text writer from P5 to P6." R-035, R-036, R-060, R-258, R-268, R-408, R-177, R-237, Phases
  and Dependencies between phases. Reverses the sentence of the entry on `.nc` and `.ns` of 2026-12-22 that moved the
  text writer from P8 to P5. `std/list` grows at P5 and returns `Result(T, arena.OutOfMemory)`, R-277. Taken with it by
  the agent, under the principles of Plan: with the three goes what they need of unions, residuals and error unions,
  R-211, R-236 and R-253, and `!` in a block operand, R-268, which the entry of 2026-12-22 on P1b's gate clauses put at
  P6 beside `?` and which `std/list` writes in an `if`; with the writer R-177's refusal of a secret, `Serializable` for
  writing and the exit fixture. The gate tests and golden cases that name the moved requirements change their phases in
  the change that lands them, TODO.md, Next.
- 2026-12-23, a dependency for screen readers, decided by the designer: "AccessKit is a dependency, for screen readers."
  COMPILER_SPEC, Dependencies, P12. Taken with it by the agent, under the principles of R-302 and R-403: the C library
  at one exact version, 0.24.0, with the hash of its archive, both read from its release page on 2026-12-23. Rejected:
  the three systems' interfaces by hand (each is a protocol of its own, and none can be tested without that system).
- 2026-12-23, the confirm button of a Nintendo pad, decided by the designer: "Nintendo pads: confirm is the button
  labelled A, on the right, changeable." The engine's `input`, P12, no requirement. Taken with it by the agent, under
  the principles of SDL's naming of buttons by place: the default binding of confirm asks the pad's kind, and cancel
  takes the button labelled B, below; a player's own binding always wins. Rejected: the lower button on every pad (a
  Nintendo pad has B there, and its players press A).
- 2026-12-23, what a walk of the live list promises and what each call costs, decided by the agent, under the principles
  of R-259 (a number of a shipped program costs next to nothing) and written from `std/live` as built. R-432, P7 and P9
  as before. Reverses its sentence that a walk reads each entry whole: an entry never mixes two objects and no name,
  failure or text is half of one, but its numbers may come from different moments, since holding them still would make
  each push wait for a reader. New in the text: the `key` an object is opened with, which its `sample` gets, so one
  function serves every object of a kind; `set_all`, many numbers for the price of one; the result of `close`, by which
  a second release leaves alone what the first gave back; and the cost of each call as measured in its steps, among them
  that `close` waits for a `sample` of the object that runs. The tests at P7 and P9 are the requirement's. Rejected: one
  lock per entry for its numbers (two threads counting into one arena's entry would wait for each other). No golden
  case, since the list's text is no fixed output.
- 2026-12-23, nya IR's remaining rows, decided by the agent under the principles of R-042 (one float result on every
  machine), R-347, R-348 and R-294: a vector is a type word of its own, its lane's class and its lane count, and one
  LLVM vector, a nya argument too; a third lane is followed in memory by a zero one. A vector result is written to an
  address the caller passes, as an aggregate's is, since the registers one returns in differ by target and LLVM ends
  the process at a `musttail` call whose result fits none; an aggregate result is copied whole, a union's variants
  overlapping, where week 4 copied it by field. `f16` is moved by every row that
  moves a value, block arguments and calls among them, and converted; "only in `load`, `store`, `bitcast` and the
  conversions" left no way to pass one. `float_multiply_add` is LLVM's `llvm.fma` on `aarch64` and `riscv64`, whose
  baseline has the instruction; on `x86_64` and `wasm64` LLVM would call the host's libm, so each module that needs it
  holds its own, written in integers of 128 bits and compared with exact results over ties, cancellation and
  subnormals. A conversion checks its operand before the LLVM instruction whose result would be poison;
  `convert_saturate` clamps by compares and selects, and `convert_round` to an integer adds and subtracts two to the
  precision less one, both without an intrinsic outside FastISel's list. A `validated` load carries the inclusive
  ranges of its valid values, one form for `b8`, an enum, a tag, `char` and a niche; its `uninitialized` trap stays
  P6's. An atomic wider than the target does without a lock is an error of code generation. `yield` calls
  `__nya_yield(site: u32)` by nya's convention, a symbol codegen reserves with every other `__nya_` name; its
  declaration is `noduplicate`, `nomerge`, `noinline` and `optnone`, so a definition in the same module stays opaque.
  `defer`'s cleanup edges are a scope per block and a mark on the blocks of deferred code, not a kind of terminator.
  `TrapKind` holds the kinds of R-121 whole, in its order. The opcode table's float rows take the full-word names of
  the operators. Rejected: `llvm.fptosi.sat` and `llvm.roundeven` (the first off FastISel's list, the second a libm
  call on the baseline), a fused multiply-add through `f64` for `f32` alone (two algorithms where one serves both),
  and an `x86_64` baseline with FMA3 (R-012's targets are `generic`).
- 2026-12-23, an aggregate argument of a tail call, decided by the agent under the principles of R-390 (constant stack,
  every target or none) and R-294 (FastISel selects `debug` code): the tail call writes it over the bytes of the
  parameter at its position, after all arguments are read, one that is another parameter through a temporary, so
  swapped and shifted arguments arrive whole. Those bytes are the callee's: every ordinary call passes a copy in a slot
  of its frame, where week 4 passed the address of the caller's own bytes, which may be read-only data or a value read
  again. R-390 already refuses a callee whose parameter types differ from the caller's, so a larger parameter is a
  compile error and never a silent ordinary call. Replaces the `byval` of R-390's text and of the entry that says an
  aggregate `tail` argument is copied into the callee's argument area. Rejected: `byval` for every aggregate (each such
  call falls back to SelectionDAG), `byval` for the functions a `tail_call` reaches (a second convention, and their
  addresses could not be taken), and a copy only where the callee tail calls (the caller would depend on the callee's
  body, against R-003).

- 2026-12-23, what the IR hash and the dump read, decided by the agent under the principles of R-017 (a changed function
  is regenerated) and R-378: the hash reads a stream that names one function and no other, every list after its length,
  every operand by its meaning, a block argument as its block and position, a symbol as its kind and bytes, and the
  layouts a type reaches as a table in order of first use. The dump writes the same operands from the same walk, and
  before a block's first instruction its arguments and cleanup scope, before a function's first its signature, layouts
  and scopes. A decoder in the tests reads the stream back into the function, over generated functions and verified
  mutants, and two functions have one stream exactly when they have one dump. A trap site always has an offset, which
  the dump writes behind the instruction and before the site's place, so the place ends the line. A vector `divide` or
  `remainder` traps the kind of its first failing lane, R-045. Rejected: a list of the fields the hash must hold (two
  reviews each found another one missing).
- 2026-12-23, what a run could still take as measured, decided by the agent under the principles of Development's
  honesty rules, a run is passed only when every check ran: the gate clears every `CARGO_*` variable but where cargo
  keeps its registry and builds, and what steers the bench runners, valgrind, the sanitizers, `rg` and git's repository
  too, since a list of cargo's harmful ones missed `CARGO_TERM_QUIET`, which hides the names of the tests that passed.
  What a configuration file can still hide fails instead of reading as nothing measured: a gate bench that counts 0
  instructions, 0 being the value of an unmeasured row; a regression candidate without a named result on the parent
  fails already, while an added test whose name cargo's own configuration hides there still reads as red, so a vacuous
  one passes unseen. A fuzz target is an open stub only when it reaches `harness::not_supported` behind no branch, loop,
  short circuit or early exit, and the `check` and `codegen` targets hold code generation to exactly one object per
  module or per part of a split one. Rejected: clearing the whole environment (the devenv's own variables would go with
  it), and reading the test names from libtest's JSON (unstable).
- 2026-12-23, week 3's corpus and parallel speedup, decided by the agent under the principles of R-124, R-021 and R-378.
  The corpus is `fuzz::generate::Corpus`, one file at a time, so ten million lines need the memory of one, and the CLI
  depends on `crates/fuzz` without its `backend` feature. Its units are generated programs of up to about two thousand
  lines, their bounds halved once the next one no longer fits; the first holds every form of P1a's core, drawn 32 times
  at each size from the largest down until one that does fits, so a corpus of a thousand lines measures each; the root
  imports each unit directly, so the loader parses them all in one round, and calls each one's `main`, since an unused
  import is an error, R-124; a line no unit fitted is a constant in the root. A run replaces the `.nl` files the last
  one left. `speedup_8` is the fastest parse of the 100 000-line corpus of seed 1 at one thread over the fastest at 8,
  the two taking turns, generation and the drop of the trees outside the time; `cargo xtask bench --check` fails a ratio
  under it, the 10% being in the number already, and raises it to a run's ratio less 10% when that is higher, and `cargo
  xtask budgets` holds it as a floor. The clause never runs against `--budgets`, whose callers run beside other tests.
  Rejected: one import chain through the units, as the language server's corpus has (a round per file, so nothing would
  parse in parallel), and padding with comments (lines no later stage sees).
- 2026-12-23, P1a's diagnostic model and renderer, decided by the agent under the principles of R-140, R-336, R-381 and
  COMPILER_SPEC's Observability and accessibility: colour is written whenever the form is `human` and standard output a
  terminal, whether the form was asked for or is the default, the severity and the primary underline red for an error
  and yellow for a warning, the gutter and the secondary labels blue, `note` green, `help` cyan and an edit's text
  green, each in SGR escapes whose removal leaves the plain form byte for byte. A control character, a line break in a
  message or a label among them, shows as its picture, and a C1 control or a bidirectional override as `U+FFFD`, in the
  text forms, and the JSON line of every event writes each as its `\uXXXX` escape; a note of several lines continues
  under its first. Every compiler diagnostic with an edit has a help, the missing `;` too. Help notes head the edits in
  order, and one past the edits stands with the notes, where it was dropped before. A secondary span of a cached result
  names its place by the declaration it stands in, `database::declaration_file_id`, or by a file, `database::file_id`,
  and the driver renders each file's over the files they name, before the next file is checked, so that a stop at a
  later phase's construct loses none written before it, each file's line index built once. Three
  diagnostics carry one from now: a second language item names the first, a mismatched argument the parameter it is
  passed to, and a problem of the precedence table the other declaration in its own file. An underline is measured in
  terminal cells by `unicode-width` 0.2.3, a new dependency, and a span over several lines is underlined on its first
  line, `continues to line <n>` behind the mark, and on its last, which carries the label. A source line past 120 cells
  is cut around its mark. The renderer gains the `render` fuzz target. Reverses the loader entry of 2026-12-22 where
  each file's diagnostics render over that file alone. Rejected: absolute spans in cached results (an edit above the
  other declaration would re-execute them, R-381), one cell per character (a CJK string moves the mark off its code), an
  own width table (Unicode's changes with every version), rustc's rail beside a span of several lines (it moves every
  line of the snippet and needs a lane per overlapping span), and control characters written as they are (a dependency's
  source could clear or rewrite the reader's terminal), and cutting to the terminal's own width (std gives none, so it
  takes a dependency or an own system call, and one input would print two texts).
- 2026-12-23, the tests load of `std/` what a program reaches, decided by the agent, under the principles of R-021 and
  R-378. The library holds files that wait for the language of later phases, in directories, and a program loads none of
  them it does not import. `crates/fuzz/src/checkout.rs` reads the checkout's `std/` once a process, directories with
  it: a platform gets every file, as a toolchain ships them, and its loader reads the reached ones; a database built by
  hand, a bench and a fuzz input get the reached files alone, so what a test asserts of each loaded file it asserts of
  the reached ones, and a bench's count moves only with what the prelude and its program reach. What the tokens alone
  tell, the scope line and the marks, stays asserted of every nya file. No test is dropped and no assertion about a
  reached file changes: `golden_document_cases_of_the_phase_pass` and
  `r248_std_declares_the_executable_root_as_a_language_item_by_mode` differ only in how they read the files. Measured
  over the library's 310 files, on a loaded machine: reading them takes 0.6 s, so once a process and not once a test,
  and writing them 2 ms a platform, against 3 µs for the trunk's three. Rejected: the reached files for every platform,
  which would hide from the loader what a toolchain holds beside them.

- 2026-12-23, structs, places and `meta.element` in P1a, decided by the agent under the principles of R-113, R-047,
  R-283 and R-380 (one diagnostic for one mistake): `N0030` is a name a type or a literal has already, `N0033` a literal
  that leaves a field out, and `N0034` a write or a `&mut` no `mut` marks and one of a value that is no place, so R-047's
  one code covers both. A literal with an unknown or repeated field reports that alone and not also the field the typo
  left out, and a literal whose place has no type because another error took it is silent but for its own operands. A
  place is a local, a pointee, a field of either or a constant; a field of a call's value is read and never written or
  pointed to, since nothing keeps the storage. "At most one level", R-113, is per operator: `.` through a `**T` and
  `**pointer` are errors, `a.next.value` and `*(*pointer)` read twice, each by its own operator. `std/meta` declares
  `meta.element` once, `fn(pointer: *$T, index: u64) -> *T`, and the checker types a call of a `meta` primitive by its
  arguments, so a `*mut T` steps to a `*mut T`; its row names the pointee as a place, whose layout is the step. A pointer
  to a value without bytes is a slot of size 0, never null, R-254. A literal or variant where no type is expected reports
  P3, with R-102's fix, and a compound assignment P2, with R-116's. Rejected: two declarations of `meta.element`, one
  for each pointer (P5 lists each primitive once), and `$P` for the pointer (a bare `$P` reads a pointer given it,
  R-283).

- 2026-12-23, operators without operands, joined pointer operators and visibility words, decided by the agent under the
  principles of R-257, R-028, R-337 (no crash on a program) and R-380 (one diagnostic for one mistake): an operator with
  nothing around it reads as one that takes no operand, R-257, so the parser accepts `x = &;` and the checker reports
  `N0015`, saying of `&` and `*` which operand they want. A prefix operator holds the operand after it, so each is a
  level of nesting beside those of the parser's edges, 2026-12-22, joined `*` and `&`, one token, being an operator
  each, in an expression as in a type, and `N0004` stands past 256. A type a body infers has no such bound, a `let` that
  points to the last one going one deeper, so nothing walks a type by recursion past a fixed depth, and a diagnostic
  writes one 256 levels deep and `...` for the rest. Structs that hold one another are a row of declarations, `N0043`. `&` in a type is `N0015` too.
  A place reached through a value that never returns, `exit(3) = 1;`, gives the value on its right no type, so a literal
  there takes its own. The words R-028 refuses before a field are `pub`, `private`, `public` and `protected`, each only
  where a name follows it, so a field may have one of the last three as its name. Rejected: a parser's error for the
  operator (the grammar of R-007 and the parser would part, and R-257's own operators with it).

- 2026-12-23, the immediate flag of a copy in R-294's scan, decided by the agent under the principle that a gate test
  says what its requirement says: `r294_debug_ir_holds_only_what_fastisel_selects` refused every `i1` outside a branch,
  the `i1 false` of `llvm.memcpy` among them, though R-294 copies aggregates through memory and R-305 names that call.
  Its scan now passes an `i1 false` where the module declares the intrinsic's parameter `immarg`, and nothing else: a
  flag in a register, one given to another function and an immediate `true` stay violations. `llc` 23.1.7 at `-O0` with
  `-fast-isel-abort=3` selects the call with `false` for 8 bytes to 2^33 on `x86_64` and `aarch64` and refuses it with
  `true`, a volatile copy. The test's own text and hash are as they were, the scan being a helper beside it. Reverses,
  in the entry on C calls, the scan's rule for the last argument of `llvm.memcpy` and `llvm.memset` by name. Rejected:
  passing every argument of an intrinsic (a volatile copy would pass), and a call of C's `memcpy` for each copy (LLVM
  could not open a small one).

- 2026-12-23, constants of a function's body, decided by the agent under the principles of R-025 (one symbol in every
  build), R-198 (order says nothing), R-210 and R-381: a constant a body declares, a function among them, is a
  declaration like a file's, its key holding the function that declares it, so its signature, its body, its layout, its
  code and its diagnostics are the same queries'. `body_summary` lists a body's constants with their blocks and
  `body_declarations` the same without positions; a name is looked up in the blocks around it, innermost first, then in
  the file. A block's constants are visible in the whole block, and a function sees those around it and no local. Its
  symbol is R-065's, whose text gains it, numbered by name and not by signature, since two signatures that differ in a
  parameter's name alone have one symbol. An operator or conversion declared in a body reports P2, with user operators.
  The function around holds the text of those in it, so an edit of one checks and may generate both, R-381's one body
  each, and no other function of the body. Rejected: a body checked as part of the function around it (an edit would
  check every function of the body, and one in a body would need a second way through every query), and a symbol of the
  scope and the two names alone (two overloads holding one name would collide).

- 2026-12-23, control flow in P1a, decided by the agent under the principles of R-046, R-061, R-067, R-121, R-284 and
  R-380 (one diagnostic for one mistake). `N0035` is a `switch` that leaves a value to no arm, at the `switch`, `N0036`
  an arm no value reaches, at its `case`, `N0037` a pattern its scrutinee does not have, `N0038` a `break` or `continue`
  its target does not take, `N0039` a `limit` no loop has, and `N0040` a block used as a value that ends without one, or
  a value a function's body ends in, which R-050 gives no place. Arms and `break`s joining where no type is expected
  give one type, the first value's, with no conversion, an untyped literal being the `s32` R-261 makes it: the error is
  at the later value and names the first. A place that states a type gives it to each of them. A bare `break` out of a
  labelled block gives `void`, and a loop is `void` when a `break` in it names it, reached or not, else `noreturn`.
  The bound of `limit iterations N` is a `u64`, as an index's place is, so a literal takes that type and a narrower
  unsigned count widens; a signed one is an error, since a negative count of back edges means nothing. A `switch`
  over an integer needs its `case _` even after an arm whose name takes every value, as R-046 says. A pattern refused
  silences the coverage of its `switch` alone, and a block that ends in an expression a diagnostic reported is not
  judged for a value or a `return`, since that expression may be the one that never returns; a failed call says itself
  whether it may be, so a call of a function that returns is judged. A variant whose payload has no value needs no arm and an arm for one is
  unreachable, R-060, R-215, and a type is without a value when it is a union no variant of which can be built or a
  struct holding such a type by value. Ranges and the patterns of strings, structs, floats and pointers report P6, with
  R-212; those inside a payload's pattern came later that day, in an entry below. Rejected: widening the arms to a
  common type (the place would not say which conversion runs), and a signed bound checked as it is entered (a trap where
  the type already says it).

- 2026-12-23, names of scopes, decided by the agent under the principles of R-021, R-142 (one cause, one error), R-198
  (order says nothing) and R-380: directory scopes and the scope pattern
  `.{ area, volume as size }` are part of P1a's R-021, since names, imports and cycles are resolved in one place and
  both only name a scope's
  declarations; dotted paths, scope parameters and `std`'s own directory modules stay P5's. `N0030` is a name bound
  twice or shadowing, `N0041` a cycle, `N0042` a `let mut` that states no type, `N0043` a declaration that needs more
  than 256 others in a row and `N0044` two declarations of one symbol.
  A constant without a type whose value is a name or a path of names, and each name a scope pattern binds, is an alias:
  it names what its path names, a whole overload set, a type, a scope or an untyped constant included, and the path's
  own error is reported once, at the alias. A directory's entries whose names start with a dot and its symbolic links are
  no part of its scope, so a load ends and reads no editor's or tool's files. When one directory holds several scopes of
  one name, the one kept is a directory, then the file whose own name is the stated one, then the first by path, and each
  other file is an error at its stated name. A cycle is reported at the step with the smallest file path, name, signature
  and ordinal, along the shortest way back from each of that step's uses, so no query order changes it. A constant in an
  inner block shadowing any local is an error, a read-only one included: R-210 lets only a `let` or a pattern shadow one,
  and a constant is visible before the line that declares it. A constant of a body that names a local in its type, its
  signature or its value is refused by the check of that body, one error at each place; there its own check and its uses
  see the error type, so nothing follows from it and every other mistake of it is still reported; the body of a
  function in a body sees none of the locals around it. A
  type's member, `const Counter.doubled := ...`, is a declaration named `Counter.doubled` in the scope that declares
  the type, reached through the type alone; one on another scope's type reports P1b, with attached functions. A
  stable symbol writes `void` and `noreturn` bare, as R-210 names them. Rejected: a pattern copied into one constant per
  name with a value of its own (an overload set has none), and reporting a cycle where the query that met it stood (it
  depends on
  the schedule).
  The limit of 256, `check::NEEDS_MAX`, is the parser's nesting limit: a row of constants, aliases or types is computed
  by nested queries, and salsa walks the recorded row again after an edit, so computing it in another order first would
  still overflow a thread's stack. The one error stands at the first declaration too far, and two that
  each name the last one near enough are two such, one error each. Two files of one scope path,
  `a/b.c.nl` and `a/b/c.nl`, are an error naming both, and so are a type's member and a file's declaration of one symbol,
  since R-025 fixes the `/` of a path as the `.` of its symbols; a function's symbol holds its signature, so two of
  unlike signatures stand together. A member declared through an alias of a type is the
  type's: found by either name, bound twice when both declare it, its symbol under the type's own name. A private
  overload reached through a public alias of its set stays callable: the alias names the set, and a set is one
  declaration to its users. `_` binds nothing anywhere, and its use as a value is an error. What a directory's scope
  holds is what its listing gave, never what else an import loads, and no link, a linked `index.nl` included. A name
  another follows on a path needs the type it names, not that type's layout. All cycles are found by one search over the
  program, run only when some declaration cannot be computed. Names have a row of their own,
  `[stage.names]`, its budget its first count, 56 828 061 instructions over a directory's scope, aliases, a body's
  constant and a cycle of 300 constants, so the `check` row keeps its input and its budget. Which runs of needs pass
  the limit is found for the whole program in one pass, once one run is past 16 needs or 256 declarations, since a set
  per declaration grew with the square of a layer's width; `[bench.names_layers]` holds 1 000 structs in 40 layers in
  a row of its own, so the `names` row keeps its input and its budget too.
- 2026-12-23, no row dropped in silence, decided by the agent under the principles of R-380 and R-378: the checker drops
  a row, an arm or an expression only for a diagnostic. The debug build holds each body to it once the body is checked:
  without a diagnostic its rows are as many as the blocks, statements, arms, patterns, guard entries and jump targets
  its core forms write, a `let` of an expansion that only names a place left out, and each expression is evaluated once
  on a walk from the body's block, but for one no path reaches, the value behind a name of a place, a trap's text, which
  its row holds, and the first rows of a receiver that is reached to be read and then again to be written, R-278: no row
  evaluates it. What stands before a type's parameter read as a field runs, R-326: `rows[past()].count` calls `past` and
  traps past the end, though the type alone gives the count. A body in error with no diagnostic of its own is explained
  by another declaration's, so the debug build asks for none of those once a whole program reports nothing. A pattern is
  a constant of the scrutinee's type and no place that reads a pointer as its pointee, R-283, so a pointer there is the
  error of R-212 that offers a guard. The pattern of a `let` entry of a guard or a form is a chain of operands, as
  `case`'s is, so `let -1 := value` reads. The bound of `limit iterations` gives its type to each value of a block or
  `switch` that stands there, R-061. Rejected: the check in the fuzz target alone (no other test would meet it), and a
  count of drops at each place that drops one (a new place would forget it).
- 2026-12-23, the gate tests of R-035, R-036 and R-060 at P5, decided by the agent, following the designer's decision of
  the same day that `Result`, `!` and `noreturn` move from P6 to P5. The Phases table closes the three requirements at
  P5, so their tests stand there in `tests/requirements.toml` and `benches/budgets.toml`, each with the hash it had:
  `r035_result_is_a_union_read_by_pattern_its_value_implicit_and_a_void_end_success`,
  `r035_result_has_no_type_shorthand`, `r036_question_mark_on_a_result_drops_the_error_and_returns_none`,
  `r036_bang_proceeds_with_the_value_and_stops_through_from_residual_and_chains`,
  `r036_bang_or_question_mark_on_a_failure_in_a_constant_initializer_fails_the_build`,
  `r036_bang_needs_a_lattice_error_and_a_return_type_accepting_its_residual`,
  `r036_bang_calls_propagated_on_a_copy_with_its_site_and_stops_with_the_copy`,
  `r036_backend_keeps_the_proceeding_path_hot_and_the_stopping_path_out_of_line`,
  `r060_the_empty_type_and_every_type_holding_it_by_value_have_size_zero` (at P6, reversed below),
  `r060_return_break_and_continue_are_noreturn_values`,
  `r060_a_payload_holding_noreturn_by_value_needs_no_arm_and_noreturn_array_of_zero_does` (at P6, reversed below),
  `r060_a_loop_without_break_is_noreturn_and_a_loop_a_break_leaves_is_not`,
  `r060_a_call_returning_noreturn_ends_its_path_for_initialization` and
  `r060_a_call_returning_a_union_without_variants_ends_its_path`. Rejected: leaving them at P6, where no phase would ask
  for a requirement P5 closes.
- 2026-12-23, how the code reads, asked for by the designer: "A lot of this code feels almost obfuscated. Please improve
  readability.", on the sketch of one opcode's function: "yes, the sketch reads well, apply it everywhere", and on the
  first draft of the rule, which put big `match`es and long functions first: "I mean, it's not the problem that it's a
  massive switch statement. It's like a lot of destructuring, a lot of vaguely worded functions, not being clear what
  the actual pipeline is." The designer agreed to the order visible pipeline, clear names, little destructuring; the
  details are decided by the agent. AGENTS.md, Conventions, holds the rule as "Readable Rust code". Existing code is
  brought to it file by file: behaviour, output, messages and dumps stay as they are, tests change only where they name
  a renamed function, no instruction count rises and the line budgets hold; a rename that crosses crates is a commit of
  its own. Rejected: a limit on a function's length, clippy's `too_many_lines` among them (it splits what reads well).
- 2026-12-23, the line budget of the generator, fuzzer, reducer and oracles, decided by the designer:
  `component.generator` rises from 8,000 to 12,000 lines, COMPILER_SPEC, Line budgets, and the total from 143.5k to
  147.5k. The reason put to the designer: the open work comes to about 10,000 lines by an estimate, and 8,000 would mean
  deleting about 2,000 lines of working tests. Measured with the interpreter's generator alone: 8,184. Added by the
  agent, under the principle that a budget holds what its component needs: a generator is still cut to what its coverage
  needs.
- 2026-12-23, a program's output is read whole, decided by the agent under the principles of R-317 and R-336:
  `r106_hello_run_prints_hello_at_each_thread_count` joins the text of the `output` events and compares it, where it
  asked for one event. The events hold the bytes as the program writes them, one for each read of its pipe, and
  `println` writes its text and its newline in two calls until P8 brings the buffered writer, so on a loaded machine a
  read fell between the two and the test failed on a correct run. No requirement says that a line is one write or one
  event. The test still fails on a byte too many, too few or on the wrong stream, and it is rehashed. Rejected: one
  `writev` in `println` (its array of texts is a local the lowering does not support yet), a copy of the line in
  allocated memory for one `write` (an allocation at each line, for a promise nobody made), and joining neighbouring
  events in `nya run` (it would hold back what a program has written).
- 2026-12-23, a newer version under `serde.mend`, decided by the designer, R-177: it reads a document of a newer version
  as far as it can and always names that among the faults, `version_differs`, where it refused it before. An older build
  would otherwise start without the settings a newer one wrote, and its next save would replace them. Every other reader
  goes on refusing a newer version, a game's save among them, and `mend` a newer format. Decided by the agent under the
  same principle: `Fault.unread` holds a field the type does not have as it stands, so that a save can keep it; it is a
  `#secret`, since only the newer build knows whether the field is one. Rejected: the text in the log (a leak).
- 2026-12-23, the patterns inside patterns that a `Result` is read with, decided by the designer: P5 takes the patterns
  inside a variant's pattern of R-212, their coverage of R-046 and the shape `Propagating`, so that three gate tests of
  R-035 and R-036 stay at P5. R-035, R-036, R-046, R-060, R-120, R-212, Phases. It completes the decision of the same
  day that moved `Result`, `!` and `noreturn` to P5: the three read an error by a pattern inside `.error(...)`, and
  without them P5's gate would run no program in which `std`'s `!` returns a failure while it runs:
  `r035_result_is_a_union_read_by_pattern_its_value_implicit_and_a_void_end_success`,
  `r036_bang_proceeds_with_the_value_and_stops_through_from_residual_and_chains` and
  `r036_bang_calls_propagated_on_a_copy_with_its_site_and_stops_with_the_copy`. Taken with it by the agent, under the
  principles of Plan: what else the three need, the matching through a pointer of R-212, by which a type's own
  `propagated` changes the error it is given, and the wraps of R-120 that a `return` of a value and the end of a
  `Result(void, E)` function make. Two tests write a tuple type, R-213, which stays at P6, so R-060 closes at P6 for a
  tuple that holds an empty type, and they go with it, each with the hash it had:
  `r060_the_empty_type_and_every_type_holding_it_by_value_have_size_zero` and
  `r060_a_payload_holding_noreturn_by_value_needs_no_arm_and_noreturn_array_of_zero_does`. The two tests of R-036 that
  write `?` stay at P5: the `?` of a `Result` and of a `?T` is an operator as `!` is, and a constant's initializer is
  evaluated from P5 on. Rejected: the three tests at P6 too (P5 would check the errors of `!`, a constant's failure and
  the backend's hot path, and never a failure that a running program reads).
- 2026-12-23, syntax errors, durability and operators in the checker, decided by the agent under the principles of
  R-142, R-380, R-143, R-106 and COMPILER_SPEC, Incremental model and queries: the checker skips what a syntax error
  stands in, not its file. An error in a function's body skips the body, the constants it declares with it, its
  signature read; one outside the body gives the declaration the error signature; every other declaration of the file is
  checked. An unexpected token belongs to the statement before it, which ended too early, unless that one ended whole, a
  declaration at its `;`; a `let` of a file's scope, R-210, is in error itself, so the parser's one error is all that
  is said of it. A missing or misplaced scope line, a `///` above
  it and a missing `;` at a line's end, whose fix inserts it, lose nothing, so they skip nothing. A form of a later
  phase, in a signature or a body, is refused only once no file has an error, yet before the missing entry, `N0021`, and
  a frame too large, `N0026`, which are asked of a program that checked whole; the part that holds the form gives no
  error, its declaration is missing from a `check` or `names` dump, and `nya fix` refuses it where `nya check`
  does, once it has written what it settled, as that command's entry says. A comparison of two
  `String`s, R-110, and `==` or `!=` over two values of one struct or union, R-237, are such forms, no unknown
  operators. A failed call of a function that returns leaves the path open, so a missing `return` after it is an error
  of its own.
  A lookup that finds nothing is silent only for a name a pattern over a value binds, until P6 binds it, or a statement
  in error could have declared, `_` for an operator, for any name of a file that did not read or holds a declaration
  whose own name is missing: each name spelled by a statement whose error stands outside a body, and by one whose error
  stands in its body, whose own name was read and which may have swallowed the declarations below it, each name in the
  body between a `const` and its type or value. A call that fits no overload left is silent when its name is one of
  these: `names_lost(file)`, a query of its own that only a lookup or a call that failed reads, so breaking one body
  re-checks no other. A name a directory's scope does not hold is silent once a file of it states no name. Every path,
  the program's file set and its directories are inputs of `HIGH` durability beside the texts', since salsa takes the
  least durability a query reads and `std`'s queries read both. The program's one `operators` index becomes
  `file_operators(file)`, read for `std/core` and for the scope declaring each operand's type, the scopes R-044 lets
  declare a conversion; a scope's foreign operators, R-222, join at P2 as one more file. An import's path is its
  literal's text after its escapes, decoded by one helper for the loader and the checker; a literal that does not decode
  is `N0010`, once, at the escape, however many names a pattern takes from the import, and a path holding a zero byte is
  `N0007`. The error of a path that does not load stands at the literal, R-143. The directory of `std/`, a relative
  `NYA_STD` among them, and a project root are joined onto the current directory and lose their `.` and `..` by one
  helper, so a `std` file given as the root is the file an import of it names. A `..` takes back the name before it, but
  after a symbolic link it is the parent of the directory the link leads to, the file the operating system opens; a link
  passed through stays as written, so diagnostics name the path the user knows, and one file reached both through a link
  and past it loads twice. A prelude that vanishes before its read is read again when a file imports it, so its import
  reports it, and as the root it is the root's failed read, `N0002`. Reverses, in week 4's entry above, the checker
  skipping a file that did not parse and the one index of `operators`, and in the loader's entry an import's path as its
  literal's raw bytes. Rejected: a `..` removed from the text alone (after a link it names another file), `canonicalize`
  for every path (each diagnostic would name the link's target), `scope_declarations` carrying the lost names (every
  keystroke inside a broken body would re-check the file and its importers), and silence for every name of a file with a
  syntax error (an unknown name in another function is an independent error), as for every name a faulty body uses.
- 2026-12-23, the instruction budget of checking, decided by the designer: `stage.check` rises from 13,161,913 to
  14,233,624 instructions, the count of its bench once structs, pointers, places, patterns, scopes and members and the
  database's repair stand together. 13,161,913 was measured before that merge, on the checker without the language's new
  forms, so it no longer said what the stage costs. `stage.check` stays under the 14,832,266 that held before both. No
  other budget changes with it.
- 2026-12-23, P1a's targets, decided by the agent under the principles of R-012, R-294, R-337, R-348 and R-378: the
  target table is `TARGETS` in `crates/backend/src/codegen_llvm.rs`, one row per pair of R-012 but the three of `none`,
  COMPILER_SPEC, Backends, linking and targets, and a row holds everything a link of its objects reads, so the archives
  of R-403 and the link of P8 add no second table. `-target` lands with the pairs of R-012, any other word a usage error
  naming them all, and `-mode debug` with it; a word of either whose phase has not landed, a `none` pair among them,
  reports that phase. A build for a row other than the host's writes its objects to `out/cache/<target>/`, so no target
  overwrites another's, then reports the link as P8's. FastISel's fallbacks are counted from LLVM's own
  `-fast-isel-report-on-fallback` remarks, through the context's diagnostic handler, which also turns an error LLVM
  reports there into the module's `CodegenError`, since LLVM's default handler ends the process; a `musttail` block's
  and `x86_64-windows`' argument lowerings count apart. `codegen.functions` counts C's `main`, whose arguments
  `x86_64-windows` lowers like any function's. On `wasm64` the facade gives FastISel only forms it selects, narrow
  arithmetic at 32 bits, overflow checks without an intrinsic, a copy at `-O0` by words and a trap as inline assembly,
  and the relocation mode is static, clang's own there. A `wasm64` import has one signature, so two `@c_import`
  declarations of one C function whose signatures differ, each called somewhere in the program, are one error, `N0045`,
  before code generation, exit 1, both declarations labelled, in one file or two. Its number is the first no other
  change holds. `cargo xtask structure` finds `inkwell` and `llvm_sys` in tokens, macro bodies included, and in each
  crate's dependencies, a renamed one included. Rejected: matching the emitted IR for shapes FastISel refuses (a second
  list to keep true at each LLVM release), LLVM's `unreachable` alone as the trap, setting `wasm64`'s fallbacks apart as
  Windows' are (each has a form that selects), and passing the parameters past the registers in a stack slot of the
  caller (LLVM passes them well in `release`, and `debug` and `release` would call differently).
- 2026-12-23, an aggregate argument nothing else reads, decided by the agent under the principles of R-390 (the callee
  owns the bytes of its aggregate parameters) and R-014 (instruction budgets): an ordinary call passes the slot the
  aggregate already lies in, and no copy, when it is the result of a `load` or a call of the same block and that
  argument is the one operand that names it. The rule reads the caller's IR alone. A constant, a parameter, a value
  named twice and one of another block are still copied. `IrFunction::frame_bytes` counts by the same rule. Narrows the
  entry above on an aggregate argument of a tail call, where every ordinary call passes a copy. Rejected: a copy only
  where the callee writes its parameter (the caller would depend on the callee's body, against R-003), and the last of
  several uses (it needs liveness over the blocks).
- 2026-12-23, the SPIR-V backend, decided by the agent under the principles of R-090 (no structurizer), R-091, R-095
  (one result on the CPU and the GPU), R-378 and R-015:
  - nya IR gains `divide_wrap` and `remainder_wrap`, R-095's division, so the CPU run of an entry equals its GPU run.
  - Every failed check in a shader follows one rule, whatever wrote it, and the trap buffer holds eight words: the first
    trap of a submission with a bounds check's index and length, and how many there were.
  - A fragment output without a target is dropped, as Vulkan drops it, so no second entry is needed for a pass that
    keeps the colour alone.
  - `std/math` over `f32` keeps its exact path through `f64` on the CPU and is the GPU's own instruction in a shader, or
    an `f32` body where the GPU has none, chosen per function in `std/math`'s source. Rejected: a list of names in the
    compiler, which no reader of `std/math` would see, and one `f32` path for both, which gives up results that repeat.
    That it is the GPU's own instruction is the designer's, below.
  - A drawn pixel's or vertex's trap is counted by no buffer: on Vulkan 1.0 a vertex or fragment shader writes one only
    with the optional features `vertexPipelineStoresAndAtomics` and `fragmentStoresAndAtomics`, SDL enables them only
    for a program that asks in its Vulkan options, and its GPU API binds no storage buffer a graphics stage writes. What
    both allow is proposed in `TODO.md`, Questions.
  - `spirv-tools` and `spirv-cross` 1.4.363.0, `sdl3` 3.4.20, `vulkan-loader` 1.4.363.0, `mesa` 26.3.2 for lavapipe and
    `vulkan-validation-layers` 1.4.363.0 join the devenv for the tests, from the nixpkgs revision already pinned.
- 2026-12-23, the review of `std/gpu`, five rulings by the agent that coordinates the work, written down under the
  principles of R-092 (one declaration for host code and shader), R-095 (one result on the CPU and the GPU) and R-091:
  - An array or matrix std140 would spread is an error at the field, R-092. R-092 let such a struct through, and P10's
    gate asked `struct { weights: f32[2]; bias: f32; }` for 48 bytes, a layout no slice or `for` over `weights` on the
    CPU could read. `r092_gpu_layout_gives_std140_and_std430_offsets_on_the_cpu` changes with it: it stores and reads
    back every field, `f32x4[2]` stands in the std140 struct, and
    `r092_an_array_std140_would_spread_is_an_error_at_the_field` joins it. Rejected: an element type of the CPU padded
    to 16 bytes, which gives `f32[2]` two meanings, and the difference kept in silence.
  - A field of three lanes with another in its tail is stored as twelve bytes, R-092, and R-045 points there: a store of
    sixteen erased the scalar when it was stored first. The address of such a field is refused, decided by the agent as
    `&` of a lane is, since the pointer's type does not say which store it wants,
    `r092_a_packed_three_lane_field_has_no_address`.
  - `gpu.Trap` says which function failed, with which message, index and length, and `gpu.trap_sites` is public for
    every stage, the only list of what may drop a pixel. `gpu.trap_read` is nya over it.
  - `Mark.name` holds the scope and no `@`, `gpu.uniform`, R-072, so an importer's name for the module never shows.
  - Atomics, barriers, the local id and workgroup memory are absent from the first version of `std/gpu`, which says so;
    the names the designer has since decided have an entry of their own.
- 2026-12-23, `std/math` in a shader, decided by the designer: it is the GPU's own instruction, within the bound Vulkan
  gives, and only `+`, `-` and `*` are compared bit for bit between the GPU and the CPU, `/` and `sqrt` being held to
  Vulkan's bounds like the rest of `std/math`. R-090, R-095, COMPILER_SPEC, The SPIR-V backend, and P10's exit
  criterion, which changes with it. Reverses, for `/`, `sqrt` and `std/math`, "The P10 shader gate is bitwise for `+ - *
  /`, `sqrt` and `std/math` on denormal-preserving devices" of 2026-12-20, compile time and incremental research, point
  9. Rejected: keeping that rule (tens of instructions per pixel for a single `sin`). Taken with it by the agent, under
  R-090's rule that a conforming device never fails: the device must also round to the nearest, ties to even, since
  Vulkan leaves the rounding mode of `+`, `-` and `*` to the device where a shader requests none, and on any other
  device either neighbour of the exact result passes. Where the device does not preserve denormals, a subnormal operand
  or result may count as zero too, in every row, since zero is no neighbour of most subnormal numbers.
- 2026-12-23, shader floats and the CPU's bits, decided by the designer: "It's fine if the shader code differs from the
  CPU, like bitwise." Replaces, for `+`, `-` and `*`, the entry on `std/math` in a shader of the same day, which
  compared them bit for bit, and with it the last of "The P10 shader gate is bitwise for `+ - * /`, `sqrt` and
  `std/math` on denormal-preserving devices" of 2026-12-20. R-090, R-095, COMPILER_SPEC, The SPIR-V backend, and P10's
  exit criterion. Integers stay exact. Decided by the agent, under the principles of R-090 (a conforming device never
  fails): each float operation is held to what Vulkan allows for it, either neighbour of the exact result for a
  correctly rounded one, and zero for a subnormal operand or result; no device needs a rounding mode or a float control
  for it, and the gate asks the device for neither; `NoContraction` goes, which was there so that a device rounds each
  operation as the CPU does and which WGSL has no word for, so a device may fuse a product with its sum and rearrange
  sums, as it does for GLSL and HLSL. A bound therefore holds for an operation and for no expression of several, and
  `math.log1p` in a shader no longer makes up for a rounding error it measured, which such a device computes as zero.
  `NoContraction` had also kept one position for two pipelines that compute it alike, so the position a vertex entry
  returns is always `Invariant`, WGSL's `@invariant`, which both specifications define as exactly that: without it a
  depth pass and a colour pass may differ in the last bit and surfaces flicker. Rejected: a mark for it (a program that
  forgot it flickers on some devices alone), bit equality wherever the device rounds to even (it binds the gate to the
  CPU's rounding, which nothing asks for now), and keeping `NoContraction` (it costs speed for a comparison no longer
  made).
- 2026-12-23, how a texture's reads are compared, decided by the agent, under the principles of R-090 (each operation
  has a stated bound, which no conforming device fails) and R-095 (a shader is tested against its CPU run): `sample` and
  `sample_level` are compared under the sampler whose reads the CPU run makes, linear and clamped to the edge, within
  2^-`subTexelPrecisionBits` of the texels' range for each axis mixed, the limit read from the device, and what the
  format's conversion loses; `gather`, further than that step from where its four texels change, exactly but for the
  conversion; what `ddx`, `ddy` and `fwidth` give never, since a pixel has no neighbour on the CPU. R-095 compared none
  of them, which left the reads without a test on a device. The test reads the limit through `vulkan-headers` 1.4.363.0,
  since SDL's GPU API does not tell it. Rejected: a 256th on every device (Vulkan asks for 4 bits, and 8 only from its
  version 1.4); comparing them under any sampler, since filter, wrapping and levels are the program's.
- 2026-12-23, what the shader backend reads, decided by the designer: it lowers from nya IR with a table of the control
  flow regions beside it, sharing arithmetic, layouts and traps with LLVM. R-090, COMPILER_SPEC, The SPIR-V backend.
  Reverses "The GPU backend lowers from the checked tree's regions" of 2026-12-20, backend and target research.
  Rejected: keeping the tree (arithmetic, layouts and traps written twice). Taken with it by the agent, under the
  principles of R-090: that entry's reason stays, no structurizer, since the table says what the tree knew; so do its
  one construct with its merge block per region, its flag variables and its fixed SPIR-V subset.
- 2026-12-23, Vulkan, decided by the designer: "Yes, Vulkan everywhere except web GPU in the browser." nya uses Vulkan
  on `linux`, `windows` and `android` and WebGPU on `wasm64-web` alone, and Direct3D 12 goes: `gpu.hlsl`, `gpu.dxil`,
  SDL_shadercross and DXC leave R-094, with what R-011, R-090, R-337 and R-404 said for them, COMPILER_SPEC and Plan.
  The designer was shown the cost: a Windows machine without a Vulkan driver, such as some virtual machines and very old
  PCs, cannot run nya's GPU programs, and Xbox would need it added back. nya does nothing for macOS and iOS either.
  Reverses "formats beyond SPIR-V come from SDL_shadercross" and its rejection of Vulkan alone, 2026-12-18; "DXC is not
  shipped, `gpu.dxil` needs it installed", 2026-12-20, target research; "SDL_shadercross makes HLSL and DXIL for
  windows", point F3 of the review's decisions of 2026-12-22; the types of `gpu.hlsl` and `gpu.dxil`, in `std`'s
  functions the requirements imply, 2026-12-22; "exit 3 for a missing tool, DXC among them", and "`gpu.dxil` without DXC
  errs at the call and exits 3", in what a `nya` command prints, 2026-12-22; and, of the vertex's and the instance's
  number, 2026-12-23, what it says of Direct3D 12. Taken with it by the agent:
  - SPIR-V stays the one format the compiler writes, and another backend, Metal or Direct3D 12, can be added later as a
    translation of it, as WGSL is, without a change to the language. None is planned, and no hook, option or empty
    module is built for one.
  - SDL's archive for `windows` is built without its Direct3D 12 GPU backend, R-404, so SDL can choose no API nya has no
    shader for.
  - On a machine without a Vulkan driver a program reports one plain error that names the missing driver, R-406.
  - SPIRV-Cross stays as a tool of the devenv alone, a second reader of each module in the tests.
  - The golden cases `s31_hlsl_translation_check`, `s31_dxil_without_dxc_exits_3` and `s31_hlsl_type_is_string` go. So
    does the gate test `r094_dxil_without_dxc_is_an_error_naming_dxc_and_leaves_the_other_formats`;
    `r094_wgsl_and_hlsl_translate_at_compile_time_keeping_nya_names` becomes
    `r094_wgsl_translates_at_compile_time_keeping_nya_names`; and
    `r097_changed_shader_hands_the_program_its_new_spirv_and_translations` and the helpers of the R-090 to R-094 tests
    in `tests/shaders.rs` read SPIR-V and WGSL alone, SPIRV-Cross as its command.
- 2026-12-23, a bare truth in a `let mut`, decided by the designer: `let mut added := false;` needs no type and gives a
  `b8`, R-210, R-115. The type is stated so that a number never takes a size by default, and a truth has no size to get
  wrong. Rejected: every such line writes `: b8`, a word that tells the reader nothing. The exception is the word `true`
  or `false` alone, the agent's reading of the decision, which was asked about that form: a constant expression that
  folds to a truth, `(2 < 3) and true`, still states its type, `let mut ready: b8 = (2 < 3) and true;`, as `2 + 3` does.
- 2026-12-23, malformed numbers and reserved names in the parser, decided by the agent under the principles of R-262,
  R-122, R-141, R-142 and R-276: the lexer keeps one wide number token and the parser judges it where an operand or a
  tuple field takes it, `syntax::number_fault`, the one reading of R-262's forms, which the formatter's respelling and
  the checker's `integer_parse` use in place of their own. A malformed number is `N0010`, invalid literal, once per
  number, and the tree around it is whole, so the checker checks the rest of its body and its file, where the entry on
  syntax errors in the checker skips the part an error stands in, and the formatter writes the number as written and
  formats its statement. `5.` and `.5` stand at their `.` and do skip that part, one error node over the
  whole number: a `.` touching a number is the number's unless a field, a conversion or a literal touches it in turn, so
  `x > 5. and y` and `if x == 5. {` hold the float `5.`, where `x. y` stays a member. Such a number is judged with its
  missing `0` in place, so one with a second fault, `.5__0` or `1.5.`, is still one error, and an edit writes a literal
  or a conversion of one. A number that ends where a digit must follow, `0x` or `1e+`, has no wrong byte and stands at
  its first byte, as `0x1.8` does. A float's whole part takes no leading `0` either, `01.5`, R-262's text saying so now.
  Fixes: `0755` writes `0o755`, `0x1.8` appends `p0`, `5.` and `.5` gain their `0`, all `certain`, but `suggested` where
  a name, a number or a `(` follows the `.`, on the next line too, `5. abs()`, as the missing `;` is there, since a
  member may be meant; digits no octal has, `089`, floats, `01.5` and `0755.`, which writes `755.0`, and a tuple field
  `pair.01` drop their zeros, `suggested`, since the author may have meant either; a suffix writes the conversion
  `km.(12)`, `f32.(0.5)` for `.5f32`, its name read as a type's, `suggested`, since no such type need exist, and one on
  a `0x`, `0o` or `0b` number only when it is a scalar's name, `0xFFu32`, since `0xFG` is a wrong digit. Whether `0X`,
  `0B`, `0O` and `E` are spellings stays the designer's question in `TODO.md`; the parser takes them meanwhile, as the
  lexer and the formatter do. A reserved word standing where a `const`, `let` or parameter states its name, after `$` or
  `mut` too, is one `N0003` at it naming it a reserved word, passed over as an error node, so what follows still parses,
  and so is one standing as the label of a `break` or `continue` or the value of a `return`, on its line, that ends the
  statement, before its `;` or `}`, or that opens none, as `limit`; any other keyword there opens the next statement
  after a missing `;`. One that opens a statement as a name, `limit := 3;`, takes its line with it, and one as the scope
  line's name, `scope if;`, is one `N0003` at it and no `N0001`, since the line is there; `let true := f() else { ... }`
  matches a value, R-276, and names nothing. Where a statement goes on on its line with a reserved word that opens none,
  `1 else;`, that word is what is wrong, so the error stands at it, R-143, without a `;` to insert, as it does at a
  `limit`. Rejected: the faults as token kinds of the lexer (a branch per form in its hottest loop, and tokens the
  formatter would have to unify again), and a malformed number as `N0003` or `N0005` (its structure is whole, and the
  grammar, which judges no number, R-007, accepts it, so the parser differential compares the two trees around one, and
  skips a bare `.` beside a number, which the grammar reads as a member's).
- 2026-12-23, three more test programs that broke R-122, changed under the designer's decision of the same day that such
  programs change and the rule stays: `quote` is reserved, so
  `r100_character_literal_is_an_untyped_scalar_value_defaulting_to_char` and
  `r100_character_literal_holds_its_scalar_value_at_run_time` name their local `single_quote`, and `block` is, so the
  program of `r348_a_copy_overlaps_only_as_the_exact_self_copy` names its parameter `summed`. No assertion's meaning
  and no recorded span moves. The hashes of the first two change; the third program stands in a constant outside its
  test's tokens. Reverses the frozen text of those programs.
- 2026-12-23, a number with a leading zero, decided by the designer: `nya fix` leaves it alone, and its error suggests
  both readings, `10` and `0o10` for `0010`, each a `suggested` fix and none `certain`; where the digits hold an 8 or a
  9, `0089`, only the decimal. One rule for every such number, written by the agent: each reading that is a literal is a
  fix of its own under its own help, the decimal first, so `00` suggests `0` and `0o0`, `00.5` and `0755.` only a
  decimal float, and the tuple field `pair.01` only `1`, since a field is a decimal integer. A number that would be of
  another base without its zeros, `00x10`, has no fix. Reverses the `certain` `0o755` of `0755` in the entry on
  malformed numbers of the same day, since a program that means 10 would change its value to 8 unseen. The entry of
  2026-12-22 on the fixes of `5.` and `.5` likened them to `0o755`; they stand on their own, since a missing `0` has one
  reading. Two gate tests change with it and their hashes too:
  `r262_leading_zero_bare_dots_and_suffixes_are_errors_with_a_fix` asserts both readings of `0755`, and
  `r140_a_fix_comes_with_its_help_in_every_form`, which wants one fix with one help, takes the number `5.` in its place.
  Rejected: the octal as the one `certain` fix (C's reading, but a wrong guess compiles), and a rule of its own for `00`
  (both its readings are 0, and an exception saves one line of output).
- 2026-12-23, files that come and go in a running program, decided by the agent under the principles of R-021, R-024 and
  R-381: `Loaded::refresh` is the load's own fixpoint run again over the database, and the first load is a refresh from
  nothing, so a program after any edit is the one a fresh load gives, which a seeded test holds it to. A file the
  database holds keeps its text, which is an editor's to change through `apply_edit`; one whose read failed is read
  again; one no import leads to any more leaves the program, and a file under another path is another file. A directory
  holds its files and directories themselves, not their paths, and what an import's path names is the query
  `import_scope`, so a file added to a directory executes its own queries, one lookup per import path, that directory's
  `directory_scopes` and the declarations that name one of its scopes. Rejected: a second entry that adds or removes one
  file (it would repeat the loader's rules for `index.nl`, a file beside a directory of its name and a missing import),
  and reading the program's file list in each import's signature (every import in the program would execute again).
- 2026-12-23, what the compile time interpreter counts, decided by the agent under the principles of R-080 (one answer
  on every host), R-289 and R-378 (flat arrays): a step is one call, the evaluation's own included, and one back edge of
  a loop, so every endless program spends steps and straight code costs none. The bytes are the most the calls held at
  once, an allocation its size and 64, a frame 64 and 16 for each register, which are fixed numbers and not the host's
  sizes, and what the literals read and the functions whose address is taken need, each once, so a call counts the same
  whoever read them first. A call's result is remembered from 256 steps up, for arguments and results of at most 1024
  bytes each and at most 65536 results of one evaluation, and a function whose lookups mostly miss is no longer looked
  up; none of these numbers changes a result or a count, since a hit charges what the first call did. The interpreter
  names a failure's cause and call stack and leaves the diagnostic's code to its caller, whose first is the constant
  evaluation of R-070. The `interpret_body` target holds the interpreter to a model written apart from it, over checked
  bodies built row by row, until the differential of `interpret` runs against LLVM. An expression 1024 deep, which only
  a chain folded into calls or to the right reaches, reports P3. Rejected: a step per instruction (every change of the
  bytecode would move the budget) and counting the host's allocations.
- 2026-12-23, floats, vectors and `defer` in the compile time interpreter, decided by the agent under the principles of
  R-042 (the same bits on every host), R-045 and R-056. The host computes only what IEEE 754 fixes; every float result
  that is a NaN is written as the canonical quiet one, which arithmetic may do since a NaN's bits are unspecified, and
  the fused multiply-add is the interpreter's own over 128-bit integers, since Rust's reaches the host's `libm`. Where
  the opcode table's text leaves room: `convert` of `-0.0` to an integer is 0, `convert` between float types keeps an
  infinity and a NaN, and `convert_round` of a `u128` past `f32`'s range is infinity without a trap. A vector lies in
  storage as an aggregate does, and one instruction runs a scalar operation over its lanes, so lanes and scalars share
  one implementation and a trap names its first lane, R-032. A deferred block is compiled once, where it stands, and
  each exit of its enclosing block calls it within the same frame, one or two instructions for each block that waits
  there; the storage of the enclosing block ends after its deferred blocks ran. A `return` of the function itself is a
  tail call, R-390, only where no deferred block waits. `meta.zero` and a storage filled with one value write their
  first bytes and copy what stands there, each copy twice as long as the last, so a count costs its logarithm in
  instructions. A sum of vectors is compiled a call deep for each term, so one of more than 1024 terms reports P3 too.
  Rejected: a copy of the deferred block at each exit, which doubles with every nesting.
- 2026-12-23, the file a replace writes first, decided by the agent, under the principles of R-004 and of COMPILER_SPEC,
  Deterministic simulation with seeds and faults. `FileSystem::replace` and `files_replace` stage new and old contents
  beside their file as `.<digits>.replace`, 16 hexadecimal digits from the entropy source and none of the file's own
  name, so that `nya format` and `nya fix` write a file whose name has the 255 bytes a file system allows; the file
  stays in the same directory, so its rename is atomic. An old text that `nya fix` could not put back is found by the
  path its message names, no longer by its name. The simulated file system draws no entropy for it and counts up from
  the hash of the path, so a run replays, and refuses a name past 255 bytes in every call, as the real one does.
  Rejected: a cut form of the file's name before the digits (it needs a rule for the cut and tells nothing the message
  does not).
- 2026-12-23, what `nya fix` settled before a later phase stops the program, decided by the agent under the principles
  of R-141 (an edit is `certain` where the fix is certain, all files or none). Amends the entry of 2026-12-23 on `nya
  fix` where a later phase stops the program, by which the named file alone was fixed and no other touched. A program
  with an error may stop at a later phase's form only once that error is fixed. Such a run dropped the edits of every
  file, wrote nothing beside the named file and exited 2, on every run, and never showed the error it had fixed in
  memory.
  - Each round checks the program. A round whose program stops reads the named file and the files edited before by their
    text alone, and the rounds go on from there, so what was settled is written with the rest, all files or none. A
    program that stops in the first round is fixed in its named file alone, as before.
  - The line on standard error names every file changed, commas between, and the phase follows.
  - The property `fix_breaks_no_program_and_is_idempotent`, no gate test, asked of every run that exits 2 that a file
    whose own text gives no certain edit stay as it was. It asks so now where `nya check` exits 2 too, and no longer
    where it reports an error.
  Rejected: writing nothing and printing the error (the user would insert by hand what is certain), and the text
  diagnostics of every file of a stopped program (loading it may be what stopped).
- 2026-12-23, LLVM IR after the passes, decided by the agent under the principles of R-378 and R-348: `-compiler_dump
  llvm` stays one event per module before any pass, which R-348's scan reads, and `-compiler_dump llvm_passes` is one
  event per function with its IR before and after, so what the compiler gives LLVM and what LLVM makes of it stand side
  by side, COMPILER_SPEC, Backends, linking and targets. After is behind the pass pipeline and before the code
  generator, the point `clang -S -emit-llvm` shows, so a program and its C twin compare. `-mode debug`, the mode every
  build has, is taken from P1a, `-mode dev` reports P1a, whose gate asks it, and `release` and `profile` stay at P3. The
  two dumps are the exception to R-336's one line per event under `-format short`: IR is read, compared and given to
  LLVM's tools by the line. Rejected: IR escaped onto one line (no tool reads it, and `-format json` has that form), a
  second text on the `llvm` event (its readers would hold every module twice), the module after the code generator's own
  passes (they rewrite it for one machine, and clang shows no such form), and a flag naming one function (the symbol on
  each event selects it).
- 2026-12-23, the C binder pulled forward and its forms, decided by the agent under the principles of R-304, R-254,
  R-057 and "nothing is skipped in silence". `nya bind` lands before P8, since the one-file image program needs SDL's
  binding: it reads the header through the devenv's shared clang behind `crates/nya_native`'s `clang` feature, with the
  C library's headers of `x86_64-linux` alone, the temporary `devenv_c_headers`. R-304 now states one nya form for each
  C form, R-201 that a `c_fn` from C is called, and R-057 that an import is renamed as any constant and declared by hand
  where no header names it; the example of R-238 follows, an upstream name staying whole. The `.ni` text is the only
  thing the compiler reads, so its rules must give clang's layout: the binder computes each struct by them, compares
  with clang's record layout, and writes bytes where they differ, and `tests/backend/bind.rs` writes each struct back
  as C from the `.ni` alone and has clang assert every size, alignment and offset, over SDL3, ufbx, Box3D and generated
  headers. Each target takes the features and the sign of `char` clang's driver gives it; Microsoft's bit-field layout
  comes with the Windows triple. A field aligned by itself keeps `@align` on the field, since C's calls tell it from a
  struct aligned whole. Every name is settled before a line is written, over the whole tree of `@c_promoted` members, so
  a clash renames a declaration and never redirects a reference. A type that no nya type says whole is bound where a
  call through it stays right, `volatile` and `f()`, and refused where it would not, a `transparent_union` or a pointer
  below its alignment. Types and records are settled in table order until nothing changes, since recursion over a
  header's nesting doubles its cost at each level or ends the stack, and a declarator past a thousand `*` and `[` is an
  error, since clang itself recurses over them. An inline function gets a C definition with a linkable name rather than
  a warning, since ufbx's vertex accessors and Box3D's math are inline and a port wrote them again by hand. A macro's
  value comes from a second parse holding one `__auto_type` declaration per macro, so clang alone evaluates casts and
  other macros. `DeclarationUnbound`, `N0046`, and `HeaderInvalid`, `N0047`, are the two codes, under `json` on standard
  output as every event and else on standard error, R-336. The budget of `[stage.bind]` is its first count,
  646,155,815 instructions. Rejected: a `Slice` for a pointer beside a count, a guess;
  translating inline bodies to nya, a second C front end; binding the constants of a `static const` struct, left out
  with a warning.
- 2026-12-23, `nya bind` leaves the commands of a later phase, decided by the agent under the principles of R-337: it
  runs now, so its row leaves the table `COMMANDS_LATER` that the P0 gate test
  `r337_declared_commands_exit_2_until_their_phase` reads. The test's body and so its frozen hash in
  `benches/budgets.toml` stay as they are. Rejected: keeping the row, which would hold a working command to "not
  supported yet".
- 2026-12-23, a struct literal and `@c_promoted`, decided by the agent under the principle of one way to write a thing:
  a literal names the marked field, `.{ anonymous_0 = ... }`, never the members found through it, and `meta.fields`
  lists the marked field alone. Rejected: C's `.x = 1` through an anonymous member, a second spelling of the same
  literal.
- 2026-12-23, what `nya bind` refuses by value and what it renames, decided by the agent under the principles of R-303,
  R-304 and "nothing is skipped in silence". Clang passes a struct that is `packed` or has an array without elements or
  an unnamed bit-field, and a `transparent_union`, otherwise than a struct of the same offsets, and a `.ni` has no form
  that says so: each function that takes or gives one by value, or a struct holding one, is left out with a `warning`,
  the same four the compiler's C classifier refuses. A name changed by a clash is a `warning` too, since whoever writes
  C's name from the header would reach the other declaration, and the marked fields' names join those of their whole
  tree, so R-227 needs no exception. A builtin that clang declares by itself is no function of the library. Rejected: a
  new mark in the `.ni` for each of the four, syntax for structs that hardly any library passes by value.
- 2026-12-23, the frozen gate `r336_every_command_writes_json_lines_ending_in_one_summary`, decided by the agent under
  the principles of R-336: `nya bind` landed before its phase, so the test's list of landed commands gains `bind` of a
  small header on the simulated platform, and `tests/cli/commands.rs` is rehashed. The test asks more than before: it
  wants every command of the table checked, and `bind` now has to exit 0 with JSON lines that end in one summary.
  Rejected: leaving `bind` with the commands that have not landed (it would pass there only on a header that is
  missing, under a text that says it has not landed).
- 2026-12-23, `wasm64`'s copies and checked arithmetic without an intrinsic, decided by the agent under the principles
  of R-294 and COMPILER_SPEC, Source layout: `crates/backend/src/codegen_llvm/wasm.rs` writes them over the facade's own
  calls, since neither names an LLVM type, and `crates/nya_native`, whose budget was 3,500 lines until the raise of the
  same day below, keeps what needs one: the narrow operations at `i32` and the trap. The code emitted is the same.
  Rejected: a higher budget for the facade.
- 2026-12-23, the scalar C differential runs its seeds side by side, decided by the agent under the principle that a gate
  runs before every commit: `harness::sim::seeded_run_parallel` gives each seed a job of its own on the
  `ThreadExecutor` and tells the lowest failing seed, as `seeded_run` does.
  `r057_scalar_c_signatures_agree_with_clang_built_c_both_ways` runs its thousand seeds through it, each in a directory
  of its own. Only the schedule of the frozen test changed: every seed and comparison stays, so it is rehashed. At most
  16 cases run at once, and no more than the process has cores, since the gate's `fence` holds 16 GB. Rejected: fewer
  seeds; one program for many seeds, whose failure names none.
- 2026-12-23, the editor tests check the files of `examples/` and `std/` side by side, decided by the agent under the
  principle that a gate runs before every commit: `editors/nvim/test/run.lua` starts its runs of `nya check` with
  `vim.system`, and `r402_headless_every_example_and_std_file_parses_and_diagnostics_equal_check` starts its own through
  `jobs::map`. Both compare the files in the same order as before. Only the schedule of the frozen test changed: every
  file and comparison stays, so it is rehashed. At most 16 checks run at once, and no more than the process has cores,
  since one holds up to some 350 MB and the gate's `fence` 16 GB. Rejected: a sample of the files.
- 2026-12-23, what the gate reads of the shaders' tools and of third-party headers, decided by the agent under the
  principle that a gate checks what it runs with: the steps keep the devenv's `NYA_C_LIBRARY_HEADERS`, `NYA_SDL3` and
  `NYA_VULKAN_*`, which the build and the device tests read. SPIRV-Tools, SPIRV-Cross, SDL, the Vulkan loader, Mesa and
  the validation layers print no version, or not their release's, so `[tools]` is held against the version in the nix
  store path of the file the tests use. The markers search leaves out `tests/bind/<library>/`, the headers `nya bind`
  is tested on, which stay as their authors wrote them. Rejected: editing the headers (they would no longer be what
  their `SOURCE` names), and leaving the six out of `[tools]` (a changed driver would change what the tests compare).
- 2026-12-23, the first language server, decided by the agent under the principles of R-005, R-081, R-141 and
  COMPILER_SPEC, LSP and the tool surface: `crates/lsp` serves diagnostics, formatting, document symbols and code
  actions, and advertises nothing else until it lands. A program is what `nya check <file>` loads for an open file, one
  for each open file no other open file's program holds, so an importer opened after its import takes it over; a file
  two programs hold takes its diagnostics from the first by its root's path. A load reads through a `FileSystem` over
  the open documents, so the loader knows no editor. An edit goes through `apply_edit` alone while the file names the
  same imports; when they changed, when a file that an import names appears or one it holds goes, and at every change
  after a load that failed, `Loaded::refresh` runs the loader's fixpoint again over the same database, reads only the
  files it does not hold, and takes out those no import reaches, whose inputs a later import takes up again, so the
  memory follows the files ever named and not the edits. Only a parser that crashed gives a program a new database. What
  a later phase brings is one error, `not supported yet: P<n>`, on the line of the declaration that reached it, or on
  the file's first line when the load or a check of the whole file did, beside every diagnostic `nya check` reports; a
  body's value that waits for a later phase, `phase_awaited`, is that error at each declaration holding one, and a
  declaration that uses what crashed before says that it was not checked; a panic is the same with its crash report, one
  for each message and place in a session, however many edits meet it. A message of `nya check` stays as it is, its
  labels and notes being related information for a client that shows it. The server lowers nothing, COMPILER_SPEC,
  Pipeline and data structures, so it does not show what `nya check` reports only from the lowered code, `N0026` and a
  later phase's construct the lowering meets; whether it should is the open question on `function_code` in `TODO.md`.
  Files on disk are read again when the client's watcher names them, and at each `didSave` for a client that registers
  none or refuses to, files added to a directory whose scope is named among them; a file whose text is the same is not
  checked again. An open file's check and the requests are `Spawner::spawn`'s jobs, a program's other files
  `spawn_background`'s, one job a file, COMPILER_SPEC, Parallelism. Positions are UTF-8 for a client that offers it,
  else UTF-16. `nya lsp` reads and writes its frames through `Console`, a reader and a writer thread beside the server's
  executor, and not through `Connection::stdio`, which would take threads and streams past the harness, nor through
  `Message::read`, which allocates whatever length a header names: `frame_read` takes a content of at most 256 MiB,
  answers one that is no message with `ParseError` or `InvalidRequest` under its id, or `null` where none can be read,
  and ends the session at a header after which no frame can be found; its summary, R-336, follows the last frame only
  when the line gives `-format`, since the protocol owns the output. A client that initialized the server and ends its
  input without `shutdown` ends it with 1, as the protocol asks of `exit`; one that never initialized it ends it with 0.
  A message checks again only the programs it changed and the files that pass from one program to another. A
  diagnostic's certain edits are one code action, as `nya fix` applies them together, each suggested edit its own. The
  checker's queries stop through `Database::read_catch`, `read_token` and `readers_cancel`, so no crate but `frontend`
  names salsa. Its instruction budget is the count measured when it landed, 49 134 577. A program that names a
  directory's scope, R-021, lists it again at every follow, an open document not saved yet among its files, and a file
  added to it, or a directory made after its import, is followed; a file the scope leaves out, one beside an `index.nl`,
  is not. Rejected: one database for every open file (its imports resolve from one project root, R-021, and `nya check`
  on a second root would differ), and stopping the server at a construct not supported.
- 2026-12-23, which diagnostics the editor test compares, decided by the agent under the words of R-402, "the
  diagnostics it receives equal `nya check -format json`'s for that file": `nya check <file>` prints those of the whole
  program, each with its file, and the server publishes each file's under that file's URI. So the gate test
  `tests/editors.rs::r402_headless_every_example_and_std_file_parses_and_diagnostics_equal_check` expects those whose
  primary span is in the opened file, where it expected all, and is rehashed; line, column, code and message are
  compared as before. It stays open while a file of `std/` holds what a later phase brings, which the server shows at
  its declaration and `nya check` writes to standard error, R-336. Rejected: leaving `not supported yet` out of the
  comparison, which would weaken the gate.
- 2026-12-23, `nya lsp` in the every-command test, decided by the agent under the principle of R-336: the gate test
  `tests/cli/commands.rs::r336_every_command_writes_json_lines_ending_in_one_summary` runs each command of the table,
  so a landed command moves from its list of later commands to one of the landed. `&["lsp"]` joins
  `landed_simulated` and the test is rehashed: over an empty input `nya lsp -format json` ends with 0 and writes its
  one summary. Nothing the test asked before is dropped. Rejected: an exception for `lsp`, whose output is the
  protocol's, since the requirement says every command.
- 2026-12-23, the line budget of the LLVM facade, decided by the designer: `component.nya_native` rises from 3,500 to
  3,700 lines, COMPILER_SPEC, Line budgets, and with it the total from 147.5k to 147.7k; no other row rises. The reason
  put to the designer: C values passed and returned by value, R-303, name LLVM's and clang's types, so that they can
  stand in no other crate. The trap report, ORC and lld each come back to the designer with a measured number; the row
  reserves no room for them. Added by the agent: the crate goes from 3,453 lines to 3,651 with what lands beside the C
  values, 24 of the 198 lines being the target machine that each thread keeps from one module to the next.
- 2026-12-23, values crossing to and from C in the back end, decided by the agent under the principles of R-303 (no
  classifier of nya's own) and "never a silent wrong call". A build asks clang once, since opening it for a target costs
  540 thousand instructions and a signature few: each file module's job describes its distinct C signatures, of calls
  and of functions C calls, over the IR's own layouts, the joined ones of all modules go to clang before code
  generation, `crates/backend/src/c_import.rs`, and a build without one asks nothing; `codegen_llvm/c_call.rs` moves the
  bytes by the answer. This replaces the temporary `c_scalar_classes`, and with it a 128-bit scalar crosses on
  `x86_64-windows` too.
  - The classification is a fifth wait on the whole program in R-015's list, decided by the agent under R-015 itself,
    which allows the waits that Parallelism lists: functions still generate code in parallel, what waits is one short
    step, and an opening of clang for each module, in parallel, is more work than the wait saves. Where clang refuses a
    signature, it is asked once more for each module, so that the error names the right one. Describing the signatures
    and gathering the prototypes stay in each module's jobs. P4 looks at it again for incremental builds.
  - The unit clang classifies in is put together from its parts, without a `CompilerInstance`, whose command line and
    preprocessor with the target's macros are over half the cost and serve only the reading of source.
  - An IR layout says whether it is a C union and what alignment a field was given by itself, since clang passes both
    otherwise than a struct of the same bytes, and the hash, the dump and the verifier read them. A nya union with a tag
    is a struct of its tag and payloads and has no mark. A layout that clang lays out otherwise is refused.
  - A value that one LLVM value does not carry whole crosses through a slot of the frame, rounded up to 16 bytes, since
    a register read whole reaches past the last bytes of a small struct. An aggregate passed by address is a copy, as in
    every nya call. `frame_bytes` counts the most any target takes, so R-330's limit and the IR hash name no target.
  - A function C calls is the nya function and, by its C symbol, one by C's convention around it, which builds the
    context, the temporary `empty_context`, and calls it. Rejected: one function by C's convention alone (nya's own
    calls would pass no context, and `tail` would not hold).
  - A variadic call is an opcode of its own, `call_c_variadic`, which says how many arguments are the function's own.
    The others are promoted before it, and the verifier refuses one that is not. `f16` is not promoted, as C leaves
    `_Float16`. On `aarch64-windows` LLVM 23.1.7 ends the process on a variadic `f16`, in clang's own output too, so
    there it is an error.
  - The checker refuses aggregates in a C signature until its lowering builds them, and then states these errors at the
    call; until then code generation alone does.
  - `tests/c_abi/c_call.rs` holds it over the signatures `classifier.rs` generates: on every target row each LLVM
    declaration, definition and variadic call equals the one clang writes for the same C, and on the host the calls run
    in both directions at `-O0` and `-O2` with every byte of a field compared. Left out are what the IR cannot state,
    bit-fields and arrays of one element, and a variadic `f16` on `aarch64-windows`. Controls leave out a mark or change
    a field's class and must fail by that comparison.
  - Three tests of the scalars alone went or moved with it. That a narrow scalar is extended as clang does,
    `narrow_c_scalars_extend_as_clang_does`, is held by `c_calls_compile_to_clangs_instructions_on_every_target`, now in
    `tests/backend/codegen_llvm/c_call.rs`, over every scalar class, and by the `zeroext` and `signext` that
    `every_generated_call_is_written_as_clang_writes_it` compares. The refusal of a 128-bit scalar on `x86_64-windows`
    went with its reason; that such a scalar crosses there as clang passes and returns it is held by the second of the
    two, whose signatures draw both 128-bit types on every target row.
  - `aarch64` aligns no vector over 16 bytes, nya each by its size. The classifier takes the lesser alignment, which the
    passing states, and nya copies a vector that C hands it aligned less. A record that holds one is laid out otherwise
    by C and stays an error.
  - A call of a C function that the module itself defines is held to the definition on `wasm64`, as two calls are to
    each other, since WebAssembly types a function.
- 2026-12-23, how a number literal is read, decided by the agent under the principles of R-261 and R-262: a number
  literal enters an integer type exactly whatever its form, a value past the type's ends naming its range and one
  between two integers naming both; an integer or hexadecimal literal into a float type names the two values around it,
  an integer's in full and a hexadecimal's in the shortest decimal that reads back. `const LOW: s32 = -5;` is a literal
  constant, a `-` right before a number being the literal's sign, and any other operator over untyped operands is P2's
  folding, reported as not supported until then, a prefix `-` over a run time value P2's overload. A constant declared
  without a type whose value passes 128 bits or is a float keeps its literal as written, and each use converts it once
  into its place's type. A float is read from its first 800 significant digits and whether any digit after them is not
  zero, 69,900 beside the bounds of 2 to plus or minus 100,000, which decides every conversion as the exact value does
  and keeps reading linear; P2's folding, which needs the exact value, reads it from the literal. `true` and `false` are
  `b8` until P1a's places have a `b1`, R-115.
- 2026-12-23, how a trap reports itself before `std` holds a handler. The designer's: a failed check is the processor's
  illegal instruction, and nya handles `SIGILL`, reacting only to its own checks and passing every other `SIGILL` on; a
  program that installs a handler of its own for that signal replaces nya's and loses the line, whose text stays as
  R-121 has it. The rest is decided by the agent under the principles of R-121 (the site comes from the trap's address,
  never from arguments), R-069, R-294, R-315, R-316 and R-348:
  - The trap. Each check branches to a block of its own that is one instruction, `ud2` on `x86_64` and `unimp` on
    `riscv64`, which `llvm.trap` is there, and `udf #0` on `aarch64`, where `llvm.trap` is `brk` and raises `SIGTRAP`.
    No call and no argument stands in it, so a check costs its function one branch and no register.
    On the codegen corpus of 476 traps the report costs 13.3 million instructions: 178,698,127 on 4ea47ff19 without it
    and 192,018,064 on 7f2bd75ea with it, under a gate of 202,316,950. 7f2bd75ea also holds the shipped archives and one
    loader test, which were not counted apart. A module without a check gets neither record nor handler.
  - The record. Beside the trap stand the address of its instruction, the length of the line `trap: <kind> at
    path:line:column` and the line, already written out, padded to eight bytes. The linker gathers the records of every
    module in one section, `nya_traps`, whose start and end it names, and on Windows `.nyatr$m` between `.nyatr$a` and
    `.nyatr$z`; on ELF each part goes with the code of its object, so `--gc-sections` drops both. At `-O2` one piece of
    inline assembly is the instruction and its record, so a copy LLVM makes of the trap brings its own; naming the
    block's address there kept LLVM from inlining any function with a check, used or not, against R-069 and P3's exit
    criterion. At `-O0`, which inlines nothing, the records are data that names the blocks' addresses, 32 to a global,
    since LLVM replaces a global's value whole for each block it drops as unreachable: on `x86_64` `llc` spends 19
    thousand instructions a trap on such data and 170 thousand on the assembly. LangRef defines a block's address for
    `indirectbr`, `callbr` and a compare with null alone and leaves reading its bits undefined, so `-O0` relies there on
    the pinned LLVM, which writes the address of the block's label, its one instruction; the test of the record's format
    at each level and every test that runs a trap hold it to that when the pin moves.
  - The handler. A function among those the C library calls before `main`, `.init_array` or `.CRT$XCU`, installs it. It
    reads the instruction's address from the signal's `siginfo_t`, `si_addr`, whose place is one on every Linux
    architecture, so it needs no register layout, and compares it with each record for equality. For its own it ignores
    `SIGPIPE`, since an output without a reader would else end the process by that signal, not with 101, flushes C's
    standard output, writes the line to descriptor 2 and calls `_exit` with 101, so nothing registered for a normal exit
    runs. No other stream is flushed: `fflush(NULL)` waits for the lock of each, and a thread in `getchar()` holds one
    for as long as nothing is typed. A trap on a second thread meanwhile waits for that end, so one line is written. It
    makes an interrupted write again.
  - The limits. No thread and no reader holds the process. Another thread may hold `stdout`'s lock, and a full pipe
    holds a write that blocks, of the buffer or of the line. So a timer calls the function that ends the process one
    second after the flush starts, and again three seconds after the line does; the two lengths are the agent's choice.
    Past the first limit it writes the line, and what `stdout` holds is lost; past the second it ends with 101 alone.
    The limit of the line lies over the second that the handler waits, a write after each hundredth, for a standard
    error that is full and does not block. The timer is `timer_create`'s and gives `SIGALRM` to the trapping thread
    alone. Before it starts, the handler stops the program's `alarm` or `setitimer`, drops a `SIGALRM` that waits,
    installs its own action and unblocks the signal in its thread, so the limit holds where the program blocks, ignores,
    handles or waits for that signal. No limit holds where a thread changes the signal's action after that, or where the
    system has no timer left to give. A timer that the program made with `timer_create` itself is not stopped: its
    `SIGALRM` can end the flush early, so buffered output may be missing, never the status. On Windows a thread that
    slept as long calls the function. Rejected: `alarm`, whose signal goes to the process, where a thread in `sigwait`
    takes it, and `ftrylockfile` in a loop, which bounds the lock and not the write.
  - What is not nya's. An illegal instruction without a record, and a `SIGILL` a process sent, goes to the handler that
    stood there before, as the system would have called it: with the same three arguments, with the signals of its mask
    blocked, `SIGILL` too unless `SA_NODEFER` stands in its flags, and once where `SA_RESETHAND` does. Without one the
    default action follows, by which the process ends at that instruction. nya's handler stays installed for nya's own
    checks, which putting the old action back would end: a handler that steps over the instruction returns to a program
    without nya's. Two of its flags are nya's for all: a sent `SIGILL` runs on the alternate stack and lets an
    interrupted system call go on, whether `SA_ONSTACK` and `SA_RESTART` stand there or not. A trap where `SIGILL` is
    blocked, in the program's mask or in a handler of it, ends the process by that signal without its line, as the
    system does for any such fault. The handler asks for the alternate stack, which a thread has from P7 on, R-316. On
    Windows it is a vectored exception handler, R-316, which passes any other exception on.
  - Its object. An output holds the handler once, in an object of its own, `nya.trap_report`, written where one of its
    modules can trap, with an entry or without: the object depends on the target and the level alone, so an edit of a
    file generates no other file's object again, and `-compiler_dump llvm` leaves it out. Its symbols are hidden, weak
    and in a COMDAT, and their names end in a hash of the source they are written from, so of two nya libraries in one
    program those with one handler's source share it and those whose sources differ pass each other's traps on. The
    handler is the temporary `emitted_trap_handler`, which `@crash_handler` and `std`'s default replace at P7. On
    `wasm64-web`, whose code has no addresses, and on `none`, which has no C library, a trap is `llvm.trap` and prints
    nothing until the phase that brings each target's runner.
  - Rejected: a call of the handler at each trap, beside its record (5 million instructions more over the codegen corpus
    of 476 traps, 4.7 of them again where it passes the context), a handler in each module (1.5 million instructions of
    code generation for each), one in the module with the entry (a library has none, and the first trap of another file
    would generate that module again), the instruction's address from the handler's context (its layout differs per
    system), records of two 32-bit distances, to the trap and to a line of its own (at `-O0` two globals and two
    constant expressions a trap, 28 million instructions more over that corpus), LLVM's `!pcsections` (ELF only, and
    `llc` warned that it lost them), LLVM's stack maps (48 bytes a trap, and on `aarch64` 332 thousand instructions each
    at `-O0`) and the site as call arguments, R-121.
- 2026-12-23, control flow's sites and a template's arms, the coordinator's decisions on three contradictions between
  requirements and gate tests, and one decided by the agent under the principles of R-272. A passed `limit iterations`
  traps at the `while` or `loop` word, as R-121 says of the operation that passed the bound; the gate tests
  `r067_while_limit_passes_n_iterations_and_traps_at_the_next`, `r067_loop_limit_counts_continue_as_a_back_edge` and
  `r268_limit_operand_bounds_the_template_loop` held the site to the `iterations` entry, which R-067 lets the trap name
  and never made its site, so all three change to the word. This replaces the sentence of P1b's gate entry that reads a
  `limit` trap at its entry. An arm no value reaches is reported at its `case`, as R-046 says, since an arm of several
  patterns has no one pattern to point at, and R-143's list now says the same. A bare value that ends a braced body is
  reported at the value, as R-143 says; `r219_braceless_literal_stands_only_as_argument_assigned_value_or_return` held
  it to the whole body and changes. An arm a template's quote writes is never reported as unreachable, R-272, a
  program's own template included: `let x := value else { ... };` whose pattern takes every value checks, as R-212 gives
  that form no error. Its `else` still ends its path: an end that a path reaches is one error at the `else`, or at the
  use's word where a template wrote the `let`, and a value there, `else { 0 }`, is dropped with that error and is never
  the `let`'s. Rejected: the `limit` clause as the site (the reader then finds the bound and not the loop that passed
  it), and an error for an `else` nothing reaches (a template would have to know its pattern).
- 2026-12-23, the label of a `while let`, R-230, the designer's decision: a `while let` takes a label, written before the
  `let` as a `while` writes it before its condition, `while:jobs let .some(job) := queue.next() { ... }`, and
  `break jobs;` and `continue jobs;` name that loop, from an inner loop too. The open question of LANGUAGE_SPEC and its
  entry in `TODO.md` go. Alternatives: a labelled `loop` holding an `if let`, whose `else` breaks, and the label after
  the binding, `while let:jobs .some(job) := queue.next()`. The phase is the agent's choice, under the principles of the
  Plan: the form is four templates of `std/core` beside those of `while let`, with a guard and a `limit` as those have
  them, and no code of the compiler, so P1b closes it with `while let` and its row in the Phases table no longer leaves
  it out; its test is `r230_a_labelled_while_let_is_named_by_its_label`.
- 2026-12-23, what a scope pattern imports, decided by the agent under the principles of R-021 (one line for a file's
  imports) and R-222 (a foreign attachment is seen in the scopes that import its own directly, never further): `const
  .{ io = .{ println } } := scope "std";` imports `std/io` as `scope "std/io"` does, since a directory's scope holds
  only scopes and declares no operator itself, so both spellings of one import show the same forms. A name that a file
  binds to a scope, its own import made `pub`, imports nothing further. A pattern or a path over a
  name, `const .{ io } := std;`, is an alias alone, since the import is the one that `std` names. Rejected: importing
  only the scope the path names, under which `const .{ io } := scope "std";` would lose the operators that `const io :=
  scope "std/io";` gives.
- 2026-12-23, the precedence table on the edit path, decided by the agent under the principles of R-003, R-269, R-380
  and R-381: a body's check folds its chains by `precedence_table(program)`, which asked `file_precedence` of every
  file, so a body edit visited memos in proportion to the program, and every body of `std` with a chain lost the high
  durability that verifies it in O(1). What each file declares of precedence is now an input of high durability once
  `precedence_hold` has run, which whatever keeps a program open for edits calls between its load and its first check;
  `apply_edit` compares the edited and the added files' `file_precedence` with it and writes only a difference. The
  input holds the files' parts and not the joined table, so `precedence_table` stays the one query that joins them, a
  program that is held, one that is not and one loaded afresh all read their groups by the same code, and a change of
  the file set or of an import joins them again. A syntax error inside a function's body no longer takes the file's
  operators from the table where it cannot have lost a declaration: before, each unfinished line in a body would have
  changed the table twice and folded every body of the program again, and other files lost the errors of their own
  chains meanwhile. It still does where the body holds text that a body seldom holds of its own, an operator's name
  after a `const`, `precedence_groups` or a `scope`: that is taken for declarations below the body that it swallowed. A
  local constant in a broken body is no such text, so the mistake a user types most checks that body alone, R-381. A
  string left open takes the lines up to the next quote, so a string over several lines, and each string after it, is
  read as a body is; the names its `const`s declare are lost and no other name, R-142. A group literal that waits for a
  later phase is held as such and ends the run where the table is built, not in the edit. A command that checks once
  holds nothing and pays nothing. Rejected: holding the table from the first `apply_edit` on (each round of a load would
  read every file again, one after another, before the parallel check), holding it at the first edit of a loaded file
  (the write then ends the durability of every checked body of `std` once, at the first key pressed), and the joined
  table as the input (a second place to join it, whose imports would be compared by hand).
  - 2026-12-24, a load of a held program, decided by the agent under the same principles and R-015: the language server
    loads again when an import changes. `apply_edit` no longer asks the added files' `file_precedence`, which would parse
    them one after another before the load's jobs do; the held input names its files, a file it does not name is asked by
    its query, and `precedence_hold` runs again after each load and adds it. A file that leaves goes from it at once.
- 2026-12-23, how a template's eager operand is held, decided by the agent under the principles of R-268, R-113 and
  R-326. R-268 said that an operand runs once and that a place stays a place, and not what of a place runs, when, or
  what a second use of the name reads. A local now holds what runs, the value or the pointer that leads to the place,
  and each `$name` is checked as rows of its own over that local, the way the same use written by hand is. This replaces
  rows that the uses shared, which failed in the lowering where two uses stood on paths that do not meet, and in the
  count of evaluations where one template handed its operand to another. An operand spliced in place, the only one and
  run first, is that same code without the local, and one the quote points to with `&` takes the local, since a value
  has a place only there. A constant's name stays the constant, so `&$name` is `&CONSTANT`. The table test
  `an_operand_means_what_it_means_written_by_hand` compares every kind of operand in every kind of use with the code
  written by hand. Rejected: an address computed once before the quote for every place (a field that the quote never
  reads would cost its address, and a local would need a slot).
- 2026-12-23, what a parameter's default reads, decided by the agent under the principles of R-063, R-121, R-326 and
  R-142. R-063 let a default read the parameters before it and said neither whether the argument runs again nor where a
  mistake or a trap in a default is reported. The argument, or an earlier default taken in its place, runs once and the
  default reads its value, so `spawn(next())` calls `next` once whatever the defaults read, and `fn(a: s32, b: s32, c:
  s32 = a)` called with `(count, bump(&mut count))` gives `c` what `count` held before `bump`. A default in error is one
  error at the declaration, since every call that leaves it out would repeat it. A trap of the default's own operations
  names the call: the default is evaluated there, and the caller wrote no other operation, which R-121 now says beside
  the designer's sites; a trap inside a function that the default calls keeps that function's own site. Rejected: a
  hidden function for each default (a call for a constant, and a second place for `meta.caller()`), and the default's
  own line as the trap's site (it is the same for every call).
- 2026-12-23, printing's writer at P5, decided by the designer: `io.Writer`'s `write` and the `format` of the integers,
  `b8`, `char` and `String`, R-209, come with `f"..."` at P5 instead of P7, since `io.println` formats an `f"..."`
  straight into a writer and has no other way to print a hole. The streams, output that is never lost and the exits 74
  and 141, R-317, stay at P7, and with them the temporary `println_write_results`. The gate tests of R-209 were P5's
  already, so none moves. Names and signatures by the agent, under the principles of R-209 (one writer for every
  `format`): `io.Writer.write` as R-209 states it for a `String`, a `char` and a `Slice(*u8)`; the writers
  `io.Writer.over(room: Slice(*mut u8))`, which fails once `room` is full, `io.Writer.into(allocator: *mut
  arena.Arena)`, which grows, and `io.Writer.through(room: Slice(*mut u8), drain: io.Drain)`, which hands a full `room`
  on, `written()` the text so far; and of `std/error` at P5 the `error.Error` that `write` returns, the rest at P7.
- 2026-12-23, floats and `b1` printed at P5, the agent's reading of P5's exit criterion and no part of what the designer
  decided above: the criterion asks for each scalar's form with no options, and its gate test
  `r209_default_forms_print_each_scalar` prints an `f32`, an `f64` and a `b1`, so their `format` is P5's beside the four
  the designer named. A float prints as R-209 says, the shortest decimal that reads back to its bits, which
  `std/text/number.nl` already writes. A hole's options, a float's precision among them, keep the phase of their own
  gate test, `r209_hole_options_format_values`.
- 2026-12-23, how a macro knows a prefixed literal, decided by the designer: `meta.Code.prefixed(name)` is public in
  `std/meta`, whether the code is a literal written with that prefix, and its raw text, a `?Literal`, R-281. So
  `io.println`, `std/log` and any library's macro format an `f"..."` in place, and the compiler knows no `f`. By the
  agent: the signature `fn(code: meta.Code, name: String) -> ?meta.Literal`, and that it asks for the prefix as it is
  written, so a literal under another name bound to `f` is none.
- 2026-12-23, where an `f"..."` is built, decided by the agent under the principles of R-209 (one writer for every
  `format`): its `String` stands in an `io.Writer` over `context.temporary`, R-281, where the text said a
  `text.Buffer`, since a `format` takes `*mut io.Writer` and would otherwise need a second path for a buffer.
- 2026-12-23, a hole of an untyped value, decided by the agent under the principles of R-261 (where nothing gives a
  type, the defaults do): `f"{2 + 3}"` prints an `s32` and `f"{0.5}"` an `f64`, R-281. Rejected: an error that asks for
  a type, which `let` does not ask for either.
- 2026-12-23, `std/text/hole.nl` before tuples and reflection, decided by the agent under the principles of Development
  (what a phase cannot do yet is a reported error): the pair it returns, a number and where it ends, is a small struct
  of its own, since tuples come at P6 and names say more than places, and `{x:?}` is `not supported yet: P5` until
  reflection lands, never another form in its place. `r209_debug_form_quotes_and_reflects` stays open until then.
- 2026-12-23, a call of a macro whose body is one `quote`, decided by the agent under the principles of R-255 and R-268
  (it is a template, which runs no code): it expands as a form does, its arguments the operands. What it returns stands
  in parentheses where its call was an operand of a tighter operator, so `sum(1, 2) * 3` is `(1 + 2) * 3`. A plain
  parameter's argument runs once and the tree of a `meta.Expression` parameter as often as it is placed, as R-268 says
  of an operator's operands. Its result is an expression, R-255, so a quote of one statement stands for a call as its
  block, and `bind(count, 3)` over `quote { let $name := $value; }` leaves the caller no `count`; the same quote behind
  an operator of the program's declares at the use, as R-268's forms do. The depth of 64, R-274, counts the calls of
  macros alone, each in what the one before returned: a chain of operators keeps the bound on what its passes write.
- 2026-12-23, a C union in a shader, decided by the agent under the principles of R-090 (the GPU run equals the CPU run)
  and R-091: it is refused as an error, by itself and as a field of a struct. SPIR-V has no union, and a struct with
  every member at offset 0 is none: Vulkan allows no members that overlap in a buffer, and in a local each member would
  keep bytes of its own, so what one writes another would not read.
- 2026-12-23, the server's answers about a place, decided by the agent under the principles of R-005, R-146 and R-351:
  hover, completion, definition and references are `crates/lsp/src/answers.rs` over `frontend::query`, whose functions
  `nya query` calls, so neither has a lookup of its own. Hover shows what `nya query type` names, the function chosen or
  the type. References load every source file of the project directory the document's program is checked in, that of the
  program's root file, as `nya query references` run there does, with the open documents' texts, into a database that
  ends with the request: an importer in that directory is found though it is not open, and one above it is not, as `nya
  query` there would miss it. A changed text or a cancel ends the search at once with `ContentModified` or
  `RequestCanceled`, and a load once it is done, since a load takes no cancellation yet. Completion offers the fields of
  the value before the `.`; the name being written is replaced by a placeholder in a copy of its function, with a `;`
  after it when the statement does not parse without one, and the checker runs over that copy alone, so it answers while
  that statement or another declaration does not parse, and writes no revision. The other three have no answer in a file
  that does not parse, as `nya query` has none. What a later phase brings refuses the request with its phase. Rejected:
  references over the open files' programs, which miss an importer that is not open; keeping the project's program
  loaded, which every edit would then check twice; and writing the placeholder into the database, which would stop every
  running query. The four have a bench of their own, `[bench.language_server_place]`, so the session's budget stays what
  it was.
- 2026-12-23, what the editor shows, by the designer: "Important for me also inlay type hints. As well as hovers. Auto
  import, auto completion, and things like that. From LSP."
  - Luca agreed the same day, by the designer: full completion and auto import move from P5 to P2; completion inside a
    macro's arguments, R-255, stays in P5. P2's row and P5's text say so.
  - What stands where, decided by the agent: R-437 is the hints, R-438 the imports and R-439 what hover, completion and
    signature help hold. This supersedes three things in the entry on the server's answers about a place above: that
    hover shows what `nya query type` names alone, that completion offers fields alone, and that what a later phase
    brings refuses the request. Hover, completion, hints and signature help leave it out. References still refuse, since
    a list that lacks uses is wrong.
  - What follows, decided by the agent under the principles of R-146, R-272 and R-351: every answer is computed in
    `crates/frontend` over the queries `nya check` and `nya query` run, so none says what they deny, and a part of the
    checker that has not landed leaves its answers out. A hint stands only where the type is not in the text, since one
    that repeats it is noise. The names of arguments are a kind of their own because they are the ones a reader most
    often wants gone. An accepted name is written through its scope, `list.push`, as every import of the specs is, never
    as a scope pattern that binds the name itself. The names of files no program holds come from an index of public
    names by file, filled in the background and refreshed by file, so a completion parses no file; one asked for before
    it is full says that it is incomplete. A request itself reads the files still missing up to 256 KiB of source, so in
    a small project the first completion holds every name. The client's settings are read from `initializationOptions`
    and `workspace/didChangeConfiguration`. Rejected: hints computed from the text alone, which are wrong at the first
    overload; and an import added at the end of the list, which every accepted name would leave out of order.
  - 2026-12-24, over the checker as it stands, decided by the agent under the same principles: completion follows an
    alias, R-021, and offers what it names, a function's overloads, a type or a scope, and after a directory's name the
    scopes it holds. An import's path is completed from the listing of the directories, so it needs no file's names and
    is whole from the first request; an `index.nl` is imported by its directory's path, `scope "std/console"`, never by
    its own, but the project root's, which has no other; `std`'s own names, more than one request reads, come as the
    index fills. A body with a value that waits for a later phase answers with what was checked, and references through
    it refuse, as for one the checker stops in.
  - 2026-12-24, what R-312 asks, decided by the agent under the same principles: signature help, the inlay hints of the
    range shown and a completion that reads the index of public names are held to the same p99 under 50 ms as completion
    and hover. The gate test `tests/lsp/language_server.rs::r312_completion_hover_and_diagnostics_p99_on_the_1m_corpus`
    asks each of them in its session, seven kinds of step where it had four, and is rehashed. Nothing it asked before is
    dropped: completion, hover, the body edit and the summary edit keep their hundred steps each, their checks of the
    answers and their limits.
  - 2026-12-24, an import's name, decided by the agent: it is the name the scope line states, R-238, and not the file's,
    which need be no identifier, `my-shapes.nl`; a name the file has, the prelude's or a type of the language takes the
    directories' before it, those that make an identifier. `completion.rs` and `editor.rs` count for the language server
    in the line budgets, whose answers they are.
  - 2026-12-24, the first budgets of the two benches that no commit of `master` had, decided by the agent:
    `[stage.editor]`, the hints, a hover, two completions and a call's signatures over hello, cold, is 15,223,224
    instructions, and `[bench.language_server_place]`, a session's four answers about a place, cold, is 26,167,331, both
    counted on the commit that brings them. The numbers they replace, 13,112,489 and 23,415,858, were counted before
    control forms became templates of `std/core`; the last count before that landed was 11,920,445 and 22,881,649. Of
    the rise of 3.3 million in each, 1.9 million is lexing and parsing `std/core`, which grew from 16,972 to 27,254
    bytes and which each bench reads twice, and 0.7 and 1.4 million is reading its templates, which every check now
    needs. The rest of the rise, 0.7 million of the first bench, was not broken down. A database reads each of the two
    once, so nothing was cut.
- 2026-12-23, floats, list literals and untyped literals in the checker, decided by the agent under the principles of
  R-247 (an intrinsic is its opcode's row), R-280 and R-141. A prefix operator is declared as `f64.(-_)`, the form R-192
  reads, and a float's intrinsics are the opcode table's `float_` rows, so `f32.add` names nothing. `convert_round`,
  `convert_truncate` and `convert_saturate` parse now, their public functions staying `std/convert`'s. The implicit
  widening of R-031 holds for every number type where a place wants the wider one; the operand join stays the
  resolver's. `Array` attaches its list hook in `std/core`, and until P5 runs hooks the checker fills the storage that
  is the type's one field, the temporary `literal_hook_lists`. An operator over untyped operands alone folds, R-261. A `.{ ... }` or `.name` without an expected type is
  `TypeUnstated`, and its fix names a type only when exactly one type of the file fits, `suggested`, since the writer
  may have meant another. Rejected: a fix writing a placeholder `T`, which does not compile, and treating a bare `.{ a,
  b }` for an array as its fields.
- 2026-12-23, vectors and matrices in the checker and the lowering, decided by the agent under the principles of R-045
  (arithmetic is lane by lane under R-116's rules for the lane type) and R-247. An operator over lanes is the intrinsic
  `std/core` declares for the lane type, applied to each lane, so a vector type has exactly its lane type's operators
  but the orderings, and `std/core` declares no operator per vector type: 59 of them over up to 14 operators in three
  operand forms would be over 1 500 declarations every program reads. A matrix takes its scalar on either side, as it
  takes its vector. The matrix product's order is fixed, since a float sum depends on it: each sum adds its products
  first to last, rounding every step and never fusing two, so every target gives the same bits. A matrix is an aggregate
  of its columns in nya IR and a lane is reached through a slot, so the opcode table has no lane row; LLVM's scalar
  replacement turns the slots into registers. A swizzle of a swizzle names lanes of the first vector, so `v.wzyx.xy =
  pair` writes. Rejected: an operator declaration per vector type, a generic one over the lane and the count (new syntax
  for `std/core` alone), lane rows in nya IR (a second way to do what `element` does).
- 2026-12-23, `defer` in the checker and the lowering, decided by the agent under the principles of R-056 and R-221. The
  jumps a deferred statement may hold are the designer's, 2026-12-24. Each exit lowers the deferred block once more, so
  no path carries a flag of which exit it takes. Whether a returned value is a failure is asked once, after the value is
  built and before any deferred statement runs, and only where a live `defer(.error)` or `defer(.success)` needs it, so
  no deferred statement can change the answer. The function asked is the return type's own `is_failure`, by the name of
  the `fallible` language item, whose shape `std/core` declares and `Option` meets. Rejected: a runtime list of deferred
  blocks (memory and an indirect call on every exit).
- 2026-12-23, zeros, defaults and bytes in the checker and the lowering, decided by the agent under the principles of
  R-117, R-331 and R-142 (one cause, one error). A type `meta.zero`, `meta.default` or `meta.bytes` refuses is one error
  that names the part of it that is the cause and why, not only the type written. An array's repeated default is
  evaluated once and copied into every element, so a default's cost never grows with the count. Floats and vectors are
  compared bit for bit with the same functions compiled by the pinned clang at `-O0` without contraction; a NaN's bits
  are not, since R-042 leaves them open. Rejected: writing an array's default out once for each element (code that grows
  with the count).
- 2026-12-24, where `TODO.md` lies, decided by the designer: it moves from the root into `docs/`, beside the specs. The
  gate, the golden document's runner and the checklist read `docs/TODO.md`; the specs, the comments and the entries above
  go on naming it `TODO.md`, the only file of that name.
- 2026-12-24, typed literals at a `let`, decided by the designer: `let a := Type.{ ... };` is preferred over `let a:
  Type = .{ ... };`, to keep things greppable. It reverses that part of the typed literals entry of 2026-12-22. By the
  agent under it: a `const` follows the same form, `nya format` writes it and `std/check` finds the other form, in `.nl`
  source alone since an `.nc` file has no `T.{ ... }`, R-410, a type that cannot stand before the `.{` as written, as
  `?Velocity`, keeps the old one, and an argument, a field, a return and a nested literal keep `.{ ... }`, R-102, R-138.
  The gate test `tests/frontend/check.rs::r102_format_writes_the_placed_literal_and_the_short_field_form` expects the
  new form and is rehashed. `std`, `engine`, the examples and the golden document follow in one mechanical change.
- 2026-12-24, a default build program, decided by the designer: nya ships one written in nya, `std/build/default.nl`,
  which `nya build` runs where a directory has no `build.nl` and which a project copies as its start, in P5, R-440. It
  reverses the rejection of 2026-12-18, "a directory building its `main.nl` (a third entry form)": the form is a
  `build.nl` still, only one that ships. By the agent under it: the root `src/main.nl` as in every example, the name
  from the directory, `build.grant_all` for the project's own modules alone, so a vendored package still needs a grant
  written by the project, R-132, the four commands that run it and the usage error, and the single file staying in the
  compiler for its speed, held equal by a gate test. Since a file and a directory of one name are an error, R-021,
  `std/build.nl` becomes `std/build/index.nl` when the file lands, with `builder.project`, `build.grant_all` and
  `build.nl` itself; R-440's gate tests come with P5's gate commit. Rejected: running it for a single file too (each
  `nya run hello.nl` would run a second program first).
- 2026-12-24, the line budget of the LLVM facade for the trap report, decided by the designer: `component.nya_native`
  rises from 3,700 to 3,720 lines, COMPILER_SPEC, Line budgets, and with it the total from 147.7k to 147.72k; no other
  row rises. The crate measures 3,710 lines with the report, which names the address of a block, assembly, a section and
  linkage, all LLVM's types. ORC and lld each still come back to the designer with a measured number; the row reserves
  no room for them.
- 2026-12-23, SDL's archive ahead of P8, decided by the agent, under the principles of R-403 and R-404. One `.nl` file
  that shows an image through SDL needs a shipped library linked before lld arrives, so SDL for `x86_64` Linux with
  glibc comes now, through `system_cc_link`; the other libraries and targets, the glibc floor, the musl archives,
  compression and the named error for two libraries that share a symbol stay P8's. `vendor/sdl/` holds upstream's `src/`
  and `include/` whole at the pin, their git tree hashes in `SOURCE`, which `cargo xtask archives` checks before it
  compiles, and what `cmake` and `wayland-scanner` would generate, checked in per target. One patch turns SDL's dynamic
  API table off: the table names every function of SDL, so section collection keeps all of them. A program that calls
  `SDL_GetVersion` alone is 3 636 560 bytes with the table and 23 032 without. The archive is compiled with the devenv's
  unwrapped clang, since the wrapper adds flags of its own, against `NYA_ARCHIVE_HEADERS`, the desktop libraries'
  headers of the pinned nixpkgs, which `devenv.nix` joins; none of those libraries is linked, SDL opens them at run
  time. Rejected: a download at build time (R-404 keeps the source in `vendor/`), and a list of the shipped libraries in
  the compiler (R-403 has none).
- 2026-12-23, the SQLite archive's options, decided by the agent, under the principles of R-404; FTS5 and the R-tree as
  the decision on the shipped C libraries has them. `vendor/sqlcipher/SOURCE` lists each with its reason. The archive is
  made of three sets, `sqlcipher/`, `sqlean/` without its regular expressions, and `sqlite_vec/` without AVX. Of
  SQLCipher the amalgamation alone is checked in, 9.8 MB, with the commit and the commands that generate it: upstream's
  `src/`, `ext/` and `tool/` are 23 MB, and no file of them is compiled as it stands. sqlean's hashes and encodings had
  the names of LibTomCrypt's, `sha256_init`, `base64_encode` and nine more, so its `SOURCE` renames them, and
  `cargo xtask archives` refuses such a pair from now on. Rejected: leaving sqlean's `crypto` out (R-403 ships sqlean),
  and a build without FTS5 for the programs that do not search (a second archive to choose, and its absence would show
  only at run time). FTS5 and the R-tree add 532 334 bytes to an archive of 3 422 698, and 307 216 to a program that
  opens a database, 1 676 488 with them. One patch, `vendor/sqlite_vec/patches/innocuous_tables.patch`, marks `vec0` and
  `vec_each` harmless as FTS5 and the R-tree mark themselves, or the strict default refuses a trigger or a view that
  uses them. Read before it was marked: sqlite-vec opens no file, its functions compute from their arguments and carry
  the mark upstream, `vec_each` does the same, and `vec0` writes its own shadow tables alone. sqlean's file functions,
  `define` and `eval` stay refused. A `match` in a view stays refused too, for FTS5 as for `vec0`, by a function of
  SQLite's own.
- 2026-12-23, the shipped archives in the gate, decided by the agent, under the principles of R-404 and of the honesty
  rules. `cargo xtask ci full` runs `cargo xtask archives --check` before its tests, from the first archive on and no
  longer only from P8, since the programs of `tests/shipped/` link what it builds; `cargo xtask ci fast` runs `cargo
  xtask archives --pins`, which compiles nothing. The test target `shipped`, of the full tier, builds and runs each
  program there and compares its output, and fails where an archive is missing. `cargo xtask parent` hands the parent's
  `nya` the archives through `NYA_ARCHIVES`. The hashes stand in `xtask/archives.toml`, beside the command that writes
  them, so that every entry of `vendor/` is a set with a `SOURCE`, R-302. Two objects of one archive that define one
  symbol refuse it as two archives that do: the linker would take the first without a word. Rejected: a missing archive
  that skips its test (a gate that passes without what it is there to hold).
- 2026-12-23, the seed corpora of `cargo xtask fuzz-smoke`, decided by the agent under the principles of COMPILER_SPEC,
  Fuzzing: `bind`, `codegen` and `shader` read a generator's seed and shape from their first 9 or 10 bytes, so a file
  of `examples/` or `std/` is only one more random seed to them. libFuzzer runs every seed file before it looks at its
  time, `shader` and `bind` manage 2 to 3 a second on a loaded machine, and the 314 files took them past the 100 s
  after which a run is killed. They start from their own corpus alone; every target that reads source keeps the files.
- 2026-12-23, one loaded `std/` a fuzzing process, decided by the agent under the principles of COMPILER_SPEC, Fuzzing,
  and R-081: `check`, `query` and `expand` parsed the files of `std/` an input imports for every input, about 3 s of CPU
  for a median file under the sanitizer, so the 314 seed files alone took 900 s and more against a run of 30 s, and one
  passed the 10 s an input has. They load `std/` before the first input and exchange the input's file, as the language
  server does. No limit rises and no check goes. A panic over the kept program runs again over a program loaded for the
  input alone before it is told: one that panics there replays from its input as before, and one that does not is told
  as a fault of the incremental database. Each input is written under the target directory's `fuzz/inputs/<target>/`
  before it runs, the last 4,096 of them until the target's next run, so a hang or an abort names them too, and `cargo
  xtask fuzz <target> <directory>` runs them in order in one process. A fault that needs an input before those does not
  replay from them. An answer that is wrong without a panic is `incremental_edit`'s to find.
- 2026-12-24, leaks in the targets that keep a program, decided by the agent under the principles of COMPILER_SPEC,
  Fuzzing: `check`, `query` and `expand` run with libFuzzer's `-detect_leaks=0`, which ends its look between two inputs
  and leaves LeakSanitizer's own at the process's end, and they free the program before that. Between two inputs the
  sanitizer reported every memo the program holds: salsa keeps the address of a slot's one memo with the memo's index
  in it, which the sanitizer takes for no pointer. Checked on 2026-12-24: with the flag and a program never freed the
  end still reports 38,383 allocations of one input, and with the program freed none.
- 2026-12-24, the seed corpus of `language_server`, decided by the agent under the principles of COMPILER_SPEC, Fuzzing:
  `examples/` alone. An input runs two editor sessions, which load what the document reaches three times, and a file of
  `std/` as the document takes about 15 s under the sanitizer, `std/accounts/caller.nl` with its 536 bytes among them,
  past the 10 s an input has, so the first run on this base ended at that file before an input of its own. An example
  takes 0.3 s. The files of `std/` as documents stay with `check`, `query`, `expand` and `incremental_edit`. Rejected:
  raising the limit, and one server for all inputs, whose documents would no longer be held to a fresh open.
- 2026-12-24, a form in a `requires` clause, decided by the agent under the principles of R-268 and R-240: what it
  expands to stands in parentheses there, so `requires not is_small(T)` is `requires (switch is_small(T) { ... })` in
  core forms, in every clause, a variable's too: an entry is read without the braces of a `switch`, since a function's
  body may follow, so the core text did not read back. The shape after `T:` is read the same way and takes them too. A
  membership test is no boolean expression, R-084, so `not T: Formattable` is no use of `not`'s template and stays as
  written. Whether a program may write it is a question to the designer in `docs/TODO.md`. Found by the `expand` fuzz
  target on `std/console/call.nl` and `std/html.nl`; the unit test `a_requires_clause_keeps_its_own_conjunction` holds
  each.
- 2026-12-24, jumps inside a deferred statement, R-056, by the designer: "Yes." to "Should `break` and `continue` be
  allowed inside a `defer` when their loop is inside it too?" One is legal where the loop it belongs to stands inside
  the same deferred statement, also when the program writes it; one that would leave the statement for a loop around it
  is an error, with a label too. This supersedes R-056's refusal of every `break` and `continue` there, which refused a
  `for` and a `while` as well, since both expand to a `loop` with a `break`.
- 2026-12-24, a membership test in a `requires` clause, decided by the designer: `requires not T: Shape` is allowed,
  since "requirements are arbitrary Boolean statements and not being of a type is a valid one". R-084 no longer calls
  `T: Shape` the one entry form that is no boolean expression: it is a boolean like any other. It answers the question
  the entry on a form in a `requires` clause left open. Three rules that follow are decided by the agent, under the
  principles of R-084 and R-240. A body may use only what holds for every instance, so a test joined by `and` at the top
  of the clause grants its shape and one under `not` or `or` grants nothing. A body whose parameters have such tests
  alone, `Render.induced` of `std/html.nl`, is checked per instance, and at its definition for what needs no `T`; where
  another entry grants a shape, the definition check stays the whole check. The shape after `T:` ends at an `and` or an
  `or`, so `(T: Numeric or T == b8)` is two alternatives and a shape expression that holds either word stands in
  parentheses. R-240 stands: an `or` is written inside parentheses, so a failure names one entry. The parser does not
  read a test inside parentheses yet, `docs/TODO.md`.
- 2026-12-24, a form where the parser reads operands alone, decided by the agent under the principles of R-268 and
  R-240, extending the entry on a form in a `requires` clause: what a use expands to stands in parentheses as the bound
  of a `limit` too, as the type of a declaration, a field or a parameter, as a function's result and as the type of a
  `distinct`. Braces would begin the body or the members that follow there, so the core text did not read back. The
  property test `expand_reads_back_in_every_place_of_an_expression` holds every form with a value to it in each place
  the grammar has an expression in, and found these. The `expand` fuzz target takes a syntax error of the core text
  where the declaration as written has the same one: a missing `;` and a malformed literal leave a declaration whole, so
  it expands with them. Its trees must still agree. A call of a macro ends the run of a body as written, since the
  reference evaluator took it for a call of a function.
- 2026-12-23, the evaluation of a constant, decided by the agent under the principles of R-070, R-080 (one answer cold
  and warm), R-198 and R-290. Each constant is a top level evaluation with a budget of its own. A constant or a function
  that reads another takes its value and is charged that value's bytes, once for each evaluation, and none of its steps:
  otherwise a chain of constants would charge the first ones again at every link. A constant is needed where a read of
  it runs, so one named only in a branch the evaluation does not take is no need and closes no cycle. An evaluation ends
  at its first read of a constant without a value, so each constant leads to at most one other and the cycles do not
  depend on which was asked first; the error's spans are those reads, each in the function that makes it. A constant
  without a value has one report, `N0048` for a trap, a budget, an unreachable call or a pointer no constant keeps, and
  what reads it has none of its own. No evaluation of the program's constants nests in another, so neither a chain's nor
  a cycle's length is a depth of the thread's stack: the constants are ordered by the names their bodies hold, each
  after those it may read, and where those names lead around in a circle an evaluation that reads a constant without a
  value yet is suspended on the heap until that one ended, and a read of a suspended one is the cycle. Before any
  evaluation the check finds the constants without a type that need each other's types, by the names of their values;
  a field a literal names, a local and a constant of a block of the value are none of those names. A cycle that leads
  through a type, a count in a constant's own type or in the result of a function it calls, is not foreseen, since a
  name behind a pointer or in a default closes none: it is reported where reading a signature meets itself, once, by
  the declaration with the smallest key of those that met it, along the names that lead back to it. A count in a
  signature needs its constant before the constants have an order, so `constant_count_value` runs that constant alone
  by the same suspended evaluations. An evaluation the checker asks for while it reads a type, as that one is, still
  nests by the depth of the program's types: a count whose constant calls a function that holds an array of another
  such count. The interning
  walk is the one place that writes a NaN as the canonical one, beside the operators that make one, so bytes written
  through `meta.bytes_mut` stay as given for as long as the evaluation runs. It takes a pointer to storage that ended
  and a `meta.dangling` alike as pointing to nothing, an error with its path but for an empty slice's `start`, R-277, or
  a pointee without bytes. Rejected: a constant's body run as a call inside the evaluation that reads it (evaluated
  again by each reader, and its steps would depend on who reads) and a search of the names a body holds for cycles,
  which finds needs that never run.
- 2026-12-23, what a fold of untyped numbers is, decided by the agent under the principles of R-261 (exact, one answer
  whatever the place) and R-262 (one bound on what a literal may cost): a fold's result has a form as a literal has, for
  the form says how a value becomes a float type. It is an integer when both operands are, a decimal float, which
  rounds, as soon as one operand is a decimal float, and a hexadecimal float, exact or refused, when a hexadecimal one
  meets another or an integer, so `1.0 / 3` rounds into `f32` and `0x1p-1 / 3` is an error there. R-262 bounds an
  integer's bits and a float's magnitude; a fraction has a numerator and a denominator, each at most the 200,000 bits
  the two bounds of a float's magnitude lie apart, and past that the fold is the error R-262 states. A fraction is
  written in lowest terms while it is under 2,048 bits, so that an operator costs what a multiplication of its operands
  does. A diagnostic writes such a value as a fraction, `7/2`. Rejected: a fold in 128 or 256 bits (`(1 << 200) >> 190`
  is `1024` by R-261) and a form that follows the place (one constant would then round in one use and be refused in
  another).
- 2026-12-23, a constant's value in the program, decided by the agent under the principles of R-070 (read-only data) and
  R-113: each allocation of the value is one global named by the hash of its bytes, its alignment and what it points
  into, so equal data of one alignment is one copy in a module and one over all modules once linked, and a constant's
  address is the address of its data. The alignment of an allocation that only a pointer reaches is not known to the
  value yet, TODO.md, so its data may stand twice. Allocations that point into each other in a circle are one global,
  since neither has a hash without the other's. A pointer outside its storage, legal to hold by R-327, is a relocation
  whose signed distance leads before or past the global. Rejected: a global per constant named by its
  declaration, which keeps a copy for each of two equal tables.
- 2026-12-23, the constant a list makes where a slice is wanted, decided by the agent under the principles of R-280 (a
  constant `Array` in read-only data) and R-070 (one evaluation for each constant): it is a declaration without a name
  that its holder owns, the function or constant whose body the list stands in, one for each instance of a generic
  holder. The holder's checked body keeps the elements' body, so an edit elsewhere in the holder leaves the constant's
  value as it was. Its elements are any constant expression, calls among them; a local of the holder has no value in
  it, which is the error R-280 states. A list for a `Slice(*mut T)` is an error too, since nothing writes a constant.
  `.{ first, second }` is a list unless each bare name is a field of `Slice`, as in `.{ start, count }`. Rejected: the
  elements folded inside the holder's evaluation (the interpreter would build the list anew at each call, and native
  code would need a second path to read-only data).
- 2026-12-24, the seeds of `cargo xtask fuzz-smoke`, decided by the agent under the principles of COMPILER_SPEC,
  Fuzzing, refining the entries on its seed corpora: the `.nl` files under `examples/` and `std/` alone, none of an
  `out/`, copied in the order of their paths under the target directory's `fuzz/seeds/<target>/` before each run, so
  that a seed has the same number in every checkout. libFuzzer reads every file of a directory, and tests of the suite
  build `examples/hello` where it stands, so `language_server` started from the program in its `out/bin/` and ran past
  the 10 s an input has.
- 2026-12-24, a path under `engine/`, by the designer: completion "should also look in engine btw", and what it offers
  has to resolve. R-021 has `scope "engine/window"` as the toolchain's since 2026-12-23, and the loader took it from the
  project's root, so it resolved in this repository alone. That part of R-021 moves from P8 to P2. Decided by the agent
  under the principles of R-021: `engine` as a first segment is rooted in the `engine/` beside the toolchain's `std/`,
  as `std` is, and a file there has its scope path and its object's name from there; an import of one in a project with
  an `engine` of its own at its root is `N0030`, naming both places, as for a binding, and where both are one directory,
  as in this repository, they are one scope; `nya fix` leaves the engine's files alone as it does `std`'s. P8 keeps the
  check of a project that imports neither.
- 2026-12-24, completion over the whole toolchain, R-438, reported by the designer: in a file that imports `std/io`
  alone, `SDL` offered nothing of SDL, "not everything is being shown", and completion "should also look in engine btw".
  The scopes of `bindings/` and `engine/` are offered as the project's and `std`'s are, in completion, in the code
  action and as the path of an import, and a scope the file does not import by its own name too. Decided by the agent
  under the principles of R-438 and R-021: a binding's file for one platform is no scope of its own; a file that the
  project and the toolchain both hold, as in this repository, is read and offered once; a scope whose import would be
  R-021's error, since the project's root has the name too, is not offered, nor is one without a public name. One answer
  offers 100 of the names of other scopes and says that it is incomplete. `std` has 274 names that start with `S` and
  are shorter than a project's `STOP_SIGNAL`, SDL has 2,797, so where a name comes from weighs more than its length: the
  whole name as written, then the project's, then those of what the file imports, `std`'s, the engine's and last the
  bindings', and among these the case as written, then the shorter. Of the 100 at most 20 are scopes themselves, since
  one `s` finds 83 in `std/` and `engine/`. A request reads a file larger than its 256 KiB, `sdl.ni` with its 334 KB,
  only when it read no other. Rejected: a bound per scope, which hides names of a scope while places are free, and a
  larger bound, which every keystroke would send.
- 2026-12-23, `Result`, `!`, `?` and the conversions of unions in the checker, decided by the agent under the principles
  of R-036, R-120, R-213 and R-253. `Result.(_!)` requires `meta.kind(E) is .union`, which `noreturn` meets as the union
  of no variants, in place of `E: Propagating`, whose shape waits for `std/error`; it takes neither the `site` of R-063
  nor calls the `propagated` of R-242, and both are added in `std` without a change to the checker, which knows only a
  postfix operator that returns a `Branch`. A union written in place takes any union whose variants it holds with the
  same payloads, and a union a `const` names takes such a union written in place; between two named unions nothing
  converts as a value, since each is a type of its own, while the error of a `Result` widens by its variants whatever
  names it, R-213, where the `Result` converts as a whole or returns early; the `e` of a written `return .error(e)` is a
  value like any other, so an `A` is no `B` there. Two instances of one generic union convert payload by payload. A
  value that is one `@implicit` payload exactly takes that variant before any payload that it would convert or wrap
  into; an untyped number takes the variant whose type holds it, its default type first, and a `.{ ... }` the one whose
  fields it names; and a conversion variant by variant beside a wrap is the error of two values. A wrap, a widening and
  an early return are written in the rows of a variant, a `switch` and a `return`, so the lowering needs nothing for
  them. The value put into a variant moves to a row behind the one its place holds, so a row's operand may lie after it:
  the interpreter, which asks what an operand holds before it runs, follows the operands and not the order of the rows,
  and its walks over types go into the unions written in place. `Result` and `Branch` meet `Fallible` as `Option` does,
  so an early return runs the `defer(.error)` statements, R-056, and a `!` or `?` in a deferred statement is the error
  of any jump that would leave it. Rejected: rows of their own (each a case in every stage after the checker, for code a
  `switch` already says).
- 2026-12-24, a failure under `!` or `?` in a constant's value, decided by the agent under the principles of R-036 (it
  fails the build with its trace) and R-121 (one list of trap kinds): the failing arm is a trap of kind `assert` at the
  operator, so the interpreter ends there as at any trap and reports the calls that led there. The error names the
  operator, not the kind, since the author wrote no `assert`. A list's elements are a constant's value too, R-280, also
  inside a function. Rejected: `from_residual` over the constant's type (a constant returns from nothing), and a kind
  of its own (the list of kinds is closed).
- 2026-12-23, a shape's `induced` function with a `requires`, and a shape named through its scope, decided by the agent
  under the principles of R-036, R-223 and R-237. `requires E: Propagating` has to hold for every union, for
  `error.Error` and for `noreturn`, and `std/error` says so with `Propagating.induced := fn(failure: *mut $U, ...)
  requires meta.kind(U) is .union`. So a type that attaches a shape's function itself is judged by that function alone,
  and any other is a member when an `induced` of the shape, declared in the shape's file, has the wanted signature and
  its `requires` holds. An `induced` without a `requires` gives nothing yet, since it asks for the parts of a type,
  which only an induction over them can answer. A `requires` names a shape by a path, `E: error.Propagating`, as any
  other type is named. Rejected: a rule of the checker's own for `Propagating` (a program's shapes induce the same way).
- 2026-12-24, the seeds of `check`, `expand` and `query` in four processes, decided by the agent under the principles of
  COMPILER_SPEC, Fuzzing: each keeps a program and checks one for every seed, and libFuzzer runs all its seeds before it
  looks at its time. In one process `expand` and `query` spent 44 s and 47 s on the seeds of `std/` and tried no input
  of their own, and `check` was killed at 100 s. `cargo xtask fuzz-smoke` starts four processes for each, `<target>-0`
  to `<target>-3`, the nth from every fourth seed. Each has its own corpus, its own last inputs and its own log, and
  fuzzes on only where its seeds leave time, so nothing is merged. `corpus/<target>/`, what `cargo xtask fuzz
  <target>` found by hand and what `fuzz-smoke` found while the target was one process, the four share as they do the
  seeds. Every seed still runs, a finding replays by the target's name as before, and no limit moves. The number is
  fixed: a fault that needs the inputs before it would else come and go with the machine. That is 26 processes for 17
  targets on the 16 threads `fence` leaves them, and 32 for the 23 COMPILER_SPEC counts, so a process gets less than a
  core while most of them run. Measured on 2026-12-24 by one whole `cargo xtask fuzz-smoke`, at a load of 15 before it
  and other builds and tests beside it: all 26 passed in 81 s and 14.0 GiB at their peak. The four of `check` took 45 s
  to 47 s for its 310 seeds and had no time left to fuzz, those of `expand` and `query` 35 s to 37 s with inputs of
  their own. The longest was `language_server` with 74 s, on 302 inputs that earlier runs had left in its corpus. No
  `cargo xtask ci full` has run it yet. Rejected: a merge of the parts' corpora before one process fuzzes (it runs every
  seed kept once more), and a split of every target (the others run their seeds within their 30 s, or nearly).
- 2026-12-23, inlining across files before the units, decided by the agent under the principles of R-069, R-017 and
  R-121. ThinLTO stays at P10. Until then `release` widens what small `std` instances had to every function: a module
  takes a `linkonce_odr` copy of each small function it names, of `std` under 64 nya IR instructions and of the rest up
  to 32, and every function no other module names is `internal`. The limit of 32 is measured, over 30 generated files of
  1 808 functions with calls between files, against no sharing: up to 16 instructions the compile took 0.84 times LLVM's
  instructions and the program ran 1.00 times its own; up to 32 0.95 and 0.95; up to 64 1.23, 0.92 and 1.26 times the
  text; up to 128 1.56, 0.90 and 1.36; up to 256 0.89 and 2.1. ThinLTO over the same IR took 1.24 times the compile of
  the separate files, 1.29 on 8 threads by the clock, and ran 0.89 times, with 0.94 times the text. On
  `benches/runtime_release`, beside C with the same checks, the geometric mean went from 1.35 to 1.27 by linkage alone
  and to 1.05 with copies up to 64, on 18 programs, mandelbrot not yet among them. The build as it lands, copies up to
  32 and of `std` under 64, measured 2026-12-24 on the 19 that build, in instructions under callgrind: `release` 1.07 of
  plain C, 0.96 of C with the same checks and 0.93 of C with the checks and frame pointers, `debug` 2.58, 1.40 and 1.35.
  Two programs carry the lead in `release`: `files`, whose calls into a second file nya inlines and clang without LTO
  does not, and `mandelbrot`; the other 17 stand at 1.16, 1.03 and 1.01. The C side is clang 23.1.7 with `-std=c23 -Wall
  -Werror -march=x86-64 -fPIC`, `-O2` for `release` and `-O0` for `debug`; plain C and C with checks add
  `-fomit-frame-pointer`, the third twin `-fno-omit-frame-pointer -mno-omit-leaf-frame-pointer`, and both with checks
  `-DCHECKS`, for the index checks of `slice.h`,
  `-fsanitize=signed-integer-overflow,unsigned-integer-overflow,integer-divide-by-zero` and `-fsanitize-trap=all`.
  `debug` and `dev` keep the rule they had, `std` instances under 64 instructions `linkonce_odr` in every module that
  calls them, at 0.2 to 0.7% more instructions of the whole compile, and leave every other function external: which
  functions other files call would else change a file's object without an edit of the file, against R-017's cache, and
  ORC finds a function by its name. The modules of a program without an entry stay external too. The walk that finds the
  copies waits on the whole program's IR, one more wait of Parallelism, 30 ms of one thread at 1M lines in `debug` and
  61 ms in `release`. Rejected: `available_externally` copies (the owner keeps a body nobody calls), ThinLTO now (P10's,
  and slower to compile), and one limit of 64 (a quarter more compile time and text for 3% speed).
- 2026-12-24, where a copied function lies, decided by the agent under the principles of R-121 and R-069: in the section
  of its module's other functions, `linkonce_odr` without a group. In a group of its own the linker drops all copies but
  one, and the record of a trap in a dropped copy would name code that is not there, which the linker refuses. The
  assembly of a record at `-O2` is one text wherever LLVM inlines the trap, so it cannot say which group it lands in.
  The dropped copies' bytes stay in the executable, and their records with them: 48 bytes of hello in `debug` and none
  in `release`. Rejected: a label a trap for the record to name as its section's (a section with a header of its own for
  every trap).
- 2026-12-23, nested patterns in the checker and the lowering, decided by the agent under the principles of R-212 and
  R-276. An arm of several patterns with a guard asks the guard once, with the names the first pattern that matches
  gives; asking it again for another pattern would run its effects more than once for one arm. A pattern looks through
  one pointer, so a value behind two is matched by `_` or a name alone. Behind a pointer no name binds a `b1`, which has
  no address, R-239; its value matches. A `switch` is lowered test by test from the first clause's first, the clauses
  that want the same value together and the rest once after them, so each pattern and each arm stands once in the code
  and its size is linear in the patterns; a test may run twice on one path. Rejected: a decision tree without repeated
  tests (its size is exponential in the worst case) and an arm's copy for each of its patterns. A guard that changes the
  matched value through its pointer, so that no arm left takes it, traps `tag`: the arms cover every value, and only a
  write between two of them passes them all. Rejected: a copy of the value before the first guard (an arm's name would
  then point to other bytes than the pattern read). R-212 and R-276 state these rules.
- 2026-12-23, the coverage check of `switch`, decided by the agent under the principles of R-046, R-141 and R-212. The
  arms are judged in one walk over the values, column by column from the first, so the first value found missing is the
  first in R-046's order and an arm's reachability costs no walk of its own. Values no row tells apart are followed
  once. A row counts against the budget each time a value is followed through it. The message names the first missing
  value, and its edit adds a `case` as wide as the arms let it be, `case .failed(_) {}` where none looks inside
  `.failed`, so that a `switch` is not completed value by value; the edit is `suggested`, since what the new block does
  is its author's to say. A value behind a pointer inside another, a string, a float and a container are written `_`,
  and a value's text ends in `_` once it passes 400 bytes. An integer in the edit is always `_`: a value a guarded arm
  names is missing only where the integers no arm names are too. What a pointer to an empty payload asks of the arms is
  the designer's entry below. The enumerator of `crates/fuzz/src/oracle.rs` is written over its own model and holds the
  checker to the verdict and the text of the missing value. Rejected: a walk for each arm, as the first algorithms do,
  whose cost is the square of the arms, and a choice of the column that splits best, which would not find the first
  missing value first.
- 2026-12-23, an empty payload behind a pointer, by the designer: in a `switch` through a pointer the arm for a variant
  nya itself can never create, `stuck: noreturn`, may be written and is never required, whatever the pointer's origin. A
  value from C that reaches a `switch` without that arm stops the program with a clear crash, in `release` too, and it
  never goes on with bad data. This replaces R-046's rule that the arm is required behind a pointer from `@c_import` or
  `meta.cast`: both are a `*Outcome` like any other, and a parameter does not say which it is. Rejected: the arm
  required behind every pointer, and a checker that follows where a pointer comes from. A `switch` on the value itself
  keeps its rule, so such an arm is unreachable there. The details are the agent's: the trap is R-121's kind `tag` at
  the `switch`, with that kind's message, the one of every value no arm takes; the rule holds at any depth behind the
  pointer; `case _` takes such a value as it takes any other; a pattern that reads a payload without bytes, `.pair((0,
  _))` of a `(u32, noreturn)`, traps `tag` where it would read. The gate test
  `r046_coverage_leaves_out_built_noreturn_payloads_and_judges_reachability_at_the_definition` changes with it: its two
  programs without the arm, behind `meta.cast` and behind `@c_import`, check without an error.
- 2026-12-23, tuples in the checker and the lowering, decided by the agent under the principles of R-213, R-279 and
  R-210. Tuples came ahead of their phase, P6, because `std` uses them everywhere; P6 still closes their requirements. A
  tuple is a product whose fields are named by their position, so its layout, its `.0`, its zero, its default and its
  bytes are a struct's, and its literal is the struct's row. `let mut` over a tuple with an untyped part states its
  type, as over an untyped value, and R-210 names it. A `let` whose pattern refuses a value is an error whose help is
  `let ... else`.
- 2026-12-24, a bench row with a budget that gives no count, decided by the agent under the principles of COMPILER_SPEC,
  Benchmarks and budgets, and of Development: `cargo xtask bench` prints `ci: FAIL bench <row> gave no count, not
  supported yet: P<n>` for it. The entry of 2026-12-22 on the bench gate's edges had every row whose input reaches
  `harness::not_supported` print `ci: open bench` until that phase has passed. A row that once was counted could so lose
  its count, and with it its gate, and the step still passed: a change to the constants made the `query` row's input
  reach a form of P3. Open is now only a row never counted, whose budget is 0. Rejected: failing every row without a
  count (`hot_reload` waits for `nya watch`).
- 2026-12-24, a limit for an open test that runs for minutes, decided by the agent under the principles of Development:
  `cargo xtask ci fast` stops a listed test marked `slow_while_open = true` after 60 s and counts it open. The occasion
  is `r017_cached_constant_charges_its_recorded_steps_and_bytes`, which searches R-080's budget of 10^9 steps for over 8
  minutes and then fails, and for which every run before a commit would wait.
  `r080_memo_hit_charges_the_steps_of_its_first_evaluation` searches the same budget for minutes and passes, so it has
  no mark and runs to its end. The mark stands in `tests/requirements.toml`, since nothing else there tells an open test
  from one of the current phase that passes and takes minutes, as `r378_bench_check_fails_planted_regression` does. What
  it costs: a marked test that passes only past the limit, and is broken later, is found by `cargo xtask ci full` and
  not before each commit. Rejected: the limit for every test whose phase has not passed (it would stop tests that pass
  today), and stopping the test inside the process it shares with others (their results would be lost with it).
- 2026-12-24, what the first input of a fuzzing process pays, decided by the agent under the principles of
  COMPILER_SPEC, Fuzzing, refining the entry on one loaded `std/` a fuzzing process: `check`, `query` and `expand` run
  once, before the first input, over a program that imports every file of `std/` and calls a generic function. The load
  alone left the first input with such a call to have the check find the instances of all of `std/`, 39 G instructions
  under the sanitizer: 3 to 5 s alone, up to 10 s at a load of 40, and an altered `std/http/rules.nl` ran past the 10 s
  an input has in a run beside other builds. The same input now takes 0.4 s, and the slowest of the 310 seeds of `check`
  3.0 s at that load. The limit stays 10 s of wall time. Rejected: a limit in CPU time, which never ends an input that
  sleeps or waits on a lock and hides this cost, and leaving out the seeds that take long, whose cost was not their own.
- 2026-12-24, a slow test that passes runs beside the later steps, decided by the agent under the principles of
  Development: `cargo xtask ci` runs a listed test marked `slow_passing = true` in a process of its own while the other
  debug tests run, and waits for it before the release steps and the judging. The occasion is
  `r080_memo_hit_charges_the_steps_of_its_first_evaluation`, which takes minutes. Its target has open tests, and the
  tests that pass beside a failing one run together once more without it, so each run paid for it twice: the target took
  1,048 s of 2,311 s. Every push stays guarded by it. Rejected: leaving it to `cargo xtask ci full` alone, and stopping
  it, since it passes.
- 2026-12-24, the form of `?*T`, decided by the agent under the principles of R-254, R-266 and R-290. The `option` item
  declares `none` before `some`, so the null address is variant 0 and a pattern over a `?*T` compares variants as over
  any union; an item in the other order is an error at its declaration. A value of a `?*T` in a constant is followed as
  its pointer is, so a `*mut` in one and an ended pointer are errors that name `.some` in their path. `?fn(...)` carries
  a tag, since R-254 gives the null address to `?*T` and `?c_fn(...)` alone. `==` over a `?*T` is an error whose help is
  the pattern, R-110. Rejected: reading the variant's name wherever a pattern is lowered (each walk would ask again).
- 2026-12-23, a tag as a constant of the declaration that holds it, decided by the agent under the principles of R-073
  (a tag is a struct value and changes nothing by itself), R-175 and R-381. A tag before a declaration, a field, a
  variant, a parameter or a return type is a constant without a name that the declaration holds, so it has the
  checking, the evaluation, its budget, the one report `N0048` and the dump every constant has, and no second
  mechanism. Nothing names it and a declaration's signature hash leaves it out, so an edit of a tag checks that tag
  and what it stands before again and nothing that uses it. The bare name of a struct stands for the literal that
  leaves every field to its default, as a function's stands for a call without arguments, `#test`; a value of any
  other type is an error at the tag. Tags of one type may stand more than once before one thing, and `meta.tag_find`
  gives the first; a tag type that wants one says so in its `check`. `meta.tag_find` of a type reads the tags before
  the type's declaration, a generic's at every argument, and not those of its members, whose `meta.fields` comes with
  reflection. A tag before an alias describes the alias, so `meta.tag_find` of the alias, which is the type it names,
  does not give it; one before a scope pattern is held once, by the pattern's first name. A tag that reads the tags it
  is one of needs itself, `N0041`. Rejected: tags as rows of the declaration's signature (each edit of one would check
  every user of the declaration again).
- 2026-12-23, which attached constants a shape requires, the designer's: an attached constant without a value, which
  its scope gives no value either, is a requirement whatever its type, so `const Integer.bits: u32;` is one, R-223,
  R-256. Reverses, for constants, that an attachment without a value is a requirement exactly when it mentions `Self`,
  C5. Known cost: a value forgotten on an ordinary struct makes the struct a shape, and the error comes only where the
  struct is used as a value. Two details decided by the agent under the principles of R-142 (an error stands at its
  cause) and R-256: attached functions keep the rule, a requirement exactly when the type mentions `Self` and otherwise
  a forward declaration that needs its body, since a function can nearly always mention `Self` and a constant like
  `bits: u32` cannot; and the error at a value of a shape names the declaration without its value. Only a struct holds
  requirements, so a constant without a value on any other type is an error at its name. Rejected: one rule for both (a
  method whose body was forgotten would turn its struct into a shape with no error at the method).
- 2026-12-23, how an entry of `requires` that is an expression is evaluated, decided by the agent under the principles
  of R-082, R-070 and R-080 (one budget and one answer for each evaluation) and R-142. Each such entry is a constant
  without a name, of type `b8`, that the declaration with the clause holds, one for each instance, so it has the
  checking, the evaluation and the budget every constant has. The clause's top level `and`s part the entries and are no
  operators, so an error names the one entry that fails, `requires `capacity > 0`, which is false here`, at the call or
  the type that names the instance, with the help of a `meta.require`. An entry that does not check, or that traps or
  passes its budget, is that same one error and says so. A clause that evaluates the body around its own call is a cycle
  like any other, `N0041`, which names each step, R-198. `T == void` compares two types and is known in each instance.
  Rejected: the whole clause as one constant (its failure could not name the entry), a second evaluator for clauses.
- 2026-12-23, a type attached to a type, decided by the agent under the principles of R-185, R-223 and R-084. `T.Item`
  in a signature stays a type of its own until `T` has its argument, and is then what the argument attaches, so a clause
  may ask about it, `T.Item: Float`, and a parameter, a result and a local may have it. A type that attaches none is one
  error at the call, naming the type and the member, whether a shape asks for it or the signature alone does. The `Lane`
  of a built-in vector is the language's own, as the vector is. An attached constant whose value is the path of a type
  is that type. Rejected: binding `T` from an argument typed `T.Item` (many types attach the same `Item`).
- 2026-12-23, where an attachment that is not `pub` counts for a shape, decided by the agent under the principles of
  R-022 and R-222 (a name counts where it is seen). It counts for a clause that stands in the attachment's own scope,
  whoever calls, and for a call or a type written there, whatever scope the clause stands in. So `std/core` slices by
  its own shape `Slicing`, whose `within` no other scope sees, and a program's call takes a range. Rejected: the
  caller's scope alone (every private shape of a library would have to be `pub`), the clause's alone (a scope could not
  use its own private attachment with a library's shape).
- 2026-12-24, who sees an attachment that is not `pub` through a parameter, decided by the agent under the principles of
  R-022, R-222 and R-380. `T.limit` and `T.Item` in a body or an evaluated entry of `requires` are read as the scope the
  text stands in sees them, whoever calls, so a clause in the attachment's own scope sees it. `T.Item` in a signature,
  or as what a clause asks about, `T.Item: Float`, counts where the caller or the signature's scope sees it, as for a
  shape. A type attached by the path of another attached type, `const Outer.Item := Inner.Item;`, is that type, and
  one that needs itself is the error of R-198. A function of types that is in error and that a clause calls has its
  error in that of the call, since no file reports an instance that only a clause reaches. Rejected: an entry evaluated
  as the caller sees it (one instance would have two values).
- 2026-12-23, how `file.embed` finds and owns its file, decided by the agent under the principles of R-105 and R-078.
  The loader reads each file named by a call of `embed` with one string once no import is new, so the checker reads
  inputs alone; what the name means is the checker's to say, and a file read for another `embed` changes nothing. A path
  is confined by where it leads after its links are followed: the owner of that place, `std`, the engine, the project or
  one package, must be the owner of the calling file. A package's directory is the nearest one below `vendor/` that
  holds a `.git`, as a submodule's does, R-286, and what lies under `vendor/` in no such directory has no owner and is
  embedded by nobody. The calling file is the one that holds the call: for a call in a template's quote the template's,
  R-271. An absolute path is an error, since R-105 makes a path relative to its file. An escape is `N0007`, a file that
  does not read is `N0002`, and one that takes a body's text past the 4 GiB its offsets reach is `N0025`, each at the
  path. Rejected: a check of the path's text alone, which a link passes, and a read from inside the checker, a query
  with an effect.
